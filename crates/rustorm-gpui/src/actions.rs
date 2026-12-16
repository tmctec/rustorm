//! The window's actions, their shortcuts, and the File, Edit and View menus.

use gpui::{actions, App, KeyBinding, Menu, MenuItem};

actions!(
    rustorm,
    [
        AddHost,
        Save,
        DiscardChanges,
        ReloadFromDisk,
        CombineFiles,
        Quit,
        DeleteHost,
        CloneHost,
        Find,
        CleanUpDuplicates,
        Conflicts,
        ShowHosts,
        ShowEditor,
        Cancel,
        SelectNext,
        SelectPrevious,
        Confirm,
        NextField,
    ]
);

/// The key context of the window's root element.
pub const CONTEXT: &str = "Rustorm";

/// Binds the shortcuts: Cmd on macOS, Ctrl on Linux and Windows.
pub fn bind_keys(cx: &mut App) {
    let c = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("secondary-s", Save, c),
        KeyBinding::new("secondary-n", AddHost, c),
        KeyBinding::new("secondary-f", Find, c),
        KeyBinding::new("secondary-e", ShowEditor, c),
        KeyBinding::new("secondary-1", ShowHosts, c),
        KeyBinding::new("secondary-2", ShowEditor, c),
        KeyBinding::new("secondary-q", Quit, None),
        KeyBinding::new("delete", DeleteHost, c),
        KeyBinding::new("secondary-backspace", DeleteHost, c),
        KeyBinding::new("escape", Cancel, c),
        KeyBinding::new("enter", Confirm, c),
        KeyBinding::new("tab", NextField, c),
        KeyBinding::new("down", SelectNext, c),
        KeyBinding::new("up", SelectPrevious, c),
    ]);
}

/// The menu bar: File, Edit, View, with the same items as rustorm-gui. An
/// item is enabled while its action is available, so the window registers
/// a handler only while the item applies.
pub fn menus() -> Vec<Menu> {
    vec![
        Menu {
            name: "rustorm".into(),
            items: vec![MenuItem::action("Quit rustorm", Quit)],
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("Add Host", AddHost),
                MenuItem::action("Save", Save),
                MenuItem::action("Discard Changes", DiscardChanges),
                MenuItem::action("Reload from Disk", ReloadFromDisk),
                MenuItem::separator(),
                MenuItem::action("Combine Files…", CombineFiles),
                MenuItem::separator(),
                MenuItem::action("Quit", Quit),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::action("Delete Host…", DeleteHost),
                MenuItem::action("Clone Host…", CloneHost),
                MenuItem::action("Find", Find),
                MenuItem::separator(),
                MenuItem::action("Clean Up Duplicates…", CleanUpDuplicates),
                MenuItem::action("Conflicts…", Conflicts),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Hosts", ShowHosts),
                MenuItem::action("Editor", ShowEditor),
            ],
        },
    ]
}
