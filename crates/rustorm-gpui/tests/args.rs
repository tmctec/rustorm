//! `--config` and the command line (gpg-16).

use std::path::Path;
use std::process::Command;

/// The binary with `home` as its home and config directories on every OS,
/// so a run never reads or writes the real profile.
fn gpui(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_rustorm-gpui"));
    c.env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home.join("AppData"))
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env_remove("RUSTORM_CONFIG");
    c
}

fn env(home: &Path) -> rustorm_core::Env {
    rustorm_core::Env {
        user: None,
        home: Some(home.to_path_buf()),
    }
}

/// gpg-16: an unknown flag prints rustorm-gui's message and usage with the
/// binary's own name, exit 2; `--config` without a FILE says so, exit 2.
// TESTMASTER: id=gpg-16 tier=? parallel=yes
#[test]
fn gpg_16_bad_arguments_match_rustorm_gui() {
    let home = tempfile::tempdir().unwrap();
    let out = gpui(home.path()).arg("--bogus").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.starts_with("error: unexpected argument --bogus\n\nusage: rustorm-gpui [--config <FILE>] [--no-backup]\n"), "{err}");
    let out = gpui(home.path()).arg("--config").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8(out.stderr).unwrap().starts_with("error: --config needs a FILE\n"));
}

/// gpg-16: --help and --version print and exit 0.
// TESTMASTER: id=gpg-16 tier=? parallel=yes
#[test]
fn gpg_16_help_and_version() {
    let home = tempfile::tempdir().unwrap();
    let out = gpui(home.path()).arg("--help").output().unwrap();
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("-c, --config <FILE>") && text.contains("--no-backup"));
    let out = gpui(home.path()).arg("-V").output().unwrap();
    assert_eq!(String::from_utf8(out.stdout).unwrap(), format!("rustorm-gpui {}\n", rustorm_core::version()));
}

/// gpg-16: a missing FILE opens as an empty config and creates nothing,
/// as rustorm-gui does (the model both binaries build).
// TESTMASTER: id=gpg-16 tier=? parallel=yes
#[test]
fn gpg_16_missing_file_opens_empty() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nope/config");
    let gui = rustorm_gui::App::with_env(&path, env(dir.path())).unwrap();
    let gpui = rustorm_gpui::model::App::with_env(&path, env(dir.path())).unwrap();
    assert_eq!(gui.rows().len(), 0);
    assert_eq!(gpui.rows().len(), 0);
    assert_eq!(gui.title(), gpui.title());
    assert!(!path.exists());
}

/// gpg-16: an existing FILE opens with its hosts.
// TESTMASTER: id=gpg-16 tier=? parallel=yes
#[test]
fn gpg_16_existing_file_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config");
    std::fs::write(&path, "Host a\n    HostName a.example.com\n").unwrap();
    let gpui = rustorm_gpui::model::App::with_env(&path, env(dir.path())).unwrap();
    assert_eq!(gpui.visible_names(), vec!["a".to_string()]);
}
