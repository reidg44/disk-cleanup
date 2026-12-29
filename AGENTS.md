# AGENTS.md

## Purpose

`disk-cleanup` is a Rust CLI that finds and reclaims disk space (caches, build
artifacts, clutter). It deletes user files, so safety comes first.

## Commands

- `just build` / `just release`: build
- `just run <args>`: run (no `--`: the recipe adds it)
- `just test`: tests
- `just lint`: `cargo fmt --check` + `cargo clippy --all-targets -D warnings`
- `just check`: lint + test (run before reporting done)
- `just screenshots`: regenerate the README's screenshots and GIF
  (`docs/screenshots/`, VHS against a made-up home). Rerun it when the
  picker's look changes.
- CI (`.github/workflows/ci.yml`): `check` runs `just check` on macOS and
  Linux (both required on `main`), plus the prek hooks and a betterleaks
  history scan. Bumping the betterleaks hook `rev` means bumping
  `BETTERLEAKS_VERSION`/`BETTERLEAKS_SHA256` in `ci.yml` too.
- Release: never bump `version` by hand. release-plz keeps a release PR open;
  merging it tags, builds the binaries, publishes the release, and opens a
  formula PR on `reidg44/homebrew-tap` (`docs/releasing.md`, which also has
  the security model: keep app tokens single-repo, made last in their job,
  and out of jobs running unpinned code). Commit subjects become the
  CHANGELOG, so write them for users.

## Conventions

- Rust edition 2024. Lints live in `Cargo.toml` (`[lints]`): clippy `pedantic`
  on, `unsafe_code` forbidden, `missing_docs` warns.
- Git hooks: prek + betterleaks (`.pre-commit-config.yaml`). Never
  `pre-commit install`, never gitleaks.
- No dev server, so no port is reserved.

## Layout

- `src/scan.rs` walks the scan roots (`walk_tree`, shared with
  `src/large_file.rs`, which finds large files and unopened downloads); `src/exclude.rs` holds excludes;
  `src/config.rs` reads `config.toml` (add new keys to `KNOWN_KEYS`) and
  writes it only through `add_exclude` (`toml_edit`, keeps comments);
  `src/plan.rs` picks what `clean --trash` trashes (`src/dormant.rs` decides
  dormant projects); `src/picker.rs` is the picker's state (for `clean`, and for `restore`
via `Picker::for_restore`: groups are clutter kinds or runs, and a locked
row can't be ticked), driven by
  keys (`Picker::handle`) and clicks (`click`, `click_treemap`, `scroll`),
  no terminal needed, so it is unit-tested;
  `src/tui.rs` is the full-screen picker on top of it (ratatui: key and
  mouse mapping, confirm dialog, drawing, event loop; `Screen` maps a click
  to the entry drawn there and keeps the list's scroll, `top`); `src/treemap.rs` is the
  treemap's pure layout (area + sizes → cell rects, `t` in the picker)
  and arrow moves between blocks (`nearest`); `Picker` is told the blocks'
  area (`set_treemap_area`, from `Screen::set_screen_size`); `src/tool_cache.rs`
  finds tool caches at known locations and holds the shared cache finder
  (`CacheLocation`, `find_caches`); `src/app_cache.rs` lists app caches, one
  per folder in the OS cache location, and hides ones under `app_cache_min`; `src/owner.rs` decides whether
  a cache is in use: its owner is running (`ps`, plus `lsappinfo` on macOS for app names and
  bundle ids) or another process has a file in it open (`lsof`); `OwnerCheck`, faked in tests; `src/docker.rs` lists Docker items (build
  cache entries, dangling images; `docker system df -v`) and deletes the picked ones
  (the picker's `Group::DockerPrune`; ADR 0004); `src/trash.rs` is
  the only code that moves anything
  (ADR 0003); `src/interrupt.rs` turns Ctrl-C while trashing into a stop
  flag (`StopOnCtrlC`) that `trash_candidates` checks before each candidate;
  `src/history.rs` writes and reads `history.jsonl`;
  `src/scan_record.rs` writes and reads `scans.jsonl` (one scan record per
  `scan` or `clean`, `remember_scan` in `src/main.rs`; `scan` prints the
  change since the last scan of the same scan roots, and the growers);
  `src/restore.rs` moves trashed candidates back (`restore`), by rename only;
  `src/permission.rs` is the macOS permission notice, the denied-folder
  list, and the Full Disk Access offer (line-based, unit-tested);
  `src/reclaimable.rs` measures reclaimable size (`measure_all` measures many
  roots side by side); `src/pool.rs` is the scan's worker pool (one shared
  folder queue, `min(CPUs, 8)` threads, per-thread state merged by the caller,
  so merges must not depend on order); `src/untrashable.rs`
  finds untrashable space (macOS: Docker's disk image, `tmutil
  listlocalsnapshots /`), which only `scan` reads and is never a candidate; `src/progress.rs` is the
  scan's progress line (a `Progress` sink set with `with_progress`, which
  the pool's worker threads share behind a `Mutex`; the scan calls
  `progress::phase`/`folder`); `src/report.rs` renders
  human/JSON output; `src/main.rs` is the clap CLI.
- Integration tests live in `tests/`, with shared helpers in `tests/common/`.

## Gotchas

- The tool only ever moves files to the Trash, and back out of it with
  `restore`. Never hard-delete, under any flag (ADR 0002). The one
  exception is Docker prune (`src/docker.rs`, ADR 0004): only
  `docker builder prune` (`buildctl prune` inside a separate builder's
  container) filtered to the picked IDs, then `docker image rm` of the picked IDs (never `docker system prune`, tagged images, containers,
  or volumes), and only
  after the picker's confirm or `clean --yes`.
- Nothing is trashed without explicit consent: confirming a selection in the
  picker, or `--trash` on a non-interactive run. Everything else is a dry run
  (ADR 0001).
- Use the terms in `GLOSSARY.md` (candidate, clutter kind, reclaimable size…)
  in code, tests, and tickets.
- Tests that touch the filesystem must use a temp dir, never real user paths.
- The full-screen picker is tested without a terminal: `Picker`/`Screen`
  unit tests, plus `TestBackend` renders with insta snapshots in
  `src/snapshots/`. A changed screen fails `just test`; review it with
  `just snap` (needs `cargo install cargo-insta`). The event loop
  (`tui::run`) needs a real terminal and no test reaches it.
- A new picker key goes in four places: the footer legend (every width
  tier in `hint_tiers`, or `treemap_hint_line`; each tier must still fit
  its width, the last one `MIN_WIDTH`), the help screen (`help_keys`), the
  README keys table, and a test that the legend names it at every width.
  Keys must exist on a laptop keyboard: no PgUp/PgDn/Home/End, no vim keys.
- Never call `clean --trash` against the real Trash in tests: use a fake
  `Trasher` (see `tests/clean.rs`). `no_source_file_deletes_permanently`
  fails the build on any `remove_*` call in `src/`.
- Run the binary in tests through `tests/common::run`: it clears the
  `XDG_*_HOME` and `TOOL_CACHE_VARS` variables so no real config, Trash,
  history, or tool cache leaks in. A new tool-cache env var goes in
  `TOOL_CACHE_VARS` (a unit test fails otherwise).
- A denied folder is `EPERM` only (`scan::is_os_refusal`). `chmod 000`
  gives `EACCES`, so CLI tests fake macOS privacy protection with
  `tests/common::run_denying` (`sandbox-exec`).
- `tests/common::run` puts `tests/fakes` first on `PATH` (fake `tmutil` and
  `docker`; the fake Docker's daemon is down unless `FAKE_DOCKER_DF` is
  set), so no CLI test reads the real snapshots or prunes the real Docker. A new external command the scan
  runs needs a fake there too.
- Never assume an owner isn't running in a CLI test: `cargo` runs the tests
  and this machine runs `npm` and `bun` all day. CLI tests use config-added
  tool caches with made-up owners; built-in ones go through a fake
  `OwnerCheck`.

## Agent skills

### Issue tracker

Issues live in GitHub Issues on `reidg44/disk-cleanup`, via the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

Default vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
