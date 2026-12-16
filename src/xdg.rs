//! XDG base folders, used on macOS and Linux alike.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// The folder an `XDG_*_HOME` variable names when it holds an absolute path,
/// otherwise `home` joined with `default` (for example `.config`).
#[must_use]
pub fn base_dir(home: &Path, var: Option<&OsStr>, default: &str) -> PathBuf {
    var.map(Path::new)
        .filter(|p| p.is_absolute())
        .map_or_else(|| home.join(default), Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_var_wins_else_default_under_home() {
        let home = Path::new("/home/u");
        assert_eq!(
            base_dir(home, None, ".config"),
            PathBuf::from("/home/u/.config")
        );
        assert_eq!(
            base_dir(home, Some(OsStr::new("")), ".config"),
            PathBuf::from("/home/u/.config")
        );
        assert_eq!(
            base_dir(home, Some(OsStr::new("rel")), ".config"),
            PathBuf::from("/home/u/.config")
        );
        assert_eq!(
            base_dir(home, Some(OsStr::new("/x")), ".config"),
            PathBuf::from("/x")
        );
    }
}
