# Security

## Reporting a problem

Please report security problems privately, through
[GitHub's private vulnerability reporting](https://github.com/reidg44/disk-cleanup/security/advisories/new),
not in a public issue. You'll get a reply within a week.

A security problem here is anything that could make disk-cleanup move a file
it shouldn't, delete anything permanently (it only ever moves to the Trash),
or run code it shouldn't. It also covers the release pipeline: anything that
could change what `brew install reidg44/tap/disk-cleanup` installs.

## Checking a download

Each release has a `SHA256SUMS` file and a build provenance attestation for
every archive. To check that an archive was built by this repo's release
workflow:

```bash
gh attestation verify disk-cleanup-vX.Y.Z-<target>.tar.gz -R reidg44/disk-cleanup
```

The Homebrew formula pins each archive's SHA-256, so `brew` refuses an
archive that doesn't match.
