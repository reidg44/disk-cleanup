//! The full-screen picker: the terminal side of [`Picker`].
//!
//! [`to_key`] turns a terminal key event into a [`Key`] and [`to_mouse`] a
//! mouse event into a [`Mouse`] (#44); [`Screen`] adds the
//! confirm dialog (#20), the help screen (#25) and the too-small screen to
//! the picker's state, and
//! [`draw`] renders it all in the A+ layout (#18) with named ANSI colors only,
//! so light and dark themes pick their own shades. [`run`] is the thin event
//! loop; it is the only part that needs a real terminal, so it isn't tested.
//!
//! Confirming the dialog with `y` is the explicit consent to trash
//! (ADR 0001). Every other way out trashes nothing.

use std::io;
use std::path::{Path, PathBuf};

use ratatui::DefaultTerminal;
use ratatui::Frame;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::docker::DockerItem;
use crate::picker::{
    Action, DOCKER_PRUNE_LABEL, Entry, Group, Key, Picker, Purpose, Row, TreemapCursor,
};
use crate::report::{candidates, human_size};
use crate::scan::{Candidate, ClutterKind};

/// The smallest screen the picker draws in. Below it, only the too-small
/// screen shows.
pub const MIN_WIDTH: u16 = 60;
/// See [`MIN_WIDTH`].
pub const MIN_HEIGHT: u16 = 10;

/// Width of the confirm dialog, border included.
const DIALOG_WIDTH: u16 = 44;

/// Width of the exclude prompt, border included: fits [`MIN_WIDTH`].
const EXCLUDE_WIDTH: u16 = 58;

/// Width of the help screen, border included: fits [`MIN_WIDTH`].
const HELP_WIDTH: u16 = 58;

/// The key a terminal key event stands for, or `None` for a key the picker
/// ignores. Only presses count: a release or repeat event is dropped, so a
/// key never acts twice. In raw mode Ctrl-C arrives as a key, not a signal.
#[must_use]
pub fn to_key(event: &KeyEvent) -> Option<Key> {
    if event.kind != KeyEventKind::Press {
        return None;
    }
    let ctrl = event.modifiers.contains(KeyModifiers::CONTROL);
    let shift = event.modifiers.contains(KeyModifiers::SHIFT);
    Some(match event.code {
        KeyCode::Char('c' | 'C') if ctrl => Key::CtrlC,
        KeyCode::Char(_) if ctrl => return None,
        KeyCode::Char(' ') => Key::Space,
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Up if shift => Key::ShiftUp,
        KeyCode::Down if shift => Key::ShiftDown,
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

/// A mouse event the picker reacts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mouse {
    /// The left button pressed on cell (`x`, `y`), with Shift held or not.
    Click {
        /// The cell's column.
        x: u16,
        /// The cell's line.
        y: u16,
        /// Whether Shift was held.
        shift: bool,
    },
    /// The wheel turned up (away from the user).
    ScrollUp,
    /// The wheel turned down.
    ScrollDown,
}

/// The mouse event a terminal mouse event stands for, or `None` for one the
/// picker ignores (moves, drags, releases, other buttons).
#[must_use]
pub fn to_mouse(event: &MouseEvent) -> Option<Mouse> {
    match event.kind {
        MouseEventKind::Down(MouseButton::Left) => Some(Mouse::Click {
            x: event.column,
            y: event.row,
            shift: event.modifiers.contains(KeyModifiers::SHIFT),
        }),
        MouseEventKind::ScrollUp => Some(Mouse::ScrollUp),
        MouseEventKind::ScrollDown => Some(Mouse::ScrollDown),
        _ => None,
    }
}

/// The message when `m` turns the mouse off.
pub const MOUSE_OFF_MESSAGE: &str = "Mouse off: drag to select text. m turns it back on.";

/// The message when `m` turns the mouse back on.
pub const MOUSE_ON_MESSAGE: &str = "Mouse on: click ticks, Shift-click ticks a range, wheel moves.";

/// What the full-screen picker does after a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Keep going.
    Continue,
    /// The user answered `y` in the confirm dialog: trash (or restore)
    /// these, and prune Docker if its row was ticked.
    Chosen(Choice),
    /// The user answered `y` to "Exclude <path> from every scan?": add the
    /// path to the config's excludes, then tell the screen how it went
    /// ([`Screen::excluded`]).
    Exclude(PathBuf),
    /// Leave without trashing or restoring anything.
    Quit,
}

/// What the user confirmed with `y`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    /// The candidates to trash (or, for `restore`, to put back).
    pub candidates: Vec<Candidate>,
    /// The Docker items to delete for good. When empty, no `docker` command
    /// that changes anything runs.
    pub docker_items: Vec<DockerItem>,
}

/// The full-screen picker's state: the picker, and whether the confirm
/// dialog or the help screen is open.
#[derive(Debug, Clone)]
pub struct Screen {
    picker: Picker,
    confirming: bool,
    helping: bool,
    /// The path the exclude prompt asks about, while it is open.
    excluding: Option<PathBuf>,
    /// Whether the picker captures the mouse (`m` switches it).
    mouse: bool,
    /// The screen's size, from [`Screen::set_screen_size`].
    size: (u16, u16),
    /// The first visible entry shown at the top of the Candidates box. It
    /// moves only to keep the cursor in view, so a click doesn't scroll
    /// the list under the pointer.
    top: usize,
}

impl Screen {
    /// A screen showing `picker`, with the dialog closed.
    #[must_use]
    pub fn new(picker: Picker) -> Self {
        Self {
            picker,
            confirming: false,
            helping: false,
            excluding: None,
            mouse: true,
            size: (0, 0),
            top: 0,
        }
    }

    /// Whether the picker captures the mouse. It starts on; `m` switches
    /// it, and while it is off the terminal's own drag-to-select works.
    #[must_use]
    pub fn is_mouse_on(&self) -> bool {
        self.mouse
    }

    /// Moves the list's stored top only as far as it takes to show the
    /// cursor, so it is where [`draw`] draws it.
    fn follow_cursor(&mut self) {
        self.top = self.shown_top();
    }

    /// The list's first shown entry, as [`draw`] shows it now.
    fn shown_top(&self) -> usize {
        list_top(
            self.top,
            self.picker.cursor(),
            self.picker.visible().len(),
            usize::from(list_inner(self.size.0, self.size.1).height),
        )
    }

    /// The entry of [`Picker::visible`] drawn at cell (`x`, `y`) of the
    /// Candidates box, if any.
    fn entry_at(&self, x: u16, y: u16) -> Option<usize> {
        let inner = list_inner(self.size.0, self.size.1);
        inner
            .contains(Position::new(x, y))
            .then(|| self.shown_top() + usize::from(y - inner.y))
    }

    /// Reacts to one mouse event while the mouse is on: a click in the
    /// Candidates box acts on the entry drawn there ([`Picker::click`]), a
    /// click in the treemap on the block drawn there
    /// ([`Picker::click_treemap`]), and the wheel moves the cursor. With
    /// the mouse off, a dialog or the help screen open, or the screen too
    /// small, nothing happens: a stray click never trashes.
    pub fn handle_mouse(&mut self, mouse: Mouse, too_small: bool) {
        if too_small || !self.mouse || self.helping || self.confirming || self.excluding.is_some() {
            return;
        }
        self.follow_cursor();
        match mouse {
            Mouse::ScrollUp => self.picker.scroll(false),
            Mouse::ScrollDown => self.picker.scroll(true),
            Mouse::Click { x, y, shift } if self.picker.is_treemap() => {
                self.picker.click_treemap(x, y, shift);
            }
            Mouse::Click { x, y, shift } => {
                if let Some(at) = self.entry_at(x, y) {
                    self.picker.click(at, shift);
                }
            }
        }
        self.follow_cursor();
    }

    /// The path the exclude prompt asks about, while it is open.
    #[must_use]
    pub fn excluding(&self) -> Option<&Path> {
        self.excluding.as_deref()
    }

    /// How adding `path` to the excludes went: on success its row leaves
    /// the picker (with its tick); either way a message says what happened.
    pub fn excluded(&mut self, path: &Path, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.picker.remove(path);
                self.picker.set_message(format!(
                    "Excluded {} from every scan.",
                    self.picker.show_path(path)
                ));
            }
            Err(why) => self
                .picker
                .set_message(format!("Couldn't exclude it: {why}")),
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

    /// Tells the picker the screen's size, so arrows in the treemap move
    /// between the blocks as they are drawn there.
    pub fn set_screen_size(&mut self, width: u16, height: u16) {
        self.follow_cursor();
        self.size = (width, height);
        self.picker
            .set_treemap_area(treemap_blocks_area(width, height));
    }

    /// Whether the help screen is open.
    #[must_use]
    pub fn is_helping(&self) -> bool {
        self.helping
    }

    /// Reacts to one key. On a screen smaller than [`MIN_WIDTH`] x
    /// [`MIN_HEIGHT`] (`too_small`), only `q` and Ctrl-C act. In the confirm
    /// dialog only `y` trashes; `n`, Esc and Enter go back to the picker with
    /// the ticks kept, and `q` and Ctrl-C quit. In `clean`, `x` on a row
    /// opens the exclude prompt, where only `y` excludes, Ctrl-C quits, and
    /// any other key cancels. `h` opens the help screen
    /// (unless a filter is being typed, where it is part of the filter); any
    /// key but Ctrl-C then only closes it, and Ctrl-C quits. In the treemap
    /// (`t`, see [`Picker::handle`]) `x` does nothing. `m` turns the mouse
    /// off and on (not while typing a filter).
    pub fn handle(&mut self, key: Key, too_small: bool) -> Outcome {
        self.follow_cursor();
        let outcome = self.handle_key(key, too_small);
        self.follow_cursor();
        outcome
    }

    /// [`Screen::handle`], before the list's scroll follows the cursor.
    fn handle_key(&mut self, key: Key, too_small: bool) -> Outcome {
        if too_small {
            return match key {
                Key::Char('q') | Key::CtrlC => Outcome::Quit,
                _ => Outcome::Continue,
            };
        }
        if self.helping {
            if key == Key::CtrlC {
                return Outcome::Quit;
            }
            self.helping = false;
            return Outcome::Continue;
        }
        if let Some(path) = self.excluding.take() {
            return match key {
                Key::Char('y' | 'Y') => Outcome::Exclude(path),
                Key::CtrlC => Outcome::Quit,
                _ => Outcome::Continue,
            };
        }
        if self.confirming {
            match key {
                Key::Char('y' | 'Y') => {
                    return Outcome::Chosen(Choice {
                        candidates: self.picker.ticked(),
                        docker_items: self.picker.ticked_docker_items(),
                    });
                }
                Key::Char('n' | 'N') | Key::Esc | Key::Enter => self.confirming = false,
                Key::Char('q') | Key::CtrlC => return Outcome::Quit,
                _ => {}
            }
            return Outcome::Continue;
        }
        if key == Key::Char('h') && !self.picker.is_typing_filter() {
            self.helping = true;
            return Outcome::Continue;
        }
        if key == Key::Char('m') && !self.picker.is_typing_filter() {
            self.mouse = !self.mouse;
            self.picker.set_message(
                if self.mouse {
                    MOUSE_ON_MESSAGE
                } else {
                    MOUSE_OFF_MESSAGE
                }
                .to_owned(),
            );
            return Outcome::Continue;
        }
        if key == Key::Char('x')
            && !self.picker.is_typing_filter()
            && !self.picker.is_treemap()
            && self.picker.purpose() == Purpose::Trash
        {
            self.excluding = self
                .picker
                .cursor_row()
                .filter(|r| r.group != Group::DockerPrune)
                .map(|r| r.candidate.path.clone());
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

/// Runs the full-screen picker in the terminal until the user confirms or
/// quits. Returns the candidates to trash (or, for `restore`, to put back)
/// only when the user answers `y`. `exclude` adds a path to the config's
/// excludes when the user confirms the exclude prompt.
///
/// The terminal is restored before this returns, on every path, and on a
/// panic too (`ratatui::try_init` installs a hook, and so does this, for
/// the mouse), so whatever runs next prints to a normal terminal with the
/// mouse its own again.
///
/// # Errors
/// When the terminal can't be set up, drawn, or read.
pub fn run(
    picker: Picker,
    exclude: &dyn Fn(&Path) -> Result<(), String>,
) -> io::Result<Option<Choice>> {
    let mut terminal = ratatui::try_init()?;
    release_mouse_on_panic();
    let result = execute!(io::stdout(), EnableMouseCapture)
        .and_then(|()| event_loop(&mut terminal, Screen::new(picker), exclude));
    // Off whatever `m` left it at: turning it off twice is harmless.
    let _ = execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
    result
}

/// Adds a panic hook that turns mouse capture off, then runs the hook that
/// was there (ratatui's, which restores the rest of the terminal).
fn release_mouse_on_panic() {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(io::stdout(), DisableMouseCapture);
        hook(info);
    }));
}

/// Draws, reads a key or mouse event, and hands it to the screen, until it
/// trashes or quits. A resize just redraws; mouse moves and drags are read
/// and dropped without a redraw.
fn event_loop(
    terminal: &mut DefaultTerminal,
    mut screen: Screen,
    exclude: &dyn Fn(&Path) -> Result<(), String>,
) -> io::Result<Option<Choice>> {
    terminal.draw(|frame| draw(frame, &screen))?;
    loop {
        let key = match event::read()? {
            Event::Key(event) => to_key(&event),
            Event::Mouse(event) => {
                if let Some(mouse) = to_mouse(&event) {
                    let size = terminal.size()?;
                    screen.set_screen_size(size.width, size.height);
                    screen.handle_mouse(mouse, too_small(size.width, size.height));
                    terminal.draw(|frame| draw(frame, &screen))?;
                }
                continue;
            }
            Event::Resize(..) => None,
            _ => continue,
        };
        let Some(key) = key else {
            terminal.draw(|frame| draw(frame, &screen))?;
            continue;
        };
        let size = terminal.size()?;
        screen.set_screen_size(size.width, size.height);
        let mouse_was_on = screen.is_mouse_on();
        let outcome = screen.handle(key, too_small(size.width, size.height));
        if screen.is_mouse_on() != mouse_was_on {
            if screen.is_mouse_on() {
                execute!(io::stdout(), EnableMouseCapture)?;
            } else {
                execute!(io::stdout(), DisableMouseCapture)?;
            }
        }
        terminal.draw(|frame| draw(frame, &screen))?;
        match outcome {
            Outcome::Continue => {}
            Outcome::Chosen(chosen) => return Ok(Some(chosen)),
            Outcome::Exclude(path) => {
                let result = exclude(&path);
                screen.excluded(&path, result);
            }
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
    if picker.is_treemap() {
        let [title, map, hints] = treemap_screen_areas(area);
        frame.render_widget(title_line(picker, screen.mouse), title);
        draw_treemap(frame, picker, map);
        frame.render_widget(treemap_hint_line(picker), hints);
    } else {
        draw_list_screen(frame, screen, area);
    }
    if screen.confirming {
        draw_dialog(frame, picker, area);
    }
    if let Some(path) = &screen.excluding {
        draw_exclude(frame, &picker.show_path(path), area);
    }
    if screen.helping {
        draw_help(frame, area, picker.purpose());
    }
}

/// The list screen in the A+ layout: title, Candidates box, Details box,
/// hints.
fn draw_list_screen(frame: &mut Frame, screen: &Screen, area: Rect) {
    let picker = &screen.picker;
    let [title, list, details, hints] = list_screen_areas(area);
    frame.render_widget(title_line(picker, screen.mouse), title);
    draw_list(frame, picker, screen.top, list);
    draw_details(frame, picker, details);
    frame.render_widget(hint_line(picker, hints.width), hints);
}

/// The list screen's title line, Candidates box, Details box, and hint
/// line.
fn list_screen_areas(area: Rect) -> [Rect; 4] {
    Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(5),
        Constraint::Length(1),
    ])
    .areas(area)
}

/// The Candidates box's border.
fn list_border() -> Block<'static> {
    Block::bordered()
        .border_style(Style::new().cyan())
        .title(Line::from(" Candidates ").bold())
}

/// Where the Candidates box's lines go on a `width` x `height` screen.
fn list_inner(width: u16, height: u16) -> Rect {
    let [_, list, _, _] = list_screen_areas(Rect::new(0, 0, width, height));
    list_border().inner(list)
}

/// The first entry the Candidates box shows: `top` as it was, moved only as
/// far as it takes to show the cursor, and not past the end of a list of
/// `len` entries. With no room (`height` 0) it stays.
fn list_top(top: usize, cursor: usize, len: usize, height: usize) -> usize {
    if height == 0 {
        return top;
    }
    let top = top.min(len.saturating_sub(height));
    if cursor < top {
        cursor
    } else if cursor >= top + height {
        cursor + 1 - height
    } else {
        top
    }
}

/// The treemap screen's title line, map, and hint line.
fn treemap_screen_areas(area: Rect) -> [Rect; 3] {
    Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area)
}

/// The treemap's border.
fn treemap_border() -> Block<'static> {
    Block::bordered()
        .border_style(Style::new().cyan())
        .title(Line::from(" Treemap ").bold())
}

/// Where the treemap's blocks go on a `width` x `height` screen.
fn treemap_blocks_area(width: u16, height: u16) -> Rect {
    let [_, map, _] = treemap_screen_areas(Rect::new(0, 0, width, height));
    treemap_border().inner(map)
}

/// The treemap (#35): one block per candidate the filter shows, sized by
/// reclaimable size, largest first, in its clutter kind's color. Ticked
/// blocks start with `✓`, in-use ones are grey, the cursor's block (#38) is
/// drawn reversed, and blocks too small for a cell share one `N more`
/// block.
fn draw_treemap(frame: &mut Frame, picker: &Picker, area: Rect) {
    let block = treemap_border();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let rows = picker.rows();
    let (shown, tiles) = picker.treemap_layout(inner);
    if shown.is_empty() {
        frame.render_widget(
            Paragraph::new("No candidates match the filter.").dim(),
            inner,
        );
        return;
    }
    let cursor = picker.treemap_cursor(inner);
    let at_cursor = |style: Style, here: TreemapCursor| {
        if cursor == Some(here) {
            style.add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            style
        }
    };
    for (b, (&rect, &i)) in tiles.blocks.iter().zip(&shown).enumerate() {
        let row = &rows[i];
        let style = at_cursor(tile_style(row), TreemapCursor::Block(b));
        let mark = if row.ticked { "✓ " } else { "" };
        let name = format!("{mark}{}", short_name(&row.candidate.path));
        draw_tile(frame, rect, style, &name, row.candidate.reclaimable_size);
    }
    if let Some(rect) = tiles.more {
        let rest = &shown[tiles.blocks.len()..];
        let size = rest
            .iter()
            .map(|&i| rows[i].candidate.reclaimable_size)
            .sum();
        draw_tile(
            frame,
            rect,
            at_cursor(Style::new().black().on_gray(), TreemapCursor::More),
            &format!("{} more", rest.len()),
            size,
        );
    }
}

/// A treemap block's colors: black text on its clutter kind's bright color
/// ([`tile_color`]), or bright white on grey when it is locked (in use):
/// plain grey text on it fades under pastel themes.
fn tile_style(row: &Row) -> Style {
    if row.lock.is_some() {
        return Style::new().white().on_dark_gray();
    }
    Style::new()
        .fg(Color::Black)
        .bg(tile_color(row.candidate.clutter_kind))
}

/// Each clutter kind's treemap block color: the bright variant of
/// [`kind_color`]. Terminal themes draw bright colors light, whether their
/// plain colors are dark (Tango) or pastel (Catppuccin, Tokyo Night,
/// Dracula), so black text reads on them everywhere; white text on plain
/// colors only reads under themes with dark ANSI colors.
fn tile_color(kind: ClutterKind) -> Color {
    match kind {
        ClutterKind::BuildArtifact => Color::LightBlue,
        ClutterKind::ToolCache => Color::LightMagenta,
        ClutterKind::AppCache => Color::LightYellow,
        ClutterKind::LargeFile => Color::LightRed,
    }
}

/// One treemap block: filled in `style`, its name on the first line (cut
/// to fit) and its size on the next (only when it fits whole). A block at least 3x2 keeps a
/// blank column at its right and a blank line at its bottom, so neighbours
/// of one color stay apart.
fn draw_tile(frame: &mut Frame, rect: Rect, style: Style, name: &str, size: u64) {
    let fill = Rect {
        width: if rect.width >= 3 {
            rect.width - 1
        } else {
            rect.width
        },
        height: if rect.height >= 2 {
            rect.height - 1
        } else {
            rect.height
        },
        ..rect
    };
    let width = usize::from(fill.width);
    let size = human_size(size);
    let lines = if fill.height >= 2 {
        let mut lines = vec![Line::from(fit_label(name, width))];
        if size.chars().count() <= width {
            lines.push(Line::from(size));
        }
        lines
    } else {
        let both = format!("{name} {size}");
        vec![Line::from(if both.chars().count() <= width {
            both
        } else {
            fit_label(name, width)
        })]
    };
    frame.render_widget(Paragraph::new(lines).style(style), fill);
}

/// A block's label cut to `width`: a leading `✓ ` stays, and the rest keeps
/// its end, as [`fit`] does.
fn fit_label(label: &str, width: usize) -> String {
    match label.strip_prefix("✓ ") {
        Some(rest) if width > 2 => format!("✓ {}", fit(rest, width - 2)),
        _ => fit(label, width),
    }
}

/// A candidate's name in the treemap: its last two path parts
/// ("old-game/target"), since "target" alone says little.
fn short_name(path: &Path) -> String {
    let parts: Vec<String> = path
        .components()
        .rev()
        .take(2)
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .filter(|p| p != "/")
        .collect();
    parts.into_iter().rev().collect::<Vec<_>>().join("/")
}

/// The treemap's hint line: moving, ticking, trashing, going back, the
/// mouse, and help. 58 columns, so it fits [`MIN_WIDTH`].
fn treemap_hint_line(picker: &Picker) -> Line<'static> {
    if let Some(message) = picker.message() {
        return Line::from(message.to_owned()).yellow();
    }
    let key = |s: &'static str| Span::raw(s).cyan().bold();
    let words = |s: &'static str| Span::raw(s).dim();
    let mut spans = vec![
        key("↑↓←→"),
        words(" move  "),
        key("Space"),
        words(" tick  "),
        key("Enter"),
        words(" trash…  "),
        key("t"),
        words("/"),
        key("Esc"),
        words(" list  "),
        key("m"),
        words("  "),
        key("h"),
        words(" help"),
    ];
    if !picker.filter().is_empty() {
        spans.insert(0, Span::raw(format!("[/{}] ", picker.filter())).cyan());
    }
    Line::from(spans)
}

/// "disk-cleanup clean" (or "restore") on cyan, then the ticked count and
/// size, and "mouse off" while `m` has turned it off.
fn title_line(picker: &Picker, mouse_on: bool) -> Line<'static> {
    let command = match picker.purpose() {
        Purpose::Trash => " disk-cleanup clean ",
        Purpose::Restore => " disk-cleanup restore ",
    };
    let mut line = Line::from(vec![
        Span::raw(command).black().on_cyan(),
        Span::raw("  Ticked: "),
        Span::raw(format!(
            "{} · {}",
            picker.ticked_count(),
            human_size(picker.ticked_reclaimable_size())
        ))
        .green()
        .bold(),
    ]);
    let docker = picker.ticked_docker_items();
    if !docker.is_empty() {
        let size = docker.iter().map(|i| i.reclaimable_size).sum();
        line.push_span(Span::raw("  Docker: "));
        line.push_span(
            Span::raw(format!("{} · {}", docker.len(), human_size(size)))
                .fg(group_color(Group::DockerPrune))
                .bold(),
        );
    }
    if !mouse_on {
        line.push_span(Span::raw("  mouse off (m)").yellow().bold());
    }
    line
}

/// The Candidates box: group headers and rows from `top` on, moved only as
/// far as it takes to keep the cursor in view ([`list_top`]).
fn draw_list(frame: &mut Frame, picker: &Picker, top: usize, area: Rect) {
    let block = list_border();
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let entries = picker.visible();
    let height = usize::from(inner.height);
    let width = usize::from(inner.width);
    let first = list_top(top, picker.cursor(), entries.len(), height);
    let lines: Vec<Line> = entries
        .iter()
        .enumerate()
        .skip(first)
        .take(height)
        .map(|(i, entry)| {
            let line = match *entry {
                Entry::Header(group) => header_line(picker, group),
                Entry::Row(row) => row_line(picker, &picker.rows()[row], width),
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
fn header_line(picker: &Picker, group: Group) -> Line<'static> {
    let fold = if picker.is_collapsed(group) {
        '▸'
    } else {
        '▾'
    };
    Line::from(vec![
        Span::raw(format!("{fold} {}", group_label(picker, group)))
            .fg(group_color(group))
            .bold(),
        Span::raw(format!("  {}", group_counts(picker, group))).dim(),
    ])
}

/// A group's name in its header: the clutter kind's short name, or the run's
/// title.
fn group_label(picker: &Picker, group: Group) -> String {
    match group {
        Group::Kind(kind) => group_name(kind).to_owned(),
        Group::Run(_) => picker.group_title(group),
        Group::DockerPrune => DOCKER_PRUNE_LABEL.to_owned(),
    }
}

/// A group's color: its clutter kind's, or cyan for a run.
fn group_color(group: Group) -> Color {
    match group {
        Group::Kind(kind) => kind_color(kind),
        Group::Run(_) | Group::DockerPrune => Color::Cyan,
    }
}

/// "2/3 ticked · 7.0 kB of 14.0 kB", or why the Docker group has no rows.
fn group_counts(picker: &Picker, group: Group) -> String {
    if group == Group::DockerPrune
        && let Some(note) = picker.docker_note()
    {
        return note.to_owned();
    }
    let stats = picker.group_stats(group);
    let ticked: u64 = picker
        .rows()
        .iter()
        .filter(|r| r.ticked && r.group == group)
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
/// A locked row is all grey, with its note in red ("in use").
fn row_line(picker: &Picker, row: &Row, width: usize) -> Line<'static> {
    let c = &row.candidate;
    let note = row.lock.map_or(String::new(), |l| format!("  {}", l.note));
    let room = width.saturating_sub(4 + 3 + 1 + 8 + 2 + note.len());
    let path = match &row.docker {
        Some(item) => fit_start(&item.name, room),
        None => fit(&picker.show_path(&c.path), room),
    };
    if row.lock.is_some() {
        return Line::from(vec![
            in_use_text(format!(
                "    [-] {:>8}  {path}",
                human_size(c.reclaimable_size)
            )),
            in_use_note(note),
        ]);
    }
    let mark = if row.ticked {
        ticked_mark()
    } else {
        unticked_mark()
    };
    Line::from(vec![
        Span::raw("    "),
        mark,
        Span::raw(" "),
        size_span(c.reclaimable_size),
        Span::raw(format!("  {path}")),
    ])
}

/// A ticked row's mark: bold green.
fn ticked_mark() -> Span<'static> {
    Span::raw("[x]").green().bold()
}

/// An unticked row's mark: grey.
fn unticked_mark() -> Span<'static> {
    Span::raw("[ ]").dark_gray()
}

/// An in-use row's text: all grey.
fn in_use_text(text: String) -> Span<'static> {
    Span::raw(text).dark_gray()
}

/// A locked row's note ("in use"): red.
fn in_use_note(note: impl Into<String>) -> Span<'static> {
    Span::raw(note.into()).red()
}

/// The cursor row: one full-width bar, black on light blue, whatever the
/// row's own colors. Black on a bright color reads under every theme,
/// where white on plain blue fades under pastel ones (see [`tile_color`]).
/// Not bold: many terminals draw bold black as grey.
fn cursor_bar(line: &Line, width: usize) -> Line<'static> {
    let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    Line::from(format!("{text:<width$}"))
        .black()
        .on_light_blue()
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

/// `text`, or its start before "…" when it is wider than `width`: a build
/// step's command tells most at its start, unlike a path (see [`fit`]).
fn fit_start(text: &str, width: usize) -> String {
    if text.chars().count() <= width || width < 2 {
        return text.to_owned();
    }
    let head: String = text.chars().take(width - 1).collect();
    format!("{head}…")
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
            (
                row_details(picker, row),
                match row.group {
                    Group::DockerPrune => group_color(row.group),
                    _ => kind_color(row.candidate.clutter_kind),
                },
            )
        }
        Some(Entry::Header(group)) => (
            vec![
                Line::from(group_label(picker, *group))
                    .fg(group_color(*group))
                    .bold(),
                Line::from(group_counts(picker, *group)),
                Line::from(match picker.purpose() {
                    Purpose::Trash
                        if *group == Group::DockerPrune && picker.docker_note().is_some() =>
                    {
                        "Nothing to pick here now."
                    }
                    Purpose::Trash => {
                        "Space ticks or unticks the whole group (in-use rows stay unticked)."
                    }
                    Purpose::Restore => {
                        "Space ticks or unticks the whole run (greyed rows stay unticked)."
                    }
                })
                .dim(),
            ],
            group_color(*group),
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
fn row_details(picker: &Picker, row: &Row) -> Vec<Line<'static>> {
    let c = &row.candidate;
    let size = size_span(c.reclaimable_size);
    let mut second = vec![Span::styled(size.content.trim_start().to_owned(), size.style).bold()];
    if matches!(row.group, Group::Run(_)) {
        second.push(Span::raw(format!(" · {}", c.clutter_kind.label())));
    }
    if let Some(item) = &row.docker {
        second.push(Span::raw(format!(" · {}", item.about())));
    }
    if !c.owners.is_empty() {
        second.push(Span::raw(format!(" · {}, ", c.owners.join(", "))));
        second.push(if c.in_use {
            Span::raw("in use").red().bold()
        } else {
            Span::raw("not running").green()
        });
    }
    let why = Span::raw(reason(row));
    let why = if row.lock.is_some() {
        why.red()
    } else if row.ticked {
        why.green()
    } else {
        why.yellow()
    };
    let name = row
        .docker
        .as_ref()
        .map_or_else(|| picker.show_path(&c.path), |item| item.name.clone());
    vec![Line::from(name).bold(), Line::from(second), Line::from(why)]
}

/// Why a row is or isn't pre-ticked.
fn reason(row: &Row) -> &'static str {
    let c = &row.candidate;
    if let Some(lock) = row.lock {
        return lock.details;
    }
    if let Group::Run(_) = row.group {
        return if row.pre_tickable {
            "Pre-ticked: the last run trashed it, and nothing is at its path."
        } else {
            "Not pre-ticked: an older run trashed it. Nothing is at its path."
        };
    }
    if let Some(why) = c.never_pre_ticked {
        return why;
    }
    let terraform = c.path.file_name().is_some_and(|n| n == ".terraform");
    match (c.clutter_kind, row.pre_tickable) {
        (ClutterKind::BuildArtifact, true) if terraform => {
            "Pre-ticked: its project looks dormant, and `terraform init` recreates it."
        }
        (ClutterKind::BuildArtifact, false) if terraform => {
            "Not pre-ticked: its project changed recently. `terraform init` recreates it."
        }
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
        return Line::from(message.to_owned()).yellow();
    }
    if picker.is_typing_filter() {
        return Line::from(vec![
            Span::raw("Filter: "),
            Span::raw(picker.filter().to_owned()).bold(),
            Span::raw("▏  Enter done · Esc clear").dim(),
        ]);
    }
    let tiers = hint_tiers(picker.purpose());
    let last = tiers.len() - 1;
    let mut spans = tiers
        .into_iter()
        .enumerate()
        .find(|(i, t)| *i == last || Line::from(t.clone()).width() <= usize::from(width))
        .map_or_else(Vec::new, |(_, t)| t);
    if !picker.filter().is_empty() {
        spans.insert(0, Span::raw(format!("[/{}] ", picker.filter())).cyan());
    }
    Line::from(spans)
}

/// The key hints, widest first: [`hint_line`] shows the first that fits,
/// else the last. In `clean` every one names `t` (the treemap).
fn hint_tiers(purpose: Purpose) -> Vec<Vec<Span<'static>>> {
    match purpose {
        Purpose::Trash => trash_hint_tiers(),
        Purpose::Restore => restore_hint_tiers(),
    }
}

/// `clean`'s key hints, widest first. Every one names `t`, `⇧↑↓` and `m`
/// (the mouse), and the last fits [`MIN_WIDTH`].
fn trash_hint_tiers() -> Vec<Vec<Span<'static>>> {
    let key = |s: &'static str| Span::raw(s).cyan().bold();
    let words = |s: &'static str| Span::raw(s).dim();
    vec![
        vec![
            key("↑↓←→"),
            words(" move/fold  "),
            key("Space"),
            words("/"),
            key("⇧↑↓"),
            words(" tick  "),
            key("a"),
            words("/"),
            key("n"),
            words(" all/none  "),
            key("/"),
            words(" filter  "),
            key("t"),
            words(" treemap  "),
            key("m"),
            words(" mouse  "),
            key("Enter"),
            words(" trash…  "),
            key("q"),
            words(" quit  "),
            key("h"),
            words(" help"),
        ],
        vec![
            key("↑↓←→"),
            words("  "),
            key("Space"),
            words("/"),
            key("⇧↑↓"),
            words(" tick  "),
            key("a"),
            words("/"),
            key("n"),
            words(" all/none  "),
            key("/"),
            words(" filter  "),
            key("t"),
            words(" map  "),
            key("m"),
            words(" mouse  "),
            key("Enter"),
            words(" trash…  "),
            key("q"),
            words("  "),
            key("h"),
            words(" help"),
        ],
        vec![
            key("↑↓←→"),
            words("  "),
            key("Space"),
            words("/"),
            key("⇧↑↓"),
            words(" tick  "),
            key("a"),
            words("/"),
            key("n"),
            words(" all/none  "),
            key("/"),
            words(" filter  "),
            key("t"),
            words(" map  "),
            key("m"),
            words("  "),
            key("Enter"),
            words(" trash…  "),
            key("q"),
            words("  "),
            key("h"),
            words(" help"),
        ],
        vec![
            key("↑↓←→"),
            words("  "),
            key("Space"),
            words("/"),
            key("⇧↑↓"),
            words(" tick  "),
            key("a n"),
            words("  "),
            key("/"),
            words("  "),
            key("t"),
            words(" map  "),
            key("m"),
            words("  "),
            key("Enter"),
            words("  "),
            key("q"),
            words("  "),
            key("h"),
            words(" help"),
        ],
    ]
}

/// `restore`'s key hints, widest first. Both name `⇧↑↓` and `m`, and the
/// last fits [`MIN_WIDTH`].
fn restore_hint_tiers() -> Vec<Vec<Span<'static>>> {
    let key = |s: &'static str| Span::raw(s).cyan().bold();
    let words = |s: &'static str| Span::raw(s).dim();
    vec![
        vec![
            key("↑↓←→"),
            words(" move/fold  "),
            key("Space"),
            words("/"),
            key("⇧↑↓"),
            words(" tick  "),
            key("a"),
            words("/"),
            key("n"),
            words(" all/none  "),
            key("/"),
            words(" filter  "),
            key("m"),
            words(" mouse  "),
            key("Enter"),
            words(" restore…  "),
            key("q"),
            words(" quit  "),
            key("h"),
            words(" help"),
        ],
        vec![
            key("↑↓←→"),
            words("  "),
            key("Space"),
            words("/"),
            key("⇧↑↓"),
            words(" tick  "),
            key("a n"),
            words("  "),
            key("/"),
            words(" filter  "),
            key("m"),
            words("  "),
            key("Enter"),
            words("  "),
            key("q"),
            words("  "),
            key("h"),
            words(" help"),
        ],
    ]
}

/// The confirm dialog, centered over the picker: the total, the ticked
/// count and size per group, and the keys.
fn draw_dialog(frame: &mut Frame, picker: &Picker, area: Rect) {
    let docker = picker.ticked_docker_items();
    let docker_size: u64 = docker.iter().map(|i| i.reclaimable_size).sum();
    let only_prune = !docker.is_empty() && picker.ticked_count() == 0;
    let title = if only_prune {
        format!(
            "Prune {}, {}?",
            crate::docker::count(docker.len()),
            human_size(docker_size)
        )
    } else {
        format!(
            "{} {}, {}?",
            match picker.purpose() {
                Purpose::Trash => "Trash",
                Purpose::Restore => "Restore",
            },
            candidates(picker.ticked_count()),
            human_size(picker.ticked_reclaimable_size())
        )
    };
    let mut lines = vec![Line::from(title).bold(), Line::from("")];
    for kind in ClutterKind::ALL {
        let ticked: Vec<&Row> = picker
            .rows()
            .iter()
            .filter(|r| {
                r.ticked && r.group != Group::DockerPrune && r.candidate.clutter_kind == kind
            })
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
    if !docker.is_empty() {
        lines.push(Line::from(format!(
            "  {:<20}{:>3}  {:>9}",
            DOCKER_PRUNE_LABEL,
            docker.len(),
            human_size(docker_size)
        )));
        lines.push(
            Line::from("  Permanent: restore can't undo it.")
                .red()
                .bold(),
        );
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::raw("y").bold(),
        Span::raw(match picker.purpose() {
            Purpose::Trash if only_prune => " prune   ",
            Purpose::Trash if !docker.is_empty() => " trash and prune   ",
            Purpose::Trash => " trash   ",
            Purpose::Restore => " restore   ",
        }),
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

/// The exclude prompt, centered over the picker: the path, cut from the
/// front to fit, and the keys.
fn draw_exclude(frame: &mut Frame, path: &str, area: Rect) {
    let width = EXCLUDE_WIDTH.min(area.width);
    let inner = usize::from(width.saturating_sub(2));
    let lines = vec![
        Line::from("Exclude from every scan?").bold(),
        Line::from(fit(path, inner)),
        Line::from("It goes in `excludes` in the config file.").dim(),
        Line::from(""),
        Line::from(vec![
            Span::raw("y").bold(),
            Span::raw(" exclude   any other key cancels   [y/N]"),
        ]),
    ];
    let height = u16::try_from(lines.len() + 2)
        .unwrap_or(u16::MAX)
        .min(area.height);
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
                .title(Line::from(" Exclude ").bold()),
        ),
        rect,
    );
}

/// The help screen, centered over the picker: what each color means, each
/// shown in the color the picker draws it in, then the keys. Any key closes
/// it.
fn draw_help(frame: &mut Frame, area: Rect, purpose: Purpose) {
    let lines = help_lines(purpose);
    let height = u16::try_from(lines.len() + 2)
        .unwrap_or(u16::MAX)
        .min(area.height);
    let width = HELP_WIDTH.min(area.width);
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
                .border_style(Style::new().cyan())
                .title(Line::from(" Help ").bold()),
        ),
        rect,
    );
}

/// The help screen's lines. Every sample comes from the function that draws
/// that thing in the picker, so the help can't drift from it.
fn help_lines(purpose: Purpose) -> Vec<Line<'static>> {
    let restoring = purpose == Purpose::Restore;
    let words = |s: &'static str| Span::raw(s);
    let mut kinds = vec![words(" ")];
    for kind in ClutterKind::ALL {
        kinds.push(words(" "));
        kinds.push(Span::raw(group_name(kind)).fg(kind_color(kind)).bold());
        kinds.push(words(" "));
    }
    let mut lines = vec![
        Line::from(" What the colors mean").bold(),
        Line::from(kinds),
        Line::from(vec![
            words(" "),
            size_span(1_200_000_000),
            words("  1 GB or more"),
        ]),
        Line::from(vec![
            words(" "),
            size_span(12_400_000_000),
            words("  10 GB or more"),
        ]),
        Line::from(vec![
            words("  "),
            ticked_mark(),
            words(if restoring {
                "      ticked: put back when you confirm"
            } else {
                "      ticked: trashed when you confirm"
            }),
        ]),
        Line::from(vec![
            words("  "),
            unticked_mark(),
            words("      not ticked"),
        ]),
        Line::from(vec![
            words("  "),
            in_use_text("[-]".to_owned()),
            if restoring {
                in_use_note(" taken")
            } else {
                in_use_note(" in use")
            },
            words(if restoring {
                "   can't go back; Details says why"
            } else {
                "  its owner is running; can't be ticked"
            }),
        ]),
        Line::from(vec![
            words("  "),
            Span::styled("cursor", cursor_bar(&Line::from("cursor"), 6).style),
            words("   the row the keys act on"),
        ]),
    ];
    lines.push(Line::from(""));
    lines.push(Line::from(" Keys").bold());
    lines.extend(help_keys(restoring));
    // Last, so a small window cuts it before any key.
    if !restoring {
        lines.push(Line::from(vec![
            words("  "),
            Span::raw(DOCKER_PRUNE_LABEL)
                .fg(group_color(Group::DockerPrune))
                .bold(),
            words("  deletes for good; never pre-ticked"),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(" Any key closes this.").dim());
    lines
}

/// The help screen's key lines; `x` and `t` only for `clean`.
fn help_keys(restoring: bool) -> Vec<Line<'static>> {
    let words = |s: &'static str| Span::raw(s);
    let key = |s: &'static str| Span::raw(s).cyan().bold();
    let mut lines = vec![
        Line::from(vec![
            words("  "),
            key("↑↓"),
            words(" move  "),
            key("←→"),
            words(" fold  "),
            key("Space"),
            words(" tick  "),
            key("a"),
            words(" all  "),
            key("n"),
            words(" none"),
        ]),
        Line::from(vec![
            words("  "),
            key("Shift ↑↓"),
            words(" tick every row you pass"),
        ]),
        Line::from(vec![
            words("  "),
            key("Click"),
            words(" tick  "),
            key("Shift-click"),
            words(" tick a range  "),
            key("m"),
            words(" mouse on/off"),
        ]),
        Line::from(vec![
            words("  "),
            key("/"),
            words(" filter  "),
            key("Enter"),
            words(if restoring {
                " restore…  "
            } else {
                " trash…  "
            }),
            key("q"),
            words(" quit  "),
            key("h"),
            words(" this help"),
        ]),
    ];
    if !restoring {
        lines.push(Line::from(vec![
            words("  "),
            key("x"),
            words(" keep the row out of every scan (adds it to excludes)"),
        ]));
        lines.push(Line::from(vec![
            words("  "),
            key("t"),
            words(" treemap by size: arrows move, Space ticks"),
        ]));
    }
    lines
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
        let shift = KeyModifiers::SHIFT;
        assert_eq!(to_key(&press(KeyCode::Up, shift)), Some(Key::ShiftUp));
        assert_eq!(to_key(&press(KeyCode::Down, shift)), Some(Key::ShiftDown));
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
            never_pre_ticked: None,
        }
    }

    #[test]
    fn details_say_terraform_init_recreates_a_terraform_folder() {
        for pre_tickable in [true, false] {
            let row = Row {
                candidate: candidate(ClutterKind::BuildArtifact, "/i/.terraform", 1, "", false),
                ticked: pre_tickable,
                pre_tickable,
                group: Group::Kind(ClutterKind::BuildArtifact),
                lock: None,
                docker: None,
            };
            assert!(
                reason(&row).contains("`terraform init` recreates it"),
                "{pre_tickable}"
            );
        }
        let other = Row {
            candidate: candidate(ClutterKind::BuildArtifact, "/i/.nuxt", 1, "", false),
            ticked: true,
            pre_tickable: true,
            group: Group::Kind(ClutterKind::BuildArtifact),
            lock: None,
            docker: None,
        };
        assert!(!reason(&other).contains("terraform"));
    }

    #[test]
    fn details_say_why_derived_data_is_never_pre_ticked() {
        let why = crate::tool_cache::DERIVED_DATA_WHY;
        let mut c = candidate(ClutterKind::ToolCache, "/DD", 1, "Xcode", false);
        c.never_pre_ticked = Some(why);
        let row = Row {
            candidate: c,
            ticked: false,
            pre_tickable: false,
            group: Group::Kind(ClutterKind::ToolCache),
            lock: None,
            docker: None,
        };
        assert_eq!(reason(&row), why);
        assert!(why.contains("Xcode's next build"), "{why}");
    }

    /// A picker like a real run: two dormant build artifacts and an active
    /// one, a free and an in-use tool cache, an app cache with a long path,
    /// and a large file.
    fn sample() -> Picker {
        Picker::new(sample_plan())
    }

    /// The plan behind [`sample`].
    fn sample_plan() -> TrashPlan {
        use ClutterKind::{AppCache, BuildArtifact, LargeFile, ToolCache};
        TrashPlan {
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
        }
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
        let Outcome::Chosen(chosen) = screen.handle(Key::Char('y'), false) else {
            panic!("y trashes");
        };
        assert_eq!(chosen.candidates, screen.picker().ticked());
        assert_eq!(chosen.candidates.len(), 3);
        assert_eq!(chosen.docker_items, []);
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

    /// Where `text` first shows in `buffer` at or below line `top`, as
    /// (x, y).
    fn try_find(buffer: &Buffer, text: &str, top: u16) -> Option<(u16, u16)> {
        let area = buffer.area;
        for y in top..area.height {
            let line: String = (0..area.width).map(|x| buffer[(x, y)].symbol()).collect();
            if let Some(byte) = line.find(text) {
                let x = line[..byte].chars().count();
                return Some((u16::try_from(x).unwrap(), y));
            }
        }
        None
    }

    /// Where `text` first shows in `buffer`, as (x, y).
    fn find(buffer: &Buffer, text: &str) -> (u16, u16) {
        try_find(buffer, text, 0).unwrap_or_else(|| panic!("{text:?} isn't on screen"))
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
            (Some(Color::Black), Some(Color::LightBlue))
        );
        assert!(
            !style.add_modifier.contains(Modifier::BOLD),
            "bold black shows grey in many terminals"
        );
        assert_eq!(
            buffer[(79 - 1, y)].bg,
            Color::LightBlue,
            "the bar is full width"
        );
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

    /// What a key may change in the picker, to check help leaves it alone.
    fn state(screen: &Screen) -> (usize, Vec<Entry>, usize, String, bool) {
        let p = screen.picker();
        (
            p.cursor(),
            p.visible(),
            p.ticked_count(),
            p.filter().to_owned(),
            p.is_collapsed(ClutterKind::ToolCache),
        )
    }

    #[test]
    fn h_opens_help_and_any_key_closes_it_without_acting() {
        // Cursor moved, a group folded, a filter set: help must keep them.
        let keys = [
            Key::Down,
            Key::Down,
            Key::Down,
            Key::Down,
            Key::Left,
            Key::Char('/'),
            Key::Char('e'),
            Key::Enter,
        ];
        for key in [
            Key::Space,
            Key::Char('q'),
            Key::Enter,
            Key::Esc,
            Key::Char('a'),
            Key::Char('n'),
            Key::Char('h'),
            Key::Down,
            Key::Char('/'),
        ] {
            let mut screen = screen_after(&keys);
            let before = state(&screen);
            assert_eq!(screen.handle(Key::Char('h'), false), Outcome::Continue);
            assert!(screen.is_helping());
            assert_eq!(screen.handle(key, false), Outcome::Continue, "{key:?}");
            assert!(!screen.is_helping(), "{key:?} closes help");
            assert!(!screen.is_confirming(), "{key:?}");
            assert!(!screen.picker().is_typing_filter(), "{key:?}");
            assert_eq!(state(&screen), before, "{key:?} changed nothing");
        }
    }

    #[test]
    fn ctrl_c_in_help_still_quits() {
        let mut screen = screen_after(&[Key::Char('h')]);
        assert_eq!(screen.handle(Key::CtrlC, false), Outcome::Quit);
    }

    #[test]
    fn h_while_typing_a_filter_is_part_of_the_filter() {
        let screen = screen_after(&[Key::Char('/'), Key::Char('h')]);
        assert!(!screen.is_helping());
        assert_eq!(screen.picker().filter(), "h");
    }

    #[test]
    fn h_in_the_confirm_dialog_does_nothing() {
        let mut screen = screen_after(&[Key::Enter]);
        assert_eq!(screen.handle(Key::Char('h'), false), Outcome::Continue);
        assert!(screen.is_confirming());
        assert!(!screen.is_helping());
    }

    #[test]
    fn help_samples_use_the_pickers_own_colors() {
        let screen = screen_after(&[Key::Char('h')]);
        let terminal = render(&screen, 80, 24);
        let buffer = terminal.backend().buffer();
        let (_, top) = find(buffer, " Help ");
        // Search only the help box, below its title.
        let help = |text: &str| {
            let (x, y) = try_find(buffer, text, top + 1)
                .unwrap_or_else(|| panic!("{text:?} isn't in the help"));
            buffer[(x, y)].style()
        };
        for kind in [
            ClutterKind::BuildArtifact,
            ClutterKind::ToolCache,
            ClutterKind::AppCache,
            ClutterKind::LargeFile,
        ] {
            assert_eq!(
                help(group_name(kind)).fg,
                Some(kind_color(kind)),
                "{kind:?}"
            );
        }
        assert_eq!(help("1.2 GB").fg, size_span(1_200_000_000).style.fg);
        assert_eq!(help("12.4 GB").fg, size_span(12_400_000_000).style.fg);
        assert_eq!(help("[x]").fg, ticked_mark().style.fg);
        assert_eq!(help("[ ]").fg, unticked_mark().style.fg);
        assert_eq!(help("[-]").fg, Some(Color::DarkGray));
        assert_eq!(help("in use").fg, Some(Color::Red));
        let cursor = help("cursor");
        assert_eq!(
            (cursor.fg, cursor.bg),
            (Some(Color::Black), Some(Color::LightBlue))
        );
    }

    /// A restore picker: the last run trashed `/new/b/node_modules` (can go
    /// back) and `/new/c/target` (path taken); an older run `/old/a/target`
    /// (can go back) and `/old/d/.venv` (not in the Trash).
    fn restore_screen(keys: &[Key]) -> Screen {
        use crate::history::HistoryEntry;
        use crate::restore::{Restorability, Restorable};
        let item = |path: &str, size, time: &str, state| Restorable {
            entry: HistoryEntry {
                path: PathBuf::from(path),
                clutter_kind: ClutterKind::BuildArtifact,
                reclaimable_size: size,
                time: time.to_owned(),
                trashed_to: None,
            },
            state,
        };
        let (new, old) = ("2026-12-17T14:03:22Z", "2026-12-01T09:00:00Z");
        let mut screen = Screen::new(Picker::for_restore(vec![
            item("/old/a/target", 4_000, old, Restorability::Ready),
            item("/old/d/.venv", 1_000, old, Restorability::NotInTrash),
            item("/new/b/node_modules", 9_000, new, Restorability::Ready),
            item("/new/c/target", 2_000, new, Restorability::PathTaken),
        ]));
        for &key in keys {
            assert_eq!(screen.handle(key, false), Outcome::Continue, "{key:?}");
        }
        screen
    }

    #[test]
    fn y_in_the_restore_dialog_chooses_the_ticked_rows() {
        let mut screen = restore_screen(&[Key::Enter]);
        assert!(screen.is_confirming());
        let Outcome::Chosen(chosen) = screen.handle(Key::Char('y'), false) else {
            panic!("y restores");
        };
        let paths: Vec<PathBuf> = chosen.candidates.into_iter().map(|c| c.path).collect();
        assert_eq!(paths, vec![PathBuf::from("/new/b/node_modules")]);
        // n goes back, q quits: nothing is chosen.
        let mut screen = restore_screen(&[Key::Enter]);
        assert_eq!(screen.handle(Key::Char('n'), false), Outcome::Continue);
        assert!(!screen.is_confirming());
        assert_eq!(screen.handle(Key::Char('q'), false), Outcome::Quit);
    }

    #[test]
    fn restore_snapshots() {
        // The cursor on the row whose path is taken.
        let locked = restore_screen(&[Key::Down, Key::Down]);
        insta::assert_snapshot!("restore_80x24_locked", render(&locked, 80, 24).backend());
        let ready = restore_screen(&[Key::Down]);
        insta::assert_snapshot!("restore_80x24_row", render(&ready, 80, 24).backend());
        let dialog = restore_screen(&[Key::Enter]);
        insta::assert_snapshot!("restore_80x24_dialog", render(&dialog, 80, 24).backend());
        let help = restore_screen(&[Key::Char('h')]);
        insta::assert_snapshot!("restore_64x18_help", render(&help, 64, 18).backend());
    }

    // Excluding a row from the picker (#31).

    #[test]
    fn x_on_a_row_asks_and_y_excludes_its_path() {
        // The cursor on /old/target, a ticked row.
        let mut screen = screen_after(&[Key::Down]);
        let path = screen.picker().cursor_row().unwrap().candidate.path.clone();
        let ticked = screen.picker().ticked_count();
        assert_eq!(screen.handle(Key::Char('x'), false), Outcome::Continue);
        assert_eq!(screen.excluding(), Some(path.as_path()));
        assert_eq!(
            screen.handle(Key::Char('y'), false),
            Outcome::Exclude(path.clone())
        );
        assert_eq!(screen.excluding(), None);
        screen.excluded(&path, Ok(()));
        assert!(
            screen
                .picker()
                .rows()
                .iter()
                .all(|r| r.candidate.path != path)
        );
        assert_eq!(
            screen.picker().ticked_count(),
            ticked - 1,
            "its tick goes too"
        );
        assert!(screen.picker().message().unwrap().starts_with("Excluded "));
    }

    #[test]
    fn x_on_a_header_does_nothing_and_other_keys_cancel() {
        let mut header = screen_after(&[]);
        assert_eq!(header.handle(Key::Char('x'), false), Outcome::Continue);
        assert_eq!(header.excluding(), None);
        for key in [
            Key::Char('n'),
            Key::Esc,
            Key::Enter,
            Key::Space,
            Key::Char('q'),
        ] {
            let mut screen = screen_after(&[Key::Down, Key::Char('x')]);
            let rows = screen.picker().rows().len();
            assert_eq!(screen.handle(key, false), Outcome::Continue, "{key:?}");
            assert_eq!(screen.excluding(), None, "{key:?}");
            assert_eq!(screen.picker().rows().len(), rows, "{key:?}");
        }
        let mut screen = screen_after(&[Key::Down, Key::Char('x')]);
        assert_eq!(screen.handle(Key::CtrlC, false), Outcome::Quit);
    }

    #[test]
    fn a_failed_exclude_keeps_the_row_and_says_why() {
        let mut screen = screen_after(&[Key::Down, Key::Char('x')]);
        let Outcome::Exclude(path) = screen.handle(Key::Char('y'), false) else {
            panic!("y excludes");
        };
        let rows = screen.picker().rows().len();
        screen.excluded(&path, Err("can't write config file /c: denied".to_owned()));
        assert_eq!(screen.picker().rows().len(), rows);
        assert_eq!(
            screen.picker().message(),
            Some("Couldn't exclude it: can't write config file /c: denied")
        );
    }

    #[test]
    fn x_does_nothing_in_restore_or_while_typing_a_filter() {
        let mut restore = restore_screen(&[Key::Down]);
        restore.handle(Key::Char('x'), false);
        assert_eq!(restore.excluding(), None);
        let mut typing = screen_after(&[Key::Down, Key::Char('/')]);
        typing.handle(Key::Char('x'), false);
        assert_eq!(typing.excluding(), None);
        assert_eq!(typing.picker().filter(), "x");
    }

    #[test]
    fn exclude_snapshots() {
        let prompt = screen_after(&[Key::Down, Key::Char('x')]);
        insta::assert_snapshot!("80x24_exclude", render(&prompt, 80, 24).backend());
        insta::assert_snapshot!("64x18_exclude", render(&prompt, 64, 18).backend());
        let mut failed = screen_after(&[Key::Down, Key::Char('x')]);
        let Outcome::Exclude(path) = failed.handle(Key::Char('y'), false) else {
            panic!("y excludes");
        };
        failed.excluded(&path, Err("can't write config file /c: denied".to_owned()));
        insta::assert_snapshot!("80x24_exclude_failed", render(&failed, 80, 24).backend());
    }

    #[test]
    fn help_snapshots() {
        let screen = screen_after(&[Key::Char('h')]);
        insta::assert_snapshot!("80x24_help", render(&screen, 80, 24).backend());
        insta::assert_snapshot!("64x18_help", render(&screen, 64, 18).backend());
    }

    // The treemap (#35).

    /// [`sample`] plus five 2 MB build artifacts, too small for a block, so
    /// they share the `N more` block; after `keys`.
    fn treemap_screen(keys: &[Key]) -> Screen {
        let mut plan = sample_plan();
        for n in 1..=5 {
            plan.left_out.push(candidate(
                ClutterKind::BuildArtifact,
                &format!("/Users/me/tiny/{n}/target"),
                2_000_000,
                "",
                false,
            ));
        }
        let mut screen = Screen::new(Picker::new(plan));
        screen.set_screen_size(80, 24);
        for &key in keys {
            assert_eq!(screen.handle(key, false), Outcome::Continue, "{key:?}");
        }
        screen
    }

    #[test]
    fn treemap_snapshots() {
        // The cursor on old-game/target (ticked), cargo's registry in use.
        let screen = treemap_screen(&[Key::Down, Key::Char('t')]);
        assert!(screen.picker().is_treemap());
        insta::assert_snapshot!("80x24_treemap", render(&screen, 80, 24).backend());
        insta::assert_snapshot!("64x18_treemap", render(&screen, 64, 18).backend());
    }

    #[test]
    fn treemap_blocks_are_black_on_bright_kind_colors_with_the_cursor_reversed() {
        let screen = treemap_screen(&[Key::Down, Key::Char('t')]);
        let terminal = render(&screen, 80, 24);
        let buffer = terminal.backend().buffer();
        let style = |text: &str| {
            let (x, y) = find(buffer, text);
            buffer[(x, y)].style()
        };
        let cursor = style("✓ old-game/target");
        assert_eq!(cursor.bg, Some(Color::LightBlue));
        assert!(cursor.add_modifier.contains(Modifier::REVERSED));
        let ticked = style("rter/target");
        assert_eq!(
            (ticked.fg, ticked.bg),
            (Some(Color::Black), Some(Color::LightBlue))
        );
        assert!(!ticked.add_modifier.contains(Modifier::REVERSED));
        // Black text on every kind's block, so labels read under any theme.
        for (text, bg) in [
            ("Downloads/ubuntu", Color::LightRed),
            ("/pip", Color::LightMagenta),
            ("index", Color::LightYellow),
        ] {
            assert_eq!(
                (style(text).fg, style(text).bg),
                (Some(Color::Black), Some(bg)),
                "{text}"
            );
        }
        let in_use = style(".cargo/registry");
        assert_eq!(
            (in_use.fg, in_use.bg),
            (Some(Color::White), Some(Color::DarkGray)),
            "in use is grey"
        );
        assert_eq!(style("5 more").bg, Some(Color::Gray));
        // The tiny ones are only in the `N more` block.
        assert!(try_find(buffer, "tiny", 0).is_none());
    }

    #[test]
    fn the_treemap_shows_only_what_the_filter_shows() {
        let mut keys = vec![Key::Char('/')];
        keys.extend("projects".chars().map(Key::Char));
        keys.extend([Key::Enter, Key::Char('t')]);
        let screen = treemap_screen(&keys);
        let terminal = render(&screen, 80, 24);
        let buffer = terminal.backend().buffer();
        // Only old-game, photo-sorter and site are under projects.
        find(buffer, "old-game");
        find(buffer, "✓ …ter/target");
        find(buffer, "…node_modules");
        for gone in ["ubuntu", "pip", "cargo", "index", "more"] {
            assert!(try_find(buffer, gone, 2).is_none(), "{gone}");
        }
        find(buffer, "[/projects] ↑↓←→ move");
        let none = treemap_screen(&[Key::Char('/'), Key::Char('z'), Key::Enter, Key::Char('t')]);
        find(
            render(&none, 80, 24).backend().buffer(),
            "No candidates match the filter.",
        );
    }

    #[test]
    fn help_and_ctrl_c_work_in_the_treemap_and_x_does_nothing() {
        let mut screen = treemap_screen(&[Key::Down, Key::Char('t')]);
        assert_eq!(screen.handle(Key::Char('x'), false), Outcome::Continue);
        assert_eq!(screen.excluding(), None);
        assert_eq!(screen.handle(Key::Char('h'), false), Outcome::Continue);
        assert!(screen.is_helping());
        assert_eq!(screen.handle(Key::Esc, false), Outcome::Continue);
        assert!(!screen.is_helping());
        assert!(
            screen.picker().is_treemap(),
            "closing help goes back to the treemap"
        );
        for key in [Key::Char('q'), Key::Char('a'), Key::Backspace] {
            assert_eq!(screen.handle(key, false), Outcome::Continue, "{key:?}");
            assert!(!screen.is_confirming() && screen.picker().is_treemap());
        }
        assert_eq!(screen.handle(Key::Esc, false), Outcome::Continue);
        assert!(!screen.picker().is_treemap());
        assert_eq!(screen.picker().cursor(), 1, "the list cursor is kept");
        let mut screen = treemap_screen(&[Key::Char('t')]);
        assert_eq!(screen.handle(Key::CtrlC, false), Outcome::Quit);
    }

    // Moving and ticking in the treemap (#38).

    #[test]
    fn treemap_cursor_moved_snapshot() {
        let screen = treemap_screen(&[Key::Down, Key::Char('t'), Key::Right, Key::Space]);
        assert_ne!(screen.picker().cursor(), 1, "the cursor left old-game");
        let terminal = render(&screen, 80, 24);
        insta::assert_snapshot!("80x24_treemap_moved", terminal.backend());
        // The snapshot is text: the highlight moved with the cursor.
        let buffer = terminal.backend().buffer();
        let reversed = |text| {
            let (x, y) = find(buffer, text);
            buffer[(x, y)].modifier.contains(Modifier::REVERSED)
        };
        assert!(reversed("✓ …nloads/ubuntu-24.04.iso"));
        assert!(!reversed("✓ old-game/target"));
    }

    #[test]
    fn enter_in_the_treemap_opens_the_confirm_dialog() {
        let mut screen = treemap_screen(&[Key::Down, Key::Char('t')]);
        assert_eq!(screen.handle(Key::Enter, false), Outcome::Continue);
        assert!(screen.is_confirming());
        assert_eq!(screen.handle(Key::Esc, false), Outcome::Continue);
        assert!(!screen.is_confirming() && screen.picker().is_treemap());
        screen.handle(Key::Enter, false);
        assert!(matches!(
            screen.handle(Key::Char('y'), false),
            Outcome::Chosen(_)
        ));
    }

    #[test]
    fn the_more_block_is_drawn_reversed_under_the_cursor() {
        let mut screen = treemap_screen(&[Key::Down, Key::Char('t')]);
        let area = treemap_blocks_area(80, 24);
        // Walk the blocks until the cursor reaches the more block.
        let mut steps = 0;
        while screen.picker().treemap_cursor(area) != Some(TreemapCursor::More) {
            let key = [Key::Right, Key::Down][steps % 2];
            screen.handle(key, false);
            steps += 1;
            assert!(steps < 40, "the more block is reachable");
        }
        let terminal = render(&screen, 80, 24);
        let buffer = terminal.backend().buffer();
        let (x, y) = find(buffer, "5 more");
        assert!(buffer[(x, y)].modifier.contains(Modifier::REVERSED));
        screen.handle(Key::Space, false);
        let terminal = render(&screen, 80, 24);
        find(terminal.backend().buffer(), crate::picker::MORE_MESSAGE);
    }

    #[test]
    fn short_names_keep_the_last_two_parts() {
        assert_eq!(short_name(Path::new("/Users/me/p/target")), "p/target");
        assert_eq!(short_name(Path::new("/uv")), "uv");
        assert_eq!(fit_label("✓ projects/old-game/target", 10), "✓ …/target");
    }

    /// The hint line at `width`, as text.
    fn hints(width: u16) -> String {
        let terminal = render(&Screen::new(sample()), width, 24);
        let buffer = terminal.backend().buffer();
        (0..width).map(|x| buffer[(x, 23)].symbol()).collect()
    }

    #[test]
    fn the_clean_hint_line_names_t_at_every_width() {
        for width in [MIN_WIDTH, 64, 79, 80, 90, 91, 100, 110] {
            let line = hints(width);
            assert!(
                line.contains("t map") || line.contains("t treemap"),
                "{width}: {line:?}"
            );
        }
        assert!(
            hints(110).contains("t treemap"),
            "the wide form says treemap"
        );
        let terminal = render(&restore_screen(&[]), 100, 24);
        let buffer = terminal.backend().buffer();
        let line: String = (0..100).map(|x| buffer[(x, 23)].symbol()).collect();
        assert!(!line.contains(" t "), "restore has no treemap: {line:?}");
    }

    #[test]
    fn the_hint_line_names_shift_arrows_at_every_width() {
        for width in [MIN_WIDTH, 64, 79, 80, 90, 95, 100] {
            assert!(hints(width).contains("⇧↑↓"), "{width}: {:?}", hints(width));
            let terminal = render(&restore_screen(&[]), width, 24);
            let buffer = terminal.backend().buffer();
            let line: String = (0..width).map(|x| buffer[(x, 23)].symbol()).collect();
            assert!(line.contains("⇧↑↓"), "restore {width}: {line:?}");
        }
    }

    #[test]
    fn the_hint_line_names_h_and_fits() {
        for width in [MIN_WIDTH, 64, 79, 80, 100] {
            let line = hints(width);
            assert!(line.trim_end().ends_with("h help"), "{width}: {line:?}");
            let terminal = render(&restore_screen(&[]), width, 24);
            let buffer = terminal.backend().buffer();
            let line: String = (0..width).map(|x| buffer[(x, 23)].symbol()).collect();
            assert!(
                line.trim_end().ends_with("h help"),
                "restore {width}: {line:?}"
            );
        }
    }

    // The mouse (#44).

    fn mouse(kind: MouseEventKind, modifiers: KeyModifiers) -> MouseEvent {
        MouseEvent {
            kind,
            column: 7,
            row: 3,
            modifiers,
        }
    }

    #[test]
    fn to_mouse_maps_left_clicks_and_the_wheel_only() {
        let click = |shift| Some(Mouse::Click { x: 7, y: 3, shift });
        let left = MouseEventKind::Down(MouseButton::Left);
        assert_eq!(to_mouse(&mouse(left, KeyModifiers::NONE)), click(false));
        assert_eq!(to_mouse(&mouse(left, KeyModifiers::SHIFT)), click(true));
        assert_eq!(
            to_mouse(&mouse(MouseEventKind::ScrollUp, KeyModifiers::NONE)),
            Some(Mouse::ScrollUp)
        );
        assert_eq!(
            to_mouse(&mouse(MouseEventKind::ScrollDown, KeyModifiers::NONE)),
            Some(Mouse::ScrollDown)
        );
        for kind in [
            MouseEventKind::Moved,
            MouseEventKind::Drag(MouseButton::Left),
            MouseEventKind::Up(MouseButton::Left),
            MouseEventKind::Down(MouseButton::Right),
            MouseEventKind::ScrollLeft,
        ] {
            assert_eq!(to_mouse(&mouse(kind, KeyModifiers::NONE)), None, "{kind:?}");
        }
    }

    /// A screen of `width` x `height` after `keys`.
    fn sized(width: u16, height: u16, keys: &[Key]) -> Screen {
        let mut screen = Screen::new(sample());
        screen.set_screen_size(width, height);
        for &key in keys {
            screen.handle(key, false);
        }
        screen
    }

    /// Clicks where `text` is drawn on `screen` at its size.
    fn click_on(screen: &mut Screen, text: &str, shift: bool) {
        let (width, height) = screen.size;
        let terminal = render(screen, width, height);
        let (x, y) = find(terminal.backend().buffer(), text);
        screen.handle_mouse(Mouse::Click { x, y, shift }, false);
    }

    fn cursor_path(screen: &Screen) -> String {
        screen
            .picker()
            .cursor_row()
            .map_or_else(String::new, |r| r.candidate.path.display().to_string())
    }

    fn is_ticked(screen: &Screen, end: &str) -> bool {
        screen
            .picker()
            .ticked()
            .iter()
            .any(|c| c.path.ends_with(end))
    }

    #[test]
    fn a_click_on_a_drawn_row_ticks_that_row() {
        let mut screen = sized(80, 24, &[]);
        click_on(&mut screen, "site/node_modules", false);
        assert_eq!(cursor_path(&screen), "/Users/me/projects/site/node_modules");
        assert!(is_ticked(&screen, "site/node_modules"));
        click_on(&mut screen, "photo-sorter", false);
        assert!(!is_ticked(&screen, "photo-sorter"));
        click_on(&mut screen, ".cargo/registry", false);
        assert_eq!(
            screen.picker().message(),
            Some(crate::picker::IN_USE_MESSAGE)
        );
        assert!(!is_ticked(&screen, ".cargo/registry"));
        click_on(&mut screen, "▾ Tool caches", false);
        assert!(!is_ticked(&screen, "pip"), "the header unticks its group");
    }

    #[test]
    fn shift_click_on_drawn_rows_ticks_the_run_between() {
        let mut screen = sized(80, 24, &[Key::Char('n')]);
        click_on(&mut screen, "old-game", false);
        click_on(&mut screen, "ubuntu", true);
        let ticked: Vec<_> = screen
            .picker()
            .ticked()
            .into_iter()
            .map(|c| c.path)
            .collect();
        assert_eq!(ticked.len(), 6, "every row but the in-use one: {ticked:?}");
        assert!(!is_ticked(&screen, ".cargo/registry"), "in use");
    }

    #[test]
    fn clicks_hit_the_drawn_row_when_the_list_is_scrolled() {
        // 64x18 shows 9 list lines; the sample has 11 entries.
        let mut screen = sized(64, 18, &[Key::Down; 10]);
        let terminal = render(&screen, 64, 18);
        assert!(try_find(terminal.backend().buffer(), "old-game", 0).is_none());
        click_on(&mut screen, "/pip", false);
        assert_eq!(cursor_path(&screen), "/Users/me/Library/Caches/pip");
        assert!(!is_ticked(&screen, "pip"));
        // The list didn't move under the pointer: the same place again
        // is the same row.
        click_on(&mut screen, "/pip", false);
        assert!(is_ticked(&screen, "pip"));
        assert_eq!(cursor_path(&screen), "/Users/me/Library/Caches/pip");
    }

    #[test]
    fn the_wheel_moves_the_cursor_and_the_list_follows() {
        let mut screen = sized(64, 18, &[]);
        for _ in 0..12 {
            screen.handle_mouse(Mouse::ScrollDown, false);
        }
        assert_eq!(screen.picker().cursor(), 10, "it stops at the end");
        let terminal = render(&screen, 64, 18);
        let buffer = terminal.backend().buffer();
        let (_, y) = find(buffer, "ubuntu");
        assert_eq!(
            buffer[(2, y)].bg,
            Color::LightBlue,
            "the cursor's row is drawn"
        );
        screen.handle_mouse(Mouse::ScrollUp, false);
        assert_eq!(screen.picker().cursor(), 9);
    }

    #[test]
    fn clicks_off_the_list_and_in_dialogs_do_nothing() {
        let before = sized(80, 24, &[]).picker().ticked();
        // The Details box, the title, and the borders.
        let mut screen = sized(80, 24, &[]);
        for (x, y) in [(5, 20), (5, 0), (0, 5), (5, 1)] {
            screen.handle_mouse(Mouse::Click { x, y, shift: false }, false);
        }
        assert_eq!(
            (screen.picker().ticked(), screen.picker().cursor()),
            (before.clone(), 0)
        );
        // Every dialog, and a too-small screen: a stray click never acts.
        for keys in [
            &[Key::Enter][..],
            &[Key::Char('h')],
            &[Key::Down, Key::Char('x')],
            &[],
        ] {
            let mut screen = sized(80, 24, keys);
            let too_small = keys.is_empty();
            for mouse in [
                Mouse::Click {
                    x: 30,
                    y: 11,
                    shift: false,
                },
                Mouse::Click {
                    x: 30,
                    y: 3,
                    shift: true,
                },
                Mouse::ScrollDown,
            ] {
                screen.handle_mouse(mouse, too_small);
            }
            assert_eq!(screen.picker().ticked(), before, "{keys:?}");
            assert_eq!(screen.is_confirming(), keys == [Key::Enter]);
            assert_eq!(screen.is_helping(), keys == [Key::Char('h')]);
            assert_eq!(screen.excluding().is_some(), keys.len() == 2);
        }
    }

    #[test]
    fn m_turns_the_mouse_off_and_on() {
        let mut screen = sized(80, 24, &[]);
        assert!(screen.is_mouse_on(), "it starts on");
        assert_eq!(screen.handle(Key::Char('m'), false), Outcome::Continue);
        assert!(!screen.is_mouse_on());
        let terminal = render(&screen, 80, 24);
        let buffer = terminal.backend().buffer();
        find(buffer, "mouse off (m)");
        find(buffer, MOUSE_OFF_MESSAGE);
        insta::assert_snapshot!("80x24_mouse_off", terminal.backend());
        click_on(&mut screen, "site/node_modules", false);
        screen.handle_mouse(Mouse::ScrollDown, false);
        assert!(!is_ticked(&screen, "site/node_modules"));
        assert_eq!(screen.picker().cursor(), 0, "off, the mouse does nothing");
        screen.handle(Key::Char('m'), false);
        assert!(screen.is_mouse_on());
        let terminal = render(&screen, 80, 24);
        assert!(try_find(terminal.backend().buffer(), "mouse off", 0).is_none());
        find(terminal.backend().buffer(), MOUSE_ON_MESSAGE);
        // While typing a filter, m is filter text.
        let screen = sized(80, 24, &[Key::Char('/'), Key::Char('m')]);
        assert!(screen.is_mouse_on());
        assert_eq!(screen.picker().filter(), "m");
        // In the treemap and restore it works too.
        let mut screen = treemap_screen(&[Key::Char('t'), Key::Char('m')]);
        assert!(!screen.is_mouse_on());
        assert!(screen.picker().is_treemap());
        screen.handle(Key::Esc, false);
        let screen = restore_screen(&[Key::Char('m')]);
        assert!(!screen.is_mouse_on());
    }

    #[test]
    fn clicks_in_the_treemap_tick_blocks_and_the_more_block_says_why_not() {
        let mut screen = treemap_screen(&[Key::Char('t')]);
        click_on(&mut screen, "✓ old-game/target", false);
        assert_eq!(cursor_path(&screen), "/Users/me/projects/old-game/target");
        assert!(!is_ticked(&screen, "old-game/target"));
        assert!(screen.picker().is_treemap());
        click_on(&mut screen, "old-game/target", false);
        assert!(is_ticked(&screen, "old-game/target"));
        click_on(&mut screen, "5 more", false);
        assert_eq!(screen.picker().message(), Some(crate::picker::MORE_MESSAGE));
        // The wheel does nothing there.
        let cursor = screen.picker().cursor();
        screen.handle_mouse(Mouse::ScrollDown, false);
        assert_eq!(screen.picker().cursor(), cursor);
    }

    #[test]
    fn the_hint_lines_name_m_at_every_width() {
        for width in [MIN_WIDTH, 64, 79, 80, 90, 100, 110] {
            let line = hints(width);
            assert!(line.contains(" m "), "{width}: {line:?}");
            let terminal = render(&restore_screen(&[]), width, 24);
            let buffer = terminal.backend().buffer();
            let line: String = (0..width).map(|x| buffer[(x, 23)].symbol()).collect();
            assert!(line.contains(" m "), "restore {width}: {line:?}");
        }
        assert!(hints(110).contains("m mouse"), "the wide form says mouse");
        let tiers = hint_tiers(Purpose::Trash);
        assert!(Line::from(tiers.last().unwrap().clone()).width() <= usize::from(MIN_WIDTH));
        let tiers = hint_tiers(Purpose::Restore);
        assert!(Line::from(tiers.last().unwrap().clone()).width() <= usize::from(MIN_WIDTH));
        let screen = treemap_screen(&[Key::Char('t')]);
        let line = treemap_hint_line(screen.picker());
        assert!(line.width() <= usize::from(MIN_WIDTH), "{}", line.width());
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(text.contains(" m "), "{text:?}");
    }

    /// The sample screen with the sample Docker items, after `keys`.
    fn docker_screen(keys: &[Key]) -> Screen {
        let mut screen = Screen::new(sample().with_docker_items(crate::docker::sample_items()));
        for &key in keys {
            assert_eq!(screen.handle(key, false), Outcome::Continue, "{key:?}");
        }
        screen
    }

    /// Moves the cursor onto the first Docker item, a build step that one
    /// other step builds on: the four items are listed last.
    fn to_docker_row() -> Vec<Key> {
        let screen = docker_screen(&[]);
        let rows = screen.picker().visible().len();
        vec![Key::Down; rows - 4]
    }

    #[test]
    fn y_chooses_the_ticked_docker_items_apart_from_the_candidates() {
        let mut keys = to_docker_row();
        keys.extend([Key::Space, Key::Enter]);
        let mut screen = docker_screen(&keys);
        assert!(screen.is_confirming());
        let Outcome::Chosen(chosen) = screen.handle(Key::Char('y'), false) else {
            panic!("y confirms");
        };
        let ids: Vec<&str> = chosen.docker_items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["deps", "copy"]);
        assert_eq!(chosen.candidates, sample().ticked());
    }

    #[test]
    fn x_on_the_docker_row_opens_no_exclude_prompt() {
        let mut keys = to_docker_row();
        keys.push(Key::Char('x'));
        let mut screen = docker_screen(&keys);
        // Any key would answer an open prompt; `y` would exclude.
        assert_eq!(screen.handle(Key::Char('y'), false), Outcome::Continue);
    }

    #[test]
    fn a_long_build_step_is_cut_at_its_end() {
        assert_eq!(fit_start("RUN npm ci", 10), "RUN npm ci");
        assert_eq!(fit_start("RUN npm ci --quiet", 10), "RUN npm c…");
    }

    #[test]
    fn docker_prune_snapshots() {
        let row = docker_screen(&to_docker_row());
        insta::assert_snapshot!("80x24_docker_row", render(&row, 80, 24).backend());
        let mut keys = to_docker_row();
        keys.push(Key::Space);
        let ticked = docker_screen(&keys);
        insta::assert_snapshot!("80x24_docker_ticked", render(&ticked, 80, 24).backend());
        let mut keys = to_docker_row();
        keys.extend([Key::Space, Key::Enter]);
        let both = docker_screen(&keys);
        insta::assert_snapshot!("80x24_docker_dialog", render(&both, 80, 24).backend());
        let mut keys = vec![Key::Char('n')];
        keys.extend(to_docker_row());
        keys.extend([Key::Space, Key::Enter]);
        let only = docker_screen(&keys);
        insta::assert_snapshot!("80x24_docker_only_dialog", render(&only, 80, 24).backend());
        let mut empty = Screen::new(sample().with_docker(Ok(Vec::new())));
        for _ in 0..empty.picker().visible().len() {
            empty.handle(Key::Down, false);
        }
        insta::assert_snapshot!("80x24_docker_empty", render(&empty, 80, 24).backend());
    }
}
