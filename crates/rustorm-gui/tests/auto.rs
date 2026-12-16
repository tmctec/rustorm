//! Automatic resolution in the GUI's Conflicts…, Combine… and Cleanup…
//! dialogs (plan dugong, step 4; auto-10, auto-13, auto-14).
//!
//! The Conflicts and Cleanup tests run on docs/cli.md's reconcile example
//! under a temporary home directory:
//!
//! ```text
//! ~/.ssh/config                Include ~/.ssh/config.d/*; host github
//! ~/.ssh/config.d/cypress      cypressPro, cypressPro-ext, lab-1 (with a location)
//! ~/.ssh/config.d/cypress.bak  the same three (cypressPro's HostName differs), printer
//! ```
//!
//! Unprobed, cypressPro-ext is identical and lab-1 differs only in
//! metadata, so both resolve automatically; cypressPro's HostName
//! contradicts and needs you until a login decides it. Logins go through
//! a stub ssh that works only for HostName 10.10.0.9, the copy's.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{settle, shown, shown_contains};
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::Harness;
use rustorm_core::{
    host_decisions, CombineRequest, Env, OnConflict, ProbeResult, ProbeStatus, ProbeTarget, Prober,
    SshProber, Workspace, WriteOptions,
};
use rustorm_gui::App;

const ROOT: &str =
    "Include ~/.ssh/config.d/*\n\nHost github\n    HostName github.com\n    User git\n";
const CYPRESS: &str = "Host cypressPro\n    HostName 10.10.0.2\n    User travis\n\nHost cypressPro-ext\n    HostName cypress.example.com\n    User travis\n    Port 2222\n\n# location: Austin DC, rack 4\nHost lab-1\n    HostName 10.10.0.30\n    User travis\n";
const BAK: &str = "Host cypressPro\n    HostName 10.10.0.9\n    User travis\n\n# old box\nHost cypressPro-ext\n    hostname   cypress.example.com\n    User travis\n    Port 2222\n\nHost lab-1\n    HostName 10.10.0.30\n    User travis\n\nHost printer\n    HostName 192.168.1.20\n";

/// Logs in only where the candidate's HostName is 10.10.0.9.
#[cfg(unix)]
const STUB_SSH: (&str, &str) = ("bin/ssh", "#!/bin/sh\ngrep -q '10.10.0.9' \"$2\" && exit 0\necho 'Permission denied (publickey).' >&2\nexit 255\n");
#[cfg(windows)]
const STUB_SSH: (&str, &str) = ("bin/ssh.cmd", "@echo off\r\nfindstr /C:\"10.10.0.9\" \"%~2\" >nul && exit 0\r\n>&2 echo Permission denied (publickey).\r\nexit 255\r\n");

/// The checkbox that turns the logins on open on and off.
const PROBE_TOGGLE: &str = "Probe with ssh";

const BAK_LABEL: &str = "~/.ssh/config.d/cypress.bak";

struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new() -> Home {
        let home = Home {
            dir: tempfile::tempdir().unwrap(),
        };
        home.write(".ssh/config", ROOT);
        home.write(".ssh/config.d/cypress", CYPRESS);
        home.write(".ssh/config.d/cypress.bak", BAK);
        home.write(STUB_SSH.0, STUB_SSH.1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(home.path(STUB_SSH.0), fs::Permissions::from_mode(0o755)).unwrap();
        }
        home
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.path(rel)).unwrap()
    }

    fn env(&self) -> Env {
        Env {
            user: None,
            home: Some(self.dir.path().to_path_buf()),
        }
    }

    fn ssh(&self) -> SshProber {
        SshProber {
            program: self.path(STUB_SSH.0),
        }
    }

    fn harness_with(&self, prober: Arc<dyn Prober>) -> Harness<'static, App> {
        let app = App::with_env(self.path(".ssh/config"), self.env())
            .unwrap()
            .with_prober(prober);
        Self::show(app)
    }

    fn show(app: App) -> Harness<'static, App> {
        let mut h = Harness::builder()
            .with_size([1500.0, 1000.0])
            .build_ui_state(|ui, app: &mut App| app.show(ui), app);
        settle(&mut h);
        h
    }

    fn harness(&self) -> Harness<'static, App> {
        self.harness_with(Arc::new(self.ssh()))
    }

    fn load(&self) -> Workspace {
        Workspace::load_with_home(self.path(".ssh/config"), Some(self.dir.path())).unwrap()
    }

    /// Every file under `~/.ssh` and its bytes, by relative path.
    fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for e in fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(base, &p, out);
                } else {
                    let rel = p.strip_prefix(base).unwrap().to_path_buf();
                    out.insert(rel, fs::read(&p).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(self.dir.path(), &self.path(".ssh"), &mut out);
        out
    }

    /// `rustorm reconcile --apply` through the core: the plan, probed
    /// with the stub when `probe`, applied, saved, backup-named files
    /// left with no host retired.
    fn core_apply(&self, probe: bool) {
        let mut ws = self.load();
        let mut plan = ws.resolve_plan(None, &self.env());
        if probe {
            plan.probe(&self.ssh(), Duration::from_secs(5), 4, None, &mut |_| {});
        }
        let applied = ws.apply_plan(&plan).unwrap().value;
        for &f in &applied.retire {
            ws.reload_file(f).unwrap();
        }
        ws.save(WriteOptions::default()).unwrap();
        for f in applied.retire {
            ws.retire_file(f).unwrap();
        }
    }
}

/// A login prober that holds every probe until released, counting the
/// probes that finished.
struct Held {
    open: AtomicBool,
    started: AtomicUsize,
    finished: AtomicUsize,
}

impl Held {
    fn new() -> Arc<Held> {
        Arc::new(Held {
            open: AtomicBool::new(false),
            started: AtomicUsize::new(0),
            finished: AtomicUsize::new(0),
        })
    }

    /// Waits until `n` probes run: Stop keeps one that has not started
    /// from ever starting.
    fn wait_started(&self, n: usize) {
        let until = Instant::now() + Duration::from_secs(10);
        while self.started.load(Ordering::SeqCst) < n {
            assert!(Instant::now() < until, "{n} probes never started");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Prober for Held {
    fn probe(&self, _: &ProbeTarget) -> ProbeResult {
        self.started.fetch_add(1, Ordering::SeqCst);
        while !self.open.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.finished.fetch_add(1, Ordering::SeqCst);
        ProbeResult {
            status: ProbeStatus::Works,
            detail: None,
        }
    }
}

fn click(h: &mut Harness<'static, App>, label: &str) {
    h.get_all_by_label(label)
        .last()
        .unwrap_or_else(|| panic!("no node labelled {label:?}"))
        .click();
    settle(h);
}

fn disabled(h: &Harness<'static, App>, label: &str) -> bool {
    h.get_all_by_label(label)
        .last()
        .unwrap_or_else(|| panic!("no node labelled {label:?}"))
        .accesskit_node()
        .is_disabled()
}

/// Steps frames until `done` holds, at most ten seconds.
fn wait(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done(h.state()) {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    settle(h);
}

fn open_conflicts(h: &mut Harness<'static, App>) {
    h.get_all_by_label_contains("Conflicts…")
        .last()
        .unwrap()
        .click();
    settle(h);
    assert!(h.state().conflicts().is_some(), "Conflicts dialog open");
}

/// The Conflicts panel's reason lines, in plan order.
fn reasons(h: &Harness<'static, App>) -> Vec<String> {
    let s = h.state();
    let auto = s.conflicts().expect("dialog open").auto();
    auto.plan().items.iter().map(|i| i.line()).collect()
}

/// The hosts the Conflicts panel offers a choice for.
fn to_decide(h: &Harness<'static, App>) -> Vec<String> {
    let s = h.state();
    let auto = s.conflicts().expect("dialog open").auto();
    auto.need_you()
        .into_iter()
        .map(|i| auto.plan().items[i].name.clone())
        .collect()
}

fn use_label(file: &str, line: usize, host: &str) -> String {
    format!("Use {file}:{line} for {host}")
}

/// No reason line describes the order of files as their age.
fn no_age_words(lines: &[String]) {
    for l in lines {
        for w in ["older", "earlier", "later", "newest", "oldest"] {
            assert!(!l.contains(w), "{l:?} describes file order as age");
        }
    }
}

// TESTMASTER: id=auto-13 tier=? parallel=yes
/// auto-13 (Conflicts): the dialog counts what resolves automatically and
/// what needs you, one Apply writes every automatic resolution as `rustorm
/// reconcile --apply` does, and only the host that needs you is offered a
/// choice; choosing its side and applying again clears it.
#[test]
fn auto_13_gui_conflicts_apply_all_automatic_then_decide_the_rest() {
    let gui = Home::new();
    let core = Home::new();
    let mut h = gui.harness();
    open_conflicts(&mut h);
    assert!(shown(&h, "2 resolved automatically, 1 need you."));
    assert_eq!(to_decide(&h), ["cypressPro"]);
    assert!(shown(
        &h,
        &use_label("~/.ssh/config.d/cypress", 1, "cypressPro")
    ));
    assert!(shown(&h, &use_label(BAK_LABEL, 1, "cypressPro")));
    assert!(
        h.query_by_label_contains("for lab-1").is_none(),
        "a resolved host offers no choice"
    );
    assert!(!disabled(&h, "Apply (2)"));
    click(&mut h, "Apply (2)");

    core.core_apply(false);
    assert_eq!(gui.snapshot(), core.snapshot(), "files match the core");
    let status = h.state().status().to_string();
    assert!(
        status.starts_with("cypressPro-ext: identical: keeps ~/.ssh/config.d/cypress"),
        "{status}"
    );
    assert!(
        status.ends_with("cypressPro: need you: HostName differs; not probed. 2 resolved automatically, 1 need you."),
        "{status}"
    );
    // Only the host that needs you is left.
    assert!(shown(&h, "0 resolved automatically, 1 need you."));
    assert_eq!(to_decide(&h), ["cypressPro"]);
    assert!(disabled(&h, "Apply (0)"));

    click(&mut h, &use_label(BAK_LABEL, 1, "cypressPro"));
    assert!(shown(
        &h,
        "0 resolved automatically, 1 by your choice, 0 need you."
    ));
    assert!(to_decide(&h).is_empty());
    click(&mut h, "Apply (1)");
    assert!(
        h.state().conflicts().is_none(),
        "the dialog closes once no pair is left"
    );
    let cypress = gui.read(".ssh/config.d/cypress");
    assert!(cypress.contains("HostName 10.10.0.9"), "{cypress}");
    let bak = gui.read(".ssh/config.d/cypress.bak");
    assert!(
        bak.contains("Host printer") && !bak.contains("cypressPro") && !bak.contains("lab-1"),
        "only the orphan stays in the copy: {bak}"
    );
}

// TESTMASTER: id=auto-14 tier=? parallel=yes
/// auto-14 (Conflicts): every reason names the rule that decided it, a
/// login decides the contradicting host, and no reason calls file order
/// age.
#[test]
fn auto_14_gui_conflicts_reasons_state_the_rule() {
    let gui = Home::new();
    let core = Home::new();
    let mut h = gui.harness();
    open_conflicts(&mut h);
    let before = reasons(&h);
    assert_eq!(
        before,
        [
            "cypressPro: need you: HostName differs; not probed.",
            "cypressPro-ext: identical: keeps ~/.ssh/config.d/cypress, drops ~/.ssh/config.d/cypress.bak.",
            "lab-1: metadata only: keeps the definition with metadata in ~/.ssh/config.d/cypress, drops ~/.ssh/config.d/cypress.bak.",
        ]
    );
    for l in &before {
        assert!(shown(&h, l), "the panel shows {l:?}");
    }
    click(&mut h, "Probe");
    wait(&mut h, "the logins", |a| {
        !a.conflicts().unwrap().auto().probing()
    });
    let after = reasons(&h);
    assert_eq!(
        after[0],
        "cypressPro: only this one logs in: keeps ~/.ssh/config.d/cypress.bak (~/.ssh/config.d/cypress: auth failure)."
    );
    assert!(shown(&h, &after[0]));
    assert!(shown(&h, "3 resolved automatically, 0 need you."));
    no_age_words(&after);
    click(&mut h, "Apply (3)");
    core.core_apply(true);
    assert_eq!(gui.snapshot(), core.snapshot(), "files match the core");
}

// TESTMASTER: id=auto-10 tier=? parallel=yes
/// auto-10 (Conflicts, Combine, Cleanup): closing a dialog while its
/// logins run writes nothing, even once the probes return.
#[test]
fn auto_10_gui_close_mid_probe_writes_nothing() {
    let home = Home::new();
    let before = home.snapshot();
    let held = Held::new();
    let mut h = home.harness_with(held.clone());

    open_conflicts(&mut h);
    click(&mut h, "Probe");
    assert!(h.state().conflicts().unwrap().auto().probing());
    assert!(disabled(&h, "Apply (2)"), "no Apply while probing");
    h.key_press(egui::Key::Escape);
    settle(&mut h);
    assert!(h.state().conflicts().is_none(), "Esc closes the dialog");

    h.get_all_by_label("Combine…").last().unwrap().click();
    settle(&mut h);
    click(&mut h, "Merge ~/.ssh/config.d/cypress");
    click(&mut h, "Merge ~/.ssh/config.d/cypress.bak");
    click(&mut h, "Probe");
    assert!(h.state().combine().unwrap().auto().unwrap().probing());
    assert!(disabled(&h, "Write"), "no Write while probing");
    click(&mut h, "Cancel");
    assert!(h.state().combine().is_none());

    h.get_all_by_label_contains("Cleanup…")
        .last()
        .unwrap()
        .click();
    settle(&mut h);
    h.state_mut().cleanup_set_auth(true);
    h.state_mut().cleanup_probe();
    settle(&mut h);
    assert!(h.state().cleanup().unwrap().auto().probing());
    h.state_mut().close_cleanup();
    settle(&mut h);

    held.open.store(true, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
        h.step();
    }
    assert!(held.finished.load(Ordering::SeqCst) > 0, "the probes ran");
    assert_eq!(home.snapshot(), before, "nothing was written");
    assert!(!home.path(".ssh/config.d/cypress~").exists());
}

#[test]
fn auto_13_gui_automatic_ssh_probes_start_and_can_stop() {
    let home = Home::new();
    let before = home.snapshot();
    let held = Held::new();
    let app = App::with_env(home.path(".ssh/config"), home.env())
        .unwrap()
        .with_prober(held.clone())
        .with_automatic_ssh_probes();
    let mut h = Home::show(app);

    open_conflicts(&mut h);
    assert!(h.state().conflicts().unwrap().auto().probing());
    click(&mut h, "Stop");
    assert!(!h.state().conflicts().unwrap().auto().probing());
    assert!(!disabled(&h, "Apply (2)"));
    click(&mut h, PROBE_TOGGLE);
    assert!(h.state().conflicts().unwrap().auto().probing());
    h.state_mut().close_conflicts();
    settle(&mut h);

    h.get_all_by_label("Combine…").last().unwrap().click();
    settle(&mut h);
    click(&mut h, "Merge ~/.ssh/config.d/cypress");
    click(&mut h, "Merge ~/.ssh/config.d/cypress.bak");
    assert!(h.state().combine().unwrap().probing());
    h.state_mut().close_combine();
    settle(&mut h);

    h.get_all_by_label_contains("Cleanup…")
        .last()
        .unwrap()
        .click();
    settle(&mut h);
    assert!(h.state().cleanup().unwrap().auto().probing());
    held.open.store(true, Ordering::SeqCst);
    wait(&mut h, "the automatic Cleanup probes", |a| {
        !a.cleanup().unwrap().probing()
    });
    assert!(shown(&h, "3 resolved automatically, 0 need you."));
    assert_eq!(home.snapshot(), before);
}

/// A login prober that records the name of every host it is asked to log
/// in to and lets only HostName 10.10.0.9 in, without running ssh.
#[derive(Default)]
struct Recorder {
    names: Mutex<Vec<String>>,
}

impl Recorder {
    /// The hosts probed since the last call, each once.
    fn take(&self) -> Vec<String> {
        let mut names = std::mem::take(&mut *self.names.lock().unwrap());
        names.sort();
        names.dedup();
        names
    }
}

impl Prober for Recorder {
    fn probe(&self, t: &ProbeTarget) -> ProbeResult {
        self.names.lock().unwrap().push(t.name.clone());
        ProbeResult {
            status: if t.config.contains("10.10.0.9") {
                ProbeStatus::Works
            } else {
                ProbeStatus::AuthFailure
            },
            detail: None,
        }
    }
}

/// The app as `rustorm-gui` launches it, with logins on open, through
/// `prober`.
fn automatic(home: &Home, prober: Arc<dyn Prober>) -> Harness<'static, App> {
    Home::show(
        App::with_env(home.path(".ssh/config"), home.env())
            .unwrap()
            .with_prober(prober)
            .with_automatic_ssh_probes(),
    )
}

fn open_combine_with_both(h: &mut Harness<'static, App>) {
    h.get_all_by_label("Combine…").last().unwrap().click();
    settle(h);
    click(h, "Merge ~/.ssh/config.d/cypress");
    click(h, "Merge ~/.ssh/config.d/cypress.bak");
}

fn open_cleanup(h: &mut Harness<'static, App>) {
    h.get_all_by_label_contains("Cleanup…")
        .last()
        .unwrap()
        .click();
    settle(h);
}

// TESTMASTER: id=auto-13 tier=? parallel=yes
/// Conflicts logs in on open, to the contradicting host alone, and writes
/// nothing; with Probe with ssh unchecked it opens without a login.
#[test]
fn auto_13_gui_conflicts_probes_contradicting_hosts_on_open() {
    let home = Home::new();
    let before = home.snapshot();
    let seen = Arc::new(Recorder::default());
    let mut h = automatic(&home, seen.clone());
    open_conflicts(&mut h);
    wait(&mut h, "the logins", |a| {
        !a.conflicts().unwrap().auto().probing()
    });
    assert_eq!(seen.take(), ["cypressPro"]);
    assert!(shown(&h, "3 resolved automatically, 0 need you."));
    assert!(reasons(&h)[0].starts_with("cypressPro: only this one logs in: "));
    assert_eq!(home.snapshot(), before);

    click(&mut h, PROBE_TOGGLE);
    h.state_mut().close_conflicts();
    settle(&mut h);
    open_conflicts(&mut h);
    assert!(!h.state().conflicts().unwrap().auto().probing());
    assert!(shown(&h, "2 resolved automatically, 1 need you."));
    assert!(seen.take().is_empty(), "no login with the toggle off");
}

// TESTMASTER: id=auto-13 tier=? parallel=yes
/// Combine logs in as soon as two chosen files contradict, to the
/// contradicting host alone; with Probe with ssh unchecked it does not.
#[test]
fn auto_13_gui_combine_probes_contradicting_hosts_on_preview() {
    let home = Home::new();
    let before = home.snapshot();
    let seen = Arc::new(Recorder::default());
    let mut h = automatic(&home, seen.clone());
    open_combine_with_both(&mut h);
    wait(&mut h, "the logins", |a| !a.combine().unwrap().probing());
    assert_eq!(seen.take(), ["cypressPro"]);
    assert!(shown(&h, "3 resolved automatically, 0 need you."));
    assert!(!disabled(&h, "Write"));
    assert_eq!(home.snapshot(), before);

    click(&mut h, PROBE_TOGGLE);
    h.state_mut().close_combine();
    settle(&mut h);
    open_combine_with_both(&mut h);
    assert!(!h.state().combine().unwrap().probing());
    assert!(shown(&h, "2 resolved automatically, 1 need you."));
    assert!(seen.take().is_empty(), "no login with the toggle off");
}

// TESTMASTER: id=auto-13 tier=? parallel=yes
/// Cleanup logs in on open, to the contradicting same-name set alone;
/// with Probe with ssh unchecked it opens without a login.
#[test]
fn auto_13_gui_cleanup_probes_contradicting_hosts_on_open() {
    let home = Home::new();
    let before = home.snapshot();
    let seen = Arc::new(Recorder::default());
    let mut h = automatic(&home, seen.clone());
    open_cleanup(&mut h);
    wait(&mut h, "the logins", |a| !a.cleanup().unwrap().probing());
    assert_eq!(seen.take(), ["cypressPro"]);
    assert!(shown(&h, "3 resolved automatically, 0 need you."));
    assert!(!disabled(&h, "Apply all (3)"));
    assert_eq!(home.snapshot(), before);

    click(&mut h, PROBE_TOGGLE);
    h.state_mut().close_cleanup();
    settle(&mut h);
    open_cleanup(&mut h);
    assert!(!h.state().cleanup().unwrap().probing());
    assert!(shown(&h, "2 resolved automatically, 1 need you."));
    assert!(seen.take().is_empty(), "no login with the toggle off");
}

// TESTMASTER: id=auto-10 tier=? parallel=yes
/// Stop in Combine and Cleanup ends the logins, leaves the contradicting
/// host to the user, and drops results that land afterwards.
#[test]
fn auto_10_gui_stop_in_combine_and_cleanup_drops_late_results() {
    let home = Home::new();
    let before = home.snapshot();
    let held = Held::new();
    let mut h = automatic(&home, held.clone());
    open_combine_with_both(&mut h);
    assert!(h.state().combine().unwrap().probing());
    held.wait_started(2);
    click(&mut h, "Stop");
    assert!(!h.state().combine().unwrap().probing());
    h.state_mut().close_combine();
    settle(&mut h);

    open_cleanup(&mut h);
    assert!(!h.state().cleanup().unwrap().probing(), "Stop unchecks it");
    click(&mut h, PROBE_TOGGLE);
    assert!(h.state().cleanup().unwrap().probing());
    held.wait_started(4);
    click(&mut h, "Stop");
    assert!(!h.state().cleanup().unwrap().probing());

    held.open.store(true, Ordering::SeqCst);
    let until = Instant::now() + Duration::from_secs(10);
    while held.finished.load(Ordering::SeqCst) < 4 {
        assert!(Instant::now() < until, "the held probes never returned");
        std::thread::sleep(Duration::from_millis(5));
    }
    settle(&mut h);
    assert!(shown(&h, "2 resolved automatically, 1 need you."));
    assert_eq!(home.snapshot(), before);
}

const COMBINE_A: &str = "Host web\n    HostName web.example.com\n    User deploy\n\nHost db\n    HostName db.example.com\n";
const COMBINE_B: &str = "Host web\n    hostname   web.example.com\n    User deploy\n\nHost db\n    HostName db.internal\n\nHost extra\n    HostName extra.lan\n";

// TESTMASTER: id=auto-13 tier=? parallel=yes
/// auto-13 (Combine): the preview counts the conflicts that resolve
/// automatically, shows each one's reason without Keep or Replace, offers
/// Keep and Replace only for the conflict that needs you, and Write
/// matches `rustorm combine --keep db`.
#[test]
fn auto_13_gui_combine_resolves_automatically_and_asks_only_the_rest() {
    let gui = Home::new();
    let cli = Home::new();
    for h in [&gui, &cli] {
        h.write(".ssh/a", COMBINE_A);
        h.write(".ssh/b", COMBINE_B);
    }
    let mut h = gui.harness();
    h.get_all_by_label("Combine…").last().unwrap().click();
    settle(&mut h);
    h.state_mut().combine_add_path("~/.ssh/a");
    h.state_mut().combine_set_base(3);
    h.state_mut().combine_add_path("~/.ssh/b");
    settle(&mut h);
    let view = h.state().combine().unwrap();
    assert_eq!(
        view.auto_summary().as_deref(),
        Some("1 resolved automatically, 1 need you.")
    );
    assert!(shown(&h, "1 resolved automatically, 1 need you."));
    assert!(shown_contains(&h, "identical: keeps"));
    assert!(h.query_by_label("Keep web").is_none());
    assert!(shown(&h, "Keep db") && shown(&h, "Replace db"));
    assert!(shown(&h, "need you: HostName differs; not probed"));
    assert!(disabled(&h, "Write"));
    click(&mut h, "Keep db");
    assert!(!disabled(&h, "Write"));
    click(&mut h, "Write");
    assert!(h.state().combine().is_none(), "the dialog closes");

    let request = CombineRequest {
        inputs: vec![cli.path(".ssh/a"), cli.path(".ssh/b")],
        output: None,
        policy: OnConflict::Auto,
        decisions: host_decisions(&["db".to_string()], &[]).unwrap(),
        retire: false,
        ..Default::default()
    };
    let home = Some(cli.dir.path());
    let plan = request.resolve(home).unwrap();
    let outcome = request
        .commit_with(None, WriteOptions::default(), home, Some(&plan))
        .unwrap();
    assert_eq!(gui.snapshot(), cli.snapshot(), "files match the CLI");
    let status = h.state().status().to_string();
    assert!(
        status.starts_with(&format!(
            "{}: {}.",
            outcome.report.resolved[0].name, outcome.report.resolved[0].reason
        )),
        "{status}"
    );
    assert!(
        status.contains("(1 resolved automatically, 0 need you)"),
        "{status}"
    );
    no_age_words(&[status]);
}

// TESTMASTER: id=auto-13 tier=? parallel=yes
/// auto-13 (Cleanup): the dialog counts what resolves automatically, Apply
/// all writes every automatic resolution, and only the finding that needs
/// you is left.
#[test]
fn auto_13_gui_cleanup_apply_all_leaves_only_need_you() {
    let home = Home::new();
    let mut h = home.harness();
    h.get_all_by_label_contains("Cleanup…")
        .last()
        .unwrap()
        .click();
    settle(&mut h);
    assert!(shown(&h, "2 resolved automatically, 1 need you."));
    let reasons: Vec<String> = h
        .state()
        .cleanup()
        .unwrap()
        .report()
        .findings
        .iter()
        .map(|f| f.recommendation.text.clone())
        .collect();
    assert!(
        reasons.iter().any(|r| r.starts_with("metadata only: ")),
        "{reasons:?}"
    );
    no_age_words(&reasons);
    click(&mut h, "Apply all (2)");
    let v = h.state().cleanup().unwrap();
    assert_eq!(v.error(), None, "{}", h.state().status());
    let left: Vec<Vec<String>> = v
        .report()
        .findings
        .iter()
        .map(|f| f.names.clone())
        .collect();
    assert_eq!(left, [vec!["cypressPro".to_string()]]);
    assert!(shown(&h, "0 resolved automatically, 1 need you."));

    let auto = v.auto();
    let item = &auto.plan().items[auto.need_you()[0]];
    let side = &item.sides[0].block;
    let choose = use_label(&side.label, side.line, &item.name);
    let before = home.snapshot();
    click(&mut h, &choose);
    assert_eq!(home.snapshot(), before, "choosing does not write");
    assert!(shown(
        &h,
        "0 resolved automatically, 1 by your choice, 0 need you."
    ));
    assert!(h.query_by_label(&choose).is_none());
    click(&mut h, "Apply all (1)");
    let v = h.state().cleanup().unwrap();
    assert_eq!(v.error(), None, "{}", h.state().status());
    assert!(v.report().findings.is_empty());
}

// TESTMASTER: id=auto-14 tier=? parallel=yes
/// auto-14 (Cleanup): with Log in with ssh, the contradicting host is
/// decided by login and its recommendation states that rule.
#[test]
fn auto_14_gui_cleanup_login_decides_with_its_reason() {
    let home = Home::new();
    let mut h = home.harness();
    h.get_all_by_label_contains("Cleanup…")
        .last()
        .unwrap()
        .click();
    settle(&mut h);
    h.state_mut().cleanup_set_auth(true);
    h.state_mut().cleanup_probe();
    wait(&mut h, "the probes", |a| !a.cleanup().unwrap().probing());
    let v = h.state().cleanup().unwrap();
    let f = v
        .report()
        .findings
        .iter()
        .find(|f| f.names == ["cypressPro"])
        .unwrap();
    assert_eq!(
        f.recommendation.text,
        "only this one logs in: keeps ~/.ssh/config.d/cypress.bak (~/.ssh/config.d/cypress: auth failure)"
    );
    assert!(shown(&h, "3 resolved automatically, 0 need you."));
}

/// What the Conflicts dialog shows: its automatic panel's labels and
/// buttons, in tree order.
fn panel_text(h: &Harness<'static, App>) -> Vec<String> {
    use egui::accesskit::Role;
    use egui_kittest::kittest::By;
    let mut out = Vec::new();
    for n in h.query_all(By::new().predicate(|n| matches!(n.role(), Role::Label | Role::Button))) {
        let a = n.accesskit_node();
        let text = a.label().or(a.value()).unwrap_or_default();
        let wanted = text.contains("resolved automatically")
            || text.contains(": ")
            || text.starts_with("Use ")
            || text.starts_with("Apply (")
            || text == "Probe";
        if wanted && a.role() == Role::Button {
            let state = if a.is_disabled() {
                "disabled"
            } else {
                "enabled"
            };
            out.push(format!("[button {state}] {text}"));
        } else if wanted {
            out.push(text);
        }
    }
    out
}

/// Drives the Conflicts dialog on the reconcile example: what it shows on
/// open, after Probe, and after Apply, written to `RUSTORM_GUI_EVIDENCE`.
/// Run with `--ignored`.
#[test]
#[ignore]
fn auto_walkthrough_conflicts_evidence() {
    use std::fmt::Write as _;
    let path = std::env::var("RUSTORM_GUI_EVIDENCE").expect("RUSTORM_GUI_EVIDENCE");
    let home = Home::new();
    let mut h = home.harness();
    let mut out = String::new();
    open_conflicts(&mut h);
    writeln!(out, "--- Conflicts… opened on the reconcile example").unwrap();
    for l in panel_text(&h) {
        writeln!(out, "{l}").unwrap();
    }
    click(&mut h, "Apply (2)");
    writeln!(out, "--- after Apply (2)").unwrap();
    writeln!(out, "status: {}", h.state().status()).unwrap();
    for l in panel_text(&h) {
        writeln!(out, "{l}").unwrap();
    }
    click(&mut h, "Probe");
    wait(&mut h, "the logins", |a| {
        !a.conflicts().unwrap().auto().probing()
    });
    writeln!(
        out,
        "--- after Probe (stub ssh: only HostName 10.10.0.9 logs in)"
    )
    .unwrap();
    for l in panel_text(&h) {
        writeln!(out, "{l}").unwrap();
    }
    click(&mut h, "Apply (1)");
    writeln!(out, "--- after Apply (1)").unwrap();
    writeln!(out, "status: {}", h.state().status()).unwrap();
    writeln!(out, "dialog open: {}", h.state().conflicts().is_some()).unwrap();
    let text = out.replace(&home.dir.path().display().to_string(), "/home/me");
    fs::write(&path, &text).unwrap();
    print!("{text}");
}
