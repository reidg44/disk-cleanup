# disk-cleanup

A Rust command-line app for finding and reclaiming disk space: caches, build
artifacts, and other clutter.

Status: `scan` finds build artifacts, and `clean --trash` moves those of
dormant projects to the Trash. The picker, tool caches, app caches, and large
files are still to come.

## Usage

```bash
disk-cleanup scan                  # build artifacts under your home folder, largest first
disk-cleanup scan --root ~/code    # scan another folder for this run
disk-cleanup scan --json           # the same candidates as JSON
disk-cleanup clean                 # dry run: what --trash would move
disk-cleanup clean --trash         # move them to the Trash
```

`clean --trash` moves the build artifacts of dormant projects (no file
changed in 30 days) to the Trash and records each one in
`~/.local/state/disk-cleanup/history.jsonl` (`$XDG_STATE_HOME` if set). It
never deletes anything: empty the Trash to free the space. On Linux, a
candidate on another disk than your home folder is skipped.

`scan` changes nothing on disk. It never enters `~/Library`, the Trash, or
cloud-sync folders, and never follows symlinks.

### Config file

Settings live in `~/.config/disk-cleanup/config.toml` on macOS and Linux
(`$XDG_CONFIG_HOME/disk-cleanup/config.toml` when that is set). Every key is
optional:

```toml
roots = ["~/code", "~/work"]   # scan roots, instead of your home folder
excludes = ["~/code/vendor"]   # added on top of the built-in excludes
dormant_days = 30              # days without changes before a project is dormant
```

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
