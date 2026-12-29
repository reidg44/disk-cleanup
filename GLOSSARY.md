# disk-cleanup

Finds clutter on a macOS or Linux machine and moves what the user picks to the
Trash, so they can reclaim disk space without losing anything they can't get
back.

## Clutter

**Clutter**:
Files or folders that take disk space and that the user is likely willing to
give up. Every piece of clutter belongs to exactly one clutter kind.
_Avoid_: junk, garbage, waste

**Clutter kind**:
One of the four categories of clutter: build artifact, tool cache, app cache,
or large file.
_Avoid_: type, category, class

**Build artifact**:
Output a build tool wrote inside a project folder (for example `target/`,
`node_modules/`, `.venv/`, `.dart_tool/`, `.terraform/`) that the project can
regenerate.
_Avoid_: build output, build dir

**Tool cache**:
A download or build cache kept by a developer tool or package manager (Cargo,
Homebrew, uv, pip, bun, npm, Go, pnpm, yarn, Xcode), shared across projects.
Pre-ticked unless in use, except Xcode's DerivedData, which is ticked only by
hand because Xcode's next build of each project is slow without it.
_Avoid_: package cache, dev cache

**App cache**:
Cache data kept by a desktop application: one app's folder in the system's
per-user cache location, or a folder the config's `app_caches` adds. Never
pre-ticked, since clearing it can log the user out of the app.
_Avoid_: system cache, library cache

**Large file**:
A user file flagged because it is very big, or because it is a sizeable
download left unopened for a long time (an **unopened download**). It can't be
regenerated. The config keys `stale_download_min` and `stale_download_days`
keep the ticket's names; code says "unopened download".
_Avoid_: big file, old file, stale file

**Marker**:
The project file that must sit next to a folder for that folder to count as a
build artifact (for example `Cargo.toml` beside `target/`). A marker can be a
file pattern: any `*.tf` file beside `.terraform/`.
_Avoid_: signature, indicator

**Owner**:
The tool or app that writes a tool cache or app cache. While the owner is
running, its cache is **in use** and can't be picked.
_Avoid_: parent app, source

**Rebuildable**:
Clutter that tools can recreate on demand: build artifacts, tool caches, and app
caches.
_Avoid_: safe, disposable

**Irreplaceable**:
Clutter that nothing can recreate once gone: large files.
_Avoid_: unsafe, personal

**Dormant project**:
A project folder whose own files haven't changed for a set number of days
(30 by default). Only its build artifacts are pre-ticked in the picker.
_Avoid_: stale project, inactive project, old project

**Reclaimable size**:
The disk space a candidate actually occupies, counting hardlinked files once.
The space the user gets back after trashing it and emptying the Trash, so a
hardlinked file counts only when every link to it sits inside the candidate.
_Avoid_: size, apparent size, file size

**Untrashable space**:
Disk space that `scan` shows on macOS but that the tool never trashes, because
another program manages it: Docker Desktop's disk image and APFS local
snapshots. It is not clutter and never a candidate; `scan` only says how to
reclaim it (through Docker, or `tmutil`), and gives Docker's image its
disk size, not a reclaimable size. Listed under `untrashable` in JSON.
_Avoid_: system data, hidden space, other clutter

**Docker prune**:
Deleting Docker items to free space inside Docker's disk image: the one thing
the tool deletes for good (ADR 0004). `clean`'s picker lists them as its last
group, and only the ticked ones go. With no terminal, only `clean --yes` runs
it, on all of them but a separate builder's build cache.
_Avoid_: Docker cleanup, Docker candidate

**Docker item**:
One thing a Docker prune can delete: one build step's cache, in Docker's own
builder or a separate one (a `docker buildx create` container), or one
dangling image (no tag, no container). Never a container, network, tagged image, or
volume. It isn't a candidate: it is never pre-ticked, can't be excluded, and
`restore` can't undo it. Docker keeps a step while a step built on it is
there, so their ticks go together.
_Avoid_: Docker candidate, layer

## Workflow

**Scan**:
A read-only pass that finds clutter and measures its size. Changes none of the
user's files (it only writes to its own state folder: its scan record, and
that the macOS permission notice was shown).
_Avoid_: search, analyze, audit

**Scan record**:
One line per scan in `scans.jsonl`: when it ran, its scan roots, the
reclaimable size per clutter kind, and every candidate's path, clutter kind,
and reclaimable size. `scan` compares against the newest earlier record of the
same scan roots to say what grew, per clutter kind and per candidate (the
**growers**: up to five candidates, matched by path, that grew by 100 MB or
more; a candidate new since then counts in full). Records older than a year
are dropped; one written before candidates were listed gives no growers.
_Avoid_: scan log, snapshot (APFS local snapshots are something else)

**Denied folder**:
A folder the scan skipped because the operating system refused to let it read
it (macOS privacy protection, `EPERM`), as opposed to one whose own permissions
shut the user out. Full Disk Access can fix it. Listed under `skipped` in JSON.
_Avoid_: blocked folder, protected folder, refused folder

**Candidate**:
One piece of clutter the scan found, such as one `target/` folder or the
Homebrew cache. It stays a candidate until the user picks it and it is trashed.
_Avoid_: item, finding, entry, result

**Exclude**:
A folder the scan never enters, such as the Trash or a cloud-sync folder. Some
are built in; the user can add more.
_Avoid_: ignore, skip list, blocklist

**Scan root**:
A folder the scan searches for build artifacts and large files. Defaults to the
user's home folder.
_Avoid_: search path, base dir

**Picker**:
The interactive checklist where the user chooses which clutter to trash.
Irreplaceable clutter and app caches are never pre-ticked, and "a" (tick all)
skips them: they are ticked only by row number.
_Avoid_: selector, menu

**Trash**:
Moving clutter to the operating system's Trash, where the user can still restore
it. The only way the tool removes clutter (a Docker prune isn't clutter). Space
comes back only when the user empties the Trash.
_Avoid_: delete, remove, clean

**History**:
The running record of every candidate the tool has trashed, when, and where
it landed in the Trash, plus each Docker prune and what it freed.
_Avoid_: log, audit trail, journal

**Restore**:
Moving a trashed candidate from the Trash back to its original path, found
through the history. Never replaces anything at that path.
_Avoid_: undo, put back (Finder's own command), recover
