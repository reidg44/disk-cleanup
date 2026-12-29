# Trash only, never permanent delete

The tool reclaims disk space, yet it never deletes anything permanently: every
candidate goes to the operating system's Trash, even rebuildable ones like
`target/` or the Cargo cache, and even when a tool offers its own clean command
(`brew cleanup`, `uv cache clean`). Space comes back only when the user empties
the Trash, and the tool's summary says so. We accept that extra step so that
any mistake (a wrong marker, a bad exclude, a misread pick) can be undone.

The one exception is Docker prune (ADR 0004): Docker's space can only be
freed by Docker, so `clean` can prune its build cache and dangling images after
consent that names it as permanent.

## Consequences

- Tool caches are trashed as folders, not cleared through the owner's command,
  and are skipped while the owner is running.
- On Linux, a candidate on a disk with no Trash of its own is skipped rather
  than copied into the home Trash. For now every candidate on another disk
  is skipped (ADR 0003).
