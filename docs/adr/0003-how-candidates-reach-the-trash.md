# How candidates reach the Trash

On macOS a picker run asks Finder to trash (`osascript`), so Finder's
"Put Back" works. Someone is at the terminal to answer the one-time
Automation prompt; if Finder refuses, the rest of the run falls back to
`NSFileManager` and says "Put Back" won't work. `clean --trash` always uses
`NSFileManager`: it needs no Automation permission, so unattended runs work,
but Finder offers no "Put Back".

Either way, the history records where each candidate landed in the Trash
(Finder's reply, or `NSFileManager`'s resulting URL), and `disk-cleanup
restore` renames it back from there. We call `NSFileManager` through
`objc2-foundation` rather than the `trash` crate, which drops the resulting
URL.

(Until December 2026 every macOS run used `NSFileManager` and the history had
no Trash location. A user found they had no way to put a run back. `restore`
finds those older entries by name and exact reclaimable size, and leaves
alone any candidate more than one Trash item could be.)

On Linux we don't use the `trash` crate. When a rename crosses disks, it
copies the folder and then deletes the original, and it falls back to the home
Trash when a disk's own Trash can't be used. Both break ADR 0002. Instead
`src/trash.rs` moves candidates into the XDG home Trash (`files/` plus a
`.trashinfo`) with `rename` only. A rename can't cross disks, so a candidate
on another disk fails and is skipped as "can't trash (other disk)", even when
that disk has a Trash of its own.

## Considered Options

- **Finder on every macOS run**: keeps "Put Back", but prompts for
  Automation access and fails in runs with no one to answer it.
- **`NSFileManager` on every macOS run** (the first version): no prompt, but
  no "Put Back" and no record of where items went.
- **Pre-check, then the crate on Linux**: an `st_dev` check before the call
  can't rule out the crate's copy fallback (bind mounts, a disk Trash that
  turns out not writable).
- **Per-disk Trash on Linux** (`$topdir/.Trash-$uid`): possible later with
  the same rename-only move; skipped for v1.
