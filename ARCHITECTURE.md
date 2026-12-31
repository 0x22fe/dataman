# Architecture

dataman catalogs files, finds duplicates and reorganizes folders. It will run as a TUI by default, as a CLI, or as a local MCP server. This document is the living specification of the repository. Update it whenever the code changes.

The approved build sequence is in `docs/IMPLEMENTATION_PLAN.md`. This revision is PR 2: core types, exact path handling, the OS data folder, and versioned JSON config.

## Current state

The workspace contains:

| Crate | Role now |
|---|---|
| `crates/dataman` | The `dataman` binary and a small library crate. `--version` and `--help` work. With no arguments it reports that later front ends are not in this build yet. |
| `crates/dataman-model` | Shared types and exact path handling. No I/O. |
| `crates/dataman-store` | OS data folder, versioned JSON files, and published JSON Schemas. SQLite and secrets encryption are not in this revision. |
| `xtask` | Developer tasks: `setup`, `hook`, `check` and `verify-hook`. |

Toolchain: Rust 1.101.0, edition 2024, pinned in `rust-toolchain.toml`.

The binary currently depends only on `clap`. Every crate forbids `unsafe`. Every public item is documented.

## Paths

`dataman-model::StoredPath` keeps a path as exact bytes:

- Unix: the OS bytes, which may be invalid UTF-8.
- Windows: WTF-8, which can represent unpaired UTF-16 surrogates.

A path becomes text only for display. Control characters are escaped in that display string. JSON stores a Unicode path as a string. Any other path is `{ "bytes": "<base64>" }`, so none is lost.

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
  logs/
  tools/ffmpeg/
  backups/  tmp/
```

`DataDir::open` creates the folder and those subfolders. On Unix the folder is mode `0700` and JSON files are mode `0600`. On Linux a network filesystem (`nfs`, `cifs`, `smb3`, `fuse.sshfs` and similar) is refused. A Windows UNC path is refused. `catalog.db` and `journal.db` are created in PR 4.

Until `dataman-platform` lands in PR 5, store uses `std::fs` directly. Exclusion by file identity, mapped Windows network drives, and macOS network mounts need the platform crate.

## JSON files

Every file has a `schema_version`. This build writes version 1. Published schemas live in `schemas/`.

- Saving writes a temp file, flushes it, then replaces the old one. The previous version stays as `.bak`.
- A syntax error is reported with line and column. A field error is reported with its path, such as `catalog.memory_limit_bytes`.
- A damaged file is never rewritten, including by a later save.
- A file whose `schema_version` is newer than this build is opened read-only.
- A missing `config.json` or `providers.json` loads as defaults and is not written until something saves.

`secrets.json` is parsed as an envelope only. Master-password encryption is PR 16.

## Core types

`dataman-model` holds the integer codes from the catalog and journal schemas: device class, scan state, entry kind, operation command, plan state, file-change kind, and the rest. Later crates store those codes in SQLite.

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

Translation files and fuzz targets are not in this revision. Those checks pass until the crates that own them land, then they start enforcing.

## Releases

Release binaries are not built in this revision. The planned targets are static musl on Linux, and native builds on macOS and Windows, each for x64 and arm64.
