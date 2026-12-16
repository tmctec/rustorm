//! Parity of every surface (catalog par-1 .. par-26): each scenario runs one
//! operation through the `rustorm` binary, the Go `rustorm-tui` (its
//! `--script` mode), `rustorm-gui` (kittest clicks and typing) and
//! `rustorm-gpui` (clicks and keys on gpui's test platform), each on its own
//! copy of one workspace, and through `rustorm-core` on a fifth. All must
//! leave byte-identical files and backups. The three interfaces must report
//! the same message, and each of its sentences must be one the CLI
//! printed. Cleanup probes are the real TCP connect against a `127.0.0.1`
//! listener and a closed port; the automatic resolution scenarios (par-23 ..
//! par-26) log in through one stub ssh.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;
use rustorm_core::{
    AddSpec, CloneSpec, Config, Decision, EditSpec, Env, HostSelector, PairKind, SettingChange,
    Workspace, WriteOptions,
};
use rustorm_gui::App as Gui;
#[path = "support/go_tui.rs"]
mod go_tui;
use go_tui::{Focus, Tui};
#[path = "support/gpui_app.rs"]
mod gpui_app;
use gpui_app::Gpui;

fn env() -> Env {
    Env {
        user: Some("tester".into()),
        home: None,
    }
}

// ----- the workspace -----

const RANCH: &str = "\
# ranch machines
Host dcevant
    HostName dcevant.ranch.lan

Host ranch-nas
    HostName nas.ranch.lan
    User admin
    IdentityFile ~/.ssh/nas
";

/// `lab` in section `bench`, `lab2` in the catch-all `other`.
fn lab_text() -> String {
    let mut c = Config::parse(
        "Host lab\n    HostName lab.example.com\n    Compression yes\n    LocalForward 8080 localhost:80\n\nHost lab2\n    HostName lab2.example.com\n",
    )
    .unwrap();
    c.move_host("lab", None, Some("bench")).unwrap();
    c.render()
}

// docs/cli.md's reconcile example: `cypress.bak` is a stray copy of
// `cypress` with `cypressPro` changed, `cypressPro-ext` identical, `lab-1`
// without its location, and the orphan `printer`.
const RECONCILE_ROOT: &str =
    "Include ~/.ssh/config.d/*\n\nHost github\n    HostName github.com\n    User git\n";
const CYPRESS: &str = "Host cypressPro\n    HostName 10.10.0.2\n    User travis\n\nHost cypressPro-ext\n    HostName cypress.example.com\n    User travis\n    Port 2222\n\n# location: Austin DC, rack 4\nHost lab-1\n    HostName 10.10.0.30\n    User travis\n";
const BAK: &str = "Host cypressPro\n    HostName 10.10.0.9\n    User travis\n\n# old box\nHost cypressPro-ext\n    hostname   cypress.example.com\n    User travis\n    Port 2222\n\nHost lab-1\n    HostName 10.10.0.30\n    User travis\n\nHost printer\n    HostName 192.168.1.20\n";

/// A root that includes `config.d/*`, plus `ranch` and `lab`; or, from
/// [`Fixture::reconcile`], a temporary home holding `~/.ssh`.
struct Fixture {
    dir: tempfile::TempDir,
    root: PathBuf,
    /// The home directory `~` stands for, when the fixture is one.
    home: Option<PathBuf>,
}

impl Fixture {
    fn new() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().join("config.d");
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("ranch"), RANCH).unwrap();
        std::fs::write(d.join("benchfile"), lab_text()).unwrap();
        let root = dir.path().join("config");
        std::fs::write(
            &root,
            format!(
                "# root\nInclude {}/*\n\nHost *\n    ServerAliveInterval 60\n\nHost github\n    HostName github.com\n    User git\n",
                d.display()
            ),
        )
        .unwrap();
        Fixture {
            dir,
            root,
            home: None,
        }
    }

    /// The reconcile example under a temporary home: `~/.ssh/config`,
    /// `~/.ssh/config.d/cypress` and `~/.ssh/config.d/cypress.bak`.
    fn reconcile() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let ssh = dir.path().join(".ssh");
        std::fs::create_dir_all(ssh.join("config.d")).unwrap();
        std::fs::write(ssh.join("config"), RECONCILE_ROOT).unwrap();
        std::fs::write(ssh.join("config.d/cypress"), CYPRESS).unwrap();
        std::fs::write(ssh.join("config.d/cypress.bak"), BAK).unwrap();
        let home = Some(dir.path().to_path_buf());
        Fixture {
            root: ssh.join("config"),
            dir,
            home,
        }
    }

    fn env(&self) -> Env {
        Env {
            home: self.home.clone(),
            ..env()
        }
    }

    /// Runs `c` as the user `tester` at home in the fixture.
    fn set_env(&self, c: &mut Command) {
        let outside_root = self.dir.path().join(".home");
        let home = self.home.as_deref().unwrap_or(&outside_root);
        c.env("HOME", home)
            .env("USERPROFILE", home)
            .env("APPDATA", home.join("AppData"))
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("USER", "tester")
            .env("USERNAME", "tester");
    }

    fn load(&self) -> Workspace {
        Workspace::load_with_home(&self.root, self.home.as_deref()).unwrap()
    }

    /// `rel`, written with `/`, under the fixture with the platform's
    /// separator, as messages show it.
    fn file(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel).components().collect()
    }

    /// Every file under the fixture with its text, the fixture's own path
    /// replaced by `<DIR>` so two fixtures compare. Names take `/` on every
    /// OS.
    fn snapshot(&self) -> BTreeMap<String, String> {
        fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, out);
                } else {
                    out.push(p);
                }
            }
        }
        let mut files = Vec::new();
        walk(self.dir.path(), &mut files);
        files
            .into_iter()
            .map(|p| {
                let rel = p
                    .strip_prefix(self.dir.path())
                    .unwrap()
                    .display()
                    .to_string()
                    .replace(std::path::MAIN_SEPARATOR, "/");
                (rel, self.norm(&std::fs::read_to_string(&p).unwrap()))
            })
            .collect()
    }

    fn norm(&self, s: &str) -> String {
        let real = self.dir.path().canonicalize().unwrap();
        s.replace(&real.display().to_string(), "<DIR>")
            .replace(&self.dir.path().display().to_string(), "<DIR>")
    }
}

// ----- the TUI -----

enum KeyCode {
    Backspace,
    Char(char),
    Down,
    End,
    Enter,
    Esc,
    Home,
    Right,
    Tab,
}

fn key(code: KeyCode) -> String {
    match code {
        KeyCode::Char(' ') => "space".into(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Backspace => "backspace".into(),
        KeyCode::Down => "down".into(),
        KeyCode::End => "end".into(),
        KeyCode::Enter => "enter".into(),
        KeyCode::Esc => "esc".into(),
        KeyCode::Home => "home".into(),
        KeyCode::Right => "right".into(),
        KeyCode::Tab => "tab".into(),
    }
}

fn ctrl(c: char) -> String {
    format!("ctrl+{c}")
}

fn press(app: &mut Tui, c: char) {
    app.handle(key(KeyCode::Char(c)));
}

fn typ(app: &mut Tui, s: &str) {
    for c in s.chars() {
        match c {
            '\n' => app.handle(key(KeyCode::Enter)),
            c => press(app, c),
        }
    }
}

fn backspace(app: &mut Tui, n: usize) {
    for _ in 0..n {
        app.handle(key(KeyCode::Backspace));
    }
}

fn select(app: &mut Tui, name: &str) {
    while app.focus() != Focus::Table {
        app.handle(key(KeyCode::Esc));
    }
    press(app, 'g');
    for _ in 0..50 {
        if app.selected() == Some(name) {
            return;
        }
        press(app, 'j');
    }
    panic!("{name} not in the TUI table");
}

/// The TUI screen as text.
fn screen(app: &mut Tui) -> String {
    app.screen()
}

/// Moves the settings form's focus to the `nth` row of `key`.
fn goto(app: &mut Tui, k: &str, nth: usize) {
    app.handle(key(KeyCode::Home));
    let mut seen = 0;
    for _ in 0..400 {
        if app.settings_key() == Some(k) {
            if seen == nth {
                return;
            }
            seen += 1;
        }
        app.handle(key(KeyCode::Down));
    }
    panic!("no TUI settings row {nth} of {k}");
}

// ----- the GUI -----

fn harness(f: &Fixture) -> Harness<'static, Gui> {
    let app = Gui::with_env(&f.root, f.env()).unwrap();
    let mut h = Harness::builder()
        .with_size([1500.0, 950.0])
        .build_ui_state(|ui, app: &mut Gui| app.show(ui), app);
    settle(&mut h);
    h
}

/// True while a dialog's probes or logins run.
fn probing(app: &Gui) -> bool {
    app.conflicts().is_some_and(|v| v.auto().probing())
        || app.combine().is_some_and(|v| v.probing())
        || app.cleanup().is_some_and(|v| v.probing())
}

/// Runs frames until no repaint is pending, as `Harness::run` does, at
/// most twenty seconds while probes run: each result asks for a repaint as
/// it lands, which can exceed `Harness::run`'s step limit. Probes may still
/// run on return. A click can start probes that all land before the next
/// check, so the limit may be exceeded four times with no probe running; a
/// UI that repaints forever still fails.
#[track_caller]
fn settle(h: &mut Harness<'static, Gui>) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut idle = 0;
    while let Err(e) = h.try_run() {
        if !probing(h.state()) {
            idle += 1;
        }
        assert!(idle < 5 && std::time::Instant::now() < until, "{e}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn click(h: &mut Harness<'static, Gui>, label: &str) {
    h.get_all_by_label(label).last().unwrap().click();
    settle(h);
}

fn type_into(h: &mut Harness<'static, Gui>, label: &str, text: &str) {
    h.get_all_by_label(label).last().unwrap().click();
    settle(h);
    h.get_all_by_label(label).last().unwrap().type_text(text);
    settle(h);
}

fn replace_in(h: &mut Harness<'static, Gui>, label: &str, text: &str) {
    h.get_all_by_label(label).last().unwrap().click();
    settle(h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    settle(h);
    h.key_press(egui::Key::Backspace);
    settle(h);
    if !text.is_empty() {
        h.get_all_by_label(label).last().unwrap().type_text(text);
        settle(h);
    }
}

fn pick(h: &mut Harness<'static, Gui>, label: &str, word: &str) {
    click(h, label);
    click(h, word);
}

// ----- the comparison -----

/// Five identical workspaces: one for each surface and one for the core.
struct Pair {
    t: Fixture,
    g: Fixture,
    /// The gpui app's.
    x: Fixture,
    /// The command line's.
    l: Fixture,
    c: Fixture,
    tui: Tui,
    gui: Harness<'static, Gui>,
    gpui: Gpui,
    /// Makes the workspace every fixture starts as.
    fresh: fn() -> Fixture,
}

impl Pair {
    fn new() -> Pair {
        Pair::of(Fixture::new)
    }

    fn of(fresh: fn() -> Fixture) -> Pair {
        let (t, g, x, l, c) = (fresh(), fresh(), fresh(), fresh(), fresh());
        let tui = Tui::new(&t);
        let gui = harness(&g);
        let gpui = Gpui::new(&x);
        Pair {
            t,
            g,
            x,
            l,
            c,
            tui,
            gui,
            gpui,
            fresh,
        }
    }

    /// [`Pair::of`] with every probe a login through the stub ssh.
    fn auto(fresh: fn() -> Fixture) -> Pair {
        let mut p = Pair::of(fresh);
        let ssh = std::sync::Arc::new(rustorm_core::SshProber {
            program: auto_ssh().to_path_buf(),
        });
        p.gui.state_mut().set_prober(ssh.clone());
        p.gpui.set_prober(ssh);
        p
    }

    /// Runs `op` on the core's workspace and saves it as the UIs do.
    fn core(&self, op: impl FnOnce(&mut Workspace)) {
        let mut ws = self.c.load();
        op(&mut ws);
        ws.save(WriteOptions::default()).unwrap();
    }

    /// Every surface's workspace holds the files of `want`.
    #[track_caller]
    fn all_hold(&self, want: &BTreeMap<String, String>) {
        for (name, f) in [
            ("TUI", &self.t),
            ("GUI", &self.g),
            ("gpui", &self.x),
            ("CLI", &self.l),
            ("core", &self.c),
        ] {
            assert_eq!(&f.snapshot(), want, "the {name}'s files differ");
        }
    }

    /// The five workspaces hold the same files, backups included, and
    /// something was written.
    #[track_caller]
    fn same_files(&self) {
        let c = self.c.snapshot();
        self.all_hold(&c);
        assert_ne!(c, (self.fresh)().snapshot(), "nothing was written");
    }

    /// No surface wrote anything.
    #[track_caller]
    fn untouched(&self) {
        self.all_hold(&(self.fresh)().snapshot());
    }

    /// The three interfaces' messages, without their prefixes, compared.
    #[track_caller]
    fn same_message(&mut self) -> String {
        let t = self.t.norm(&strip(self.tui.message().unwrap_or_default()));
        let g = self.g.norm(&strip(&gui_message(&self.gui)));
        let x = self.x.norm(&strip(&self.gpui.message()));
        assert_eq!(t, g, "TUI and GUI messages differ");
        assert_eq!(x, g, "gpui and GUI messages differ");
        t
    }

    /// [`Pair::same_message`], each of its sentences one the CLI printed,
    /// every path read with its own fixture's directory as `<DIR>`.
    #[track_caller]
    fn agree(&mut self, out: &Output) -> String {
        let said = self.same_message();
        let printed = self.l.norm(&format!("{}{}", stdout(out), stderr(out)));
        let lines: Vec<String> = printed
            .lines()
            .map(|l| strip(l.strip_prefix("warning: ").unwrap_or(l)))
            .collect();
        for s in said.split_inclusive(". ") {
            let s = s.trim();
            let s = s.strip_prefix("Warning: ").unwrap_or(s);
            assert!(
                lines
                    .iter()
                    .any(|l| l == s || l.split_inclusive(". ").any(|part| part.trim() == s)),
                "the CLI did not say {s:?}: {printed}"
            );
        }
        said
    }
}

/// `out` succeeded.
#[track_caller]
fn ok(out: Output) -> Output {
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    out
}

fn strip(s: &str) -> String {
    let s = s.trim();
    for p in ["✔ ", "[ok] ", "Error: ", "error: "] {
        if let Some(rest) = s.strip_prefix(p) {
            return rest.to_string();
        }
    }
    s.to_string()
}

/// The first sentence, for refusals whose remedy is phrased per UI.
fn first_sentence(s: &str) -> &str {
    s.split(". ").next().unwrap_or(s).trim_end_matches('.')
}

// ----- the scenarios -----

/// par-1: add a host with URI, identity file and section.
#[test]
fn par_1_add() {
    let mut p = Pair::new();
    press(&mut p.tui, 'a');
    typ(&mut p.tui, "newbox");
    p.tui.handle(key(KeyCode::Tab));
    typ(&mut p.tui, "root@newbox.example.com:2200");
    p.tui.handle(key(KeyCode::Tab));
    typ(&mut p.tui, "~/.ssh/k.pem");
    p.tui.handle(key(KeyCode::Tab));
    typ(&mut p.tui, "bench");
    p.tui.handle(key(KeyCode::Enter));

    click(&mut p.gui, "Add Host");
    type_into(&mut p.gui, "Name", "newbox");
    type_into(&mut p.gui, "Connection URI", "root@newbox.example.com:2200");
    type_into(&mut p.gui, "Identity file", "~/.ssh/k.pem");
    let field = p
        .gui
        .get_all_by_label("Section")
        .find(|n| n.value().is_some())
        .unwrap();
    field.click();
    settle(&mut p.gui);
    p.gui
        .get_all_by_label("Section")
        .find(|n| n.value().is_some())
        .unwrap()
        .type_text("bench");
    settle(&mut p.gui);
    click(&mut p.gui, "Save");

    p.gpui.click("button:Add Host");
    p.gpui.type_into("field:Name", "newbox");
    p.gpui
        .type_into("field:Connection URI", "root@newbox.example.com:2200");
    p.gpui.type_into("field:Identity file", "~/.ssh/k.pem");
    p.gpui.type_into("field:Section", "bench");
    p.gpui.click("button:Save");

    let out = ok(cli(
        &p.l,
        &[
            "add",
            "newbox",
            "root@newbox.example.com:2200",
            "-i",
            "~/.ssh/k.pem",
            "-s",
            "bench",
        ],
    ));

    p.core(|ws| {
        ws.add(
            &AddSpec {
                name: "newbox".into(),
                uri: "root@newbox.example.com:2200".into(),
                identity: Some("~/.ssh/k.pem".into()),
                options: Vec::new(),
                section: Some("bench".into()),
            },
            None,
            &env(),
        )
        .unwrap();
    });
    p.same_files();
    p.agree(&out);
}

/// par-2: quick edit — a new URI, and an emptied identity file removes it.
#[test]
fn par_2_quick_edit() {
    let mut p = Pair::new();
    select(&mut p.tui, "ranch-nas");
    press(&mut p.tui, 'e');
    backspace(&mut p.tui, 80);
    typ(&mut p.tui, "root@nas2.ranch.lan:2222");
    p.tui.handle(key(KeyCode::Tab));
    backspace(&mut p.tui, 80);
    p.tui.handle(key(KeyCode::Enter));

    click(&mut p.gui, "ranch-nas");
    replace_in(&mut p.gui, "Connection URI", "root@nas2.ranch.lan:2222");
    replace_in(&mut p.gui, "Identity file", "");
    click(&mut p.gui, "Save");

    p.gpui.select("ranch-nas");
    p.gpui
        .type_into("field:Connection URI", "root@nas2.ranch.lan:2222");
    p.gpui.type_into("field:Identity file", "");
    p.gpui.click("button:Save");

    // Two commands; the second leaves the first one's backup in place, as
    // the one write of an interface does.
    let out = ok(cli(
        &p.l,
        &["edit", "ranch-nas", "root@nas2.ranch.lan:2222"],
    ));
    ok(cli(
        &p.l,
        &["--no-backup", "unset", "ranch-nas", "IdentityFile"],
    ));

    p.core(|ws| {
        ws.edit(
            &EditSpec {
                name: "ranch-nas".into(),
                uri: "root@nas2.ranch.lan:2222".into(),
                identity: None,
                options: Vec::new(),
                section: None,
            },
            None,
            &env(),
        )
        .unwrap();
        ws.unset(
            &HostSelector::Name("ranch-nas".into()),
            &["IdentityFile".into()],
            None,
        )
        .unwrap();
    });
    p.same_files();
    p.agree(&out);
}

/// par-3: delete a host after confirming.
#[test]
fn par_3_delete() {
    let mut p = Pair::new();
    select(&mut p.tui, "dcevant");
    press(&mut p.tui, 'd');
    press(&mut p.tui, 'y');

    click(&mut p.gui, "dcevant");
    click(&mut p.gui, "Delete…");
    click(&mut p.gui, "Delete");

    p.gpui.select("dcevant");
    p.gpui.click("button:Delete…");
    p.gpui.click("button:Delete");

    let out = ok(cli(&p.l, &["delete", "dcevant"]));

    p.core(|ws| {
        ws.delete(&["dcevant".to_string()], None).unwrap();
    });
    p.same_files();
    p.agree(&out);
}

/// par-4: clone a host; the copy joins the source's section.
#[test]
fn par_4_clone() {
    let mut p = Pair::new();
    select(&mut p.tui, "lab2");
    press(&mut p.tui, 'c');
    typ(&mut p.tui, "lab3");
    p.tui.handle(key(KeyCode::Enter));

    click(&mut p.gui, "lab2");
    click(&mut p.gui, "Clone…");
    type_into(&mut p.gui, "New name", "lab3");
    click(&mut p.gui, "Clone");

    p.gpui.select("lab2");
    p.gpui.click("button:Clone…");
    p.gpui.type_into("field:dialog", "lab3");
    p.gpui.click("button:dialog Clone");

    let out = ok(cli(&p.l, &["clone", "lab2", "lab3"]));

    p.core(|ws| {
        ws.clone_host(
            &CloneSpec {
                source: "lab2".into(),
                new_name: "lab3".into(),
                keep_hostname: false,
                overrides: Vec::new(),
                section: None,
            },
            None,
        )
        .unwrap();
    });
    p.same_files();
    p.agree(&out);
}

/// par-5: move a host to a section that does not exist yet.
#[test]
fn par_5_move() {
    let mut p = Pair::new();
    select(&mut p.tui, "github");
    press(&mut p.tui, 'm');
    p.tui.handle(key(KeyCode::Tab));
    backspace(&mut p.tui, 40);
    typ(&mut p.tui, "work");
    p.tui.handle(key(KeyCode::Enter));

    click(&mut p.gui, "github");
    click(&mut p.gui, "Move to Section…");
    type_into(&mut p.gui, "Section", "work");
    click(&mut p.gui, "Move");

    p.gpui.select("github");
    p.gpui.click("button:Move to Section…");
    p.gpui.type_into("field:dialog", "work");
    p.gpui.click("button:Move");

    let out = ok(cli(&p.l, &["move", "github", "-s", "work"]));

    p.core(|ws| {
        ws.move_host("github", None, Some("work"), None).unwrap();
    });
    p.same_files();
    p.agree(&out);
}

/// par-6: add an empty section.
#[test]
fn par_6_add_section() {
    let mut p = Pair::new();
    select(&mut p.tui, "github");
    press(&mut p.tui, 'n');
    typ(&mut p.tui, "ops");
    p.tui.handle(key(KeyCode::Enter));

    click(&mut p.gui, "New section…");
    type_into(&mut p.gui, "Section name", "ops");
    click(&mut p.gui, "Add section");

    p.gpui.click("button:New section…");
    p.gpui.type_into("field:dialog", "ops");
    p.gpui.click("button:Add section");

    let out = ok(cli(&p.l, &["add-section", "ops"]));

    p.core(|ws| {
        ws.add_section("ops", None, None).unwrap();
    });
    p.same_files();
    p.agree(&out);
}

/// Renames section `old` to `new` on every surface.
fn rename_section(p: &mut Pair, old: &str, new: &str) -> Output {
    select(&mut p.tui, "github");
    for _ in 0..4 {
        if p.tui.focus() == Focus::Sections {
            break;
        }
        p.tui.handle(key(KeyCode::Tab));
    }
    assert_eq!(p.tui.focus(), Focus::Sections);
    press(&mut p.tui, 'g');
    for _ in 0..10 {
        press(&mut p.tui, 'R');
        if screen(&mut p.tui).contains(&format!("Rename section {old}")) {
            break;
        }
        p.tui.handle(key(KeyCode::Esc));
        press(&mut p.tui, 'j');
    }
    backspace(&mut p.tui, 40);
    typ(&mut p.tui, new);
    p.tui.handle(key(KeyCode::Enter));

    click(&mut p.gui, &format!("{old}  1"));
    click(&mut p.gui, "Rename section…");
    replace_in(&mut p.gui, "New section name", new);
    click(&mut p.gui, "Rename");

    let row = p
        .gpui
        .drawn()
        .into_iter()
        .find(|t| t.starts_with("item:section-") && t.ends_with(&format!("-{old}")));
    p.gpui.click(&row.expect("the section's row"));
    p.gpui.click("button:Rename section…");
    p.gpui.type_into("field:dialog", new);
    p.gpui.click("button:Rename");

    ok(cli(&p.l, &["rename-section", old, new]))
}

/// par-7: rename a section; renaming onto an existing name merges.
#[test]
fn par_7_rename_section() {
    let mut p = Pair::new();
    let out = rename_section(&mut p, "bench", "rack");
    p.core(|ws| {
        ws.rename_section("bench", "rack", None).unwrap();
    });
    p.same_files();
    p.agree(&out);

    let mut p = Pair::new();
    let out = rename_section(&mut p, "bench", "other");
    p.core(|ws| {
        ws.rename_section("bench", "other", None).unwrap();
    });
    p.same_files();
    assert!(p.agree(&out).contains("merged into other"));
}

/// par-8: settings — a flag, a choice, a second LocalForward, a cleared
/// value — in one write.
#[test]
fn par_8_settings() {
    let mut p = Pair::new();
    select(&mut p.tui, "lab");
    p.tui.handle(key(KeyCode::Enter));
    p.tui.handle(ctrl('t'));
    goto(&mut p.tui, "Compression", 0);
    p.tui.handle(key(KeyCode::Right));
    goto(&mut p.tui, "ControlMaster", 0);
    for _ in 0..4 {
        p.tui.handle(key(KeyCode::Right));
    }
    goto(&mut p.tui, "LocalForward", 1);
    typ(&mut p.tui, "8443 localhost:443");
    goto(&mut p.tui, "LocalForward", 0);
    p.tui.handle(ctrl('u'));
    p.tui.handle(key(KeyCode::Enter));

    click(&mut p.gui, "lab");
    click(&mut p.gui, "All settings");
    click(&mut p.gui, "All");
    click(&mut p.gui, "Connection");
    pick(&mut p.gui, "Compression", "no");
    click(&mut p.gui, "Connection");
    click(&mut p.gui, "Multiplexing");
    pick(&mut p.gui, "ControlMaster", "auto");
    click(&mut p.gui, "Multiplexing");
    click(&mut p.gui, "Forwarding");
    type_into(&mut p.gui, "LocalForward", "8443 localhost:443");
    p.gui.get_all_by_label("−").next().unwrap().click();
    settle(&mut p.gui);
    click(&mut p.gui, "Save settings");

    p.gpui.select("lab");
    p.gpui.click("button:All settings");
    p.gpui.click("item:show-all");
    p.gpui.click("group:Connection");
    p.gpui.choose("Compression", "no");
    p.gpui.click("group:Multiplexing");
    p.gpui.choose("ControlMaster", "auto");
    p.gpui.click("group:Forwarding");
    let (old, new) = (
        p.gpui.setting("LocalForward", 0),
        p.gpui.setting("LocalForward", 1),
    );
    p.gpui.type_into(
        &format!("field:setting LocalForward:{new}"),
        "8443 localhost:443",
    );
    p.gpui.click(&format!("button:clear-{old}"));
    p.gpui.click("button:Save settings");

    let out = ok(cli(
        &p.l,
        &[
            "set",
            "lab",
            "Compression",
            "no",
            "ControlMaster",
            "auto",
            "LocalForward",
            "8443 localhost:443",
        ],
    ));

    p.core(|ws| {
        ws.apply_settings(
            "lab",
            &[
                SettingChange::set("Compression", "no"),
                SettingChange::set("ControlMaster", "auto"),
                SettingChange {
                    key: "LocalForward".into(),
                    values: vec!["8443 localhost:443".into()],
                },
            ],
            None,
        )
        .unwrap();
    });
    p.same_files();
    p.agree(&out);
}

/// Adds `key` to the gpui settings form by typing `start` of its name, then
/// types `value` into the row that takes focus.
fn gpui_add_setting(g: &mut Gpui, start: &str, value: &str) {
    g.type_into("field:Add setting", start);
    g.keys("tab");
    g.input(value);
}

/// par-9: Add setting — HostKeyAlias by typing its name, then a value.
#[test]
fn par_9_add_setting() {
    let mut p = Pair::new();
    select(&mut p.tui, "lab");
    p.tui.handle(key(KeyCode::Enter));
    p.tui.handle(key(KeyCode::End));
    typ(&mut p.tui, "hostk");
    p.tui.handle(key(KeyCode::Tab));
    typ(&mut p.tui, "alias1");
    p.tui.handle(key(KeyCode::Enter));

    click(&mut p.gui, "lab");
    click(&mut p.gui, "All settings");
    type_into(&mut p.gui, "Add setting", "hostk");
    p.gui.key_press(egui::Key::Tab);
    settle(&mut p.gui);
    p.gui
        .get_all_by_label("HostKeyAlias")
        .last()
        .unwrap()
        .type_text("alias1");
    settle(&mut p.gui);
    click(&mut p.gui, "Save settings");

    p.gpui.select("lab");
    p.gpui.click("button:All settings");
    gpui_add_setting(&mut p.gpui, "hostk", "alias1");
    p.gpui.click("button:Save settings");

    let out = ok(cli(&p.l, &["set", "lab", "HostKeyAlias", "alias1"]));

    p.core(|ws| {
        ws.apply_settings("lab", &[SettingChange::set("HostKeyAlias", "alias1")], None)
            .unwrap();
    });
    p.same_files();
    p.agree(&out);
}

/// par-10: the raw editor — a completed `Port` line under `Host lab`,
/// saved.
#[test]
fn par_10_editor_completion_and_save() {
    let mut p = Pair::new();
    select(&mut p.tui, "lab");
    press(&mut p.tui, 'o');
    p.tui.handle(key(KeyCode::End));
    p.tui.handle(key(KeyCode::Enter));
    typ(&mut p.tui, "    por 2222");
    p.tui.handle(ctrl('s'));

    click(&mut p.gui, "lab");
    p.gui
        .key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num2);
    settle(&mut p.gui);
    p.gui.key_press(egui::Key::End);
    settle(&mut p.gui);
    p.gui.key_press(egui::Key::Enter);
    settle(&mut p.gui);
    for t in ["    por", " ", "2222"] {
        p.gui.event(egui::Event::Text(t.into()));
        settle(&mut p.gui);
    }
    p.gui
        .key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    settle(&mut p.gui);

    let lab = p.c.file("config.d/benchfile");
    let text: String = std::fs::read_to_string(&lab)
        .unwrap()
        .replace("Host lab\n", "Host lab\n    Port 2222\n");
    let mut cfg = Config::parse(&text).unwrap();
    cfg.sort_sections();
    p.gpui.select("lab");
    p.gpui.keys("secondary-2");
    p.gpui.keys("end enter");
    p.gpui.input("    por");
    p.gpui.keys("space");
    p.gpui.input("2222");
    p.gpui.keys("secondary-s");

    let out = ok(cli_editor(
        &p.l,
        "lab",
        "key end\nkey enter\ntype     por 2222\nkey ctrl+s\n",
    ));

    p.core(|ws| {
        let i = ws.files.iter().position(|f| f.path == lab).unwrap();
        ws.save_text(i, &cfg.render(), WriteOptions::default())
            .unwrap();
    });
    p.same_files();
    p.agree(&out);
}

/// par-11: a quick edit of a host in an included file writes only that
/// file (and its backup).
#[test]
fn par_11_included_file_host() {
    let mut p = Pair::new();
    select(&mut p.tui, "lab2");
    press(&mut p.tui, 'e');
    backspace(&mut p.tui, 80);
    typ(&mut p.tui, "ops@lab2.example.com:2200");
    p.tui.handle(key(KeyCode::Enter));

    click(&mut p.gui, "lab2");
    replace_in(&mut p.gui, "Connection URI", "ops@lab2.example.com:2200");
    click(&mut p.gui, "Save");

    p.gpui.select("lab2");
    p.gpui
        .type_into("field:Connection URI", "ops@lab2.example.com:2200");
    p.gpui.click("button:Save");

    let out = ok(cli(&p.l, &["edit", "lab2", "ops@lab2.example.com:2200"]));

    p.core(|ws| {
        ws.edit(
            &EditSpec {
                name: "lab2".into(),
                uri: "ops@lab2.example.com:2200".into(),
                identity: None,
                options: Vec::new(),
                section: None,
            },
            None,
            &env(),
        )
        .unwrap();
    });
    p.same_files();
    assert_eq!(
        p.t.snapshot()["config"],
        Fixture::new().snapshot()["config"],
        "the root is untouched"
    );
    p.agree(&out);
}

/// par-12: selecting a host shows the same file and Host line on every
/// surface; on the command line, `rustorm editor <host>`.
#[test]
fn par_12_follow() {
    for (away, host) in [
        ("lab2", "github"),
        ("github", "ranch-nas"),
        ("github", "lab2"),
    ] {
        let mut p = Pair::new();
        select(&mut p.tui, away);
        select(&mut p.tui, host);
        click(&mut p.gui, away);
        click(&mut p.gui, host);
        let tui_file = p.tui.shown_file().file_name().unwrap().to_owned();
        let g = p.gui.state();
        let gui_file = g.workspace().files[g.current_file()]
            .path
            .file_name()
            .unwrap()
            .to_owned();
        assert_eq!(tui_file, gui_file, "{host}: file");
        assert_eq!(
            Some(p.tui.editor_cursor().0 + 1),
            g.pending_editor_line(),
            "{host}: Host line"
        );
        p.gpui.select(away);
        p.gpui.select(host);
        let (file, line) = p.gpui.editor_at();
        assert_eq!(Some(tui_file.as_os_str()), file.file_name(), "{host}: gpui");
        assert_eq!(p.tui.editor_cursor().0 + 1, line, "{host}: gpui Host line");
        let out = ok(cli_editor(&p.l, host, "state\n"));
        let state = stdout(&out);
        let state: serde_json::Value = serde_json::from_str(state.lines().next().unwrap()).unwrap();
        let file = Path::new(state["shown_file"].as_str().unwrap());
        assert_eq!(Some(tui_file.as_os_str()), file.file_name(), "{host}: CLI");
        assert_eq!(state["editor_row"], p.tui.editor_cursor().0, "{host}: CLI");
    }
}

/// par-13: refusals — a duplicate name and a value that does not fit its
/// keyword — are refused alike and write nothing.
#[test]
fn par_13_refusals() {
    let mut p = Pair::new();
    press(&mut p.tui, 'a');
    typ(&mut p.tui, "github");
    p.tui.handle(key(KeyCode::Tab));
    typ(&mut p.tui, "x@y.example.com");
    p.tui.handle(key(KeyCode::Enter));
    let tui_err = screen(&mut p.tui)
        .lines()
        .find_map(|l| {
            l.split("Error: ")
                .nth(1)
                .map(|e| e.trim_end_matches(['║', '│', ' ']).to_string())
        })
        .expect("TUI shows the refusal");

    click(&mut p.gui, "Add Host");
    type_into(&mut p.gui, "Name", "github");
    type_into(&mut p.gui, "Connection URI", "x@y.example.com");
    click(&mut p.gui, "Save");
    let gui_err = strip(p.gui.state().status());
    assert_eq!(
        first_sentence(&p.t.norm(&tui_err)),
        first_sentence(&p.g.norm(&gui_err))
    );
    p.gpui.click("button:Add Host");
    p.gpui.type_into("field:Name", "github");
    p.gpui.type_into("field:Connection URI", "x@y.example.com");
    p.gpui.click("button:Save");
    let gpui_err = strip(&p.gpui.text("form-error:").expect("gpui shows the refusal"));
    assert_eq!(p.x.norm(&gpui_err), p.g.norm(&gui_err));
    let out = cli(&p.l, &["add", "github", "x@y.example.com"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert_eq!(
        first_sentence(&p.l.norm(&strip(&stderr(&out)))),
        first_sentence(&p.g.norm(&gui_err))
    );
    p.untouched();

    let mut p = Pair::new();
    select(&mut p.tui, "lab");
    p.tui.handle(key(KeyCode::Enter));
    p.tui.handle(ctrl('t'));
    goto(&mut p.tui, "Port", 0);
    typ(&mut p.tui, "abc");
    p.tui.handle(key(KeyCode::Enter));
    assert!(screen(&mut p.tui).contains("Error: Port must be a port from 1 to 65535."));

    click(&mut p.gui, "lab");
    click(&mut p.gui, "All settings");
    click(&mut p.gui, "All");
    click(&mut p.gui, "Connection");
    type_into(&mut p.gui, "Port", "abc");
    assert!(!p.gui.state_mut().save_settings());
    assert_eq!(
        p.gui.state().settings_error(),
        Some("Port must be a port from 1 to 65535.")
    );
    p.gpui.select("lab");
    p.gpui.click("button:All settings");
    p.gpui.click("item:show-all");
    p.gpui.click("group:Connection");
    let port = p.gpui.setting("Port", 0);
    p.gpui
        .type_into(&format!("field:setting Port:{port}"), "abc");
    p.gpui.click("button:Save settings");
    p.gpui
        .assert_drawn("problem:Port must be a port from 1 to 65535");
    p.untouched();
}

/// par-14: host metadata through Add setting — a location and two tags land
/// as `# key: value` lines above `Host lab` in one write.
#[test]
fn par_14_metadata_settings() {
    let mut p = Pair::new();
    select(&mut p.tui, "lab");
    p.tui.handle(key(KeyCode::Enter));
    p.tui.handle(key(KeyCode::End));
    typ(&mut p.tui, "loca");
    p.tui.handle(key(KeyCode::Tab));
    typ(&mut p.tui, "Austin DC, rack 4");
    p.tui.handle(key(KeyCode::End));
    typ(&mut p.tui, "tags");
    p.tui.handle(key(KeyCode::Tab));
    typ(&mut p.tui, "prod, db");
    p.tui.handle(key(KeyCode::Enter));

    click(&mut p.gui, "lab");
    click(&mut p.gui, "All settings");
    type_into(&mut p.gui, "Add setting", "loca");
    p.gui.key_press(egui::Key::Tab);
    settle(&mut p.gui);
    p.gui
        .get_all_by_label("location")
        .last()
        .unwrap()
        .type_text("Austin DC, rack 4");
    settle(&mut p.gui);
    type_into(&mut p.gui, "Add setting", "tags");
    p.gui.key_press(egui::Key::Tab);
    settle(&mut p.gui);
    p.gui
        .get_all_by_label("tags")
        .last()
        .unwrap()
        .type_text("prod, db");
    settle(&mut p.gui);
    click(&mut p.gui, "Save settings");

    p.gpui.select("lab");
    p.gpui.click("button:All settings");
    gpui_add_setting(&mut p.gpui, "loca", "Austin DC, rack 4");
    gpui_add_setting(&mut p.gpui, "tags", "prod, db");
    p.gpui.click("button:Save settings");

    let out = ok(cli(
        &p.l,
        &[
            "set",
            "lab",
            "location",
            "Austin DC, rack 4",
            "tags",
            "prod, db",
        ],
    ));

    p.core(|ws| {
        ws.apply_settings(
            "lab",
            &[
                SettingChange::set("location", "Austin DC, rack 4"),
                SettingChange::set("tags", "prod, db"),
            ],
            None,
        )
        .unwrap();
    });
    p.same_files();
    p.agree(&out);
    let text = std::fs::read_to_string(p.c.file("config.d/benchfile")).unwrap();
    assert!(
        text.contains("# location: Austin DC, rack 4\n# tags: prod, db\nHost lab\n"),
        "{text}"
    );
}

/// par-15: key material in privateKeyLocation is refused alike and writes
/// nothing.
#[test]
fn par_15_key_material_refused() {
    const BLOB: &str = "-----BEGIN OPENSSH PRIVATE KEY-----";
    const MSG: &str = "privateKeyLocation holds a reference to a key, not the key itself.";
    let mut p = Pair::new();
    select(&mut p.tui, "lab");
    p.tui.handle(key(KeyCode::Enter));
    p.tui.handle(key(KeyCode::End));
    typ(&mut p.tui, "privatek");
    p.tui.handle(key(KeyCode::Tab));
    typ(&mut p.tui, BLOB);
    p.tui.handle(key(KeyCode::Enter));
    assert!(screen(&mut p.tui).contains(&format!("Error: {MSG}")));

    click(&mut p.gui, "lab");
    click(&mut p.gui, "All settings");
    type_into(&mut p.gui, "Add setting", "privatek");
    p.gui.key_press(egui::Key::Tab);
    settle(&mut p.gui);
    p.gui
        .get_all_by_label("privateKeyLocation")
        .last()
        .unwrap()
        .type_text(BLOB);
    settle(&mut p.gui);
    assert!(!p.gui.state_mut().save_settings());
    assert_eq!(p.gui.state().settings_error(), Some(MSG));

    p.gpui.select("lab");
    p.gpui.click("button:All settings");
    gpui_add_setting(&mut p.gpui, "privatek", BLOB);
    p.gpui.click("button:Save settings");
    p.gpui
        .assert_drawn(&format!("problem:{}", MSG.trim_end_matches('.')));
    let out = cli(&p.l, &["set", "lab", "--", "privateKeyLocation", BLOB]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert_eq!(strip(&stderr(&out)), MSG);
    p.untouched();
}

// ----- reconcile: the CLI, the TUI's Conflicts view, the GUI's dialog -----

/// The `rustorm` binary of this build. Cargo hands `CARGO_BIN_EXE_*` only
/// to the binary's own package, so it is built here once, in the profile
/// this test runs from.
fn rustorm_bin() -> &'static Path {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Some(path) = std::env::var_os("RUSTORM_BIN") {
            return path.into();
        }
        build_program("rustorm", |target, profile| {
            let mut build = Command::new(env!("CARGO"));
            build
                .args(["build", "--quiet", "-p", "rustorm", "--bin", "rustorm"])
                .arg("--manifest-path")
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml"))
                .env("CARGO_TARGET_DIR", target);
            if profile != "debug" {
                build.args(["--profile", profile]);
            }
            let built = target.join(profile).join(exe_name("rustorm"));
            (build, built)
        })
    })
}

fn exe_name(program: &str) -> String {
    format!("{program}{}", std::env::consts::EXE_SUFFIX)
}

/// Builds `program` and returns a path that always holds it. `command`
/// gets a target directory and a profile, and gives the build to run and
/// the file it writes.
///
/// A build replaces its output, so for a moment nothing is there. This one
/// writes to `target/parity`, away from the binaries of tests that run
/// beside this one. One parity test builds at a time, and a rename puts
/// the result in place for all of them.
fn build_program(program: &str, command: impl Fn(&Path, &str) -> (Command, PathBuf)) -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let profile = exe
        .ancestors()
        .find(|path| path.join(".cargo-lock").is_file())
        .expect("Cargo profile directory");
    let name = profile.file_name().unwrap().to_str().unwrap();
    let target = profile.parent().unwrap().join("parity");
    let bin = target.join("bin").join(name);
    fs::create_dir_all(&bin).unwrap();
    let lock = fs::File::create(target.join("build.lock")).unwrap();
    lock.lock().unwrap();
    let (mut build, built) = command(&target, name);
    assert!(build.status().unwrap().success(), "building {program}");
    let placed = bin.join(exe_name(program));
    let bytes = fs::read(&built).unwrap();
    if fs::read(&placed).ok().as_ref() != Some(&bytes) {
        let fresh = bin.join("fresh");
        fs::copy(&built, &fresh).unwrap();
        fs::rename(&fresh, &placed).unwrap();
    }
    placed
}

/// `rustorm` with `f` as HOME, or on the config of a fixture that is not a
/// home; a login goes through the stub ssh.
fn cli_cmd(f: &Fixture) -> Command {
    let mut c = Command::new(rustorm_bin());
    f.set_env(&mut c);
    c.current_dir(f.dir.path())
        .env("RUSTORM_SSH", auto_ssh())
        .env_remove("RUSTORM_CONFIG")
        .env_remove("RUSTORM_ASSUME_TTY")
        .env_remove("NO_COLOR")
        .stdin(Stdio::null());
    if f.home.is_none() {
        c.arg("--config").arg(&f.root);
    }
    c
}

fn cli(f: &Fixture, args: &[&str]) -> Output {
    cli_cmd(f).args(args).output().expect("run rustorm")
}

/// `rustorm editor <host>`, its terminal UI reading `script` in place of a
/// terminal.
fn cli_editor(f: &Fixture, host: &str, script: &str) -> Output {
    #[cfg(unix)]
    const TUI: &str = "#!/bin/sh\nexec \"$RUSTORM_GO_TUI\" \"$@\" --no-probe --script -\n";
    #[cfg(windows)]
    const TUI: &str = "@\"%RUSTORM_GO_TUI%\" %* --no-probe --script -\r\n";
    static STUB: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    let (_, tui) = STUB.get_or_init(|| stub("rustorm-tui", TUI));
    let mut child = cli_cmd(f)
        .args(["editor", host])
        .env("RUSTORM_TUI", tui)
        .env("RUSTORM_GO_TUI", go_tui::binary())
        .env("RUSTORM_BIN", rustorm_bin())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(script.as_bytes()).unwrap();
    drop(input);
    child.wait_with_output().unwrap()
}

/// An executable script in a directory of its own: a batch file on
/// Windows, else a shell script.
fn stub(name: &str, text: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let suffix = if cfg!(windows) { ".cmd" } else { "" };
    let p = dir.path().join(format!("{name}{suffix}"));
    std::fs::write(&p, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    (dir, p)
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// The core's own reconcile, as `rustorm reconcile FILE... <decisions>`
/// runs it: decide by host, drop the identical copies when asked, save,
/// then retire every named file.
fn core_reconcile(
    f: &Fixture,
    files: &[&str],
    picks: &[(&str, Decision)],
    drop_identical: bool,
    retire: bool,
) {
    let mut ws = f.load();
    let files: Vec<String> = files.iter().map(|s| s.to_string()).collect();
    let scope = (!files.is_empty()).then(|| ws.reconcile_scope(&files).unwrap());
    let report = ws.reconcile_report(scope.as_deref());
    let mut d: Vec<(usize, Decision)> = picks
        .iter()
        .map(|(h, d)| (report.lookup(h).unwrap(), d.clone()))
        .collect();
    if drop_identical {
        let more = report.bulk(PairKind::Identical, &Decision::DropIdentical, &d);
        d.extend(more);
    }
    let applied = ws.apply_decisions(&report, &d, None).unwrap().value;
    ws.save(WriteOptions::default()).unwrap();
    if retire {
        for i in scope.unwrap() {
            ws.retire(i, &applied.decided, WriteOptions::default())
                .unwrap();
        }
    }
}

/// Highlights the row of `host` in the TUI's Conflicts view.
fn conflict(app: &mut Tui, host: &str) {
    press(app, 'g');
    for _ in 0..20 {
        if app.conflict_selected() == Some(host) {
            return;
        }
        app.handle(key(KeyCode::Down));
    }
    panic!("{host} not in the TUI's Conflicts view");
}

/// Opens the GUI's Conflicts dialog.
fn conflicts(h: &mut Harness<'static, Gui>) {
    h.get_all_by_label_contains("Conflicts…")
        .last()
        .unwrap()
        .click();
    settle(h);
    assert!(h.state().conflicts().is_some(), "the dialog opens");
}

/// The GUI dialog's row of `host`, whose copy is in cypress.bak.
fn row(host: &str) -> String {
    format!("{host} in ~/.ssh/config.d/cypress.bak")
}

/// The GUI's message: the open dialog's refusal, or the status line.
fn gui_message(h: &Harness<'static, Gui>) -> String {
    let s = h.state();
    s.conflicts()
        .and_then(|v| v.error())
        .or_else(|| s.combine().and_then(|v| v.error()))
        .or_else(|| s.cleanup().and_then(|v| v.error()))
        .unwrap_or(s.status())
        .to_string()
}

/// par-16: reconcile — take the copy of one host, keep another live, drop
/// the identical copies, add the orphan, retire the copy file — through
/// CLI flags, TUI keys and GUI buttons leaves byte-identical trees, every
/// backup and the retired file included.
#[test]
fn par_16_reconcile_and_retire() {
    let mut p = Pair::of(Fixture::reconcile);

    // Take the copy of cypressPro.
    press(&mut p.tui, 'C');
    conflict(&mut p.tui, "cypressPro");
    press(&mut p.tui, 'c');
    conflicts(&mut p.gui);
    click(&mut p.gui, &row("cypressPro"));
    click(&mut p.gui, "Take copy");
    p.gpui.click("button:Conflicts…");
    p.gpui.pair("cypressPro");
    p.gpui.click("button:Take copy");
    let out = cli(&p.l, &["reconcile", "--take-copy", "cypressPro"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    p.agree(&out);

    // Keep lab-1 live: nothing written; every later CLI run repeats it, as
    // the UIs remember it for the session.
    conflict(&mut p.tui, "lab-1");
    press(&mut p.tui, 'l');
    click(&mut p.gui, &row("lab-1"));
    click(&mut p.gui, "Keep live");
    p.gpui.pair("lab-1");
    p.gpui.click("button:Keep live");
    p.same_message();

    // Drop every identical copy in cypress.bak (cypressPro is one now).
    conflict(&mut p.tui, "lab-1");
    press(&mut p.tui, 'D');
    click(&mut p.gui, &row("lab-1"));
    click(&mut p.gui, "Drop identical");
    p.gpui.pair("lab-1");
    p.gpui.click("button:Drop identical");
    let out = cli(
        &p.l,
        &["reconcile", "--keep-live", "lab-1", "--drop-identical"],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(p.agree(&out).starts_with("2 identical copies dropped"));

    // Add the orphan printer to the root. The GUI offers it once Retire is
    // refused for it, which writes nothing.
    conflict(&mut p.tui, "printer");
    press(&mut p.tui, 'a');
    click(&mut p.gui, &row("lab-1"));
    click(&mut p.gui, "Retire cypress.bak");
    click(&mut p.gui, "Retire");
    assert_eq!(
        p.gui
            .state()
            .conflicts()
            .unwrap()
            .retire()
            .unwrap()
            .blockers,
        ["printer (orphan)"]
    );
    click(&mut p.gui, "Add printer");
    p.gpui.pair("lab-1");
    p.gpui.click("button:Retire cypress.bak");
    p.gpui.click("button:Retire");
    p.gpui
        .assert_drawn("retire:refused:Not retired; undecided: printer (orphan).");
    p.gpui.click("button:Add printer");
    let out = cli(
        &p.l,
        &[
            "reconcile",
            "cypress.bak",
            "--keep-live",
            "lab-1",
            "--add",
            "printer",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    p.agree(&out);

    // Retire cypress.bak.
    conflict(&mut p.tui, "lab-1");
    press(&mut p.tui, 'R');
    press(&mut p.tui, 'y');
    click(&mut p.gui, "Retire");
    p.gpui.click("button:Retire");
    let out = cli(
        &p.l,
        &[
            "reconcile",
            "cypress.bak",
            "--keep-live",
            "lab-1",
            "--retire",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        p.agree(&out),
        "~/.ssh/config.d/cypress.bak retired to ~/.ssh/retired/cypress.bak."
    );

    core_reconcile(
        &p.c,
        &[],
        &[("cypressPro", Decision::TakeCopy)],
        false,
        false,
    );
    core_reconcile(&p.c, &[], &[("lab-1", Decision::KeepLive)], true, false);
    core_reconcile(
        &p.c,
        &["cypress.bak"],
        &[("lab-1", Decision::KeepLive), ("printer", Decision::Add)],
        false,
        false,
    );
    core_reconcile(
        &p.c,
        &["cypress.bak"],
        &[("lab-1", Decision::KeepLive)],
        false,
        true,
    );
    p.same_files();
    let tree = p.c.snapshot();
    assert!(!tree.contains_key(".ssh/config.d/cypress.bak"));
    assert!(
        tree[".ssh/retired/cypress.bak"].contains("Host lab-1\n"),
        "{tree:?}"
    );
    assert!(tree[".ssh/config"].contains("Host printer\n"), "{tree:?}");
    assert!(tree[".ssh/config.d/cypress"].contains("HostName 10.10.0.9"));
}

/// par-17: retiring while conflicts remain is refused alike, with the same
/// blockers, and writes nothing anywhere.
#[test]
fn par_17_retire_refused() {
    let mut p = Pair::of(Fixture::reconcile);
    press(&mut p.tui, 'C');
    conflict(&mut p.tui, "printer");
    press(&mut p.tui, 'R');
    conflicts(&mut p.gui);
    click(&mut p.gui, "Retire cypress.bak");
    click(&mut p.gui, "Retire");
    assert!(p.gui.state().conflicts().unwrap().retire().unwrap().refused);
    p.gpui.click("button:Conflicts…");
    p.gpui.click("button:Retire cypress.bak");
    p.gpui.click("button:Retire");
    assert!(p.gpui.text("retire:refused:").is_some());
    let out = cli(&p.l, &["reconcile", "cypress.bak", "--retire"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    assert_eq!(
        p.agree(&out),
        "~/.ssh/config.d/cypress.bak not retired; undecided: cypressPro (conflict), lab-1 (conflict), printer (orphan)."
    );
    let ws = p.c.load();
    let bak = ws
        .files
        .iter()
        .position(|f| f.path.ends_with("cypress.bak"))
        .unwrap();
    assert_eq!(ws.retire_blockers(bak, &[]).len(), 3);
    p.untouched();
}

/// par-18: a copy changed on disk after the report is refused alike as
/// stale; nothing is written.
#[test]
fn par_18_stale_refused() {
    let changed = BAK.replace("10.10.0.9", "10.10.0.7");
    let mut p = Pair::of(Fixture::reconcile);

    press(&mut p.tui, 'C');
    conflict(&mut p.tui, "cypressPro");
    conflicts(&mut p.gui);
    click(&mut p.gui, &row("cypressPro"));
    p.gpui.click("button:Conflicts…");
    p.gpui.pair("cypressPro");
    for f in [&p.t, &p.g, &p.x, &p.c] {
        std::fs::write(f.file(".ssh/config.d/cypress.bak"), &changed).unwrap();
    }
    press(&mut p.tui, 'c');
    click(&mut p.gui, "Take copy");
    p.gpui.click("button:Take copy");

    // The CLI on a terminal under --review: the plan is read, the file
    // changes while the prompt waits, then `c` takes the copy.
    let mut child = cli_cmd(&p.l)
        .env("RUSTORM_ASSUME_TTY", "1")
        .args(["reconcile", "--review", "--no-probe"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = child.stderr.take().unwrap();
    let mut seen = Vec::new();
    let mut buf = [0u8; 256];
    while !String::from_utf8_lossy(&seen).contains("cypressPro: [l]ive") {
        let n = err.read(&mut buf).unwrap();
        assert!(n > 0, "no prompt: {}", String::from_utf8_lossy(&seen));
        seen.extend_from_slice(&buf[..n]);
    }
    std::fs::write(p.l.file(".ssh/config.d/cypress.bak"), &changed).unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(b"c\n").unwrap();
    drop(input);
    err.read_to_end(&mut seen).unwrap();
    let mut out = child.wait_with_output().unwrap();
    out.stderr = seen;
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));

    let t = first_sentence(&strip(p.tui.message().unwrap_or_default())).to_string();
    let g = first_sentence(&strip(&gui_message(&p.gui))).to_string();
    let x = first_sentence(&strip(&p.gpui.message())).to_string();
    assert_eq!(t, "cypressPro changed since the report; reconcile again");
    assert_eq!(t, g, "TUI and GUI messages differ");
    assert_eq!(x, g, "gpui and GUI messages differ");
    assert!(
        stderr(&out).contains(&format!("error: {t}.\n")),
        "{}",
        stderr(&out)
    );
    let want = Fixture::reconcile();
    std::fs::write(want.file(".ssh/config.d/cypress.bak"), &changed).unwrap();
    p.all_hold(&want.snapshot());
}

// ----- combine and cleanup: the CLI, the TUI's views, the GUI's dialogs -----

/// The combine example: the root includes `~/.ssh/config.d/*`, which holds
/// `extra` (vps, a conflict with the root) and `legacy` (nas, a conflict
/// with the root, and a `Host *` the root's merges with).
const COMBINE_ROOT: &str = "Include ~/.ssh/config.d/*\n\nHost *\n    ServerAliveInterval 30\n\nHost nas\n    HostName nas.local\n\nHost vps\n    HostName vps.example.com\n    User root\n";
const EXTRA: &str = "Host vps\n    HostName old-vps.example.com\n    User admin\n\nHost cam\n    HostName 192.168.1.30\n";
const LEGACY: &str = "Host *\n    ServerAliveInterval 60\n    Compression yes\n\nHost nas\n    HostName 192.168.1.10\n\nHost printer\n    HostName 192.168.1.20\n";

/// A `127.0.0.1` port that accepts every connection, and one that refuses
/// them, shared by every cleanup fixture of this process so that the four
/// copies of a workspace name the same ports. Every surface probes them
/// with the real TCP connect `rustorm cleanup` makes.
#[derive(Clone, Copy)]
struct Ports {
    open: u16,
    closed: u16,
}

fn ports() -> &'static Ports {
    static PORTS: OnceLock<Ports> = OnceLock::new();
    PORTS.get_or_init(|| {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let open = listener.local_addr().unwrap().port();
        // Accept and drop, so the backlog never fills.
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                drop(conn);
            }
        });
        let closed = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        Ports { open, closed }
    })
}

fn tcp_host(name: &str, port: u16, user: &str) -> String {
    format!("Host {name}\n    HostName 127.0.0.1\n    Port {port}\n    User {user}\n")
}

impl Fixture {
    /// Writes `files` (relative to the home) under a temporary home whose
    /// root is `~/.ssh/config`.
    fn home(files: &[(&str, String)]) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        for (rel, text) in files {
            let p = dir.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        Fixture {
            root: dir.path().join(".ssh").join("config"),
            home: Some(dir.path().to_path_buf()),
            dir,
        }
    }

    /// The combine example under a temporary home.
    fn combine() -> Fixture {
        Fixture::home(&[
            (".ssh/config", COMBINE_ROOT.to_string()),
            (".ssh/config.d/extra", EXTRA.to_string()),
            (".ssh/config.d/legacy", LEGACY.to_string()),
        ])
    }

    /// The cleanup example under a temporary home: `vps` live in
    /// `config.d/vps` on the closed port and its copy in `config.d/vps.bak`
    /// on the open one (only the copy works); `db` identical in both; `nas`
    /// defined twice in the root (a dead block); `web` and `web-prod` with
    /// the same target.
    fn cleanup() -> Fixture {
        let Ports { open, closed } = *ports();
        let db = tcp_host("db", open, "postgres");
        let nas = tcp_host("nas", open, "storage");
        Fixture::home(&[
            (
                ".ssh/config",
                format!(
                    "Include ~/.ssh/config.d/*\n\n{nas}\n{}\n{}\nHost nas\n    HostName 127.0.0.1\n",
                    tcp_host("web", open, "deploy"),
                    tcp_host("web-prod", open, "deploy"),
                ),
            ),
            (
                ".ssh/config.d/vps",
                format!("{}\n{db}", tcp_host("vps", closed, "admin")),
            ),
            (
                ".ssh/config.d/vps.bak",
                format!("{}\n{db}", tcp_host("vps", open, "travis")),
            ),
        ])
    }

    /// The absolute path of `rel`, as text.
    fn arg(&self, rel: &str) -> String {
        self.file(rel).display().to_string()
    }
}

/// `text` with the platform's separator for each `/`.
fn native(text: &str) -> String {
    text.replace('/', std::path::MAIN_SEPARATOR_STR)
}

/// A refusal up to its remedy, which each surface phrases its own way:
/// `vps changed since the report; run cleanup again.` reads `vps changed
/// since the report`.
fn refusal(s: &str) -> String {
    strip(s).split("; ").next().unwrap_or_default().to_string()
}

/// The core's combine as `rustorm combine <inputs> --keep nas --replace vps
/// --retire` makes it, after a preview whose fingerprints the commit
/// checks, as the UIs do. `change` runs between the two.
fn core_combine(f: &Fixture, change: impl FnOnce()) -> rustorm_core::Result<()> {
    core_combine_with(f, true, change)
}

/// [`core_combine`] with `--retire` as `retire` says.
fn core_combine_with(f: &Fixture, retire: bool, change: impl FnOnce()) -> rustorm_core::Result<()> {
    let request = rustorm_core::CombineRequest {
        inputs: [".ssh/config", ".ssh/config.d/extra", ".ssh/config.d/legacy"]
            .iter()
            .map(|r| f.file(r))
            .collect(),
        output: None,
        policy: rustorm_core::OnConflict::Fail,
        decisions: rustorm_core::host_decisions(&["nas".into()], &["vps".into()]).unwrap(),
        retire,
        ..Default::default()
    };
    let home = f.home.as_deref();
    let preview = request.preview(home)?;
    assert!(preview.is_ready(), "every conflict is decided");
    change();
    request
        .commit(Some(&preview.fingerprints), WriteOptions::default(), home)
        .map(|_| ())
}

/// Opens the TUI's Combine view, picks `extra` and `legacy` after the
/// root, previews, keeps nas and replaces vps.
fn tui_combine(app: &mut Tui) {
    press(app, 'M');
    assert_eq!(app.view_name(), Some("combine files"));
    for _ in 0..2 {
        app.handle(key(KeyCode::Down));
        press(app, ' ');
    }
    app.handle(key(KeyCode::Enter));
    assert_eq!(
        app.view_name(),
        Some("combine preview"),
        "{:?}",
        app.message()
    );
    for (host, k) in [("nas", 'k'), ("vps", 'r')] {
        press(app, 'g');
        for _ in 0..10 {
            if app.combine_conflict() == Some(host) {
                break;
            }
            app.handle(key(KeyCode::Down));
        }
        assert_eq!(app.combine_conflict(), Some(host));
        press(app, k);
    }
}

/// Opens the GUI's Combine dialog, chooses `extra` and `legacy`, keeps nas
/// and replaces vps.
fn gui_combine(h: &mut Harness<'static, Gui>) {
    click(h, "Combine…");
    assert!(h.state().combine().is_some(), "the dialog opens");
    click(h, "Merge ~/.ssh/config.d/extra");
    click(h, "Merge ~/.ssh/config.d/legacy");
    click(h, "Keep nas");
    click(h, "Replace vps");
}

/// [`gui_combine`] in the gpui app.
fn gpui_combine(g: &mut Gpui) {
    g.click("button:Combine…");
    g.click("button:check Merge ~/.ssh/config.d/extra");
    g.click("button:check Merge ~/.ssh/config.d/legacy");
    g.click("button:Keep nas");
    g.click("button:Replace vps");
}

/// par-19: combine the root with two inputs, two conflicts decided keep
/// and replace, retire on — through CLI flags, TUI keys, GUI clicks and the
/// core's preview and commit — leaves byte-identical trees, the backup and
/// both retired inputs included, and the same message.
// TESTMASTER: id=par-19 tier=? parallel=yes
#[test]
fn par_19_combine_decide_and_retire() {
    let mut p = Pair::of(Fixture::combine);

    tui_combine(&mut p.tui);
    press(&mut p.tui, 'R');
    p.tui.handle(key(KeyCode::Enter));
    assert_eq!(p.tui.view_name(), None, "{:?}", p.tui.message());

    gui_combine(&mut p.gui);
    click(&mut p.gui, "Retire merged files");
    click(&mut p.gui, "Write");
    assert!(p.gui.state().combine().is_none(), "the dialog closes");

    gpui_combine(&mut p.gpui);
    p.gpui.click("button:check Retire merged files");
    p.gpui.click("button:Write");
    assert!(p.gpui.read(|m| m.combine().is_none()), "the dialog closes");

    let out = cli(
        &p.l,
        &[
            "combine",
            &p.l.arg(".ssh/config"),
            &p.l.arg(".ssh/config.d/extra"),
            &p.l.arg(".ssh/config.d/legacy"),
            "--keep",
            "nas",
            "--replace",
            "vps",
            "--retire",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let said = p.agree(&out);
    assert!(
        said.contains(&native("combined 3 files into <DIR>/.ssh/config:")),
        "{said}"
    );
    assert!(
        said.ends_with(&native(
            "<DIR>/.ssh/config.d/legacy retired to <DIR>/.ssh/retired/legacy."
        )),
        "{said}"
    );

    core_combine(&p.c, || {}).unwrap();
    p.same_files();
    let tree = p.c.snapshot();
    assert!(!tree.contains_key(".ssh/config.d/extra"), "{tree:?}");
    assert!(!tree.contains_key(".ssh/config.d/legacy"), "{tree:?}");
    assert_eq!(tree[".ssh/retired/extra"], EXTRA);
    assert_eq!(tree[".ssh/retired/legacy"], LEGACY);
    assert_eq!(tree[".ssh/config~"], COMBINE_ROOT);
    let root = &tree[".ssh/config"];
    assert!(root.contains("HostName nas.local"), "nas kept: {root}");
    assert!(
        root.contains("HostName old-vps.example.com"),
        "vps replaced"
    );
    assert!(root.contains("Host printer\n") && root.contains("Host cam\n"));
    assert!(root.contains("Compression yes"));
}

/// par-20: an input changed on disk after the preview is refused alike in
/// the TUI, both GUIs and the core, and nothing is written. The CLI reads and
/// writes in one call, with no preview in between to go stale; run on the
/// changed input it merges the new text.
// TESTMASTER: id=par-20 tier=? parallel=yes
#[test]
fn par_20_combine_stale_refused() {
    let changed = LEGACY.replace("192.168.1.20", "192.168.1.21");
    let mut p = Pair::of(Fixture::combine);

    tui_combine(&mut p.tui);
    gui_combine(&mut p.gui);
    gpui_combine(&mut p.gpui);
    for f in [&p.t, &p.g, &p.x, &p.l] {
        std::fs::write(f.file(".ssh/config.d/legacy"), &changed).unwrap();
    }
    p.tui.handle(key(KeyCode::Enter));
    assert_eq!(p.tui.view_name(), Some("combine preview"), "the view stays");
    click(&mut p.gui, "Write");
    assert!(p.gui.state().combine().is_some(), "the dialog stays");
    p.gpui.click("button:Write");
    assert!(p.gpui.read(|m| m.combine().is_some()), "the dialog stays");

    let c = p.c.file(".ssh/config.d/legacy");
    let err = core_combine(&p.c, || std::fs::write(&c, &changed).unwrap()).unwrap_err();
    assert!(matches!(err, rustorm_core::Error::CombineStale(_)), "{err}");

    let t = p.t.norm(&refusal(p.tui.message().unwrap_or_default()));
    let g = p.g.norm(&refusal(&gui_message(&p.gui)));
    let x = p.x.norm(&refusal(&p.gpui.message()));
    let core = p.c.norm(&refusal(&err.to_string()));
    assert_eq!(
        t,
        native("<DIR>/.ssh/config.d/legacy changed since the preview")
    );
    assert_eq!(t, g, "TUI and GUI messages differ");
    assert_eq!(x, g, "gpui and GUI messages differ");
    assert_eq!(t, core, "the TUI and the core differ");
    let want = Fixture::combine();
    std::fs::write(want.file(".ssh/config.d/legacy"), &changed).unwrap();
    p.all_hold(&want.snapshot());

    // The preview is read again: the next write merges the new text.
    p.tui.handle(key(KeyCode::Enter));
    assert_eq!(p.tui.view_name(), None, "{:?}", p.tui.message());
    click(&mut p.gui, "Write");
    assert!(p.gui.state().combine().is_none(), "the dialog closes");
    p.gpui.click("button:Write");
    assert!(p.gpui.read(|m| m.combine().is_none()), "the dialog closes");
    let out = cli(
        &p.l,
        &[
            "combine",
            &p.l.arg(".ssh/config"),
            &p.l.arg(".ssh/config.d/extra"),
            &p.l.arg(".ssh/config.d/legacy"),
            "--keep",
            "nas",
            "--replace",
            "vps",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    p.agree(&out);
    core_combine_with(&p.c, false, || {}).unwrap();
    p.same_files();
    assert!(p.l.snapshot()[".ssh/config"].contains("192.168.1.21"));
}

/// Probes in the TUI's Cleanup view until every result has landed. The
/// probes may all land before the first look, so the proof that they ran is
/// the results on screen.
fn tui_probe(app: &mut Tui) {
    press(app, 'p');
    tui_wait(app);
    let shown = screen(app);
    assert!(
        shown.contains("only the copy works") && !shown.contains("not probed"),
        "{shown}"
    );
}

/// Steps the TUI until no probe runs, at most twenty seconds.
fn tui_wait(app: &mut Tui) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while app.is_probing() {
        assert!(
            std::time::Instant::now() < until,
            "TUI probes never finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        app.tick();
    }
}

/// Clicks Probe in the GUI's Cleanup dialog and steps frames until every
/// probe has landed.
fn gui_probe(h: &mut Harness<'static, Gui>) {
    click(h, "Probe");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while h.state().cleanup().unwrap().probing() {
        assert!(
            std::time::Instant::now() < until,
            "GUI probes never finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step();
    }
    settle(h);
}

/// Opens the gpui Cleanup dialog and probes until every result has landed.
fn gpui_cleanup(g: &mut Gpui) {
    g.click("button:Cleanup…");
    g.click("button:cleanup Probe");
    g.wait("probes", |m| !m.cleanup().unwrap().probing());
}

/// Opens the GUI's Cleanup dialog.
fn gui_cleanup(h: &mut Harness<'static, Gui>) {
    h.get_all_by_label_contains("Cleanup…")
        .last()
        .unwrap()
        .click();
    settle(h);
    assert!(h.state().cleanup().is_some(), "the dialog opens");
}

/// The core's report with every definition probed by the TCP connect
/// `rustorm cleanup` makes, each result recorded as it lands.
fn core_probed(ws: &Workspace, f: &Fixture) -> rustorm_core::CleanupReport {
    let mut report = ws.cleanup_report(None, &f.env());
    let targets = report.probe_targets(rustorm_core::DEFAULT_TIMEOUT);
    let mut results = Vec::new();
    rustorm_core::run_probes(
        &targets,
        &rustorm_core::TcpProber,
        rustorm_core::DEFAULT_JOBS,
        None,
        &mut |i, r| results.push((i, r)),
    );
    assert_eq!(results.len(), targets.len());
    for (i, r) in &results {
        report.record(&targets[*i], r);
    }
    report
}

/// par-21: cleanup — the copy that works is taken, the identical copy and
/// the dead block dropped, then the same-target pair folded — through
/// `rustorm cleanup --apply` and `--fold`, the TUI's `p`, `A` and `f`, the
/// GUI's Probe, Apply all and Fold, and the core's probes, apply and fold.
/// Every surface probes with the real TCP connect; byte-identical trees,
/// every backup included, and the same messages.
// TESTMASTER: id=par-21 tier=? parallel=no
#[test]
fn par_21_cleanup_apply_and_fold() {
    let mut p = Pair::of(Fixture::cleanup);

    // Probe, then apply every recommendation but the fold.
    press(&mut p.tui, 'X');
    assert_eq!(p.tui.view_name(), Some("cleanup"));
    tui_probe(&mut p.tui);
    gui_cleanup(&mut p.gui);
    gui_probe(&mut p.gui);
    gpui_cleanup(&mut p.gpui);
    let core = core_probed(&p.c.load(), &p.c);
    let g = p.g.norm(&p.gui.state().cleanup().unwrap().report().text());
    assert_eq!(g, p.c.norm(&core.text()), "GUI and core reports differ");
    assert!(g.contains("take the copy; only the copy works"), "{g}");
    let x = p.gpui.read(|m| m.cleanup().unwrap().report().text());
    assert_eq!(p.x.norm(&x), g, "gpui and GUI reports differ");
    let probed = cli(&p.l, &["cleanup"]);
    assert_eq!(probed.status.code(), Some(1), "{}", stderr(&probed));
    assert_eq!(p.l.norm(&stdout(&probed)), g, "CLI and GUI reports differ");

    press(&mut p.tui, 'A');
    click(&mut p.gui, "Apply all (3)");
    p.gpui.click("button:Apply all");
    let out = cli(&p.l, &["cleanup", "--apply"]);
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));
    let said = p.agree(&out);
    assert!(
        said.starts_with("vps: moved the copy from ~/.ssh/config.d/vps.bak into ~/.ssh/config.d/vps; only the copy works."),
        "{said}"
    );
    assert!(said.ends_with("1 finding remains."), "{said}");
    let mut ws = p.c.load();
    ws.apply_cleanup(&core, &core.applicable()).unwrap();
    ws.save(WriteOptions::default()).unwrap();
    p.same_files();

    // Fold web-prod into web.
    press(&mut p.tui, 'g');
    for _ in 0..5 {
        if p.tui
            .cleanup_selected()
            .is_some_and(|s| s.starts_with("same target"))
        {
            break;
        }
        p.tui.handle(key(KeyCode::Down));
    }
    press(&mut p.tui, 'f');
    click(&mut p.gui, "same target: web, web-prod");
    click(&mut p.gui, "Fold");
    let fold = p.gpui.read(|m| {
        let found = &m.cleanup().unwrap().report().findings;
        found.iter().position(|f| f.names == ["web", "web-prod"])
    });
    p.gpui.click(&format!("item:finding-{}", fold.unwrap()));
    p.gpui.click("button:Fold");
    let out = cli(&p.l, &["cleanup", "--fold", "web-prod"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(
        p.agree(&out),
        "web-prod folded into web in ~/.ssh/config. no findings remain."
    );
    let mut ws = p.c.load();
    let report = ws.cleanup_report(None, &p.c.env());
    ws.fold_host(&report, "web-prod").unwrap();
    ws.save(WriteOptions::default()).unwrap();
    p.same_files();

    let tree = p.c.snapshot();
    let open = ports().open;
    assert!(tree[".ssh/config.d/vps"].contains(&format!("Port {open}\n    User travis")));
    assert!(!tree[".ssh/config.d/vps.bak"].contains("Host "), "{tree:?}");
    assert!(
        tree[".ssh/config"].contains("Host web web-prod\n"),
        "{tree:?}"
    );
    assert_eq!(tree[".ssh/config"].matches("Host nas").count(), 1);
    for backup in [
        ".ssh/config~",
        ".ssh/config.d/.vps~",
        ".ssh/config.d/.vps.bak~",
    ] {
        assert!(tree.contains_key(backup), "{backup}: {tree:?}");
    }
}

/// par-22: a copy changed on disk after the report is refused alike as
/// stale in the TUI, the GUI, the CLI's terminal prompts and the core;
/// nothing is written.
// TESTMASTER: id=par-22 tier=? parallel=no
#[test]
fn par_22_cleanup_stale_refused() {
    let changed = std::fs::read_to_string(Fixture::cleanup().file(".ssh/config.d/vps.bak"))
        .unwrap()
        .replacen("User travis", "User travis2", 1);
    let mut p = Pair::of(Fixture::cleanup);

    press(&mut p.tui, 'X');
    tui_probe(&mut p.tui);
    gui_cleanup(&mut p.gui);
    gui_probe(&mut p.gui);
    gpui_cleanup(&mut p.gpui);
    let core = core_probed(&p.c.load(), &p.c);
    for f in [&p.t, &p.g, &p.x, &p.c] {
        std::fs::write(f.file(".ssh/config.d/vps.bak"), &changed).unwrap();
    }
    press(&mut p.tui, 'A');
    click(&mut p.gui, "Apply all (3)");
    p.gpui.click("button:Apply all");
    let mut ws = p.c.load();
    let err = ws.apply_cleanup(&core, &core.applicable()).unwrap_err();
    assert!(matches!(err, rustorm_core::Error::CleanupStale(_)), "{err}");

    // The CLI on a terminal: the report is probed and printed, the copy
    // changes while the first prompt waits, then every recommendation but
    // the fold is answered `a`.
    let mut child = cli_cmd(&p.l)
        .env("RUSTORM_ASSUME_TTY", "1")
        .arg("cleanup")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err_pipe = child.stderr.take().unwrap();
    let mut seen = Vec::new();
    let mut buf = [0u8; 256];
    while !String::from_utf8_lossy(&seen).contains("[a]pply") {
        let n = err_pipe.read(&mut buf).unwrap();
        assert!(n > 0, "no prompt: {}", String::from_utf8_lossy(&seen));
        seen.extend_from_slice(&buf[..n]);
    }
    std::fs::write(p.l.file(".ssh/config.d/vps.bak"), &changed).unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(b"a\na\na\ns\n").unwrap();
    drop(input);
    err_pipe.read_to_end(&mut seen).unwrap();
    let mut out = child.wait_with_output().unwrap();
    out.stderr = seen;
    assert_eq!(out.status.code(), Some(1), "{}", stderr(&out));

    let t = refusal(p.tui.message().unwrap_or_default());
    let g = refusal(&gui_message(&p.gui));
    let x = refusal(&p.gpui.message());
    assert_eq!(t, "vps changed since the report");
    assert_eq!(t, g, "TUI and GUI messages differ");
    assert_eq!(x, g, "gpui and GUI messages differ");
    assert_eq!(t, refusal(&err.to_string()), "the TUI and the core differ");
    assert!(
        stderr(&out).contains(&format!("error: {err}\n")),
        "{}",
        stderr(&out)
    );
    let want = Fixture::cleanup();
    std::fs::write(want.file(".ssh/config.d/vps.bak"), &changed).unwrap();
    p.all_hold(&want.snapshot());
}

// ----- automatic resolution (par-23 .. par-25) -----

/// A stub ssh that logs in only where the candidate's HostName is
/// 10.10.0.9, so every surface's login probes agree (D40).
#[cfg(unix)]
const AUTO_SSH: &str =
    "#!/bin/sh\ngrep -q '10.10.0.9' \"$2\" && exit 0\necho 'Permission denied (publickey).' >&2\nexit 255\n";
#[cfg(windows)]
const AUTO_SSH: &str =
    "@echo off\r\nfindstr /C:\"10.10.0.9\" \"%~2\" >nul && exit 0\r\n>&2 echo Permission denied (publickey).\r\nexit 255\r\n";

/// The stub ssh, written once outside every fixture so no snapshot holds
/// it.
fn auto_ssh() -> &'static Path {
    static STUB: OnceLock<(tempfile::TempDir, PathBuf)> = OnceLock::new();
    &STUB.get_or_init(|| stub("ssh", AUTO_SSH)).1
}

/// Steps the GUI until `done` holds, at most twenty seconds.
fn gui_wait(h: &mut Harness<'static, Gui>, what: &str, done: impl Fn(&Gui) -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !done(h.state()) {
        assert!(
            std::time::Instant::now() < until,
            "GUI {what} never finished"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.step();
    }
    settle(h);
}

impl Fixture {
    /// The reconcile example without the orphan, so cypress.bak holds only
    /// duplicates: cypressPro contradicts (only the copy logs in),
    /// cypressPro-ext is identical and lab-1 differs only in metadata.
    fn auto_reconcile() -> Fixture {
        let bak = BAK.replace("\nHost printer\n    HostName 192.168.1.20\n", "");
        Fixture::home(&[
            (".ssh/config", RECONCILE_ROOT.to_string()),
            (".ssh/config.d/cypress", CYPRESS.to_string()),
            (".ssh/config.d/cypress.bak", bak),
        ])
    }

    /// Two files to combine: `web` identical after normalization, `nas`
    /// contradicting where only b's definition logs in, `db` contradicting
    /// where neither does.
    fn auto_combine() -> Fixture {
        Fixture::home(&[
            (".ssh/config", RECONCILE_ROOT.to_string()),
            (
                ".ssh/a",
                "Host web\n    HostName web.example.com\n    User deploy\n\nHost nas\n    HostName 10.10.0.2\n\nHost db\n    HostName db.example.com\n".to_string(),
            ),
            (
                ".ssh/b",
                "Host web\n    hostname   web.example.com\n    User deploy\n\nHost nas\n    HostName 10.10.0.9\n\nHost db\n    HostName db.internal\n\nHost extra\n    HostName extra.lan\n".to_string(),
            ),
        ])
    }
}

/// The TUI's screen holds `text`.
#[track_caller]
fn tui_shows(app: &mut Tui, text: &str) {
    let shown = screen(app);
    assert!(
        shown.contains(text),
        "no {text:?} on the TUI's screen: {shown}"
    );
}

/// Opens the TUI's Combine view and picks `~/.ssh/a` as the base and
/// `~/.ssh/b` as the input, highlighted.
fn tui_pick_a_and_b(app: &mut Tui) {
    press(app, 'M');
    for f in ["~/.ssh/a", "~/.ssh/b"] {
        press(app, 't');
        typ(app, f);
        app.handle(key(KeyCode::Enter));
    }
    // The root starts picked.
    press(app, 'g');
    press(app, ' ');
    press(app, 'G');
}

/// [`tui_pick_a_and_b`] in the gpui app.
fn gpui_pick_a_and_b(g: &mut Gpui) {
    g.click("button:Combine…");
    for f in ["~/.ssh/a", "~/.ssh/b"] {
        g.type_into("field:File to add", f);
        g.click("button:combine Add");
    }
    g.click("button:radio Base ~/.ssh/a");
}

/// Highlights the conflict `host` in the TUI's Combine preview.
#[track_caller]
fn tui_conflict(app: &mut Tui, host: &str) {
    press(app, 'g');
    for _ in 0..10 {
        if app.combine_conflict() == Some(host) {
            return;
        }
        app.handle(key(KeyCode::Down));
    }
    panic!("{host} not in the TUI's Combine preview");
}

/// par-23: `rustorm reconcile --apply` and the GUI's Conflicts dialog
/// (Probe, then Apply) resolve every duplicate alike — the identical copy,
/// the metadata-only one and the one only the copy logs in to — and
/// retire the emptied cypress.bak, leaving byte-identical trees with
/// backups, and the GUI says only what the CLI printed.
// TESTMASTER: id=par-23 tier=? parallel=yes
#[test]
fn par_23_reconcile_apply_automatic() {
    let mut p = Pair::auto(Fixture::auto_reconcile);
    conflicts(&mut p.gui);
    assert!(
        p.gui
            .query_by_label("2 resolved automatically, 1 need you.")
            .is_some(),
        "the panel counts before probing"
    );
    click(&mut p.gui, "Probe");
    gui_wait(&mut p.gui, "probes", |a| {
        !a.conflicts().unwrap().auto().probing()
    });
    assert!(p
        .gui
        .query_by_label("3 resolved automatically, 0 need you.")
        .is_some());
    click(&mut p.gui, "Apply (3)");

    p.gpui.click("button:Conflicts…");
    p.gpui
        .assert_drawn("auto:summary:2 resolved automatically, 1 need you.");
    p.gpui.click("button:Probe");
    p.gpui
        .wait("probes", |m| !m.conflicts().unwrap().auto().probing());
    p.gpui
        .assert_drawn("auto:summary:3 resolved automatically, 0 need you.");
    p.gpui.click("button:Apply auto");

    press(&mut p.tui, 'C');
    tui_shows(&mut p.tui, "2 resolved automatically, 1 need you.");
    press(&mut p.tui, 'P');
    tui_wait(&mut p.tui);
    tui_shows(&mut p.tui, "3 resolved automatically, 0 need you.");
    press(&mut p.tui, 'A');

    let out = cli(&p.l, &["reconcile", "--apply"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let said = p.agree(&out);
    assert!(
        said.starts_with("cypressPro: only this one logs in: keeps ~/.ssh/config.d/cypress.bak"),
        "{said}"
    );
    assert!(
        said.contains("~/.ssh/config.d/cypress.bak retired to ~/.ssh/retired/cypress.bak."),
        "{said}"
    );
    assert!(
        said.ends_with("3 resolved automatically, 0 need you."),
        "{said}"
    );

    let mut ws = p.c.load();
    let mut plan = ws.resolve_plan(None, &p.c.env());
    plan.probe(
        &rustorm_core::SshProber {
            program: auto_ssh().to_path_buf(),
        },
        rustorm_core::DEFAULT_TIMEOUT,
        rustorm_core::DEFAULT_JOBS,
        None,
        &mut |_| {},
    );
    let applied = ws.apply_plan(&plan).unwrap().value;
    for &f in &applied.retire {
        ws.reload_file(f).unwrap();
    }
    ws.save(WriteOptions::default()).unwrap();
    for f in applied.retire {
        ws.retire_file(f).unwrap();
    }
    let tree = p.c.snapshot();
    p.all_hold(&tree);
    assert!(tree.contains_key(".ssh/retired/cypress.bak"), "{tree:?}");
    assert!(tree[".ssh/config.d/cypress"].contains("HostName 10.10.0.9"));
}

/// par-24: `rustorm combine a b --keep db` and the GUI's Combine dialog
/// (Probe, Keep db, Write) resolve web (identical) and nas (only b logs in)
/// automatically and keep db as decided, leaving byte-identical trees
/// with the backup, and the GUI says only what the CLI printed.
// TESTMASTER: id=par-24 tier=? parallel=yes
#[test]
fn par_24_combine_automatic() {
    let mut p = Pair::auto(Fixture::auto_combine);
    click(&mut p.gui, "Combine…");
    for f in ["~/.ssh/a", "~/.ssh/b"] {
        type_into(&mut p.gui, "File to add", f);
        click(&mut p.gui, "Add");
    }
    click(&mut p.gui, "Base ~/.ssh/a");
    assert_eq!(
        p.gui.state().combine().unwrap().auto_summary().as_deref(),
        Some("1 resolved automatically, 2 need you.")
    );
    click(&mut p.gui, "Probe");
    gui_wait(&mut p.gui, "probes", |a| {
        !a.combine().unwrap().auto().unwrap().probing()
    });
    assert_eq!(
        p.gui.state().combine().unwrap().auto_summary().as_deref(),
        Some("2 resolved automatically, 1 need you.")
    );
    assert!(
        p.gui.query_by_label("Keep nas").is_none(),
        "nas resolved itself"
    );
    click(&mut p.gui, "Keep db");
    click(&mut p.gui, "Write");
    assert!(
        p.gui.state().combine().is_none(),
        "{}",
        p.gui.state().status()
    );

    gpui_pick_a_and_b(&mut p.gpui);
    p.gpui
        .assert_drawn("combine:auto:1 resolved automatically, 2 need you.");
    p.gpui.click("button:combine Probe");
    p.gpui.wait("probes", |m| {
        !m.combine().unwrap().auto().unwrap().probing()
    });
    p.gpui
        .assert_drawn("combine:auto:2 resolved automatically, 1 need you.");
    p.gpui.click("button:Keep db");
    p.gpui.click("button:Write");
    assert!(
        p.gpui.read(|m| m.combine().is_none()),
        "{}",
        p.gpui.message()
    );

    tui_pick_a_and_b(&mut p.tui);
    p.tui.handle(key(KeyCode::Enter));
    tui_shows(&mut p.tui, "1 resolved automatically, 2 need you.");
    press(&mut p.tui, 'P');
    tui_wait(&mut p.tui);
    tui_shows(&mut p.tui, "2 resolved automatically, 1 need you.");
    tui_conflict(&mut p.tui, "db");
    press(&mut p.tui, 'k');
    p.tui.handle(key(KeyCode::Enter));
    assert_eq!(p.tui.view_name(), None, "{:?}", p.tui.message());

    let (a, b) = (p.l.arg(".ssh/a"), p.l.arg(".ssh/b"));
    let out = cli(&p.l, &["combine", &a, &b, "--keep", "db"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let said = p.agree(&out);
    assert!(said.contains("web: identical: "), "{said}");
    assert!(said.contains("nas: only this one logs in: "), "{said}");
    assert!(
        said.ends_with("(2 resolved automatically, 0 need you)."),
        "{said}"
    );

    let request = rustorm_core::CombineRequest {
        inputs: vec![p.c.file(".ssh/a"), p.c.file(".ssh/b")],
        output: None,
        policy: rustorm_core::OnConflict::Auto,
        decisions: rustorm_core::host_decisions(&["db".into()], &[]).unwrap(),
        retire: false,
        ..Default::default()
    };
    let home = p.c.home.as_deref();
    let mut plan = request.resolve(home).unwrap();
    let db = plan.find("db").unwrap();
    plan.decide(db, 0).unwrap();
    plan.probe(
        &rustorm_core::SshProber {
            program: auto_ssh().to_path_buf(),
        },
        rustorm_core::DEFAULT_TIMEOUT,
        rustorm_core::DEFAULT_JOBS,
        None,
        &mut |_| {},
    );
    request
        .commit_with(None, WriteOptions::default(), home, Some(&plan))
        .unwrap();
    let tree = p.c.snapshot();
    p.all_hold(&tree);
    assert!(tree[".ssh/a"].contains("HostName 10.10.0.9"), "{tree:?}");
    assert!(
        tree[".ssh/a"].contains("HostName db.example.com"),
        "{tree:?}"
    );
}

/// par-26: `rustorm combine --file-section b=bee --keep nas --replace db
/// --no-probe` and the GUI's Combine dialog (the Section field, Keep, and
/// the later lines of db's one change) leave byte-identical trees with
/// backups and the same message, and match the core.
// TESTMASTER: id=par-26 tier=? parallel=yes
#[test]
fn par_26_combine_sections_and_chunks() {
    let mut p = Pair::auto(Fixture::auto_combine);
    click(&mut p.gui, "Combine…");
    for f in ["~/.ssh/a", "~/.ssh/b"] {
        type_into(&mut p.gui, "File to add", f);
        click(&mut p.gui, "Add");
    }
    click(&mut p.gui, "Base ~/.ssh/a");
    type_into(&mut p.gui, "Section for ~/.ssh/b", "bee");
    click(&mut p.gui, "Keep nas");
    click(&mut p.gui, "Use later for change 1 of db");
    click(&mut p.gui, "Write");
    assert!(
        p.gui.state().combine().is_none(),
        "{}",
        p.gui.state().status()
    );

    gpui_pick_a_and_b(&mut p.gpui);
    p.gpui.type_into("field:Section for ~/.ssh/b", "bee");
    p.gpui.click("button:Keep nas");
    p.gpui.click("item:Use later for change 1 of db");
    p.gpui.click("button:Write");
    assert!(
        p.gpui.read(|m| m.combine().is_none()),
        "{}",
        p.gpui.message()
    );

    tui_pick_a_and_b(&mut p.tui);
    press(&mut p.tui, 's');
    typ(&mut p.tui, "bee");
    p.tui.handle(key(KeyCode::Enter));
    p.tui.handle(key(KeyCode::Enter));
    tui_conflict(&mut p.tui, "nas");
    press(&mut p.tui, 'k');
    tui_conflict(&mut p.tui, "db");
    p.tui.handle(key(KeyCode::Right));
    p.tui.handle(key(KeyCode::Enter));
    assert_eq!(p.tui.view_name(), None, "{:?}", p.tui.message());

    let (a, b) = (p.l.arg(".ssh/a"), p.l.arg(".ssh/b"));
    let spec = format!("{b}=bee");
    let out = cli(
        &p.l,
        &[
            "combine",
            &a,
            &b,
            "--file-section",
            &spec,
            "--keep",
            "nas",
            "--replace",
            "db",
            "--no-probe",
        ],
    );
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let said = p.agree(&out);
    assert!(said.contains("web: identical: "), "{said}");

    let mut request = rustorm_core::CombineRequest {
        inputs: vec![p.c.file(".ssh/a"), p.c.file(".ssh/b")],
        policy: rustorm_core::OnConflict::Auto,
        decisions: rustorm_core::host_decisions(&["nas".into()], &["db".into()]).unwrap(),
        ..Default::default()
    };
    request.sections.insert(p.c.file(".ssh/b"), "bee".into());
    let home = p.c.home.as_deref();
    request.commit(None, WriteOptions::default(), home).unwrap();
    let tree = p.c.snapshot();
    p.all_hold(&tree);
    let merged = &tree[".ssh/a"];
    assert!(
        merged.contains("section: bee") && merged.contains("HostName db.internal"),
        "{merged}"
    );
    assert!(
        merged.find("Host extra").unwrap() < merged.find("section: other").unwrap(),
        "{merged}"
    );
}

/// par-25: `rustorm cleanup --apply --auth` and the GUI's Cleanup dialog
/// (Log in with ssh, Probe, Apply all) apply every automatic resolution
/// alike, leaving byte-identical trees with backups and the same message.
// TESTMASTER: id=par-25 tier=? parallel=yes
#[test]
fn par_25_cleanup_apply_automatic() {
    let mut p = Pair::auto(Fixture::auto_reconcile);
    gui_cleanup(&mut p.gui);
    assert!(p
        .gui
        .query_by_label("2 resolved automatically, 1 need you.")
        .is_some());
    click(&mut p.gui, "Log in with ssh");
    click(&mut p.gui, "Probe");
    gui_wait(&mut p.gui, "probes", |a| !a.cleanup().unwrap().probing());
    assert!(p
        .gui
        .query_by_label("3 resolved automatically, 0 need you.")
        .is_some());
    click(&mut p.gui, "Apply all (3)");

    p.gpui.click("button:Cleanup…");
    p.gpui
        .assert_drawn("cleanup:auto:2 resolved automatically, 1 need you.");
    p.gpui.click("button:check Log in with ssh");
    p.gpui.click("button:cleanup Probe");
    p.gpui.wait("probes", |m| !m.cleanup().unwrap().probing());
    p.gpui
        .assert_drawn("cleanup:auto:3 resolved automatically, 0 need you.");
    p.gpui.click("button:Apply all");

    press(&mut p.tui, 'X');
    press(&mut p.tui, 'P');
    tui_wait(&mut p.tui);
    press(&mut p.tui, 'A');

    let out = cli(&p.l, &["cleanup", "--apply", "--auth"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let said = p.agree(&out);
    assert!(said.ends_with("no findings remain."), "{said}");

    let mut ws = p.c.load();
    let mut report = ws.cleanup_report(None, &p.c.env());
    let ssh = rustorm_core::SshProber {
        program: auto_ssh().to_path_buf(),
    };
    report.probe(
        &ssh,
        rustorm_core::DEFAULT_TIMEOUT,
        rustorm_core::DEFAULT_JOBS,
        None,
        &mut |_, _| {},
    );
    report.probe_plan(
        &ssh,
        rustorm_core::DEFAULT_TIMEOUT,
        rustorm_core::DEFAULT_JOBS,
        None,
        &mut |_| {},
    );
    ws.apply_cleanup(&report, &report.applicable()).unwrap();
    ws.save(WriteOptions::default()).unwrap();
    let tree = p.c.snapshot();
    p.all_hold(&tree);
}
