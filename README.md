# disk-cleanup

A Rust command-line app for finding and reclaiming disk space: caches, build
artifacts, and other clutter.

Status: `scan` finds build artifacts and tool caches; `clean` lets you pick
which to move to the Trash. App caches and large files are still to come.

## Usage

```bash
disk-cleanup scan                  # build artifacts under your home folder, and tool caches
disk-cleanup scan --root ~/code    # scan another folder for this run
disk-cleanup scan --json           # the same candidates as JSON
disk-cleanup clean                 # pick what to trash (in a terminal)
disk-cleanup clean --no-picker     # dry run: what --trash would move
disk-cleanup clean --trash         # skip the picker, trash what would be pre-ticked
```

In a terminal, `clean` opens the picker: a numbered checklist grouped by
clutter kind, with build artifacts of dormant projects and tool caches
pre-ticked. Type row numbers or ranges (`1 3 5-8`) to tick or untick, `a` or
`n` for all or none, then Enter. Only answering `y` to "Trash N candidates, <size>?" trashes
anything; `q`, Esc then Enter, or Ctrl-C leave everything in place. Without
a terminal (piped or scripted), `clean` is a dry run unless you pass `--trash`.

A dormant project is one with no file changed in 30 days. Trashing, from the
picker or `--trash`, moves each candidate to the Trash and records it in
`~/.local/state/disk-cleanup/history.jsonl` (`$XDG_STATE_HOME` if set). It
never deletes anything: empty the Trash to free the space. On Linux, a
candidate on another disk than your home folder is skipped.

Tool caches are found at known locations, wherever your scan roots are:
Cargo's registry and git caches (`$CARGO_HOME`), Homebrew
(`$HOMEBREW_CACHE`), uv (`$UV_CACHE_DIR`), pip (`$PIP_CACHE_DIR`), bun
(`$BUN_INSTALL_CACHE_DIR`), and npm (`$npm_config_cache`), using each tool's
default folder on macOS or Linux when its variable isn't set. A tool cache
whose owner (`cargo`, `brew`, `uv`, `pip`, `bun`, `npm`…) is running is
**in use**: `scan` marks it `(in use)` (`"in_use": true` in JSON), the picker
greys it out, and nothing trashes it, `--trash` included. The tool never runs
a tool's own clean command; it moves the cache folder to the Trash.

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
```

A tool cache under one of your `excludes` is skipped.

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
| `just run`     | Run the app (`just run -- --help`)   |
| `just test`    | Run tests                            |
| `just lint`    | `cargo fmt --check` + clippy         |
| `just fmt`     | Format the code                      |
| `just check`   | Lint + test                          |

## Secrets

None needed yet. If any come up, copy `.env.example` to `.env` and fill it in.
`.env` is git-ignored.
