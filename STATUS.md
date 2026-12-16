# Status

## Resume here

Next ticket: #8, "Find large files in a not-rebuildable section" (blockers #3
and #5 are closed). Then #7 (app caches), now unblocked by #6.
Start with the `next-ticket` skill, or run `gh issue view 8` first.

## Where things stand

- `disk-cleanup scan` finds build artifacts under the scan roots (config
  `roots`, or `--root`) and tool caches at known locations
  (`src/tool_cache.rs`, plus the config's `tool_caches`), with reclaimable
  sizes, or JSON with `--json`. A tool cache whose owner runs is in use
  (`src/owner.rs`, one `ps` snapshot).
- `disk-cleanup clean` in a terminal opens the picker (`src/picker.rs`),
  a line-based numbered checklist grouped by clutter kind. In-use rows are
  greyed out and refuse ticks. Without a terminal, or with `--no-picker`,
  it's a dry run; `--trash` trashes the pre-tickable set. Both trash paths
  go through `trash_and_report` in `src/main.rs`, and `trash_candidates`
  re-checks owners just before trashing.
- v1 plan: parent issue #1.

## Notes for the next slices

- #7 (app caches): reuse `ToolCache`/`find` and `OwnerCheck` shapes from
  `src/tool_cache.rs`; app caches are never pre-ticked (`plan::plan`).
  App owners on macOS are app bundles: match on what `ps -A -ww -o args=`
  shows, normalized by `owner::normalize`.
- #8 (large files): irreplaceable rows need a separate picker section and
  are never pre-ticked; `ClutterKind` order sets the picker's group order.
- New `ClutterKind`: `plan::plan` won't compile until its pre-tick rule is
  written; add its `label` and `group_title` in `src/scan.rs`.
- The picker is line-based, not raw mode: Esc works only as Esc then Enter.
- Possible follow-ups: npm's `cache=` in `.npmrc` isn't read; Linux
  per-disk Trash (ADR 0003, Considered Options).
- A full scan of `~/projects` takes about 40 s in a debug build; the real
  tool caches here (7.7 GB) measure in about 9 s.

## Suggested skills

`next-ticket`, `tdd`.
