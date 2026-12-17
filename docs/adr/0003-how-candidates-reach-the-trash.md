# How candidates reach the Trash

On macOS every run, the picker and `clean --trash` alike, trashes with
`NSFileManager`. It plays no sound and needs no Automation permission, so
unattended runs work too. Finder's "Put Back" doesn't work for these items;
`disk-cleanup restore` is the way back.

The history records where each candidate landed in the Trash
(`NSFileManager`'s resulting URL), and `disk-cleanup restore` renames it back
from there. We call `NSFileManager` through `objc2-foundation` rather than
the `trash` crate, which drops the resulting URL.

(Until December 2026 every macOS run used `NSFileManager` and the history had
no Trash location. A user found they had no way to put a run back. `restore`
finds those older entries by name and exact reclaimable size, and leaves
alone any candidate more than one Trash item could be. For a while after
that, picker runs asked Finder instead; see Considered Options. `restore`
still matches Finder-style Trash names such as ` 9.24.45 PM`, for items
trashed by hand or in those runs.)

On Linux we don't use the `trash` crate. When a rename crosses disks, it
copies the folder and then deletes the original, and it falls back to the home
Trash when a disk's own Trash can't be used. Both break ADR 0002. Instead
`src/trash.rs` moves candidates into the XDG home Trash (`files/` plus a
`.trashinfo`) with `rename` only. A rename can't cross disks, so a candidate
on another disk fails and is skipped as "can't trash (other disk)", even when
that disk has a Trash of its own.

## Considered Options

- **Finder on every picker run** (`osascript`, tried and dropped in
  December 2026): kept "Put Back", but Finder played the Trash sound once per
  candidate, several times a second on a big selection, and asked for
  Automation access. Rejected: `restore` already puts candidates back.
- **Batching Finder calls**: one sound per run and "Put Back" kept, but a
  single call makes per-candidate landed paths and failures, which the
  history and report need, hard to get. Rejected with the option above.
- **Finder on every macOS run**: keeps "Put Back", but prompts for
  Automation access and fails in runs with no one to answer it.
- **Pre-check, then the crate on Linux**: an `st_dev` check before the call
  can't rule out the crate's copy fallback (bind mounts, a disk Trash that
  turns out not writable).
- **Per-disk Trash on Linux** (`$topdir/.Trash-$uid`): possible later with
  the same rename-only move; skipped for v1.
