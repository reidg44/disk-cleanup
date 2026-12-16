//! Owners: whether the tool that writes a tool cache is running right now.
//! While it is, its cache is in use and is never trashed.

use std::collections::HashSet;
use std::path::Path;
use std::process::Command;

/// Answers whether an owner is running. Tests swap in a fake.
pub trait OwnerCheck {
    /// Whether a process named any of `names` is running. Names compare after
    /// [`normalize`]. Doubt counts as running, so a cache is never trashed on
    /// a guess.
    fn any_running(&self, names: &[String]) -> bool;
}

/// A snapshot of the running processes, taken once with `ps`.
#[derive(Debug, Clone)]
pub struct RunningProcesses {
    /// Every word of every process's command line up to any `-c`, normalized.
    /// `None` when `ps` couldn't be read: then every owner counts as running.
    words: Option<HashSet<String>>,
}

impl RunningProcesses {
    /// Takes a snapshot with `ps -A -ww -o args=`.
    #[must_use]
    pub fn snapshot() -> Self {
        let output = Command::new("ps")
            .args(["-A", "-ww", "-o", "args="])
            .output();
        match output {
            Ok(out) if out.status.success() => {
                Self::from_command_lines(&String::from_utf8_lossy(&out.stdout))
            }
            _ => Self { words: None },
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
        Self { words: Some(words) }
    }
}

/// A process or owner name reduced to compare loosely: the file name, without
/// a script extension, a `-cli` suffix, or a trailing version. So
/// `/usr/local/bin/pip3.12` is `pip`, `npm-cli.js` is `npm`, and `brew.rb` is
/// `brew`.
#[must_use]
pub fn normalize(word: &str) -> String {
    let name = Path::new(word)
        .file_name()
        .map_or_else(|| word.to_owned(), |n| n.to_string_lossy().into_owned());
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
    }

    #[test]
    fn unreadable_ps_counts_everything_as_running() {
        let ps = RunningProcesses { words: None };
        assert!(ps.any_running(&names(&["uv"])));
    }

    #[test]
    fn real_snapshot_sees_this_test() {
        let me = std::env::current_exe().unwrap();
        let me = me.file_name().unwrap().to_string_lossy().into_owned();
        assert!(RunningProcesses::snapshot().any_running(&[me]));
    }
}
