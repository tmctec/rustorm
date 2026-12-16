//! Exercise duplicate resolution through the GPUI dialogs.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use gpui::{Entity, TestAppContext, VisualTestContext};
use rustorm_core::{ProbeResult, ProbeStatus, ProbeTarget, Prober};
use rustorm_gpui::RustormWindow;

fn wait_for(cx: &mut VisualTestContext, mut ready: impl FnMut(&mut VisualTestContext) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        cx.run_until_parked();
        if ready(cx) {
            break;
        }
        assert!(Instant::now() < deadline, "probe did not finish");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn finding(cx: &mut VisualTestContext, kind: &str, hosts: &str) -> &'static str {
    let suffix = format!(":{kind}:{hosts}");
    let row = drawn_all(cx)
        .into_iter()
        .find(|tag| tag.starts_with("finding:") && tag.ends_with(&suffix))
        .unwrap_or_else(|| panic!("missing finding {kind}: {hosts}"));
    sel(format!("item:finding-{}", row.split(':').nth(1).unwrap()))
}

// TESTMASTER: id=gpg-9 tier=? parallel=yes
#[gpui::test]
fn gpg_9_conflicts_choice_retires_copy(cx: &mut TestAppContext) {
    let twin = Twin::with(&[
        (".ssh/config", "Include ~/.ssh/config.d/*\n"),
        (".ssh/config.d/vps", "Host vps\n    HostName vps.example.com\n    User admin\n"),
        (".ssh/config.d/vps.bak", VPS_BAK),
    ]);
    let (model, mut gui) = twin.apps();
    let (_, cx) = open(cx, model);
    click(cx, "button:Conflicts…");
    let choice = drawn_all(cx)
        .into_iter()
        .find(|tag| tag.starts_with("button:Use ") && tag.contains("vps.bak:") && tag.ends_with(" for vps"))
        .expect("the copy is offered for manual resolution");
    click(cx, sel(choice));
    click(cx, "button:Apply auto");

    gui.open_conflicts();
    let auto = gui.conflicts().unwrap().auto();
    let side = auto.plan().items[0]
        .sides
        .iter()
        .position(|side| side.block.file.ends_with("vps.bak"))
        .unwrap();
    gui.conflicts_choose(0, side);
    assert!(gui.conflicts_apply_auto());
    twin.assert_same();
    assert!(twin.a.path().join(".ssh/retired").is_dir());
    let live = std::fs::read_to_string(twin.a.path().join(".ssh/config.d/vps")).unwrap();
    assert!(live.contains("User travis"));
}

// TESTMASTER: id=gpg-10 tier=? parallel=yes
#[gpui::test]
fn gpg_10_combine_writes_the_preview(cx: &mut TestAppContext) {
    let twin = Twin::with(&[
        (".ssh/config", "Include ~/.ssh/config.d/*\nHost live\n    HostName live.example.com\n"),
        (".ssh/config.d/extra", "Host extra\n    HostName extra.example.com\n"),
    ]);
    let (model, mut gui) = twin.apps();
    let (_, cx) = open(cx, model);
    let before = snapshot(twin.a.path());
    click(cx, "button:Combine…");
    click(cx, "button:check Merge ~/.ssh/config.d/extra");
    assert!(drawn_all(cx).iter().any(|tag| tag.starts_with("combine:summary:")));
    assert_eq!(snapshot(twin.a.path()), before);
    click(cx, "button:Write");

    gui.open_combine();
    gui.combine_choose(1, true);
    assert!(gui.combine_write());
    twin.assert_same();
}

// TESTMASTER: id=gpg-10 tier=? parallel=yes
#[gpui::test]
fn gpg_10_combine_merges_chunks_and_sections_like_egui(cx: &mut TestAppContext) {
    let twin = Twin::with(&[
        (".ssh/config", "Include ~/.ssh/config.d/*\nHost vps\n    HostName vps.example.com\n    User admin\n"),
        (".ssh/config.d/evant", "Host vps\n    HostName new.example.com\n    User admin\n    Port 2222\n\nHost e1\n    HostName e1.lan\n"),
    ]);
    let (model, mut gui) = twin.apps();
    let (_, cx) = open(cx, model);
    click(cx, "button:Combine…");
    click(cx, "button:check Merge ~/.ssh/config.d/evant");
    type_into(cx, "field:Section for ~/.ssh/config.d/evant", "evant");
    click(cx, "item:Use later for change 1 of vps");
    assert!(
        drawn_all(cx).iter().any(|tag| tag == "combine:state:vps:merged: 1 change from the earlier block, 1 from the later"),
        "{:?}",
        drawn_all(cx)
    );
    assert!(drawn_all(cx).iter().any(|tag| tag.starts_with("combine:diff:vps:") && tag.ends_with("HostName vps.example.com, dropped")));
    click(cx, "button:Write");

    gui.open_combine();
    gui.combine_choose(1, true);
    gui.combine_set_section(1, "evant");
    gui.combine_take("vps", 0, rustorm_ui::diff::Take::Later);
    assert!(gui.combine_write());
    twin.assert_same();
    let text = std::fs::read_to_string(twin.a.path().join(".ssh/config")).unwrap();
    assert!(text.contains("section: evant") && text.contains("HostName new.example.com"), "{text}");
}

// TESTMASTER: id=gpg-10 tier=? parallel=yes
#[gpui::test]
fn gpg_10_combine_refuses_stale_input(cx: &mut TestAppContext) {
    let twin = Twin::with(&[
        (".ssh/config", "Include ~/.ssh/config.d/*\nHost live\n    HostName live.example.com\n"),
        (".ssh/config.d/extra", "Host extra\n    HostName extra.example.com\n"),
    ]);
    let (model, mut gui) = twin.apps();
    let (_, cx) = open(cx, model);
    click(cx, "button:Combine…");
    click(cx, "button:check Merge ~/.ssh/config.d/extra");
    gui.open_combine();
    gui.combine_choose(1, true);
    for home in [&twin.a, &twin.b] {
        std::fs::write(home.path().join(".ssh/config.d/extra"), "Host external\n").unwrap();
    }
    let before = snapshot(twin.a.path());
    click(cx, "button:Write");
    assert!(!gui.combine_write());
    assert!(drawn_all(cx).iter().any(|tag| tag.starts_with("combine:error:")));
    assert_eq!(snapshot(twin.a.path()), before);
    twin.assert_same();
}

#[derive(Default)]
struct FixtureProber {
    release: AtomicBool,
}

impl Prober for FixtureProber {
    fn probe(&self, target: &ProbeTarget) -> ProbeResult {
        let deadline = Instant::now() + target.timeout;
        while !self.release.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        let status = if target.endpoint.user == "admin" {
            ProbeStatus::Refused
        } else {
            ProbeStatus::Works
        };
        ProbeResult { status, detail: None }
    }
}

fn cleanup_probing(view: &Entity<RustormWindow>, cx: &mut VisualTestContext) -> bool {
    cx.read(|app| view.read(app).model.cleanup().is_some_and(|cleanup| cleanup.probing()))
}

// TESTMASTER: id=gpg-11 tier=? parallel=yes
#[gpui::test]
fn gpg_11_cleanup_probe_apply_and_fold_match_egui(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let (model, mut gui) = twin.apps();
    let prober = Arc::new(FixtureProber::default());
    gui.set_prober(prober.clone());
    let (view, cx) = open(cx, model.with_prober(prober.clone()));
    click(cx, "button:Cleanup…");
    click(cx, "button:cleanup Probe");
    assert!(cleanup_probing(&view, cx));
    let same_target = finding(cx, "same target", "web, web-prod");
    click(cx, same_target);
    prober.release.store(true, Ordering::Release);
    wait_for(cx, |cx| !cleanup_probing(&view, cx));

    gui.open_cleanup();
    gui.cleanup_probe();
    wait_for(cx, |_| {
        gui.cleanup_poll();
        !gui.cleanup().unwrap().probing()
    });
    click(cx, "button:Apply all");
    assert!(gui.cleanup_apply_all());
    twin.assert_same();

    let same_target = finding(cx, "same target", "web, web-prod");
    click(cx, same_target);
    click(cx, "button:Fold");
    let index = gui.cleanup().unwrap().report().findings.iter().position(|f| f.names == ["web", "web-prod"]).unwrap();
    gui.cleanup_select(index);
    assert!(gui.cleanup_fold());
    twin.assert_same();
    assert!(std::fs::read_to_string(twin.root(true)).unwrap().contains("Host web web-prod\n"));
}

// TESTMASTER: id=gpg-11 tier=? parallel=yes
#[gpui::test]
fn gpg_11_cleanup_close_during_probe_writes_nothing(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let before = snapshot(twin.a.path());
    let (model, _) = twin.apps();
    let prober = Arc::new(FixtureProber::default());
    let (view, cx) = open(cx, model.with_prober(prober.clone()));
    click(cx, "button:Cleanup…");
    click(cx, "button:cleanup Probe");
    assert!(cleanup_probing(&view, cx));
    click(cx, "button:cleanup Close");
    prober.release.store(true, Ordering::Release);
    assert!(cx.read(|cx| view.read(cx).model.cleanup().is_none()));
    assert_eq!(snapshot(twin.a.path()), before);
}

// TESTMASTER: id=gpg-11 tier=? parallel=yes
#[gpui::test]
fn gpg_11_cleanup_automatic_probe_can_stop_and_stay_off(cx: &mut TestAppContext) {
    let twin = Twin::new();
    let before = snapshot(twin.a.path());
    let (model, _) = twin.apps();
    let prober = Arc::new(FixtureProber::default());
    let mut model = model.with_prober(prober.clone());
    model.set_automatic_probes(true);
    let (view, cx) = open(cx, model);

    click(cx, "button:Cleanup…");
    assert!(cleanup_probing(&view, cx));
    assert!(shown(cx, "check:automatic probes:on"));
    click(cx, "button:stop automatic probe");
    assert!(!cleanup_probing(&view, cx));
    // Stop also unchecks Probe with ssh, as in rustorm-gui.
    assert!(shown(cx, "check:automatic probes:off"));
    click(cx, "button:cleanup Close");
    click(cx, "button:Cleanup…");
    assert!(!cleanup_probing(&view, cx));
    click(cx, "button:check automatic probes");
    assert!(cleanup_probing(&view, cx));
    prober.release.store(true, Ordering::Release);
    wait_for(cx, |cx| !cleanup_probing(&view, cx));
    assert_eq!(snapshot(twin.a.path()), before);
}
