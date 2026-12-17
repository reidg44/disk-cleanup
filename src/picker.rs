//! The picker: the interactive checklist where the user chooses which
//! candidates to trash. Confirming its summary is the explicit consent to
//! trash (ADR 0001).
//!
//! [`Picker`] holds the state (rows, ticks, totals) and renders it as text, so
//! it is tested without a terminal. [`run_picker`] reads commands line by line
//! from any reader; `main` hands it the terminal.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::{self, BufRead, Write};

use crate::plan::TrashPlan;
use crate::report::{candidates, human_size, in_use_note};
use crate::scan::Candidate;

/// One candidate in the picker and whether it is ticked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The candidate this row shows.
    pub candidate: Candidate,
    /// Whether the candidate will be trashed on confirm.
    pub ticked: bool,
}

/// The picker's state: rows grouped by clutter kind, largest first within a
/// group. Rows are numbered from 1 in that order.
#[derive(Debug, Clone, Default)]
pub struct Picker {
    rows: Vec<Row>,
}

impl Picker {
    /// Builds the picker from a plan: its pre-tickable candidates start
    /// ticked, the ones it left out start unticked. An in-use candidate, or
    /// an irreplaceable one (a large file), never starts ticked.
    #[must_use]
    pub fn new(plan: TrashPlan) -> Self {
        let ticked = plan.to_trash.into_iter().map(|c| {
            let tick = !c.in_use && c.clutter_kind.is_rebuildable();
            (c, tick)
        });
        let unticked = plan.left_out.into_iter().map(|c| (c, false));
        let mut rows: Vec<Row> = ticked
            .chain(unticked)
            .map(|(candidate, ticked)| Row { candidate, ticked })
            .collect();
        rows.sort_by(|a, b| {
            a.candidate
                .clutter_kind
                .cmp(&b.candidate.clutter_kind)
                .then(
                    b.candidate
                        .reclaimable_size
                        .cmp(&a.candidate.reclaimable_size),
                )
                .then(a.candidate.path.cmp(&b.candidate.path))
        });
        Self { rows }
    }

    /// The rows, in display order.
    #[must_use]
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Whether there is nothing to pick from.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Ticks or unticks row `number` (counted from 1).
    ///
    /// # Errors
    /// When there is no such row, or the row is in use and can't be ticked.
    pub fn toggle(&mut self, number: usize) -> Result<(), Refusal> {
        let row = number
            .checked_sub(1)
            .and_then(|i| self.rows.get_mut(i))
            .ok_or(Refusal::NoSuchRow)?;
        if row.candidate.in_use {
            return Err(Refusal::InUse);
        }
        row.ticked = !row.ticked;
        Ok(())
    }

    /// Ticks every build artifact and tool cache that isn't in use, or
    /// unticks every row. App caches and large files keep their ticks: they
    /// are ticked only by number.
    pub fn set_all(&mut self, ticked: bool) {
        for row in &mut self.rows {
            if ticked && !row.candidate.clutter_kind.ticked_by_all() {
                continue;
            }
            row.ticked = ticked && !row.candidate.in_use;
        }
    }

    /// The ticked candidates, in display order.
    #[must_use]
    pub fn ticked(&self) -> Vec<Candidate> {
        self.rows
            .iter()
            .filter(|r| r.ticked)
            .map(|r| r.candidate.clone())
            .collect()
    }

    /// How many rows are ticked.
    #[must_use]
    pub fn ticked_count(&self) -> usize {
        self.rows.iter().filter(|r| r.ticked).count()
    }

    /// Sum of the reclaimable sizes of the ticked candidates.
    #[must_use]
    pub fn ticked_reclaimable_size(&self) -> u64 {
        self.rows
            .iter()
            .filter(|r| r.ticked)
            .map(|r| r.candidate.reclaimable_size)
            .sum()
    }

    /// The checklist: a heading per clutter kind with its rows, then the
    /// running total of what's ticked.
    #[must_use]
    pub fn render(&self) -> String {
        let mut out = String::new();
        let width = self.rows.len().to_string().len();
        let mut group = None;
        for (i, row) in self.rows.iter().enumerate() {
            let kind = row.candidate.clutter_kind;
            if group != Some(kind) {
                group = Some(kind);
                let members = self
                    .rows
                    .iter()
                    .filter(|r| r.candidate.clutter_kind == kind);
                let _ = writeln!(
                    out,
                    "{} ({}, {})",
                    kind.group_title(),
                    members.clone().count(),
                    human_size(members.map(|r| r.candidate.reclaimable_size).sum())
                );
            }
            let line = format!(
                "  [{}] {:>width$}  {:>9}  {}{}",
                match (row.candidate.in_use, row.ticked) {
                    (true, _) => '-',
                    (false, true) => 'x',
                    (false, false) => ' ',
                },
                i + 1,
                human_size(row.candidate.reclaimable_size),
                row.candidate.path.display(),
                in_use_note(&row.candidate)
            );
            if row.candidate.in_use {
                // Greyed out (dim), as the picker only runs in a terminal.
                let _ = writeln!(out, "{DIM}{line}{RESET}");
            } else {
                let _ = writeln!(out, "{line}");
            }
        }
        let _ = writeln!(out, "{}", self.total_line());
        out
    }

    /// "Ticked: N of M candidates, <size>".
    #[must_use]
    pub fn total_line(&self) -> String {
        format!(
            "Ticked: {} of {}, {}",
            self.ticked_count(),
            candidates(self.rows.len()),
            human_size(self.ticked_reclaimable_size())
        )
    }

    /// The confirm summary: "Trash N candidates, <size>? [y/N] ".
    #[must_use]
    pub fn confirm_question(&self) -> String {
        format!(
            "Trash {}, {}? [y/N] ",
            candidates(self.ticked_count()),
            human_size(self.ticked_reclaimable_size())
        )
    }
}

/// Why a row couldn't be ticked or unticked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// There is no row with that number.
    NoSuchRow,
    /// The row is in use: its owner is running.
    InUse,
}

/// Terminal codes that grey out an in-use row, and end the greying.
const DIM: &str = "\x1b[2m";
const RESET: &str = "\x1b[0m";

/// One line typed at the picker's prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Tick or untick these row numbers, each once, in order.
    Toggle(Vec<usize>),
    /// Tick every build artifact and tool cache not in use.
    TickAll,
    /// Untick every row.
    UntickAll,
    /// Done picking: go to the confirm summary.
    Done,
    /// Leave without trashing anything.
    Quit,
}

/// Help shown under the checklist.
const HELP: &str = "Type row numbers or ranges to tick or untick (1 3 5-8), a = all build artifacts and tool caches, n = none, Enter = continue, q (or Esc, then Enter) = quit.";

/// Reads one line typed at the picker's prompt. A picker has `rows` rows; a
/// range is cut off at the last row, so a huge range can't run away.
///
/// # Errors
/// A message for the user when the line isn't a command.
pub fn parse_command(line: &str, rows: usize) -> Result<Command, String> {
    let line = line.trim();
    match line.to_ascii_lowercase().as_str() {
        "" => return Ok(Command::Done),
        "a" | "all" => return Ok(Command::TickAll),
        "n" | "none" => return Ok(Command::UntickAll),
        "q" | "quit" | "\u{1b}" => return Ok(Command::Quit),
        _ if line.contains('\u{1b}') => {
            return Err(format!(
                "Arrow and other special keys don't work here. {HELP}"
            ));
        }
        _ => {}
    }
    let mut numbers = BTreeSet::new();
    for part in line.split(|c: char| c.is_whitespace() || c == ',') {
        if part.is_empty() {
            continue;
        }
        let bad = || format!("`{part}` isn't a row number or range. {HELP}");
        if let Some((from, to)) = part.split_once('-') {
            let from: usize = from.parse().map_err(|_| bad())?;
            let to: usize = to.parse().map_err(|_| bad())?;
            if from > to {
                return Err(bad());
            }
            // Past the last row, keep only `from`, so it's reported missing.
            numbers.extend(from..=to.min(rows.max(from)));
        } else {
            numbers.insert(part.parse().map_err(|_| bad())?);
        }
    }
    Ok(Command::Toggle(numbers.into_iter().collect()))
}

/// Runs the picker: shows the checklist, reads commands from `input` until
/// the user continues or quits, then asks the confirm summary.
///
/// Returns the ticked candidates only when the user answers yes. Quitting,
/// answering anything but yes, or end of input returns `None`: nothing is
/// trashed.
///
/// # Errors
/// When reading `input` or writing `output` fails.
pub fn run_picker(
    mut picker: Picker,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> io::Result<Option<Vec<Candidate>>> {
    write!(output, "{}{HELP}\n> ", picker.render())?;
    output.flush()?;
    loop {
        let Some(line) = read_line(input)? else {
            writeln!(output)?;
            return Ok(None);
        };
        match parse_command(&line, picker.rows().len()) {
            Ok(Command::Quit) => return Ok(None),
            Ok(Command::Done) => break,
            Ok(Command::TickAll) => picker.set_all(true),
            Ok(Command::UntickAll) => picker.set_all(false),
            Ok(Command::Toggle(numbers)) => {
                let mut missing = Vec::new();
                let mut in_use = Vec::new();
                for n in numbers {
                    match picker.toggle(n) {
                        Ok(()) => {}
                        Err(Refusal::NoSuchRow) => missing.push(n.to_string()),
                        Err(Refusal::InUse) => in_use.push(n.to_string()),
                    }
                }
                if !missing.is_empty() {
                    writeln!(output, "No row {}.", missing.join(", "))?;
                }
                if !in_use.is_empty() {
                    writeln!(
                        output,
                        "Row {} in use (its owner is running), so it can't be ticked.",
                        in_use.join(", ")
                    )?;
                }
            }
            Err(message) => {
                write!(output, "{message}\n> ")?;
                output.flush()?;
                continue;
            }
        }
        write!(output, "{}> ", picker.render())?;
        output.flush()?;
    }

    if picker.ticked().is_empty() {
        writeln!(output, "Nothing is ticked.")?;
        return Ok(None);
    }
    write!(output, "{}", picker.confirm_question())?;
    output.flush()?;
    let answer = read_line(input)?.unwrap_or_default();
    let yes = matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes");
    Ok(yes.then(|| picker.ticked()))
}

/// One line from `input`, or `None` at end of input.
fn read_line(input: &mut dyn BufRead) -> io::Result<Option<String>> {
    let mut line = String::new();
    Ok((input.read_line(&mut line)? > 0).then_some(line))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::path::PathBuf;

    use super::*;
    use crate::scan::ClutterKind;

    fn candidate(path: &str, size: u64) -> Candidate {
        Candidate {
            clutter_kind: ClutterKind::BuildArtifact,
            path: PathBuf::from(path),
            reclaimable_size: size,
            owners: Vec::new(),
            in_use: false,
        }
    }

    /// Dormant `/old/target` (5 kB) and `/b/target` (2 kB) are pre-tickable;
    /// active `/new/node_modules` (7 kB) was left out.
    fn sample() -> Picker {
        Picker::new(TrashPlan {
            to_trash: vec![
                candidate("/old/target", 5_000),
                candidate("/b/target", 2_000),
            ],
            left_out: vec![candidate("/new/node_modules", 7_000)],
        })
    }

    fn run(input: &str) -> (Option<Vec<Candidate>>, String) {
        let mut out = Vec::new();
        let picked = run_picker(sample(), &mut Cursor::new(input), &mut out).unwrap();
        (picked, String::from_utf8(out).unwrap())
    }

    fn paths(candidates: &[Candidate]) -> Vec<&str> {
        candidates
            .iter()
            .map(|c| c.path.to_str().unwrap())
            .collect()
    }

    #[test]
    fn pre_tickable_start_ticked_and_others_unticked() {
        let picker = sample();
        let state: Vec<(&str, bool)> = picker
            .rows()
            .iter()
            .map(|r| (r.candidate.path.to_str().unwrap(), r.ticked))
            .collect();
        assert_eq!(
            state,
            vec![
                ("/new/node_modules", false),
                ("/old/target", true),
                ("/b/target", true),
            ],
            "largest first within the group"
        );
        assert_eq!(picker.ticked_reclaimable_size(), 7_000);
    }

    #[test]
    fn render_groups_rows_by_kind_with_a_running_total() {
        let mut picker = sample();
        let text = picker.render();
        assert_eq!(
            text,
            "Build artifacts (3, 14.0 kB)\n\
             \x20 [ ] 1     7.0 kB  /new/node_modules\n\
             \x20 [x] 2     5.0 kB  /old/target\n\
             \x20 [x] 3     2.0 kB  /b/target\n\
             Ticked: 2 of 3 candidates, 7.0 kB\n"
        );
        picker.toggle(1).unwrap();
        assert!(
            picker
                .render()
                .ends_with("Ticked: 3 of 3 candidates, 14.0 kB\n")
        );
    }

    #[test]
    fn toggle_set_all_and_missing_rows() {
        let mut picker = sample();
        assert_eq!(picker.toggle(2), Ok(()));
        assert_eq!(paths(&picker.ticked()), vec!["/b/target"]);
        assert_eq!(picker.toggle(0), Err(Refusal::NoSuchRow));
        assert_eq!(picker.toggle(4), Err(Refusal::NoSuchRow));
        picker.set_all(true);
        assert_eq!(picker.ticked().len(), 3);
        picker.set_all(false);
        assert_eq!(picker.ticked(), Vec::new());
        assert_eq!(picker.ticked_reclaimable_size(), 0);
    }

    #[test]
    fn confirm_question_shows_count_and_size() {
        assert_eq!(
            sample().confirm_question(),
            "Trash 2 candidates, 7.0 kB? [y/N] "
        );
    }

    /// A free tool cache (pre-ticked) and one in use, beside the sample.
    fn with_tool_caches() -> Picker {
        let cache = |path: &str, size, in_use| Candidate {
            clutter_kind: ClutterKind::ToolCache,
            owners: vec!["cargo".to_owned()],
            in_use,
            ..candidate(path, size)
        };
        Picker::new(TrashPlan {
            to_trash: vec![candidate("/old/target", 5_000), cache("/uv", 3_000, false)],
            left_out: vec![cache("/cargo/registry", 9_000, true)],
        })
    }

    #[test]
    fn in_use_rows_are_greyed_and_never_ticked() {
        let mut picker = with_tool_caches();
        let text = picker.render();
        assert!(text.contains("Tool caches (2, 12.0 kB)\n"), "{text}");
        assert!(text.contains("  [x] 3     3.0 kB  /uv\n"), "{text}");
        assert!(
            text.contains("\x1b[2m  [-] 2     9.0 kB  /cargo/registry  (in use)\x1b[0m\n"),
            "{text}"
        );
        assert_eq!(picker.toggle(2), Err(Refusal::InUse));
        picker.set_all(true);
        assert_eq!(paths(&picker.ticked()), vec!["/old/target", "/uv"]);
    }

    #[test]
    fn ticking_an_in_use_row_says_why() {
        let mut out = Vec::new();
        let picked =
            run_picker(with_tool_caches(), &mut Cursor::new("2\n\ny\n"), &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(out.contains("Row 2 in use (its owner is running)"), "{out}");
        assert_eq!(paths(&picked.unwrap()), vec!["/old/target", "/uv"]);
    }

    #[test]
    fn parses_commands() {
        assert_eq!(parse_command("\n", 9), Ok(Command::Done));
        assert_eq!(parse_command("A", 9), Ok(Command::TickAll));
        assert_eq!(parse_command("n", 9), Ok(Command::UntickAll));
        assert_eq!(parse_command("q", 9), Ok(Command::Quit));
        assert_eq!(parse_command("\u{1b}\n", 9), Ok(Command::Quit));
        assert_eq!(
            parse_command("1 3-5,7", 9),
            Ok(Command::Toggle(vec![1, 3, 4, 5, 7]))
        );
        assert!(parse_command("x", 9).is_err());
        assert!(parse_command("5-3", 9).is_err());
    }

    #[test]
    fn arrow_keys_are_refused_not_quit() {
        let err = parse_command("\u{1b}[A\n", 9).unwrap_err();
        assert!(err.starts_with("Arrow and other special keys"), "{err}");
    }

    #[test]
    fn repeats_count_once_and_ranges_stop_at_the_last_row() {
        assert_eq!(parse_command("2 2 1-2", 9), Ok(Command::Toggle(vec![1, 2])));
        assert_eq!(
            parse_command("2-18446744073709551615", 3),
            Ok(Command::Toggle(vec![2, 3]))
        );
        assert_eq!(parse_command("7-9", 3), Ok(Command::Toggle(vec![7])));
    }

    #[test]
    fn yes_returns_the_ticked_candidates() {
        let (picked, out) = run("1\n3\n\ny\n");
        assert_eq!(
            paths(&picked.unwrap()),
            vec!["/new/node_modules", "/old/target"]
        );
        assert!(out.contains("Trash 2 candidates, 12.0 kB? [y/N] "), "{out}");
    }

    #[test]
    fn no_esc_quit_or_end_of_input_trash_nothing() {
        for input in [
            "\nn\n",
            "\n\n",
            "\n\u{1b}\n",
            "q\n",
            "\u{1b}\n",
            "1\n",
            "\n",
        ] {
            let (picked, _) = run(input);
            assert_eq!(picked, None, "input {input:?}");
        }
    }

    #[test]
    fn nothing_ticked_skips_the_question() {
        let (picked, out) = run("n\n\n");
        assert_eq!(picked, None);
        assert!(out.contains("Nothing is ticked."), "{out}");
        assert!(!out.contains("[y/N]"), "{out}");
    }

    #[test]
    fn bad_input_and_missing_rows_get_a_message() {
        let (picked, out) = run("zz\n9\n\ny\n");
        assert!(out.contains("`zz` isn't a row number or range"), "{out}");
        assert!(out.contains("No row 9."), "{out}");
        assert_eq!(picked.unwrap().len(), 2);
    }
}
