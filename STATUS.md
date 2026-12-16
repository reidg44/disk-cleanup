# Status

## Resume here

Next ticket: #5, "Interactive picker for clean" (its blocker, #4, is closed).
Start with the `next-ticket` skill, or run `gh issue view 5` first.

## Where things stand

- `disk-cleanup scan` finds build artifacts under the scan roots (config
  `roots`, or `--root`) and prints reclaimable sizes, or JSON with `--json`.
- `disk-cleanup clean` is a dry run; `clean --trash` moves the build
  artifacts of dormant projects to the Trash and appends to `history.jsonl`.
  How each OS trashes: ADR 0003.
- v1 plan: parent issue #1. Remaining slices, in blocker order:
  #5 picker → #6 tool caches, #8 large files → #7 app caches.

## Notes for the next slices

- #5: `clean` already accepts `--no-picker` (currently what every run does).
  Pre-ticked = `plan::plan(...).to_trash`; trash the confirmed selection with
  `plan::trash_candidates`, the same path as `--trash`.
- #6/#7/#8: `plan::plan` matches on `ClutterKind` exhaustively, so a new kind
  won't compile until its pre-tick rule is written there. New config keys go
  in `KNOWN_KEYS` in `src/config.rs`.
- Possible follow-up: Linux per-disk Trash (`$topdir/.Trash-$uid`) with the
  same rename-only move (ADR 0003, Considered Options).
- A full scan of `~/projects` takes about 40 s in a debug build.

## Suggested skills

`next-ticket`, `tdd`.
