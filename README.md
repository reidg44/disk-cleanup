# disk-cleanup

**Get back the gigabytes your dev tools leave behind, safely.**

`disk-cleanup` finds the `node_modules`, `target` folders, virtualenvs,
package-manager caches, app caches, and forgotten large files that fill up a
developer's disk. You pick what goes in a full-screen picker. Everything goes
to the Trash, never straight to deletion, and one command puts it back.

[![CI](https://github.com/reidg44/disk-cleanup/actions/workflows/ci.yml/badge.svg)](https://github.com/reidg44/disk-cleanup/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/reidg44/disk-cleanup)](https://github.com/reidg44/disk-cleanup/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

![disk-cleanup scanning a home folder, then picking candidates in the full-screen picker and its treemap](docs/screenshots/demo.gif)

Runs on macOS and Linux.

## Why use it

Your disk fills up, and the space is spread over dozens of folders you
forgot about: a `target` folder from a Rust project you tried once, three
copies of `node_modules`, Homebrew's download cache, a screen recording
from last spring. Finding them by hand is slow. Deleting them with `rm -rf`
is risky.

`disk-cleanup` is built to be safe to run:

- **Nothing of yours is deleted.** It moves things to the Trash. Change your
  mind and `disk-cleanup restore` moves them back. The one exception,
  Docker prune, is never ticked for you and says it can't be undone.
- **Nothing moves without your yes.** `scan` only reads. `clean` opens a
  picker and trashes only after you confirm. Scripts must pass `--trash`.
- **It won't pull the rug out from a running tool.** A cache whose owner is
  running (`cargo`, `npm`, Xcode, Spotify…) or that has a file open is
  marked **in use** and can't be ticked.
- **It explains itself.** Every row says why it is, or isn't, pre-ticked.
  Only things a build or download recreates are pre-ticked: build
  artifacts from projects untouched for 30 days, and tool caches.

## Features

- **Finds build artifacts** next to the project file that makes them:
  `target` (Rust), `node_modules`, `.next`, `.nuxt`, `.svelte-kit`,
  `.turbo`, `.parcel-cache`, `bower_components` (JavaScript), `.venv`,
  `.tox` (Python), `.build` (Swift), `.gradle`, `.dart_tool`,
  `.zig-cache`, and `.terraform`.
- **Finds tool caches** at their known locations: Cargo, Homebrew, uv, pip,
  bun, npm, pnpm, yarn, Go, and Xcode's DerivedData. Add your own in the
  config file.
- **Finds app caches** (`~/Library/Caches` on macOS, `~/.cache` on Linux),
  **large files** (1 GB and up), and **unopened downloads** (100 MB and up,
  in `~/Downloads`, not opened for 90 days).
- **Full-screen picker** with keyboard and mouse: tick rows or whole groups,
  filter by path, and see what's under the cursor.
- **Treemap view** (`t`): see at a glance what takes the most space.
- **Restore** anything it trashed, one run or one path at a time.
- **Tracks growth**: each `scan` says what grew since the last one.
- **Reports space it can't trash** on macOS (Docker's disk image, APFS local
  snapshots) and says how to reclaim it.
- **Prunes Docker** from the picker when Docker is running: pick which
  build cache and dangling images to delete, never containers or volumes.
- **JSON output** (`scan --json`) for scripts.

## Install

### Homebrew (macOS and Linux)

```bash
brew install reidg44/tap/disk-cleanup
```

Check it works:

```bash
disk-cleanup --version
```

### Prebuilt binary

1. Pick the archive for your computer from the
   [latest release](https://github.com/reidg44/disk-cleanup/releases/latest):

   | Computer | Archive |
   | --- | --- |
   | Mac with Apple silicon (M1 and later) | `disk-cleanup-vX.Y.Z-aarch64-apple-darwin.tar.gz` |
   | Mac with Intel | `disk-cleanup-vX.Y.Z-x86_64-apple-darwin.tar.gz` |
   | Linux, x86-64 | `disk-cleanup-vX.Y.Z-x86_64-unknown-linux-gnu.tar.gz` |
   | Linux, ARM64 | `disk-cleanup-vX.Y.Z-aarch64-unknown-linux-gnu.tar.gz` |

2. Download it and `SHA256SUMS` with `curl`. Set `TARGET` to the part of the
   archive name after the version (this example is Apple silicon). The first
   line looks up the latest version:

   ```bash
   VERSION=$(curl -fsSLo /dev/null -w '%{url_effective}' https://github.com/reidg44/disk-cleanup/releases/latest | sed 's|.*/||')
   TARGET=aarch64-apple-darwin
   curl -LO "https://github.com/reidg44/disk-cleanup/releases/download/$VERSION/disk-cleanup-$VERSION-$TARGET.tar.gz"
   curl -LO "https://github.com/reidg44/disk-cleanup/releases/download/$VERSION/SHA256SUMS"
   ```

3. Check the download, then unpack it:

   ```bash
   shasum -a 256 -c SHA256SUMS --ignore-missing
   tar xzf "disk-cleanup-$VERSION-$TARGET.tar.gz"
   ```

4. Move the binary onto your `PATH`:

   ```bash
   sudo mv "disk-cleanup-$VERSION-$TARGET/disk-cleanup" /usr/local/bin/
   ```

On macOS, a binary downloaded with a web browser (not `curl`) is blocked the
first time it runs. Clear the download flag with
`xattr -d com.apple.quarantine /usr/local/bin/disk-cleanup`.

### From source

Needs a recent stable [Rust](https://rustup.rs):

```bash
cargo install --git https://github.com/reidg44/disk-cleanup
```

### macOS: Full Disk Access (optional)

macOS asks before any app reads Desktop, Documents, or Downloads, and keeps
some folders off-limits without Full Disk Access. `disk-cleanup` tells you
when it was refused and offers to open **System Settings > Privacy &
Security > Full Disk Access**, where you turn it on for your terminal app.
Quit and reopen the terminal after. Without it, those folders are skipped
and everything else still works.

## Quick start

1. See what's taking space. This changes nothing:

   ```bash
   disk-cleanup scan
   ```

   ![disk-cleanup scan listing candidates by size, with what grew since the last scan](docs/screenshots/scan.png)

2. Pick what to trash:

   ```bash
   disk-cleanup clean
   ```

   Build artifacts of dormant projects and tool caches start ticked. Move
   with the arrow keys, tick or untick with Space, then press Enter.

   ![The full-screen picker: candidates grouped by clutter kind, in-use app caches greyed out](docs/screenshots/picker.png)

3. Press `y` in the confirm dialog to move them to the Trash.

   ![The confirm dialog: Trash 6 candidates, 1.9 GB?](docs/screenshots/confirm.png)

4. Empty the Trash to free the space. Changed your mind first? Put things
   back:

   ```bash
   disk-cleanup restore
   ```

### The treemap

Press `t` in the picker to see the candidates as blocks sized by how much
space they take. Ticked blocks show a ✓; in-use ones are grey. Move with the
arrows, tick with Space, and press `t` again for the list.

![The treemap view: one block per candidate, colored by clutter kind](docs/screenshots/treemap.png)

### Why is this ticked?

The Details box at the bottom says what's under the cursor and why it is or
isn't pre-ticked.

![The Details box for a dormant project's node_modules: pre-ticked because the project looks dormant](docs/screenshots/picker-details.png)

## Usage

```bash
disk-cleanup scan                  # build artifacts under your home folder, and tool caches
disk-cleanup scan --root ~/code    # scan another folder for this run
disk-cleanup scan --json           # {"candidates": [...], "skipped": [denied folders], "free_space": bytes, "untrashable": [...], "since_last_scan": {...} or null}
disk-cleanup clean                 # pick what to trash (in a terminal)
disk-cleanup clean --no-picker     # dry run: what --trash would move
disk-cleanup clean --trash         # skip the picker, trash what would be pre-ticked
disk-cleanup clean --yes           # skip the picker, prune Docker's build cache and dangling images
disk-cleanup restore               # pick what to put back (in a terminal); piped: the last clean's
disk-cleanup restore --all         # put back everything still in the Trash
disk-cleanup restore PATH...       # put back these original paths
disk-cleanup restore --dry-run     # list what would be put back
```

Paths under your home folder print as `~/…`.

### Picker keys

| Key | Does |
| --- | --- |
| ↑ ↓ | move |
| ← → | fold or unfold a group |
| Space | tick or untick a row, or a whole group on its header |
| Shift ↑ ↓ | move and tick every row you pass (never unticks; skips in-use rows) |
| `a` / `n` | tick every build artifact and tool cache (in `restore`, every row that can go back) / untick everything |
| `/` | filter by path (Enter keeps it, Esc clears it) |
| `t` | treemap: candidates as blocks sized by reclaimable size (`t` or Esc goes back) |
| Enter | open the confirm dialog ("Trash N candidates" or, in `restore`, "Restore N candidates") |
| `q`, Esc, Ctrl-C | quit, trashing nothing |
| `x` | in `clean`: keep the row out of every scan, after a y/N prompt (adds its path to `excludes`) |
| `h` | help: what each color means, and the keys (any key closes it) |
| Click | move to a row and tick or untick it, as Space does (on a header, the whole group; in the treemap, a block) |
| Shift-click | tick every row from the row you last clicked to this one (never unticks; skips in-use rows) |
| Scroll wheel | move |
| `m` | mouse off or on. It starts on; while it's off, the title says "mouse off" and the terminal's own drag-to-select works |

Clicks do nothing in the confirm dialog, the exclude prompt, or the help
screen, so a stray click never trashes. Some terminals keep Shift-click for
their own text selection and never pass it on; there, Shift ↑ ↓ ticks a run
of rows instead.

In the confirm dialog ("Trash N candidates, <size>?") only `y` trashes; `n`,
Esc or Enter go back with your ticks kept, and `q` or Ctrl-C quit. The picker
needs a window of at least 60x10. Without a terminal (piped or scripted),
`clean` is a dry run unless you pass `--trash`.

### Docker prune

When Docker is running, the picker's last group is **Docker prune**. It
lists what `docker builder prune -af && docker image prune -f` would delete,
and other builders' cache, one row each, so you can pick:

- **Build cache**, one row per build step, named after it (`RUN npm ci`).
- **Dangling images**: ones with no tag that no container uses.
- **A separate builder's build cache.** A builder made with `docker buildx
  create` runs in its own container and keeps its own cache, which `docker
  builder prune` doesn't reach. When it is running, its entries are listed
  too, and the Details box names the builder.

Docker keeps a step while a later step built on it is there. So ticking a
step also ticks the steps built on it, and unticking one unticks the steps
it builds on. A step that shows 0 B is shared with an image you still have:
deleting it frees nothing until that image is gone too.

A prune deletes for good: it is the one thing `disk-cleanup` doesn't move to
the Trash (ADR 0004). So these rows are never pre-ticked, `a` skips them
(Space on the group's header ticks them all), and the confirm dialog says
`restore` can't undo it. Containers, networks, tagged images, and volumes
are never listed or deleted. Volumes can hold databases stored nowhere else:
prune them yourself with `docker volume prune` once you've checked what's in
them.

Without a terminal, `clean` lists the items, and `clean --yes` deletes them
all, except a separate builder's cache: only the picker deletes that. `--trash` alone never prunes. When Docker has nothing to prune or isn't
running, the group's header says so. Docker Desktop's disk image can take
a while to shrink on disk after a prune. Each prune goes in the history
(`docker_prune`, `freed`, `time`).

## How it works

### What gets pre-ticked

| Clutter kind | Pre-ticked? | Why |
| --- | --- | --- |
| Build artifacts | When the project is dormant (no file changed in 30 days) | A build recreates them. |
| Tool caches | Yes, unless in use | The tool downloads them again. |
| Xcode's DerivedData | Never | Xcode's next build of each project is slow without it. |
| App caches | Never | Clearing one can log you out of its app. |
| Large files and unopened downloads | Never | Nothing recreates them. |

`a` and `clean --trash` follow the same rules: they never take what isn't
pre-tickable. In-use rows can't be ticked at all.

### Trashing and restoring

Trashing moves each candidate to the Trash and records it in
`~/.local/state/disk-cleanup/history.jsonl` (`$XDG_STATE_HOME` if set), with
where it landed in the Trash. It never deletes anything: empty the Trash to
free the space. On Linux, a candidate on another disk than your home folder
is skipped. A candidate that something else removed after the scan shows as
"Already gone" and isn't an error. Ctrl-C while trashing finishes the
candidate in progress, then stops: the rest stay where they are, the report
lists them as not trashed, and the exit code is non-zero.

After trashing, the report says how much is free now and about how much will
be free once you empty the Trash:

```text
Trashed 12 candidates, 46.0 GB reclaimable. Empty the Trash to free 46.0 GB.
12.0 GB free now, about 58.0 GB once you empty the Trash.
```

Trashing plays no sound, and Finder's "Put Back" doesn't work for trashed
candidates: `disk-cleanup restore` moves them back from the Trash.

In a terminal, `restore` with no arguments opens the same full-screen picker
over the history: candidates grouped by the `clean` run that trashed them,
newest run first, with the last run's rows ticked, so Enter then `y` puts
back the last run. Rows that can't go back (something is at their path now,
or they're no longer in the Trash) are greyed out and can't be ticked; the
Details box says why. Piped, `restore` puts back the last run without
asking; `--all`, `--dry-run`, and paths work the same in a terminal or not.

Restoring never replaces something that is at the original path now; it
leaves that candidate in the Trash and says so. Candidates trashed before
the history recorded where they landed are found by name and exact size,
which needs your terminal to have Full Disk Access on macOS.

### Tool caches and app caches

Tool caches are found at known locations, wherever your scan roots are:
Cargo's registry and git caches (`$CARGO_HOME`), Homebrew
(`$HOMEBREW_CACHE`), uv (`$UV_CACHE_DIR`), pip (`$PIP_CACHE_DIR`), bun
(`$BUN_INSTALL_CACHE_DIR`), npm (`$npm_config_cache`, or `cache=` in
`~/.npmrc`), Go's module cache (`$GOMODCACHE`, or `$GOPATH/pkg/mod`) and
build cache (`$GOCACHE`), pnpm's store (`$PNPM_HOME/store`), yarn
(`$YARN_CACHE_FOLDER`), and on macOS Xcode's DerivedData, using each tool's
default folder on macOS or Linux when its variable isn't set. A tool cache
whose owner (`cargo`, `brew`, `uv`, `pip`, `bun`, `npm`, `go`, `pnpm`,
`yarn`, Xcode or `xcodebuild`…) is running, or that another process has a
file open in, is **in use**: `scan` marks it `(in use)` (`"in_use": true`
in JSON), the picker greys it out, and nothing trashes it, `--trash`
included. The tool never runs a tool's own clean command (Docker prune is
the one exception); it moves the cache folder to the Trash.

App caches are each app's folder in `~/Library/Caches` (macOS) or
`~/.cache` (Linux, `$XDG_CACHE_HOME` if set), minus the tool caches above.
Each folder's owner comes from its name: a bundle id like
`com.spotify.client` on macOS (matched against running apps) or an app name
on Linux. An app cache whose owner runs is in use, like a tool cache. App
caches under 10 MB (`app_cache_min`) are hidden, with one line saying how
many and how much; ones the config adds are always listed.

### Growth since the last scan

Every `scan` and `clean` records its reclaimable size per clutter kind, and
every candidate's path, clutter kind, and reclaimable size, in
`~/.local/state/disk-cleanup/scans.jsonl` (`$XDG_STATE_HOME` if set; lines
older than a year are dropped). From the second scan of the same scan roots
on, `scan` says what changed since the last one, and names the candidates
(matched by path) that grew most: up to five, each by at least 100 MB, with
`(new)` on one that wasn't there last time:

```text
Since last scan (Dec 10): build artifacts +8.1 GB, tool caches −200.0 MB, app caches +40.0 MB, large files 0 B
  node_modules in ~/code/app grew 8.1 GB
  target in ~/code/tool grew 150.0 MB (new)
```

`scan --json` has the same under `since_last_scan` (`change`, and `grew`:
`path`, `kind`, `before`, `after`; `before` is `null` for a new one).

### macOS privacy and space it can't trash

On macOS, Desktop, Documents, and Downloads are protected: the first time a
scan reaches them in a terminal, `scan` prints one line saying macOS may ask
to let your terminal open them. Folders macOS still refuses (Full Disk
Access) are listed after the results, five at a time with "and N more". In
a terminal, `scan` then offers to open System Settings at Privacy & Security
> Full Disk Access and to rescan. `clean` lists them too, and in the
picker's terminal makes the same offers before the picker opens, so a
rescan feeds the picker. Piped, or with `--json`, it never asks; the folders
go in the output (`skipped` in JSON).

`scan` also ends its results with space it can't trash, because another
program manages it: Docker Desktop's disk image (reclaim it through Docker:
tick Docker prune in `clean`'s picker, or use Docker Desktop's Settings) and APFS local
snapshots (macOS deletes them on its own when space runs low, or `tmutil`
deletes them sooner). These are never candidates, and `scan` only reads
them. JSON lists them under `untrashable`, each with a `kind`:
`docker_disk_image` (`path`, `disk_size`) or `local_snapshots` (`count`).

```text
Total: 12 candidates, 46.0 GB reclaimable
Space disk-cleanup can't trash:
  Docker disk image 15.1 GB at ~/Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw. Reclaim it through Docker: …
  3 APFS local snapshots. macOS deletes local snapshots on its own when space runs low, …
Free space on your home disk: 12.0 GB.
```

`scan` changes nothing on disk. Its search for build artifacts never enters
`~/Library`, the Trash, or cloud-sync folders, and it never follows
symlinks. While it scans, a line on stderr shows the step and the folder
being read (only in a terminal, never with `--json`).

## Config file

Settings live in `~/.config/disk-cleanup/config.toml` on macOS and Linux
(`$XDG_CONFIG_HOME/disk-cleanup/config.toml` when that is set). Every key is
optional:

```toml
roots = ["~/code", "~/work"]   # scan roots, instead of your home folder
excludes = ["~/code/vendor"]   # added on top of the built-in excludes
dormant_days = 30              # days without changes before a project is dormant
tool_caches = [                # extra tool caches: the folder and its owner's process name
  { path = "~/.gradle/caches", owner = "gradle" },
]
app_cache_min = "10 MB"        # hide smaller app caches (bytes, or "500 MB")
app_caches = [                 # extra app caches: the folder and its owner's app or process name
  { path = "~/Library/Application Support/Slack/Cache", owner = "Slack" },
]
large_file_min = "1 GB"        # smallest file listed as a large file
stale_download_min = "100 MB"  # smallest file in ~/Downloads listed as an unopened download
stale_download_days = 90       # days unopened before a download is listed
```

A tool cache or app cache under one of your `excludes` is skipped.

`x` in `clean`'s picker adds the row's path to `excludes` (creating the key,
or the file, if needed) and keeps the file's other keys and comments. To
undo it, delete that path's line from `excludes`.

`--root` overrides `roots` for one run. `--config <path>` reads another
file. An invalid file stops the run with a message naming the file and the
bad key.

## Development

1. Install the tools (macOS):

   ```bash
   brew install rust just prek betterleaks
   ```

2. Clone the repo and install the git hooks:

   ```bash
   git clone https://github.com/reidg44/disk-cleanup.git && cd disk-cleanup && prek install -f
   ```

3. Build and run:

   ```bash
   just run scan
   ```

| Command | What it does |
| --- | --- |
| `just build` | Debug build |
| `just release` | Optimized build |
| `just run` | Run the app (`just run --help`) |
| `just test` | Run tests |
| `just lint` | `cargo fmt --check` + clippy |
| `just fmt` | Format the code |
| `just check` | Lint + test |
| `just screenshots` | Regenerate the README screenshots and GIF (macOS, needs `brew install vhs ttyd`) |

The screenshots run against a made-up home folder
([`docs/screenshots/demo-home.sh`](docs/screenshots/demo-home.sh)), so no
real paths show up in them.

See [`AGENTS.md`](AGENTS.md) for the code layout and
[`docs/releasing.md`](docs/releasing.md) for how releases are cut.
[`SECURITY.md`](SECURITY.md) says how to report a security problem.

## License

[MIT](LICENSE)
