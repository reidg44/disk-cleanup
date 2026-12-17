# Status

## Resume here

Next ticket: #7, "Find app caches, never pre-ticked" (its blocker #6 is
closed). Then #9 (macOS permission for protected folders, `ready-for-human`).
Start with the `next-ticket` skill, or run `gh issue view 7` first.

## Where things stand

- `disk-cleanup scan` finds build artifacts and large files under the scan
  roots (config `roots`, or `--root`), unopened downloads in `~/Downloads`
  (`src/large_file.rs`), and tool caches at known locations
  (`src/tool_cache.rs`, plus the config's `tool_caches`), with reclaimable
  sizes, or JSON with `--json`. A tool cache whose owner runs is in use
  (`src/owner.rs`, one `ps` snapshot).
- `disk-cleanup clean` in a terminal opens the picker (`src/picker.rs`),
  a line-based numbered checklist grouped by clutter kind. In-use rows are
  greyed out and refuse ticks. Large files sit last, in "Large files, not
  rebuildable", never pre-ticked and skipped by "a". Without a terminal, or
  with `--no-picker`, it's a dry run; `--trash` trashes the pre-tickable set
  (never a large file). Both trash paths go through `trash_and_report` in
  `src/main.rs`.
- Large-file thresholds: config `large_file_min` (1 GB), `stale_download_min`
  (100 MB), `stale_download_days` (90). Sizes take bytes or `"500 MB"`
  (decimal units). The threshold compares reclaimable size, so a hardlinked
  file counts as 0.
- v1 plan: parent issue #1.

## Notes for the next slices

- #7 (app caches): reuse `ToolCache`/`find` and `OwnerCheck` shapes from
  `src/tool_cache.rs`; app caches are never pre-ticked (`plan::plan`).
  App owners on macOS are app bundles: match on what `ps -A -ww -o args=`
  shows, normalized by `owner::normalize`. Put `AppCache` before
  `LargeFile` in `ClutterKind` (the picker's group order) and decide its
  `is_rebuildable` (yes, per the glossary).
- New `ClutterKind`: `plan::plan` won't compile until its pre-tick rule is
  written; add its `label` and `group_title` in `src/scan.rs`.
- `ScanReport::drop_inside_tool_caches` drops build artifacts and large files
  inside tool caches; extend it if app caches can hold either.
- The picker is line-based, not raw mode: Esc works only as Esc then Enter.
- Open questions from #8's review: macOS may not update atime on open, so
  "unopened" may miss some files (Spotlight's last-used date is an
  alternative); `--root` still checks `~/Downloads`.
- Possible follow-ups: npm's `cache=` in `.npmrc` isn't read; Linux
  per-disk Trash (ADR 0003, Considered Options).
- A scan of `~/projects` plus `~/Downloads` takes about 25 s in a debug
  build.

## Suggested skills

`next-ticket`, `tdd`.
