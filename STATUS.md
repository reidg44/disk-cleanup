# Status

## Resume here

Next ticket: #6, "Find tool caches and skip ones in use" (blockers #3 and #5
are closed). Then #8 (large files), then #7 (app caches).
Start with the `next-ticket` skill, or run `gh issue view 6` first.

## Where things stand

- `disk-cleanup scan` finds build artifacts under the scan roots (config
  `roots`, or `--root`) and prints reclaimable sizes, or JSON with `--json`.
- `disk-cleanup clean` in a terminal opens the picker (`src/picker.rs`):
  a line-based numbered checklist grouped by clutter kind, then
  "Trash N candidates, <size>? [y/N]". Without a terminal, or with
  `--no-picker`, it's a dry run; `--trash` skips the picker and trashes the
  pre-tickable candidates. Both trash paths go through `trash_and_report` in
  `src/main.rs`. How each OS trashes: ADR 0003.
- v1 plan: parent issue #1.

## Notes for the next slices

- #6/#7/#8: `plan::plan` matches on `ClutterKind` exhaustively, so a new kind
  won't compile until its pre-tick rule is written there. Add its
  `group_title` in `src/scan.rs`. The picker sorts groups by the
  `ClutterKind` variant order, so declare new kinds in the order they
  should appear.
- In-use rows (#6, #7) and irreplaceable rows (#8) need new picker state:
  `Row` today is only candidate + ticked. In-use rows must refuse a tick.
- The picker is line-based, not raw mode: Esc works only as Esc then Enter;
  arrow keys get a "don't work here" message. A raw-mode picker would be a
  new ticket.
- Possible follow-up: Linux per-disk Trash (`$topdir/.Trash-$uid`) with the
  same rename-only move (ADR 0003, Considered Options).
- A full scan of `~/projects` takes about 40 s in a debug build.

## Suggested skills

`next-ticket`, `tdd`.
