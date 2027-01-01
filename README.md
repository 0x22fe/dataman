# dataman

<p align="center">
  <img src="LOGO.svg" alt="dataman logo" width="96" height="96">
</p>

dataman catalogs files, finds duplicates and reorganizes folders. It will run as a TUI by default, as a CLI, or as a local MCP server.

Nothing on your disk changes until you approve a saved plan. Each change is recorded before it happens, so a crash can be resumed and most changes can be undone.

This repository currently contains the project foundation, core types, exact path handling, the OS data folder, versioned JSON config, compressed logs, crash reports, English, French and Spanish text, the catalog and history databases, the per-OS file layer, the worker layer that analyzes files in one read pass, the `catalog`, `devices`, `stats`, `find`, `history`, `history undo`, `deduplicate`, `patch`, `organize`, `scheme` and `plan` commands, the plan engine, and the TUI shell. Later commands land in later pull requests.

## Install

Release binaries are not published yet. Build from source with the pinned toolchain:

```text
git clone https://github.com/0x22fe/dataman.git
cd dataman
cargo xtask setup
cargo build --release
./target/release/dataman --version
```

You need [Rust 1.101.0](https://rustup.rs/) or a rustup install that honours `rust-toolchain.toml`. `cargo xtask setup` installs the commit hook and a pinned prebuilt test runner, and fetches crates so later commits can run offline.

When releases exist, unsigned binaries will be published for x64 and arm64 on Linux, macOS and Windows. Browser downloads of unsigned macOS builds are blocked; a `curl` install avoids that. Windows SmartScreen warns on unsigned files.

## First catalog

```text
dataman catalog ~/Documents
dataman devices
```

`dataman catalog` lists names and metadata, then reads file contents once. Unchanged files are skipped on the next run. A killed scan continues with `dataman catalog --resume`. Online-only cloud files are recorded from metadata and are never downloaded. `--archives` defaults to off. `--live` is not available yet. `--metadata-only` records names without reading contents. `--json` writes English JSON.

With no arguments, `dataman` opens the TUI when it is started from a terminal. Home lists Catalog, Deduplicate, Organize, Consolidate, Stats, History and Plans. Consolidate is shown as unavailable. Organize walks folders, scheme, clash style and destination, then builds a plan. Deduplicate builds a plan of exact copies. Plans lists saved plans and can approve one. The catalog wizard collects folders and options, then runs the same catalog as the command. Progress shows files, bytes, speed, time left, the current file, waiting devices and errors, with pause.

```text
dataman
dataman --lang fr
dataman --version
dataman --help
```

## Common tasks

```text
dataman stats ~/Documents --by mime --top 10
dataman find report --mime application/pdf --larger 1M
dataman history --all
dataman history show 1
```

`stats` reads the catalog and reports counts, sizes, space really used, breakdowns, largest files and folders, coverage and errors. Duplicate savings come from hashes already stored. Compression savings are an estimate. `find` searches cataloged names. `history` lists changing operations; `--all` includes catalog, stats, find and other read-only runs. `history undo` creates a plan that reverses a command, a group or single files. `history prune` is not available yet.

```text
dataman plan list
dataman plan show ID
dataman plan approve ID
dataman plan commit ID
dataman plan commit ID --approve-digest DIGEST
dataman plan pause ID
dataman plan resume ID
dataman plan abandon ID
```

A plan is a saved list of file changes. `plan edit` can reject or reopen a change; any edit cancels approval. `plan approve` stores a digest of the exact plan. `plan commit` asks for confirmation on a terminal. Scripts pass `--approve-digest`. `--no-watch` turns off folder watching for that run. The engine never overwrites a file. After a crash, `plan resume` checks the disk and continues.

```text
dataman deduplicate ~/Documents
dataman plan approve ID
dataman plan commit ID
```

`deduplicate` finds byte-identical files and saves a plan. Hard links to one file are not duplicates. Symlinks are never followed. Online-only cloud files stay metadata only. Empty files are listed separately. Disk files stay unchanged until you approve and commit the plan. `--near` also finds near-duplicates of images, audio, text and documents, and shows a preview. Near-identical text or documents are patched when the patch saves at least 50% and at least 4 KB. Similar photos and audio stay listed; a patch is offered when it saves enough. `--remove trash|delete` chooses how extra copies leave. `--use-existing-catalog` skips the refresh.

```text
dataman patch create edit.txt keep.txt
dataman plan approve ID
dataman plan commit ID
dataman patch verify
dataman patch restore edit.txt.patch
```

A patch restores the original bytes exactly. The command builds the patch first and shows the real saving. Where the filesystem cannot clone the kept file, dataman warns: "If you edit or delete the kept file, this one can't be restored." Sensitive files are never suggested for patching. `patch create` and `patch restore` only save a plan.

```text
dataman organize ~/Downloads --scheme os --into ~/Documents
dataman scheme list
dataman plan approve ID
dataman plan commit ID
```

`organize` matches your rules, then the built-in rules, and saves a plan. It works with no model server. Names change only for a real clash. `--clash` picks number, date, month, date_time, original_folder, content_code or no_rename. Project folders move as one unit. On one volume with hard links, commit stages the new names, then removes the old ones. Without hard links it renames. Across volumes it copies, checks the hash, then removes the original, and only with `--allow-cross-volume`. `scheme list|show|new|validate` manage schemes. `scheme suggest` is not available yet.

Build without HEIC:

```text
cargo build --release --no-default-features
```

The TUI home screen also opens Deduplicate, Organize, Stats, History and Plans. A later pull request adds `consolidate`. Those commands only create a plan. You review it, approve it, then commit it.

## History and undo

Every operation is recorded in the history database, and each file change is a linked row. `dataman history` lists them. `dataman history undo ID` creates a plan. Approve and commit that plan to reverse the command. `--group` and `--file` undo part of it. If the disk changed since, dataman skips or restores beside a clash and never overwrites. Permanent deletes and emptied trash can be undone only when an identical copy remains.

```text
dataman history undo ID
dataman history undo ID --group 1 --file PATH
dataman plan approve PLAN
dataman plan commit PLAN --approve-digest DIGEST
```

## MCP

A local MCP server will start with `dataman mcp`. The access level is chosen at launch and defaults to the lowest level.

## Languages

The TUI and the CLI's readable output ship in English, French and Spanish. Choose a language with `--lang en`, `--lang fr` or `--lang es`, or with `ui.language` in the config. Regional tags such as `fr-CA` use French. Command names, `--help`, JSON, logs and MCP stay in English. A native speaker should review the French and Spanish before v1.0.

## ffmpeg

Video comparison will use ffmpeg when it is installed. If it is missing, dataman will offer to install a pinned portable build.

## Privacy

Catalog data stays in the OS application-data folder: `~/Library/Application Support/dataman` on macOS, `$XDG_DATA_HOME/dataman` (normally `~/.local/share/dataman`) on Linux, and `%LOCALAPPDATA%\dataman` on Windows. The rebuildable index is `catalog.db`. History lives in `journal.db`. Logs and crash reports live in the `logs/` folder there. Local logs include file paths and are readable only by you. Optional AI servers will see file metadata, never file contents. A damaged `config.json` is reported and left unchanged. A damaged catalog can be rebuilt by scanning again. A damaged history database is kept, the restored history is compared with the disk as far as file identity allows, and file changes stay stopped until recovery finishes. The data folder is refused on a network drive.

## HEIC

HEIC photos use HEVC, which is covered by patents in some countries. The decoder's open-source licence does not grant patent rights. A build option leaves HEIC support out: `cargo build --no-default-features`.

## Licence

MIT. See [LICENSE](LICENSE).
