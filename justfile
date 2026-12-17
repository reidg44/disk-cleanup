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

# Lint + test, what CI and hooks expect
check: lint test
