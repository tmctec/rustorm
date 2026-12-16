//! The text field as macOS drives it: every NSTextInputClient callback runs
//! the field's `EntityInputHandler`, and a panic there aborts the process,
//! so no click, key, paste, composition or range may panic (gpg-6).

mod common;

use common::*;
use gpui::{ClipboardItem, Entity, EntityInputHandler, TestAppContext, VisualTestContext};
use rustorm_gpui::input::TextInput;

const MIXED: &str = "Host é😀x\n    User 日本\n";

/// Calls `f` on `input` the way the platform's input handler does.
fn with<R>(
    cx: &mut VisualTestContext,
    input: &Entity<TextInput>,
    f: impl FnOnce(&mut TextInput, &mut gpui::Window, &mut gpui::Context<TextInput>) -> R,
) -> R {
    let r = cx.update(|window, cx| input.update(cx, |i, cx| f(i, window, cx)));
    cx.run_until_parked();
    r
}

/// The editor over a config holding `text`, focused.
fn editor<'a>(cx: &'a mut TestAppContext, text: &str) -> (tempfile::TempDir, Entity<TextInput>, &'a mut VisualTestContext) {
    let twin = Twin::with(&[(".ssh/config", text)]);
    let (model, _) = twin.apps();
    let (view, cx) = open(cx, model);
    press(cx, "cmd-e");
    click(cx, "editor");
    let e = cx.read(|cx| view.read(cx).editor.clone());
    (twin.a, e, cx)
}

/// gpg-6: a click on an empty field's placeholder, then typing, lands the
/// text in the field.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_click_empty_field_then_type(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, _) = twin.apps();
    let (view, cx) = open(cx, model);
    let b = cx.debug_bounds("field:filter all").unwrap();
    let at = gpui::point(b.left() + gpui::px(60.), b.center().y);
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.simulate_input("wéb😀");
    assert_eq!(cx.read(|cx| view.read(cx).model.filters.global.clone()), "wéb😀");
}

/// gpg-6: the same click, then Cmd+V, pastes into the field on one line.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_click_empty_field_then_paste(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, _) = twin.apps();
    let (view, cx) = open(cx, model);
    let b = cx.debug_bounds("field:filter all").unwrap();
    let at = gpui::point(b.left() + gpui::px(60.), b.center().y);
    cx.simulate_click(at, gpui::Modifiers::none());
    cx.write_to_clipboard(ClipboardItem::new_string("日本\nb".into()));
    press(cx, "cmd-v");
    assert_eq!(cx.read(|cx| view.read(cx).model.filters.global.clone()), "日本 b");
}

/// gpg-6: composing after non-ASCII text marks the composed text and puts
/// the selection inside it; committing replaces it.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_ime_after_non_ascii_text(cx: &mut TestAppContext) {
    let (_home, e, cx) = editor(cx, MIXED);
    let end = MIXED.len();
    with(cx, &e, |i, _, cx| i.select_range(end..end, cx));
    with(cx, &e, |i, w, cx| i.replace_and_mark_text_in_range(None, "に", Some(1..1), w, cx));
    let len = MIXED.encode_utf16().count();
    assert_eq!(with(cx, &e, |i, w, cx| i.marked_text_range(w, cx)), Some(len..len + 1));
    assert_eq!(with(cx, &e, |i, _, _| i.selection()), end + 3..end + 3);
    with(cx, &e, |i, w, cx| i.replace_and_mark_text_in_range(None, "日本", Some(0..2), w, cx));
    assert_eq!(with(cx, &e, |i, _, _| i.selection()), end..end + 6);
    with(cx, &e, |i, w, cx| i.replace_text_in_range(None, "日本", w, cx));
    assert_eq!(with(cx, &e, |i, _, _| i.text().to_string()), format!("{MIXED}日本"));
    assert_eq!(with(cx, &e, |i, w, cx| i.marked_text_range(w, cx)), None);
}

/// gpg-6: a composition ends when a completion rewrites its line, so the
/// next text goes to the cursor.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_completion_ends_composition(cx: &mut TestAppContext) {
    let (_home, e, cx) = editor(cx, "Host a\n");
    with(cx, &e, |i, _, cx| i.select_range(7..7, cx));
    with(cx, &e, |i, w, cx| i.replace_and_mark_text_in_range(None, "    serveralivei", None, w, cx));
    assert!(with(cx, &e, |i, _, cx| i.accept_completion(cx)));
    assert_eq!(with(cx, &e, |i, w, cx| i.marked_text_range(w, cx)), None);
    with(cx, &e, |i, w, cx| i.replace_text_in_range(None, "9", w, cx));
    let text = with(cx, &e, |i, _, _| i.text().to_string());
    assert_eq!(text, "Host a\n    ServerAliveInterval 9");
}

/// gpg-6: macOS may ask for text outside the buffer or through half an
/// emoji; the field answers none and reports no adjusted range.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_text_for_range_refuses_ranges_it_cannot_return(cx: &mut TestAppContext) {
    let (_home, e, cx) = editor(cx, MIXED);
    let ask = |cx: &mut VisualTestContext, r: std::ops::Range<usize>| {
        with(cx, &e, |i, w, cx| {
            let mut actual = None;
            let text = i.text_for_range(r.clone(), &mut actual, w, cx);
            assert!(actual.is_none() || actual == Some(r));
            text
        })
    };
    assert_eq!(ask(cx, 5..9), Some("é😀x".to_string()));
    assert_eq!(ask(cx, 6..7), None);
    assert_eq!(ask(cx, 0..10_000), None);
    assert_eq!(ask(cx, 10_000..10_001), None);
}

/// gpg-6: no range, in or out of the text, inverted or through half an
/// emoji, panics in any callback, on mixed and on empty text.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
#[allow(clippy::reversed_empty_ranges)]
fn gpg_6_no_range_panics(cx: &mut TestAppContext) {
    let (_home, e, cx) = editor(cx, MIXED);
    let edges = [0, 1, 6, 7, 8, 12, 21, 22, 500, usize::MAX];
    for text in [MIXED, "", "😀"] {
        for a in edges {
            for b in edges {
                let bounds = gpui::Bounds::default();
                with(cx, &e, |i, w, cx| {
                    i.set_text(text, cx);
                    i.text_for_range(a..b, &mut None, w, cx);
                    i.bounds_for_range(a..b, bounds, w, cx);
                    i.select_range(a..b, cx);
                    i.selected_text_range(false, w, cx).unwrap();
                    i.replace_and_mark_text_in_range(Some(a..b), "é😀", Some(a..b), w, cx);
                });
                with(cx, &e, |i, w, cx| {
                    i.marked_text_range(w, cx);
                    i.selected_text_range(false, w, cx).unwrap();
                    i.replace_and_mark_text_in_range(None, "", Some(a..b), w, cx);
                    i.replace_text_in_range(Some(a..b), "ü", w, cx);
                    i.unmark_text(w, cx);
                });
            }
        }
    }
}

/// gpg-6: the index under a point stays inside the text when the text
/// shrank since the last paint, and is 0 on empty text.
// TESTMASTER: id=gpg-6 tier=? parallel=yes
#[gpui::test]
fn gpg_6_point_index_stays_in_text(cx: &mut TestAppContext) {
    let (_home, e, cx) = editor(cx, MIXED);
    let b = cx.debug_bounds("editor").unwrap();
    for text in ["", "é", "😀\n日"] {
        for (x, y) in [(5., 3.), (60., 3.), (60., 21.), (400., 400.)] {
            let p = b.origin + gpui::point(gpui::px(x), gpui::px(y));
            let n = cx.update(|w, cx| {
                e.update(cx, |i, cx| {
                    i.set_text(MIXED, cx);
                    i.set_text(text, cx);
                    i.character_index_for_point(p, w, cx)
                })
            });
            assert!(n.unwrap() <= text.encode_utf16().count(), "{text:?} at {x},{y}: {n:?}");
            cx.run_until_parked();
        }
    }
}
