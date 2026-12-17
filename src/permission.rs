//! macOS privacy protection: the folders it guards, the one-time notice
//! before the scan first reads them, and, after a scan, the list of folders
//! it refused plus the offer to open Full Disk Access and rescan. Nothing
//! here grants access: only the user can, in System Settings.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::exclude::Excludes;
use crate::report::plural;

/// The URL that opens System Settings at Privacy & Security > Full Disk
/// Access.
pub const FULL_DISK_ACCESS_URL: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles";

/// The line printed before the scan first reads a protected folder.
pub const NOTICE: &str = "macOS may ask to let your terminal open your Desktop, Documents, or Downloads folder: disk-cleanup looks there for clutter, and scanning changes none of your files.";

/// How many denied folders the list names before "and N more".
const LISTED: usize = 5;

/// The home folders macOS asks permission for: Desktop, Documents, and
/// Downloads.
#[must_use]
pub fn protected_folders(home: &Path) -> [PathBuf; 3] {
    ["Desktop", "Documents", "Downloads"].map(|name| home.join(name))
}

/// Whether a scan of `scan_roots` reads a protected folder: one that exists,
/// isn't excluded, and sits inside a scan root or holds one. `~/Downloads`
/// counts whenever it exists, since the scan always looks there for unopened
/// downloads.
#[must_use]
pub fn reads_protected(home: &Path, scan_roots: &[PathBuf], excludes: &Excludes) -> bool {
    let downloads = home.join("Downloads");
    protected_folders(home).iter().any(|folder| {
        folder.is_dir()
            && !excludes.covers(folder)
            && (*folder == downloads
                || scan_roots
                    .iter()
                    .any(|r| folder.starts_with(r) || r.starts_with(folder)))
    })
}

/// Where the marker that the notice was shown lives: next to the history,
/// `$XDG_STATE_HOME/disk-cleanup/` or `~/.local/state/disk-cleanup/`.
#[must_use]
pub fn notice_marker(home: &Path, xdg_state_home: Option<&OsStr>) -> PathBuf {
    crate::xdg::base_dir(home, xdg_state_home, ".local/state")
        .join("disk-cleanup/permission-notice-shown")
}

/// [`NOTICE`] the first time on this machine (no marker at `marker`), then
/// writes the marker so it never shows again. If the marker can't be
/// written, the notice shows again next time: better twice than never.
#[must_use]
pub fn notice_once(marker: &Path) -> Option<&'static str> {
    if marker.exists() {
        return None;
    }
    if let Some(parent) = marker.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(marker, "");
    Some(NOTICE)
}

/// The folders macOS refused, up to five, then "and N more". `None` when it
/// refused none.
#[must_use]
pub fn render_denied(denied: &[PathBuf]) -> Option<String> {
    if denied.is_empty() {
        return None;
    }
    let mut out = format!(
        "macOS didn't let disk-cleanup read {}:\n",
        plural(denied.len(), "folder", "folders")
    );
    for path in denied.iter().take(LISTED) {
        let _ = writeln!(out, "  {}", path.display());
    }
    if denied.len() > LISTED {
        let _ = writeln!(out, "  and {} more", denied.len() - LISTED);
    }
    Some(out)
}

/// Opens System Settings at Privacy & Security > Full Disk Access.
///
/// # Errors
/// When `open` can't run or fails.
pub fn open_full_disk_access() -> io::Result<()> {
    let status = Command::new("open").arg(FULL_DISK_ACCESS_URL).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("`open` exited with {status}")))
    }
}

/// After a scan that macOS refused some folders: explains Full Disk Access,
/// offers to open its pane (`open_settings`), then offers to rescan
/// (`rescan`, which returns the folders still refused). Only a `y` answer
/// does either. Runs in a terminal only.
///
/// # Errors
/// When `input` or `output` fails.
pub fn offer_access(
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    open_settings: &mut dyn FnMut() -> io::Result<()>,
    rescan: &mut dyn FnMut() -> Vec<PathBuf>,
) -> io::Result<()> {
    writeln!(
        output,
        "To let disk-cleanup read them, turn on your terminal app in System Settings > Privacy & Security > Full Disk Access."
    )?;
    if ask(
        input,
        output,
        "Open that pane in System Settings now? [y/N] ",
    )? && let Err(e) = open_settings()
    {
        writeln!(
            output,
            "Couldn't open System Settings ({e}). Open it yourself: Privacy & Security > Full Disk Access."
        )?;
    }
    let question = "Once you've turned it on, rescan the skipped folders? [y/N] ";
    if !ask(input, output, question)? {
        return Ok(());
    }
    let still = rescan();
    match render_denied(&still) {
        None => writeln!(output, "macOS now lets disk-cleanup read every folder.")?,
        Some(list) => {
            write!(output, "{list}")?;
            writeln!(
                output,
                "A terminal gets Full Disk Access only after you quit and reopen it: do that, then run `disk-cleanup scan` again."
            )?;
        }
    }
    Ok(())
}

/// Prints `question` and reads one line; only `y` or `yes` is a yes. End of
/// input is a no.
fn ask(input: &mut dyn BufRead, output: &mut dyn Write, question: &str) -> io::Result<bool> {
    write!(output, "{question}")?;
    output.flush()?;
    let mut line = String::new();
    input.read_line(&mut line)?;
    Ok(matches!(
        line.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::Cursor;

    use super::*;

    fn paths(n: usize) -> Vec<PathBuf> {
        (1..=n).map(|i| PathBuf::from(format!("/d/{i}"))).collect()
    }

    #[test]
    fn the_list_names_five_then_counts_the_rest() {
        assert_eq!(render_denied(&[]), None);
        assert_eq!(
            render_denied(&paths(1)).unwrap(),
            "macOS didn't let disk-cleanup read 1 folder:\n  /d/1\n"
        );
        let text = render_denied(&paths(7)).unwrap();
        assert!(text.starts_with("macOS didn't let disk-cleanup read 7 folders:\n"));
        assert!(text.contains("  /d/5\n"), "{text}");
        assert!(!text.contains("/d/6"), "{text}");
        assert!(text.ends_with("  and 2 more\n"), "{text}");
    }

    #[test]
    fn protected_folders_count_inside_or_around_a_scan_root() {
        let dir = tempfile::TempDir::new().unwrap();
        let home = dir.path();
        let excludes = Excludes::builtin(home);
        let code = home.join("code");
        fs::create_dir_all(&code).unwrap();
        assert!(!reads_protected(
            home,
            std::slice::from_ref(&code),
            &excludes
        ));
        fs::create_dir_all(home.join("Documents/proj")).unwrap();
        assert!(reads_protected(home, &[home.to_path_buf()], &excludes));
        assert!(reads_protected(
            home,
            &[home.join("Documents/proj")],
            &excludes
        ));
        assert!(!reads_protected(
            home,
            std::slice::from_ref(&code),
            &excludes
        ));
        // ~/Downloads is always read.
        fs::create_dir_all(home.join("Downloads")).unwrap();
        assert!(reads_protected(
            home,
            std::slice::from_ref(&code),
            &excludes
        ));
        let mut excludes = Excludes::builtin(home);
        excludes.add(home.join("Downloads"));
        assert!(!reads_protected(home, &[code], &excludes));
    }

    #[test]
    fn the_notice_shows_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let marker = notice_marker(dir.path(), None);
        assert_eq!(
            marker,
            dir.path()
                .join(".local/state/disk-cleanup/permission-notice-shown")
        );
        assert_eq!(notice_once(&marker), Some(NOTICE));
        assert_eq!(notice_once(&marker), None);
    }

    /// Runs the offer with `typed` as the user's answers. Returns what it
    /// printed, how often it opened Settings, and how often it rescanned.
    fn offer(typed: &str, still: &[PathBuf]) -> (String, usize, usize) {
        let opened = Cell::new(0);
        let rescanned = Cell::new(0);
        let mut out = Vec::new();
        offer_access(
            &mut Cursor::new(typed.to_owned()),
            &mut out,
            &mut || {
                opened.set(opened.get() + 1);
                Ok(())
            },
            &mut || {
                rescanned.set(rescanned.get() + 1);
                still.to_vec()
            },
        )
        .unwrap();
        (
            String::from_utf8(out).unwrap(),
            opened.get(),
            rescanned.get(),
        )
    }

    #[test]
    fn yes_opens_settings_then_rescans() {
        let (text, opened, rescanned) = offer("y\ny\n", &[]);
        assert_eq!((opened, rescanned), (1, 1));
        assert!(text.contains("Full Disk Access"), "{text}");
        assert!(text.ends_with("macOS now lets disk-cleanup read every folder.\n"));
    }

    #[test]
    fn anything_but_yes_does_nothing() {
        for typed in ["\n\n", "n\nno\n", "", "q\n"] {
            let (_, opened, rescanned) = offer(typed, &[]);
            assert_eq!((opened, rescanned), (0, 0), "{typed:?}");
        }
    }

    #[test]
    fn rescan_is_offered_without_opening_settings() {
        let (text, opened, rescanned) = offer("n\ny\n", &paths(2));
        assert_eq!((opened, rescanned), (0, 1));
        assert!(
            text.contains("macOS didn't let disk-cleanup read 2 folders:\n  /d/1\n  /d/2\nA terminal gets Full Disk Access only after you quit and reopen it"),
            "{text}"
        );
    }

    #[test]
    fn a_failed_open_says_where_to_go() {
        let mut out = Vec::new();
        offer_access(
            &mut Cursor::new("y\nn\n"),
            &mut out,
            &mut || Err(io::Error::other("no open")),
            &mut Vec::new,
        )
        .unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(
            text.contains("Couldn't open System Settings (no open). Open it yourself"),
            "{text}"
        );
    }
}
