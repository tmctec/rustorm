//! Fixtures are reproducible, and a bad pair never yields a figure.

use std::collections::BTreeMap;

use rustorm_bench::fixture::{digest, files, generate, SEED};
use rustorm_bench::results::{
    entry, merge, pair_problems, run_problems, stats, Outside, Pair, Run,
};
use rustorm_core::Env;
use rustorm_ui::app::App;
use rustorm_ui::bench::{Report, Scenario, Settings};

/// perf-1: two generations match byte for byte, and the tree has Include
/// files, duplicates for Cleanup and contradictions for Conflicts.
#[test]
fn fixtures_are_byte_identical_and_give_the_dialogs_work() {
    let dir = tempfile::tempdir().unwrap();
    for hosts in [100, 1_000, 10_000] {
        let (a, b) = (
            dir.path().join(format!("a{hosts}")),
            dir.path().join(format!("b{hosts}")),
        );
        generate(&a, hosts, SEED).unwrap();
        generate(&b, hosts, SEED).unwrap();
        assert_eq!(files(&a).unwrap(), files(&b).unwrap());
        assert_eq!(digest(&a).unwrap(), digest(&b).unwrap());
    }
    let other = dir.path().join("seed");
    generate(&other, 100, SEED + 1).unwrap();
    let home = dir.path().join("a100");
    assert_ne!(digest(&other).unwrap(), digest(&home).unwrap());
    let env = Env {
        user: None,
        home: Some(home.clone()),
    };
    let app = App::with_env(home.join(".ssh/config"), env).unwrap();
    assert_eq!(app.rows().len(), 100);
    assert_eq!(app.workspace().files.len(), 5);
    assert_eq!(app.conflict_count(), 5);
    assert!(app.cleanup_count() > 0);
}

fn run(toolkit: &str, hosts: usize) -> Run {
    Run {
        fixture_sha256: "f".into(),
        report: Report {
            toolkit: toolkit.into(),
            scenario: "cold-start".into(),
            hosts,
            files: 5,
            settings: Settings {
                width: 1280.,
                height: 800.,
                scale: 1.,
                refresh_hz: 60,
                profile: "release".into(),
            },
            cold_start_ms: 200.,
            cold_start_submitted_ms: 190.,
            process_cpu_ms: 100.,
            ..Report::default()
        },
        outside: Outside {
            cpu_ms: 101.,
            peak_rss_bytes: 1,
            wall_ms: 300.,
        },
    }
}

fn pair(egui: Run, gpui: Run) -> Pair {
    let reasons = pair_problems(&egui, &gpui);
    let valid = reasons.is_empty();
    Pair {
        fixture_hosts: 100,
        scenario: Scenario::ColdStart,
        attempt: 0,
        first: "egui".into(),
        load: 1.,
        valid,
        reasons: reasons.into_iter().map(|r| r.text).collect(),
        logs: BTreeMap::new(),
        runs: valid.then(|| [("egui".into(), egui), ("gpui".into(), gpui)].into()),
    }
}

/// perf-7: whatever differs between the runs of a pair, its entry has
/// reasons and no metric.
#[test]
fn a_pair_that_differs_is_invalid() {
    let good = pair(run("egui", 100), run("gpui", 100));
    let e = entry(100, Scenario::ColdStart, &[good], 1, false);
    assert_eq!(e.status, "valid");
    assert_eq!(e.metrics["cold_start"].gpui.p50, 200.);

    let change: [fn(&mut Run); 5] = [
        |r| r.report.hosts = 99,
        |r| r.fixture_sha256 = "g".into(),
        |r| r.report.settings.width = 1200.,
        |r| r.report.settings.profile = "debug".into(),
        |r| r.report.scenario = "idle".into(),
    ];
    for f in change {
        let mut b = run("gpui", 100);
        f(&mut b);
        let p = pair(run("egui", 100), b);
        assert!(!p.valid && p.runs.is_none());
        let e = entry(100, Scenario::ColdStart, &[p], 1, true);
        assert_eq!(e.status, "invalid");
        assert!(e.metrics.is_empty() && !e.reasons.is_empty());
    }
}

/// A run that finished but measured something else does not count.
#[test]
fn a_run_must_measure_the_whole_script() {
    let ok = run("egui", 100);
    assert!(run_problems("egui", Scenario::ColdStart, &ok).is_empty());
    let mut r = ok.clone();
    r.report.scenario = "scroll".into();
    assert!(!run_problems("egui", Scenario::Scroll, &r).is_empty());
    let mut r = ok.clone();
    r.report.process_cpu_ms = 900.;
    assert!(!run_problems("egui", Scenario::ColdStart, &r).is_empty());
    let mut r = ok;
    r.report.problems = vec!["the window was covered or off screen".into()];
    assert!(run_problems("egui", Scenario::ColdStart, &r)[0].disturbed);
}

#[test]
fn percentiles() {
    let v: Vec<f64> = (1..=100).rev().map(f64::from).collect();
    let s = stats(&[v]).unwrap();
    assert_eq!((s.p50, s.p95, s.p99, s.max), (50.5, 95., 99., 100.));
    assert_eq!(stats(&[vec![3.]]).unwrap().p95, 3.);
    assert!(stats(&[]).is_none());
    assert!(stats(&[vec![f64::NAN]]).is_none());
    assert!(stats(&[vec![1.], vec![]]).is_none());
    let s = stats(&[vec![1., 2., 3.], vec![9.], vec![4., 6.]]).unwrap();
    assert_eq!((s.p50, s.run_low, s.run_high), (3.5, 2., 9.));
}

/// A rerun replaces an invalid entry, which stays on record, and never a
/// valid one.
#[test]
fn a_rerun_replaces_only_invalid_entries() {
    let file = |status: &str, commit: &str| {
        serde_json::json!({
            "commit": commit,
            "entries": [{"fixture_hosts": 100, "scenario": "scroll", "status": status}],
            "pairs": [{"fixture_hosts": 100, "scenario": "scroll", "load": commit}],
        })
    };
    let m = merge(file("invalid", "a"), file("valid", "b")).unwrap();
    assert_eq!(m["entries"][0]["status"], "valid");
    assert_eq!(m["pairs"].as_array().unwrap().len(), 1);
    assert_eq!(m["pairs"][0]["load"], "b");
    assert_eq!(m["superseded"][0]["entries"][0]["status"], "invalid");
    assert_eq!(m["superseded"][0]["pairs"][0]["load"], "a");
    assert_eq!(m["reruns"][0]["commit"], "b");
    assert!(merge(file("valid", "a"), file("valid", "b")).is_err());
}
