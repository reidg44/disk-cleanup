# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.4](https://github.com/reidg44/disk-cleanup/compare/v0.1.3...v0.1.4) - 2026-12-29

### Other

- Merge pull request #56 from reidg44/docker-prune
- List separate Docker builders' build cache in the picker
- Say in the picker when Docker has nothing to prune
- Pick which Docker build cache and dangling images to delete
- Prune only Docker's build cache and dangling images
- Prune Docker from clean's picker, never volumes
- Look up the latest release in the README's binary install steps

## [0.1.3](https://github.com/reidg44/disk-cleanup/compare/v0.1.2...v0.1.3) - 2026-12-21

### Other

- Re-record the README screenshots with the readable picker colors
- Merge remote-tracking branch 'origin/treemap-contrast' into readme-screenshots
- Make the picker's cursor bar readable under pastel terminal themes
- Add an app cache that is not in use to the screenshot demo
- Make treemap labels readable under pastel terminal themes
- Rewrite the README with screenshots, features, and full install steps
- Show paths under your home folder as ~/ in scan, clean's dry run, and the picker

## [0.1.2](https://github.com/reidg44/disk-cleanup/compare/v0.1.1...v0.1.2) - 2026-12-21

### Other

- Show candidates removed since the scan as "Already gone", not errors

## [0.1.1](https://github.com/reidg44/disk-cleanup/compare/v0.1.0...v0.1.1) - 2026-12-21

### Other

- Click, Shift-click, and scroll in the picker; m turns the mouse off
- Tick a run of rows in the picker with Shift+↑/↓
- Note the v0.1.0 release in STATUS.md
- Bump the actions group with 3 updates

## [0.1.0](https://github.com/reidg44/disk-cleanup/releases/tag/v0.1.0) - 2026-12-20

### Other

- Harden the release pipeline
- Note the going-public steps left in STATUS.md
- Fix CI on Linux and for betterleaks 2
- Add CI, a release pipeline, and the Homebrew install
- Treat a cache with a file open in it as in use
- Move and tick in the picker's treemap ([#38](https://github.com/reidg44/disk-cleanup/pull/38))
- Name the candidates that grew most since the last scan ([#37](https://github.com/reidg44/disk-cleanup/pull/37))
- Name t in the picker's hint line at every width ([#35](https://github.com/reidg44/disk-cleanup/pull/35))
- Show the picker's candidates as a treemap on t ([#35](https://github.com/reidg44/disk-cleanup/pull/35))
- Drop the extra -- from just run's documented usage
- Record scan totals and show what grew since the last scan ([#34](https://github.com/reidg44/disk-cleanup/pull/34))
- Scan on several threads ([#36](https://github.com/reidg44/disk-cleanup/pull/36))
- Show Docker's disk image and APFS local snapshots after scan's results ([#33](https://github.com/reidg44/disk-cleanup/pull/33))
- Point STATUS.md past the scan timing study ([#32](https://github.com/reidg44/disk-cleanup/pull/32))
- Keep a candidate out of every scan from the picker ([#31](https://github.com/reidg44/disk-cleanup/pull/31))
- Pick what to restore in the picker ([#30](https://github.com/reidg44/disk-cleanup/pull/30))
- Show free disk space before and after trashing ([#29](https://github.com/reidg44/disk-cleanup/pull/29))
- Recognize Dart, SvelteKit, Nuxt, Turborepo, Parcel, and Terraform build artifacts ([#28](https://github.com/reidg44/disk-cleanup/pull/28))
- Find Xcode DerivedData, Go, pnpm, and yarn tool caches ([#27](https://github.com/reidg44/disk-cleanup/pull/27))
- Trash through NSFileManager from the picker too ([#26](https://github.com/reidg44/disk-cleanup/pull/26))
- Explain the picker's colors on h ([#25](https://github.com/reidg44/disk-cleanup/pull/25))
- Show a progress line while scanning ([#24](https://github.com/reidg44/disk-cleanup/pull/24))
- Point STATUS.md at #24
- Stop trashing after the current candidate on Ctrl-C ([#23](https://github.com/reidg44/disk-cleanup/pull/23))
- Point STATUS.md at #23 after #22's hand check
- Open the full-screen picker in clean ([#22](https://github.com/reidg44/disk-cleanup/pull/22))
- Add the picker's key-driven state model ([#21](https://github.com/reidg44/disk-cleanup/pull/21))
- Map Linux app-cache folders to their process names ([#12](https://github.com/reidg44/disk-cleanup/pull/12))
- Point STATUS.md at the TUI build tickets #21-#23
- Point STATUS.md at the TUI build tickets after #18
- Record the TUI testing and confirm decisions (#19, #20)
- Add restore, and trash through Finder from the picker
- Point STATUS.md at the TUI map after #17
- Point STATUS.md at the TUI map's next decisions
- Point STATUS.md at the TUI wayfinder map ([#15](https://github.com/reidg44/disk-cleanup/pull/15))
- Point STATUS.md at #12 after grooming
- Read npm's cache= from the user's .npmrc ([#14](https://github.com/reidg44/disk-cleanup/pull/14))
- clean lists denied folders and offers Full Disk Access ([#11](https://github.com/reidg44/disk-cleanup/pull/11))
- Hide app caches under app_cache_min ([#10](https://github.com/reidg44/disk-cleanup/pull/10))
- Point STATUS.md at the groomed backlog (#10, #11, #14)
- Ask for macOS permission for protected folders ([#9](https://github.com/reidg44/disk-cleanup/pull/9))
- Find app caches, never pre-ticked ([#7](https://github.com/reidg44/disk-cleanup/pull/7))
- Find large files in a not-rebuildable section ([#8](https://github.com/reidg44/disk-cleanup/pull/8))
- Find tool caches and skip ones in use ([#6](https://github.com/reidg44/disk-cleanup/pull/6))
- clean opens an interactive picker in a terminal ([#5](https://github.com/reidg44/disk-cleanup/pull/5))
- clean --trash moves dormant build artifacts to the Trash ([#4](https://github.com/reidg44/disk-cleanup/pull/4))
- Read scan roots and excludes from config.toml ([#3](https://github.com/reidg44/disk-cleanup/pull/3))
- Scan finds build artifacts and shows reclaimable size ([#2](https://github.com/reidg44/disk-cleanup/pull/2))
- Record v1 domain model: glossary, ADRs, safety rule
- Configure agent skills: GitHub issues, triage labels, domain docs
- Scaffold Rust disk-cleanup project
- Initial commit
