# Confirming in the picker is explicit consent to trash

The tool deletes user files, so trashing needs explicit consent. We count
ticking candidates in the picker and confirming the summary ("Trash 14
candidates, 23 GB? [y/N]") as that consent, with no extra `--trash` flag. Only
`y` confirms; any other answer, Esc, q or Ctrl-C trashes nothing. In the
full-screen picker (#15) the summary is a dialog over the picker, and its
other keys go back to the picker with the ticks kept (#20). A run with no
terminal attached can't show the picker, so it stays a dry run unless
`--trash` is passed.

## Considered Options

- **Picker plus `--trash`**: safest, but every interactive run would need two
  steps for one intent.
- **Picker writes a selection file, separate `apply` command acts on it**: adds
  a file format and a stale-selection problem for little gain.
