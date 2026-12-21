# disk-cleanup

A Rust command-line app for finding and reclaiming disk space: caches, build
artifacts, and other clutter.

Status: `scan` finds build artifacts, tool caches, app caches, and large
files; `clean` lets you pick which to move to the Trash.

## Install

```bash
brew install reidg44/tap/disk-cleanup
```

It runs on macOS and Linux. Without Homebrew, download the archive for your
platform from [Releases](https://github.com/reidg44/disk-cleanup/releases),
or build it with `cargo install --git https://github.com/reidg44/disk-cleanup`.

## Usage

```bash
disk-cleanup scan                  # build artifacts under your home folder, and tool caches
disk-cleanup scan --root ~/code    # scan another folder for this run
disk-cleanup scan --json           # {"candidates": [...], "skipped": [denied folders], "free_space": bytes, "untrashable": [...], "since_last_scan": {...} or null}
disk-cleanup clean                 # pick what to trash (in a terminal)
disk-cleanup clean --no-picker     # dry run: what --trash would move
disk-cleanup clean --trash         # skip the picker, trash what would be pre-ticked
disk-cleanup restore               # pick what to put back (in a terminal); piped: the last clean's
disk-cleanup restore --all         # put back everything still in the Trash
disk-cleanup restore PATH...       # put back these original paths
disk-cleanup restore --dry-run     # list what would be put back
```

`scan` and the `clean` dry run end with the free space on your home
folder's disk:

```text
Total: 12 candidates, 46.0 GB reclaimable
Free space on your home disk: 12.0 GB.
```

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

After trashing, the report says how much is free now and about how much will
be free once you empty the Trash (free now plus what was trashed):

```text
Trashed 12 candidates, 46.0 GB reclaimable. Empty the Trash to free 46.0 GB.
12.0 GB free now, about 58.0 GB once you empty the Trash.
```

While `scan` and `clean` scan, a line on stderr shows the step, how many
folders have been read, and the one being read now. It shows only in a
terminal (never with `--json` or when stderr is piped) and is cleared when
the scan ends.

In a terminal, `clean` opens the full-screen picker: candidates grouped by
clutter kind, largest first, with build artifacts of dormant projects and
tool caches pre-ticked. A details box at the bottom says what's under the
cursor and why it is or isn't pre-ticked.

| Key | Does |
| --- | --- |
| ↑ ↓ | move |
| ← → | fold or unfold a group |
| Space | tick or untick a row, or a whole group on its header |
| Shift ↑ ↓ | move and tick every row you pass (never unticks; skips in-use rows) |
| `a` / `n` | tick every build artifact and tool cache (in `restore`, every row that can go back) / untick everything |
| `/` | filter by path (Enter keeps it, Esc clears it) |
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

App caches, large files, and Xcode's DerivedData are never pre-ticked and `a` skips them: tick
them one by one. In-use rows can't be ticked. In the confirm dialog ("Trash N
candidates, <size>?") only `y` trashes; `n`, Esc or Enter go back with your
ticks kept, and `q` or Ctrl-C quit. The picker needs a window of at least
60x10. Without a terminal (piped or scripted), `clean` is a dry run unless
you pass `--trash`.

A dormant project is one with no file changed in 30 days. Trashing, from the
picker or `--trash`, moves each candidate to the Trash and records it in
`~/.local/state/disk-cleanup/history.jsonl` (`$XDG_STATE_HOME` if set),
with where it landed in the Trash. It never deletes anything: empty the Trash
to free the space. On Linux, a candidate on another disk than your home
folder is skipped. A candidate that something else removed after the scan
shows as "Already gone" and isn't an error. Ctrl-C while trashing finishes the candidate in progress,
then stops: the rest stay where they are, the report lists them as not
trashed, and the exit code is non-zero.

Trashing plays no sound, and Finder's "Put Back" doesn't work for trashed
candidates: `disk-cleanup restore` moves them back from the Trash.

In a terminal, `restore` with no arguments opens the same full-screen
picker over the history: candidates grouped by the `clean` run that trashed
them, newest run first, with the last run's rows ticked, so Enter then `y`
puts back the last run. Rows that can't go back (something is at their path
now, or they're no longer in the Trash) are greyed out and can't be ticked;
the Details box says why. Only `y` in the confirm dialog restores. Piped,
`restore` puts back the last run without asking; `--all`, `--dry-run`, and
paths work the same in a terminal or not.

Restoring never replaces something that is at the original path now; it
leaves that candidate in the Trash and says so. Candidates trashed before
the history recorded where they landed are found by name and exact size,
which needs your terminal to have Full Disk Access on macOS.

Tool caches are found at known locations, wherever your scan roots are:
Cargo's registry and git caches (`$CARGO_HOME`), Homebrew
(`$HOMEBREW_CACHE`), uv (`$UV_CACHE_DIR`), pip (`$PIP_CACHE_DIR`), bun
(`$BUN_INSTALL_CACHE_DIR`), npm (`$npm_config_cache`, or `cache=` in
`~/.npmrc`), Go's module cache (`$GOMODCACHE`, or `$GOPATH/pkg/mod`) and
build cache (`$GOCACHE`), pnpm's store (`$PNPM_HOME/store`), yarn
(`$YARN_CACHE_FOLDER`), and on macOS Xcode's DerivedData, using each tool's
default folder on macOS or Linux when its variable isn't set. A tool cache
whose owner (`cargo`, `brew`, `uv`, `pip`, `bun`, `npm`, `go`, `pnpm`,
`yarn`, Xcode or `xcodebuild`…) is running is **in use**: `scan` marks it `(in use)` (`"in_use": true` in JSON), the picker
greys it out, and nothing trashes it, `--trash` included. The tool never runs
a tool's own clean command; it moves the cache folder to the Trash.

Xcode's DerivedData is never pre-ticked: `a` skips it and `--trash` never
moves it, because Xcode's next build of each project is slow without it.
Tick it by hand in the picker.

App caches are each app's folder in `~/Library/Caches` (macOS) or
`~/.cache` (Linux, `$XDG_CACHE_HOME` if set), minus the tool caches above.
Each folder's owner comes from its name: a bundle id like
`com.spotify.client` on macOS (matched against running apps) or an app name
on Linux. An app cache whose owner runs is in use, like a tool cache. App
caches are never pre-ticked and `--trash` never moves them, because clearing
one can log you out of its app. App caches under 10 MB (`app_cache_min`) are
hidden, with one line saying how many and how much; ones the config adds are
always listed. Folders macOS won't let the scan read are skipped and counted.

On macOS, Desktop, Documents, and Downloads are protected: the first time a
scan reaches them in a terminal, `scan` prints one line saying macOS may ask
to let your terminal open them. Folders macOS still refuses (Full Disk Access)
are listed after the results, five at a time with "and N more". In a terminal,
`scan` then offers to open System Settings at Privacy & Security > Full Disk
Access and to rescan. `clean` lists them too, and in the picker's terminal
makes the same offers before the picker opens, so a rescan feeds the picker. A terminal gets Full Disk Access only after you quit and
reopen it. Piped, or with `--json`, it never asks; the folders go in the output
(`skipped` in JSON).

On macOS, `scan` ends its results with space it can't trash, because
another program manages it: Docker Desktop's disk image (the space it takes
on disk; reclaim it through Docker, with `docker system prune` or Docker
Desktop's Settings) and APFS local snapshots (how many `tmutil
listlocalsnapshots /` lists; macOS deletes them on its own when space runs
low, or `tmutil` deletes them sooner). Each line says how to reclaim it.
Whatever isn't there is left out, and with neither there is no section. These are never candidates: the
picker, `clean --trash`, and `clean`'s dry run never see them, and `scan`
only reads them (it runs `tmutil listlocalsnapshots /` and nothing else).
JSON lists them under `untrashable`, each with a `kind`: `docker_disk_image`
(`path`, `disk_size`) or `local_snapshots` (`count`).

```text
Total: 12 candidates, 46.0 GB reclaimable
Space disk-cleanup can't trash:
  Docker disk image 15.1 GB at ~/Library/Containers/com.docker.docker/Data/vms/0/data/Docker.raw. Reclaim it through Docker: …
  3 APFS local snapshots. macOS deletes local snapshots on its own when space runs low, …
Free space on your home disk: 12.0 GB.
```

`scan` changes nothing on disk. Its search for build artifacts never enters
`~/Library`, the Trash, or cloud-sync folders, and it never follows symlinks.

### Config file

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
```

A tool cache or app cache under one of your `excludes` is skipped.

`x` in `clean`'s picker adds the row's path to `excludes` (creating the key,
or the file, if needed) and keeps the file's other keys and comments. To
undo it, delete that path's line from `excludes`.

`--root` overrides `roots` for one run. `--config <path>` reads another file.
An invalid file stops the run with a message naming the file and the bad key.

## Setup (fresh machine, macOS)

1. Install tools:

   ```bash
   brew install rust just prek betterleaks
   ```

2. Clone and enter the repo:

   ```bash
   git clone https://github.com/reidg44/disk-cleanup.git && cd disk-cleanup
   ```

3. Install the git hooks:

   ```bash
   prek install -f
   ```

4. Build and run:

   ```bash
   just run
   ```

## Commands

| Command        | What it does                         |
| -------------- | ------------------------------------ |
| `just build`   | Debug build                          |
| `just release` | Optimized build                      |
| `just run`     | Run the app (`just run --help`)      |
| `just test`    | Run tests                            |
| `just lint`    | `cargo fmt --check` + clippy         |
| `just fmt`     | Format the code                      |
| `just check`   | Lint + test                          |

## Secrets

None needed yet. If any come up, copy `.env.example` to `.env` and fill it in.
`.env` is git-ignored.
