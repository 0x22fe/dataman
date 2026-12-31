# dataman

dataman is a Rust file manager with a TUI, CLI and local MCP server. It catalogs files, finds duplicates and reorganizes folders. Nothing on disk changes until the user approves a saved plan.

This repository is built as a sequence of pull requests. The current plan is in `docs/IMPLEMENTATION_PLAN.md`. The living specification is `ARCHITECTURE.md`.

## Always update ARCHITECTURE.md

When the code changes, always update `ARCHITECTURE.md` in the same change. CI fails if crates, `xtask` or the workspace `Cargo.toml` change and `ARCHITECTURE.md` does not.

## Setup

```text
cargo xtask setup
```

This points Git at `.githooks/`, installs the pinned prebuilt test runner after checking its checksum, and fetches workspace crates so the offline commit hook can run. Run it once per clone, on every OS.

## Checks

The commit hook runs formatting, Clippy, the full build and the full test suite on the staged snapshot, and stops at 5 minutes. Do not skip it except in an emergency; CI still requires the same checks.

Before you open a pull request:

```text
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo nextest run --workspace
cargo test --workspace --doc
cargo xtask check
```

## Code

- Document every public type and function.
- Keep `unsafe` out of every crate except `dataman-platform`, once that crate exists.
- Front ends call the engine; they do not open databases or touch user files.
- Add tests with every change, including edge cases.
- User-facing text ships in English, French and Spanish. Add every new message to all three Fluent files.

## Docs

- `README.md` is the user guide.
- `ARCHITECTURE.md` is the living specification.
- `docs/IMPLEMENTATION_PLAN.md` is the approved build plan.
