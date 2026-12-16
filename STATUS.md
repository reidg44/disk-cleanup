# Status

## Resume here

Next ticket: #4, "clean --trash moves candidates to the Trash and records
history" (its blocker, #3, is closed). Start with the `next-ticket` skill, or
run `gh issue view 4` first.

## Where things stand

- `disk-cleanup scan` finds build artifacts under the scan roots and prints
  reclaimable sizes, or JSON with `--json`. See #2.
- `config.toml` sets `roots` and extra `excludes`; `--root` (repeatable)
  overrides `roots`, `--config <path>` reads another file. See #3.
- v1 plan: parent issue #1. Remaining slices, in blocker order:
  #4 `clean --trash` + history → #5 picker → #6 tool caches,
  #8 large files → #7 app caches.

## Notes for the next slices

- New config keys (`dormant_days` in #4, thresholds in #8, extra caches in
  #6/#7) go in `src/config.rs`: add to `KNOWN_KEYS` (unknown keys are an
  error) and parse in `Config::parse`. `--config` is a global flag, so
  `clean` gets it for free.
- `scan_all` takes several roots and skips one nested in another.
- A full scan of `~/projects` takes about 40 s in a debug build.

## Suggested skills

`next-ticket`, `tdd`.
