# List recipes
default:
    @just --list

# Build debug binary
build:
    cargo build

# Build optimized binary
release:
    cargo build --release

# Run the app (args go straight through: just run scan, just run --help)
run *ARGS:
    cargo run -- {{ARGS}}

# Run all tests
test:
    cargo test

# Review changed TUI snapshots (needs `cargo install cargo-insta`)
snap:
    cargo insta review

# Check formatting and clippy (warnings are errors)
lint:
    cargo fmt --check
    cargo clippy --all-targets -- -D warnings

# Auto-format
fmt:
    cargo fmt

# Regenerate the README screenshots and GIF (macOS; needs `brew install vhs ttyd`).
# Writes about 4 GB to a temp folder and deletes it after.
screenshots:
    #!/bin/sh
    set -eu
    cargo build --release
    demo=$(mktemp -d)
    trap 'rm -rf "$demo"' EXIT
    docs/screenshots/demo-home.sh "$demo" "$PWD/target/release/disk-cleanup"
    DEMO="$demo" vhs docs/screenshots/picker.tape

# Lint + test, what CI and hooks expect
check: lint test
