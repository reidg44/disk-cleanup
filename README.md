# disk-cleanup

A Rust command-line app for finding and reclaiming disk space: caches, build
artifacts, and other clutter.

Status: scaffold only. No cleanup logic yet.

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
