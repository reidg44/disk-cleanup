//! PROTOTYPE for #18, throwaway: three full-screen layouts of the `clean`
//! picker, switchable with Tab, on made-up candidates. Nothing is scanned and
//! nothing is trashed.
//!
//! Question: what should the full-screen picker look like?
//! Run: `cargo run --example prototype_picker`
//! Dump every screen as text: `cargo run --example prototype_picker -- --dump 80x24`
#![allow(clippy::pedantic, clippy::all, missing_docs)]

use std::io;

use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Cell, Clear, Paragraph, Row, Table};
use ratatui::{Frame, Terminal};

const KINDS: [&str; 5] = [
    "Build artifacts",
    "Tool caches",
    "App caches",
    "Large files",
    "Unopened downloads",
];
const VARIANTS: [&str; 4] = [
    "A Boxed list",
    "A+ Boxed list in color",
    "B Table",
    "C Dense with bars",
];

struct Item {
    path: &'static str,
    size: u64,
    kind: usize,
    ticked: bool,
    in_use: bool,
    owner: &'static str,
    last_used: &'static str,
    why: &'static str,
}

fn items() -> Vec<Item> {
    let mut v = Vec::new();
    let mut add = |path: &'static str,
                   gb: f64,
                   kind: usize,
                   in_use: bool,
                   owner: &'static str,
                   last_used: &'static str,
                   why: &'static str| {
        let ticked = kind <= 1 && !in_use;
        v.push(Item {
            path,
            size: (gb * 1e9) as u64,
            kind,
            ticked,
            in_use,
            owner,
            last_used,
            why,
        });
    };
    add(
        "~/projects/photo-sorter/target",
        8.4,
        0,
        false,
        "",
        "41 days ago",
        "Pre-ticked: a build artifact cargo rebuilds.",
    );
    add(
        "~/projects/disk-cleanup/target",
        3.9,
        0,
        true,
        "cargo",
        "today",
        "Not ticked: in use (cargo is running).",
    );
    add(
        "~/projects/old-blog/node_modules",
        1.2,
        0,
        false,
        "",
        "212 days ago",
        "Pre-ticked: bun install rebuilds it.",
    );
    add(
        "~/projects/scratch/elm-stuff/.venv",
        0.61,
        0,
        false,
        "",
        "1 year ago",
        "Pre-ticked: uv rebuilds it.",
    );
    add(
        "~/projects/home-assistant-config/.mypy_cache",
        0.04,
        0,
        false,
        "",
        "33 days ago",
        "Pre-ticked: mypy rebuilds it.",
    );
    add(
        "~/Library/Caches/Homebrew",
        4.6,
        1,
        false,
        "brew",
        "6 days ago",
        "Pre-ticked: brew downloads again on demand.",
    );
    add(
        "~/.cargo/registry/cache",
        2.1,
        1,
        true,
        "cargo",
        "today",
        "Not ticked: in use (cargo is running).",
    );
    add(
        "~/.bun/install/cache",
        1.7,
        1,
        true,
        "bun",
        "today",
        "Not ticked: in use (bun is running).",
    );
    add(
        "~/Library/Caches/pip",
        0.33,
        1,
        false,
        "pip",
        "90 days ago",
        "Pre-ticked: pip downloads again on demand.",
    );
    add(
        "~/Library/Caches/com.spotify.client",
        3.2,
        2,
        true,
        "Spotify",
        "today",
        "Not ticked: in use (Spotify is running).",
    );
    add(
        "~/Library/Caches/Google/Chrome",
        1.9,
        2,
        false,
        "Google Chrome",
        "3 days ago",
        "Never pre-ticked: app caches are yours to pick.",
    );
    add(
        "~/Library/Caches/com.tinyspeck.slackmacgap",
        0.88,
        2,
        false,
        "Slack",
        "12 days ago",
        "Never pre-ticked: app caches are yours to pick.",
    );
    add(
        "~/Library/Caches/JetBrains/IntelliJIdea2025.3",
        0.51,
        2,
        false,
        "IntelliJ IDEA",
        "140 days ago",
        "Never pre-ticked: app caches are yours to pick.",
    );
    add(
        "~/Movies/Exports/wedding-final-4k-master.mov",
        14.8,
        3,
        false,
        "",
        "2 years ago",
        "Never pre-ticked: a large file can't be rebuilt.",
    );
    add(
        "~/VMs/ubuntu-24.04-arm.utm",
        22.0,
        3,
        false,
        "",
        "300 days ago",
        "Never pre-ticked: a large file can't be rebuilt.",
    );
    add(
        "~/Downloads/Xcode_26.1.xip",
        11.3,
        4,
        false,
        "",
        "not opened in 120 days",
        "Never pre-ticked: you may still want it.",
    );
    add(
        "~/Downloads/ubuntu-24.04-desktop-arm64.iso",
        3.1,
        4,
        false,
        "",
        "not opened in 95 days",
        "Never pre-ticked: you may still want it.",
    );
    add(
        "~/Downloads/Zoom.pkg",
        0.15,
        4,
        false,
        "",
        "not opened in 400 days",
        "Never pre-ticked: you may still want it.",
    );
    v.sort_by(|a, b| a.kind.cmp(&b.kind).then(b.size.cmp(&a.size)));
    v
}

#[derive(Clone, Copy, PartialEq)]
enum Entry {
    Header(usize),
    Item(usize),
}

struct App {
    items: Vec<Item>,
    collapsed: [bool; 5],
    cursor: usize,
    filter: String,
    filtering: bool,
    variant: usize,
    dialog: bool,
    message: Option<&'static str>,
}

impl App {
    fn new() -> Self {
        Self {
            items: items(),
            collapsed: [false; 5],
            cursor: 0,
            filter: String::new(),
            filtering: false,
            variant: 1,
            dialog: false,
            message: None,
        }
    }

    fn matches(&self, i: &Item) -> bool {
        self.filter.is_empty() || i.path.to_lowercase().contains(&self.filter.to_lowercase())
    }

    fn entries(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        for k in 0..KINDS.len() {
            let members: Vec<usize> = (0..self.items.len())
                .filter(|&i| self.items[i].kind == k && self.matches(&self.items[i]))
                .collect();
            if members.is_empty() {
                continue;
            }
            out.push(Entry::Header(k));
            if !self.collapsed[k] {
                out.extend(members.into_iter().map(Entry::Item));
            }
        }
        out
    }

    fn current(&self) -> Option<Entry> {
        self.entries().get(self.cursor).copied()
    }

    fn ticked_total(&self) -> (usize, u64) {
        let t = self.items.iter().filter(|i| i.ticked);
        (t.clone().count(), t.map(|i| i.size).sum())
    }

    fn group_stats(&self, k: usize) -> (usize, usize, u64) {
        let g: Vec<&Item> = self.items.iter().filter(|i| i.kind == k).collect();
        let ticked: Vec<&&Item> = g.iter().filter(|i| i.ticked).collect();
        (g.len(), ticked.len(), ticked.iter().map(|i| i.size).sum())
    }

    fn group_size(&self, k: usize) -> u64 {
        self.items
            .iter()
            .filter(|i| i.kind == k)
            .map(|i| i.size)
            .sum()
    }

    /// "4/5 ticked · 10.2 of 14.1 GB"
    fn group_label(&self, k: usize) -> String {
        let (n, t, s) = self.group_stats(k);
        format!(
            "{t}/{n} ticked · {} of {}",
            size(s),
            size(self.group_size(k))
        )
    }

    /// Returns false to quit.
    fn key(&mut self, code: KeyCode, mods: KeyModifiers) -> bool {
        self.message = None;
        let ctrl_c = code == KeyCode::Char('c') && mods.contains(KeyModifiers::CONTROL);
        if ctrl_c {
            return false;
        }
        if code == KeyCode::Tab {
            self.variant = (self.variant + 1) % VARIANTS.len();
            return true;
        }
        if code == KeyCode::BackTab {
            self.variant = (self.variant + VARIANTS.len() - 1) % VARIANTS.len();
            return true;
        }
        if self.dialog {
            match code {
                KeyCode::Char('y') => {
                    self.dialog = false;
                    self.message =
                        Some("PROTOTYPE: would leave full screen and trash now. Nothing trashed.");
                }
                KeyCode::Char('q') => return false,
                _ => self.dialog = false,
            }
            return true;
        }
        if self.filtering {
            match code {
                KeyCode::Esc => {
                    self.filter.clear();
                    self.filtering = false;
                }
                KeyCode::Enter => self.filtering = false,
                KeyCode::Backspace => {
                    self.filter.pop();
                }
                KeyCode::Char(c) => self.filter.push(c),
                _ => {}
            }
            self.cursor = 0;
            return true;
        }
        let len = self.entries().len();
        match code {
            KeyCode::Up => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Down => self.cursor = (self.cursor + 1).min(len.saturating_sub(1)),
            KeyCode::Left | KeyCode::Right => {
                let collapse = code == KeyCode::Left;
                if let Some(e) = self.current() {
                    let k = match e {
                        Entry::Header(k) => k,
                        Entry::Item(i) => self.items[i].kind,
                    };
                    self.collapsed[k] = collapse;
                    let entries = self.entries();
                    self.cursor = entries
                        .iter()
                        .position(|e| *e == Entry::Header(k))
                        .unwrap_or(0);
                }
            }
            KeyCode::Char(' ') => match self.current() {
                Some(Entry::Item(i)) => {
                    if self.items[i].in_use {
                        self.message = Some("In use: can't tick it while its owner runs.");
                    } else {
                        self.items[i].ticked = !self.items[i].ticked;
                    }
                }
                Some(Entry::Header(k)) => {
                    let all = self
                        .items
                        .iter()
                        .filter(|i| i.kind == k && !i.in_use)
                        .all(|i| i.ticked);
                    for i in self.items.iter_mut().filter(|i| i.kind == k && !i.in_use) {
                        i.ticked = !all;
                    }
                }
                None => {}
            },
            KeyCode::Char('a') => {
                for i in self.items.iter_mut().filter(|i| i.kind <= 1 && !i.in_use) {
                    i.ticked = true;
                }
            }
            KeyCode::Char('n') => self.items.iter_mut().for_each(|i| i.ticked = false),
            KeyCode::Char('/') => self.filtering = true,
            KeyCode::Esc if !self.filter.is_empty() => {
                self.filter.clear();
                self.cursor = 0;
            }
            KeyCode::Esc | KeyCode::Char('q') => return false,
            KeyCode::Enter => {
                if self.ticked_total().0 == 0 {
                    self.message = Some("Nothing ticked");
                } else {
                    self.dialog = true;
                }
            }
            _ => {}
        }
        true
    }
}

fn size(b: u64) -> String {
    let b = b as f64;
    if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else {
        format!("{:.0} MB", b / 1e6)
    }
}

/// Keeps the tail of a path that doesn't fit: "…/photo-sorter/target".
fn fit(path: &str, width: usize) -> String {
    let n = path.chars().count();
    if n <= width || width < 2 {
        return path.to_string();
    }
    let tail: String = path.chars().skip(n - (width - 1)).collect();
    format!("…{tail}")
}

fn window(len: usize, cursor: usize, height: usize) -> (usize, usize) {
    let offset = cursor.saturating_sub(height.saturating_sub(1));
    (offset, (offset + height).min(len))
}

fn hints(app: &App, width: u16) -> Line<'static> {
    if let Some(m) = app.message {
        return Line::from(m.to_string()).yellow();
    }
    if app.filtering {
        return Line::from(vec![
            Span::raw("Filter: "),
            Span::raw(app.filter.clone()).bold(),
            Span::raw("▏  Enter done · Esc clear").dim(),
        ]);
    }
    let k = |s: &'static str| Span::raw(s).bold();
    let d = |s: &'static str| Span::raw(s).dim();
    let mut spans = if width < 80 {
        vec![
            k("↑↓←→"),
            d(" move/fold · "),
            k("Space"),
            d(" tick · "),
            k("a n"),
            d(" · "),
            k("/"),
            d(" filter · "),
            k("Enter"),
            d(" · "),
            k("q"),
        ]
    } else {
        vec![
            k("↑↓"),
            d(" move  "),
            k("←→"),
            d(" fold  "),
            k("Space"),
            d(" tick  "),
            k("a"),
            d("/"),
            k("n"),
            d(" all/none  "),
            k("/"),
            d(" filter  "),
            k("Enter"),
            d(" trash…  "),
            k("q"),
            d(" quit"),
        ]
    };
    if !app.filter.is_empty() {
        spans.insert(0, Span::raw(format!("[/{}] ", app.filter)).cyan());
    }
    Line::from(spans)
}

fn details_lines(app: &App) -> Vec<Line<'static>> {
    match app.current() {
        Some(Entry::Item(i)) => {
            let it = &app.items[i];
            let owner = if it.owner.is_empty() {
                "—".to_string()
            } else {
                it.owner.to_string()
            };
            let state = if it.in_use {
                "in use".red().to_string()
            } else {
                "not running".to_string()
            };
            vec![
                Line::from(it.path.to_string()).bold(),
                Line::from(if it.kind == 4 {
                    format!("{} · {}", size(it.size), it.last_used)
                } else if it.owner.is_empty() {
                    format!("{} · last used {}", size(it.size), it.last_used)
                } else {
                    format!(
                        "{} · last used {} · {owner}, {state}",
                        size(it.size),
                        it.last_used
                    )
                }),
                Line::from(it.why.to_string()).dim(),
            ]
        }
        Some(Entry::Header(k)) => {
            vec![
                Line::from(KINDS[k].to_string()).bold(),
                Line::from(app.group_label(k)),
                Line::from("Space ticks or unticks the whole group (in-use rows stay unticked).")
                    .dim(),
            ]
        }
        None => vec![Line::from("No candidates match the filter.").dim()],
    }
}

fn tick_mark(it: &Item) -> &'static str {
    if it.in_use {
        "[-]"
    } else if it.ticked {
        "[x]"
    } else {
        "[ ]"
    }
}

fn fold_mark(app: &App, k: usize) -> &'static str {
    if app.collapsed[k] { "▸" } else { "▾" }
}

// ---------- Variant A: boxed list, details box at the bottom ----------

fn variant_a(f: &mut Frame, app: &App, area: Rect) {
    let [top, list, details, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(5),
        Constraint::Length(1),
    ])
    .areas(area);
    let (n, s) = app.ticked_total();
    f.render_widget(
        Line::from(vec![
            Span::raw(" disk-cleanup clean").bold(),
            Span::raw(format!("   Ticked: {n} · {}", size(s))).green(),
        ]),
        top,
    );

    let block = Block::bordered().title(" Candidates ");
    let inner = block.inner(list);
    f.render_widget(block, list);
    let entries = app.entries();
    let (from, to) = window(entries.len(), app.cursor, inner.height as usize);
    let w = inner.width as usize;
    let lines: Vec<Line> = (from..to)
        .map(|ix| {
            let line = match entries[ix] {
                Entry::Header(k) => Line::from(format!(
                    "{} {}  {}",
                    fold_mark(app, k),
                    KINDS[k],
                    app.group_label(k)
                ))
                .bold(),
                Entry::Item(i) => {
                    let it = &app.items[i];
                    let note = if it.in_use { "  in use" } else { "" };
                    let fixed = 4 + 3 + 1 + 8 + 2 + note.len();
                    let text = format!(
                        "    {} {:>8}  {}{note}",
                        tick_mark(it),
                        size(it.size),
                        fit(it.path, w.saturating_sub(fixed))
                    );
                    if it.in_use {
                        Line::from(text).dark_gray()
                    } else {
                        Line::from(text)
                    }
                }
            };
            if ix == app.cursor {
                line.reversed()
            } else {
                line
            }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);

    f.render_widget(
        Paragraph::new(details_lines(app)).block(Block::bordered().title(" Details ")),
        details,
    );
    f.render_widget(hints(app, keys.width), keys);
}

// ---------- Variant A+: A in color (named ANSI colors, so the theme adapts) ----------

fn kind_color(k: usize) -> Color {
    [
        Color::Blue,
        Color::Magenta,
        Color::Yellow,
        Color::Red,
        Color::Cyan,
    ][k]
}

fn size_span(b: u64) -> Span<'static> {
    let s = Span::raw(format!("{:>8}", size(b)));
    if b >= 10_000_000_000 {
        s.red().bold()
    } else if b >= 1_000_000_000 {
        s.yellow()
    } else {
        s
    }
}

/// The cursor row: one solid bar, white on blue, whatever the row's colors.
fn cursor_bar(line: Line<'static>, width: usize) -> Line<'static> {
    let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
    Line::from(format!("{text:<width$}"))
        .white()
        .on_blue()
        .bold()
}

fn variant_a_color(f: &mut Frame, app: &App, area: Rect) {
    let [top, list, details, keys] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(5),
        Constraint::Length(1),
    ])
    .areas(area);
    let (n, s) = app.ticked_total();
    f.render_widget(
        Line::from(vec![
            Span::raw(" disk-cleanup clean ").black().on_cyan().bold(),
            Span::raw("  Ticked: "),
            Span::raw(format!("{n} · {}", size(s))).green().bold(),
        ]),
        top,
    );

    let block = Block::bordered()
        .border_style(Style::new().cyan())
        .title(Line::from(" Candidates ").bold());
    let inner = block.inner(list);
    f.render_widget(block, list);
    let entries = app.entries();
    let (from, to) = window(entries.len(), app.cursor, inner.height as usize);
    let w = inner.width as usize;
    let lines: Vec<Line> = (from..to)
        .map(|ix| {
            let line = match entries[ix] {
                Entry::Header(k) => Line::from(vec![
                    Span::raw(format!("{} {}", fold_mark(app, k), KINDS[k]))
                        .fg(kind_color(k))
                        .bold(),
                    Span::raw(format!("  {}", app.group_label(k))).dim(),
                ]),
                Entry::Item(i) => {
                    let it = &app.items[i];
                    let note = if it.in_use { "  in use" } else { "" };
                    let fixed = 4 + 3 + 1 + 8 + 2 + note.len();
                    let path = fit(it.path, w.saturating_sub(fixed));
                    if it.in_use {
                        Line::from(vec![
                            Span::raw(format!(
                                "    {} {:>8}  {path}",
                                tick_mark(it),
                                size(it.size)
                            ))
                            .dark_gray(),
                            Span::raw(note).red(),
                        ])
                    } else {
                        let mark = Span::raw(tick_mark(it));
                        let mark = if it.ticked {
                            mark.green().bold()
                        } else {
                            mark.dark_gray()
                        };
                        Line::from(vec![
                            Span::raw("    "),
                            mark,
                            Span::raw(" "),
                            size_span(it.size),
                            Span::raw(format!("  {path}")),
                        ])
                    }
                }
            };
            if ix == app.cursor {
                cursor_bar(line, w)
            } else {
                line
            }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);

    let (lines, color) = match app.current() {
        Some(Entry::Item(i)) => {
            let it = &app.items[i];
            let mut second = vec![size_span(it.size).bold(), Span::raw(" · ")];
            second.push(Span::raw(if it.kind == 4 {
                it.last_used.to_string()
            } else {
                format!("last used {}", it.last_used)
            }));
            if !it.owner.is_empty() {
                second.push(Span::raw(format!(" · {}, ", it.owner)));
                second.push(if it.in_use {
                    Span::raw("in use").red().bold()
                } else {
                    Span::raw("not running").green()
                });
            }
            let why = Span::raw(it.why);
            let why = if it.ticked {
                why.green()
            } else if it.in_use {
                why.red()
            } else {
                why.yellow()
            };
            (
                vec![
                    Line::from(it.path).bold(),
                    Line::from(second),
                    Line::from(why),
                ],
                kind_color(it.kind),
            )
        }
        Some(Entry::Header(k)) => (
            vec![
                Line::from(KINDS[k]).fg(kind_color(k)).bold(),
                Line::from(app.group_label(k)),
                Line::from("Space ticks or unticks the whole group (in-use rows stay unticked).")
                    .dim(),
            ],
            kind_color(k),
        ),
        None => (
            vec![Line::from("No candidates match the filter.").dim()],
            Color::Gray,
        ),
    };
    f.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_style(Style::new().fg(color))
                .title(Line::from(" Details ").bold()),
        ),
        details,
    );
    let mut h = hints(app, keys.width);
    for span in &mut h.spans {
        if span.style.add_modifier.contains(Modifier::BOLD) && app.message.is_none() {
            span.style = span.style.fg(Color::Cyan);
        }
    }
    f.render_widget(h, keys);
}

// ---------- Variant B: table with columns, group rows as separators ----------

fn variant_b(f: &mut Frame, app: &App, area: Rect) {
    let [table_area, rule, details, keys] = Layout::vertical([
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Length(1),
    ])
    .areas(area);
    let narrow = area.width < 70;
    let entries = app.entries();
    let body_h = table_area.height.saturating_sub(1) as usize;
    let (from, to) = window(entries.len(), app.cursor, body_h);
    let rows: Vec<Row> = (from..to)
        .map(|ix| {
            let row = match entries[ix] {
                Entry::Header(k) => {
                    let (n, t, s) = app.group_stats(k);
                    Row::new(vec![
                        Cell::from(fold_mark(app, k)),
                        Cell::from(size(app.group_size(k))),
                        Cell::from(format!("{}  ({t}/{n} ticked, {})", KINDS[k], size(s))),
                        Cell::from(""),
                    ])
                    .style(Style::new().bold().bg(Color::DarkGray).fg(Color::White))
                }
                Entry::Item(i) => {
                    let it = &app.items[i];
                    let status = if it.in_use {
                        format!("in use: {}", it.owner)
                    } else {
                        it.last_used.to_string()
                    };
                    let r = Row::new(vec![
                        Cell::from(tick_mark(it)),
                        Cell::from(size(it.size)),
                        Cell::from(fit(
                            it.path,
                            if narrow {
                                (area.width as usize).saturating_sub(16)
                            } else {
                                (area.width as usize).saturating_sub(42)
                            },
                        )),
                        Cell::from(if narrow { String::new() } else { status }),
                    ]);
                    if it.in_use { r.dark_gray() } else { r }
                }
            };
            if ix == app.cursor {
                row.reversed()
            } else {
                row
            }
        })
        .collect();
    let widths = if narrow {
        vec![
            Constraint::Length(3),
            Constraint::Length(8),
            Constraint::Fill(1),
            Constraint::Length(0),
        ]
    } else {
        vec![
            Constraint::Length(3),
            Constraint::Length(8),
            Constraint::Fill(1),
            Constraint::Length(26),
        ]
    };
    let (n, s) = app.ticked_total();
    let header = Row::new(vec![
        "",
        "Size",
        "Path",
        if narrow { "" } else { "Last used / status" },
    ])
    .style(Style::new().add_modifier(Modifier::UNDERLINED));
    let table = Table::new(rows, widths).header(header).column_spacing(1);
    f.render_widget(table, table_area);

    let total = format!(" {n} ticked · {} ", size(s));
    let dash = "─".repeat((rule.width as usize).saturating_sub(total.chars().count() + 2));
    f.render_widget(
        Line::from(vec![
            Span::raw("──"),
            Span::raw(total).green().bold(),
            Span::raw(dash),
        ]),
        rule,
    );
    f.render_widget(Paragraph::new(details_lines(app)), details);
    f.render_widget(hints(app, keys.width), keys);
}

// ---------- Variant C: no borders, size bars, total as a gauge ----------

fn variant_c(f: &mut Frame, app: &App, area: Rect) {
    let [gauge, list, rule, details, keys] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Length(1),
    ])
    .areas(area);
    let (n, s) = app.ticked_total();
    let all: u64 = app.items.iter().map(|i| i.size).sum();
    let gw = (gauge.width as usize).saturating_sub(2);
    let filled = ((s as f64 / all as f64) * gw as f64).round() as usize;
    f.render_widget(
        Paragraph::new(vec![
            Line::from(vec![
                Span::raw(format!("{} ", size(s))).green().bold(),
                Span::raw(format!("of {} ticked ({n} candidates)", size(all))).dim(),
            ]),
            Line::from(vec![
                Span::raw("█".repeat(filled)).green(),
                Span::raw("░".repeat(gw.saturating_sub(filled))).dark_gray(),
            ]),
        ]),
        gauge,
    );

    let max = app.items.iter().map(|i| i.size).max().unwrap_or(1);
    let entries = app.entries();
    let (from, to) = window(entries.len(), app.cursor, list.height as usize);
    let w = list.width as usize;
    let bar_w = if w < 70 { 0 } else { 10 };
    let lines: Vec<Line> = (from..to)
        .map(|ix| {
            let line = match entries[ix] {
                Entry::Header(k) => Line::from(vec![
                    Span::raw(format!(
                        "{} {} ",
                        fold_mark(app, k),
                        KINDS[k].to_uppercase()
                    ))
                    .bold()
                    .cyan(),
                    Span::raw(app.group_label(k)).dim(),
                ]),
                Entry::Item(i) => {
                    let it = &app.items[i];
                    let b = ((it.size as f64 / max as f64) * bar_w as f64).ceil() as usize;
                    let mark = if it.in_use {
                        " ⊘ "
                    } else if it.ticked {
                        " ● "
                    } else {
                        " ○ "
                    };
                    let path = fit(it.path, w.saturating_sub(4 + bar_w + 1 + 9));
                    let mut spans = vec![Span::raw(mark)];
                    if bar_w > 0 {
                        spans.push(Span::raw("▇".repeat(b)).magenta());
                        spans.push(Span::raw(" ".repeat(bar_w - b + 1)));
                    }
                    spans.push(Span::raw(format!("{:>8} ", size(it.size))));
                    spans.push(Span::raw(path));
                    let l = Line::from(spans);
                    if it.in_use { l.dark_gray() } else { l }
                }
            };
            if ix == app.cursor {
                line.on_blue()
            } else {
                line
            }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), list);
    f.render_widget(
        Line::from("╌".repeat(rule.width as usize)).dark_gray(),
        rule,
    );
    f.render_widget(Paragraph::new(details_lines(app)), details);
    f.render_widget(hints(app, keys.width), keys);
}

// ---------- Shared: confirm dialog (#20), too-small screen, switcher ----------

fn dialog(f: &mut Frame, app: &App, area: Rect) {
    let (n, s) = app.ticked_total();
    let mut lines = vec![
        Line::from(format!("Trash {n} candidates, {}?", size(s))).bold(),
        Line::from(""),
    ];
    for k in 0..KINDS.len() {
        let (_, t, gs) = app.group_stats(k);
        if t > 0 {
            lines.push(Line::from(format!(
                "  {:<20}{t:>3}  {:>8}",
                KINDS[k],
                size(gs)
            )));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(vec![
        Span::raw("y").bold(),
        Span::raw(" trash   "),
        Span::raw("n").bold(),
        Span::raw("/Esc back   [y/N]"),
    ]));
    let h = lines.len() as u16 + 2;
    let w = 44.min(area.width);
    let r = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + area.height.saturating_sub(h) / 2,
        w,
        h.min(area.height),
    );
    f.render_widget(Clear, r);
    f.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(" Confirm ").yellow()),
        r,
    );
}

fn too_small(f: &mut Frame, area: Rect) {
    let lines = vec![
        Line::from("Window too small"),
        Line::from(format!("{}x{}, needs 60x10", area.width, area.height)).dim(),
        Line::from("q quits").dim(),
    ];
    let y = area.height.saturating_sub(3) / 2;
    f.render_widget(
        Paragraph::new(lines).centered(),
        Rect::new(area.x, y, area.width, 3.min(area.height)),
    );
}

fn switcher(f: &mut Frame, app: &App, area: Rect) {
    let text = format!(" PROTOTYPE ◀ {} ▶ Tab ", VARIANTS[app.variant]);
    let w = text.chars().count() as u16;
    if area.width > w {
        f.render_widget(Line::from(text).black().on_magenta().centered(), area);
    }
}

fn draw(f: &mut Frame, app: &App) {
    let full = f.area();
    if full.width < 60 || full.height < 11 {
        too_small(f, full);
        return;
    }
    // PROTOTYPE: the top row is the switcher's; the picker gets the rest.
    let [bar, area] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(full);
    match app.variant {
        0 => variant_a(f, app, area),
        1 => variant_a_color(f, app, area),
        2 => variant_b(f, app, area),
        _ => variant_c(f, app, area),
    }
    if app.dialog {
        dialog(f, app, area);
    }
    switcher(f, app, bar);
}

fn dump(spec: &str) -> io::Result<()> {
    let (w, h) = spec.split_once('x').expect("--dump WxH");
    let (w, h): (u16, u16) = (w.parse().unwrap(), h.parse().unwrap());
    for v in 0..VARIANTS.len() {
        for (label, dialog, cursor) in [("cursor on a row", false, 2), ("confirm dialog", true, 2)]
        {
            let mut app = App::new();
            app.variant = v;
            app.dialog = dialog;
            app.cursor = cursor;
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            t.draw(|f| draw(f, &app)).unwrap();
            println!("=== {} at {w}x{h}: {label}", VARIANTS[v]);
            println!("{}", t.backend());
        }
    }
    Ok(())
}

fn css(c: Color, dark: bool, fallback: &str) -> String {
    let (d, l) = match c {
        Color::Black => ("#1e1e1e", "#000000"),
        Color::Red => ("#f2777a", "#c91b00"),
        Color::Green => ("#99cc99", "#00a600"),
        Color::Yellow => ("#ffcc66", "#a68a00"),
        Color::Blue => ("#6699cc", "#0225c7"),
        Color::Magenta => ("#cc99cc", "#b200b2"),
        Color::Cyan => ("#66cccc", "#00a6b2"),
        Color::Gray | Color::White => ("#e0e0e0", "#bfbfbf"),
        Color::DarkGray => ("#777777", "#808080"),
        _ => return fallback.to_string(),
    };
    (if dark { d } else { l }).to_string()
}

/// PROTOTYPE helper: renders one variant to HTML, in a dark and a light theme.
fn html(spec: &str, variant: usize, out: &str) -> io::Result<()> {
    let (w, h) = spec.split_once('x').expect("WxH");
    let (w, h): (u16, u16) = (w.parse().unwrap(), h.parse().unwrap());
    let mut page = String::from(
        "<html><head><meta charset='utf-8'></head><body style='background:#888;font-family:Menlo,monospace;font-size:13px'>",
    );
    for (label, dialog) in [("cursor on a row", false), ("confirm dialog", true)] {
        let mut app = App::new();
        app.variant = variant;
        app.cursor = 2;
        app.dialog = dialog;
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| draw(f, &app)).unwrap();
        let buf = t.backend().buffer().clone();
        for dark in [true, false] {
            let (bg0, fg0) = if dark {
                ("#1e1e1e", "#d0d0d0")
            } else {
                ("#ffffff", "#1e1e1e")
            };
            page.push_str(&format!("<p>{} · {label} · {}</p><pre style='background:{bg0};color:{fg0};padding:8px;line-height:1.25;display:inline-block'>", VARIANTS[variant], if dark { "dark" } else { "light" }));
            for y in 0..h {
                for x in 0..w {
                    let c = &buf[(x, y)];
                    let rev = c.modifier.contains(Modifier::REVERSED);
                    let mut fg = css(c.fg, dark, fg0);
                    let mut bg = css(c.bg, dark, bg0);
                    if rev {
                        std::mem::swap(&mut fg, &mut bg);
                    }
                    let bold = if c.modifier.contains(Modifier::BOLD) {
                        "font-weight:bold;"
                    } else {
                        ""
                    };
                    let dim = if c.modifier.contains(Modifier::DIM) {
                        "opacity:.6;"
                    } else {
                        ""
                    };
                    let sym = c.symbol().replace('&', "&amp;").replace('<', "&lt;");
                    page.push_str(&format!(
                        "<span style='color:{fg};background:{bg};{bold}{dim}'>{sym}</span>"
                    ));
                }
                page.push('\n');
            }
            page.push_str("</pre>");
        }
    }
    page.push_str("</body></html>");
    std::fs::write(out, page)
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--html") {
        return html(
            &args[pos + 1],
            args[pos + 2].parse().unwrap(),
            &args[pos + 3],
        );
    }
    if let Some(pos) = args.iter().position(|a| a == "--dump") {
        return dump(&args[pos + 1]);
    }
    let mut app = App::new();
    let mut terminal = ratatui::try_init()?;
    let result = (|| -> io::Result<()> {
        loop {
            terminal.draw(|f| draw(f, &app))?;
            if let Event::Key(k) = event::read()? {
                if k.kind != KeyEventKind::Press {
                    continue;
                }
                let small = terminal
                    .size()
                    .map(|s| s.width < 60 || s.height < 10)
                    .unwrap_or(false);
                if small
                    && !matches!(k.code, KeyCode::Char('q'))
                    && !k.modifiers.contains(KeyModifiers::CONTROL)
                {
                    continue;
                }
                if !app.key(k.code, k.modifiers) {
                    return Ok(());
                }
            }
        }
    })();
    ratatui::restore();
    if let Some(m) = app.message {
        println!("{m}");
    }
    result
}
