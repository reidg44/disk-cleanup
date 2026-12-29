//! The picker: the interactive checklist where the user chooses which
//! candidates to trash. Confirming its summary is the explicit consent to
//! trash (ADR 0001).
//!
//! [`Picker`] holds the state (rows, ticks, totals, cursor, filter), so it is
//! tested without a terminal. [`Picker::handle`] takes a [`Key`] and moves the
//! cursor, collapses groups, ticks rows and edits the filter; the full-screen
//! picker (`src/tui.rs`) reads [`Picker::visible`], [`Picker::cursor`],
//! [`Picker::message`] and [`Picker::group_stats`] to draw it. Nothing here
//! knows about the terminal; for the treemap it is told the area the blocks
//! fill ([`Picker::set_treemap_area`]), so arrows can move between them.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ratatui::layout::{Position, Rect};

use crate::docker::{DockerItem, DockerItemKind, NoDockerList};
use crate::plan::TrashPlan;
use crate::restore::{Restorability, Restorable};
use crate::scan::{Candidate, ClutterKind};
use crate::treemap::{self, Direction, Tiles};

/// One candidate in the picker and whether it is ticked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The candidate this row shows.
    pub candidate: Candidate,
    /// Whether the candidate will be trashed (or restored) on confirm.
    pub ticked: bool,
    /// Whether it started ticked: for `clean`, the plan offered it for
    /// trashing (see `plan::plan`); for `restore`, the last run trashed it.
    pub pre_tickable: bool,
    /// The group it is listed under.
    pub group: Group,
    /// Why it can't be ticked, or `None` when it can.
    pub lock: Option<Lock>,
    /// The Docker item this row stands for, in [`Group::DockerPrune`] only.
    pub docker: Option<DockerItem>,
}

/// What the picker is for: choosing what to trash (`clean`) or what to put
/// back (`restore`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Purpose {
    /// Ticked rows go to the Trash.
    #[default]
    Trash,
    /// Ticked rows come back out of the Trash.
    Restore,
}

/// A group of rows under one header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// `clean`: one clutter kind.
    Kind(ClutterKind),
    /// `restore`: one `clean` run, counted from the newest (0).
    Run(usize),
    /// `clean`: Docker's build cache and dangling images, listed last. They
    /// aren't candidates: confirming them deletes them for good (ADR 0004).
    DockerPrune,
}

impl From<ClutterKind> for Group {
    fn from(kind: ClutterKind) -> Self {
        Self::Kind(kind)
    }
}

/// Why a row can't be ticked: it is greyed out with `note`, Space on it
/// shows `message`, and the Details box says `details`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lock {
    /// A word or two after the greyed row ("in use").
    pub note: &'static str,
    /// Shown when Space lands on the row.
    pub message: &'static str,
    /// The Details box's reason line.
    pub details: &'static str,
}

/// An in-use candidate: its owner is running.
pub const IN_USE: Lock = Lock {
    note: "in use",
    message: IN_USE_MESSAGE,
    details: "In use: its owner is running, so it can't be ticked.",
};

/// A trashed candidate whose original path is taken now.
pub const PATH_TAKEN: Lock = Lock {
    note: "path taken",
    message: "Something is at its path now, so it can't go back.",
    details: "Can't go back: something is at its path now. Move that away first.",
};

/// A trashed candidate that is no longer in the Trash.
pub const NOT_IN_TRASH: Lock = Lock {
    note: "not in Trash",
    message: "It's no longer in the Trash, so it can't go back.",
    details: "Can't go back: it's no longer in the Trash (emptied, or put back).",
};

/// A trashed candidate that more than one Trash item could be.
pub const AMBIGUOUS: Lock = Lock {
    note: "unsure",
    message: "More than one item in the Trash could be it.",
    details: "Can't go back: more than one item in the Trash could be it.",
};

/// The picker's state: rows grouped by clutter kind (or for `restore`, by
/// run, newest first), largest first within a group. Rows are numbered from
/// 1 in that order.
///
/// For the full-screen picker it also holds what the keys move: the cursor
/// over the visible entries, the collapsed groups, the path filter, and a
/// one-key message.
#[derive(Debug, Clone, Default)]
pub struct Picker {
    rows: Vec<Row>,
    purpose: Purpose,
    /// For `restore`: each run's header title, newest first.
    run_titles: Vec<String>,
    /// Index into [`Picker::visible`].
    cursor: usize,
    /// Groups whose rows are hidden.
    collapsed: BTreeSet<Group>,
    /// Only rows whose path contains this text (any case) are visible.
    filter: String,
    /// Whether keys are typing into the filter.
    typing_filter: bool,
    /// Shown until the next key.
    message: Option<String>,
    /// Whether the treemap shows in place of the list (`t`, `clean` only).
    treemap: bool,
    /// The area the treemap's blocks fill, for moving between them.
    treemap_area: Rect,
    /// Whether the treemap's cursor is on the `N more` block. The list's
    /// cursor stays where it was.
    on_more_block: bool,
    /// The row last clicked, by index in [`Picker::rows`]: where a
    /// Shift-click's run starts.
    anchor: Option<usize>,
    /// The home folder, shown as `~` at the start of paths.
    home: Option<PathBuf>,
    /// Why the Docker group has no rows, shown in its header, so that it
    /// never just goes missing. `None` when it has rows, and for `restore`.
    docker_note: Option<&'static str>,
}

/// A key the full-screen picker reacts to. The terminal layer turns its own
/// key events into these; nothing here knows about the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
    /// Shift and arrow up: tick while moving up.
    ShiftUp,
    /// Shift and arrow down: tick while moving down.
    ShiftDown,
    /// The space bar.
    Space,
    /// Enter (Return).
    Enter,
    /// Escape.
    Esc,
    /// Backspace (Delete on a Mac keyboard).
    Backspace,
    /// Control-C.
    CtrlC,
    /// A printable character.
    Char(char),
}

/// The treemap block the cursor is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TreemapCursor {
    /// A candidate's block, by index in the layout's blocks.
    Block(usize),
    /// The `N more` block, which holds the candidates too small for a
    /// block of their own.
    More,
}

/// What the full-screen picker does after a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Keep picking.
    Continue,
    /// Go to the confirm step with the ticked rows.
    Confirm,
    /// Leave without trashing anything.
    Quit,
}

/// One line of the full-screen picker's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// A group's header.
    Header(Group),
    /// A row, by its index in [`Picker::rows`].
    Row(usize),
}

/// A group's totals, for its header: every row in the group, filtered or
/// not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GroupStats {
    /// How many rows the group has.
    pub count: usize,
    /// How many of them are ticked.
    pub ticked: usize,
    /// Their total reclaimable size.
    pub reclaimable_size: u64,
}

/// The message when Space lands on an in-use row.
pub const IN_USE_MESSAGE: &str = "In use (its owner is running), so it can't be ticked.";

/// The message when Space lands on the treemap's `N more` block.
pub const MORE_MESSAGE: &str = "Small candidates share this block: tick them in the list.";

/// The Docker items' group name, in its header and the confirm dialog.
pub const DOCKER_PRUNE_LABEL: &str = "Docker prune";

/// The Docker items' group title.
pub const DOCKER_PRUNE_TITLE: &str = "Docker prune, frees space for good";

/// The Docker header's note when Docker has nothing to prune.
pub const DOCKER_EMPTY_NOTE: &str = "no build cache or dangling images";

/// Why a Docker item is never pre-ticked, for its Details box.
pub const DOCKER_PRUNE_REASON: &str = "Never pre-ticked: a prune can't be undone, even by restore.";

/// The Details box's reason for build cache that an image shares.
pub const DOCKER_SHARED_REASON: &str =
    "Never pre-ticked. An image shares it, so it frees nothing while that image stays.";

/// The Details box's reason for a dangling image.
pub const DOCKER_IMAGE_REASON: &str =
    "Never pre-ticked. Build cache can share its data: prune that too to free it all.";

/// The message when Enter is pressed with nothing ticked.
pub const NOTHING_TICKED_MESSAGE: &str = "Nothing ticked";

impl Picker {
    /// Builds the picker from a plan: its pre-tickable candidates start
    /// ticked, the ones it left out start unticked. An in-use candidate, or
    /// an irreplaceable one (a large file), never starts ticked.
    #[must_use]
    pub fn new(plan: TrashPlan) -> Self {
        let ticked = plan.to_trash.into_iter().map(|c| {
            let tick = !c.in_use && c.clutter_kind.is_rebuildable();
            (c, tick, true)
        });
        let unticked = plan.left_out.into_iter().map(|c| (c, false, false));
        let mut rows: Vec<Row> = ticked
            .chain(unticked)
            .map(|(candidate, ticked, pre_tickable)| Row {
                group: Group::Kind(candidate.clutter_kind),
                lock: candidate.in_use.then_some(IN_USE),
                docker: None,
                candidate,
                ticked,
                pre_tickable,
            })
            .collect();
        sort_rows(&mut rows);
        Self {
            rows,
            ..Self::default()
        }
    }

    /// Shows paths under `home` as `~/…`.
    #[must_use]
    pub fn with_home(mut self, home: PathBuf) -> Self {
        self.home = Some(home);
        self
    }

    /// `path` as the picker shows it: `~/…` under the home folder.
    #[must_use]
    pub fn show_path(&self, path: &Path) -> String {
        self.home.as_deref().map_or_else(
            || path.display().to_string(),
            |home| crate::progress::tilde(path, home),
        )
    }

    /// Builds the `restore` picker from what the history lists: one group
    /// per `clean` run, newest first, titled by when it ran. The newest
    /// run's rows that can go back start ticked; rows that can't go back
    /// (path taken, not in the Trash, unsure) can't be ticked.
    #[must_use]
    pub fn for_restore(items: Vec<Restorable>) -> Self {
        let mut times: Vec<String> = items.iter().map(|r| r.entry.time.clone()).collect();
        times.sort_unstable_by(|a, b| b.cmp(a));
        times.dedup();
        let mut rows: Vec<Row> = items
            .into_iter()
            .map(|item| {
                let run = times
                    .iter()
                    .position(|t| *t == item.entry.time)
                    .unwrap_or(0);
                let lock = match item.state {
                    Restorability::Ready => None,
                    Restorability::PathTaken => Some(PATH_TAKEN),
                    Restorability::NotInTrash => Some(NOT_IN_TRASH),
                    Restorability::Ambiguous => Some(AMBIGUOUS),
                };
                let pre_tickable = run == 0;
                Row {
                    candidate: Candidate {
                        clutter_kind: item.entry.clutter_kind,
                        path: item.entry.path,
                        reclaimable_size: item.entry.reclaimable_size,
                        owners: Vec::new(),
                        in_use: false,
                        never_pre_ticked: None,
                    },
                    ticked: pre_tickable && lock.is_none(),
                    pre_tickable,
                    group: Group::Run(run),
                    lock,
                    docker: None,
                }
            })
            .collect();
        sort_rows(&mut rows);
        Self {
            rows,
            purpose: Purpose::Restore,
            run_titles: times.iter().map(|t| run_title(t)).collect(),
            ..Self::default()
        }
    }

    /// Adds a row for each Docker item, in [`Group::DockerPrune`]. A row
    /// holds a stand-in [`Candidate`], named after the item, so it draws and
    /// filters like the others; its group is what keeps it out of
    /// [`Picker::ticked`], the treemap, and the exclude prompt.
    ///
    /// They start unticked and `a` never ticks them (`never_pre_ticked`).
    /// [`Picker::ticked_docker_items`] says which ones are ticked.
    #[must_use]
    pub fn with_docker_items(mut self, items: Vec<DockerItem>) -> Self {
        self.rows.extend(items.into_iter().map(|item| Row {
            candidate: Candidate {
                // Only fills the field: the group is what marks the row.
                clutter_kind: ClutterKind::ToolCache,
                path: PathBuf::from(&item.name),
                reclaimable_size: item.reclaimable_size,
                owners: Vec::new(),
                in_use: false,
                never_pre_ticked: Some(match item.kind {
                    DockerItemKind::BuildCache { shared: true, .. } => DOCKER_SHARED_REASON,
                    DockerItemKind::BuildCache { .. } => DOCKER_PRUNE_REASON,
                    DockerItemKind::DanglingImage => DOCKER_IMAGE_REASON,
                }),
            },
            ticked: false,
            pre_tickable: false,
            group: Group::DockerPrune,
            lock: None,
            docker: Some(item),
        }));
        sort_rows(&mut self.rows);
        self
    }

    /// Adds what Docker answered: a row for each item, or a Docker header
    /// that says why there are none.
    #[must_use]
    pub fn with_docker(mut self, docker: Result<Vec<DockerItem>, NoDockerList>) -> Self {
        match docker {
            Ok(items) if items.is_empty() => self.docker_note = Some(DOCKER_EMPTY_NOTE),
            Ok(items) => return self.with_docker_items(items),
            Err(why) => self.docker_note = Some(why.short()),
        }
        self
    }

    /// Why the Docker group has no rows, if it is shown without any.
    #[must_use]
    pub fn docker_note(&self) -> Option<&'static str> {
        self.docker_note
    }

    /// The ticked Docker items, in display order.
    #[must_use]
    pub fn ticked_docker_items(&self) -> Vec<DockerItem> {
        self.rows
            .iter()
            .filter(|r| r.ticked)
            .filter_map(|r| r.docker.clone())
            .collect()
    }

    /// What the picker is for.
    #[must_use]
    pub fn purpose(&self) -> Purpose {
        self.purpose
    }

    /// The title of `group`'s header: the clutter kind's group title, or
    /// when the run trashed its rows.
    #[must_use]
    pub fn group_title(&self, group: Group) -> String {
        match group {
            Group::Kind(kind) => kind.group_title().to_owned(),
            Group::Run(i) => self.run_titles.get(i).cloned().unwrap_or_default(),
            Group::DockerPrune => DOCKER_PRUNE_TITLE.to_owned(),
        }
    }

    /// Reacts to one key in the full-screen picker. Any message from the
    /// last key clears first.
    pub fn handle(&mut self, key: Key) -> Action {
        self.message = None;
        if key == Key::CtrlC {
            return Action::Quit;
        }
        if self.typing_filter {
            match key {
                Key::Char(c) => self.filter.push(c),
                Key::Space => self.filter.push(' '),
                Key::Backspace => {
                    self.filter.pop();
                }
                Key::Enter => self.typing_filter = false,
                Key::Esc => self.clear_filter(),
                Key::Up | Key::Down | Key::Left | Key::Right => self.navigate(key),
                Key::ShiftUp | Key::ShiftDown => self.sweep(key),
                Key::CtrlC => {}
            }
            self.clamp_cursor();
            return Action::Continue;
        }
        if self.treemap {
            return self.handle_treemap(key);
        }
        match key {
            Key::Up | Key::Down | Key::Left | Key::Right => self.navigate(key),
            Key::ShiftUp | Key::ShiftDown => self.sweep(key),
            Key::Space => self.toggle_at_cursor(),
            Key::Char('a') => self.set_all(true),
            Key::Char('n') => self.set_all(false),
            Key::Char('/') => self.typing_filter = true,
            Key::Char('t') if self.purpose == Purpose::Trash => self.treemap = true,
            Key::Esc if !self.filter.is_empty() => {
                self.clear_filter();
                self.clamp_cursor();
            }
            Key::Esc | Key::Char('q') => return Action::Quit,
            Key::Enter => return self.enter(),
            Key::Char(_) | Key::Backspace | Key::CtrlC => {}
        }
        Action::Continue
    }

    /// Enter: the confirm step, or a message when nothing is ticked.
    fn enter(&mut self) -> Action {
        if self.ticked_count() > 0 || !self.ticked_docker_items().is_empty() {
            return Action::Confirm;
        }
        self.message = Some(NOTHING_TICKED_MESSAGE.to_owned());
        Action::Continue
    }

    /// A key in the treemap (#38): arrows move between blocks, Space ticks
    /// the cursor's block, Enter confirms as in the list, and `t` or Esc go
    /// back to the list, on the cursor's candidate. Other keys do nothing.
    fn handle_treemap(&mut self, key: Key) -> Action {
        let direction = match key {
            Key::Char('t') | Key::Esc => {
                self.treemap = false;
                self.on_more_block = false;
                return Action::Continue;
            }
            Key::Enter => return self.enter(),
            Key::Space => {
                match self.treemap_cursor(self.treemap_area) {
                    Some(TreemapCursor::Block(_)) => self.toggle_at_cursor(),
                    Some(TreemapCursor::More) => {
                        self.message = Some(MORE_MESSAGE.to_owned());
                    }
                    None => {}
                }
                return Action::Continue;
            }
            Key::Up => Direction::Up,
            Key::Down => Direction::Down,
            Key::Left => Direction::Left,
            Key::Right => Direction::Right,
            Key::Char(_) | Key::Backspace | Key::CtrlC | Key::ShiftUp | Key::ShiftDown => {
                return Action::Continue;
            }
        };
        let (order, tiles) = self.treemap_layout(self.treemap_area);
        let rects: Vec<Rect> = tiles.blocks.iter().chain(&tiles.more).copied().collect();
        let more = tiles.blocks.len();
        let to = match self.cursor_in(&order, &tiles) {
            Some(TreemapCursor::Block(from)) => treemap::nearest(&rects, from, direction),
            Some(TreemapCursor::More) => treemap::nearest(&rects, more, direction),
            // No block has the cursor yet: start at the largest.
            None => (!rects.is_empty()).then_some(0),
        };
        match to {
            None => {}
            Some(b) if b == more => self.on_more_block = true,
            Some(b) => {
                self.on_more_block = false;
                self.point_at(order[b]);
            }
        }
        Action::Continue
    }

    /// A click on entry `at` of [`Picker::visible`]: moves the cursor there
    /// and acts as Space does (a locked row shows its message). With
    /// `shift`, it ticks every unlocked row from the row last clicked (or,
    /// before any click, the cursor) to this entry, in either direction,
    /// passing over headers; it never unticks. Past the list's end, or in
    /// the treemap, nothing happens.
    pub fn click(&mut self, at: usize, shift: bool) {
        self.message = None;
        let visible = self.visible();
        let Some(&entry) = visible.get(at) else {
            return;
        };
        if self.treemap {
            return;
        }
        if shift {
            let from = self
                .anchor
                .and_then(|a| visible.iter().position(|e| *e == Entry::Row(a)))
                .unwrap_or(self.cursor)
                .min(visible.len() - 1);
            for e in &visible[from.min(at)..=from.max(at)] {
                if let Entry::Row(i) = *e {
                    self.tick_row(i);
                }
            }
            self.cursor = at;
            return;
        }
        self.cursor = at;
        if let Entry::Row(i) = entry {
            self.anchor = Some(i);
        }
        self.toggle_at_cursor();
    }

    /// A click on cell (`x`, `y`) of the treemap, in the area
    /// [`Picker::set_treemap_area`] gave: on a candidate's block it moves
    /// the cursor there and acts as Space does (with `shift`, it only
    /// ticks, never unticks); on the `N more` block it moves there and
    /// shows that block's message. Elsewhere, or in the list, nothing
    /// happens.
    pub fn click_treemap(&mut self, x: u16, y: u16, shift: bool) {
        self.message = None;
        if !self.treemap {
            return;
        }
        let (order, tiles) = self.treemap_layout(self.treemap_area);
        let at = Position::new(x, y);
        if let Some(b) = tiles.blocks.iter().position(|r| r.contains(at)) {
            self.on_more_block = false;
            self.point_at(order[b]);
            if shift {
                self.tick_row(order[b]);
            } else {
                self.toggle_at_cursor();
            }
        } else if tiles.more.is_some_and(|r| r.contains(at)) {
            self.on_more_block = true;
            self.message = Some(MORE_MESSAGE.to_owned());
        }
    }

    /// The scroll wheel: moves the list's cursor one entry down (or up).
    /// In the treemap it does nothing.
    pub fn scroll(&mut self, down: bool) {
        self.message = None;
        if !self.treemap {
            self.navigate(if down { Key::Down } else { Key::Up });
        }
    }

    /// Moves the list's cursor to row `i`, opening its group if it is
    /// collapsed.
    fn point_at(&mut self, i: usize) {
        self.collapsed.remove(&self.rows[i].group);
        if let Some(at) = self.visible().iter().position(|e| *e == Entry::Row(i)) {
            self.cursor = at;
        }
    }

    /// Tells the picker the area the treemap's blocks fill, so arrows move
    /// between the blocks drawn there.
    pub fn set_treemap_area(&mut self, area: Rect) {
        self.treemap_area = area;
        if self.treemap_layout(area).1.more.is_none() {
            // The `N more` block is gone at this size.
            self.on_more_block = false;
        }
    }

    /// The treemap's rows, by index in [`Picker::rows`]: the rows the filter
    /// shows, largest first, then by path.
    #[must_use]
    pub fn treemap_order(&self) -> Vec<usize> {
        // Docker items aren't candidates, so they get no block.
        let mut order: Vec<usize> = self
            .filtered()
            .into_iter()
            .filter(|&i| self.rows[i].group != Group::DockerPrune)
            .collect();
        order.sort_by(|&a, &b| {
            let (a, b) = (&self.rows[a].candidate, &self.rows[b].candidate);
            b.reclaimable_size
                .cmp(&a.reclaimable_size)
                .then(a.path.cmp(&b.path))
        });
        order
    }

    /// The treemap over `area`: [`Picker::treemap_order`], and the blocks
    /// laid out for it. Block `k` is row `order[k]`; the `N more` block
    /// holds the rows after the last block.
    #[must_use]
    pub fn treemap_layout(&self, area: Rect) -> (Vec<usize>, Tiles) {
        let order = self.treemap_order();
        let sizes: Vec<u64> = order
            .iter()
            .map(|&i| self.rows[i].candidate.reclaimable_size)
            .collect();
        let tiles = treemap::layout(area, &sizes);
        (order, tiles)
    }

    /// The treemap block the cursor is on, over `area` (also the `N more`
    /// block when the list's cursor is on a row folded into it). `None` when
    /// the list's cursor is on a group header.
    #[must_use]
    pub fn treemap_cursor(&self, area: Rect) -> Option<TreemapCursor> {
        let (order, tiles) = self.treemap_layout(area);
        self.cursor_in(&order, &tiles)
    }

    /// [`Picker::treemap_cursor`] in a layout already made.
    fn cursor_in(&self, order: &[usize], tiles: &Tiles) -> Option<TreemapCursor> {
        let more = tiles.more.map(|_| TreemapCursor::More);
        if self.on_more_block {
            return more;
        }
        let Some(Entry::Row(i)) = self.visible().get(self.cursor).copied() else {
            return None;
        };
        let at = order.iter().position(|&r| r == i)?;
        if at < tiles.blocks.len() {
            Some(TreemapCursor::Block(at))
        } else {
            more
        }
    }

    /// Moves the cursor (Up, Down) or collapses or expands the cursor's
    /// group (Left, Right). Left or Right on a row also moves the cursor to
    /// its group header.
    fn navigate(&mut self, key: Key) {
        match key {
            Key::Up => self.cursor = self.cursor.saturating_sub(1),
            Key::Down => {
                if self.cursor + 1 < self.visible().len() {
                    self.cursor += 1;
                }
            }
            Key::Left | Key::Right => {
                let Some(group) = self.cursor_group() else {
                    return;
                };
                if key == Key::Left {
                    self.collapsed.insert(group);
                } else {
                    self.collapsed.remove(&group);
                }
                if let Some(i) = self
                    .visible()
                    .iter()
                    .position(|e| *e == Entry::Header(group))
                {
                    self.cursor = i;
                }
            }
            _ => {}
        }
    }

    /// Shift and an arrow: ticks the row the cursor leaves, moves one entry
    /// up or down, and ticks the row it lands on, so holding Shift sweeps a
    /// run of rows. It only ticks, never unticks; headers and locked rows
    /// are passed over without a word.
    fn sweep(&mut self, key: Key) {
        self.tick_at_cursor();
        self.navigate(if key == Key::ShiftUp {
            Key::Up
        } else {
            Key::Down
        });
        self.tick_at_cursor();
    }

    /// Ticks the row under the cursor unless it is locked; on a header,
    /// nothing.
    fn tick_at_cursor(&mut self) {
        if let Some(Entry::Row(i)) = self.visible().get(self.cursor).copied() {
            self.tick_row(i);
        }
    }

    /// Ticks row `i` (index in [`Picker::rows`]) unless it is locked.
    fn tick_row(&mut self, i: usize) {
        let row = &self.rows[i];
        if row.lock.is_none() {
            self.set_tick(i, true);
        }
    }

    /// Ticks or unticks row `i`, and with it the Docker items that must go
    /// or stay along with it. Docker keeps a build step for as long as a
    /// step built on it is there, so ticking one ticks every step built on
    /// it, and unticking one unticks every step it builds on. That way the
    /// ticks always show exactly what a prune deletes.
    fn set_tick(&mut self, i: usize, ticked: bool) {
        self.rows[i].ticked = ticked;
        let mut changed = vec![i];
        while let Some(i) = changed.pop() {
            let Some(item) = self.rows[i].docker.clone() else {
                continue;
            };
            for (j, row) in self.rows.iter_mut().enumerate() {
                let linked = row.docker.as_ref().is_some_and(|other| {
                    if ticked {
                        other.builds_on(&item)
                    } else {
                        item.builds_on(other)
                    }
                });
                if linked && row.ticked != ticked {
                    row.ticked = ticked;
                    changed.push(j);
                }
            }
        }
    }

    /// How many Docker items are ticked, on show or not.
    fn docker_ticks(&self) -> usize {
        self.rows
            .iter()
            .filter(|r| r.docker.is_some() && r.ticked)
            .count()
    }

    /// The group of the entry under the cursor.
    fn cursor_group(&self) -> Option<Group> {
        match self.visible().get(self.cursor)? {
            Entry::Header(group) => Some(*group),
            Entry::Row(i) => Some(self.rows[*i].group),
        }
    }

    /// Space: toggles the row under the cursor, or on a group header every
    /// row of the group that the filter shows, except locked rows. The group
    /// ticks them all unless all are ticked already, then unticks them.
    fn toggle_at_cursor(&mut self) {
        match self.visible().get(self.cursor).copied() {
            None => {}
            Some(Entry::Row(i)) => {
                let before = self.docker_ticks();
                if let Err(Refusal::Locked(lock)) = self.toggle(i + 1) {
                    self.message = Some(lock.message.to_owned());
                }
                // One tick is the row itself; the rest came along with it.
                let others = self.docker_ticks().abs_diff(before).saturating_sub(1);
                if others > 0 {
                    let steps = crate::report::plural(others, "step", "steps");
                    self.message = Some(if self.rows[i].ticked {
                        format!("Also ticked {steps} built on it: Docker deletes them together.")
                    } else {
                        format!("Also unticked {steps} it builds on: Docker keeps those too.")
                    });
                }
            }
            Some(Entry::Header(group)) => {
                let shown: Vec<usize> = (0..self.rows.len())
                    .filter(|&i| self.rows[i].group == group && self.matches_filter(i))
                    .collect();
                let members: Vec<usize> = shown
                    .iter()
                    .copied()
                    .filter(|&i| self.rows[i].lock.is_none())
                    .collect();
                if members.is_empty() {
                    self.message = shown
                        .first()
                        .and_then(|&i| self.rows[i].lock)
                        .map(|lock| lock.message.to_owned());
                    return;
                }
                let tick = !members.iter().all(|&i| self.rows[i].ticked);
                for i in members {
                    self.set_tick(i, tick);
                }
            }
        }
    }

    fn clear_filter(&mut self) {
        self.filter.clear();
        self.typing_filter = false;
    }

    /// Keeps the cursor on the list after it shrinks.
    fn clamp_cursor(&mut self) {
        self.cursor = self.cursor.min(self.visible().len().saturating_sub(1));
    }

    /// Whether row `i`'s path contains the filter, in any case.
    fn matches_filter(&self, i: usize) -> bool {
        self.filter.is_empty()
            || self.rows[i]
                .candidate
                .path
                .to_string_lossy()
                .to_lowercase()
                .contains(&self.filter.to_lowercase())
    }

    /// The full-screen picker's list: each group with a row the filter
    /// shows gets a header, followed by those rows unless it is collapsed.
    /// Without a filter, a Docker group with no rows still gets its header,
    /// last (see [`Picker::docker_note`]).
    #[must_use]
    pub fn visible(&self) -> Vec<Entry> {
        let mut entries = Vec::new();
        let mut group = None;
        for i in self.filtered() {
            let this = self.rows[i].group;
            if group != Some(this) {
                group = Some(this);
                entries.push(Entry::Header(this));
            }
            if !self.collapsed.contains(&this) {
                entries.push(Entry::Row(i));
            }
        }
        if self.docker_note.is_some() && self.filter.is_empty() {
            entries.push(Entry::Header(Group::DockerPrune));
        }
        entries
    }

    /// The rows the filter shows, by index in [`Picker::rows`], whether or
    /// not their group is collapsed: what the treemap lays out.
    #[must_use]
    pub fn filtered(&self) -> Vec<usize> {
        (0..self.rows.len())
            .filter(|&i| self.matches_filter(i))
            .collect()
    }

    /// Whether the treemap shows in place of the list.
    #[must_use]
    pub fn is_treemap(&self) -> bool {
        self.treemap
    }

    /// The cursor's index in [`Picker::visible`].
    #[must_use]
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// The message to show until the next key, if any.
    #[must_use]
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// Shows `message` until the next key.
    pub fn set_message(&mut self, message: String) {
        self.message = Some(message);
    }

    /// Takes the row for `path` out of the picker, with its tick, keeping
    /// the cursor on the list. Nothing happens when no row has that path.
    pub fn remove(&mut self, path: &std::path::Path) {
        self.rows.retain(|r| r.candidate.path != path);
        // Row numbers past the removed row shift down.
        self.anchor = None;
        self.clamp_cursor();
    }

    /// The row under the cursor, when the cursor is on a row (not a group
    /// header).
    #[must_use]
    pub fn cursor_row(&self) -> Option<&Row> {
        match self.visible().get(self.cursor)? {
            Entry::Row(i) => self.rows.get(*i),
            Entry::Header(_) => None,
        }
    }

    /// The path filter, empty when there is none.
    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// Whether keys are typing into the filter.
    #[must_use]
    pub fn is_typing_filter(&self) -> bool {
        self.typing_filter
    }

    /// Whether `group` is collapsed.
    #[must_use]
    pub fn is_collapsed(&self, group: impl Into<Group>) -> bool {
        self.collapsed.contains(&group.into())
    }

    /// The totals for `group`'s header.
    #[must_use]
    pub fn group_stats(&self, group: impl Into<Group>) -> GroupStats {
        let group = group.into();
        self.rows
            .iter()
            .filter(|r| r.group == group)
            .fold(GroupStats::default(), |s, r| GroupStats {
                count: s.count + 1,
                ticked: s.ticked + usize::from(r.ticked),
                reclaimable_size: s.reclaimable_size + r.candidate.reclaimable_size,
            })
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
    /// When there is no such row, or the row is locked (in use, say) and
    /// can't be ticked.
    pub fn toggle(&mut self, number: usize) -> Result<(), Refusal> {
        let i = number.checked_sub(1).ok_or(Refusal::NoSuchRow)?;
        let row = self.rows.get(i).ok_or(Refusal::NoSuchRow)?;
        if let Some(lock) = row.lock {
            return Err(Refusal::Locked(lock));
        }
        self.set_tick(i, !row.ticked);
        Ok(())
    }

    /// Ticks every build artifact and tool cache that isn't in use, or
    /// unticks every row. App caches, large files, Xcode's `DerivedData`,
    /// and Docker items keep their ticks: they are ticked only by hand. For `restore`, ticks
    /// every row that can go back.
    pub fn set_all(&mut self, ticked: bool) {
        let restoring = self.purpose == Purpose::Restore;
        for row in &mut self.rows {
            if ticked && !restoring && !row.candidate.ticked_by_all() {
                continue;
            }
            row.ticked = ticked && row.lock.is_none();
        }
    }

    /// The ticked candidates, in display order. Docker items aren't
    /// candidates (see [`Picker::ticked_docker_items`]).
    #[must_use]
    pub fn ticked(&self) -> Vec<Candidate> {
        self.ticked_candidate_rows()
            .map(|r| r.candidate.clone())
            .collect()
    }

    /// How many candidates are ticked (not counting Docker items).
    #[must_use]
    pub fn ticked_count(&self) -> usize {
        self.ticked_candidate_rows().count()
    }

    /// Sum of the reclaimable sizes of the ticked candidates (not counting
    /// Docker items).
    #[must_use]
    pub fn ticked_reclaimable_size(&self) -> u64 {
        self.ticked_candidate_rows()
            .map(|r| r.candidate.reclaimable_size)
            .sum()
    }

    /// The ticked rows that are candidates: all but the Docker items.
    fn ticked_candidate_rows(&self) -> impl Iterator<Item = &Row> {
        self.rows
            .iter()
            .filter(|r| r.ticked && r.group != Group::DockerPrune)
    }
}

/// Why a row couldn't be ticked or unticked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// There is no row with that number.
    NoSuchRow,
    /// The row can't be ticked, for this reason (in use, say).
    Locked(Lock),
}

/// Sorts rows by group, then largest first, then by path.
fn sort_rows(rows: &mut [Row]) {
    rows.sort_by(|a, b| {
        a.group
            .cmp(&b.group)
            .then(
                b.candidate
                    .reclaimable_size
                    .cmp(&a.candidate.reclaimable_size),
            )
            .then(a.candidate.path.cmp(&b.candidate.path))
    });
}

/// A run's header title from its RFC 3339 time: "Trashed 2026-12-17 14:03
/// UTC". A time it can't read is shown as it is.
fn run_title(time: &str) -> String {
    match (time.get(..10), time.get(11..16)) {
        (Some(day), Some(clock)) if time.get(10..11) == Some("T") => {
            format!("Trashed {day} {clock} UTC")
        }
        _ => format!("Trashed {time}"),
    }
}

#[cfg(test)]
mod tests {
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
            never_pre_ticked: None,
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

    fn paths(candidates: &[Candidate]) -> Vec<&str> {
        candidates
            .iter()
            .map(|c| c.path.to_str().unwrap())
            .collect()
    }

    #[test]
    fn paths_under_home_show_as_a_tilde() {
        let picker = sample();
        assert_eq!(picker.show_path(Path::new("/old/target")), "/old/target");
        let picker = picker.with_home(PathBuf::from("/old"));
        assert_eq!(picker.show_path(Path::new("/old/target")), "~/target");
        assert_eq!(picker.show_path(Path::new("/b/target")), "/b/target");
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
    fn in_use_rows_are_never_ticked() {
        let mut picker = with_tool_caches();
        assert_eq!(picker.toggle(2), Err(Refusal::Locked(IN_USE)));
        picker.set_all(true);
        assert_eq!(paths(&picker.ticked()), vec!["/old/target", "/uv"]);
        let pre: Vec<bool> = picker.rows().iter().map(|r| r.pre_tickable).collect();
        assert_eq!(pre, vec![true, false, true], "the plan's offer is kept");
    }

    #[test]
    fn tick_all_skips_a_cache_that_is_never_pre_ticked() {
        let derived = Candidate {
            clutter_kind: ClutterKind::ToolCache,
            owners: vec!["Xcode".to_owned()],
            never_pre_ticked: Some("Never pre-ticked: slow rebuild."),
            ..candidate("/DerivedData", 4_000)
        };
        let mut picker = Picker::new(TrashPlan {
            to_trash: vec![candidate("/old/target", 5_000)],
            left_out: vec![derived],
        });
        picker.set_all(true);
        assert_eq!(paths(&picker.ticked()), vec!["/old/target"]);
        assert_eq!(picker.toggle(2), Ok(()), "ticked by hand");
        assert_eq!(paths(&picker.ticked()), vec!["/old/target", "/DerivedData"]);
    }

    // The restore picker (#30).

    fn trashed(path: &str, size: u64, time: &str, state: Restorability) -> Restorable {
        Restorable {
            entry: crate::history::HistoryEntry {
                path: path.into(),
                clutter_kind: ClutterKind::BuildArtifact,
                reclaimable_size: size,
                time: time.to_owned(),
                trashed_to: None,
            },
            state,
        }
    }

    const NEW: &str = "2026-12-17T14:03:22Z";
    const OLD: &str = "2026-12-01T09:00:00Z";

    /// The last run trashed `/new/b/node_modules` (can go back) and
    /// `/new/c/target` (path taken); an older one `/old/a/target` (can go
    /// back) and `/old/d/.venv` (not in the Trash).
    fn restore_sample() -> Picker {
        Picker::for_restore(vec![
            trashed("/old/a/target", 4_000, OLD, Restorability::Ready),
            trashed("/old/d/.venv", 1_000, OLD, Restorability::NotInTrash),
            trashed("/new/b/node_modules", 9_000, NEW, Restorability::Ready),
            trashed("/new/c/target", 2_000, NEW, Restorability::PathTaken),
        ])
    }

    #[test]
    fn restore_groups_by_run_newest_first_with_the_last_run_ticked() {
        let picker = restore_sample();
        assert_eq!(picker.purpose(), Purpose::Restore);
        assert_eq!(
            shown(&picker),
            vec![
                "# Trashed 2026-12-17 14:03 UTC",
                "/new/b/node_modules",
                "/new/c/target",
                "# Trashed 2026-12-01 09:00 UTC",
                "/old/a/target",
                "/old/d/.venv",
            ]
        );
        assert_eq!(paths(&picker.ticked()), vec!["/new/b/node_modules"]);
        let pre: Vec<bool> = picker.rows().iter().map(|r| r.pre_tickable).collect();
        assert_eq!(pre, vec![true, true, false, false]);
    }

    #[test]
    fn restore_rows_that_cant_go_back_cant_be_ticked() {
        let mut picker = restore_sample();
        picker.handle(Key::Down);
        picker.handle(Key::Down);
        picker.handle(Key::Space);
        assert_eq!(picker.message(), Some(PATH_TAKEN.message));
        assert_eq!(picker.toggle(4), Err(Refusal::Locked(NOT_IN_TRASH)));
        // Space on the older run's header ticks only the row that can go back.
        picker.handle(Key::Down);
        picker.handle(Key::Space);
        assert_eq!(
            paths(&picker.ticked()),
            vec!["/new/b/node_modules", "/old/a/target"]
        );
        // a ticks every row that can go back, whatever its clutter kind.
        picker.set_all(false);
        picker.set_all(true);
        assert_eq!(
            paths(&picker.ticked()),
            vec!["/new/b/node_modules", "/old/a/target"]
        );
    }

    #[test]
    fn a_run_time_that_cant_be_read_is_shown_as_it_is() {
        assert_eq!(run_title(NEW), "Trashed 2026-12-17 14:03 UTC");
        assert_eq!(run_title("t1"), "Trashed t1");
    }

    // The full-screen picker's keys (#17).

    /// Three build artifacts (`/new/node_modules` 7 kB unticked,
    /// `/old/target` 5 kB and `/b/target` 2 kB ticked), two tool caches
    /// (`/cargo/registry` 9 kB in use, `/uv` 3 kB ticked) and one app cache
    /// (`/app/Cache` 1 kB unticked). Visible: header, 3 rows, header, 2 rows,
    /// header, 1 row.
    fn mixed() -> Picker {
        let of = |kind, path: &str, size, in_use| Candidate {
            clutter_kind: kind,
            in_use,
            ..candidate(path, size)
        };
        Picker::new(TrashPlan {
            to_trash: vec![
                candidate("/old/target", 5_000),
                candidate("/b/target", 2_000),
                of(ClutterKind::ToolCache, "/uv", 3_000, false),
            ],
            left_out: vec![
                candidate("/new/node_modules", 7_000),
                of(ClutterKind::ToolCache, "/cargo/registry", 9_000, true),
                of(ClutterKind::AppCache, "/app/Cache", 1_000, false),
            ],
        })
    }

    fn press(picker: &mut Picker, keys: &[Key]) -> Action {
        let mut last = Action::Continue;
        for &key in keys {
            last = picker.handle(key);
        }
        last
    }

    /// The visible list as text: `#` and the group for a header, the path
    /// for a row.
    fn shown(picker: &Picker) -> Vec<String> {
        picker
            .visible()
            .iter()
            .map(|e| match e {
                Entry::Header(group) => format!("# {}", picker.group_title(*group)),
                Entry::Row(i) => picker.rows()[*i].candidate.path.display().to_string(),
            })
            .collect()
    }

    /// What's under the cursor, as [`shown`] writes it.
    fn at_cursor(picker: &Picker) -> String {
        shown(picker)[picker.cursor()].clone()
    }

    fn ticked_paths(picker: &Picker) -> Vec<String> {
        picker
            .ticked()
            .iter()
            .map(|c| c.path.display().to_string())
            .collect()
    }

    #[test]
    fn visible_is_open_groups_largest_first() {
        let picker = mixed();
        assert_eq!(
            shown(&picker),
            vec![
                "# Build artifacts",
                "/new/node_modules",
                "/old/target",
                "/b/target",
                "# Tool caches",
                "/cargo/registry",
                "/uv",
                "# App caches, clearing one may log you out of its app",
                "/app/Cache",
            ]
        );
        assert_eq!(picker.cursor(), 0);
        assert_eq!(picker.message(), None);
        assert_eq!(
            picker.group_stats(ClutterKind::BuildArtifact),
            GroupStats {
                count: 3,
                ticked: 2,
                reclaimable_size: 14_000
            }
        );
        assert_eq!(
            picker.group_stats(ClutterKind::LargeFile),
            GroupStats::default()
        );
    }

    #[test]
    fn up_and_down_move_over_headers_and_rows_and_stop_at_the_ends() {
        let mut picker = mixed();
        picker.handle(Key::Up);
        assert_eq!(picker.cursor(), 0);
        picker.handle(Key::Down);
        assert_eq!(at_cursor(&picker), "/new/node_modules");
        press(&mut picker, &[Key::Down; 3]);
        assert_eq!(at_cursor(&picker), "# Tool caches");
        press(&mut picker, &[Key::Down; 20]);
        assert_eq!(at_cursor(&picker), "/app/Cache");
        picker.handle(Key::Up);
        assert_eq!(
            at_cursor(&picker),
            "# App caches, clearing one may log you out of its app"
        );
    }

    #[test]
    fn left_collapses_and_right_expands_the_cursors_group() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Down, Key::Down, Key::Left]);
        assert!(picker.is_collapsed(ClutterKind::BuildArtifact));
        assert_eq!(
            at_cursor(&picker),
            "# Build artifacts",
            "a row's Left goes to its header"
        );
        assert_eq!(
            shown(&picker)[..3],
            ["# Build artifacts", "# Tool caches", "/cargo/registry"]
        );
        picker.handle(Key::Right);
        assert!(!picker.is_collapsed(ClutterKind::BuildArtifact));
        assert_eq!(shown(&picker).len(), 9);
        // Right on a row also goes to its header.
        press(&mut picker, &[Key::Down; 5]);
        assert_eq!(at_cursor(&picker), "/cargo/registry");
        picker.handle(Key::Right);
        assert_eq!(at_cursor(&picker), "# Tool caches");
    }

    #[test]
    fn space_toggles_the_row_under_the_cursor() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Down, Key::Space]);
        assert_eq!(
            ticked_paths(&picker),
            ["/new/node_modules", "/old/target", "/b/target", "/uv"]
        );
        picker.handle(Key::Space);
        assert_eq!(ticked_paths(&picker), ["/old/target", "/b/target", "/uv"]);
    }

    #[test]
    fn shift_down_ticks_the_row_it_leaves_and_the_row_it_lands_on() {
        let mut picker = mixed();
        picker.set_all(false);
        press(&mut picker, &[Key::Down, Key::ShiftDown]);
        assert_eq!(at_cursor(&picker), "/old/target");
        assert_eq!(ticked_paths(&picker), ["/new/node_modules", "/old/target"]);
        picker.handle(Key::ShiftDown);
        assert_eq!(
            ticked_paths(&picker),
            ["/new/node_modules", "/old/target", "/b/target"]
        );
    }

    #[test]
    fn shift_arrows_only_tick_never_untick() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Down, Key::Down]);
        assert_eq!(at_cursor(&picker), "/old/target");
        press(&mut picker, &[Key::ShiftUp, Key::ShiftDown, Key::ShiftDown]);
        assert_eq!(
            ticked_paths(&picker),
            ["/new/node_modules", "/old/target", "/b/target", "/uv"],
            "ticked rows stay ticked"
        );
    }

    #[test]
    fn shift_arrows_pass_over_headers_and_in_use_rows_without_ticking() {
        let mut picker = mixed();
        picker.set_all(false);
        press(&mut picker, &[Key::Down; 3]);
        assert_eq!(at_cursor(&picker), "/b/target");
        press(&mut picker, &[Key::ShiftDown, Key::ShiftDown]);
        assert_eq!(at_cursor(&picker), "/cargo/registry");
        assert_eq!(ticked_paths(&picker), ["/b/target"]);
        assert_eq!(picker.group_stats(ClutterKind::ToolCache).ticked, 0);
        assert_eq!(picker.message(), None, "no in-use message while sweeping");
        picker.handle(Key::ShiftDown);
        assert_eq!(ticked_paths(&picker), ["/b/target", "/uv"]);
    }

    #[test]
    fn shift_up_ticks_going_up_and_stops_at_the_top() {
        let mut picker = mixed();
        picker.set_all(false);
        press(&mut picker, &[Key::Down; 3]);
        press(&mut picker, &[Key::ShiftUp; 5]);
        assert_eq!(picker.cursor(), 0);
        assert_eq!(
            ticked_paths(&picker),
            ["/new/node_modules", "/old/target", "/b/target"]
        );
    }

    #[test]
    fn space_on_an_in_use_row_refuses_with_a_message() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Down; 5]);
        assert_eq!(at_cursor(&picker), "/cargo/registry");
        picker.handle(Key::Space);
        assert_eq!(picker.message(), Some(IN_USE_MESSAGE));
        assert!(!ticked_paths(&picker).contains(&"/cargo/registry".to_owned()));
        picker.handle(Key::Down);
        assert_eq!(picker.message(), None, "the message clears on the next key");
    }

    #[test]
    fn space_on_a_header_toggles_the_group_except_in_use_rows() {
        let mut picker = mixed();
        picker.handle(Key::Space);
        assert_eq!(picker.group_stats(ClutterKind::BuildArtifact).ticked, 3);
        picker.handle(Key::Space);
        assert_eq!(picker.group_stats(ClutterKind::BuildArtifact).ticked, 0);
        // Tool caches: /uv is ticked, /cargo/registry in use; all free rows
        // are ticked, so Space unticks them, and the in-use one never ticks.
        press(&mut picker, &[Key::Down; 4]);
        assert_eq!(at_cursor(&picker), "# Tool caches");
        picker.handle(Key::Space);
        assert_eq!(picker.group_stats(ClutterKind::ToolCache).ticked, 0);
        picker.handle(Key::Space);
        assert_eq!(ticked_paths(&picker), ["/uv"]);
    }

    #[test]
    fn a_ticks_build_artifacts_and_tool_caches_and_n_unticks_everything() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Down; 8]);
        picker.handle(Key::Space);
        assert_eq!(at_cursor(&picker), "/app/Cache");
        picker.handle(Key::Char('a'));
        assert_eq!(
            ticked_paths(&picker),
            [
                "/new/node_modules",
                "/old/target",
                "/b/target",
                "/uv",
                "/app/Cache"
            ],
            "a leaves an app cache's tick alone"
        );
        picker.handle(Key::Char('n'));
        assert_eq!(picker.ticked_count(), 0);
    }

    #[test]
    fn slash_filters_on_path_and_keeps_hidden_ticks() {
        let mut picker = mixed();
        press(
            &mut picker,
            &[Key::Char('/'), Key::Char('T'), Key::Char('a')],
        );
        assert!(picker.is_typing_filter());
        assert_eq!(picker.filter(), "Ta");
        // "ta" matches /old/target and /b/target, in any case.
        assert_eq!(
            shown(&picker),
            ["# Build artifacts", "/old/target", "/b/target"]
        );
        press(
            &mut picker,
            &[
                Key::Backspace,
                Key::Backspace,
                Key::Char('u'),
                Key::Char('v'),
            ],
        );
        assert_eq!(shown(&picker), ["# Tool caches", "/uv"]);
        // Typing keys are text, not commands.
        press(
            &mut picker,
            &[
                Key::Char('q'),
                Key::Char('n'),
                Key::Backspace,
                Key::Backspace,
            ],
        );
        assert_eq!(picker.ticked_count(), 3);
        picker.handle(Key::Enter);
        assert!(!picker.is_typing_filter());
        assert_eq!(picker.filter(), "uv");
        press(&mut picker, &[Key::Down, Key::Space]);
        assert_eq!(
            ticked_paths(&picker),
            ["/old/target", "/b/target"],
            "hidden rows keep their ticks"
        );
    }

    #[test]
    fn a_header_toggles_only_rows_the_filter_shows() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Char('/'), Key::Char('d'), Key::Enter]);
        assert_eq!(
            shown(&picker),
            ["# Build artifacts", "/new/node_modules", "/old/target"]
        );
        picker.handle(Key::Space);
        assert_eq!(
            ticked_paths(&picker),
            ["/new/node_modules", "/old/target", "/b/target", "/uv"]
        );
        picker.handle(Key::Space);
        assert_eq!(ticked_paths(&picker), ["/b/target", "/uv"]);
    }

    #[test]
    fn esc_clears_an_active_filter_before_it_quits() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Char('/'), Key::Char('u')]);
        assert_eq!(picker.handle(Key::Esc), Action::Continue, "while typing");
        assert_eq!((picker.filter(), picker.is_typing_filter()), ("", false));
        press(&mut picker, &[Key::Char('/'), Key::Char('u'), Key::Enter]);
        assert_eq!(picker.handle(Key::Esc), Action::Continue, "after typing");
        assert_eq!(picker.filter(), "");
        assert_eq!(shown(&picker).len(), 9);
        assert_eq!(picker.handle(Key::Esc), Action::Quit);
    }

    #[test]
    fn q_esc_and_ctrl_c_quit() {
        for key in [Key::Char('q'), Key::Esc, Key::CtrlC] {
            assert_eq!(mixed().handle(key), Action::Quit, "{key:?}");
        }
        let mut typing = mixed();
        typing.handle(Key::Char('/'));
        assert_eq!(
            typing.handle(Key::CtrlC),
            Action::Quit,
            "Ctrl-C even while typing"
        );
    }

    #[test]
    fn enter_confirms_only_with_something_ticked() {
        assert_eq!(mixed().handle(Key::Enter), Action::Confirm);
        let mut picker = mixed();
        picker.handle(Key::Char('n'));
        assert_eq!(picker.handle(Key::Enter), Action::Continue);
        assert_eq!(picker.message(), Some(NOTHING_TICKED_MESSAGE));
        picker.handle(Key::Up);
        assert_eq!(picker.message(), None);
    }

    // The treemap (#35).

    #[test]
    fn t_toggles_the_treemap_and_keeps_cursor_and_ticks() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Down, Key::Down, Key::Space]);
        let (cursor, ticked) = (picker.cursor(), ticked_paths(&picker));
        assert!(!picker.is_treemap());
        assert_eq!(picker.handle(Key::Char('t')), Action::Continue);
        assert!(picker.is_treemap());
        assert_eq!(picker.handle(Key::Char('t')), Action::Continue);
        assert!(!picker.is_treemap());
        assert_eq!((picker.cursor(), ticked_paths(&picker)), (cursor, ticked));
    }

    #[test]
    fn esc_leaves_the_treemap_and_other_keys_do_nothing_there() {
        let mut picker = mixed();
        press(
            &mut picker,
            &[Key::Down, Key::Char('/'), Key::Char('t'), Key::Enter],
        );
        let (cursor, ticked) = (picker.cursor(), ticked_paths(&picker));
        picker.handle(Key::Char('t'));
        for key in [
            Key::Backspace,
            Key::Char('a'),
            Key::Char('n'),
            Key::Char('q'),
            Key::Char('/'),
        ] {
            assert_eq!(picker.handle(key), Action::Continue, "{key:?}");
            assert!(picker.is_treemap(), "{key:?}");
        }
        assert_eq!((picker.cursor(), ticked_paths(&picker)), (cursor, ticked));
        assert!(!picker.is_typing_filter());
        assert_eq!(picker.handle(Key::Esc), Action::Continue);
        assert!(!picker.is_treemap());
        assert_eq!(
            picker.filter(),
            "t",
            "Esc leaves the treemap, not the filter"
        );
        assert_eq!(picker.handle(Key::Char('t')), Action::Continue);
        assert_eq!(
            picker.handle(Key::CtrlC),
            Action::Quit,
            "Ctrl-C still quits"
        );
    }

    #[test]
    fn t_is_filter_text_while_typing_and_does_nothing_in_restore() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Char('/'), Key::Char('t')]);
        assert!(!picker.is_treemap());
        assert_eq!(picker.filter(), "t");
        let mut restore = restore_sample();
        restore.handle(Key::Char('t'));
        assert!(!restore.is_treemap());
    }

    #[test]
    fn filtered_is_the_rows_the_filter_shows_even_in_a_folded_group() {
        let mut picker = mixed();
        assert_eq!(picker.filtered().len(), 6);
        press(
            &mut picker,
            &[
                Key::Left,
                Key::Char('/'),
                Key::Char('t'),
                Key::Char('a'),
                Key::Enter,
            ],
        );
        let paths: Vec<_> = picker
            .filtered()
            .into_iter()
            .map(|i| picker.rows()[i].candidate.path.display().to_string())
            .collect();
        assert_eq!(paths, ["/old/target", "/b/target"]);
    }

    #[test]
    fn the_cursor_stays_on_the_list_when_it_shrinks() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Down; 8]);
        press(&mut picker, &[Key::Char('/'), Key::Char('d')]);
        assert_eq!(picker.cursor(), 2);
        press(&mut picker, &[Key::Char('z'); 1]);
        assert_eq!((shown(&picker).len(), picker.cursor()), (0, 0));
        // An empty list ignores movement and Space.
        press(&mut picker, &[Key::Enter, Key::Down, Key::Space, Key::Left]);
        assert_eq!(picker.cursor(), 0);
        assert_eq!(picker.ticked_count(), 3);
    }

    // Moving and ticking in the treemap (#38).

    /// The treemap's area in these tests.
    const MAP: Rect = Rect::new(0, 0, 40, 10);

    /// [`mixed`] in the treemap, laid out over 40x10 cells as: cargo's
    /// registry (0) and `node_modules` (1) side by side at the left, then
    /// `/old/target` (2) at the top right over `/uv` (3), `/b/target` (4)
    /// and `/app/Cache` (5).
    fn in_treemap() -> Picker {
        let mut picker = mixed();
        picker.set_treemap_area(MAP);
        picker.handle(Key::Char('t'));
        picker
    }

    #[test]
    fn arrows_move_the_cursor_through_the_blocks() {
        let mut picker = in_treemap();
        assert_eq!(picker.treemap_cursor(MAP), None);
        picker.handle(Key::Right);
        assert_eq!(
            at_cursor(&picker),
            "/cargo/registry",
            "starts at the largest"
        );
        let mut went = Vec::new();
        for key in [
            Key::Right,
            Key::Right,
            Key::Right,
            Key::Up,
            Key::Down,
            Key::Down,
            Key::Left,
        ] {
            picker.handle(key);
            went.push(at_cursor(&picker));
        }
        // From `node_modules`, `/uv`'s center is closer than
        // `/old/target`'s.
        assert_eq!(
            went,
            [
                "/new/node_modules",
                "/uv",
                "/b/target",
                "/old/target",
                "/b/target",
                "/app/Cache",
                "/uv"
            ]
        );
        assert!(picker.is_treemap());
    }

    #[test]
    fn no_block_that_way_keeps_the_cursor() {
        let mut picker = in_treemap();
        press(&mut picker, &[Key::Right, Key::Left]);
        assert_eq!(at_cursor(&picker), "/cargo/registry");
        press(
            &mut picker,
            &[Key::Right, Key::Right, Key::Right, Key::Down],
        );
        assert_eq!(at_cursor(&picker), "/app/Cache");
        for key in [Key::Right, Key::Down] {
            picker.handle(key);
            assert_eq!(at_cursor(&picker), "/app/Cache", "{key:?}");
        }
    }

    #[test]
    fn space_ticks_the_cursors_block_but_not_an_in_use_one() {
        let mut picker = in_treemap();
        picker.handle(Key::Space);
        assert_eq!(picker.ticked_count(), 3, "no block has the cursor yet");
        picker.handle(Key::Right);
        picker.handle(Key::Space);
        assert_eq!(picker.message(), Some(IN_USE_MESSAGE));
        assert!(!ticked_paths(&picker).contains(&"/cargo/registry".to_owned()));
        press(&mut picker, &[Key::Right, Key::Space]);
        assert!(ticked_paths(&picker).contains(&"/new/node_modules".to_owned()));
        press(&mut picker, &[Key::Space]);
        assert!(!ticked_paths(&picker).contains(&"/new/node_modules".to_owned()));
        assert!(picker.is_treemap());
    }

    #[test]
    fn enter_in_the_treemap_confirms_as_in_the_list() {
        let mut picker = in_treemap();
        assert_eq!(picker.handle(Key::Enter), Action::Confirm);
        picker.set_all(false);
        assert_eq!(picker.handle(Key::Enter), Action::Continue);
        assert_eq!(picker.message(), Some(NOTHING_TICKED_MESSAGE));
    }

    #[test]
    fn going_back_lands_on_the_cursors_candidate_in_the_list() {
        let mut picker = in_treemap();
        press(&mut picker, &[Key::Right; 4]);
        assert_eq!(at_cursor(&picker), "/b/target");
        picker.handle(Key::Esc);
        assert!(!picker.is_treemap());
        assert_eq!(at_cursor(&picker), "/b/target");
        // A block in a collapsed group opens the group, so the list can
        // show it.
        let mut picker = mixed();
        picker.set_treemap_area(MAP);
        press(&mut picker, &[Key::Down; 4]);
        picker.handle(Key::Left);
        assert!(picker.is_collapsed(ClutterKind::ToolCache));
        press(&mut picker, &[Key::Char('t'), Key::Up, Key::Char('t')]);
        assert!(!picker.is_collapsed(ClutterKind::ToolCache));
        assert_eq!(at_cursor(&picker), "/cargo/registry");
    }

    #[test]
    fn the_more_block_takes_the_cursor_but_not_a_tick() {
        let mut picker = Picker::new(TrashPlan {
            to_trash: vec![
                candidate("/big", 1_000_000),
                candidate("/tiny/1", 1),
                candidate("/tiny/2", 1),
            ],
            left_out: Vec::new(),
        });
        let area = Rect::new(0, 0, 20, 4);
        picker.set_treemap_area(area);
        let (_, tiles) = picker.treemap_layout(area);
        assert_eq!(tiles.blocks.len(), 1);
        let more = tiles.more.expect("the tiny ones share a block");
        assert!(more.x > 0, "the more block is right of /big: {tiles:?}");
        press(&mut picker, &[Key::Down, Key::Char('t'), Key::Right]);
        assert_eq!(picker.treemap_cursor(area), Some(TreemapCursor::More));
        assert_eq!(at_cursor(&picker), "/big", "the list cursor stays");
        let ticked = picker.ticked_count();
        picker.handle(Key::Space);
        assert_eq!(picker.message(), Some(MORE_MESSAGE));
        assert_eq!(picker.ticked_count(), ticked);
        assert_eq!(picker.handle(Key::Enter), Action::Confirm);
        picker.handle(Key::Left);
        assert_eq!(picker.treemap_cursor(area), Some(TreemapCursor::Block(0)));
        press(&mut picker, &[Key::Right, Key::Esc]);
        assert_eq!(at_cursor(&picker), "/big");
        picker.handle(Key::Char('t'));
        assert_eq!(
            picker.treemap_cursor(area),
            Some(TreemapCursor::Block(0)),
            "back in the treemap, the cursor is off the more block"
        );
        // A size without the more block drops the cursor off it, so it
        // doesn't come back there when the size does.
        press(&mut picker, &[Key::Right]);
        assert_eq!(picker.treemap_cursor(area), Some(TreemapCursor::More));
        picker.set_treemap_area(Rect::default());
        picker.set_treemap_area(area);
        assert_eq!(picker.treemap_cursor(area), Some(TreemapCursor::Block(0)));
    }

    // The mouse (#44).

    #[test]
    fn a_click_moves_the_cursor_and_toggles_the_row() {
        let mut picker = mixed();
        picker.click(1, false);
        assert_eq!(at_cursor(&picker), "/new/node_modules");
        assert!(ticked_paths(&picker).contains(&"/new/node_modules".to_owned()));
        picker.click(1, false);
        assert!(!ticked_paths(&picker).contains(&"/new/node_modules".to_owned()));
        picker.click(5, false);
        assert_eq!(at_cursor(&picker), "/cargo/registry");
        assert_eq!(picker.message(), Some(IN_USE_MESSAGE));
        assert!(!ticked_paths(&picker).contains(&"/cargo/registry".to_owned()));
        picker.click(6, false);
        assert_eq!(picker.message(), None, "the next click clears it");
    }

    #[test]
    fn a_click_on_a_header_toggles_the_group_as_space_does() {
        let mut clicked = mixed();
        let mut spaced = mixed();
        for _ in 0..2 {
            clicked.click(4, false);
            press(&mut spaced, &[Key::Down; 4]);
            spaced.handle(Key::Space);
            press(&mut spaced, &[Key::Up; 4]);
            assert_eq!(ticked_paths(&clicked), ticked_paths(&spaced));
        }
        clicked.click(0, false);
        assert_eq!(at_cursor(&clicked), "# Build artifacts");
        assert_eq!(clicked.group_stats(ClutterKind::BuildArtifact).ticked, 3);
    }

    #[test]
    fn shift_click_ticks_the_run_from_the_last_clicked_row_in_either_direction() {
        let mut picker = mixed();
        picker.set_all(false);
        picker.click(1, false);
        picker.click(6, true);
        assert_eq!(at_cursor(&picker), "/uv");
        assert_eq!(
            ticked_paths(&picker),
            ["/new/node_modules", "/old/target", "/b/target", "/uv"],
            "headers and the in-use row are passed over"
        );
        assert_eq!(picker.message(), None);
        // Untick two rows, then Shift-click back up: it only ticks.
        picker.click(3, false);
        picker.click(2, false);
        assert_eq!(ticked_paths(&picker), ["/new/node_modules", "/uv"]);
        picker.click(8, true);
        assert_eq!(
            ticked_paths(&picker),
            [
                "/new/node_modules",
                "/old/target",
                "/b/target",
                "/uv",
                "/app/Cache"
            ],
            "from /old/target, the row last clicked, down: rows ticked again"
        );
        picker.set_all(false);
        picker.click(6, false);
        picker.click(1, true);
        assert_eq!(
            ticked_paths(&picker),
            ["/new/node_modules", "/old/target", "/b/target", "/uv"]
        );
    }

    #[test]
    fn shift_click_before_any_click_starts_at_the_cursor() {
        let mut picker = mixed();
        picker.set_all(false);
        press(&mut picker, &[Key::Down; 3]);
        picker.click(1, true);
        assert_eq!(
            ticked_paths(&picker),
            ["/new/node_modules", "/old/target", "/b/target"]
        );
        assert_eq!(picker.cursor(), 1);
    }

    #[test]
    fn clicks_land_on_the_entry_shown_when_folded_or_filtered() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Down, Key::Left]);
        assert!(picker.is_collapsed(ClutterKind::BuildArtifact));
        picker.click(3, false);
        assert_eq!(at_cursor(&picker), "/uv");
        assert!(!ticked_paths(&picker).contains(&"/uv".to_owned()));
        let mut picker = mixed();
        press(&mut picker, &[Key::Char('/')]);
        press(
            &mut picker,
            &"target".chars().map(Key::Char).collect::<Vec<_>>(),
        );
        press(&mut picker, &[Key::Enter]);
        picker.click(2, false);
        assert_eq!(at_cursor(&picker), "/b/target");
        assert_eq!(ticked_paths(&picker), ["/old/target", "/uv"]);
    }

    #[test]
    fn a_click_past_the_end_does_nothing() {
        let mut picker = mixed();
        press(&mut picker, &[Key::Down]);
        picker.click(9, false);
        picker.click(40, true);
        assert_eq!(picker.cursor(), 1);
        assert_eq!(picker.ticked_count(), 3);
    }

    #[test]
    fn the_wheel_moves_the_cursor_in_the_list_only() {
        let mut picker = mixed();
        picker.scroll(true);
        picker.scroll(true);
        assert_eq!(at_cursor(&picker), "/old/target");
        picker.scroll(false);
        assert_eq!(at_cursor(&picker), "/new/node_modules");
        let mut picker = in_treemap();
        picker.handle(Key::Right);
        picker.scroll(true);
        assert_eq!(at_cursor(&picker), "/cargo/registry");
    }

    /// The middle cell of block `b` in [`in_treemap`]'s layout.
    fn block_center(picker: &Picker, b: usize) -> (u16, u16) {
        let rect = picker.treemap_layout(MAP).1.blocks[b];
        (rect.x + rect.width / 2, rect.y + rect.height / 2)
    }

    #[test]
    fn a_click_on_a_block_moves_there_and_toggles_it() {
        let mut picker = in_treemap();
        let (x, y) = block_center(&picker, 1);
        picker.click_treemap(x, y, false);
        assert_eq!(at_cursor(&picker), "/new/node_modules");
        assert!(ticked_paths(&picker).contains(&"/new/node_modules".to_owned()));
        assert!(picker.is_treemap());
        let (x, y) = block_center(&picker, 0);
        picker.click_treemap(x, y, false);
        assert_eq!(at_cursor(&picker), "/cargo/registry");
        assert_eq!(picker.message(), Some(IN_USE_MESSAGE));
        // Off every block (the area's far corner is a block's blank edge
        // only when it is inside one): outside the area, nothing.
        let ticked = picker.ticked_count();
        picker.click_treemap(MAP.width + 5, MAP.height + 5, false);
        assert_eq!(picker.ticked_count(), ticked);
        assert_eq!(at_cursor(&picker), "/cargo/registry");
    }

    #[test]
    fn a_click_on_the_more_block_shows_its_message() {
        let mut picker = Picker::new(TrashPlan {
            to_trash: vec![
                candidate("/big", 1_000_000),
                candidate("/tiny/1", 1),
                candidate("/tiny/2", 1),
            ],
            left_out: Vec::new(),
        });
        let area = Rect::new(0, 0, 20, 4);
        picker.set_treemap_area(area);
        picker.handle(Key::Char('t'));
        let more = picker.treemap_layout(area).1.more.expect("a more block");
        let ticked = picker.ticked_count();
        picker.click_treemap(more.x, more.y, false);
        assert_eq!(picker.message(), Some(MORE_MESSAGE));
        assert_eq!(picker.treemap_cursor(area), Some(TreemapCursor::More));
        assert_eq!(picker.ticked_count(), ticked);
    }

    #[test]
    fn shift_click_on_a_block_only_ticks() {
        let mut picker = in_treemap();
        let (x, y) = block_center(&picker, 2);
        assert!(ticked_paths(&picker).contains(&"/old/target".to_owned()));
        picker.click_treemap(x, y, true);
        assert_eq!(at_cursor(&picker), "/old/target");
        assert!(ticked_paths(&picker).contains(&"/old/target".to_owned()));
        let (x, y) = block_center(&picker, 1);
        picker.click_treemap(x, y, true);
        assert!(ticked_paths(&picker).contains(&"/new/node_modules".to_owned()));
        let (x, y) = block_center(&picker, 0);
        picker.click_treemap(x, y, true);
        assert!(!ticked_paths(&picker).contains(&"/cargo/registry".to_owned()));
        assert_eq!(picker.message(), None, "no in-use message, as Shift+arrows");
    }

    #[test]
    fn list_and_treemap_clicks_do_nothing_in_the_other_view() {
        let mut picker = in_treemap();
        picker.click(1, false);
        assert_eq!(picker.ticked_count(), 3);
        let mut picker = mixed();
        picker.set_treemap_area(MAP);
        let (x, y) = block_center(&picker, 1);
        picker.click_treemap(x, y, false);
        assert_eq!(picker.ticked_count(), 3);
        assert_eq!(picker.cursor(), 0);
    }

    /// [`mixed`] with the sample Docker items.
    fn with_docker() -> Picker {
        mixed().with_docker_items(crate::docker::sample_items())
    }

    /// Moves the cursor to the row named `name` and presses Space.
    fn space_on(picker: &mut Picker, name: &str) {
        picker.cursor = picker
            .visible()
            .iter()
            .position(|e| {
                matches!(e, Entry::Row(i) if picker.rows()[*i].candidate.path == Path::new(name))
            })
            .unwrap();
        picker.handle(Key::Space);
    }

    fn ticked_ids(picker: &Picker) -> Vec<String> {
        picker
            .ticked_docker_items()
            .into_iter()
            .map(|i| i.id)
            .collect()
    }

    #[test]
    fn docker_items_come_last_largest_first_unticked_and_a_never_ticks_them() {
        let mut picker = with_docker();
        let names: Vec<_> = picker
            .rows()
            .iter()
            .rev()
            .take(4)
            .rev()
            .map(|r| (r.group, r.candidate.path.to_str().unwrap()))
            .collect();
        assert_eq!(
            names,
            [
                (Group::DockerPrune, "RUN npm ci"),
                (Group::DockerPrune, "untagged image 0123456789ab"),
                (Group::DockerPrune, "[4/5] COPY . /app"),
                (Group::DockerPrune, "base image layer base"),
            ]
        );
        assert_eq!(picker.group_stats(Group::DockerPrune).ticked, 0);
        picker.handle(Key::Char('a'));
        assert_eq!(picker.ticked_docker_items(), []);
        assert_eq!(picker.group_title(Group::DockerPrune), DOCKER_PRUNE_TITLE);
    }

    #[test]
    fn one_docker_item_can_be_ticked_and_it_is_not_a_candidate() {
        let mut picker = with_docker();
        let before = (picker.ticked(), picker.ticked_reclaimable_size());
        space_on(&mut picker, "untagged image 0123456789ab");
        assert_eq!(ticked_ids(&picker), ["sha256:0123456789ab"]);
        assert_eq!(picker.message(), None);
        assert_eq!((picker.ticked(), picker.ticked_reclaimable_size()), before);
    }

    #[test]
    fn ticking_a_build_step_ticks_the_steps_built_on_it() {
        let mut picker = with_docker();
        space_on(&mut picker, "base image layer base");
        assert_eq!(ticked_ids(&picker), ["deps", "copy", "base"]);
        assert_eq!(
            picker.message(),
            Some("Also ticked 2 steps built on it: Docker deletes them together.")
        );
        // The last step can go alone.
        let mut picker = with_docker();
        space_on(&mut picker, "[4/5] COPY . /app");
        assert_eq!(ticked_ids(&picker), ["copy"]);
        assert_eq!(picker.message(), None);
    }

    #[test]
    fn unticking_a_build_step_unticks_the_steps_it_builds_on() {
        let mut picker = with_docker();
        space_on(&mut picker, "base image layer base");
        space_on(&mut picker, "RUN npm ci");
        assert_eq!(ticked_ids(&picker), ["copy"]);
        assert_eq!(
            picker.message(),
            Some("Also unticked 1 step it builds on: Docker keeps those too.")
        );
    }

    #[test]
    fn the_docker_header_ticks_and_unticks_every_item() {
        let mut picker = with_docker();
        picker.cursor = picker
            .visible()
            .iter()
            .position(|e| *e == Entry::Header(Group::DockerPrune))
            .unwrap();
        picker.handle(Key::Space);
        assert_eq!(picker.ticked_docker_items().len(), 4);
        picker.handle(Key::Space);
        assert_eq!(picker.ticked_docker_items(), []);
    }

    #[test]
    fn a_step_ticked_under_a_filter_still_ticks_the_hidden_steps_built_on_it() {
        let mut picker = with_docker();
        picker.handle(Key::Char('/'));
        for c in "npm".chars() {
            picker.handle(Key::Char(c));
        }
        picker.handle(Key::Enter);
        space_on(&mut picker, "RUN npm ci");
        assert_eq!(ticked_ids(&picker), ["deps", "copy"]);
        assert!(picker.message().unwrap().contains("Also ticked 1 step"));
    }

    #[test]
    fn a_docker_group_with_no_rows_still_has_a_header_that_says_why() {
        for (docker, note) in [
            (Ok(Vec::new()), DOCKER_EMPTY_NOTE),
            (Err(NoDockerList::NotRunning), "Docker isn't running"),
        ] {
            let mut picker = mixed().with_docker(docker);
            assert_eq!(picker.docker_note(), Some(note));
            let header = Entry::Header(Group::DockerPrune);
            assert_eq!(picker.visible().last(), Some(&header));
            // Space on it ticks nothing.
            let before = picker.ticked();
            picker.cursor = picker.visible().len() - 1;
            assert_eq!(picker.handle(Key::Space), Action::Continue);
            assert_eq!(picker.ticked(), before);
            assert_eq!(picker.ticked_docker_items(), []);
            // A filter hides it, like any group with no match.
            picker.handle(Key::Char('/'));
            picker.handle(Key::Char('o'));
            assert!(!picker.visible().contains(&header));
        }
        let picker = mixed().with_docker(Ok(crate::docker::sample_items()));
        assert_eq!(picker.docker_note(), None);
        assert_eq!(picker.group_stats(Group::DockerPrune).count, 4);
    }

    #[test]
    fn enter_confirms_with_only_a_docker_item_ticked() {
        let mut picker = with_docker();
        picker.handle(Key::Char('n'));
        assert_eq!(picker.handle(Key::Enter), Action::Continue);
        space_on(&mut picker, "RUN npm ci");
        assert_eq!(picker.handle(Key::Enter), Action::Confirm);
    }
}
