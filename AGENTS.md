# AGENTS.md

## Purpose

`disk-cleanup` is a Rust CLI that finds and reclaims disk space (caches, build
artifacts, clutter). It deletes user files, so safety comes first.

## Commands

- `just build` / `just release`: build
- `just run -- <args>`: run
- `just test`: tests
- `just lint`: `cargo fmt --check` + `cargo clippy --all-targets -D warnings`
- `just check`: lint + test (run before reporting done)

## Conventions

- Rust edition 2024. Lints live in `Cargo.toml` (`[lints]`): clippy `pedantic`
  on, `unsafe_code` forbidden, `missing_docs` warns.
- Git hooks: prek + betterleaks (`.pre-commit-config.yaml`). Never
  `pre-commit install`, never gitleaks.
- No dev server, so no port is reserved.

## Gotchas

- Any code path that deletes files must default to dry-run and move to Trash
  rather than hard-delete, unless the user passes an explicit flag.
- Tests that touch the filesystem must use a temp dir, never real user paths.
