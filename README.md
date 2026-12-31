# dataman

<p align="center">
  <img src="LOGO.svg" alt="dataman logo" width="96" height="96">
</p>

dataman catalogs files, finds duplicates and reorganizes folders. It will run as a TUI by default, as a CLI, or as a local MCP server.

Nothing on your disk changes until you approve a saved plan. Each change is recorded before it happens, so a crash can be resumed and most changes can be undone.

This repository currently contains the project foundation plus core types, exact path handling, the OS data folder and versioned JSON config. Catalog, deduplicate, organize and the other commands land in later pull requests.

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

The `catalog` command is not in this build yet. After it lands, a first run will look like:

```text
dataman catalog ~/Documents
```

Until then, the binary only answers `--version` and `--help`:

```text
dataman --version
dataman --help
```

## Common tasks

Later pull requests add `stats`, `find`, `deduplicate`, `organize` and `consolidate`. Changing commands will only create a plan. You review it, approve it, then commit it.

## History and undo

Every operation will be recorded. `dataman history` will list them, and `dataman history undo` will reverse a command, a group or single files when that is still possible.

## MCP

A local MCP server will start with `dataman mcp`. The access level is chosen at launch and defaults to the lowest level.

## Languages

The TUI and the CLI's readable output will ship in English, French and Spanish. Command names, `--help`, JSON, logs and MCP stay in English.

## ffmpeg

Video comparison will use ffmpeg when it is installed. If it is missing, dataman will offer to install a pinned portable build.

## Privacy

Catalog data stays in the OS application-data folder: `~/Library/Application Support/dataman` on macOS, `$XDG_DATA_HOME/dataman` (normally `~/.local/share/dataman`) on Linux, and `%LOCALAPPDATA%\dataman` on Windows. Optional AI servers will see file metadata, never file contents. A damaged `config.json` is reported and left unchanged.

## HEIC

HEIC photos use HEVC, which is covered by patents in some countries. The decoder's open-source licence does not grant patent rights. A later build option will leave HEIC support out.

## Licence

MIT. See [LICENSE](LICENSE).
