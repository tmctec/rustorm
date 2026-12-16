//! The window shell on gpui's test platform: it opens, draws the sidebar,
//! tabs and status bar, and reads a missing config as empty (gpg-16).

mod common;

use common::*;
use gpui::TestAppContext;
use rustorm_gpui::model::App;

/// gpg-16 (missing FILE): the window opens on an empty workspace, reads
/// "no hosts yet", and creates nothing.
// TESTMASTER: id=gpg-16 tier=? parallel=yes
#[gpui::test]
fn gpg_16_missing_config_opens_empty_window(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing/config");
    let model = App::with_env(&path, env(Some(dir.path()))).unwrap();
    let (_view, cx) = open(cx, model);
    assert!(shown(cx, "sidebar:All hosts  0"));
    assert!(shown(cx, "empty:no hosts yet"));
    assert!(shown(cx, "button:Add Host"));
    assert!(shown(cx, "status:saved:saved"));
    assert_eq!(cx.window_title().unwrap(), format!("rustorm — {}", path.display()));
    assert!(!path.exists());
}
