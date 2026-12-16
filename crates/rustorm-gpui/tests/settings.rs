//! The settings form against rustorm-gui: Filled/All, Add setting, Notes
//! & location, Save settings (gpg-7).

mod common;

use common::*;
use gpui::TestAppContext;
use rustorm_core::SettingsDraft;

/// The draft rustorm-gui builds for `name`, edited as `edit` says, saved
/// through rustorm-gui's Op::Settings.
fn gui_save(gui: &mut rustorm_gui::App, name: &str, edit: impl FnOnce(&mut SettingsDraft)) {
    let ws = gui.workspace();
    let wl = ws.find_host(name).unwrap();
    let defaults = ws.files.iter().find_map(|f| f.config.defaults());
    let mut d = SettingsDraft::new(name, ws.host(wl), defaults);
    edit(&mut d);
    let changes = d.changes().unwrap();
    assert!(gui.run(rustorm_gui::ops::Op::Settings { name: name.into(), changes }));
}

/// gpg-7: Filled shows the keys web sets, All every key; Add setting adds
/// HostKeyAlias with its field focused; Notes & location sets a location
/// and a note; Save settings writes rustorm-gui's bytes.
// TESTMASTER: id=gpg-7 tier=? parallel=yes
#[gpui::test]
fn gpg_7_settings_filled_all_add_meta_save(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, mut gui) = twin.apps();
    let (view, cx) = open(cx, model);
    click(cx, "row:web");
    // All settings opens collapsed, as in rustorm-gui.
    assert!(!shown(cx, "item:show-all"));
    click(cx, "button:All settings");
    // Filled: only HostName and User of web.
    let filled = cx.read(|cx| view.read(cx).model.settings_shown_rows().len());
    assert_eq!(filled, 2);
    assert!(shown(cx, "group:Connection"));
    assert!(!shown(cx, "group:Forwarding"));
    click(cx, "item:show-all");
    assert!(cx.read(|cx| view.read(cx).model.settings_show_all()));
    assert!(shown(cx, "group:Forwarding"));
    assert!(shown(cx, "group:Notes & location"));
    click(cx, "item:show-filled");
    // Add setting: "hostkeyal" offers HostKeyAlias first; Tab adds it.
    type_into(cx, "field:Add setting", "hostkeyal");
    assert!(shown(cx, "add-first:HostKeyAlias"));
    press(cx, "tab");
    cx.run_until_parked();
    let rows = cx.read(|cx| {
        let d = view.read(cx).model.settings().unwrap().clone();
        d.rows.iter().enumerate().filter(|(_, r)| r.spec.key == "HostKeyAlias").map(|(i, _)| i).collect::<Vec<_>>()
    });
    let hka = rows[0];
    // Its field has focus: typing goes there.
    cx.simulate_input("webalias");
    // Notes & location: add location and note.
    type_into(cx, "field:Add setting", "location");
    press(cx, "enter");
    cx.simulate_input("rack 4");
    type_into(cx, "field:Add setting", "note");
    press(cx, "enter");
    cx.simulate_input("front-end pair");
    let (values, pending) = cx.read(|cx| {
        let m = &view.read(cx).model;
        let d = m.settings().unwrap();
        let v: Vec<(String, String)> = d.rows.iter().filter(|r| !r.value.is_empty()).map(|r| (r.spec.key.to_string(), r.value.clone())).collect();
        (v, m.settings_pending())
    });
    assert!(pending, "{values:?}");
    assert!(values.contains(&("HostKeyAlias".into(), "webalias".into())), "{values:?} row {hka}");
    assert!(values.contains(&("location".into(), "rack 4".into())), "{values:?}");
    assert!(values.contains(&("note".into(), "front-end pair".into())), "{values:?}");
    click(cx, "button:Save settings");
    gui_save(&mut gui, "web", |d| {
        for (k, v) in [("HostKeyAlias", "webalias"), ("location", "rack 4"), ("note", "front-end pair")] {
            let i = d.add_key(k).unwrap();
            d.rows[i].value = v.to_string();
        }
    });
    twin.assert_same();
    let text = std::fs::read_to_string(twin.root(true)).unwrap();
    assert!(text.contains("# location: rack 4\n"), "{text}");
}

/// gpg-7 (no match): Add setting text that matches no keyword reads "no
/// matching keyword" and writes nothing.
// TESTMASTER: id=gpg-7 tier=? parallel=yes
#[gpui::test]
fn gpg_7_add_setting_no_match(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let before = snapshot(twin.a.path());
    let (model, _gui) = twin.apps();
    let (_view, cx) = open(cx, model);
    click(cx, "row:web");
    // All settings opens collapsed, as in rustorm-gui.
    assert!(!shown(cx, "item:show-all"));
    click(cx, "button:All settings");
    type_into(cx, "field:Add setting", "zzzz");
    press(cx, "enter");
    assert!(shown(cx, "add-error:no matching keyword"));
    assert_eq!(snapshot(twin.a.path()), before);
}
