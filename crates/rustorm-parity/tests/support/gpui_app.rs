//! rustorm-gpui on gpui's headless test platform: clicks and keys go
//! through the rendered window, and messages are read from what it drew.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    point, px, size, Bounds, Entity, Modifiers, Pixels, ScrollDelta, ScrollWheelEvent,
    TestAppContext, VisualTestContext,
};
use rustorm_gpui::model::App as Model;
use rustorm_gpui::RustormWindow;

use crate::Fixture;

/// The footer of the Combine dialog stands outside its scrolling body.
const FOOTER: [&str; 2] = ["button:Write", "button:combine Cancel"];

pub struct Gpui {
    cx: VisualTestContext,
    view: Entity<RustormWindow>,
}

impl Gpui {
    /// The window over `f`, tall enough for every settings row.
    pub fn new(f: &Fixture) -> Gpui {
        let model = Model::with_env(&f.root, f.env()).unwrap();
        let mut cx = TestAppContext::single();
        cx.update(rustorm_gpui::init);
        let window = cx.add_window(|window, cx| RustormWindow::new(model, window, cx));
        let view = window.root(&mut cx).unwrap();
        let cx = VisualTestContext::from_window(window.into(), &cx);
        cx.simulate_resize(size(px(1500.), px(3000.)));
        cx.run_until_parked();
        Gpui { cx, view }
    }

    /// Reads the window's state.
    pub fn read<R>(&self, f: impl FnOnce(&Model) -> R) -> R {
        self.cx.cx.read(|cx| f(&self.view.read(cx).model))
    }

    pub fn set_prober(&mut self, prober: std::sync::Arc<dyn rustorm_core::Prober>) {
        self.view
            .update(&mut self.cx, |w, _| w.model.set_prober(prober));
    }

    /// The tags of every element the last frame drew.
    pub fn drawn(&self) -> Vec<String> {
        self.cx.cx.read(|cx| self.view.read(cx).drawn_all())
    }

    #[track_caller]
    pub fn assert_drawn(&self, tag: &str) {
        let drawn = self.drawn();
        assert!(drawn.iter().any(|t| t == tag), "no {tag} in {drawn:?}");
    }

    /// What follows `prefix` in the first drawn tag that starts with it.
    pub fn text(&self, prefix: &str) -> Option<String> {
        self.drawn()
            .iter()
            .find_map(|t| t.strip_prefix(prefix).map(str::to_string))
    }

    /// The message on screen: the open dialog's refusal, or the status bar.
    pub fn message(&self) -> String {
        ["conflicts:error:", "combine:error:", "cleanup:error:"]
            .iter()
            .chain(&["status:message:"])
            .find_map(|p| self.text(p))
            .unwrap_or_default()
    }

    #[track_caller]
    fn bounds(&mut self, tag: &str) -> Bounds<Pixels> {
        self.assert_drawn(tag);
        self.cx
            .debug_bounds(String::leak(tag.to_string()))
            .unwrap_or_else(|| panic!("{tag} has no bounds"))
    }

    /// Clicks the element tagged `tag`, scrolling the open dialog to it.
    #[track_caller]
    pub fn click(&mut self, tag: &str) {
        let mut at = self.bounds(tag).center();
        if self.text("dialog-scroll").is_some() && !FOOTER.contains(&tag) {
            let view = self.bounds("dialog-scroll");
            if !view.contains(&at) {
                self.cx.simulate_event(ScrollWheelEvent {
                    position: view.origin + point(px(2.), px(2.)),
                    delta: ScrollDelta::Pixels(point(px(0.), view.center().y - at.y)),
                    ..Default::default()
                });
                at = self.bounds(tag).center();
                assert!(view.contains(&at), "{tag} does not scroll into view");
            }
        }
        self.cx.simulate_click(at, Modifiers::none());
        self.cx.run_until_parked();
    }

    /// Clicks into the field tagged `tag` and replaces its text.
    #[track_caller]
    pub fn type_into(&mut self, tag: &str, text: &str) {
        self.click(tag);
        self.keys("secondary-a");
        self.keys("backspace");
        self.input(text);
    }

    pub fn input(&mut self, text: &str) {
        self.cx.simulate_input(text);
        self.cx.run_until_parked();
    }

    pub fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }

    /// Clicks the row of `host` in the table.
    #[track_caller]
    pub fn select(&mut self, host: &str) {
        self.click(&format!("row:{host}"));
    }

    /// The `nth` row of `key` in the settings form.
    pub fn setting(&self, key: &str, nth: usize) -> usize {
        self.read(|m| {
            let rows = &m.settings().expect("a settings form").rows;
            let mut of_key = (0..rows.len()).filter(|&i| rows[i].spec.key == key);
            of_key
                .nth(nth)
                .unwrap_or_else(|| panic!("no row {nth} of {key}"))
        })
    }

    /// Picks `word` in the drop-down of `key`.
    #[track_caller]
    pub fn choose(&mut self, key: &str, word: &str) {
        let i = self.setting(key, 0);
        self.click(&format!("button:choice-{i}"));
        self.click(&format!("button:choice-{i}-{word}"));
    }

    /// Selects the pair of `host` whose copy is in cypress.bak.
    #[track_caller]
    pub fn pair(&mut self, host: &str) {
        let i = self.read(|m| {
            let pairs = &m.conflicts().expect("the Conflicts dialog").report().items;
            pairs
                .iter()
                .position(|p| p.name == host && p.copy.file.ends_with("cypress.bak"))
                .unwrap()
        });
        self.click(&format!("item:pair-{i}"));
    }

    /// Redraws until `done` holds, at most twenty seconds.
    #[track_caller]
    pub fn wait(&mut self, what: &str, done: impl Fn(&Model) -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            self.cx.run_until_parked();
            if self.read(&done) {
                return;
            }
            assert!(Instant::now() < until, "gpui {what} never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The file the Editor tab shows and the 1-based line of its cursor.
    pub fn editor_at(&mut self) -> (PathBuf, usize) {
        self.keys("secondary-2");
        let editor = self.cx.cx.read(|cx| self.view.read(cx).editor.clone());
        let line = self.cx.cx.read(|cx| editor.read(cx).cursor_line());
        (
            self.read(|m| m.workspace().files[m.current_file()].path.clone()),
            line,
        )
    }
}

impl Drop for Gpui {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            self.cx.quit();
            self.cx.run_until_parked();
        }
    }
}
