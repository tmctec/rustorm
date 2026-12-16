//! Runs the release binaries in pairs and writes the results file.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{bail, ensure, Context, Result};
use rustorm_ui::bench::{now_ns, Report, Scenario, SPAWNED_ENV, WINDOW};
use serde_json::{json, Value};

use crate::fixture;
use crate::results::{
    entry, pair_problems, run_problems, Entry, Outside, Pair, Reason, Run, TOOLKITS,
};

/// What to run.
pub struct Plan {
    /// The release binary of each toolkit.
    pub binaries: BTreeMap<String, PathBuf>,
    /// Where fixtures live, one home per size.
    pub fixtures: PathBuf,
    pub hosts: Vec<usize>,
    pub seed: u64,
    pub scenarios: Vec<Scenario>,
    /// Valid pairs each entry needs.
    pub runs: usize,
    /// The same for cold-start, where a run yields one sample.
    pub cold_runs: usize,
    pub timeout: Duration,
    /// A quick check on a busy machine, never a result.
    pub smoke: bool,
    /// Gives gpui a fixture of this size instead, to prove that a
    /// mismatch is caught.
    pub gpui_hosts: Option<usize>,
    /// The highest load average a real matrix starts under.
    pub max_load: f64,
    /// How long the keyboard and mouse must rest before each pair.
    pub quiet: Duration,
    pub out: PathBuf,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
}

/// Seconds since anyone touched the keyboard, mouse or trackpad.
fn seconds_since_input() -> f64 {
    const HID_SYSTEM_STATE: i32 = 1;
    const ANY_INPUT: u32 = u32::MAX;
    // SAFETY: takes two numbers and returns one.
    unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT) }
}

fn load() -> f64 {
    let mut l = [0f64; 3];
    // SAFETY: the buffer holds the three values asked for.
    unsafe { libc::getloadavg(l.as_mut_ptr(), 3) };
    l[0]
}

/// The output of a command, trimmed, or an empty string.
fn read(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd)
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// Blocks until nobody has touched the machine for `quiet`: a window that
/// opened sooner would take the keyboard from whoever is using it.
fn wait_for_quiet(quiet: Duration) {
    let mut waited = 0;
    while seconds_since_input() < quiet.as_secs_f64() {
        if waited % 60 == 0 {
            eprintln!("waiting for {} s without input", quiet.as_secs());
        }
        sleep(Duration::from_secs(1));
        waited += 1;
    }
}

/// How much of all cores the machine leaves unused, over one second.
fn cpu_idle() -> Option<f64> {
    let out = read("/usr/bin/top", &["-l", "2", "-n", "0", "-s", "1"]);
    let line = out.lines().rfind(|l| l.starts_with("CPU usage"))?;
    line.rsplit(", ").next()?.split('%').next()?.parse().ok()
}

/// Waits for `child` until `limit`; none when it had to be killed.
fn wait(child: &Child, limit: Duration) -> Result<Option<(i32, libc::rusage)>> {
    let pid = child.id() as libc::pid_t;
    let until = Instant::now() + limit;
    loop {
        let mut status = 0;
        // SAFETY: `pid` is our own unreaped child and both out pointers
        // are valid; nothing else waits for it.
        let (got, usage) = unsafe {
            let mut usage: libc::rusage = std::mem::zeroed();
            (
                libc::wait4(pid, &mut status, libc::WNOHANG, &mut usage),
                usage,
            )
        };
        if got == pid {
            return Ok(Some((status, usage)));
        }
        ensure!(got == 0, "wait4: {}", std::io::Error::last_os_error());
        if Instant::now() >= until {
            // SAFETY: as above; the child is reaped here.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, &mut status, 0);
            }
            return Ok(None);
        }
        sleep(Duration::from_millis(10));
    }
}

fn millis(t: libc::timeval) -> f64 {
    t.tv_sec as f64 * 1e3 + t.tv_usec as f64 / 1e3
}

/// A failed or finished process: its run when it reported, its problems
/// and its log.
struct Outcome {
    run: Option<Run>,
    reasons: Vec<Reason>,
    log: String,
}

/// Starts one GUI on `home` and waits for its report.
fn launch(
    plan: &Plan,
    toolkit: &str,
    scenario: Scenario,
    home: &Path,
    sha: &str,
) -> Result<Outcome> {
    let scratch = plan.out.with_extension("tmp");
    fs::create_dir_all(&scratch)?;
    let (out, err) = (scratch.join("stdout"), scratch.join("stderr"));
    let mut cmd = Command::new(&plan.binaries[toolkit]);
    // Nothing of the user's environment gets in: no agent, no real home.
    cmd.env_clear()
        .env("HOME", home)
        .env("PATH", "/usr/bin:/bin")
        .env("LANG", "en_US.UTF-8")
        .arg("--config")
        .arg(home.join(".ssh/config"))
        .args(["--bench", scenario.name()])
        .stdin(Stdio::null())
        .stdout(File::create(&out)?)
        .stderr(File::create(&err)?);
    if let Some(tmp) = std::env::var_os("TMPDIR") {
        cmd.env("TMPDIR", tmp);
    }
    let start = Instant::now();
    let child = cmd.env(SPAWNED_ENV, now_ns().to_string()).spawn()?;
    let ended = wait(&child, plan.timeout)?;
    let wall = start.elapsed();
    let mut reasons = Vec::new();
    let mut run = None;
    match ended {
        None => reasons.push(Reason::fatal(format!(
            "{toolkit}: timed out after {} s",
            plan.timeout.as_secs()
        ))),
        Some((status, _)) if libc::WIFSIGNALED(status) => reasons.push(Reason::fatal(format!(
            "{toolkit}: killed by signal {}",
            libc::WTERMSIG(status)
        ))),
        Some((status, _)) if libc::WEXITSTATUS(status) != 0 => reasons.push(Reason::fatal(
            format!("{toolkit}: exit status {}", libc::WEXITSTATUS(status)),
        )),
        Some((_, usage)) => {
            let text = fs::read_to_string(&out)?;
            match serde_json::from_str::<Report>(text.lines().last().unwrap_or_default()) {
                Err(e) => reasons.push(Reason::fatal(format!("{toolkit}: no report: {e}"))),
                Ok(mut report) => {
                    report.round();
                    let r = Run {
                        fixture_sha256: sha.into(),
                        report,
                        outside: Outside {
                            cpu_ms: millis(usage.ru_utime) + millis(usage.ru_stime),
                            peak_rss_bytes: usage.ru_maxrss as u64,
                            wall_ms: wall.as_secs_f64() * 1e3,
                        },
                    };
                    reasons.extend(run_problems(toolkit, scenario, &r));
                    run = Some(r);
                }
            }
        }
    }
    if !plan.smoke && seconds_since_input() < wall.as_secs_f64() {
        // Whatever else went wrong, the input may have caused it.
        for r in &mut reasons {
            r.disturbed = true;
        }
        reasons.push(Reason::disturbed(format!(
            "{toolkit}: the keyboard or mouse was used during the run"
        )));
    }
    let log = fs::read_to_string(&err).unwrap_or_default();
    let tail: Vec<&str> = log.lines().rev().take(20).collect();
    let mut log = tail.into_iter().rev().collect::<Vec<_>>().join("\n");
    for (path, name) in [
        (home.to_path_buf(), "<fixture>"),
        (std::env::current_dir()?, "<repo>"),
        (rustorm_core::home_dir().unwrap_or_default(), "/home/me"),
    ] {
        let path = path.display().to_string();
        if !path.is_empty() {
            log = log.replace(&path, name);
        }
    }
    fs::remove_dir_all(&scratch)?;
    Ok(Outcome { run, reasons, log })
}

/// One pair, `first` first.
fn pair(
    plan: &Plan,
    hosts: usize,
    scenario: Scenario,
    attempt: usize,
    homes: &BTreeMap<String, (PathBuf, String)>,
) -> Result<(Pair, bool)> {
    let load = load();
    let mut order = TOOLKITS;
    if attempt % 2 == 1 {
        order.reverse();
    }
    let mut runs = BTreeMap::new();
    let mut reasons = Vec::new();
    let mut logs = BTreeMap::new();
    for toolkit in order {
        let (home, sha) = &homes[toolkit];
        let o = launch(plan, toolkit, scenario, home, sha)?;
        if !o.reasons.is_empty() {
            logs.insert(toolkit.to_string(), o.log);
        }
        reasons.extend(o.reasons);
        if let Some(r) = o.run {
            runs.insert(toolkit.to_string(), r);
        }
    }
    if let (true, Some(a), Some(b)) = (reasons.is_empty(), runs.get("egui"), runs.get("gpui")) {
        reasons = pair_problems(a, b);
    }
    let valid = reasons.is_empty();
    let fatal = reasons.iter().any(|r| !r.disturbed);
    let pair = Pair {
        fixture_hosts: hosts,
        scenario,
        attempt,
        first: order[0].into(),
        load,
        valid,
        reasons: reasons.into_iter().map(|r| r.text).collect(),
        logs,
        runs: valid.then_some(runs),
    };
    Ok((pair, fatal))
}

fn locked_version(name: &str) -> String {
    let lock = fs::read_to_string("Cargo.lock").unwrap_or_default();
    lock.split("[[package]]")
        .find(|p| p.contains(&format!("\nname = \"{name}\"\n")))
        .and_then(|p| p.split("version = \"").nth(1)?.split('"').next())
        .unwrap_or_default()
        .to_string()
}

fn machine() -> Value {
    json!({
        "model": read("/usr/sbin/sysctl", &["-n", "hw.model"]),
        "cpu": read("/usr/sbin/sysctl", &["-n", "machdep.cpu.brand_string"]),
        "cores": read("/usr/sbin/sysctl", &["-n", "hw.ncpu"]).parse::<u64>().ok(),
        "memory_bytes": read("/usr/sbin/sysctl", &["-n", "hw.memsize"]).parse::<u64>().ok(),
        "os": format!("macOS {} ({})", read("/usr/bin/sw_vers", &["-productVersion"]),
            read("/usr/bin/sw_vers", &["-buildVersion"])),
        "power": read("/usr/bin/pmset", &["-g", "batt"]).lines().next().unwrap_or_default(),
    })
}

/// Runs the whole matrix and writes the results file after every entry.
pub fn run(plan: &Plan) -> Result<Vec<Entry>> {
    let before = load();
    if !plan.smoke && before > plan.max_load {
        bail!(
            "the load average is {before:.1}; a matrix starts at {} or less",
            plan.max_load
        );
    }
    if let Some(dir) = plan.out.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut sizes = BTreeMap::new();
    for toolkit in TOOLKITS {
        let bin = &plan.binaries[toolkit];
        let meta = fs::metadata(bin)
            .with_context(|| format!("{} (run make build-bench)", bin.display()))?;
        sizes.insert(toolkit, meta.len());
    }
    // Keeps the displays on for as long as this process lives.
    let mut awake = Command::new("/usr/bin/caffeinate")
        .args(["-di", "-w", &std::process::id().to_string()])
        .spawn()?;
    let mut fixtures = BTreeMap::new();
    for hosts in plan.hosts.iter().copied().chain(plan.gpui_hosts) {
        let home = plan.fixtures.join(hosts.to_string());
        if !home.exists() {
            fixture::generate(&home, hosts, plan.seed)?;
        }
        let sha = fixture::digest(&home)?;
        fixtures.insert(hosts, (home, sha));
    }
    let mut pairs: Vec<Pair> = Vec::new();
    let mut entries: Vec<Entry> = Vec::new();
    let started = read("/bin/date", &["-u", "+%Y-%m-%dT%H:%M:%SZ"]);
    let clock = Instant::now();
    let idle_before = cpu_idle();
    // Read before the results file itself becomes an uncommitted change.
    let commit = read("git", &["rev-parse", "HEAD"]);
    let sources = [
        "status",
        "--porcelain",
        "--",
        "crates",
        "Cargo.toml",
        "Cargo.lock",
    ];
    let uncommitted = !read("git", &sources).is_empty();
    // The first launch after a build pays for macOS's scan of the binary.
    let (home, sha) = &fixtures[&plan.hosts[0]];
    for toolkit in TOOLKITS {
        launch(plan, toolkit, Scenario::ColdStart, home, sha)?;
    }
    for &hosts in &plan.hosts {
        let homes: BTreeMap<String, (PathBuf, String)> = TOOLKITS
            .iter()
            .map(|t| {
                let size = plan.gpui_hosts.filter(|_| *t == "gpui").unwrap_or(hosts);
                (t.to_string(), fixtures[&size].clone())
            })
            .collect();
        for &scenario in &plan.scenarios {
            let from = pairs.len();
            let mut condemned = false;
            let wanted = match scenario {
                Scenario::ColdStart => plan.cold_runs,
                _ => plan.runs,
            };
            let mut good = 0;
            let mut attempt = 0;
            while good < wanted && !condemned && attempt < wanted * 3 {
                if !plan.smoke {
                    wait_for_quiet(plan.quiet);
                }
                let (p, fatal) = pair(plan, hosts, scenario, attempt, &homes)?;
                eprintln!(
                    "{hosts} {} {attempt}: {}",
                    scenario.name(),
                    if p.valid {
                        "valid".into()
                    } else {
                        p.reasons.join("; ")
                    }
                );
                good += usize::from(p.valid);
                condemned |= fatal;
                pairs.push(p);
                attempt += 1;
            }
            entries.push(entry(hosts, scenario, &pairs[from..], wanted, condemned));
            let doc = json!({
                "schema": 1,
                "smoke": plan.smoke,
                "started": started,
                "minutes": clock.elapsed().as_secs_f64() / 60.,
                "machine": machine(),
                "load_average": { "before": before, "after": load() },
                "cpu_idle_percent": { "before": idle_before, "after": cpu_idle() },
                "commit": commit,
                "uncommitted_sources": uncommitted,
                "toolchain": {
                    "rustc": read("rustc", &["-V"]),
                    "egui": locked_version("egui"),
                    "eframe": locked_version("eframe"),
                    "gpui": locked_version("gpui"),
                },
                "method": {
                    "pairs": plan.runs,
                    "cold_start_pairs": plan.cold_runs,
                    "timeout_secs": plan.timeout.as_secs(),
                    "seed": plan.seed,
                    "window": [WINDOW.0, WINDOW.1],
                },
                "binary_size_bytes": sizes,
                "fixtures": fixtures.iter().map(|(h, (_, sha))| json!({"hosts": h, "sha256": sha})).collect::<Vec<_>>(),
                "entries": entries,
                "pairs": pairs,
            });
            fs::write(&plan.out, serde_json::to_string(&doc)? + "\n")?;
        }
    }
    for (hosts, (home, sha)) in &fixtures {
        ensure!(
            fixture::digest(home)? == *sha,
            "a run changed the {hosts}-host fixture"
        );
    }
    let _ = awake.kill();
    let _ = awake.wait();
    Ok(entries)
}
