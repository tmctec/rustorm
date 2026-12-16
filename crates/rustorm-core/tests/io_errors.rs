//! Write errors on every OS; tests/io.rs holds the Unix file mode cases.

use std::fs;

use rustorm_core::{write_text, WriteOptions};

/// A write that fails after the path is resolved names the file the user
/// knows. Windows resolves it to a `\\?\` path, which no message shows.
#[test]
fn write_error_shows_no_verbatim_path() {
    let tmp = tempfile::tempdir().unwrap();
    let path = fs::canonicalize(tmp.path()).unwrap().join("config");
    // A directory in the file's place: it resolves, and the rename fails.
    fs::create_dir(&path).unwrap();
    fs::write(path.join("keep"), "").unwrap();
    let plain = path.display().to_string();
    let plain = plain.strip_prefix(r"\\?\").unwrap_or(&plain);

    let err = write_text(plain.as_ref(), "Host a\n", WriteOptions { no_backup: true }).unwrap_err();

    assert_eq!(err.exit_code(), 3);
    let message = err.to_string();
    assert!(
        message.starts_with(&format!("cannot write {plain}: ")),
        "{message}"
    );
    assert!(path.join("keep").exists());
    let left = fs::read_dir(path.parent().unwrap()).unwrap().count();
    assert_eq!(left, 1, "no temp file left behind");
}
