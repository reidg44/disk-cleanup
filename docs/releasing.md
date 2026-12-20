# Releasing

Users install with `brew install reidg44/tap/disk-cleanup`. The formula
downloads a prebuilt binary from this repo's GitHub release. Nothing here
needs a manual version bump.

## How a release happens

1. Every push to `main` runs `.github/workflows/release.yml`. Its
   `Release PR` job (release-plz) opens or updates one PR titled
   `chore: release vX.Y.Z`. That PR bumps `version` in `Cargo.toml` and
   `Cargo.lock` and adds the new commits to `CHANGELOG.md`.
2. To ship, approve and merge that PR. Edit `CHANGELOG.md` or the version in
   the PR first if you want a different wording or a bigger bump.
3. The merge runs the workflow again:
   - `Tag and GitHub release` tags `vX.Y.Z` and makes the GitHub release
     from the changelog entry.
   - `Build <target>` builds `disk-cleanup-vX.Y.Z-<target>.tar.gz` for macOS
     (Apple silicon, Intel) and Linux (arm64, x86_64) and attaches each to
     the release.
   - `Update the Homebrew formula` writes `Formula/disk-cleanup.rb` in
     [`reidg44/homebrew-tap`](https://github.com/reidg44/homebrew-tap) with
     the new URLs and SHA-256s (`packaging/homebrew/render-formula.sh`).
4. Users get it with `brew update && brew upgrade disk-cleanup`.

## Versions

Versions follow semver and come from the `vX.Y.Z` tags (`release-plz.toml`:
`git_only`). The tool isn't on crates.io (`publish = false`). release-plz
picks the bump from the commit messages: before 1.0, a breaking change bumps
the minor version and everything else the patch version. To force a version,
edit `Cargo.toml` in the release PR.

## One-time setup

- Secret `RELEASE_TOKEN`: a classic token of `reidg44-agent` with `repo`
  scope. The release PR is opened with it, so CI runs on that PR and Reid can
  approve it (an author can't approve their own PR). The formula push to the
  tap uses it too. Set it with
  `gh secret set RELEASE_TOKEN -R reidg44/disk-cleanup`.
- Ruleset on `main`: PR with one approval, the `check (macos-latest)` and
  `check (ubuntu-latest)` CI jobs, signed commits, no force push or
  deletion.

## Test the formula locally

`render-formula.sh` takes `DOWNLOAD_BASE` to point the URLs at local
archives (`file:///path/to/dist`). Put the result in a local tap
(`brew tap-new --no-git you/local`), then `brew install you/local/disk-cleanup`
and `brew test you/local/disk-cleanup`.
