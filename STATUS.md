# Status

## Resume here

No `ready-for-agent` ticket is open. Next: #9 (macOS permission for
protected folders, `ready-for-human`), then whatever is left under the v1
parent #1. Run `gh issue view 9` first, or `backlog-grooming` to shape new
tickets.

## Where things stand

- `disk-cleanup scan` finds build artifacts and large files under the scan
  roots (config `roots`, or `--root`), unopened downloads in `~/Downloads`
  (`src/large_file.rs`), tool caches at known locations
  (`src/tool_cache.rs`, plus the config's `tool_caches`), and app caches,
  one per folder in `~/Library/Caches` or `~/.cache` (`src/app_cache.rs`,
  plus the config's `app_caches`), with reclaimable sizes, or JSON with
  `--json`. A cache whose owner runs is in use (`src/owner.rs`: one `ps`
  snapshot, plus `lsappinfo list` on macOS for app names and bundle ids;
  names compare in lower case).
- App cache owners come from the folder name: the whole name, plus its last
  dot-part for a bundle id (`com.spotify.client` → `client`). App caches skip
  every tool cache location, and folders that can't be read are skipped and
  counted (tool caches too, in the shared `find_caches`).
- `disk-cleanup clean` in a terminal opens the picker (`src/picker.rs`),
  a line-based numbered checklist grouped by clutter kind. In-use rows are
  greyed out and refuse ticks. App caches and large files are never
  pre-ticked and "a" skips them (`ClutterKind::ticked_by_all`). Without a
  terminal, or with `--no-picker`, it's a dry run; `--trash` trashes the
  pre-tickable set (never an app cache or large file). Both trash paths go
  through `trash_and_report` in `src/main.rs`.
- Large-file thresholds: config `large_file_min` (1 GB), `stale_download_min`
  (100 MB), `stale_download_days` (90). Sizes take bytes or `"500 MB"`
  (decimal units). The threshold compares reclaimable size, so a hardlinked
  file counts as 0.
- v1 plan: parent issue #1.

## Notes for the next slices

- On this Mac the scan lists about 216 app caches (9 GB), most tiny. A
  minimum size for app caches, or folding small ones, would make the picker
  shorter.
- Linux app-cache owners match the folder name only: `google-chrome` or
  `mozilla` won't match the running `chrome` or `firefox`. macOS
  `com.apple.*` daemons that `lsappinfo` doesn't list match only if the
  bundle id's last part is the daemon's process name.
- A config `app_caches` path inside `~/Library/Caches/<app>` hides that whole
  app folder (the overlap rule keeps the config entry).
- New `ClutterKind`: `plan::plan` won't compile until its pre-tick rule is
  written; add its `label`, `group_title`, `ticked_by_all`, and `is_cache` in
  `src/scan.rs`.
- The picker is line-based, not raw mode: Esc works only as Esc then Enter.
- Open questions from #8's review: macOS may not update atime on open, so
  "unopened" may miss some files (Spotlight's last-used date is an
  alternative); `--root` still checks `~/Downloads`.
- Possible follow-ups: npm's `cache=` in `.npmrc` isn't read; Linux
  per-disk Trash (ADR 0003, Considered Options).
- A scan of `~/projects` plus `~/Downloads` takes about 25 s in a debug
  build; app caches add about 10 s.

## Suggested skills

`next-ticket`, `tdd`.
