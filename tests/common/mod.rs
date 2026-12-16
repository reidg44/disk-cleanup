//! Helpers shared by the integration tests.

use std::fs;
use std::path::Path;

/// Creates `path` (and its parents) as a file holding `len` bytes.
pub fn write_file(path: &Path, len: usize) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, vec![b'x'; len]).unwrap();
}
