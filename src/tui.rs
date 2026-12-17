//! The full-screen picker: the terminal side of [`Picker`].
//!
//! [`to_key`] turns a terminal key event into a [`Key`], [`Screen`] adds the
//! confirm dialog (#20) and the too-small screen to the picker's state, and
//! [`draw`] renders it all in the A+ layout (#18) with named ANSI colors only,
//! so light and dark themes pick their own shades. [`run`] is the thin event
//! loop; it is the only part that needs a real terminal, so it isn't tested.
//!
//! Confirming the dialog with `y` is the explicit consent to trash
//! (ADR 0001). Every other way out trashes nothing.

use std::io;

use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::picker::{Action, Entry, Key, Picker, Row};
use crate::report::{candidates, human_size};
use crate::scan::{Candidate, ClutterKind};

/// The smallest screen the picker draws in. Below it, only the too-small
/// screen shows.
pub const MIN_WIDTH: u16 = 60;
/// See [`MIN_WIDTH`].
pub const MIN_HEIGHT: u16 = 10;

/// Width of the confirm dialog, border included.
const DIALOG_WIDTH: u16 = 44;

/// The key a terminal key event stands for, or `None` for a key the picker
/// ignores. Only presses count: a release or repeat event is dropped, so a
/// key never acts twice. In raw mode Ctrl-C arrives as a key, not a signal.
#[must_use]
pub fn to_key(event: &KeyEvent) -> Option<Key> {
    if event.kind != KeyEventKind::Press {
        return None;
    }
    let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
    Some(match event.code {
        KeyCode::Char('c' | 'C') if ctrl => Key::CtrlC,
        KeyCode::Char(_) if ctrl => return None,
        KeyCode::Char(' ') => Key::Space,
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Esc,
        KeyCode::Backspace => Key::Backspace,
        _ => return None,
    })
}

/// What the full-screen picker does after a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Keep going.
    Continue,
    /// The user answered `y` in the confirm dialog: trash these.
    Trash(Vec<Candidate>),
    /// Leave without trashing anything.
    Quit,
}

/// The full-screen picker's state: the picker, and whether the confirm
/// dialog is open.
#[derive(Debug, Clone)]
pub struct Screen {
    picker: Picker,
    confirming: bool,
}

impl Screen {
    /// A screen showing `picker`, with the dialog closed.
    #[must_use]
    pub fn new(picker: Picker) -> Self {
        Self {
            picker,
            confirming: false,
        }
    }

    /// The picker it shows.
    #[must_use]
    pub fn picker(&self) -> &Picker {
        &self.picker
    }

    /// Whether the confirm dialog is open.
    #[must_use]
    pub fn is_confirming(&self) -> bool {
        self.confirming
    }

    /// Reacts to one key. On a screen smaller than [`MIN_WIDTH`] x
    /// [`MIN_HEIGHT`] (`too_small`), only `q` and Ctrl-C act. In the confirm
    /// dialog only `y` trashes; `n`, Esc and Enter go back to the picker with
    /// the ticks kept, and `q` and Ctrl-C quit.
    pub fn handle(&mut self, key: Key, too_small: bool) -> Outcome {
        if too_small {
            return match key {
                Key::Char('q') | Key::CtrlC => Outcome::Quit,
                _ => Outcome::Continue,
            };
        }
        if self.confirming {
            match key {
                Key::Char('y' | 'Y') => return Outcome::Trash(self.picker.ticked()),
                Key::Char('n' | 'N') | Key::Esc | Key::Enter => self.confirming = false,
                Key::Char('q') | Key::CtrlC => return Outcome::Quit,
                _ => {}
            }
            return Outcome::Continue;
        }
        match self.picker.handle(key) {
            Action::Continue => Outcome::Continue,
            Action::Confirm => {
                self.confirming = true;
                Outcome::Continue
            }
            Action::Quit => Outcome::Quit,
        }
    }
}

/// Whether a `width` x `height` screen is too small for the picker.
#[must_use]
pub fn too_small(width: u16, height: u16) -> bool {
    width < MIN_WIDTH || height < MIN_HEIGHT
}

/// Runs the full-screen picker in the terminal until the user trashes or
/// quits. Returns the candidates to trash only when the user answers `y`.
///
/// The terminal is restored before this returns, on every path, and on a
/// panic too (`ratatui::try_init` installs a hook), so whatever runs next
/// prints to a normal terminal.
///
/// # Errors
/// When the terminal can't be set up, drawn, or read.
pub fn run(picker: Picker) -> io::Result<Option<Vec<Candidate>>> {
    let mut terminal = ratatui::try_init()?;
    let result = event_loop(&mut terminal, Screen::new(picker));
    ratatui::restore();
    result
}

/// Draws, reads a key, and hands it to the screen, until it trashes or
/// quits. A resize just redraws.
fn event_loop(
    terminal: &mut DefaultTerminal,
    mut screen: Screen,
) -> io::Result<Option<Vec<Candidate>>> {
    loop {
        terminal.draw(|frame| draw(frame, &screen))?;
        let Event::Key(event) = event::read()? else {
            continue;
        };
        let Some(key) = to_key(&event) else {
            continue;
        };
        let size = terminal.size()?;
        match screen.handle(key, too_small(size.width, size.height)) {
            Outcome::Continue => {}
            Outcome::Trash(chosen) => return Ok(Some(chosen)),
            Outcome::Quit => return Ok(None),
        }
    }
}

/// Renders the screen: the picker in the A+ layout, the confirm dialog over
/// it when open, or only the too-small screen.
pub fn draw(frame: &mut Frame, screen: &Screen) {
    let area = frame.area();
    if too_small(area.width, area.height) {
        draw_too_small(frame, area);
        return;
    }
    let picker = &screen.picker;
    let [title, list, details, hints] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(5),
        Constraint::Length(1),
    ])
    .areas(area);
    frame.render_widget(title_line(picker), title);
    draw_list(frame, picker, list);
    draw_details(frame, picker, details);
    frame.render_widget(hint_line(picker, hints.width), hints);
    if screen.confirming {
        draw_dialog(frame, picker, area);
    }
}

/// "disk-cleanup clean" on cyan, then the ticked count and size.
fn title_line(picker: &Picker) -> Line<'static> {
    Line::from(vec![
        Span::raw(" disk-cleanup clean ").black().on_cyan(),
        Span::raw("  Ticked: "),
        Span::raw(format!(
            "{} · {}",
            picker.ticked_count(),
            human_size(picker.ticked_reclaimable_size())
        ))
        .green()
        .bold(),
    ])
}

/// The Candidates box: group headers and rows, scrolled to keep the cursor
/// in view.
fn draw_list(frame: &mut Frame, picker: &Picker, area: Rect) {
    let block = Block::bordered()
        .border_style(Style::new().cyan())
        .title(Line::from(" Candidates ").bold());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let entries = picker.visible();
    let height = usize::from(inner.height);
    let width = usize::from(inner.width);
    let first = picker.cursor().saturating_sub(height.saturating_sub(1));
    let lines: Vec<Line> = entries
        .iter()
        .enumerate()
        .skip(first)
        .take(height)
        .map(|(i, entry)| {
            let line = match *entry {
                Entry::Header(kind) => header_line(picker, kind),
                Entry::Row(row) => row_line(&picker.rows()[row], width),
            };
            if i == picker.cursor() {
                cursor_bar(&line, width)
            } else {
                line
            }
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

/// A group header: fold mark and name in the group's color, then its counts.
fn header_line(picker: &Picker, kind: ClutterKind) -> Line<'static> {
    let fold = if picker.is_collapsed(kind) {
        '▸'
    } else {
        '▾'
    };
    Line::from(vec![
        Span::raw(format!("{fold} {}", group_name(kind)))
            .fg(kind_color(kind))
            .bold(),
        Span::raw(format!("  {}", group_counts(picker, kind))).dim(),
    ])
}

/// "2/3 ticked · 7.0 kB of 14.0 kB".
fn group_counts(picker: &Picker, kind: ClutterKind) -> String {
    let stats = picker.group_stats(kind);
    let ticked: u64 = picker
        .rows()
        .iter()
        .filter(|r| r.ticked && r.candidate.clutter_kind == kind)
        .map(|r| r.candidate.reclaimable_size)
        .sum();
    format!(
        "{}/{} ticked · {} of {}",
        stats.ticked,
        stats.count,
        human_size(ticked),
        human_size(stats.reclaimable_size)
    )
}

/// A row: mark, size in 8 columns, and the path, cut from the front to fit.
/// An in-use row is all grey, with a red "in use".
fn row_line(row: &Row, width: usize) -> Line<'static> {
    let c = &row.candidate;
    let note = if c.in_use { "  in use" } else { "" };
    let path = fit(
        &c.path.display().to_string(),
        width.saturating_sub(4 + 3 + 1 + 8 + 2 + note.len()),
    );
    if c.in_use {
        return Line::from(vec![
            Span::raw(format!(
                "    [-] {:>8}  {path}",
                human_size(c.reclaimable_size)
            ))
            .dark_gray(),
            Span::raw(note).red(),
        ]);
    }
    let mark = if row.ticked {
        Span::raw("[x]").green().bold()
    } else {
        Span::raw("[ ]").dark_gray()
    };
    Line::from(vec![
        Span::raw("    "),
        mark,
        Span::raw(" "),
        size_span(c.reclaimable_size),
        Span::raw(format!("  {path}")),
    ])
}

/// The cursor row: one full-width bar, bold white on blue, whatever the
/// row's own colors.
fn cursor_bar(line: &Line, width: usize) -> Line<'static> {
    let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    Line::from(format!("{text:<width$}"))
        .white()
        .on_blue()
        .bold()
}

/// A size in 8 columns: yellow from 1 GB, bold red from 10 GB.
fn size_span(bytes: u64) -> Span<'static> {
    let span = Span::raw(format!("{:>8}", human_size(bytes)));
    if bytes >= 10_000_000_000 {
        span.red().bold()
    } else if bytes >= 1_000_000_000 {
        span.yellow()
    } else {
        span
    }
}

/// `path`, or its end after "…" when it is wider than `width`, so the
/// telling part shows: "…/Caches/JetBrains/IntelliJIdea2025.3".
fn fit(path: &str, width: usize) -> String {
    let len = path.chars().count();
    if len <= width || width < 2 {
        return path.to_owned();
    }
    let tail: String = path.chars().skip(len - (width - 1)).collect();
    format!("…{tail}")
}

/// Each clutter kind's color in the picker.
fn kind_color(kind: ClutterKind) -> Color {
    match kind {
        ClutterKind::BuildArtifact => Color::Blue,
        ClutterKind::ToolCache => Color::Magenta,
        ClutterKind::AppCache => Color::Yellow,
        ClutterKind::LargeFile => Color::Red,
    }
}

/// The Details box: what's under the cursor, in a border of its group's
/// color.
fn draw_details(frame: &mut Frame, picker: &Picker, area: Rect) {
    let (lines, color) = match picker.visible().get(picker.cursor()) {
        Some(Entry::Row(i)) => {
            let row = &picker.rows()[*i];
            (row_details(row), kind_color(row.candidate.clutter_kind))
        }
        Some(Entry::Header(kind)) => (
            vec![
                Line::from(group_name(*kind)).fg(kind_color(*kind)).bold(),
                Line::from(group_counts(picker, *kind)),
                Line::from("Space ticks or unticks the whole group (in-use rows stay unticked).")
                    .dim(),
            ],
            kind_color(*kind),
        ),
        None => (
            vec![Line::from("No candidates match the filter.").dim()],
            Color::Gray,
        ),
    };
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_style(Style::new().fg(color))
                .title(Line::from(" Details ").bold()),
        ),
        area,
    );
}

/// A row's details: full path; size and owner; why it is or isn't
/// pre-ticked.
fn row_details(row: &Row) -> Vec<Line<'static>> {
    let c = &row.candidate;
    let size = size_span(c.reclaimable_size);
    let mut second = vec![Span::styled(size.content.trim_start().to_owned(), size.style).bold()];
    if !c.owners.is_empty() {
        second.push(Span::raw(format!(" · {}, ", c.owners.join(", "))));
        second.push(if c.in_use {
            Span::raw("in use").red().bold()
        } else {
            Span::raw("not running").green()
        });
    }
    let why = Span::raw(reason(row));
    let why = if c.in_use {
        why.red()
    } else if row.ticked {
        why.green()
    } else {
        why.yellow()
    };
    vec![
        Line::from(c.path.display().to_string()).bold(),
        Line::from(second),
        Line::from(why),
    ]
}

/// Why a row is or isn't pre-ticked.
fn reason(row: &Row) -> &'static str {
    let c = &row.candidate;
    if c.in_use {
        return "In use: its owner is running, so it can't be ticked.";
    }
    match (c.clutter_kind, row.pre_tickable) {
        (ClutterKind::BuildArtifact, true) => {
            "Pre-ticked: its project looks dormant, and a build recreates it."
        }
        (ClutterKind::BuildArtifact, false) => "Not pre-ticked: its project changed recently.",
        (ClutterKind::ToolCache, _) => "Pre-ticked: its tool downloads it again when needed.",
        (ClutterKind::AppCache, _) => "Never pre-ticked: clearing it may log you out of its app.",
        (ClutterKind::LargeFile, _) => "Never pre-ticked: it can't be rebuilt.",
    }
}

/// The key hints, or instead: the picker's message, or the filter being
/// typed.
fn hint_line(picker: &Picker, width: u16) -> Line<'static> {
    if let Some(message) = picker.message() {
        return Line::from(message).yellow();
    }
    if picker.is_typing_filter() {
        return Line::from(vec![
            Span::raw("Filter: "),
            Span::raw(picker.filter().to_owned()).bold(),
            Span::raw("▏  Enter done · Esc clear").dim(),
        ]);
    }
    let key = |s: &'static str| Span::raw(s).cyan().bold();
    let words = |s: &'static str| Span::raw(s).dim();
    let mut spans = if width < 80 {
        vec![
            key("↑↓←→"),
            words(" move/fold · "),
            key("Space"),
            words(" tick · "),
            key("a n"),
            words(" · "),
            key("/"),
            words(" filter · "),
            key("Enter"),
            words(" · "),
            key("q"),
        ]
    } else {
        vec![
            key("↑↓"),
            words(" move  "),
            key("←→"),
            words(" fold  "),
            key("Space"),
            words(" tick  "),
            key("a"),
            words("/"),
            key("n"),
            words(" all/none  "),
            key("/"),
            words(" filter  "),
            key("Enter"),
            words(" trash…  "),
            key("q"),
            words(" quit"),
        ]
    };
    if !picker.filter().is_empty() {
        spans.insert(0, Span::raw(format!("[/{}] ", picker.filter())).cyan());
    }
    Line::from(spans)
}

/// The confirm dialog, centered over the picker: the total, the ticked
/// count and size per group, and the keys.
fn draw_dialog(frame: &mut Frame, picker: &Picker, area: Rect) {
    let mut lines = vec![
        Line::from(format!(
            "Trash {}, {}?",
            candidates(picker.ticked_count()),
            human_size(picker.ticked_reclaimable_size())
        ))
        .bold(),
        Line::from(""),
    ];
    for kind in [
        ClutterKind::BuildArtifact,
        ClutterKind::ToolCache,
        ClutterKind::AppCache,
        ClutterKind::LargeFile,
    ] {
        let ticked: Vec<&Row> = picker
            .rows()
            .iter()
            .filter(|r| r.ticked && r.candidate.clutter_kind == kind)
            .collect();
        if !ticked.is_empty() {
            let size = ticked.iter().map(|r| r.candidate.reclaimable_size).sum();
            lines.push(Line::from(format!(
                "  {:<20}{:>3}  {:>9}",
                group_name(kind),
                ticked.len(),
                human_size(size)
            )));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::raw("y").bold(),
        Span::raw(" trash   "),
        Span::raw("n").bold(),
        Span::raw("/"),
        Span::raw("Esc").bold(),
        Span::raw(" back   [y/N]"),
    ]));
    let height = u16::try_from(lines.len() + 2)
        .unwrap_or(u16::MAX)
        .min(area.height);
    let width = DIALOG_WIDTH.min(area.width);
    let rect = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_style(Style::new().yellow())
                .title(Line::from(" Confirm ").bold()),
        ),
        rect,
    );
}

/// A group's name in the picker: short, so a header has room for its
/// counts. The Details box says why an app cache or large file isn't
/// pre-ticked.
fn group_name(kind: ClutterKind) -> &'static str {
    match kind {
        ClutterKind::BuildArtifact => "Build artifacts",
        ClutterKind::ToolCache => "Tool caches",
        ClutterKind::AppCache => "App caches",
        ClutterKind::LargeFile => "Large files",
    }
}

/// Only this, centered, when the screen is under [`MIN_WIDTH`] x
/// [`MIN_HEIGHT`].
fn draw_too_small(frame: &mut Frame, area: Rect) {
    let lines = vec![
        Line::from("Window too small"),
        Line::from(format!(
            "{}x{}, needs {MIN_WIDTH}x{MIN_HEIGHT}",
            area.width, area.height
        ))
        .dim(),
        Line::from("q quits").dim(),
    ];
    let height = 3.min(area.height);
    let rect = Rect::new(
        area.x,
        area.y + (area.height - height) / 2,
        area.width,
        height,
    );
    frame.render_widget(Paragraph::new(lines).centered(), rect);
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::crossterm::event::KeyEventState;

    use super::*;
    use crate::plan::TrashPlan;

    fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn to_key_maps_presses() {
        let none = KeyModifiers::NONE;
        assert_eq!(to_key(&press(KeyCode::Up, none)), Some(Key::Up));
        assert_eq!(to_key(&press(KeyCode::Down, none)), Some(Key::Down));
        assert_eq!(to_key(&press(KeyCode::Left, none)), Some(Key::Left));
        assert_eq!(to_key(&press(KeyCode::Right, none)), Some(Key::Right));
        assert_eq!(to_key(&press(KeyCode::Char(' '), none)), Some(Key::Space));
        assert_eq!(to_key(&press(KeyCode::Enter, none)), Some(Key::Enter));
        assert_eq!(to_key(&press(KeyCode::Esc, none)), Some(Key::Esc));
        assert_eq!(
            to_key(&press(KeyCode::Backspace, none)),
            Some(Key::Backspace)
        );
        assert_eq!(
            to_key(&press(KeyCode::Char('q'), none)),
            Some(Key::Char('q'))
        );
        assert_eq!(
            to_key(&press(KeyCode::Char('Y'), KeyModifiers::SHIFT)),
            Some(Key::Char('Y'))
        );
        assert_eq!(to_key(&press(KeyCode::PageDown, none)), None);
    }

    #[test]
    fn ctrl_c_is_a_key_and_other_ctrl_letters_are_dropped() {
        let ctrl = KeyModifiers::CONTROL;
        assert_eq!(to_key(&press(KeyCode::Char('c'), ctrl)), Some(Key::CtrlC));
        assert_eq!(to_key(&press(KeyCode::Char('a'), ctrl)), None);
    }

    #[test]
    fn key_releases_and_repeats_are_dropped() {
        for kind in [KeyEventKind::Release, KeyEventKind::Repeat] {
            let event = KeyEvent {
                code: KeyCode::Char('y'),
                modifiers: KeyModifiers::NONE,
                kind,
                state: KeyEventState::NONE,
            };
            assert_eq!(to_key(&event), None, "{kind:?}");
        }
    }

    fn candidate(kind: ClutterKind, path: &str, size: u64, owner: &str, in_use: bool) -> Candidate {
        Candidate {
            clutter_kind: kind,
            path: PathBuf::from(path),
            reclaimable_size: size,
            owners: if owner.is_empty() {
                Vec::new()
            } else {
                vec![owner.to_owned()]
            },
            in_use,
        }
    }

    /// A picker like a real run: two dormant build artifacts and an active
    /// one, a free and an in-use tool cache, an app cache with a long path,
    /// and a large file.
    fn sample() -> Picker {
        use ClutterKind::{AppCache, BuildArtifact, LargeFile, ToolCache};
        Picker::new(TrashPlan {
            to_trash: vec![
                candidate(
                    BuildArtifact,
                    "/Users/me/projects/old-game/target",
                    12_400_000_000,
                    "",
                    false,
                ),
                candidate(
                    BuildArtifact,
                    "/Users/me/projects/photo-sorter/target",
                    2_100_000_000,
                    "",
                    false,
                ),
                candidate(
                    ToolCache,
                    "/Users/me/Library/Caches/pip",
                    850_000_000,
                    "pip",
                    false,
                ),
            ],
            left_out: vec![
                candidate(
                    BuildArtifact,
                    "/Users/me/projects/site/node_modules",
                    640_000_000,
                    "",
                    false,
                ),
                candidate(
                    ToolCache,
                    "/Users/me/.cargo/registry",
                    3_200_000_000,
                    "cargo",
                    true,
                ),
                candidate(
                    AppCache,
                    "/Users/me/Library/Caches/JetBrains/IntelliJIdea2025.3/caches/index",
                    1_300_000_000,
                    "IntelliJIdea2025.3",
                    false,
                ),
                candidate(
                    LargeFile,
                    "/Users/me/Downloads/ubuntu-24.04.iso",
                    6_000_000_000,
                    "",
                    false,
                ),
            ],
        })
    }

    fn screen_after(keys: &[Key]) -> Screen {
        let mut screen = Screen::new(sample());
        for &key in keys {
            assert_eq!(screen.handle(key, false), Outcome::Continue, "{key:?}");
        }
        screen
    }

    fn render(screen: &Screen, width: u16, height: u16) -> Terminal<TestBackend> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, screen)).unwrap();
        terminal
    }

    #[test]
    fn y_in_the_dialog_trashes_the_ticked_rows() {
        let mut screen = screen_after(&[Key::Enter]);
        assert!(screen.is_confirming());
        let Outcome::Trash(chosen) = screen.handle(Key::Char('y'), false) else {
            panic!("y trashes");
        };
        assert_eq!(chosen, screen.picker().ticked());
        assert_eq!(chosen.len(), 3);
    }

    #[test]
    fn n_esc_and_enter_close_the_dialog_with_the_ticks_kept() {
        for key in [Key::Char('n'), Key::Esc, Key::Enter] {
            let mut screen = screen_after(&[Key::Down, Key::Space, Key::Enter]);
            assert_eq!(screen.handle(key, false), Outcome::Continue);
            assert!(!screen.is_confirming(), "{key:?}");
            assert_eq!(screen.picker().ticked_count(), 2, "{key:?}");
        }
    }

    #[test]
    fn q_and_ctrl_c_in_the_dialog_quit_and_other_keys_do_nothing() {
        for key in [Key::Char('q'), Key::CtrlC] {
            assert_eq!(
                screen_after(&[Key::Enter]).handle(key, false),
                Outcome::Quit
            );
        }
        let mut screen = screen_after(&[Key::Enter]);
        for key in [Key::Char('a'), Key::Space, Key::Down, Key::Char('/')] {
            assert_eq!(screen.handle(key, false), Outcome::Continue);
        }
        assert!(screen.is_confirming());
        assert_eq!(screen.picker().ticked_count(), 3);
    }

    #[test]
    fn a_too_small_screen_takes_only_q_and_ctrl_c() {
        let mut screen = Screen::new(sample());
        for key in [Key::Enter, Key::Space, Key::Char('n'), Key::Esc, Key::Down] {
            assert_eq!(screen.handle(key, true), Outcome::Continue, "{key:?}");
        }
        assert_eq!(screen.picker().ticked_count(), 3);
        assert!(!screen.is_confirming());
        assert_eq!(screen.handle(Key::Char('q'), true), Outcome::Quit);
        assert_eq!(screen.handle(Key::CtrlC, true), Outcome::Quit);
    }

    #[test]
    fn snapshots_80x24() {
        let row = screen_after(&[Key::Down, Key::Down]);
        insta::assert_snapshot!("80x24_row", render(&row, 80, 24).backend());
        let header = screen_after(&[Key::Down; 4]);
        insta::assert_snapshot!("80x24_header", render(&header, 80, 24).backend());
        let dialog = screen_after(&[Key::Enter]);
        insta::assert_snapshot!("80x24_dialog", render(&dialog, 80, 24).backend());
    }

    #[test]
    fn snapshots_64x18() {
        // The long app cache path, cut from the front.
        let row = screen_after(&[Key::Down; 8]);
        insta::assert_snapshot!("64x18_row", render(&row, 64, 18).backend());
        let header = screen_after(&[Key::Down; 9]);
        insta::assert_snapshot!("64x18_header", render(&header, 64, 18).backend());
        let dialog = screen_after(&[Key::Enter]);
        insta::assert_snapshot!("64x18_dialog", render(&dialog, 64, 18).backend());
    }

    /// A `width`-wide line with `text` centered as ratatui centers it
    /// (half the width less half the text), dimmed or not.
    fn centered(width: u16, text: &str, dim: bool) -> Line<'static> {
        let width = usize::from(width);
        let left = width / 2 - text.len() / 2;
        let right = width - left - text.len();
        let text = Span::raw(text.to_owned());
        Line::from(vec![
            Span::raw(" ".repeat(left)),
            if dim { text.dim() } else { text },
            Span::raw(" ".repeat(right)),
        ])
    }

    #[test]
    fn under_60x10_only_the_too_small_screen_shows() {
        let screen = Screen::new(sample());
        let blank = |w| centered(w, "", false);
        render(&screen, 59, 10).backend().assert_buffer_lines([
            blank(59),
            blank(59),
            blank(59),
            centered(59, "Window too small", false),
            centered(59, "59x10, needs 60x10", true),
            centered(59, "q quits", true),
            blank(59),
            blank(59),
            blank(59),
            blank(59),
        ]);
        render(&screen, 60, 9).backend().assert_buffer_lines([
            blank(60),
            blank(60),
            blank(60),
            centered(60, "Window too small", false),
            centered(60, "60x9, needs 60x10", true),
            centered(60, "q quits", true),
            blank(60),
            blank(60),
            blank(60),
        ]);
    }

    /// Where `text` first shows in `buffer`, as (x, y).
    fn find(buffer: &Buffer, text: &str) -> (u16, u16) {
        let area = buffer.area;
        for y in 0..area.height {
            let line: String = (0..area.width).map(|x| buffer[(x, y)].symbol()).collect();
            if let Some(byte) = line.find(text) {
                let x = line[..byte].chars().count();
                return (u16::try_from(x).unwrap(), y);
            }
        }
        panic!("{text:?} isn't on screen");
    }

    #[test]
    fn in_use_rows_are_grey_ticks_green_and_the_cursor_white_on_blue() {
        let screen = screen_after(&[Key::Down]);
        let terminal = render(&screen, 80, 24);
        let buffer = terminal.backend().buffer();

        let (x, y) = find(buffer, "[-]");
        assert_eq!(buffer[(x, y)].fg, Color::DarkGray, "in-use mark");
        let (path_x, _) = find(buffer, "/Users/me/.cargo/registry");
        assert_eq!(buffer[(path_x, y)].fg, Color::DarkGray, "in-use path");
        let (note_x, _) = find(buffer, "in use");
        assert_eq!(buffer[(note_x, y)].fg, Color::Red, "in-use note");

        // The first row is under the cursor; the second is ticked.
        let (x, y) = find(buffer, "old-game");
        let style = buffer[(x, y)].style();
        assert_eq!(
            (style.fg, style.bg),
            (Some(Color::White), Some(Color::Blue))
        );
        assert_eq!(buffer[(79 - 1, y)].bg, Color::Blue, "the bar is full width");
        let (_, ticked_y) = find(buffer, "photo-sorter");
        let (x, _) = find(&row_of(buffer, ticked_y), "[x]");
        assert_eq!(buffer[(x, ticked_y)].fg, Color::Green);
    }

    /// Line `y` of `buffer` alone, so [`find`] searches only it.
    fn row_of(buffer: &Buffer, y: u16) -> Buffer {
        let mut row = Buffer::empty(Rect::new(0, 0, buffer.area.width, 1));
        for x in 0..buffer.area.width {
            row[(x, 0)] = buffer[(x, y)].clone();
        }
        row
    }

    #[test]
    fn long_paths_keep_their_end() {
        assert_eq!(fit("/a/b/c", 10), "/a/b/c");
        assert_eq!(fit("/Users/me/projects/target", 10), "…ts/target");
    }
}
