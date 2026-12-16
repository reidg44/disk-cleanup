# How candidates reach the Trash

On macOS we trash through `NSFileManager` (the `trash` crate's
`DeleteMethod::NsFileManager`), not by asking Finder. It needs no Automation
permission, so an unattended `clean --trash` works. The cost: Finder's
"Put Back" may be missing, so the user restores by dragging the item out of
the Trash; the history keeps every original path.

On Linux we don't use the `trash` crate. When a rename crosses disks, it
copies the folder and then deletes the original, and it falls back to the home
Trash when a disk's own Trash can't be used. Both break ADR 0002. Instead
`src/trash.rs` moves candidates into the XDG home Trash (`files/` plus a
`.trashinfo`) with `rename` only. A rename can't cross disks, so a candidate
on another disk fails and is skipped as "can't trash (other disk)", even when
that disk has a Trash of its own.

## Considered Options

- **Finder on macOS**: keeps "Put Back", but prompts for Automation access
  and fails in runs with no one to answer it.
- **Pre-check, then the crate on Linux**: an `st_dev` check before the call
  can't rule out the crate's copy fallback (bind mounts, a disk Trash that
  turns out not writable).
- **Per-disk Trash on Linux** (`$topdir/.Trash-$uid`): possible later with
  the same rename-only move; skipped for v1.
