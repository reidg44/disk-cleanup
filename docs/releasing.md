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
   the PR first if you want a different wording or a bigger bump (then
   someone other than the last pusher approves).
3. The merge runs the workflow again:
   - `Tag and draft release` tags `vX.Y.Z` and makes a draft GitHub release
     from the changelog entry.
   - `Build <target>` builds `disk-cleanup-vX.Y.Z-<target>.tar.gz` for macOS
     (Apple silicon, Intel) and Linux (arm64, x86_64), each with a build
     provenance attestation.
   - `Publish the release` attaches the archives and `SHA256SUMS`, then
     publishes the release. With immutable releases on, its tag and files
     can't change after that.
   - `Open the Homebrew formula PR` opens a PR on
     [`reidg44/homebrew-tap`](https://github.com/reidg44/homebrew-tap) that
     sets `Formula/disk-cleanup.rb` to the new URLs and SHA-256s.
4. Approve and merge the tap PR. Users get the release with
   `brew update && brew upgrade disk-cleanup`.

## Versions

Versions follow semver and come from the `vX.Y.Z` tags (`release-plz.toml`:
`git_only`). The tool isn't on crates.io (`publish = false`). release-plz
picks the bump from the commit messages: before 1.0, a breaking change bumps
the minor version and everything else the patch version.

## Security model

The formula is what users run, so the rule is: nothing reaches
`Formula/disk-cleanup.rb` without Reid approving two PRs (the release PR here
and the formula PR on the tap).

| Risk | Guard |
|---|---|
| A stolen credential pushes to other repos | No long-lived token. A GitHub App makes a token per job that lasts 1 hour and reaches one repo: contents + PRs on `disk-cleanup` for the release PR, contents + PRs on `homebrew-tap` for the formula PR. |
| A PR branch or another workflow reads the app key | The key is a secret of the `release` environment, which only `main` can use. Fork PRs get no secrets at all. |
| Third-party code runs next to the token | The jobs that hold an app token run only pinned actions, then make the token last. release-plz comes from `taiki-e/install-action`, which checks a pinned SHA-256. |
| A crafted version string runs as shell | Values reach `run:` steps through env vars, and the version must match `X.Y.Z`. |
| A release PR changes after approval | The `main` ruleset dismisses stale approvals and needs approval of the latest push. |
| A release's files or tag are swapped later | Immutable releases, plus a ruleset that blocks moving or deleting `v*` tags. |
| A swapped archive goes unnoticed | `SHA256SUMS`, provenance attestations, and the formula pins each SHA-256. |
| A status check is faked by another app | Required checks are tied to the GitHub Actions app (`integration_id` 15368). |
| A pinned action goes stale | Dependabot opens one grouped PR a week. |

The `Tag and draft release` and `Publish the release` jobs use only the
built-in `GITHUB_TOKEN` (this repo only, gone when the job ends).

## One-time setup

The rulesets are in `.github/rulesets/` as JSON for "Import a ruleset":
`main.json` and `release-tags.json` here, `homebrew-tap-main.json` on the
tap (replacing its old checks-only ruleset).

Settings, all as `reidg44`:

- GitHub App "disk-cleanup release": repository permissions Contents and
  Pull requests (read and write), no webhook, installed only on
  `disk-cleanup` and `homebrew-tap`.
- Environment `release`, deployment branches limited to `main`, with
  secret `RELEASE_APP_PRIVATE_KEY` (the app's private key).
- Repository variable `RELEASE_APP_CLIENT_ID` (the app's client ID).
- Releases: immutable releases on.
- Actions: workflow permissions read-only, GitHub Actions can't create or
  approve PRs, approval required for fork PRs from outside contributors.
- Security: secret scanning with push protection, private vulnerability
  reporting.
- Pull requests: allow auto-merge.

## Test the formula locally

`render-formula.sh` takes `DOWNLOAD_BASE` to point the URLs at local
archives (`file:///path/to/dist`). Put the result in a local tap
(`brew tap-new --no-git you/local`), then `brew install you/local/disk-cleanup`
and `brew test you/local/disk-cleanup`.
