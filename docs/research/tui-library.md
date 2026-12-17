# Which Rust terminal library for the full-screen picker (#16)

Part of the wayfinder map #15. Researched 2026-12-16.

## Recommendation

Use **ratatui 0.30** with its **crossterm** backend (ratatui's default).

- It works on macOS and Linux, through crossterm. It handles raw mode, the alternate screen, key events (Esc arrives on its own, with no Enter), and resize events.
- `ratatui::init()` turns on raw mode and the alternate screen. It also installs a panic hook that restores the terminal, so a crash never leaves the user's shell in raw mode. `ratatui::restore()` undoes it on a normal exit.
- It has the widgets the picker needs (a scrolling `List` with a selection, `Block`, layout), so we don't write scrolling and redraw logic by hand.
- `TestBackend` (in `ratatui-core`) renders into a buffer that tests can compare. That fits #19, testing without a terminal.
- It costs about 290 kB of release binary and about 2 seconds of clean release build in a toy program (table below).

## What was compared

Facts come from the crates.io API, GitHub, and the crates' own source in the local cargo cache, all on 2026-12-16.

| Crate | Latest | Released | Recent downloads | License | Required deps | Notes |
|---|---|---|---|---|---|---|
| ratatui | 0.30.2 | 2026-06-19 | 32.0 M | MIT | 3 (own sub-crates) | Last commit 2026-12-16. Backends: crossterm (default), termion, termwiz. |
| crossterm | 0.29.0 | 2025-04-05 | 67.4 M | MIT | 4 | Last commit 2026-12-11, but no release for 20 months. |
| termion | 4.0.6 | 2025-11-21 | 4.1 M | MIT | 2 | Unix only, which is fine here. No resize event: needs a SIGWINCH handler of our own. |
| termwiz | 0.23.3 | 2025-03-20 | 18.3 M | MIT | 34 | WezTerm's library. Heavy for a picker. |
| cursive | 0.21.1 | 2024-08-03 | 0.3 M | MIT | 10 | Owns the event loop. No release for over 2 years. |
| dialoguer | 0.12.1 | 2026-12-07 | 20.8 M | MIT | 2 | Prompt widgets. `MultiSelect` is a flat checkbox list, with no groups, details pane, or running total. |

### Size and build time

These are toy binaries: clap + serde_json alone, then plus a raw-mode loop in crossterm, then plus a ratatui `List`. Each was a release build with `strip = true` and its own clean target folder, built offline from the cargo cache on this Mac.

| Build | Binary | Clean release build | Crates in tree |
|---|---|---|---|
| Base (clap, serde_json) | 747 kB | 4.3 s | 35 |
| + crossterm | 901 kB (+154 kB) | 4.1 s | 73 |
| + ratatui (default features) | 1,035 kB (+288 kB) | 6.2 s | 156 |

Turning off ratatui's unused default features (`default-features = false, features = ["crossterm"]`, plus the widgets we use) should cut some of that. Check it when the build ticket adds the dependency.

## Why not the others

- **Plain crossterm** is the smallest, but we would hand-write layout, scrolling, partial redraws, and a way to test rendering. ratatui already does all of that on top of crossterm.
- **termion** has no resize event, a smaller community, and no test backend of its own.
- **termwiz** pulls in 34 required crates.
- **cursive** has had no release since 2024-08 and takes over the event loop, which makes it harder to keep `src/picker.rs` as the state model.
- **dialoguer / console** suit prompts, not a grouped full-screen picker.

## Risks

- crossterm has had no release since 2025-04, though it still gets commits. If it stalls, ratatui can switch to its termion or termwiz backend without changing the picker's code.
- ratatui is pre-1.0 and has breaking minor releases. Pin `0.30`.
- `unsafe_code = "forbid"` applies only to our crate, so dependencies are unaffected.
