//! Progress while scanning: the scan reports each phase and each folder it
//! reads to the [`Progress`] sink set with [`with_progress`], if any. With no
//! sink set, reporting does nothing, so library callers and tests see no
//! change. The CLI's sink is [`TerminalProgress`], one line on stderr.
//!
//! The sink belongs to the thread that set it, and to the scan's worker
//! threads while that thread runs them (see `pool`): they share it behind a
//! `Mutex`.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::scan::ClutterKind;

/// A step of the scan, in the order the CLI runs them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    /// Walking a scan root for build artifacts and large files.
    Scanning(PathBuf),
    /// Walking the downloads folder for unopened downloads.
    Downloads(PathBuf),
    /// Measuring the caches of one clutter kind (tool caches, app caches).
    Measuring(ClutterKind),
}

impl Phase {
    /// The phase as the progress line shows it, with `home` shown as `~`.
    #[must_use]
    pub fn text(&self, home: &Path) -> String {
        match self {
            Self::Scanning(root) => format!("Scanning {}", tilde(root, home)),
            Self::Downloads(dir) => format!("Checking {}", tilde(dir, home)),
            Self::Measuring(ClutterKind::ToolCache) => "Measuring tool caches".to_owned(),
            Self::Measuring(ClutterKind::AppCache) => "Measuring app caches".to_owned(),
            Self::Measuring(kind) => format!("Measuring {}s", kind.label()),
        }
    }
}

/// Where the scan reports its progress. The scan's worker threads report to
/// it too, one at a time, so it must be `Send`.
pub trait Progress: Send {
    /// A new phase starts.
    fn phase(&mut self, phase: &Phase);
    /// The scan is about to read the folder `dir`.
    fn folder(&mut self, dir: &Path);
}

/// A sink the scan's worker threads share.
pub(crate) type Shared = Arc<Mutex<Box<dyn Progress>>>;

thread_local! {
    static SINK: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

/// This thread's sink, for a worker pool to hand its threads.
pub(crate) fn shared() -> Option<Shared> {
    SINK.with(|s| s.borrow().clone())
}

/// Makes `sink` this thread's sink (a pool worker's), or clears it.
pub(crate) fn install(sink: Option<Shared>) {
    SINK.with(|s| *s.borrow_mut() = sink);
}

/// Runs `f` on this thread's sink, if any.
fn report(f: impl FnOnce(&mut dyn Progress)) {
    SINK.with(|s| {
        if let Some(sink) = s.borrow().as_ref() {
            let mut sink = sink.lock().unwrap_or_else(PoisonError::into_inner);
            f(sink.as_mut());
        }
    });
}

/// Runs `f` with `sink` receiving the scan's progress on this thread, then
/// drops `sink` (a [`TerminalProgress`] clears its line then). The sink set
/// before, if any, comes back afterwards, even if `f` panics. The scan's
/// worker threads report to `sink` too.
pub fn with_progress<R>(sink: Box<dyn Progress>, f: impl FnOnce() -> R) -> R {
    /// Puts the previous sink back, and drops this one, when `f` ends.
    struct Restore(Option<Shared>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            let ours = SINK.with(|s| s.replace(previous));
            drop(ours);
        }
    }
    let _restore = Restore(SINK.with(|s| s.replace(Some(Arc::new(Mutex::new(sink))))));
    f()
}

/// Reports that `phase` starts.
pub(crate) fn phase(phase: &Phase) {
    report(|sink| sink.phase(phase));
}

/// Reports that the scan is about to read `dir`.
pub(crate) fn folder(dir: &Path) {
    report(|sink| sink.folder(dir));
}

/// Spinner frames, one per redraw.
const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// The time between redraws, so drawing doesn't slow the scan.
const REDRAW_EVERY: Duration = Duration::from_millis(100);

/// The progress line: spinner, phase, folders read so far, and the folder
/// being read, never wider than `width` characters. The folder is shortened
/// from the left (`…/disk-cleanup/src`) to fit; if even that can't fit, the
/// line is cut at `width`.
#[must_use]
pub fn render_progress(
    frame: usize,
    phase: &str,
    folders: u64,
    folder: &str,
    width: usize,
) -> String {
    let unit = if folders == 1 { "folder" } else { "folders" };
    let head = format!(
        "{} {phase} · {} {unit} · ",
        SPINNER[frame % SPINNER.len()],
        thousands(folders)
    );
    let room = width.saturating_sub(head.chars().count());
    let folder_len = folder.chars().count();
    let line = if folder_len <= room {
        format!("{head}{folder}")
    } else if room >= 2 {
        let tail: String = folder.chars().skip(folder_len - (room - 1)).collect();
        // Start at a whole folder name when the tail holds a separator.
        let tail = tail.find('/').map_or(tail.as_str(), |i| &tail[i..]);
        format!("{head}…{tail}")
    } else {
        head.trim_end_matches([' ', '·']).to_owned()
    };
    line.chars().take(width).collect()
}

/// `n` with commas between thousands: `12,340`.
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// `path` with `home` shown as `~`.
pub(crate) fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// The CLI's progress sink: one line on stderr, redrawn in place at most
/// every 100 ms, and cleared when dropped. Use it only when stderr is a
/// terminal.
pub struct TerminalProgress {
    home: PathBuf,
    phase: String,
    folders: u64,
    frame: usize,
    last_draw: Option<Instant>,
}

impl TerminalProgress {
    /// A sink that shows paths under `home` as `~/…`.
    #[must_use]
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            phase: String::new(),
            folders: 0,
            frame: 0,
            last_draw: None,
        }
    }

    fn draw(&mut self, folder: &Path) {
        // One column short of the width, so the line never wraps.
        // A terminal that reports no width (0) gets 80 columns.
        let width = ratatui::crossterm::terminal::size()
            .ok()
            .filter(|(cols, _)| *cols > 0)
            .map_or(80, |(cols, _)| usize::from(cols))
            .saturating_sub(1);
        let line = render_progress(
            self.frame,
            &self.phase,
            self.folders,
            &tilde(folder, &self.home),
            width,
        );
        self.frame += 1;
        self.last_draw = Some(Instant::now());
        let mut out = String::new();
        let _ = write!(out, "\r{line}\x1b[K");
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(out.as_bytes());
        let _ = stderr.flush();
    }
}

impl Progress for TerminalProgress {
    fn phase(&mut self, phase: &Phase) {
        self.phase = phase.text(&self.home);
        // Show a new phase at once, whatever the throttle says.
        self.last_draw = None;
    }

    fn folder(&mut self, dir: &Path) {
        self.folders += 1;
        if self
            .last_draw
            .is_none_or(|last| last.elapsed() >= REDRAW_EVERY)
        {
            self.draw(dir);
        }
    }
}

impl Drop for TerminalProgress {
    fn drop(&mut self) {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(b"\r\x1b[K");
        let _ = stderr.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_shows_spinner_phase_count_and_folder() {
        let line = render_progress(0, "Scanning ~/projects", 12_340, "~/projects/a", 80);
        assert_eq!(
            line,
            "⠋ Scanning ~/projects · 12,340 folders · ~/projects/a"
        );
        assert!(render_progress(1, "x", 1, "f", 80).starts_with("⠙ x · 1 folder · "));
        assert!(
            render_progress(10, "x", 0, "f", 80).starts_with('⠋'),
            "frames wrap"
        );
    }

    #[test]
    fn counts_get_thousands_separators() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1_000), "1,000");
        assert_eq!(thousands(1_234_567), "1,234,567");
    }

    #[test]
    fn long_folders_are_shortened_from_the_left() {
        let folder = "~/projects/some-long-project/crates/core/src/deeply/nested";
        let line = render_progress(0, "Scanning ~", 5, folder, 40);
        assert!(line.chars().count() <= 40, "{line}");
        assert!(line.ends_with("/nested"), "{line}");
        assert!(line.contains("· …/"), "{line}");
    }

    #[test]
    fn never_wider_than_the_width() {
        let folder = "~/a/b/c/d/e/f/g/h/i/j/k/l/m/n/o/p";
        for width in 0..90 {
            let line = render_progress(3, "Measuring app caches", 1_234_567, folder, width);
            assert!(line.chars().count() <= width, "{width}: {line}");
        }
        assert_eq!(render_progress(0, "Scanning ~", 5, "~/x", 0), "");
    }

    #[test]
    fn home_shows_as_a_tilde() {
        let home = Path::new("/Users/me");
        assert_eq!(tilde(Path::new("/Users/me"), home), "~");
        assert_eq!(tilde(Path::new("/Users/me/projects"), home), "~/projects");
        assert_eq!(tilde(Path::new("/opt/x"), home), "/opt/x");
        assert_eq!(
            Phase::Scanning(home.join("projects")).text(home),
            "Scanning ~/projects"
        );
        assert_eq!(
            Phase::Downloads(home.join("Downloads")).text(home),
            "Checking ~/Downloads"
        );
        assert_eq!(
            Phase::Measuring(ClutterKind::ToolCache).text(home),
            "Measuring tool caches"
        );
        assert_eq!(
            Phase::Measuring(ClutterKind::AppCache).text(home),
            "Measuring app caches"
        );
    }

    /// Counts what it is told, shared so the test can read it after.
    struct Count(Arc<Mutex<(usize, usize)>>);

    impl Progress for Count {
        fn phase(&mut self, _: &Phase) {
            self.0.lock().unwrap().0 += 1;
        }
        fn folder(&mut self, _: &Path) {
            self.0.lock().unwrap().1 += 1;
        }
    }

    #[test]
    fn reports_reach_the_sink_only_inside_with_progress() {
        let seen = Arc::new(Mutex::new((0, 0)));
        folder(Path::new("/before"));
        with_progress(Box::new(Count(Arc::clone(&seen))), || {
            phase(&Phase::Measuring(ClutterKind::ToolCache));
            folder(Path::new("/a"));
            folder(Path::new("/b"));
        });
        folder(Path::new("/after"));
        assert_eq!(*seen.lock().unwrap(), (1, 2));
    }

    #[test]
    fn worker_threads_report_to_the_callers_sink() {
        let seen = Arc::new(Mutex::new((0, 0)));
        with_progress(Box::new(Count(Arc::clone(&seen))), || {
            crate::pool::run(
                4,
                (0..100).collect(),
                || (),
                |n: u32, (), _| {
                    folder(Path::new(&n.to_string()));
                },
            );
        });
        assert_eq!(*seen.lock().unwrap(), (0, 100));
        assert_eq!(Arc::strong_count(&seen), 1, "the sink was dropped");
    }
}
