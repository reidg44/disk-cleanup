//! Dormant projects: no file outside their build artifacts changed recently.

use std::fs;
use std::path::Path;
use std::time::SystemTime;

use crate::exclude::Excludes;
use crate::scan::is_build_artifact;

/// Whether the project folder `project` is dormant: no file in it changed
/// after `cutoff`, not counting files inside its build artifacts or inside
/// `excludes` (such as a cloud-sync folder under a project in the home folder).
///
/// Never follows symlinks. A folder it can't read makes the project count as
/// active, so doubt never pre-ticks anything.
#[must_use]
pub fn is_dormant(project: &Path, excludes: &Excludes, cutoff: SystemTime) -> bool {
    let mut stack = vec![project.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            return false;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                return false;
            };
            // DirEntry::metadata does not follow symlinks.
            let Ok(meta) = entry.metadata() else {
                return false;
            };
            if meta.is_dir() {
                let path = entry.path();
                if !is_build_artifact(&path) && !excludes.contains(&path) {
                    stack.push(path);
                }
            } else if meta.modified().map_or(true, |m| m > cutoff) {
                return false;
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::time::Duration;

    const DAY: Duration = Duration::from_hours(24);

    fn write_aged(path: &Path, age: Duration) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = File::create(path).unwrap();
        file.set_modified(SystemTime::now() - age).unwrap();
    }

    fn none() -> Excludes {
        Excludes::builtin(Path::new("/nowhere"))
    }

    #[test]
    fn recent_files_inside_excludes_dont_count() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path();
        write_aged(&p.join("Cargo.toml"), DAY * 40);
        write_aged(&p.join("synced/new.txt"), Duration::ZERO);
        let mut excludes = none();
        excludes.add(p.join("synced"));
        assert!(is_dormant(p, &excludes, cutoff(30)));
        assert!(!is_dormant(p, &none(), cutoff(30)));
    }

    fn cutoff(days: u32) -> SystemTime {
        SystemTime::now() - DAY * days
    }

    #[test]
    fn old_files_only_is_dormant() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path();
        write_aged(&p.join("Cargo.toml"), DAY * 40);
        write_aged(&p.join("src/main.rs"), DAY * 31);
        assert!(is_dormant(p, &none(), cutoff(30)));
    }

    #[test]
    fn a_recent_file_anywhere_makes_it_active() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path();
        write_aged(&p.join("Cargo.toml"), DAY * 40);
        write_aged(&p.join("src/deep/lib.rs"), DAY * 2);
        assert!(!is_dormant(p, &none(), cutoff(30)));
        assert!(is_dormant(p, &none(), SystemTime::now() - DAY));
    }

    #[test]
    fn recent_files_inside_build_artifacts_dont_count() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path();
        write_aged(&p.join("Cargo.toml"), DAY * 40);
        write_aged(&p.join("target/debug/app"), Duration::ZERO);
        write_aged(&p.join("web/package.json"), DAY * 40);
        write_aged(&p.join("web/node_modules/x/i.js"), Duration::ZERO);
        assert!(is_dormant(p, &none(), cutoff(30)));
    }

    #[test]
    fn a_target_folder_without_its_marker_counts() {
        let dir = tempfile::TempDir::new().unwrap();
        let p = dir.path();
        write_aged(&p.join("package.json"), DAY * 40);
        write_aged(&p.join("target/notes.txt"), Duration::ZERO);
        assert!(!is_dormant(p, &none(), cutoff(30)));
    }
}
