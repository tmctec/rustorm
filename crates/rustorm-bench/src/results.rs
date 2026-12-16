//! The results file, and the rules that turn runs into entries.

use std::collections::BTreeMap;

use anyhow::{ensure, Context, Result};
use rustorm_ui::bench::{scroll_script, Report, Scenario, Settings, WHEEL_STEP, WINDOW};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The two binaries compared.
pub const TOOLKITS: [&str; 2] = ["egui", "gpui"];

/// What the runner saw of a run from outside the process.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Outside {
    /// User plus system CPU time from `wait4`.
    pub cpu_ms: f64,
    /// Peak resident memory from `wait4`.
    pub peak_rss_bytes: u64,
    pub wall_ms: f64,
}

/// One finished process.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub fixture_sha256: String,
    pub report: Report,
    pub outside: Outside,
}

/// Why a run or a pair does not count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub text: String,
    /// Something on the machine disturbed the run, so another try may
    /// count. Everything else condemns the entry.
    pub disturbed: bool,
}

impl Reason {
    pub fn fatal(text: impl Into<String>) -> Reason {
        Reason {
            text: text.into(),
            disturbed: false,
        }
    }

    pub fn disturbed(text: impl Into<String>) -> Reason {
        Reason {
            text: text.into(),
            disturbed: true,
        }
    }
}

/// One egui run and one gpui run made back to back. An invalid pair
/// carries its reasons and no figure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pair {
    pub fixture_hosts: usize,
    pub scenario: Scenario,
    pub attempt: usize,
    /// The toolkit that ran first.
    pub first: String,
    /// The one-minute load average as the pair started.
    pub load: f64,
    pub valid: bool,
    pub reasons: Vec<String>,
    /// The tail of each failed run's stderr, by toolkit.
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub logs: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub runs: Option<BTreeMap<String, Run>>,
}

/// A distribution. `p50` is the median; the others are nearest-rank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub n: usize,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
    /// The lowest median of any single run.
    pub run_low: f64,
    /// The highest median of any single run.
    pub run_high: f64,
}

/// One figure for both toolkits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Metric {
    pub unit: String,
    pub egui: Stats,
    pub gpui: Stats,
}

/// Every pair of one scenario on one fixture. An invalid entry has
/// reasons and no metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub fixture_hosts: usize,
    pub scenario: Scenario,
    /// `valid` or `invalid`.
    pub status: String,
    pub reasons: Vec<String>,
    pub valid_pairs: usize,
    pub discarded_pairs: usize,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub hosts_loaded: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub settings: Option<Settings>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty", default)]
    pub metrics: BTreeMap<String, Metric>,
}

fn median(sorted: &[f64]) -> f64 {
    let n = sorted.len();
    (sorted[(n - 1) / 2] + sorted[n / 2]) / 2.
}

/// The distribution of every run's samples together, or none when a run
/// has no sample or holds something that is not a figure.
pub fn stats(runs: &[Vec<f64>]) -> Option<Stats> {
    let bad = |r: &Vec<f64>| r.is_empty() || r.iter().any(|x| !x.is_finite() || *x < 0.);
    if runs.is_empty() || runs.iter().any(bad) {
        return None;
    }
    let mut medians: Vec<f64> = runs
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r.sort_by(f64::total_cmp);
            median(&r)
        })
        .collect();
    medians.sort_by(f64::total_cmp);
    let mut v = runs.concat();
    v.sort_by(f64::total_cmp);
    let n = v.len();
    let rank = |p: usize| v[(n * p).div_ceil(100).max(1) - 1];
    Some(Stats {
        n,
        p50: median(&v),
        p95: rank(95),
        p99: rank(99),
        max: v[n - 1],
        run_low: medians[0],
        run_high: medians[medians.len() - 1],
    })
}

/// What is wrong with one finished run.
pub fn run_problems(toolkit: &str, scenario: Scenario, run: &Run) -> Vec<Reason> {
    let r = &run.report;
    let mut out: Vec<Reason> = r
        .problems
        .iter()
        .map(|p| {
            let text = format!("{toolkit}: {p}");
            if p.starts_with("the window ") {
                Reason::disturbed(text)
            } else {
                Reason::fatal(text)
            }
        })
        .collect();
    if !out.is_empty() {
        return out;
    }
    let mut fail = |text: String| out.push(Reason::fatal(format!("{toolkit}: {text}")));
    if r.toolkit != toolkit || r.scenario != scenario.name() {
        fail(format!("reported {} {}", r.toolkit, r.scenario));
    }
    if r.hosts == 0 {
        fail("loaded no hosts".into());
    }
    let s = &r.settings;
    if (s.width, s.height) != (f64::from(WINDOW.0), f64::from(WINDOW.1)) {
        fail(format!("the window is {}x{}", s.width, s.height));
    }
    if s.profile != "release" {
        fail(format!("{} build", s.profile));
    }
    if r.cold_start_ms <= 0. || r.cold_start_submitted_ms <= 0. {
        fail("no first frame".into());
    }
    match scenario {
        Scenario::ColdStart => {}
        Scenario::Scroll => {
            let (warmup, frames) = scroll_script(r.hosts);
            if r.frame_cpu_us.len() != frames || r.frame_process_cpu_us.len() != frames {
                fail(format!("measured {} frames", r.frame_cpu_us.len()));
            }
            // A toolkit that applies the wheel on the next frame is one
            // step short when the script ends.
            let script = (warmup + frames) as f64 * f64::from(WHEEL_STEP);
            if (script - r.scroll_path).abs() > f64::from(WHEEL_STEP) + 0.5 {
                fail(format!(
                    "the table scrolled {} of {script} points",
                    r.scroll_path
                ));
            }
        }
        Scenario::Filter => {
            let keys = rustorm_ui::bench::KEYS.chars().count();
            if r.latency_ms.len() != keys || r.latency_submitted_ms.len() != keys {
                fail(format!("{} of {keys} keys showed", r.latency_ms.len()));
            }
        }
        Scenario::Idle => {}
    }
    // The app's own clock must agree with the kernel's account of it.
    let (a, b) = (r.process_cpu_ms, run.outside.cpu_ms);
    if (a - b).abs() > 50. + b * 0.1 {
        fail(format!(
            "CPU clocks disagree: {a:.0} ms inside, {b:.0} ms outside"
        ));
    }
    out
}

/// What makes two good runs no comparison.
pub fn pair_problems(egui: &Run, gpui: &Run) -> Vec<Reason> {
    let mut out = Vec::new();
    let (a, b) = (&egui.report, &gpui.report);
    if egui.fixture_sha256 != gpui.fixture_sha256 {
        out.push(Reason::fatal("the fixtures differ"));
    }
    if a.hosts != b.hosts {
        out.push(Reason::fatal(format!(
            "host counts differ: egui {}, gpui {}",
            a.hosts, b.hosts
        )));
    }
    if a.files != b.files {
        out.push(Reason::fatal("file counts differ"));
    }
    if a.scenario != b.scenario {
        out.push(Reason::fatal("scenarios differ"));
    }
    if a.settings != b.settings {
        out.push(Reason::fatal(format!(
            "settings differ: egui {:?}, gpui {:?}",
            a.settings, b.settings
        )));
    }
    out
}

type Values = fn(&Run) -> Vec<f64>;

/// The figures each scenario yields: name, unit, and a run's samples.
fn metrics(scenario: Scenario) -> Vec<(&'static str, &'static str, Values)> {
    let mut m: Vec<(&str, &str, Values)> = match scenario {
        Scenario::ColdStart => vec![
            ("cold_start", "ms", |r| vec![r.report.cold_start_ms]),
            ("cold_start_submitted", "ms", |r| {
                vec![r.report.cold_start_submitted_ms]
            }),
        ],
        Scenario::Scroll => vec![
            ("scroll_frame_cpu", "us", |r| r.report.frame_cpu_us.clone()),
            ("scroll_frame_process_cpu", "us", |r| {
                r.report.frame_process_cpu_us.clone()
            }),
            ("scroll_frame_wall_mean", "ms", |r| {
                vec![r.report.scroll_wall_ms / r.report.frame_cpu_us.len() as f64]
            }),
        ],
        Scenario::Filter => vec![
            ("filter_latency", "ms", |r| r.report.latency_ms.clone()),
            ("filter_latency_submitted", "ms", |r| {
                r.report.latency_submitted_ms.clone()
            }),
        ],
        Scenario::Idle => vec![
            ("idle_cpu", "% of one core", |r| {
                vec![r.report.idle_cpu_percent]
            }),
            ("idle_drawables", "count", |r| {
                vec![r.report.idle_drawables as f64]
            }),
            ("peak_rss", "bytes", |r| {
                vec![r.outside.peak_rss_bytes as f64]
            }),
            ("peak_footprint", "bytes", |r| {
                vec![r.report.peak_footprint_bytes as f64]
            }),
        ],
    };
    m.push(("process_cpu_outside", "ms", |r| vec![r.outside.cpu_ms]));
    m
}

/// Sums up the pairs of one scenario on one fixture, valid when at least
/// `wanted` pairs are and none is condemned by `fatal`.
pub fn entry(
    hosts: usize,
    scenario: Scenario,
    pairs: &[Pair],
    wanted: usize,
    fatal: bool,
) -> Entry {
    let good: Vec<&BTreeMap<String, Run>> = pairs
        .iter()
        .filter(|p| p.valid)
        .filter_map(|p| p.runs.as_ref())
        .collect();
    let mut reasons: Vec<String> = Vec::new();
    for r in pairs.iter().flat_map(|p| &p.reasons) {
        if !reasons.contains(r) {
            reasons.push(r.clone());
        }
    }
    let mut e = Entry {
        fixture_hosts: hosts,
        scenario,
        status: "invalid".into(),
        reasons,
        valid_pairs: good.len(),
        discarded_pairs: pairs.len() - good.len(),
        hosts_loaded: None,
        settings: None,
        metrics: BTreeMap::new(),
    };
    if good.len() < wanted {
        e.reasons
            .push(format!("{} of {wanted} pairs are valid", good.len()));
    }
    if fatal || good.len() < wanted || good.is_empty() {
        return e;
    }
    let first = &good[0]["egui"].report;
    if good
        .iter()
        .any(|g| g["egui"].report.settings != first.settings)
    {
        e.reasons.push("settings changed between pairs".into());
        return e;
    }
    let mut out = BTreeMap::new();
    for (name, unit, values) in metrics(scenario) {
        let of =
            |toolkit: &str| stats(&good.iter().map(|g| values(&g[toolkit])).collect::<Vec<_>>());
        let (Some(egui), Some(gpui)) = (of("egui"), of("gpui")) else {
            e.reasons.push(format!("{name} is missing"));
            return e;
        };
        out.insert(
            name.to_string(),
            Metric {
                unit: unit.into(),
                egui,
                gpui,
            },
        );
    }
    e.hosts_loaded = Some(first.hosts);
    e.settings = Some(first.settings.clone());
    e.metrics = out;
    e.status = "valid".into();
    e
}

/// Puts the entries of `rerun` in place of the same, invalid, entries of
/// `base`. What they replace stays under `superseded`, and `reruns` says
/// where each new entry comes from.
pub fn merge(mut base: Value, mut rerun: Value) -> Result<Value> {
    for same in ["schema", "smoke", "machine", "toolchain"] {
        ensure!(base[same] == rerun[same], "{same} differs");
    }
    for same in ["seed", "window", "timeout_secs"] {
        ensure!(
            base["method"][same] == rerun["method"][same],
            "{same} differs"
        );
    }
    let key = |v: &Value| (v["fixture_hosts"].clone(), v["scenario"].clone());
    let take = |v: &mut Value, name: &str| match v[name].take() {
        Value::Array(a) => a,
        _ => Vec::new(),
    };
    for f in take(&mut rerun, "fixtures") {
        let known = base["fixtures"].as_array().is_some_and(|b| b.contains(&f));
        ensure!(known, "the fixtures differ");
    }
    let (new, new_pairs) = (take(&mut rerun, "entries"), take(&mut rerun, "pairs"));
    let (mut entries, pairs) = (take(&mut base, "entries"), take(&mut base, "pairs"));
    let (mut old, mut keys) = (Vec::new(), Vec::new());
    for e in new {
        let slot = entries.iter_mut().find(|x| key(x) == key(&e));
        let slot = slot.context("the rerun has an entry the base lacks")?;
        ensure!(
            slot["status"] == "invalid",
            "a valid entry is never replaced"
        );
        keys.push(key(&e));
        old.push(std::mem::replace(slot, e));
    }
    let (gone, mut kept): (Vec<_>, Vec<_>) =
        pairs.into_iter().partition(|p| keys.contains(&key(p)));
    kept.extend(new_pairs);
    let mut superseded = take(&mut base, "superseded");
    superseded.push(json!({ "commit": base["commit"], "entries": old, "pairs": gone }));
    let mut reruns = take(&mut base, "reruns");
    reruns.push(json!({
        "commit": rerun["commit"],
        "uncommitted_sources": rerun["uncommitted_sources"],
        "started": rerun["started"],
        "minutes": rerun["minutes"],
        "load_average": rerun["load_average"],
        "cpu_idle_percent": rerun["cpu_idle_percent"],
        "binary_size_bytes": rerun["binary_size_bytes"],
        "entries": keys.iter().map(|(h, s)| json!({ "fixture_hosts": h, "scenario": s })).collect::<Vec<_>>(),
    }));
    base["entries"] = entries.into();
    base["pairs"] = kept.into();
    base["superseded"] = superseded.into();
    base["reruns"] = reruns.into();
    Ok(base)
}
