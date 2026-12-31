# Architecture

dataman catalogs files, finds duplicates and reorganizes folders. It will run as a TUI by default, as a CLI, or as a local MCP server. This document is the living specification of the repository. Update it whenever the code changes.

The approved build sequence is in `docs/IMPLEMENTATION_PLAN.md`. This revision is PR 4: `catalog.db` and `journal.db`, including the `operation` and `file_change` tables, one writer per database, backups and corruption handling.

## Current state

The workspace contains:

| Crate | Role now |
|---|---|
| `crates/dataman` | The `dataman` binary and a small library crate. `--version` and `--help` work and stay in English. `--lang` chooses English, French or Spanish. With no arguments it opens the data folder, both databases and the log, then prints a translated foundation message. CLI tests isolate that folder with `HOME`, `XDG_DATA_HOME` and `LOCALAPPDATA`, then look for `catalog.db` at the OS path: `$XDG_DATA_HOME/dataman` on Linux, `$HOME/Library/Application Support/dataman` on macOS, and `%LOCALAPPDATA%\dataman` on Windows. |
| `crates/dataman-model` | Shared types, exact path handling, and `SecretString`. No I/O. |
| `crates/dataman-store` | OS data folder, versioned JSON files, published JSON Schemas, `catalog.db` and `journal.db`. Secrets encryption is not in this revision. |
| `crates/dataman-log` | JSON-lines log writer, gzip rotation, crash reports, secret redaction, and log export. |
| `crates/dataman-locale` | Fluent text in English, French and Spanish, plus number and date formats. |
| `xtask` | Developer tasks: `setup`, `hook`, `check` and `verify-hook`. Translation checks now compare the three Fluent files. |

Toolchain: Rust 1.101.0, edition 2024, pinned in `rust-toolchain.toml`.

Every crate forbids `unsafe`. Every public item is documented.

## Paths

`dataman-model::StoredPath` keeps a path as exact bytes:

- Unix: the OS bytes, which may be invalid UTF-8.
- Windows: WTF-8, which can represent unpaired UTF-16 surrogates.

A path becomes text only for display. Control characters are escaped in that display string. JSON stores a Unicode path as a string. Any other path is `{ "bytes": "<base64>" }`, so none is lost. SQLite stores those same bytes in `BLOB` columns.

## Data folder

| OS | Location |
|---|---|
| macOS | `~/Library/Application Support/dataman` |
| Linux | `$XDG_DATA_HOME/dataman`, normally `~/.local/share/dataman`. A relative `XDG_DATA_HOME` is ignored. |
| Windows | `%LOCALAPPDATA%\dataman` |

```text
dataman/
  config.json
  providers.json
  secrets.json
  schemes/<name>.json
  profiles/<command>/<name>.json
  catalog.db
  journal.db
  logs/
  tools/ffmpeg/
  backups/  tmp/
```

`DataDir::open` creates the folder and those subfolders. On Unix the folder is mode `0700` and JSON files and database files are mode `0600`. On Linux a network filesystem (`nfs`, `cifs`, `smb3`, `fuse.sshfs` and similar) is refused. A Windows UNC path is refused.

Until `dataman-platform` lands in PR 5, store uses `std::fs` directly. Exclusion by file identity, mapped Windows network drives, and macOS network mounts need the platform crate.

## JSON files

Every file has a `schema_version`. This build writes version 1. Published schemas live in `schemas/`.

- Saving writes a temp file, flushes it, then replaces the old one. The previous version stays as `.bak`.
- A syntax error is reported with line and column. A field error is reported with its path, such as `catalog.memory_limit_bytes`.
- A damaged file is never rewritten, including by a later save.
- A file whose `schema_version` is newer than this build is opened read-only.
- A missing `config.json` or `providers.json` loads as defaults and is not written until something saves.

`secrets.json` is parsed as an envelope only. Master-password encryption is PR 16.

## Databases

SQLite is rusqlite 0.44 with the bundled library, currently 3.55.0. That avoids the WAL-reset bug in copies older than 3.51.3. Every table is `STRICT`. Codes map to the enums in `dataman-model`.

`catalog.db` can always be rebuilt by scanning again. `journal.db` holds history and is what makes recovery and undo possible. A damaged catalog never puts user files at risk.

| Setting | catalog.db | journal.db |
|---|---|---|
| Journal mode | WAL | WAL |
| `synchronous` | NORMAL | FULL, plus `fullfsync` on macOS |
| If damaged | Offer to rebuild | Stop file changes, keep the damaged file, restore the last backup. Read-only commands still work, with a warning |
| Backup | None | Before each migration, after schema creation, and after each commit that changed files |

One writer thread per database takes typed messages from a bounded queue. Catalog rows commit in batches of up to 20,000 or once a second. Readers use separate connections. Killing the writer mid-batch loses at most that uncommitted batch.

The catalog schema is the one in the plan: `device`, `scan`, `scan_root`, `mime`, `content`, `similarity`, `archive`, `directory`, `entry`, `similar_pair`, `issue` and `watch_state`.

The journal schema is also the one in the plan. Every run of a command is one row in `operation`. Every file or folder a plan touches is one row in `file_change`, linked to that plan and, once carried out, to the operation. Paths in the journal are complete and never refer to catalog row numbers. Short integer keys (`old_path_key`, `new_path_key`, `file_key`, `content.sha256_key`) keep lookups off whole paths and full hashes.

An operation row is saved as running before work starts, then updated, then finished. At startup, a running row whose process is gone becomes interrupted. If the journal cannot save a changing command, that command must refuse to start; a read-only command continues with a warning. The later command crates enforce that rule.

Journal backups live in `backups/journal-<time>.db`. The last five are kept. After a restore, file-changing writes stay blocked until the restored history is compared with the disk. That comparison needs the platform and plan engine, so it lands with those later pull requests. Until then the store reports `needs_disk_comparison`.

History retention limits are in `config.json`. Cleanup of old rows waits for the idle engine.

## Core types

`dataman-model` holds the integer codes from the catalog and journal schemas: device class, scan state, entry kind, operation command, plan state, file-change kind, and the rest.

`SecretString` holds a password or key. Debug and Display write `[redacted]`. The type does not implement `Serialize`. The bytes are wiped on drop.

## Logs

`dataman-log` writes one JSON object per line under `logs/`. Each line has `time`, `level`, `operation` and `file_change`, plus the message and any extra fields. Each running process writes its own file, named with the process id and start time, and holds a lock file beside it so two processes cannot disturb each other.

- A file is closed at 20 MB or at exit, then compressed with gzip. Compression of a rotated file runs on a background thread.
- The current file stays plain text and is flushed every second, so a kill loses at most the last second.
- Log lines go through a bounded queue. If the queue is full, lines are dropped and the next written line records how many were dropped.
- A panic writes `crash-<pid>-<start>.json` at once.
- The next start compresses leftover `.jsonl` files whose lock is free, then applies retention: 30 days and 200 MB by default, both taken from `config.json`.
- On Unix, log files are mode `0600`.
- Fields whose names contain `password`, `secret`, `token` or `api_key` are stored as `[redacted]`.
- Local logs include file paths. `export_logs` replaces each folder and file name with a code that stays the same for that export, removes the user and computer names, and returns the text so a later CLI can show it before saving.

`dataman logs path|show|export` is listed in the plan and lands with the other CLI commands. The library functions are in this revision.

A segfault handler needs `unsafe`, which only `dataman-platform` may use. Until PR 5, crash reports cover panics. A kill still leaves the flushed plain-text log, which the next start compresses.

## Languages

`dataman-locale` embeds one Fluent file per language, `i18n/<lang>/dataman-locale.ftl`, through i18n-embed 0.16. Adding a language means adding one text file and its name.

- Choice: `--lang`, then `ui.language`, then the system language, then English. `fr-CA` uses French.
- Translated: readable CLI output, including the current foundation message and the database warnings. The TUI will use the same crate.
- Always English: command names, `--help`, `--version`, JSON, logs and MCP.
- Plurals, numbers and dates follow the language. Yes and no also accept `o` and `s`.
- A missing English file or an empty English catalog fails the `dataman-locale` build.
- `cargo xtask check` fails when a translation is missing or extra, a value name differs, or a plural form is missing.
- French and Spanish in this revision are real translations. A native speaker should review them before v1.0.

Screen tests in three languages wait for the TUI in PR 9.

## Planned crate layout

Later pull requests add the crates below. Front ends hold no logic. All file access goes through a `FileSystem` trait in `dataman-platform`. Only that crate may use `unsafe`.

```text
crates/
  dataman/            the binary: CLI parsing, starts TUI or MCP
  dataman-tui/        screens and wizards; no access to files or databases
  dataman-mcp/        MCP server (the only tokio user)
  dataman-engine/     catalog, plans, undo, dedupe, organize, consolidate, stats, classifiers
  dataman-worker/     queues per device, thread pools, cancellation, progress
  dataman-analyze/    single-pass reader, hashing, file types, similarity, archives, patches
  dataman-store/      SQLite databases, JSON config, secrets
  dataman-platform/   everything OS-specific, behind a FileSystem trait
  dataman-locale/     translated text, number and date formats
  dataman-log/        log writer, redaction, crash reports
  dataman-model/      shared types; no I/O
fuzz/                 fuzz targets
xtask/                developer tasks: hooks, AI test server, translation checks
```

`cargo xtask check` already rejects a workspace member that is not on this list, and rejects a `dataman` dependency on `xtask`. When `dataman-tui` exists, the same check forbids it from depending on the store, platform, analyze or SQLite crates.

## Safety rules that later crates must keep

- Nothing on disk changes until the user approves a saved plan.
- Each change is recorded before it happens, so a crash can be resumed and most changes can be undone.
- The interface never waits for disk, database or network work.
- The data folder is private to the user and excluded from every operation.

## Commit hook

`cargo xtask setup` sets `core.hooksPath` to `.githooks`, installs a pinned prebuilt cargo-nextest 0.9.155 after checking its SHA-256, and runs `cargo fetch --locked`. The nextest archive matches the host: Linux x64 or arm64 (gnu or musl), the macOS universal build, or Windows x64 or arm64. That fetch is what lets a clean checkout, including the hook self-test clone, run the offline hook after dependencies have been downloaded once.

On commit, `.githooks/pre-commit` runs `cargo xtask hook`. The hook:

1. Exports the Git index to `target/hook-src`, rewriting only files that changed.
2. Builds in `target/hook-target`, isolated from the working tree.
3. Runs `cargo fmt --check`, Clippy with warnings as errors, the full workspace build, `cargo nextest`, and doc tests.
4. Uses no network.
5. Stops at 5 minutes.

The hook therefore tests exactly what is being committed, not unfinished edits left in the working tree. `git commit --no-verify` skips the hook; CI still requires the same checks.

Linux and macOS need the hook's executable bit, which is stored in the repository. On Windows, Git's bundled shell runs the hook.

## CI

Every pull request runs:

- format, Clippy with warnings as errors, and a missing-docs check
- `cargo deny` for licences and advisories
- `cargo xtask check` for crate boundaries, translations, fuzz targets and the `ARCHITECTURE.md` rule
- build, `--version` and tests on Linux x64 and arm64 (static musl), macOS x64 and arm64, and Windows x64 and arm64
- `cargo xtask verify-hook` on Linux, macOS and Windows, which confirms that a broken staged commit is blocked and that unstaged breakage does not block a good index. Linux and Windows use separate hook jobs. The macOS self-test runs on the `macos-15-intel` build job, because extra Apple Silicon jobs in this repository were cancelled after GitHub never assigned a hosted runner.

The translation check now enforces the three Fluent files. Fuzz targets are not in this revision. That check passes until the crate that owns them lands.

Linux CI builds are static musl. Bundled SQLite is compiled with the musl toolchain on those jobs.

## Releases

Release binaries are not built in this revision. The planned targets are static musl on Linux, and native builds on macOS and Windows, each for x64 and arm64.
