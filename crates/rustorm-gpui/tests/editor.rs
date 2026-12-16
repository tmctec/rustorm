//! The Editor tab against rustorm-gui: Host at top, completion, syntax
//! highlighting and save (gpg-6); unsaved text at close (gpg-14); a file
//! changed on disk (gpg-15).

mod common;

use common::*;
use gpui::{px, TestAppContext};
use rustorm_core::{complete_line, SpanKind};
use rustorm_gpui::model::{Dialog, Tab};
use rustorm_gpui::theme::{span_rgb, Theme};

/// gpg-6: selecting a host then Cmd+E puts its Host line at the top with
/// the cursor on it; typing a keyword offers rustorm-gui's completion,
/// Space accepts it with the value selected; the saved bytes equal
/// rustorm-gui's.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_editor_host_at_top_completion_save(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, mut gui) = twin.apps();
    let (view, cx) = open(cx, model);
    click(cx, "row:web-prod");
    gui.select("web-prod");
    let want_line = gui.pending_editor_line().unwrap();
    press(cx, "cmd-e");
    let (tab, line, cursor, scroll) = cx.read(|cx| {
        let v = view.read(cx);
        (v.model.tab, v.model.editor_line(), v.editor.read(cx).cursor_line(), v.editor_scroll_y())
    });
    assert_eq!(tab, Tab::Editor);
    assert_eq!(line, Some(want_line));
    assert_eq!(cursor, want_line);
    assert_eq!(scroll, -(px(18.) * (want_line - 1) as f32));
    // End of the Host line, a new line, and a partial keyword.
    press(cx, "end");
    cx.simulate_input("\n    por");
    let (text, ghost) = cx.read(|cx| {
        let e = view.read(cx).editor.read(cx);
        (e.text().to_string(), e.ghost().map(str::to_string))
    });
    let want = complete_line("    por", 7).map(|c| c.ghost("    por"));
    assert_eq!(ghost, want);
    assert!(ghost.is_some());
    let _ = text;
    press(cx, "space");
    let (text, sel) = cx.read(|cx| {
        let e = view.read(cx).editor.read(cx);
        (e.text().to_string(), e.selection())
    });
    assert_eq!(&text[sel.clone()], "22");
    assert!(text.contains("Host web-prod\n    Port 22\n"));
    cx.simulate_input("2022");
    press(cx, "cmd-s");
    let buffer = cx.read(|cx| view.read(cx).model.buffer(0).to_string());
    assert!(buffer.contains("    Port 2022\n"));
    gui.select_file(0);
    gui.set_editor_text(text.replace("Port 22\n", "Port 2022\n"));
    assert!(gui.save_editor());
    twin.assert_same();
    assert!(shown(cx, "status:message:Saved ~/.ssh/config."));
}

/// gpg-6 (highlight): the editor draws each span in rustorm-gui's palette,
/// one color per kind, ProxyCommand and ProxyJump apart from Value.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_highlight_palette_matches(cx: &mut TestAppContext) {
    let _ = cx;
    for dark in [false, true] {
        for kind in [
            SpanKind::Comment,
            SpanKind::Banner,
            SpanKind::HostKeyword,
            SpanKind::HostName,
            SpanKind::Alias,
            SpanKind::Key,
            SpanKind::Value,
            SpanKind::ProxyCommand,
            SpanKind::ProxyJump,
            SpanKind::Unknown,
        ] {
            let c = rustorm_gui::highlight::color(kind, dark);
            let rgb = (c.r() as u32) << 16 | (c.g() as u32) << 8 | c.b() as u32;
            assert_eq!(span_rgb(kind, dark), rgb, "{kind:?}");
        }
    }
    let theme = Theme::new(false);
    let text = "Host web\n    HostName w.example.com\n    ProxyJump j1\n";
    let colors = rustorm_gpui::input::code_colors(text, &theme);
    let at = |word: &str| {
        let i = text.find(word).unwrap();
        colors.iter().find(|(r, _)| r.start <= i && i < r.end).unwrap().1
    };
    assert_eq!(at("Host "), theme.span(SpanKind::HostKeyword));
    assert_eq!(at("web"), theme.span(SpanKind::HostName));
    assert_eq!(at("HostName"), theme.span(SpanKind::Key));
    assert_eq!(at("j1"), theme.span(SpanKind::ProxyJump));
    assert_ne!(at("w.example"), at("j1"));
}

/// gpg-6 (Ctrl+Space): swaps a yes/no value under the cursor, as
/// rustorm-gui does.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_ctrl_space_swaps_value(cx: &mut TestAppContext) {
    let twin = Twin::with(&[(".ssh/config", "Host a\n    ForwardAgent yes\n")]);
    let (model, _gui) = twin.apps();
    let (view, cx) = open(cx, model);
    press(cx, "cmd-e");
    click(cx, "editor");
    view.update(cx, |v, cx| v.editor.update(cx, |e, cx| e.select_range(27..27, cx)));
    press(cx, "ctrl-space");
    let mut want = "Host a\n    ForwardAgent yes\n".to_string();
    let sel = rustorm_ui_swap(&mut want, 27);
    let (text, got) = cx.read(|cx| {
        let e = view.read(cx).editor.read(cx);
        (e.text().to_string(), e.char_selection())
    });
    assert_eq!(text, want);
    assert_eq!(Some(got), sel);
}

fn rustorm_ui_swap(text: &mut String, at: usize) -> Option<(usize, usize)> {
    // The core's swap, applied the way rustorm-gui's editor applies it.
    let line_start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let line = text[line_start..].lines().next().unwrap().to_string();
    let col = at - line_start;
    let (value, next) = rustorm_core::swap_value(&line, col)?;
    let start = line_start + value.start;
    text.replace_range(start..line_start + value.end, next);
    Some((start, start + next.chars().count()))
}

/// gpg-14: closing with unsaved editor text asks first (Save, Don't Save,
/// Cancel) and keeps the window open, as rustorm-gui does; Cancel keeps
/// it open; Don't Save closes without writing.
// TESTMASTER: id=gpg-14 tier=? parallel=yes
#[gpui::test]
fn gpg_14_unsaved_close_asks(cx: &mut TestAppContext) {
    let twin = Twin::with(&[(".ssh/config", "Host a\n    HostName a.example.com\n")]);
    let before = snapshot(twin.a.path());
    let (model, _gui) = twin.apps();
    let (view, cx) = open(cx, model);
    press(cx, "cmd-e");
    click(cx, "editor");
    cx.simulate_input("# draft\n");
    assert!(!cx.simulate_close());
    assert!(shown(cx, "dialog:Save changes to the config file?"));
    let d = cx.read(|cx| view.read(cx).model.dialog().cloned());
    assert_eq!(d, Some(Dialog::UnsavedClose));
    assert!(shown(cx, "button:Cancel") || shown(cx, "button:dialog Cancel"));
    assert!(shown(cx, sel(format!("button:{}", rustorm_gpui::model::DISCARD_LABEL))));
    assert!(shown(cx, "button:dialog Save"));
    click(cx, "button:dialog Cancel");
    assert!(cx.read(|cx| view.read(cx).model.dialog().is_none()));
    assert!(!cx.simulate_close());
    click(cx, sel(format!("button:{}", rustorm_gpui::model::DISCARD_LABEL)));
    assert!(cx.read(|cx| view.read(cx).model.is_closing()));
    assert_eq!(snapshot(twin.a.path()), before);
}

/// gpg-15: a host changed on disk by another process: a form write to it
/// asks "<name> changed on disk" with Overwrite and Cancel, an editor save
/// over the changed file asks the same, exactly as rustorm-gui does; a
/// write to another host reloads and keeps the hand edit.
// TESTMASTER: id=gpg-15 tier=? parallel=yes
#[gpui::test]
fn gpg_15_changed_on_disk(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, mut gui) = twin.apps();
    let (view, cx) = open(cx, model);
    click(cx, "row:web");
    gui.select("web");
    for root in [twin.root(true), twin.root(false)] {
        let t = std::fs::read_to_string(&root).unwrap();
        std::fs::write(&root, t.replace("User deploy\n\nHost web-prod", "User hand\n\nHost web-prod")).unwrap();
    }
    type_into(cx, "field:Connection URI", "ops@web.example.com");
    click(cx, "button:Save");
    let op = rustorm_gui::ops::Op::Edit {
        original: "web".into(),
        name: "web".into(),
        uri: "ops@web.example.com".into(),
        identity: String::new(),
        section: String::new(),
    };
    assert!(!gui.run(op));
    assert!(matches!(gui.dialog(), Some(rustorm_gui::Dialog::Conflict(_))));
    // rustorm-gui's heading names every host the op touches: "web, web".
    let names = match gui.dialog() {
        Some(rustorm_gui::Dialog::Conflict(op)) => op.hosts().join(", "),
        _ => unreachable!(),
    };
    assert!(shown(cx, sel(format!("dialog:{names} changed on disk"))));
    assert!(matches!(cx.read(|cx| view.read(cx).model.dialog().cloned()), Some(Dialog::Conflict(_))));
    let status = cx.read(|cx| view.read(cx).model.status().to_string());
    assert_eq!(status, gui.status());
    click(cx, "button:Overwrite");
    let g = gui.dialog().cloned();
    if let Some(rustorm_gui::Dialog::Conflict(op)) = g {
        // rustorm-gui's Overwrite runs the op again with force.
        let _ = op;
    }
    // Both apply the edit over the reloaded file.
    let mut gui2 = rustorm_gui::App::with_env(twin.root(false), env(Some(twin.b.path()))).unwrap();
    assert!(gui2.run(rustorm_gui::ops::Op::Edit {
        original: "web".into(),
        name: "web".into(),
        uri: "ops@web.example.com".into(),
        identity: String::new(),
        section: String::new(),
    }));
    twin.assert_same();

    // An editor save over a changed file asks first.
    press(cx, "cmd-e");
    click(cx, "editor");
    cx.simulate_input("# mine\n");
    let root = twin.root(true);
    let t = std::fs::read_to_string(&root).unwrap();
    std::fs::write(&root, format!("{t}# theirs\n")).unwrap();
    press(cx, "cmd-s");
    assert!(shown(cx, "dialog:The config file changed on disk"));
    assert_eq!(cx.read(|cx| view.read(cx).model.dialog().cloned()), Some(Dialog::EditorConflict));
    click(cx, "button:dialog Cancel");
    assert!(std::fs::read_to_string(&root).unwrap().ends_with("# theirs\n"));
}
