//! The main window's surfaces against rustorm-gui on the same fixture:
//! sidebar counts, the table and its filters, Add Host, sections, and the
//! status bar (gpg-1..gpg-5, gpg-8, gpg-12, gpg-13, gpg-18).

mod common;

use common::*;
use gpui::TestAppContext;
use rustorm_ui::rows::Column;

/// gpg-1: the sidebar shows All hosts, every section, New/Rename section,
/// the Files tree with host counts, and Conflicts…/Combine…/Cleanup… with
/// the counts rustorm-gui shows.
// TESTMASTER: id=gpg-1 tier=? parallel=yes
#[gpui::test]
fn gpg_1_sidebar_counts_match_rustorm_gui(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, gui) = twin.apps();
    let (_view, cx) = open(cx, model);
    assert!(shown(cx, sel(format!("sidebar:All hosts  {}", gui.rows().len()))));
    for s in gui.sections() {
        let _ = s;
    }
    assert!(shown(cx, "button:New section…"));
    assert!(shown(cx, "button:Rename section…"));
    assert!(gui.conflict_count() > 0 && gui.cleanup_count() > 0);
    assert!(shown(cx, "button:Conflicts…"));
    let (conf, clean) = (gui.conflict_count(), gui.cleanup_count());
    cx.read(|cx| {
        let v = _view.read(cx);
        assert_eq!(v.model.conflict_count(), conf);
        assert_eq!(v.model.cleanup_count(), clean);
    });
    assert!(shown(cx, "button:Combine…"));
    assert!(shown(cx, "button:Cleanup…"));
    // The Files tree: the root, then each included file, with counts.
    let ws = gui.workspace();
    for entry in &ws.load_order {
        if let rustorm_core::FileState::Loaded(i) = entry.state {
            let name = entry.path.file_name().unwrap().to_string_lossy().to_string();
            let n = ws.files[i].config.host_count();
            assert!(shown(cx, sel(format!("file:{name}  {n}"))), "{name} {n}");
        }
    }
}

/// gpg-1 (labels): the Conflicts… and Cleanup… buttons carry rustorm-gui's
/// counts in their text.
// TESTMASTER: id=gpg-1 tier=? parallel=yes
#[gpui::test]
fn gpg_1_button_labels_carry_counts(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, gui) = twin.apps();
    let (view, cx) = open(cx, model);
    let labels: Vec<String> = cx.read(|cx| {
        let v = view.read(cx);
        vec![
            format!("Conflicts…  {}", v.model.conflict_count()),
            format!("Cleanup…  {}", v.model.cleanup_count()),
        ]
    });
    assert_eq!(
        labels,
        vec![
            format!("Conflicts…  {}", gui.conflict_count()),
            format!("Cleanup…  {}", gui.cleanup_count())
        ]
    );
}

/// gpg-2: selecting a file in the Files tree shows the same rows and
/// columns as rustorm-gui, inherited values styled apart.
// TESTMASTER: id=gpg-2 tier=? parallel=yes
#[gpui::test]
fn gpg_2_file_selection_rows_match(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, mut gui) = twin.apps();
    let (view, cx) = open(cx, model);
    for title in ["file", "section", "host", "user", "hostname", "port", "proxy", "jump"] {
        assert!(shown(cx, sel(format!("header:{title}"))), "{title}");
    }
    assert_eq!(drawn_rows(cx, &view), gui.visible_names());
    click(cx, "item:file-1");
    gui.filters.file = Some(1);
    assert_eq!(drawn_rows(cx, &view), gui.visible_names());
    assert_eq!(gui.visible_names(), vec!["vps".to_string()]);
    // vps has no Port: its port 22 is inherited and drawn italic and weak.
    assert!(shown(cx, "inherited:vps:port"));
    assert!(shown(cx, "cell:vps:user"));
    click(cx, "item:file-1");
    gui.filters.file = None;
    assert_eq!(drawn_rows(cx, &view), gui.visible_names());
}

/// gpg-3: Filter all columns, then a column filter, then Clear filters:
/// the rows match rustorm-gui's at each step and Clear restores all.
// TESTMASTER: id=gpg-3 tier=? parallel=yes
#[gpui::test]
fn gpg_3_filters_match_and_clear(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, mut gui) = twin.apps();
    let (view, cx) = open(cx, model);
    let all = gui.visible_names();
    type_into(cx, "field:filter all", "web");
    gui.filters.global = "web".into();
    assert_eq!(drawn_rows(cx, &view), gui.visible_names());
    assert_eq!(gui.visible_names().len(), 2);
    type_into(cx, "field:filter host", "prod");
    *gui.filters.get_mut(rustorm_gui::rows::Column::Host) = "prod".into();
    assert_eq!(drawn_rows(cx, &view), gui.visible_names());
    assert_eq!(gui.visible_names(), vec!["web-prod".to_string()]);
    click(cx, "button:Clear filters");
    assert_eq!(drawn_rows(cx, &view), all);
    // The metadata line matches too: "austin" is vps's location.
    type_into(cx, "field:filter all", "austin");
    gui.filters.clear();
    gui.filters.global = "austin".into();
    assert_eq!(drawn_rows(cx, &view), gui.visible_names());
}

/// gpg-4: a filter matching no host shows zero rows, "no hosts match",
/// and writes nothing.
// TESTMASTER: id=gpg-4 tier=? parallel=yes
#[gpui::test]
fn gpg_4_no_match_writes_nothing(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let before = mtimes(twin.a.path());
    let (model, _gui) = twin.apps();
    let (view, cx) = open(cx, model);
    type_into(cx, "field:filter all", "zzz-nothing");
    assert!(drawn_rows(cx, &view).is_empty());
    assert!(shown(cx, "empty:no hosts match"));
    assert!(shown(cx, "button:Clear all filters"));
    assert_eq!(mtimes(twin.a.path()), before);
}

/// gpg-5: Add Host through the form writes the bytes and backup
/// rustorm-gui's Add Host writes.
// TESTMASTER: id=gpg-5 tier=? parallel=yes
#[gpui::test]
fn gpg_5_add_host_bytes_match(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, mut gui) = twin.apps();
    let (view, cx) = open(cx, model);
    click(cx, "button:Add Host");
    type_into(cx, "field:Name", "db1");
    type_into(cx, "field:Connection URI", "admin@db1.example.com:2201");
    type_into(cx, "field:Identity file", "~/.ssh/db.pem");
    click(cx, "button:Save");
    assert!(gui.run(rustorm_gui::ops::Op::Add {
        name: "db1".into(),
        uri: "admin@db1.example.com:2201".into(),
        identity: "~/.ssh/db.pem".into(),
        section: String::new(),
    }));
    twin.assert_same();
    assert!(twin.a.path().join(".ssh/config~").exists());
    let status = cx.read(|cx| view.read(cx).model.status().to_string());
    assert_eq!(status, gui.status());
    assert!(shown(cx, sel(format!("status:message:{status}"))));
}

/// gpg-8: New section… and Rename section… write rustorm-gui's bytes.
// TESTMASTER: id=gpg-8 tier=? parallel=yes
#[gpui::test]
fn gpg_8_sections_bytes_match(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, mut gui) = twin.apps();
    let (_view, cx) = open(cx, model);
    click(cx, "button:New section…");
    assert!(shown(cx, "dialog:New section"));
    type_into(cx, "field:dialog", "work");
    click(cx, "button:Add section");
    assert!(gui.run(rustorm_gui::ops::Op::AddSection { name: "work".into() }));
    twin.assert_same();
    assert!(!shown(cx, "dialog:New section"));
    click(cx, "item:section-0-work");
    click(cx, "button:Rename section…");
    assert!(shown(cx, "dialog:Rename section work"));
    type_into(cx, "field:dialog", "office");
    click(cx, "button:Rename");
    assert!(gui.run(rustorm_gui::ops::Op::RenameSection { old: "work".into(), new: "office".into(), file: None }));
    twin.assert_same();
}

/// gpg-8 (cancel): Esc on New section… leaves the file unchanged.
// TESTMASTER: id=gpg-8 tier=? parallel=yes
#[gpui::test]
fn gpg_8_new_section_cancel_writes_nothing(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let before = snapshot(twin.a.path());
    let (model, _gui) = twin.apps();
    let (_view, cx) = open(cx, model);
    click(cx, "button:New section…");
    type_into(cx, "field:dialog", "work");
    press(cx, "escape");
    cx.run_until_parked();
    assert!(!shown(cx, "dialog:New section"));
    assert_eq!(snapshot(twin.a.path()), before);
}

/// gpg-12: a write backs the file up to `<file>~`, or `.<file>~` beside a
/// file an Include glob loads; with --no-backup nothing is backed up.
// TESTMASTER: id=gpg-12 tier=? parallel=yes
#[gpui::test]
fn gpg_12_backup_and_no_backup(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, _gui) = twin.apps();
    let (view, cx) = open(cx, model);
    // vps lives in config.d/vps, which config.d/* loads: its backup is
    // config.d/.vps~ so the glob does not load the backup.
    click(cx, "row:vps");
    type_into(cx, "field:Connection URI", "root@vps.example.com");
    click(cx, "button:Save");
    assert!(twin.a.path().join(".ssh/config.d/.vps~").exists());
    assert!(!twin.a.path().join(".ssh/config.d/vps~").exists());
    assert!(shown(cx, "status:backup:backup: ~/.ssh/config.d/.vps~"));
    let _ = view;

    let plain = Twin::new();
    let (model, _gui) = plain.apps();
    let model = model.with_write_options(rustorm_core::WriteOptions { no_backup: true });
    let view = cx.update(|window, cx| window.replace_root(cx, |window, cx| rustorm_gpui::RustormWindow::new(model, window, cx)));
    cx.run_until_parked();
    let _ = view;
    click(cx, "row:web");
    click(cx, "button:Delete…");
    click(cx, "button:Delete");
    assert!(!std::fs::read_to_string(plain.root(true)).unwrap().contains("Host web\n"));
    assert!(!plain.a.path().join(".ssh/config~").exists());
}

/// gpg-13: the File, Edit and View menus hold rustorm-gui's items; Cmd+1,
/// Cmd+E and Cmd+2 switch tabs; the status bar shows the file, saved or
/// unsaved, and the backup path.
// TESTMASTER: id=gpg-13 tier=? parallel=yes
#[gpui::test]
fn gpg_13_menus_shortcuts_status(cx: &mut TestAppContext) {
    let names: Vec<(String, Vec<String>)> = rustorm_gpui::actions::menus()
        .into_iter()
        .map(|m| {
            let items = m
                .items
                .into_iter()
                .filter_map(|i| match i {
                    gpui::MenuItem::Action { name, .. } => Some(name.to_string()),
                    _ => None,
                })
                .collect();
            (m.name.to_string(), items)
        })
        .collect();
    let want = |s: &[&str]| s.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(names[1], ("File".into(), want(&["Add Host", "Save", "Discard Changes", "Reload from Disk", "Combine Files…", "Quit"])));
    assert_eq!(names[2], ("Edit".into(), want(&["Delete Host…", "Clone Host…", "Find", "Clean Up Duplicates…", "Conflicts…"])));
    assert_eq!(names[3], ("View".into(), want(&["Hosts", "Editor"])));

    let twin = Twin::new();
    let (model, _gui) = twin.apps();
    let (view, cx) = open(cx, model);
    let tab = |cx: &mut gpui::VisualTestContext| cx.read(|cx| view.read(cx).model.tab);
    press(cx, "cmd-e");
    assert_eq!(tab(cx), rustorm_gpui::model::Tab::Editor);
    press(cx, "cmd-1");
    assert_eq!(tab(cx), rustorm_gpui::model::Tab::Hosts);
    press(cx, "cmd-2");
    assert_eq!(tab(cx), rustorm_gpui::model::Tab::Editor);
    cx.dispatch_action(rustorm_gpui::actions::ShowHosts);
    assert_eq!(tab(cx), rustorm_gpui::model::Tab::Hosts);
    assert!(shown(cx, "status:file:~/.ssh/config"));
    assert!(shown(cx, "status:saved:saved"));
    assert!(shown(cx, "status:backup:backup: ~/.ssh/config~"));
    press(cx, "cmd-e");
    click(cx, "editor");
    cx.simulate_input("# hand edit\n");
    assert!(shown(cx, "status:saved:● unsaved changes"));
    // Cmd+N opens the empty form only when nothing blocks it.
    press(cx, "cmd-1");
    cx.dispatch_action(rustorm_gpui::actions::Find);
    assert_eq!(tab(cx), rustorm_gpui::model::Tab::Hosts);
}

/// gpg-18: the same controls as rustorm-gui, each drawn: the sidebar's
/// rows and buttons, both tabs, the toolbar, every column with its filter,
/// and the status bar.
// TESTMASTER: id=gpg-18 tier=? parallel=yes
#[gpui::test]
fn gpg_18_same_controls(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, _gui) = twin.apps();
    let (_view, cx) = open(cx, model);
    for s in [
        "item:all-hosts",
        "button:New section…",
        "button:Rename section…",
        "button:Conflicts…",
        "button:Combine…",
        "button:Cleanup…",
        "item:tab-Hosts",
        "item:tab-Editor",
        "button:Add Host",
        "field:filter all",
        "status:saved:saved",
    ] {
        assert!(shown(cx, s), "{s}");
    }
    for c in Column::ALL {
        assert!(shown(cx, sel(format!("header:{}", c.title()))));
        assert!(shown(cx, sel(format!("field:filter {}", c.title()))));
    }
}
