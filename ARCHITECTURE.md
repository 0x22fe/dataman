# Architecture

dataman catalogs files, finds duplicates and reorganizes folders. It will run as a TUI by default, as a CLI, or as a local MCP server. This document is the living specification of the repository. Update it whenever the code changes.

The approved build sequence is in `docs/IMPLEMENTATION_PLAN.md`. This revision is PR 14: byte-exact patches that create, verify, restore and list. A patch restores the original bytes exactly. Disk files stay unchanged until a saved plan is approved and committed.

## Current state

The workspace contains:

| Crate | Role now |
|---|---|
| `crates/dataman` | The `dataman` binary and a small library crate. `--version` and `--help` work and stay in English. `--lang` chooses English, French or Spanish. `--json` writes English JSON. `dataman catalog`, `devices`, `stats`, `find`, `deduplicate`, `history`, `history undo` and `plan list|show|edit|approve|commit|pause|resume|abandon` call the engine. With no arguments it opens the TUI when stdin and stdout are terminals. CLI tests isolate that folder with `HOME`, `XDG_DATA_HOME` and `LOCALAPPDATA`, then look for `catalog.db` at the OS path: `$XDG_DATA_HOME/dataman` on Linux, `$HOME/Library/Application Support/dataman` on macOS, and `%LOCALAPPDATA%\dataman` on Windows. |
| `crates/dataman-tui` | Screens and wizards. Home, catalog wizard, deduplicate wizard and review, progress, stats, history, undo preview, plans, help and the resume offer. No access to files or databases. The UI thread only handles input and draws. |
| `crates/dataman-engine` | Catalog, device listing, stats, find, history, undo, exact and near dedupe, and the plan engine. Front ends call this crate. Catalog lists names and metadata, then reads contents once per file and stores type-specific hashes from the kept bytes. A background session takes TUI commands from a bounded queue and publishes one progress slot. Stats and find read the catalog. History, undo, dedupe and plans read and write `journal.db`. Wizard answers are saved in `journal.db`. |
| `crates/dataman-model` | Shared types, exact path handling, and `SecretString`. No I/O. |
| `crates/dataman-store` | OS data folder, versioned JSON files, published JSON Schemas, `catalog.db` and `journal.db`. Secrets encryption is not in this revision. Catalog writes now include scan roots, directories, entries, content rows and resume queries. Journal writes now include plans, groups, file changes, approvals and stages. `Store::open_journal` opens the journal without the catalog. |
| `crates/dataman-platform` | Devices, file identity, sequential file reads, no-overwrite rename, hard links, copy, file clones, trash, cloud placeholders, data-folder exclusion, spinning-disk detection, folder watching, process liveness, a Windows process list, immediate process abort for crash tests, and fault injection. Linux crash abort clears the dumpable flag so `systemd-coredump` cannot hold the process. Linux clones use `FICLONE` with libc's ioctl request type: `c_ulong` on gnu and `c_int` on musl. macOS clones use `clonefile`. Windows reports cloning as unsupported. Metadata includes `ctime_ns` on Unix and `allocated` bytes really used on disk. The only crate that may use `unsafe`. |
| `crates/dataman-analyze` | Single-pass reader: SHA-256, entropy, header, file type, compression samples, and TLSH on the first 16 MB. Type hashes: PDQ for images, Chromaprint for WAV and FLAC, MinHash for text and documents. PDF text is read with the `pdf` crate. HEIC decoding sits behind a small interface. Byte-exact patches use a readable `DATAMAN-PATCH 1` header and a zlib-compressed COPY/ADD difference. |
| `crates/dataman-worker` | One queue per device, thread pools, cancellation, progress, and stuck-read handling. |
| `crates/dataman-log` | JSON-lines log writer, gzip rotation, crash reports, secret redaction, and log export. |
| `crates/dataman-locale` | Fluent text in English, French and Spanish, plus number and date formats. |
| `xtask` | Developer tasks: `setup`, `hook`, `check` and `verify-hook`. Translation checks now compare the three Fluent files. Captured commands read stdout and stderr while the child runs, keep the deadline until that output is collected, and stop leftover descendants. Windows finds those descendants with `NtQuerySystemInformation` from `dataman-platform`, because `wmic` is absent on current runners, starting PowerShell can close the GitHub Actions `pwsh` step's console pipe, and a Toolhelp snapshot can block while a compiler loads a DLL. The self-test checks its deadline only between scans. A recorded pid is killed only when its start identity still matches. A reused pid is not treated as the original command. |

Toolchain: Rust 1.101.0, edition 2024, pinned in `rust-toolchain.toml`.

Every crate except `dataman-platform` forbids `unsafe`. Every public item is documented.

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

`DataDir::open` creates the folder and those subfolders. On Unix the folder is mode `0700` and JSON files and database files are mode `0600`. The platform crate refuses a data folder on a network mount: Linux network filesystems, macOS volumes without `MNT_LOCAL`, Windows UNC paths and mapped drives whose `GetDriveTypeW` is remote. A hung mount query times out and is treated as network, so SQLite WAL is never opened there.

The data folder is excluded by file identity, not only by path. `DataFolderExclusion` captures the folder's device and inode, or Windows volume serial and file index. A symlink or a second name for the same folder is still excluded. Cataloging uses this check and never writes outside the data folder. The catalog lock is `catalog.lock` in that folder.

## Platform layer

All file access goes through `dataman_platform::FileSystem`. `RealFs` talks to the operating system. `FaultFs` wraps another implementation and can fail, hang or report a crash at any listed call, so later tests can stall a device without freezing the rest of the process. Several calls can hang at once; `hanging_count` reports how many are blocked until `release_hangs`.

- Metadata and directory listing never follow a symlink.
- Rename uses `renameat2(RENAME_NOREPLACE)` on Linux, `renamex_np(RENAME_EXCL)` on macOS, and `MoveFileExW` without replace on Windows. An existing destination is left unchanged. Static musl builds call the `renameat2` syscall because musl 1.2.4 does not export that function.
- Hard links use the OS link call and refuse an existing destination name.
- File identity is device plus inode on Unix, and volume serial plus file index on Windows. Inode numbers alone are never compared across devices.
- Unix metadata records `ctime_ns` from `st_ctime`. Windows leaves `ctime_ns` empty. Unchanged-file skip uses identity, size, `mtime_ns` and `ctime_ns`.
- Metadata records `allocated`: `st_blocks * 512` on Unix, and `FILE_STANDARD_INFO.AllocationSize` on Windows. Catalog stores that value on each entry so stats can report space really used.
- Reads refuse a symlink and refuse an online-only cloud placeholder. macOS checks `SF_DATALESS` and turns off dataless materialisation for the process. Windows checks `OFFLINE`, `RECALL_ON_OPEN` and `RECALL_ON_DATA_ACCESS`.
- Trash never falls back to permanent deletion. Linux uses the freedesktop trash folders, including a volume `.Trash-$uid` when the file is not on the home device. macOS moves into `~/.Trash` on the home volume and `.Trashes/$uid` on another volume. Windows uses `ITransferSource::RecycleItem`, which recycles or fails. After a Windows recycle, the receipt names the `$R` file in `$Recycle.Bin`. Find rebuilds the original path from `System.Recycle.DeletedFrom` plus `PKEY_FileName`, because DeletedFrom is the original folder. If the shell enumerator misses the item, find reads the matching `$I` record. Trash fails if that `$R` path cannot be recovered.
- After a rename or create, the parent directory is flushed where the OS allows it.
- Device queries run with a two-second timeout so a dead network mount cannot block the caller.
- `FileSystem::open_read` opens a regular file for sequential reads. Analysis uses 1 MB blocks so cancel can stop within one block. `FaultFs` can hang an open or a single block.
- Device capability bits now include spinning disk and solid-state. Linux reads `/sys/.../queue/rotational`. macOS maps a partition such as `disk1s2` to the whole disk `disk1`, then uses `DKIOCISSOLIDSTATE`. Windows uses `StorageDeviceSeekPenaltyProperty`; `IncursSeekPenalty` is a boolean. When the OS does not say, the worker layer treats the device as unknown.

`history.read_only_max_rows` is now a config field, default 10,000. Cleanup of old rows still waits for the idle engine.

## Workers and single-pass analysis

The interface never waits for disk work. `dataman-worker` owns one bounded queue per device. `try_submit` never blocks: a full queue returns busy. The busy-queue test hangs every reader on that device so a free reader cannot drain the queue while the test fills it. Progress is one slot that workers overwrite. Cancel is acknowledged at once. Quitting does not join a thread that is stuck in an OS read.

Each device gets its own workers, so a hung read on one device does not stop another:

| Device | Readers at once |
|---|---|
| Spinning disk | 1, jobs taken in folder order |
| Solid-state | One per CPU core, up to 8 |
| Network | 2 |
| Unknown | Starts at 2, adds more only while speed improves, up to 8 |

When a read makes no progress:

| Stuck for | What happens |
|---|---|
| 2 seconds | Progress lists the waiting device; other devices continue |
| 30 seconds | The caller may keep waiting, skip the file, or skip the device |
| `catalog.stuck_read_seconds` (300 by default) | The file is recorded as timed out and its worker is replaced. After four stuck workers, the device is marked unavailable |

A file is read once, in 1 MB blocks. Each block feeds SHA-256, entropy, the first 16 bytes, file type, compression samples and the raw similarity hash. Files up to 64 MB stay in memory when the shared budget (256 MB by default) allows it. The raw similarity hash covers only the first 16 MB and is skipped for compressed or encrypted data. A file that changes during the read is retried once, then reported.

These cases still need a later read, as listed in the plan: images, documents and most archives over 64 MB; large audio whose index is at the end; video, because ffmpeg opens the file itself; and the check before a permanent deletion. Near-duplicate confirmation and previews already run for reviewed files. Patches are built later, only for files you review. Type-specific hashes and archive listing already run. ffmpeg lands in a later pull request. The first analysis still uses a single pass. Cataloging calls this worker pool after listing.

Measured on this Linux x64 VM, release build, 128 MB of 2 MB files, 4 cores:

| Setup | Speed |
|---|---|
| Single-pass analysis, one thread | 138 MB/s |
| Worker pool, spinning-disk plan (1 reader) | 142 MB/s |
| Worker pool, solid-state plan | 420 MB/s |

CI on Linux x64 runs the ignored benchmark tests and fails if analysis falls below 1 MB/s, which flags a large slowdown without depending on one machine's absolute speed. The commit hook does not run those ignored tests.

## JSON files

Every file has a `schema_version`. This build writes version 1. Published schemas live in `schemas/`.

- Saving writes a temp file, flushes it, then replaces the old one. The previous version stays as `.bak`.
- A syntax error is reported with line and column. A field error is reported with its path, such as `catalog.memory_limit_bytes`.
- A damaged file is never rewritten, including by a later save.
- A file whose `schema_version` is newer than this build is opened read-only.
- A missing `config.json` or `providers.json` loads as defaults and is not written until something saves.
- An older `config.json` without `history.read_only_max_rows` loads that field as 10,000.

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

Schema creation and `user_version` run in one transaction. If a kill leaves the last schema table in place while `user_version` is still 0, the next open stamps the version and keeps the tables. A partial leftover schema is dropped and created again. That is what lets a killed catalog reopen `journal.db` and resume.

The catalog schema is the one in the plan: `device`, `scan`, `scan_root`, `mime`, `content`, `similarity`, `archive`, `directory`, `entry`, `similar_pair`, `issue` and `watch_state`. A scan writes directories, entries and content through the catalog writer. A finished folder stores `listed_scan_id` so a restart continues with the rest.

The journal schema is also the one in the plan. Every run of a command is one row in `operation`. Every file or folder a plan touches is one row in `file_change`, linked to that plan and, once carried out, to the operation. Paths in the journal are complete and never refer to catalog row numbers. Short integer keys (`old_path_key`, `new_path_key`, `file_key`, `content.sha256_key`) keep lookups off whole paths and full hashes.

An operation row is saved as running before work starts, then updated, then finished. At startup, a running row whose process is gone becomes interrupted. If the journal cannot save a changing command, that command must refuse to start; a read-only command continues with a warning. The later command crates enforce that rule.

Journal backups live in `backups/journal-<time>.db`. Each backup is a finished snapshot with a rollback journal, not a live WAL database. The last five are kept. After a restore, the store looks up every recorded old and new path on disk and reports whether each path is present, and whether a stored identity, size or time still matches when those values were saved. File-changing writes stay blocked until recovery finishes. After a crash, the plan engine checks the disk for every change marked started and trusts what is on disk. A change that matches no recovery row stops as needs attention.

History retention limits are in `config.json`, including the 10,000-row cap for read-only operations. Cleanup of old rows waits for the idle engine.

## Core types

`dataman-model` holds the integer codes from the catalog and journal schemas: device class, scan state, entry kind, operation command, plan state, file-change kind, and the rest. Device capabilities include a solid-state bit used by the worker layer, next to the spinning-disk bit from the plan.

`SecretString` holds a password or key. Debug and Display write `[redacted]`. The type does not implement `Serialize`. The bytes are wiped on drop.

## Logs

`dataman-log` writes one JSON object per line under `logs/`. Each line has `time`, `level`, `operation` and `file_change`, plus the message and any extra fields. Each running process writes its own file, named with the process id and start time, and holds a lock file beside it so two processes cannot disturb each other.

- A file is closed at 20 MB or at exit, then compressed with gzip. Compression of a rotated file runs on a background thread.
- The current file stays plain text and is flushed every second, so a kill loses at most the last second.
- Log lines go through a bounded queue. If the queue is full, lines are dropped and the next written line records how many were dropped. The overflow test pauses the writer with `LogGuard::pause_writer` so a full queue is guaranteed, then resumes it before flush.
- A panic writes `crash-<pid>-<start>.json` at once.
- The next start compresses leftover `.jsonl` files whose lock is free, then applies retention: 30 days and 200 MB by default, both taken from `config.json`.
- On Unix, log files are mode `0600`.
- Fields whose names contain `password`, `secret`, `token` or `api_key` are stored as `[redacted]`.
- Local logs include file paths. `export_logs` replaces each folder and file name with a code that stays the same for that export, removes the user and computer names, and returns the text so a later CLI can show it before saving.

`dataman logs path|show|export` is listed in the plan and lands with the other CLI commands. The library functions are in this revision.

A segfault handler needs `unsafe`, which only `dataman-platform` may use. Crash reports still cover panics. A kill still leaves the flushed plain-text log, which the next start compresses.

## Languages

`dataman-locale` embeds one Fluent file per language, `i18n/<lang>/dataman-locale.ftl`, through i18n-embed 0.16. Adding a language means adding one text file and its name.

- Choice: `--lang`, then `ui.language`, then the system language, then English. `fr-CA` uses French.
- Translated: readable CLI output and the TUI, including the database warnings, the worker messages for busy, waiting, stuck-read choices, cancel and timeout, and the catalog, device, stats, history, undo and plan messages.
- Always English: command names, `--help`, `--version`, JSON, logs and MCP.
- Plurals, numbers and dates follow the language. Yes and no also accept `o` and `s`.
- A missing English file or an empty English catalog fails the `dataman-locale` build.
- `cargo xtask check` fails when a translation is missing or extra, a value name differs, or a plural form is missing.
- French and Spanish in this revision are real translations. A native speaker should review them before v1.0.

Screen tests draw every TUI screen at 80 by 24 in English, French and Spanish.

## Catalog and devices

`dataman catalog [PATH]...` lists names and metadata first, then reads contents once per file. Empty `PATH` means the current directory. Flags: `--exclude GLOB`, `--exclude-class CLASS`, `--archives off|user|all`, `--metadata-only`, `--live`, `--resume`. `--live` is rejected as not yet available. `--archives` defaults to off; archive extraction lands in PR 18.

Default excluded device classes are network and cloud, from `config.json`. Extra `--exclude` globs add to `catalog.exclude_globs`. A glob matches the full path or the file name. `*` stays in one name, `**` crosses folders.

One catalog lock is held for the run. Another process that tries to catalog gets a busy error. Each run is one `operation` row in `journal.db`. A resume records `resumes_id` of the latest interrupted catalog operation when that row exists. If the journal cannot start a read-only command, cataloging continues with a warning.

Listing never follows a symlink. A symlink is stored as a name with its target in `extra_json`. Hard links that share a file identity are read once and share one `content` row. Online-only cloud placeholders get metadata and the online-only flag; they are never opened. `--metadata-only` records names without reading contents.

Unchanged files keep their previous analysis when identity, size, `mtime_ns` and `ctime_ns` match and analysis is already done. After a folder's children are recorded, that folder is marked with the scan id. A restart skips those folders and continues. Scan states used here are listing, analyzing, complete and interrupted. `--resume` continues the latest unfinished scan.

`dataman devices` lists mounted volumes, stores them in the catalog, and records the operation.

## Stats, find and history

`dataman stats [PATH]... [--by mime|class|origin|device] [--top N]` reads the catalog. Empty `PATH` means the whole catalog. It reports regular-file counts, logical sizes, and space really used. Hard links that share a file identity count once in the allocated total. Breakdowns cover MIME, class, origin and device. `--by` chooses which breakdown the readable output prints; JSON includes every breakdown. `--top` defaults to 10 largest files and folders.

Exact-duplicate savings come from catalog content rows: extra distinct file identities that share one hash. Hard links are not duplicates. Near-duplicate savings come only from `similar_pair` rows already in the catalog; this revision does not compute similarity, so that figure is zero until PR 13. Compression savings use `sample_permille` when present, otherwise entropy, and are labelled as an estimate.

Coverage reports the latest scan, analysis states, and issues from that scan.

`dataman find [QUERY] [--mime M] [--larger SIZE] [--sensitive]` searches present regular files. `QUERY` is a case-insensitive path fragment. `--mime` accepts a full type or `type/*`. `--larger` keeps files strictly larger than the given size. `--sensitive` keeps files marked as a private key, credentials, a locked archive, or marked by the user.

`dataman history [--all] [--command NAME] [--path PATH] [--since DATE]` lists operations newest first. Read-only operations stay hidden unless `--all`. `dataman history show ID [--files] [--failed]` shows settings, totals, errors, how many files were undone, and, when asked, file changes. `dataman history undo ID [--group N]... [--file PATH]...` creates a saved undo plan. `--on-clash skip|rename` chooses what happens when the original path is occupied. `--no-later` leaves later operations out. `history prune` is rejected as not yet available.

`--json` writes English JSON. Progress goes to stderr. `NO_COLOR` is respected; this revision does not emit colour. Exit codes: 0 success, 1 error, 2 bad usage, 3 finished with some files skipped, 4 needs attention, 5 needs approval, 130 interrupted.

Every stats, find and history run, including a rejected prune, is one `operation` row in `journal.db`. If the journal cannot start a read-only command, the command continues with a warning.

## Undo

Undo never changes the disk by itself. `history undo` builds a plan of kind `undo`. The user reviews it, approves it, and commits it through the same plan engine. The undo gets its own history entry, so an undo can itself be undone.

A whole command, one group, or single files can be undone. Later operations that changed the same files are added first and marked. Each file is shown as ready, needing a choice, or not possible. An edited file is moved back with the edits. A file moved outside dataman is found by identity, then by hash. The engine never overwrites: a clash is skipped, or the file is restored beside the occupying name. A folder that gained other files is kept.

Rename, hard link, copy across volumes, trash, create folder, remove empty folder and write patch can be reversed. Permanent deletion and emptied trash can be undone only when an identical copy remains; the copy restores the name, dates and permissions. Drive-not-connected files stay undoable for later. After a crash, resume of an undo commit matches an uninterrupted run. Crash tests kill the real `dataman` process before and after every journal write and file change of a small rename-and-trash undo. The CLI commit and undo crash tests run one at a time. Setup for the undo crash test creates, commits and approves in process; each counted step still kills the real `dataman` undo commit, resumes, and matches an uninterrupted CLI run.

## Exact and near dedupe

`dataman deduplicate [PATH]...` refreshes the catalog unless `--use-existing-catalog` is set, finds byte-identical files, and saves a plan of kind `deduplicate`. It does not change disk files. `--near` also finds near-duplicates. `--types` keeps MIME types or prefixes. `--remove trash|delete` chooses how extra copies leave. `--delete-all` needs `--confirm-delete-all`. `--allow-application` lets application files be changed.

Near-duplicates need two agreeing signals: the type-specific hash plus dimensions, duration, character count or raw similarity. Comparison stays inside one type and a similar size. Sets are built around one keeper, so a file joins a set only when it matches that keeper. A match between A and B and between B and C does not put A with C unless A also matches the keeper. Near-duplicate sets are listed with a preview and, for text, a diff. Near-identical text or documents are patched when the built patch saves at least 50% and at least 4 KB. Similar photos and audio suggest no removal; a patch is offered when it saves enough. Sensitive files are never previewed or patched. Video stays for PR 22.

PDQ match limit is 31 and quality below 50 is skipped. Chromaprint covers WAV and FLAC. MinHash overlap of 0.8 is the text limit. PDF pages contribute the strings drawn by `Tj` and `TJ`. The `pdf` crate and its dependencies stay inside the allowed licences: MIT, Apache-2.0, Unicode-3.0 and Zlib. HEIC is decoded to pixels and hashed like any other picture. The default decoder is heifer; heif-oxide is the fallback. `--no-default-features` leaves HEIC out. Damaged HEIC returns an error and does not crash.

Hard links that share a device and file identity are one copy, not duplicates. Symlinks are never followed. Online-only cloud files stay metadata only and are never opened. Empty files are listed separately and are never treated as duplicates. Sensitive files, system files, and copies that all sit inside a project folder are kept. Application files stay unless `--allow-application` is set. The keeper is chosen in this order: inside a project folder, outside Downloads, Desktop and temp folders, no `copy` or `(1)` in the name, then oldest.

Each extra identity becomes a trash or delete change with the keeper path. Commit still refuses to remove a duplicate unless the keeper is confirmed. Permanent delete hashes both copies again. After commit, `history undo` can restore a trashed copy, or restore a permanent delete from the surviving identical file.

Crash tests kill the real `dataman` process before and after every journal write and file change of a small exact-dedupe commit, then resume and match an uninterrupted tree. Those tests pin the two copies' modification times so the oldest-file keeper stays the same across independent trees. The CLI commit, undo and dedupe crash tests share a nextest group with one thread.

## Patches

`dataman patch create ORIGINAL KEEPER` builds the patch first, test-restores it, and shows the real saving. It saves a plan of kind `deduplicate` that writes the patch and then trashes or deletes the original. `--force` skips the 50% and 4 KB thresholds. `dataman patch restore PATCH` saves a plan of kind `patch_restore`. `dataman patch verify [PATCH]` and `dataman patch list` are read-only. Changing commands only create a plan.

A `.patch` file holds a readable header plus the difference: the original's name, relative path, size, hash, times and mode, and the keeper's hash and relative path. Restore works without the database. The patch is written only after a test restore matches the original hash. Where the filesystem can clone files (APFS, btrfs, XFS, ReFS), a clone of the keeper is stored beside the patch as `NAME.patch.keeper`. Where it cannot, create, list, verify, history and the review screen show: "If you edit or delete the kept file, this one can't be restored." A file with dependent patches cannot be removed until those patches are restored or dropped. Sensitive files are never suggested for patching. Patch writes go through the plan engine. Crash tests kill the real `dataman` process before and after every journal write and file change of a small patch commit, then resume and match an uninterrupted tree. Those CLI crash tests share the one-thread `cli-crash` group.

The TUI review screen uses `P` to build a patch plan for the selected near-duplicate set.

`dataman organize PATH --scheme NAME` refreshes the catalog, matches user rules then built-in rules, and saves a plan. It never needs a model server. `--provider` is ignored in this revision. `--clash` picks number, date, month, date_time, original_folder, content_code or no_rename. A name changes only for a real clash. The file already at the destination keeps the plain name; otherwise the oldest, then the full path. Dates use the date taken, else the modified date. `.tar.gz` stays whole. Companion files such as `.xmp` sidecars, subtitles and Live Photo pairs follow the main file. Project folders move as one unit: `.git` and the other always-signs, Makefile only with a second sign, outermost wins, and home, Desktop, Documents, drive roots and picked folders are never units. A picked folder inside a project is left alone. Git worktrees, virtual environments and Lightroom catalogs are warned about first. `organize.units` overrides detection.

On one volume with hard links, commit creates a hidden `.dataman-stage-*` folder, hard-links each file there, moves the staged name into place, then removes the old name. Units and cloud folders are renamed, because folders cannot be hard-linked and cloud hard links can duplicate uploads. Without hard links, same-volume files are renamed. Across volumes, commit copies, verifies the hash, then removes the original, and only with `--allow-cross-volume`. Online-only files may move only inside their synced folder. A clash that appears during commit is held back with a suggested name. Staging folders are excluded from the catalog. Crash tests kill the real `dataman` process before and after every journal write and file change of a small organize commit, then resume and match an uninterrupted tree.

`dataman scheme list|show|new|validate` manage built-in `os` and `topic` schemes and saved JSON schemes. Built-in folder names follow the UI language. `scheme suggest` is not in this revision.

Left for later: live catalog (PR 21), reading inside archives (PR 18), consolidate (PR 19), classifiers (PR 17), video (PR 22).

## Plan engine

One engine owns plan, review, approve, commit, pause, resume and abandon. Tests and later wizards create a plan with explicit changes. This revision ships `history undo`, `deduplicate`, `patch` and `organize` as user features. It does not ship `consolidate`. The engine can commit rename, hard link, copy across volumes, trash, permanent delete, create folder, remove empty folder, remove old name, write patch, restore from trash, restore copy and restore patch.

Approval stores a SHA-256 digest of the exact plan: id, revision, kind, config, and each change's sequence, kind, rejected flag, paths, identity, size, times, hash, keeper and dependency. Any later edit bumps the revision and cancels unused approvals. Out-of-date and waiting flags other than rejected are left out of the digest, so one changed file does not cancel approval of the rest.

`dataman plan commit ID` asks for confirmation on a terminal. Scripts pass `--approve-digest DIGEST`. A digest that does not match the current plan is refused. Commit needs a matching approval. There is no change without that approval. The engine never overwrites. A duplicate is not removed unless the keeper is confirmed. System files are never changed. The data folder, `.dataman` and staging folders are excluded.

Temporary folders, including Windows `AppData\Local\Temp`, are not treated as application files. Commit takes `commit.lock`. Changes run in batches of up to 256. Before each change the engine rechecks identity, size, times and hash when anything looks different. It journals the old state and `started`, flushes, applies the change, then records `done`. Copy across volumes copies, verifies the hash, then removes the original. After a crash, resume checks the disk for every started change and trusts what is on disk. Crash tests set `DATAMAN_TEST_CRASH` so the `dataman` process is killed before and after every journal write and file change, then resume and match an uninterrupted run. One finished run records the step count; each counted step is then killed on its own. On Windows the kill ends the process at once and does not wait for Windows Error Reporting. On Linux the kill clears the dumpable flag first, so a piped core handler such as `systemd-coredump` cannot hold the abort open. Store open checks a recorded pid with `OpenProcess` instead of `tasklist`. Crash tests set `DATAMAN_TEST_TRASH` to a folder under the isolated home so Windows does not share one Recycle Bin across every kill. The journal is backed up after a commit that changed files, not after every finished change, so those kill-and-resume runs stay inside the existing test time limits. The CLI commit crash test prepares one home, recreates that file tree, copies the journal, rewrites the copied paths and file snapshots, then kills the real `dataman` process. The undo, dedupe, patch and organize crash tests copy a prepared home the same way, so catalog and plan setup run once. Relocate opens the journal without the catalog. CLI homes live in the OS temp folder, which the app accepts for a data folder, and each home is deleted when that run finishes, so a later hook run does not inherit a crowded temp folder. Crash-test workers keep those homes until the crash test ends, so one worker does not delete a folder while another worker is still starting `dataman`. The CLI commit, undo, dedupe, patch and organize crash tests share a nextest group with one thread, so they do not run together.

From just before the pre-commit refresh until commit ends, the engine watches the folders a plan touches. Watching needs no admin rights: it polls directory listings. An outside change marks the item out of date. Watch tests cover files edited, moved, added or deleted during review: the affected item is held back and the rest still run. The engine ignores its own change only when it matches a started change and the recorded new state. Lost events fall back to the recheck. `--no-watch` and `plan.watch_folders` turn watching off. New files that appear are left alone and reported as not in the plan.

Every plan operation is one `operation` row in `journal.db`. Exit codes: 0 success, 1 error, 2 bad usage, 3 finished with some files skipped, 4 needs attention, 5 needs approval, 130 interrupted.

## TUI

`dataman` with no arguments opens the TUI. Home lists Catalog, Deduplicate, Organize, Consolidate, Stats, History and Plans, plus unfinished work and catalog age. Consolidate is shown as unavailable. Deduplicate walks folders, exact copies, types, trash or delete, then builds a plan. Organize walks folders, scheme, clash style, destination and a summary, then builds a plan. Review lists each set or move. `a` approves and `c` commits. History lists operations; Enter opens one, and `U` creates an undo plan. Plans lists saved plans; `a` or Enter approves the selected plan. Every screen has key hints, `?` for help and `Esc` to go back. The mouse is optional. Light, dark and 16-colour themes use one accent colour. Selection, unavailability and errors also use markers such as `>`, `[unavailable]` and `!`, so meaning is never carried by colour alone. Control characters in names are escaped. The layout works from 80 by 24.

The catalog wizard walks folders, devices, analysis, archives, system and app content, live mode and a summary, then runs. Live mode is shown as not available yet. Answers are saved at every step and restored when unfinished wizard work is resumed. After a crash the terminal is restored, and the next start offers to resume unfinished catalog work, wizard answers or a saved plan. Numbers on the TUI follow the language.

Progress shows files, bytes, speed, time left, current file, waiting devices and errors, with pause. During listing the screen shows a count, not a time guess. After 30 seconds of a stuck read the user can keep waiting, skip the file or skip the device.

The UI thread only handles input and draws. Commands go through a bounded queue; a full queue shows busy. Progress `p` pauses through an atomic flag and never waits on a catalog lock. Review `p` queues a patch plan; the session thread builds that plan. `dataman-tui` must not depend on the store, platform, analyze or SQLite crates. `crates/dataman-tui/clippy.toml` bans blocking calls there, and `cargo xtask check` also scans the crate for those calls. Both checks run in CI.

The UI stall test hangs the file layer and keeps keys moving. It draws the hung screen once, then fails if a key takes over 100 ms to show, or if quitting takes over 2 s. The same bound covers review `p`. Nextest runs the stall tests alone, so the 100 ms bound measures the UI while crash tests are not occupying the machine.

## Planned crate layout

Later pull requests add the remaining crates below. Front ends hold no logic. All file access goes through a `FileSystem` trait in `dataman-platform`. Only that crate may use `unsafe`.

```text
crates/
  dataman/            the binary: CLI parsing, starts TUI or MCP
  dataman-tui/        screens and wizards; no access to files or databases
  dataman-mcp/        MCP server (the only tokio user)
  dataman-engine/     catalog, devices, stats, find, history, undo, exact and near dedupe, patches, organize, and the plan engine now; later consolidate, classifiers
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

`cargo xtask check` already rejects a workspace member that is not on this list, and rejects a `dataman` dependency on `xtask`. The same check forbids `dataman-tui` from depending on the store, platform, analyze or SQLite crates, and rejects blocking calls in that crate.

## Safety rules that later crates must keep

- Nothing on disk changes until the user approves a saved plan.
- Each change is recorded before it happens, so a crash can be resumed and most changes can be undone.
- The engine never overwrites, never removes a duplicate unless the keeper is confirmed, and never changes system files.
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

`cargo xtask verify-hook` clones the repository into a temporary folder, so that clone starts with an empty `target/hook-target`. After `dataman-tui` added ratatui and crossterm, a cold Windows compile of that directory no longer fits in the five-minute hook limit. The self-test therefore compiles the clone's staged snapshot into `target/hook-target` first, using the same paths the hook uses. The timed hook still runs format, Clippy, the full build, nextest and doc tests. The five-minute limit is unchanged.

The later self-test commits capture the hook output. `cargo-nextest` and each test run in their own process groups, and nextest holds the captured stderr pipe. The capture therefore reads those pipes while the commit runs, and after the commit exits it stops leftover descendants so a pipe held by nextest cannot stall the self-test. The deadline still applies while that output is collected. Windows lists processes with `NtQuerySystemInformation`, and matches each recorded pid to its start time before killing it. A reused pid is left alone. The scan does not start PowerShell and does not take a Toolhelp snapshot.

## CI

Every pull request runs:

- format, Clippy with warnings as errors, and a missing-docs check
- `cargo deny` for licences and advisories. Allowed licences are MIT, Apache-2.0, Unicode-3.0 and Zlib. Zlib is required by `foldhash`, which `ratatui` uses.
- `cargo xtask check` for crate boundaries, translations, the TUI blocking-call scan, fuzz targets and the `ARCHITECTURE.md` rule
- build, `--version` and tests on Linux x64 and arm64 (static musl), macOS x64 and arm64, and Windows x64 and arm64
- ignored analysis benchmarks on Linux x64, which fail if throughput drops below 1 MB/s
- preview release binaries of `dataman` for the six targets, kept as CI artifacts
- `cargo xtask verify-hook` on Linux, macOS and Windows, which confirms that a broken staged commit is blocked and that unstaged breakage does not block a good index. The self-test warms the clone's `target/hook-target` before the timed hook. Linux and Windows use separate hook jobs. The macOS self-test runs on the `macos-15-intel` build job, because extra Apple Silicon jobs in this repository were cancelled after GitHub never assigned a hosted runner.

The translation check now enforces the three Fluent files. Fuzz targets are not in this revision. That check passes until the crate that owns them lands.

Linux CI builds are static musl. Bundled SQLite is compiled with the musl toolchain on those jobs. The platform tests are the same suite on Linux, macOS and Windows.

## Releases

CI builds a preview `dataman` binary for each of the six targets and keeps the artifacts. There is no release workflow and no version tag in this revision. The planned release targets are static musl on Linux, and native builds on macOS and Windows, each for x64 and arm64.
