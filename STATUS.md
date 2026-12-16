# Status

## Resume here

Next ticket: #3, "Read scan roots and excludes from config.toml" (its blocker,
#2, is closed). Start with the `next-ticket` skill, or run
`gh issue view 3` first.

## Where things stand

- `disk-cleanup scan` finds build artifacts under the scan root (`--root`,
  default `~`) and prints reclaimable sizes, or JSON with `--json`. See #2.
- v1 plan: parent issue #1. Remaining slices, in blocker order:
  #3 config → #4 `clean --trash` + history → #5 picker → #6 tool caches,
  #8 large files → #7 app caches.

## Notes for the next slices

- `Excludes::add` exists for config-supplied excludes (#3);
  `Excludes::covers` rejects a scan root inside an exclude.
- `scan` takes one scan root; #3 introduces several (config), so loop or
  widen the signature there.
- A full scan of `~/projects` takes about 40 s in a debug build.

## Suggested skills

`next-ticket`, `tdd`.
