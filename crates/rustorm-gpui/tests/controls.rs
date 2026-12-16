//! The controls every dialog and panel shares with rustorm-gui, driven by
//! clicks and keys and compared on the bytes they write: D43's side-by-side
//! Combine, typed paths, Cleanup's choices, Conflicts by pair, alerts,
//! Tab, undo, scrolling and panel widths.

mod common;

use common::*;
use gpui::{point, px, Modifiers, MouseButton, TestAppContext, VisualTestContext};
use rustorm_core::{HostDecision, Pick};
use rustorm_ui::diff::Take;

const ONE: &str = "Include ~/.ssh/config.d/*\nHost vps\n    HostName vps.example.com\n    User admin\n";
const TWO: &str = "Host vps\n    HostName new.example.com\n    User admin\n    Port 2222\n\nHost e1\n    HostName e1.lan\n";

fn combine_twin() -> Twin {
    Twin::with(&[(".ssh/config", ONE), (".ssh/config.d/extra", TWO)])
}

fn has(cx: &mut VisualTestContext, part: &str) -> bool {
    drawn_all(cx).iter().any(|t| t.contains(part))
}

/// gpg-10 (D43): each conflict offers ◀, + and ▶ per change, Keep and
/// Replace whole, and a Section field per file; every mix writes
/// rustorm-gui's bytes.
// TESTMASTER: id=gpg-10 tier=? parallel=yes
#[gpui::test]
fn gpg_10_side_by_side_controls_write_the_same_bytes(cx: &mut TestAppContext) {
    type Step = (&'static str, fn(&mut rustorm_gui::App));
    let cases: [&[Step]; 5] = [
        &[("item:Use earlier for change 1 of vps", |g| g.combine_take("vps", 0, Take::Earlier))],
        &[("item:Use both for change 2 of vps", |g| g.combine_take("vps", 1, Take::Both))],
        &[
            ("item:Use later for change 1 of vps", |g| g.combine_take("vps", 0, Take::Later)),
            ("item:Use later for change 2 of vps", |g| g.combine_take("vps", 1, Take::Later)),
        ],
        &[("button:Keep vps", |g| g.combine_decide("vps", HostDecision::Keep))],
        &[("button:Replace vps", |g| g.combine_decide("vps", HostDecision::Replace))],
    ];
    cx.update(rustorm_gpui::init);
    for steps in cases {
        let twin = combine_twin();
        let (model, mut gui) = twin.apps();
        let mut cx = cx.clone();
        let (_, cx) = cx.add_window_view(|w, cx| rustorm_gpui::RustormWindow::new(model, w, cx));
        cx.run_until_parked();
        click(cx, "button:Combine…");
        click(cx, "button:check Merge ~/.ssh/config.d/extra");
        type_into(cx, "field:Section for ~/.ssh/config", "base");
        gui.open_combine();
        gui.combine_choose(1, true);
        gui.combine_set_section(0, "base");
        assert!(has(cx, "combine:state:vps:undecided"));
        for (control, same) in steps {
            click(cx, control);
            same(&mut gui);
        }
        click(cx, "button:Write");
        assert!(gui.combine_write(), "{steps:?}", steps = steps.iter().map(|s| s.0).collect::<Vec<_>>());
        twin.assert_same();
    }
}

/// gpg-10: a path typed in Add a file and in Another file reaches the
/// dialog; the base stays untouched; Merged text folds away.
// TESTMASTER: id=gpg-10 tier=? parallel=yes
#[gpui::test]
fn gpg_10_typed_paths_and_output_file(cx: &mut TestAppContext) {
    let twin = Twin::with(&[(".ssh/config", "Host a\n    HostName a.lan\n"), ("old/config", "Host b\n    HostName b.lan\n")]);
    let (model, mut gui) = twin.apps();
    let (_, cx) = open(cx, model);
    click(cx, "button:Combine…");
    type_into(cx, "field:File to add", "~/nope");
    press(cx, "enter");
    assert!(has(cx, "no such file"));
    type_into(cx, "field:File to add", "~/old/config");
    click(cx, "button:combine Add");
    click(cx, "button:radio output other");
    type_into(cx, "field:Output file", "~/.ssh/merged");
    assert!(shown(cx, "button:Merged text"));
    click(cx, "button:Merged text");
    click(cx, "button:Write");
    gui.open_combine();
    gui.combine_add_path("~/old/config");
    gui.combine_set_output(Some("~/.ssh/merged"));
    assert!(gui.combine_write());
    twin.assert_same();
    assert!(twin.a.path().join(".ssh/merged").exists());
}

/// gpg-11: a same-name set that needs a person offers Use per definition;
/// the choice becomes the finding's resolution and writes rustorm-gui's
/// bytes.
// TESTMASTER: id=gpg-11 tier=? parallel=yes
#[gpui::test]
fn gpg_11_cleanup_choice_matches_egui(cx: &mut TestAppContext) {
    let twin = Twin::with(&[
        (".ssh/config", "Include ~/.ssh/config.d/*\n"),
        (".ssh/config.d/one", "Host vps\n    HostName vps.example.com\n    User admin\n"),
        (".ssh/config.d/two", "Host vps\n    HostName vps.example.com\n    User travis\n"),
    ]);
    let (model, mut gui) = twin.apps();
    let (_, cx) = open(cx, model);
    click(cx, "button:Cleanup…");
    assert!(has(cx, "cleanup:need:vps"));
    click(cx, "button:Use ~/.ssh/config.d/two:1 for vps");
    assert!(!has(cx, "cleanup:need:vps"));
    click(cx, "button:Apply all");
    gui.open_cleanup();
    let item = gui.cleanup().unwrap().auto().need_you()[0];
    gui.state_choose(item, 1);
    assert!(gui.cleanup_apply_all());
    twin.assert_same();
    let all: String = snapshot(twin.a.path()).iter().filter(|(p, _)| !p.to_string_lossy().ends_with('~')).map(|(_, b)| String::from_utf8_lossy(b).to_string()).collect();
    assert!(all.contains("User travis") && !all.contains("User admin"), "{all}");
}

/// rustorm-gui's Use button in Cleanup.
trait Choose {
    fn state_choose(&mut self, item: usize, side: usize);
}

impl Choose for rustorm_gui::App {
    fn state_choose(&mut self, item: usize, side: usize) {
        self.cleanup_action(rustorm_ui::app::CleanupAction::Choose(item, side));
    }
}

/// gpg-9: by pair: Keep live writes nothing, the per-key chooser and Take
/// copy write rustorm-gui's bytes, and Retire moves the copy file.
// TESTMASTER: id=gpg-9 tier=? parallel=yes
#[gpui::test]
fn gpg_9_conflicts_by_pair_match_egui(cx: &mut TestAppContext) {
    use rustorm_ui::app::ConflictAction as A;
    let twin = Twin::with(&[
        (".ssh/config", "Include ~/.ssh/config.d/*\n"),
        (".ssh/config.d/a", "Host h1\n    HostName h1.lan\n    User one\n\nHost h2\n    HostName h2.lan\n    User one\n\nHost h3\n    HostName h3.lan\n    User one\n"),
        (".ssh/config.d/b", "Host h1\n    HostName h1.lan\n    User two\n\nHost h2\n    HostName other.lan\n    User two\n\nHost h3\n    HostName h3.lan\n    User two\n"),
    ]);
    let (model, mut gui) = twin.apps();
    let (_, cx) = open(cx, model);
    let before = snapshot(twin.a.path());
    click(cx, "button:Conflicts…");
    gui.open_conflicts();
    click(cx, "item:pair-0");
    gui.conflict_action(A::Select(0));
    click(cx, "button:Keep live");
    gui.conflict_action(A::KeepLive);
    assert_eq!(snapshot(twin.a.path()), before);
    assert!(has(cx, ":kept live"));
    click(cx, "item:pair-1");
    gui.conflict_action(A::Select(1));
    click(cx, "button:User live");
    click(cx, "button:HostName copy");
    let keys: Vec<String> = gui.conflicts().unwrap().selected().unwrap().keys.iter().map(|k| k.key.clone()).collect();
    for (key, pick) in [("User", Pick::Live), ("HostName", Pick::Copy)] {
        gui.conflict_action(A::Pick(keys.iter().position(|k| k == key).unwrap(), pick));
    }
    click(cx, "button:Apply keys");
    gui.conflict_action(A::ApplyKeys);
    twin.assert_same();
    assert!(std::fs::read_to_string(twin.a.path().join(".ssh/config.d/a")).unwrap().contains("HostName other.lan\n    User one"));
    let last = gui.conflicts().unwrap().report().items.iter().position(|p| p.name == "h3").unwrap();
    click(cx, sel(format!("item:pair-{last}")));
    gui.conflict_action(A::Select(last));
    click(cx, "button:Take copy");
    gui.conflict_action(A::TakeCopy);
    twin.assert_same();
    click(cx, "button:Retire b");
    assert!(shown(cx, "dialog:Retire ~/.ssh/config.d/b?"));
    click(cx, "button:Retire");
    gui.conflict_action(A::AskRetire);
    gui.conflict_action(A::Retire);
    twin.assert_same();
    assert_eq!(twin.a.path().join(".ssh/retired").exists(), twin.b.path().join(".ssh/retired").exists());
}

/// gpg-13: while an alert is open the keys go to it, not to the field
/// behind it; Return takes Cancel; keys in a field never reach the table.
// TESTMASTER: id=gpg-13 tier=? parallel=yes
#[gpui::test]
fn gpg_13_keys_go_to_the_front(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let before = snapshot(twin.a.path());
    let (model, _) = twin.apps();
    let (view, cx) = open(cx, model);
    click(cx, "row:web");
    click(cx, "button:Delete…");
    press(cx, "enter");
    assert!(!shown(cx, "dialog:Delete host web?"));
    click(cx, "field:filter all");
    cx.simulate_input("we");
    let selected = |cx: &mut VisualTestContext| cx.read(|cx| view.read(cx).model.selected().map(str::to_string));
    press(cx, "down up delete cmd-backspace");
    assert_eq!(selected(cx), Some("web".into()));
    assert!(!has(cx, "dialog:"));
    press(cx, "cmd-e");
    click(cx, "editor");
    cx.simulate_input("# draft\n");
    assert!(!cx.simulate_close());
    let text = cx.read(|cx| view.read(cx).editor.read(cx).text().to_string());
    cx.simulate_input("lost");
    assert_eq!(cx.read(|cx| view.read(cx).editor.read(cx).text().to_string()), text);
    assert_eq!(snapshot(twin.a.path()), before);
}

/// gpg-14: unsaved text in two files closes through one alert listing
/// both; Save All writes both and closes.
// TESTMASTER: id=gpg-14 tier=? parallel=yes
#[gpui::test]
fn gpg_14_close_saves_every_file(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, mut gui) = twin.apps();
    let (view, cx) = open(cx, model);
    press(cx, "cmd-e");
    for i in [0, 1] {
        click(cx, "button:editor file");
        click(cx, sel(format!("button:editor-file-{i}")));
        click(cx, "editor");
        press(cx, "cmd-up");
        cx.simulate_input("# é note\n");
        gui.select_file(i);
        let text = format!("# é note\n{}", gui.editor_text());
        gui.set_editor_text(text);
    }
    assert!(!cx.simulate_close());
    assert!(shown(cx, "dialog:Save changes to 2 files?"));
    click(cx, "button:Save All");
    gui.close();
    assert!(gui.close_saving());
    twin.assert_same();
    assert!(cx.read(|cx| view.read(cx).model.is_closing()));
}

/// gpg-6: undo steps back over a typed word, a paste and a completion,
/// and redo returns them.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_undo_and_redo(cx: &mut TestAppContext) {
    let twin = Twin::with(&[(".ssh/config", "Host a\n")]);
    let (model, _) = twin.apps();
    let (view, cx) = open(cx, model);
    let text = |cx: &mut VisualTestContext| cx.read(|cx| view.read(cx).editor.read(cx).text().to_string());
    press(cx, "cmd-e");
    click(cx, "editor");
    press(cx, "cmd-down tab p o r space");
    assert_eq!(text(cx), "Host a\n    Port 22");
    press(cx, "cmd-z");
    assert_eq!(text(cx), "Host a\n    por");
    press(cx, "cmd-z");
    assert_eq!(text(cx), "Host a\n    ");
    press(cx, "cmd-shift-z cmd-shift-z");
    assert_eq!(text(cx), "Host a\n    Port 22");
    press(cx, "alt-backspace alt-backspace");
    assert_eq!(text(cx), "Host a\n    ");
    press(cx, "cmd-z cmd-z cmd-z cmd-z cmd-z cmd-z cmd-z");
    assert_eq!(text(cx), "Host a\n");
}

/// gpg-6: the editor scrolls to keep the cursor in view.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_editor_follows_the_cursor(cx: &mut TestAppContext) {
    let config: String = (0..200).map(|i| format!("Host h{i:03}\n    HostName h{i}.lan\n\n")).collect();
    let twin = Twin::with(&[(".ssh/config", &config)]);
    let (model, _) = twin.apps();
    let (view, cx) = open(cx, model);
    let y = |cx: &mut VisualTestContext| cx.read(|cx| view.read(cx).editor_scroll_y());
    press(cx, "cmd-e");
    click(cx, "editor");
    assert_eq!(y(cx), px(0.));
    press(cx, "cmd-down");
    cx.run_until_parked();
    assert!(y(cx) < px(-9000.), "{:?}", y(cx));
    press(cx, "cmd-up");
    cx.run_until_parked();
    assert_eq!(y(cx), px(0.));
}

/// gpg-18: Tab and Shift+Tab walk the form's fields, the panel edges
/// drag, and the controls carry rustorm-gui's hover texts.
// TESTMASTER: id=gpg-18 tier=? parallel=yes
#[gpui::test]
fn gpg_18_tab_order_panel_edges_and_hover_texts(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, gui) = twin.apps();
    let (view, cx) = open(cx, model);
    click(cx, "button:Add Host");
    type_into(cx, "field:Name", "n1");
    press(cx, "tab");
    cx.run_until_parked();
    cx.simulate_input("u@n1.lan");
    press(cx, "shift-tab");
    cx.run_until_parked();
    cx.simulate_input("n2");
    let form = cx.read(|cx| view.read(cx).model.form().cloned().unwrap());
    assert_eq!((form.name.as_str(), form.uri.as_str()), ("n2", "u@n1.lan"));
    for (edge, dx) in [("resize:sidebar", 60.), ("resize:detail", -60.)] {
        let at = cx.debug_bounds(edge).unwrap().center();
        let to = at + point(px(dx), px(0.));
        cx.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        let moved = cx.debug_bounds(edge).unwrap().center().x - at.x;
        assert!((moved / px(dx) - 1.).abs() < 0.1, "{edge} moved {moved:?}");
    }
    for text in [gui.conflict_summary(), gui.cleanup_summary(), "Select a section first", "Merge two or more config files into one", "~/.ssh/config.d/vps"] {
        assert!(shown(cx, sel(format!("tip:{text}"))), "{text}");
    }
    click(cx, "button:Cleanup…");
    assert!(shown(cx, "tip:Open a TCP connection to each definition's port; no data is sent"));
}

/// gpg-18: rows keep their height when a dialog or the form is fuller
/// than its space; the container scrolls instead.
// TESTMASTER: id=gpg-18 tier=? parallel=yes
#[gpui::test]
fn gpg_18_full_containers_scroll_and_keep_row_heights(cx: &mut TestAppContext) {
    let many: String = (0..60).map(|i| format!("Host h{i}\n    HostName h{i}.lan\n\n")).collect();
    let twin = Twin::with(&[(".ssh/config", ONE), (".ssh/config.d/extra", TWO), (".ssh/config.d/many", &many)]);
    let (model, _) = twin.apps();
    let (_, cx) = open(cx, model);
    click(cx, "row:vps");
    click(cx, "button:All settings");
    click(cx, "item:show-all");
    let name = cx.debug_bounds("field:Name").unwrap().size.height;
    assert!(name >= px(18.), "{name:?}");
    click(cx, "button:Combine…");
    click(cx, "button:check Merge ~/.ssh/config.d/extra");
    click(cx, "button:check Merge ~/.ssh/config.d/many");
    let tops: Vec<_> = (0..4).map(|i| cx.debug_bounds(sel(format!("merged:{i}"))).unwrap()).collect();
    for pair in tops.windows(2) {
        assert!(pair[1].top() - pair[0].top() >= px(14.), "{pair:?}");
        assert!(pair[0].size.height >= px(14.), "{pair:?}");
    }
}
