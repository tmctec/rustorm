//! Automatic duplicate resolution in rustorm-core (docs/cli.md D39–D41):
//! one test per catalog case auto-1..auto-8, auto-10, auto-14..auto-16 and
//! auto-18 (plan dugong, step 2), each through an injected [`Prober`] so no
//! test touches the network.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use rustorm_core::*;

const ROOT: &str = "Include ~/.ssh/config.d/*\n\nHost *\n    ServerAliveInterval 30\n";

struct Home {
    dir: tempfile::TempDir,
}

impl Home {
    fn new(files: &[(&str, &str)]) -> Home {
        let home = Home {
            dir: tempfile::tempdir().unwrap(),
        };
        home.write(".ssh/config", ROOT);
        for (rel, text) in files {
            home.write(&format!(".ssh/config.d/{rel}"), text);
        }
        home
    }

    /// `rel` under the home, with the platform's separators.
    fn path(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.dir.path().to_path_buf(), |p, c| p.join(c))
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.path(rel)).unwrap()
    }

    /// Sets `rel`'s modification time to `secs` after the epoch.
    fn age(&self, rel: &str, secs: u64) {
        let f = fs::OpenOptions::new()
            .write(true)
            .open(self.path(rel))
            .unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
            .unwrap();
    }

    fn load(&self) -> Workspace {
        Workspace::load_with_home(self.path(".ssh/config"), Some(self.dir.path())).unwrap()
    }

    fn plan(&self) -> (Workspace, ResolvePlan) {
        let ws = self.load();
        let plan = ws.resolve_plan(None, &env());
        (ws, plan)
    }

    /// Applies `plan` and saves without backups.
    fn apply(&self, ws: &mut Workspace, plan: &ResolvePlan) -> PlanApplied {
        let change = ws.apply_plan(plan).unwrap();
        ws.save(WriteOptions { no_backup: true }).unwrap();
        change.value
    }
}

fn env() -> Env {
    Env {
        user: Some("travis".to_string()),
        home: None,
    }
}

/// A prober that answers from the temp config text and counts its calls.
struct FakeProber {
    works: Box<dyn Fn(&str) -> bool + Send + Sync>,
    calls: AtomicUsize,
    configs: Mutex<Vec<String>>,
    delay: Duration,
    timeouts: Mutex<Vec<Duration>>,
}

impl FakeProber {
    fn new(works: impl Fn(&str) -> bool + Send + Sync + 'static) -> FakeProber {
        FakeProber {
            works: Box::new(works),
            calls: AtomicUsize::new(0),
            configs: Mutex::new(Vec::new()),
            delay: Duration::ZERO,
            timeouts: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl Prober for FakeProber {
    fn probe(&self, target: &ProbeTarget) -> ProbeResult {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.configs.lock().unwrap().push(target.config.clone());
        self.timeouts.lock().unwrap().push(target.timeout);
        std::thread::sleep(self.delay);
        if (self.works)(&target.config) {
            ProbeResult {
                status: ProbeStatus::Works,
                detail: None,
            }
        } else {
            ProbeResult {
                status: ProbeStatus::AuthFailure,
                detail: Some("Permission denied (publickey).".to_string()),
            }
        }
    }
}

fn probe(plan: &mut ResolvePlan, prober: &FakeProber) {
    plan.probe(
        prober,
        Duration::from_secs(5),
        DEFAULT_JOBS,
        None,
        &mut |_| {},
    );
}

/// The screenshot pair: identical directives, `# privateKeyLocation:
/// keepassxc` on one side only.
const ALMA: &str = "Host alma-build\n    User travis\n    HostName 192.0.2.186\n    Port 22\n    IdentityFile ~/.ssh/to_generic\n    StrictHostKeyChecking no\n    UserKnownHostsFile /dev/null\n    ServerAliveInterval 200\n    IdentitiesOnly yes\n    PasswordAuthentication no\n    ForwardAgent yes\n    ProxyJump jump1\n";

fn alma_with_meta() -> String {
    format!("# privateKeyLocation: keepassxc\n{ALMA}")
}

// TESTMASTER: id=auto-1 tier=? parallel=no
#[test]
fn auto_1_identical_after_normalization_resolves_without_a_question() {
    let home = Home::new(&[
        (
            "a",
            "Host web\n    HostName 10.0.0.1\n    User u\n    Port 22\n    ForwardAgent yes\n",
        ),
        (
            "b",
            "host web\n\tport 22\n\tuser   u\n\thostname 10.0.0.1\n\tforwardagent Yes\n",
        ),
    ]);
    let (mut ws, mut plan) = home.plan();
    assert_eq!(plan.items.len(), 1);
    let it = &plan.items[0];
    assert_eq!(it.rule, Rule::Identical);
    assert_eq!(it.outcome, Outcome::Resolved);
    assert!(it.reason.starts_with("identical"), "{}", it.reason);
    let prober = FakeProber::new(|_| true);
    probe(&mut plan, &prober);
    assert_eq!(prober.calls(), 0, "an identical set is never probed");
    assert_eq!((plan.resolved, plan.need_you), (1, 0));
    let before = home.read(".ssh/config.d/a");
    home.apply(&mut ws, &plan);
    assert_eq!(home.read(".ssh/config.d/a"), before);
    assert!(!home.read(".ssh/config.d/b").contains("web"));
}

// TESTMASTER: id=auto-2 tier=? parallel=no
#[test]
fn auto_2_metadata_only_keeps_metadata_side() {
    // The live definition lacks the metadata; the later copy carries it.
    let home = Home::new(&[("a", ALMA), ("b", &alma_with_meta())]);
    let (mut ws, plan) = home.plan();
    let it = &plan.items[0];
    assert_eq!(it.name, "alma-build");
    assert_eq!(it.rule, Rule::MetadataOnly);
    assert_eq!(it.outcome, Outcome::Resolved);
    assert!(it.reason.starts_with("metadata only"), "{}", it.reason);
    assert_eq!(it.keep, Some(1), "the side with the metadata wins");
    let result = it.result.as_deref().unwrap();
    assert!(
        result.contains("# privateKeyLocation: keepassxc"),
        "{result}"
    );
    assert_eq!(plan.need_you, 0);
    home.apply(&mut ws, &plan);
    let a = home.read(".ssh/config.d/a");
    assert!(
        a.starts_with("# privateKeyLocation: keepassxc\nHost alma-build\n"),
        "{a}"
    );
    assert!(!home.read(".ssh/config.d/b").contains("alma-build"));
    // Nothing is left to resolve.
    assert!(home.load().resolve_plan(None, &env()).items.is_empty());
}

// TESTMASTER: id=auto-2 tier=? parallel=no
#[test]
fn auto_2_metadata_on_the_live_side_drops_the_bare_copy() {
    let home = Home::new(&[("a", &alma_with_meta()), ("b", ALMA)]);
    let (mut ws, plan) = home.plan();
    assert_eq!(plan.items[0].rule, Rule::MetadataOnly);
    assert_eq!(plan.items[0].keep, Some(0));
    let before = home.read(".ssh/config.d/a");
    home.apply(&mut ws, &plan);
    assert_eq!(home.read(".ssh/config.d/a"), before);
    assert_eq!(home.read(".ssh/config.d/b"), "");
}

// TESTMASTER: id=auto-3 tier=? parallel=no
#[test]
fn auto_3_metadata_from_both_sides_newer_file_wins_a_clash() {
    let home = Home::new(&[
        (
            "a",
            "# location: rack 1\n# tags: prod\n# note: build box\nHost db\n    HostName 10.0.0.5\n",
        ),
        (
            "b",
            "# location: rack 9\n# tags: austin\n# privateKeyLocation: keepassxc\nHost db\n    HostName 10.0.0.5\n",
        ),
    ]);
    home.age(".ssh/config.d/a", 1_000);
    home.age(".ssh/config.d/b", 2_000);
    let (mut ws, plan) = home.plan();
    let it = &plan.items[0];
    assert_eq!(it.rule, Rule::MetadataMerged);
    assert!(
        it.reason
            .contains("location from ~/.ssh/config.d/b (newer file)"),
        "{}",
        it.reason
    );
    home.apply(&mut ws, &plan);
    let a = home.read(".ssh/config.d/a");
    assert!(a.contains("# location: rack 9\n"), "{a}");
    assert!(a.contains("# note: build box\n"), "{a}");
    assert!(a.contains("# privateKeyLocation: keepassxc\n"), "{a}");
    assert!(a.contains("# tags: prod, austin\n"), "{a}");
    assert!(!a.contains("rack 1"), "{a}");

    // The other way round: a is newer, so its location wins.
    let home = Home::new(&[
        ("a", "# location: rack 1\nHost db\n    HostName 10.0.0.5\n"),
        ("b", "# location: rack 9\nHost db\n    HostName 10.0.0.5\n"),
    ]);
    home.age(".ssh/config.d/a", 3_000);
    home.age(".ssh/config.d/b", 2_000);
    let (_, plan) = home.plan();
    assert!(
        plan.items[0].result.as_deref().unwrap().contains("rack 1"),
        "{:?}",
        plan.items[0].result
    );
}

// TESTMASTER: id=auto-4 tier=? parallel=no
#[test]
fn auto_4_strict_superset_is_kept() {
    let home = Home::new(&[
        ("a", "Host nas\n    HostName nas.local\n"),
        (
            "b",
            "Host nas\n    HostName nas.local\n    User admin\n    Port 2222\n",
        ),
    ]);
    let (mut ws, mut plan) = home.plan();
    let it = &plan.items[0];
    assert_eq!(it.rule, Rule::Superset);
    assert_eq!(it.keep, Some(1));
    assert!(it.reason.starts_with("superset"), "{}", it.reason);
    assert!(it.reason.contains("User and Port"), "{}", it.reason);
    let prober = FakeProber::new(|_| true);
    probe(&mut plan, &prober);
    assert_eq!(prober.calls(), 0);
    home.apply(&mut ws, &plan);
    assert_eq!(
        home.read(".ssh/config.d/a"),
        "Host nas\n    HostName nas.local\n    User admin\n    Port 2222\n"
    );
}

// TESTMASTER: id=auto-5 tier=? parallel=no
#[test]
fn auto_5_only_the_side_that_logs_in_is_kept() {
    let home = Home::new(&[
        (
            "a",
            "Host vps\n    HostName vps.example.com\n    User admin\n",
        ),
        (
            "b",
            "Host vps\n    HostName vps.example.com\n    User travis\n",
        ),
    ]);
    let (mut ws, mut plan) = home.plan();
    assert_eq!(plan.items[0].rule, Rule::NotProbed);
    assert_eq!(plan.items[0].differs, ["User"]);
    let prober = FakeProber::new(|c| c.contains("User travis"));
    probe(&mut plan, &prober);
    let it = &plan.items[0];
    assert_eq!(it.rule, Rule::OnlyOneLogsIn);
    assert_eq!(it.keep, Some(1));
    assert!(
        it.reason.starts_with("only this one logs in"),
        "{}",
        it.reason
    );
    assert!(
        it.reason.contains("~/.ssh/config.d/a: auth failure"),
        "{}",
        it.reason
    );
    assert_eq!(prober.calls(), 2, "two sides, no merged candidate needed");
    home.apply(&mut ws, &plan);
    assert!(home.read(".ssh/config.d/a").contains("User travis"));
    assert_eq!(home.read(".ssh/config.d/b"), "");
}

// TESTMASTER: id=auto-6 tier=? parallel=no
#[test]
fn auto_6_merged_candidate_that_logs_in_is_written() {
    let home = Home::new(&[
        (
            "a",
            "Host lab\n    HostName lab.example.com\n    User root\n    Port 22\n",
        ),
        (
            "b",
            "Host lab\n    HostName lab.example.com\n    User travis\n    Port 2222\n",
        ),
    ]);
    home.age(".ssh/config.d/a", 4_000);
    home.age(".ssh/config.d/b", 4_000);
    let (mut ws, mut plan) = home.plan();
    let prober = FakeProber::new(|c| c.contains("User travis") && c.contains("Port 22\n"));
    probe(&mut plan, &prober);
    let it = &plan.items[0];
    assert_eq!(it.rule, Rule::MergedLogsIn, "{}", it.reason);
    assert!(
        it.reason.contains("User from ~/.ssh/config.d/b"),
        "{}",
        it.reason
    );
    assert!(
        it.reason.contains("the rest from ~/.ssh/config.d/a"),
        "{}",
        it.reason
    );
    assert!(it.merged.is_some());
    home.apply(&mut ws, &plan);
    let a = home.read(".ssh/config.d/a");
    assert!(
        a.contains("User travis\n") && a.contains("Port 22\n"),
        "{a}"
    );
    assert_eq!(home.read(".ssh/config.d/b"), "");
}

// TESTMASTER: id=auto-7 tier=? parallel=no
#[test]
fn auto_7_tie_break_maintained_then_non_backup_then_newer_then_read_first() {
    let a = "Host t\n    HostName 10.0.0.1\n";
    let b = "Host t\n    HostName 10.0.0.2\n";
    let works = || FakeProber::new(|_| true);

    // Rustorm-maintained: the later side carries metadata.
    let home = Home::new(&[("a", a), ("b", &format!("# note: kept by rustorm\n{b}"))]);
    let (_, mut plan) = home.plan();
    probe(&mut plan, &works());
    assert_eq!(plan.items[0].rule, Rule::Maintained);
    assert_eq!(plan.items[0].keep, Some(1));
    assert!(
        plan.items[0].reason.contains("rustorm-maintained"),
        "{}",
        plan.items[0].reason
    );

    // Non-backup: the backup-named file sorts first, so ssh reads it first.
    let home = Home::new(&[("a.bak", a), ("b", b)]);
    let (_, mut plan) = home.plan();
    probe(&mut plan, &works());
    assert_eq!(plan.items[0].rule, Rule::NonBackup);
    assert!(plan.items[0].sides[plan.items[0].keep.unwrap()]
        .block
        .file
        .ends_with("b"));

    // Newer file.
    let home = Home::new(&[("a", a), ("b", b)]);
    home.age(".ssh/config.d/a", 1_000);
    home.age(".ssh/config.d/b", 9_000);
    let (_, mut plan) = home.plan();
    probe(&mut plan, &works());
    assert_eq!(plan.items[0].rule, Rule::NewerFile);
    assert_eq!(plan.items[0].keep, Some(1));

    // Read first: everything else ties.
    let home = Home::new(&[("a", a), ("b", b)]);
    home.age(".ssh/config.d/a", 5_000);
    home.age(".ssh/config.d/b", 5_000);
    let (_, mut plan) = home.plan();
    probe(&mut plan, &works());
    assert_eq!(plan.items[0].rule, Rule::ReadFirst);
    assert_eq!(plan.items[0].keep, Some(0));
    assert!(
        plan.items[0].reason.contains("which ssh reads first"),
        "{}",
        plan.items[0].reason
    );
}

// TESTMASTER: id=auto-8 tier=? parallel=no
#[test]
fn auto_8_nothing_logs_in_needs_you_and_writes_nothing() {
    let home = Home::new(&[
        ("a", "Host x\n    HostName 10.0.0.1\n    User a\n"),
        ("b", "Host x\n    HostName 10.0.0.2\n    User b\n"),
    ]);
    let (mut ws, mut plan) = home.plan();
    let prober = FakeProber::new(|_| false);
    probe(&mut plan, &prober);
    let it = &plan.items[0];
    assert_eq!(it.rule, Rule::NoneLogsIn);
    assert_eq!(it.outcome, Outcome::NeedYou);
    assert!(
        it.reason.starts_with("need you: nothing logs in"),
        "{}",
        it.reason
    );
    assert!(it.result.is_none());
    // Two sides plus the merged candidates (2 keys, 2 values each, minus
    // the two originals).
    assert_eq!(prober.calls(), 4);
    assert_eq!((plan.resolved, plan.need_you), (0, 1));
    let (a, b) = (home.read(".ssh/config.d/a"), home.read(".ssh/config.d/b"));
    let applied = home.apply(&mut ws, &plan);
    assert!(applied.resolved.is_empty());
    assert_eq!(home.read(".ssh/config.d/a"), a);
    assert_eq!(home.read(".ssh/config.d/b"), b);
}

// TESTMASTER: id=auto-9 tier=? parallel=no
#[test]
fn auto_9_no_probe_leaves_contradicting_sets_for_you() {
    let home = Home::new(&[
        ("a", "Host same\n    HostName s\n"),
        ("b", "Host same\n    HostName s\n"),
        ("c", "Host x\n    HostName 10.0.0.1\n"),
        ("d", "Host x\n    HostName 10.0.0.2\n"),
    ]);
    let (_, plan) = home.plan();
    assert_eq!((plan.resolved, plan.need_you), (1, 1));
    let x = &plan.items[plan.find("x").unwrap()];
    assert_eq!(x.rule, Rule::NotProbed);
    assert_eq!(x.reason, "need you: HostName differs; not probed");
}

// TESTMASTER: id=auto-10 tier=? parallel=no
#[test]
fn auto_10_cancelled_probe_writes_nothing() {
    let home = Home::new(&[
        ("a", "Host x\n    HostName 10.0.0.1\n"),
        ("b", "Host x\n    HostName 10.0.0.2\n"),
        ("c", "Host same\n    HostName s\n"),
        ("d", "Host same\n    HostName s\n"),
    ]);
    let (mut ws, mut plan) = home.plan();
    let cancel = AtomicBool::new(true);
    let prober = FakeProber::new(|_| true);
    plan.probe(
        &prober,
        Duration::from_secs(5),
        4,
        Some(&cancel),
        &mut |_| {},
    );
    assert!(plan.cancelled);
    let before: Vec<String> = ["a", "b", "c", "d"]
        .iter()
        .map(|f| home.read(&format!(".ssh/config.d/{f}")))
        .collect();
    let err = ws.apply_plan(&plan).unwrap_err();
    assert!(err.to_string().contains("interrupted"), "{err}");
    assert!(ws.modified().is_empty());
    let after: Vec<String> = ["a", "b", "c", "d"]
        .iter()
        .map(|f| home.read(&format!(".ssh/config.d/{f}")))
        .collect();
    assert_eq!(before, after);
}

// TESTMASTER: id=auto-14 tier=? parallel=no
#[test]
fn auto_14_every_resolution_names_its_rule_and_never_calls_order_age() {
    let home = Home::new(&[
        ("a", "Host i\n    HostName i\n\nHost m\n    HostName m\n\nHost s\n    HostName s\n\nHost c\n    HostName 1\n"),
        ("b", "Host i\n    HostName i\n\n# note: n\nHost m\n    HostName m\n\nHost s\n    HostName s\n    User u\n\nHost c\n    HostName 2\n"),
    ]);
    home.age(".ssh/config.d/a", 7_000);
    home.age(".ssh/config.d/b", 7_000);
    let (_, mut plan) = home.plan();
    probe(&mut plan, &FakeProber::new(|_| true));
    let rules: Vec<Rule> = plan.items.iter().map(|i| i.rule).collect();
    assert_eq!(
        rules,
        [
            Rule::Identical,
            Rule::MetadataOnly,
            Rule::Superset,
            Rule::ReadFirst
        ]
    );
    for it in &plan.items {
        let label = it.rule.label();
        assert!(it.reason.starts_with(label), "{} vs {label}", it.reason);
        for word in ["older", "newer than"] {
            assert!(!it.reason.contains(word), "{}", it.reason);
        }
    }
    let json = serde_json::to_value(&plan).unwrap();
    assert_eq!(json["items"][0]["rule"], "identical");
    assert_eq!(json["items"][3]["rule"], "read_first");
    assert!(json["items"][1]["reason"]
        .as_str()
        .unwrap()
        .starts_with("metadata only"));
}

// TESTMASTER: id=auto-15 tier=? parallel=no
#[test]
fn auto_15_your_choice_is_never_overridden() {
    let home = Home::new(&[
        ("a", "Host x\n    HostName 10.0.0.1\n"),
        ("b", "Host x\n    HostName 10.0.0.2\n"),
    ]);
    let (mut ws, mut plan) = home.plan();
    plan.decide(0, 0).unwrap();
    assert_eq!(plan.items[0].rule, Rule::YourChoice);
    // Only b logs in, but the choice stands and nothing is probed.
    let prober = FakeProber::new(|c| c.contains("10.0.0.2"));
    probe(&mut plan, &prober);
    assert_eq!(prober.calls(), 0);
    assert_eq!(plan.items[0].rule, Rule::YourChoice);
    assert_eq!(plan.items[0].keep, Some(0));
    assert_eq!(plan.automatic(), 0);
    home.apply(&mut ws, &plan);
    assert!(home.read(".ssh/config.d/a").contains("10.0.0.1"));
    assert_eq!(home.read(".ssh/config.d/b"), "");
    // A choice on an automatic item replaces the rule too.
    let home = Home::new(&[
        ("a", "Host y\n    HostName y\n"),
        ("b", "Host y\n    HostName y\n    User u\n"),
    ]);
    let (_, mut plan) = home.plan();
    assert_eq!(plan.items[0].rule, Rule::Superset);
    plan.decide(0, 0).unwrap();
    assert_eq!(plan.items[0].keep, Some(0));
    assert!(!plan.items[0].result.as_deref().unwrap().contains("User u"));
}

// TESTMASTER: id=auto-16 tier=? parallel=no
#[test]
fn auto_16_three_copies_converge_in_one_pass() {
    let home = Home::new(&[
        ("a", "Host h\n    HostName h.example.com\n"),
        ("b", "Host h\n    hostname h.example.com\n"),
        ("c", "# tags: lab\nHost h\n    HostName h.example.com\n"),
    ]);
    let (mut ws, plan) = home.plan();
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].sides.len(), 3);
    assert_eq!(plan.items[0].rule, Rule::MetadataOnly);
    home.apply(&mut ws, &plan);
    assert_eq!(
        home.read(".ssh/config.d/a"),
        "# tags: lab\nHost h\n    HostName h.example.com\n"
    );
    assert_eq!(home.read(".ssh/config.d/b"), "");
    assert_eq!(home.read(".ssh/config.d/c"), "");
    assert!(home.load().resolve_plan(None, &env()).items.is_empty());
}

// TESTMASTER: id=auto-16 tier=? parallel=no
#[test]
fn auto_16_blocks_sharing_an_alias_join_one_set() {
    let home = Home::new(&[
        ("a", "Host x y\n    HostName xy\n"),
        ("b", "Host x\n    HostName xy\n"),
        ("c", "Host y\n    HostName xy\n"),
    ]);
    let (mut ws, plan) = home.plan();
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].names, ["x", "y"]);
    home.apply(&mut ws, &plan);
    assert_eq!(home.read(".ssh/config.d/a"), "Host x y\n    HostName xy\n");
    assert_eq!(
        home.read(".ssh/config.d/b") + &home.read(".ssh/config.d/c"),
        ""
    );
}

// TESTMASTER: id=auto-17 tier=? parallel=no
#[test]
fn auto_17_backup_file_left_empty_is_named_for_retiring() {
    let home = Home::new(&[
        ("a", "Host w\n    HostName w\n"),
        ("a.bak.20260628", "Host w\n    HostName w\n"),
    ]);
    let (mut ws, plan) = home.plan();
    let applied = home.apply(&mut ws, &plan);
    assert_eq!(applied.retire.len(), 1);
    assert!(ws.files[applied.retire[0]].path.ends_with("a.bak.20260628"));
}

// TESTMASTER: id=auto-18 tier=? parallel=no
#[test]
fn auto_18_probes_run_concurrently_with_the_timeout_and_only_for_contradicting_sets() {
    let mut a = String::new();
    let mut b = String::new();
    for i in 0..8 {
        a.push_str(&format!("Host c{i}\n    HostName 10.0.0.{i}\n\n"));
        b.push_str(&format!("Host c{i}\n    HostName 10.0.1.{i}\n\n"));
    }
    for i in 0..4 {
        a.push_str(&format!("Host same{i}\n    HostName s{i}\n\n"));
        b.push_str(&format!("Host same{i}\n    HostName s{i}\n\n"));
    }
    let home = Home::new(&[("a", &a), ("b", &b)]);
    let (_, mut plan) = home.plan();
    assert_eq!(plan.items.len(), 12);
    let mut prober = FakeProber::new(|c| c.contains("10.0.0."));
    prober.delay = Duration::from_millis(300);
    let start = Instant::now();
    plan.probe(&prober, Duration::from_secs(3), 16, None, &mut |_| {});
    let elapsed = start.elapsed();
    assert_eq!(
        prober.calls(),
        16,
        "two sides of each of the 8 contradicting sets"
    );
    assert!(
        elapsed < Duration::from_millis(1500),
        "16 probes of 300 ms ran serially: {elapsed:?}"
    );
    assert!(prober
        .timeouts
        .lock()
        .unwrap()
        .iter()
        .all(|t| *t == Duration::from_secs(3)));
    assert_eq!((plan.resolved, plan.need_you), (12, 0));
}

#[test]
fn probe_config_holds_the_candidate_host_star_and_the_jump_host() {
    let home = Home::new(&[
        (
            "a",
            "Host jump1\n    HostName 192.0.2.71\n    User jump\n\nHost x\n    HostName 10.0.0.1\n    ProxyJump jump1\n",
        ),
        ("b", "Host x\n    HostName 10.0.0.2\n    ProxyJump jump1\n"),
    ]);
    let (_, mut plan) = home.plan();
    let prober = FakeProber::new(|c| c.contains("10.0.0.2"));
    probe(&mut plan, &prober);
    let configs = prober.configs.lock().unwrap().clone();
    assert_eq!(configs.len(), 2);
    for c in &configs {
        assert!(c.contains("Host jump1\n    HostName 192.0.2.71\n"), "{c}");
        assert!(c.contains("Host *\n    ServerAliveInterval 30\n"), "{c}");
        assert!(!c.contains("Include"), "{c}");
        assert_eq!(c.matches("Host x\n").count(), 1, "{c}");
    }
    assert_eq!(plan.items[0].rule, Rule::OnlyOneLogsIn);
}

#[test]
fn ssh_prober_runs_the_injected_program_with_batch_mode() {
    let home = Home::new(&[
        ("a", "Host x\n    HostName 10.0.0.1\n    User admin\n"),
        ("b", "Host x\n    HostName 10.0.0.1\n    User travis\n"),
    ]);
    #[cfg(unix)]
    let stub = {
        use std::os::unix::fs::PermissionsExt;
        home.write(
            "bin/ssh",
            "#!/bin/sh\ncase \"$*\" in *BatchMode=yes*) ;; *) exit 9;; esac\nif grep -q 'User admin' \"$2\"; then echo denied >&2; exit 255; fi\nexit 0\n",
        );
        let stub = home.path("bin/ssh");
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        stub
    };
    #[cfg(windows)]
    let stub = {
        home.write(
            "bin/ssh.cmd",
            "@echo off\r\nif not \"%~4\"==\"BatchMode=yes\" exit 9\r\nfindstr /C:\"User admin\" \"%~2\" >nul || exit 0\r\n>&2 echo denied\r\nexit 255\r\n",
        );
        home.path("bin/ssh.cmd")
    };
    let (_, mut plan) = home.plan();
    let prober = SshProber { program: stub };
    plan.probe(&prober, Duration::from_secs(2), 4, None, &mut |_| {});
    assert_eq!(plan.items[0].rule, Rule::OnlyOneLogsIn);
    assert_eq!(plan.items[0].keep, Some(1));
}

// TESTMASTER: id=auto-16 tier=? parallel=no
#[test]
fn auto_16_matching_copies_of_a_contradicting_set_still_resolve() {
    let home = Home::new(&[
        ("a", "Host x\n    HostName 10.0.0.1\n"),
        (
            "b",
            "# note: from b\nHost x\n    HostName 10.0.0.1\n    User u\n",
        ),
        ("c", "Host x\n    HostName 10.0.0.2\n"),
    ]);
    let (mut ws, mut plan) = home.plan();
    let it = &plan.items[0];
    assert_eq!(it.rule, Rule::NotProbed);
    assert_eq!(
        it.groups,
        [vec![1, 0], vec![2]],
        "b covers a; c contradicts"
    );
    assert_eq!(it.differs, ["HostName", "User"]);
    // Only the group leads are probed; nothing logs in.
    let prober = FakeProber::new(|_| false);
    probe(&mut plan, &prober);
    assert_eq!(plan.items[0].rule, Rule::NoneLogsIn);
    assert_eq!(
        prober.calls(),
        2 + 2,
        "two leads, then two merged candidates"
    );
    let applied = home.apply(&mut ws, &plan);
    assert_eq!(applied.partial, ["x"]);
    assert_eq!(
        home.read(".ssh/config.d/a"),
        "# note: from b\nHost x\n    HostName 10.0.0.1\n    User u\n"
    );
    assert_eq!(home.read(".ssh/config.d/b"), "");
    assert_eq!(
        home.read(".ssh/config.d/c"),
        "Host x\n    HostName 10.0.0.2\n"
    );
    // What is left is the one real contradiction.
    let plan = home.load().resolve_plan(None, &env());
    assert_eq!(plan.items[0].sides.len(), 2);
    assert_eq!(plan.need_you, 1);
}

// TESTMASTER: id=auto-2 tier=? parallel=no
#[test]
fn auto_2_one_metadata_version_on_several_sides_is_metadata_only() {
    // The alma-build shape: the live file and one backup carry the
    // same metadata line, a second backup carries none.
    let home = Home::new(&[
        ("df", &alma_with_meta()),
        ("df.bak.1", ALMA),
        ("df.bak.2", &alma_with_meta()),
    ]);
    let (mut ws, plan) = home.plan();
    let it = &plan.items[0];
    assert_eq!(it.rule, Rule::MetadataOnly);
    assert!(
        it.reason.starts_with(
            "metadata only: keeps the definition with metadata in ~/.ssh/config.d/df,"
        ),
        "{}",
        it.reason
    );
    let applied = home.apply(&mut ws, &plan);
    assert_eq!(
        applied.retire.len(),
        2,
        "both backups are left with no host"
    );
    assert_eq!(home.read(".ssh/config.d/df"), alma_with_meta());
}
