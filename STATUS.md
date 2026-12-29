# Status

## Resume here

Public and released (2026-12-20): the repo is public, and v0.1.0 is out as
an immutable GitHub release. It has 4 attested archives and SHA256SUMS, and
`brew install reidg44/tap/disk-cleanup` works. The whole pipeline ran end to
end:
- #39 added CI and the release pipeline.
- release-plz opened release PR #40.
- The v0.1.0 release run built, attested and published the archives.
- It opened homebrew-tap PR #1, which Reid approved.
- The app's commits show as verified under the signed-commits rule.

The next release needs no setup: merge the open `chore: release vX.Y.Z` PR,
then approve the tap PR (docs/releasing.md). The tap doesn't allow
auto-merge, so merge that PR after approving it. The app's private key is
still stored as a secret. GitHub's workload federation for apps (Dec 2026
preview) would remove the key, but only for organization-owned apps, and
`reidg44` is a personal account.

No ready tickets are left: v1 through #55 (Docker prune in `clean`'s
picker) is done, and `gh issue list --state closed` has the rest. Next:
`/reidg44-skills:generate-ideas` or `/reidg44-skills:new-ticket` for the
next piece of work, then `/reidg44-skills:next-ticket`.

## Where things stand

- `disk-cleanup scan` finds build artifacts and large files under the scan
  roots (config `roots`, or `--root`), unopened downloads in `~/Downloads`
  (`src/large_file.rs`), tool caches at known locations
  (`src/tool_cache.rs`: Cargo, Homebrew, uv, pip, bun, npm, Go's module and
  build caches, pnpm, yarn, and on macOS Xcode's DerivedData; plus the
  config's `tool_caches`), and app caches,
  one per folder in `~/Library/Caches` or `~/.cache` (`src/app_cache.rs`,
  plus the config's `app_caches`), with reclaimable sizes, or JSON with
  `--json`. A cache whose owner runs is in use (`src/owner.rs`: one `ps`
  snapshot, plus `lsappinfo list` on macOS for app names and bundle ids;
  names compare in lower case).
- App cache owners come from the folder name: the whole name, plus its last
  dot-part for a bundle id (`com.spotify.client` → `client`). On Linux,
  `LINUX_OWNERS` in `src/app_cache.rs` adds process names for folders that
  don't match their app (`mozilla` → `firefox`, `thunderbird`). App caches skip
  every tool cache location, and folders that can't be read are skipped and
  counted (tool caches too, in the shared `find_caches`).
- `disk-cleanup clean` in a terminal opens the full-screen picker
  (`src/tui.rs` on top of `Picker` in `src/picker.rs`): groups by clutter
  kind, a Details box, a confirm dialog where only `y` trashes, and a help
  screen on `h` (colors and keys; any key but Ctrl-C only closes it). In-use
  rows can't be ticked. App caches and large files are never pre-ticked and
  "a" skips them (`ClutterKind::ticked_by_all`). Without a terminal, or with
  `--no-picker`, it's a dry run; `--trash` trashes the pre-tickable set
  (never an app cache or large file). Both trash paths go through
  `trash_and_report` in `src/main.rs`, after the picker has restored the
  terminal. Ctrl-C while trashing finishes the candidate in progress, lists
  the rest as not reached, and exits non-zero (`src/interrupt.rs`).
- While scanning, a terminal's stderr shows one progress line (phase,
  folders read, current folder; `src/progress.rs`), cleared when the scan
  ends. Not with `--json` or a piped stderr. The scan reports through
  `progress::phase`/`folder`; a new walk or measuring loop should too.
- macOS permission (`src/permission.rs`): before a scan first reaches
  Desktop, Documents, or Downloads in a terminal, one notice line on stderr
  (marker `permission-notice-shown` in the state folder; piped runs print it
  but leave no marker). Denied folders (`EPERM` only, `ScanReport::denied`)
  are listed after `scan`'s results, five then "and N more"; in a terminal
  `scan` offers to open Full Disk Access (`open` with
  `FULL_DISK_ACCESS_URL`) and to rescan (a full rescan). `scan --json` is
  `{"candidates": [...], "skipped": [...]}` on every OS.
- App caches under `app_cache_min` (10 MB) are hidden, with one "Hid N app
  caches" line in human output; config-added ones are always listed.
- Large-file thresholds: config `large_file_min` (1 GB), `stale_download_min`
  (100 MB), `stale_download_days` (90). Sizes take bytes or `"500 MB"`
  (decimal units). The threshold compares reclaimable size, so a hardlinked
  file counts as 0.
- v1 plan: parent issue #1.

## Notes for the next slices

- The mouse (#44): `tui::run` turns mouse capture on, and off again on
  every exit (a panic too: `release_mouse_on_panic`). `to_mouse` keeps left
  clicks and the wheel only. `Screen::handle_mouse` maps a click to the
  entry drawn there through `list_inner` (the same layout as
  `draw_list_screen`) and `Screen::top`. `top` is the list's scroll: it
  moves only to keep the cursor in view (`list_top`), so a click never
  scrolls the list under the pointer. Keys scroll that way too now. Clicks
  and the wheel do nothing while a dialog or help is open, or with the
  mouse off (`m`). Shift-click (`Picker::click` with `shift`) ticks from
  the last clicked row (`anchor`, cleared by `remove`) or the cursor. It
  hasn't been checked in Terminal.app or iTerm2, which may keep
  Shift-click for their own selection; the README says Shift ↑↓ does the
  same there. The pty check sends SGR sequences (`\x1b[<0;x;yM`, +4 for
  Shift, 65 for wheel down) and reads the screen with `pyte`
  (`uv run --with pyte`).

- The treemap (#35, #38): `t` in `clean`'s picker sets `Picker::is_treemap`.
  There arrows move between blocks (`treemap::nearest`: the closest center
  on that side, a row counting as two columns), Space ticks with the list's
  rules, Enter confirms, `t`/Esc go back, `h` and Ctrl-C act; other keys do
  nothing (`Screen` also skips `x`). The treemap cursor is the list's
  cursor (`visible()` index): moving onto a block in a collapsed group opens
  the group. The `N more` block takes the cursor (`on_more_block`, list
  cursor unchanged) but not a tick. `Picker::treemap_layout(area)` is the
  one layout for drawing and moving; `Screen::set_screen_size` (event loop,
  before each key) gives the picker the blocks' area, so tests call it too.
  The center rule can feel odd: Up from a tall left block may jump to a
  top-right block whose center is higher. `src/treemap.rs::layout` is
  squarified on half-height units (cells are 2:1) with rounded shared
  edges; sizes too small for a cell fold into one `N more` block that gets
  at least ~2 cells. The list's hint line has three widths (`hint_tiers`:
  91, 77 and 56 columns), each naming `t`; the treemap's is 55 columns
  (cut at narrow widths when a filter prefix shows).
- `cargo-insta` isn't installed here: `INSTA_UPDATE=always cargo test --lib`
  writes changed snapshots; review them with `git diff src/snapshots`.

- Scan records (#34): `src/scan_record.rs` keeps `scans.jsonl` beside
  `history.jsonl`; `remember_scan` in `src/main.rs` records every `scan`
  and `clean` (before the FDA offer and before any trashing) and returns
  the change since the newest record of the same sorted scan roots. Each
  write rewrites the file (via `scans.jsonl.new` + rename), dropping lines
  over 365 days old and lines that don't parse. The FDA rescan isn't
  recorded. The date in "Since last scan (Dec 10)" is UTC (no local-time
  dependency). Growers (#37): each record lists its candidates
  (`candidates`, an `Option` so a line from before #37 reads as `None` and
  gives no growers, rather than every candidate showing as new);
  `SinceLastScan::grew` matches by path, `GROWTH_MIN` 100 MB, top
  `GROWERS_SHOWN` 5. CLI tests write a real 110 MB file: reclaimable size
  counts disk blocks, so a sparse file wouldn't grow anything.

- The scan runs on several threads (#36): `src/pool.rs` drains one shared
  folder queue on `min(CPUs, 8)` threads, each with its own state, merged
  by the caller (`ScanReport::absorb` sorts candidates and denied folders,
  so the merge doesn't depend on order). The walk only collects build
  artifacts; `walk` then measures them all at once with
  `reclaimable::measure_all`, as `find_caches` does with the caches it
  keeps. A pool started inside a worker runs on that worker alone. A home
  scan went from about 40 s to 11.5 s (3.5x), with the same JSON output.
  Tool caches are still measured before app caches (two phases); each
  kind's caches are measured side by side.
- `no_source_file_deletes_permanently` bans the word `unlink` anywhere in
  `src/`, comments and test names included.

- Docker prune (#55, ADR 0004): `src/docker.rs` lists Docker items (build
  cache entries, dangling images) from one `docker system df -v`, and
  deletes the picked ones by ID: `docker builder prune --all --force
  --filter id~=^(…)$`, then `docker image rm`. It lists them again right
  before (drops any now in use) and after (freed = before - after; buildx's
  own total overcounts entries an image shares). Each item is a `Row` in
  `Group::DockerPrune` with `Row::docker` set and a stand-in `Candidate`
  that `Picker::ticked`, the treemap, and `x` skip. Pruning a cache entry
  that others build on silently frees 0 B, so `Picker::set_tick` keeps
  linked ticks together. `tui::run` returns a `Choice` (candidates plus
  `docker_items`). History lines `{"docker_prune":true,...}` don't parse as
  `HistoryEntry`, so `restore` skips them. Separate builders (running
  `buildx_buildkit_*` containers) are read and pruned with `docker exec …
  buildctl`; `--yes` leaves them out (`yes_items`). Tests use `tests/fakes/docker`
  (daemon down unless `FAKE_DOCKER_DF` is set).
- Untrashable space (#33): `src/untrashable.rs`, read only by `scan`
  (`untrashable` in `src/main.rs`, macOS only) and rendered by
  `report::render_untrashable` after the total. Docker's image is looked
  for at its default path only (`DOCKER_DISK_IMAGES`); a custom disk image
  location in Docker Desktop isn't read. iOS backups and simulators are
  later tickets.

- `x` in `clean`'s picker (#31): `Screen` opens the exclude prompt and
  returns `Outcome::Exclude(path)`; `tui::event_loop` calls the `exclude`
  callback `main` passes (`config::add_exclude` on the run's config file)
  and reports back with `Screen::excluded`. The picker's message is a
  `String` now, so errors can say why. A message longer than the window is
  cut at its edge.

- The restore picker (#30): `restore` with no args in a terminal runs
  `pick_and_restore` (`src/main.rs`). `restore::restorable` classifies each
  history path by a dry-run `restore`; `Picker::for_restore` groups by run
  (`Group::Run`, newest 0) and locks rows that can't go back (`Lock`:
  `PATH_TAKEN`, `NOT_IN_TRASH`, `AMBIGUOUS`; `clean` uses `IN_USE`).
  `Purpose` switches the title, hints, dialog, and help wording. Confirming
  calls `restore` with `Which::Paths`, so its never-overwrite checks still
  apply. The hint line picks the wide form only when it fits.

- Free space (#29) is the home disk's `fs4::available_space` (`f_bavail`,
  matches `df`), read in `src/main.rs` (`free_space`) and rendered by
  `report::free_space_line` / `free_after_trash_line`. `scan --json` has
  `free_space` (bytes or `null`): JSON tests should check fields, not the
  whole object.
- Hand-check `clean --trash` with `env -i PATH=/usr/bin:/bin HOME=<temp>`
  and `--root <temp>`: a set `PNPM_HOME` (or any tool cache variable) would
  otherwise point at a real cache.

- Build artifacts live in `BUILD_ARTIFACTS` (`src/scan.rs`). A marker
  starting with `*` matches any file ending with the rest (`*.tf` beside
  `.terraform`). The Details box's reason text is in `tui::reason`; a
  folder-specific rebuild hint (`terraform init`) is matched there by name.

- A tool cache can be never pre-ticked (Xcode's DerivedData):
  `CacheLocation::never_pre_ticked(why)` sets `Candidate::never_pre_ticked`,
  which `plan`, `Candidate::ticked_by_all` (the picker's `a`), the Details
  box (shows `why`), and the dry run's "Left out" line all read. It isn't in
  `scan --json`.
- Homebrew's yarn runs as `node .../yarn.js`; `owner::normalize` strips
  `.js`, so it still matches the owner `yarn`. `go run` shows as `go`.

- macOS `com.apple.*` daemons that `lsappinfo` doesn't list match an app
  cache only if the bundle id's last part is the daemon's process name.
- `--root` still checks `~/Downloads` (open question from #8). Possible
  follow-up: Linux per-disk Trash (ADR 0003, Considered Options).
- A config `app_caches` path inside `~/Library/Caches/<app>` hides that whole
  app folder (the overlap rule keeps the config entry).
- New `ClutterKind`: `plan::plan` won't compile until its pre-tick rule is
  written; add its `label`, `group_title`, `ticked_by_all`, and `is_cache` in
  `src/scan.rs`.
- `clean` shares `scan()` and `ask_for_access` (`src/main.rs`): it lists
  denied folders in every mode, and only picker mode offers Full Disk Access
  and a rescan, whose report then feeds the picker.
- The full-screen picker's state lives in `Picker` (`src/picker.rs`):
  `handle(Key) -> Action`, read through `visible()` (`Entry::Header`/`Row`),
  `cursor()`, `message()`, `filter()`, `is_collapsed()` and `group_stats()`.
  `src/tui.rs` maps crossterm events to `Key` and draws that. Space on a
  group header toggles only the rows the filter shows.
- The Details box has no "last used" date and there is no separate color
  for unopened downloads (#18 asked for both): `Candidate` carries no
  last-used time, and unopened downloads are `LargeFile`s.
- To drive the picker without Terminal.app, run it in a pty (Python
  `os.openpty`, `TIOCSWINSZ` plus `SIGWINCH` to resize) and run `stty -a`
  after it in the same shell to see echo and icanon restored.
- A terminal gets Full Disk Access only after it is quit and reopened, so the
  in-process rescan rarely helps after granting FDA.
- Driving the CLI under `script` with piped input: keep stdin open
  (`(printf 'y\n'; sleep 30) | script ...`) or `script` closes the pty and
  kills a slow step such as the rescan.
- Every macOS trash goes through `NSFileManager` (ADR 0003), into the real
  user's `~/.Trash` even with a temp HOME. A hand check's history (temp
  `XDG_STATE_HOME`) still lets `restore` bring the items back.
- A pty from Python `pty.openpty()` reports width 0 until `TIOCSWINSZ`;
  the progress line falls back to 80 columns. `clean` on the real home
  stops at the Full Disk Access question before the picker, so drive the
  picker in a pty with a temp HOME.
- Where a home scan's time went before #36: #32's comment. Time scans back to back, old and new build interleaved: another
  session's simulator tests can double a run (check `uptime` first).

## Suggested skills

`next-ticket`, `tdd`.
