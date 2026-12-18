//! Owners: whether the tool or app that writes a tool cache or app cache is
//! running right now, or any process has a file in it open. While either
//! holds, the cache is in use and is never trashed.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Answers whether an owner is running. Tests swap in a fake.
pub trait OwnerCheck {
    /// Whether a process named any of `names` is running. Names compare after
    /// [`normalize`]. Doubt counts as running, so a cache is never trashed on
    /// a guess.
    fn any_running(&self, names: &[String]) -> bool;

    /// Whether another process has a file open at or under `path`. Catches a
    /// cache whose folder name matches no process (macOS's `GeoServices`,
    /// kept open by system daemons): trashed, it can't be emptied from the
    /// Trash. The default, for fakes, is no.
    fn files_open_under(&self, _path: &Path) -> bool {
        false
    }
}

/// Whether a cache with `owners` at `path` is in use: an owner is running,
/// or a process has a file in it open.
pub fn cache_in_use(check: &dyn OwnerCheck, owners: &[String], path: &Path) -> bool {
    check.any_running(owners) || check.files_open_under(path)
}

/// A snapshot of the running processes, taken once with `ps` (and on macOS
/// `lsappinfo`, for running apps).
#[derive(Debug, Clone)]
pub struct RunningProcesses {
    /// Every word of every process's command line up to any `-c`, plus on
    /// macOS every running app's name and bundle id, normalized. `None` when
    /// `ps` couldn't be read: then every owner counts as running.
    words: Option<HashSet<String>>,
    /// Every file another process has open, from `lsof`. Empty when `lsof`
    /// can't run (it isn't on every Linux): then only owner names count.
    open_files: Vec<PathBuf>,
}

impl RunningProcesses {
    /// Takes a snapshot with `ps -A -ww -o args=`, and on macOS adds the
    /// running apps from `lsappinfo list`. If `lsappinfo` fails, the snapshot
    /// still has every process `ps` saw. Then adds the files other processes
    /// have open, from `lsof`.
    #[must_use]
    pub fn snapshot() -> Self {
        let mut snapshot = match run("ps", &["-A", "-ww", "-o", "args="]) {
            Some(processes) => Self::from_command_lines(&processes),
            None => Self {
                words: None,
                open_files: Vec::new(),
            },
        };
        if cfg!(target_os = "macos")
            && let Some(apps) = run("lsappinfo", &["list"])
        {
            snapshot.add_app_list(&apps);
        }
        if let Some(open) = run_lenient("lsof", &["-n", "-P", "-w", "-F", "pn"]) {
            snapshot.add_open_files(&open, std::process::id());
        }
        snapshot
    }

    /// Adds the files open in `lsof -F pn` output (`p<pid>` starts each
    /// process, `n<name>` names each file), leaving out process `own_pid`:
    /// this tool reading a cache doesn't put it in use. Only absolute paths
    /// count, not sockets or pipes.
    fn add_open_files(&mut self, text: &str, own_pid: u32) {
        let own = format!("p{own_pid}");
        let mut skipping = false;
        for line in text.lines() {
            if line.starts_with('p') {
                skipping = line == own;
            } else if !skipping
                && let Some(name) = line.strip_prefix('n')
                && name.starts_with('/')
            {
                self.open_files.push(PathBuf::from(name));
            }
        }
    }

    /// Adds the running apps in `lsappinfo list` output: each app's name
    /// (`1) "Google Chrome" ASN:...`) and bundle id
    /// (`bundleID="com.google.Chrome"`).
    fn add_app_list(&mut self, text: &str) {
        let Some(words) = self.words.as_mut() else {
            return;
        };
        for line in text.lines().map(str::trim) {
            let quoted = if let Some(rest) = line.strip_prefix("bundleID=\"") {
                rest
            } else if let Some((number, rest)) = line.split_once(") \"")
                && !number.is_empty()
                && number.chars().all(|c| c.is_ascii_digit())
            {
                rest
            } else {
                continue;
            };
            if let Some((name, _)) = quoted.split_once('"')
                && !name.is_empty()
            {
                words.insert(normalize(name));
            }
        }
    }

    /// A snapshot from `ps` output: one command line per line.
    ///
    /// Every word counts, not only the program, so a script matches whatever
    /// runs it (`python3 -W ignore -m pip`, `node .../npx-cli.js`): missing a
    /// running owner would let its cache be trashed. Words after a `-c` don't
    /// count: they are inline code (`zsh -c "... cargo ..."`), not a program.
    /// A stray match only marks a cache in use, which is the safe side.
    #[must_use]
    pub fn from_command_lines(text: &str) -> Self {
        let words = text
            .lines()
            .flat_map(|line| line.split_whitespace().take_while(|w| *w != "-c"))
            .map(normalize)
            .collect();
        Self {
            words: Some(words),
            open_files: Vec::new(),
        }
    }
}

/// Runs `program` with `args` and returns its output, or `None` when it
/// can't run or fails.
fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Runs `program` with `args` and returns its output even when it exits
/// non-zero, or `None` when it can't run. `lsof` exits 1 when it can't see
/// some process, and still lists the rest.
fn run_lenient(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A process or owner name reduced to compare loosely: the file name in lower
/// case, without a script extension, a `-cli` suffix, or a trailing version.
/// So `/usr/local/bin/pip3.12` is `pip`, `npm-cli.js` is `npm`, `brew.rb` is
/// `brew`, and `Spotify` is `spotify`.
#[must_use]
pub fn normalize(word: &str) -> String {
    let name = Path::new(word).file_name().map_or_else(
        || word.to_lowercase(),
        |n| n.to_string_lossy().to_lowercase(),
    );
    let mut name = name.as_str();
    for ext in [".js", ".cjs", ".mjs", ".sh", ".rb", ".py"] {
        name = name.strip_suffix(ext).unwrap_or(name);
    }
    name = name.strip_suffix("-cli").unwrap_or(name);
    let bare = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    if bare.is_empty() { name } else { bare }.to_owned()
}

impl OwnerCheck for RunningProcesses {
    fn any_running(&self, names: &[String]) -> bool {
        self.words
            .as_ref()
            .is_none_or(|words| names.iter().any(|n| words.contains(&normalize(n))))
    }

    /// `lsof` names files by their real path, so `path` is compared after
    /// resolving symlinks (`/var` is `/private/var` on macOS).
    fn files_open_under(&self, path: &Path) -> bool {
        let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        self.open_files.iter().any(|f| f.starts_with(&real))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn real_owner_command_lines_are_found() {
        for (line, owner) in [
            ("cargo build", "cargo"),
            ("/usr/bin/python3 /usr/local/bin/pip install x", "pip"),
            ("python3.12 /opt/homebrew/bin/pip3.12 install x", "pip"),
            ("python -W ignore -m pip install x", "pip"),
            (
                "/bin/bash -p /opt/homebrew/Library/Homebrew/brew.sh install",
                "brew",
            ),
            (
                "ruby -W1 --disable=gems -- /opt/homebrew/Library/Homebrew/brew.rb x",
                "brew",
            ),
            (
                "node /usr/lib/node_modules/npm/bin/npx-cli.js cowsay",
                "npx",
            ),
            (
                "node --require x /usr/lib/node_modules/npm/bin/npm-cli.js ci",
                "npm",
            ),
            ("npm exec @playwright/mcp@latest", "npm"),
        ] {
            let ps = RunningProcesses::from_command_lines(line);
            assert!(ps.any_running(&names(&[owner])), "{line}");
        }
    }

    #[test]
    fn inline_code_after_dash_c_and_other_programs_dont_match() {
        let ps = RunningProcesses::from_command_lines(
            "/sbin/launchd\n/bin/zsh -c source x && uv sync && cargo test\n",
        );
        assert!(!ps.any_running(&names(&["uv"])));
        assert!(!ps.any_running(&names(&["cargo"])));
        assert!(ps.any_running(&names(&["zsh"])));
        assert!(!ps.any_running(&[]));
    }

    #[test]
    fn normalize_drops_paths_extensions_and_versions() {
        assert_eq!(normalize("/usr/local/bin/pip3.12"), "pip");
        assert_eq!(normalize("npm-cli.js"), "npm");
        assert_eq!(normalize("brew.sh"), "brew");
        assert_eq!(normalize("uv"), "uv");
        assert_eq!(normalize("7z"), "7z");
        assert_eq!(normalize("123"), "123");
        assert_eq!(
            normalize("/Applications/Steam.app/Contents/MacOS/Steam"),
            "steam"
        );
        assert_eq!(normalize("com.spotify.Client"), "com.spotify.client");
    }

    /// Two apps as `lsappinfo list` prints them, trimmed.
    const APP_LIST: &str = r#" 4) "Google Chrome" ASN:0x0-0xf00f:
    bundleID="com.google.Chrome"
    bundle path="/Applications/Google Chrome.app"
    executable path="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
 5) "universalaccessd" ASN:0x0-0xc00c:
    bundleID=[ NULL ]
    pid = 671 token=[sess=100022 pid=671] type="BackgroundOnly" flavor=3
"#;

    #[test]
    fn running_apps_match_by_name_or_bundle_id() {
        let mut ps = RunningProcesses::from_command_lines("/sbin/launchd\n");
        ps.add_app_list(APP_LIST);
        assert!(ps.any_running(&names(&["com.google.Chrome"])));
        assert!(ps.any_running(&names(&["Google Chrome"])));
        assert!(ps.any_running(&names(&["universalaccessd"])));
        assert!(!ps.any_running(&names(&["NULL"])));
        assert!(!ps.any_running(&names(&["BackgroundOnly"])));
        assert!(!ps.any_running(&names(&["com.spotify.client"])));
    }

    #[test]
    fn names_compare_without_case() {
        let ps =
            RunningProcesses::from_command_lines("/Applications/Steam.app/Contents/MacOS/Steam\n");
        assert!(ps.any_running(&names(&["steam"])));
        assert!(ps.any_running(&names(&["Steam"])));
    }

    #[test]
    fn unreadable_ps_counts_everything_as_running() {
        let ps = RunningProcesses {
            words: None,
            open_files: Vec::new(),
        };
        assert!(ps.any_running(&names(&["uv"])));
    }

    #[test]
    fn real_snapshot_sees_this_test() {
        let me = std::env::current_exe().unwrap();
        let me = me.file_name().unwrap().to_string_lossy().into_owned();
        assert!(RunningProcesses::snapshot().any_running(&[me]));
    }

    /// Two processes as `lsof -F pn` prints them: 900 has a file open in the
    /// cache, 42 (this tool) a file in another.
    const LSOF: &str = "p900\nfcwd\nn/\nf3\nn/c/GeoServices/db.sqlite\nf4\nn->0x1234\n\
                        p42\nf5\nn/c/Other/x\n";

    #[test]
    fn a_file_another_process_has_open_puts_its_folder_in_use() {
        let mut ps = RunningProcesses::from_command_lines("");
        ps.add_open_files(LSOF, 42);
        assert!(ps.files_open_under(Path::new("/c/GeoServices")));
        assert!(ps.files_open_under(Path::new("/c/GeoServices/db.sqlite")));
        assert!(!ps.files_open_under(Path::new("/c/Geo")));
        assert!(!ps.files_open_under(Path::new("/c/Other")), "own files");
        assert!(cache_in_use(
            &ps,
            &names(&["nope"]),
            Path::new("/c/GeoServices")
        ));
        assert!(!cache_in_use(
            &ps,
            &names(&["nope"]),
            Path::new("/c/Spotify")
        ));
    }
}
