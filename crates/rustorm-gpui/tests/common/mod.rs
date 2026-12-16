//! Shared harness for the rustorm-gpui suite: opens the window on gpui's
//! headless test platform and drives it through rendered elements.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use gpui::{point, px, Entity, Modifiers, TestAppContext, VisualTestContext};
use rustorm_core::Env;
use rustorm_gpui::model::App;
use rustorm_gpui::RustormWindow;

/// The environment every test uses: `$USER` unset, home `home`.
pub fn env(home: Option<&Path>) -> Env {
    Env {
        user: None,
        home: home.map(Path::to_path_buf),
    }
}

/// Opens the window over `model` and draws its first frame.
pub fn open(cx: &mut TestAppContext, model: App) -> (Entity<RustormWindow>, &mut VisualTestContext) {
    cx.update(rustorm_gpui::init);
    let (view, vcx) = cx.add_window_view(|window, cx| RustormWindow::new(model, window, cx));
    vcx.run_until_parked();
    (view, vcx)
}

/// The window's root view.
pub fn root(cx: &mut VisualTestContext) -> Entity<RustormWindow> {
    cx.update(|window, _| window.root::<RustormWindow>().flatten().unwrap())
}

/// True when the last frame drew an element tagged `selector`.
pub fn shown(cx: &mut VisualTestContext, selector: &'static str) -> bool {
    let v = root(cx);
    cx.read(|cx| v.read(cx).drawn(selector))
}

/// Every selector the last frame drew, for failure messages.
pub fn drawn_all(cx: &mut VisualTestContext) -> Vec<String> {
    let v = root(cx);
    cx.read(|cx| v.read(cx).drawn_all())
}

/// Clicks the element tagged `selector`; panics when it is not drawn.
pub fn click(cx: &mut VisualTestContext, selector: &'static str) {
    assert!(shown(cx, selector), "{selector} is not drawn; drawn: {:?}", drawn_all(cx));
    let b = cx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is not drawn"));
    cx.simulate_click(b.center(), Modifiers::none());
    cx.run_until_parked();
}

/// Presses `keys`, written as on a Mac; elsewhere each becomes the key
/// Linux and Windows bind for it.
pub fn press(cx: &mut VisualTestContext, keys: &str) {
    if cfg!(target_os = "macos") {
        cx.simulate_keystrokes(keys);
    } else {
        let keys = keys
            .replace("cmd-up", "ctrl-home")
            .replace("cmd-down", "ctrl-end")
            .replace("alt-backspace", "ctrl-backspace")
            .replace("cmd-", "ctrl-");
        cx.simulate_keystrokes(&keys);
    }
}

/// Clicks into the field tagged `selector` and types `text` after
/// selecting what it holds.
pub fn type_into(cx: &mut VisualTestContext, selector: &'static str, text: &str) {
    click(cx, selector);
    press(cx, "cmd-a");
    cx.simulate_input(text);
    cx.run_until_parked();
}

/// Leaks `s` so a computed selector can be queried.
pub fn sel(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// A temporary home with `.ssh/` files written from `(relative path, text)`.
pub fn home(files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    for (rel, text) in files {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, text).unwrap();
    }
    let root = dir.path().join(".ssh/config");
    (dir, root)
}

/// Moves the mouse away and back, so hover state is fresh.
pub fn settle(cx: &mut VisualTestContext) {
    cx.simulate_mouse_move(point(px(1.), px(1.)), None, Modifiers::none());
    cx.run_until_parked();
}

/// The coati duplicate fixture (docs/cli.md cleanup example) with a
/// section, metadata and an alias: a root including `config.d/*` and two
/// included files that both define `vps`.
pub const ROOT: &str = "Include ~/.ssh/config.d/*\n\nHost nas\n    HostName 192.168.1.10\n    User travis\n\nHost web\n    HostName web.example.com\n    User deploy\n\nHost web-prod\n    HostName web.example.com\n    User deploy\n\nHost nas\n    HostName 192.168.1.10\n\nHost *\n    ServerAliveInterval 30\n";
pub const VPS: &str = "# location: austin\n# tags: prod, db\nHost vps v\n    HostName vps.example.com\n    User admin\n";
pub const VPS_BAK: &str = "Host vps\n    HostName vps.example.com\n    User travis\n";

/// Two identical homes holding the coati fixture: one for rustorm-gpui,
/// one for rustorm-gui.
pub struct Twin {
    pub a: tempfile::TempDir,
    pub b: tempfile::TempDir,
}

impl Twin {
    pub fn new() -> Twin {
        Twin::with(&[(".ssh/config", ROOT), (".ssh/config.d/vps", VPS), (".ssh/config.d/vps.bak", VPS_BAK)])
    }

    pub fn with(files: &[(&str, &str)]) -> Twin {
        let (a, _) = home(files);
        let (b, _) = home(files);
        Twin { a, b }
    }

    /// The root config of home `a` (gpui) or `b` (egui).
    pub fn root(&self, gpui: bool) -> PathBuf {
        let d = if gpui { &self.a } else { &self.b };
        d.path().join(".ssh/config")
    }

    /// The gpui model and the egui app over their homes.
    pub fn apps(&self) -> (App, rustorm_gui::App) {
        let a = App::with_env(self.root(true), env(Some(self.a.path()))).unwrap();
        let b = rustorm_gui::App::with_env(self.root(false), env(Some(self.b.path()))).unwrap();
        (a, b)
    }

    /// Asserts both homes hold the same files with the same bytes.
    pub fn assert_same(&self) {
        assert_eq!(snapshot(self.a.path()), snapshot(self.b.path()));
    }
}

/// Every file under `dir`, relative, with its bytes.
pub fn snapshot(dir: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut std::collections::BTreeMap<PathBuf, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(base, &p, out);
            } else {
                out.insert(p.strip_prefix(base).unwrap().to_path_buf(), std::fs::read(&p).unwrap());
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(dir, dir, &mut out);
    out
}

/// Every file's modification time under `dir`.
pub fn mtimes(dir: &Path) -> Vec<(PathBuf, std::time::SystemTime)> {
    snapshot(dir)
        .keys()
        .map(|p| (p.clone(), std::fs::metadata(dir.join(p)).unwrap().modified().unwrap()))
        .collect()
}

/// The names of the host rows the table drew, in table order.
pub fn drawn_rows(cx: &mut VisualTestContext, _view: &Entity<RustormWindow>) -> Vec<String> {
    let mut rows: Vec<String> = drawn_all(cx)
        .into_iter()
        .filter(|s| s.starts_with("rowix:"))
        .collect();
    rows.sort();
    rows.into_iter()
        .map(|s| s.splitn(3, ':').nth(2).unwrap().to_string())
        .collect()
}
