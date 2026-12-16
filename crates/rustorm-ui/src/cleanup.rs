//! The Cleanup dialog's state: every duplicate host in the workspace,
//! probed on a background thread, applied through the reconcile engine
//! (docs/cli.md, cleanup). Same-name sets carry the automatic resolution
//! (D39–D41): Apply all takes every automatic resolution, and with Log in
//! with ssh the contradicting sets are decided by login (D40).

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use rustorm_core::{
    run_probes, Action as Fix, CleanupReport, Definition, Env, Finding, ProbeResult, ProbeTarget,
    Prober, Rule, Workspace, DEFAULT_JOBS, DEFAULT_TIMEOUT,
};

use crate::auto::AutoPlan;
use crate::ops::Op;

/// A probe run in flight: its targets, the channel its worker thread
/// sends results on, and the flag that stops it.
struct ProbeRun {
    targets: Vec<ProbeTarget>,
    pending: Vec<bool>,
    rx: Receiver<(usize, ProbeResult)>,
    cancel: Arc<AtomicBool>,
}

impl std::fmt::Debug for ProbeRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProbeRun")
            .field("targets", &self.targets.len())
            .field("pending", &self.pending.iter().filter(|p| **p).count())
            .finish_non_exhaustive()
    }
}

impl Drop for ProbeRun {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

/// A probe result kept across re-reports, keyed by the block it probed.
#[derive(Debug, Clone)]
struct Known {
    file: PathBuf,
    name: String,
    text: String,
    result: ProbeResult,
}

/// The open Cleanup dialog.
#[derive(Debug)]
pub struct CleanupView {
    report: CleanupReport,
    selected: Option<usize>,
    auth: bool,
    run: Option<ProbeRun>,
    /// The automatic plan of the same-name sets and its login probes.
    login: AutoPlan,
    known: Vec<Known>,
    /// The messages of the last write.
    messages: Vec<String>,
    error: Option<String>,
}

impl CleanupView {
    pub fn new(report: CleanupReport) -> CleanupView {
        let selected = (!report.findings.is_empty()).then_some(0);
        CleanupView {
            login: AutoPlan::new(report.plan.clone()),
            report,
            selected,
            auth: false,
            run: None,
            known: Vec::new(),
            messages: Vec::new(),
            error: None,
        }
    }

    /// The report the dialog shows, with every probe result recorded so
    /// far.
    pub fn report(&self) -> &CleanupReport {
        &self.report
    }

    /// The selected finding's index.
    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// True while probes are running, the login probes of the automatic
    /// plan included.
    pub fn probing(&self) -> bool {
        self.run.is_some() || self.login.probing()
    }

    /// The automatic plan of the same-name sets, with its login probes.
    pub fn auto(&self) -> &AutoPlan {
        &self.login
    }

    /// Counts automatically resolved findings, explicit choices, and pending findings.
    pub fn auto_summary(&self) -> String {
        let applicable = self.report.applicable();
        let chosen = applicable
            .iter()
            .filter(|&&index| self.report.findings[index].rule == Some(Rule::YourChoice))
            .count();
        let automatic = applicable.len() - chosen;
        let pending = self.report.findings.len() - applicable.len();
        if chosen == 0 {
            format!("{automatic} resolved automatically, {pending} need you.")
        } else {
            format!(
                "{automatic} resolved automatically, {chosen} by your choice, {pending} need you."
            )
        }
    }

    /// Probes only the contradicting same-name sets in the automatic plan.
    pub fn probe_login(
        &mut self,
        prober: Arc<dyn Prober>,
        notify: impl Fn() + Send + 'static,
    ) -> bool {
        self.login
            .probe(prober, DEFAULT_TIMEOUT, DEFAULT_JOBS, notify)
    }

    /// Stops the automatic login probes and discards their pending results.
    pub fn stop_login(&mut self) {
        self.login.cancel();
    }

    /// Keeps an explicitly chosen side of an undecided same-name set.
    /// Apply still controls when the files are written.
    pub fn choose(&mut self, item: usize, side: usize) {
        if self.probing() {
            return;
        }
        match self.login.decide(item, side) {
            Ok(()) => {
                self.report.set_plan(self.login.plan().clone());
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    /// (probes finished, probes started) of the run in flight.
    pub fn progress(&self) -> Option<(usize, usize)> {
        self.run.as_ref().map(|r| {
            let total = r.targets.len();
            (total - r.pending.iter().filter(|p| **p).count(), total)
        })
    }

    /// True when Log in with ssh is checked.
    pub fn auth(&self) -> bool {
        self.auth
    }

    /// The messages of the last write: one per change, then the count of
    /// findings that remain.
    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    /// The last refused action's message.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The status `d` shows: `probing…` while its probe runs, else its
    /// status label (`works`, `not probed`, ...).
    pub fn status_text(&self, d: &Definition) -> &'static str {
        let pending = self.run.as_ref().is_some_and(|r| {
            r.targets.iter().zip(&r.pending).any(|(t, p)| {
                *p && t.file == d.block.file && t.line == d.block.line && t.name == d.name
            })
        });
        if pending {
            "probing…"
        } else {
            d.status_label()
        }
    }

    /// Shows `message` as the refused action's, or clears it.
    pub fn set_error(&mut self, message: Option<String>) {
        self.error = message;
    }

    /// Takes the results that landed since the last frame. True when any
    /// did.
    pub fn poll(&mut self) -> bool {
        let logged_in = self.login.poll();
        if logged_in && !self.login.probing() {
            self.report.set_plan(self.login.plan().clone());
        }
        let Some(run) = &mut self.run else {
            return logged_in;
        };
        let mut landed = Vec::new();
        while let Ok((i, result)) = run.rx.try_recv() {
            if let Some(p) = run.pending.get_mut(i) {
                *p = false;
            }
            landed.push((run.targets[i].clone(), result));
        }
        let finished = run.pending.iter().all(|p| !p);
        for (target, result) in &landed {
            self.report.record(target, result);
            let text = self
                .report
                .findings
                .iter()
                .flat_map(|f| &f.definitions)
                .find(|d| {
                    d.block.file == target.file
                        && d.block.line == target.line
                        && d.name == target.name
                })
                .map(|d| d.block.text.clone())
                .unwrap_or_default();
            self.known
                .retain(|k| !(k.file == target.file && k.name == target.name && k.text == text));
            self.known.push(Known {
                file: target.file.clone(),
                name: target.name.clone(),
                text,
                result: result.clone(),
            });
        }
        if finished {
            self.run = None;
        }
        logged_in || !landed.is_empty()
    }

    /// Takes a fresh report and records on it every result already known
    /// for an unchanged block, and the plan's logins of unchanged sets.
    pub fn update(&mut self, report: CleanupReport) {
        let names = self
            .selected
            .and_then(|i| self.report.findings.get(i))
            .map(|f| (f.kind, f.names.clone()));
        self.report = report;
        self.login.replace(self.report.plan.clone());
        self.report.set_plan(self.login.plan().clone());
        let mut hits = Vec::new();
        for f in &self.report.findings {
            for d in &f.definitions {
                if let Some(k) = self
                    .known
                    .iter()
                    .find(|k| k.file == d.block.file && k.name == d.name && k.text == d.block.text)
                {
                    hits.push((target_of(d), k.result.clone()));
                }
            }
        }
        for (t, r) in &hits {
            self.report.record(t, r);
        }
        let n = self.report.findings.len();
        self.selected = names
            .and_then(|(kind, names)| {
                self.report
                    .findings
                    .iter()
                    .position(|f| f.kind == kind && f.names == names)
            })
            .or_else(|| (n > 0).then(|| self.selected.unwrap_or(0).min(n - 1)));
    }
}

/// The probe target a definition is probed through.
fn target_of(d: &Definition) -> ProbeTarget {
    ProbeTarget {
        name: d.name.clone(),
        file: d.block.file.clone(),
        line: d.block.line,
        endpoint: d.endpoint.clone(),
        config: d.probe_config.clone(),
        timeout: DEFAULT_TIMEOUT,
    }
}

/// The core's recommendation in the dialog's words: buttons, not flags.
pub fn recommendation_text(text: &str) -> String {
    let text = match text.find(" with --fold ") {
        Some(i) => &text[..i],
        None => text,
    };
    text.replace(
        "decide with rustorm reconcile",
        "decide in the Conflicts… dialog",
    )
    .replace(
        "probe with --auth to decide",
        "probe with Log in with ssh to decide",
    )
}

impl CleanupView {
    /// The dialog on every finding of `ws`.
    pub fn open(ws: &Workspace, env: &Env) -> CleanupView {
        CleanupView::new(ws.cleanup_report(None, env))
    }

    /// The selected finding.
    pub fn selected_finding(&self) -> Option<&Finding> {
        self.selected.and_then(|i| self.report.findings.get(i))
    }

    /// Selects finding `i`.
    pub fn select(&mut self, i: usize) {
        if i < self.report.findings.len() {
            self.selected = Some(i);
        }
    }

    /// Checks or unchecks Log in with ssh; refused while probing.
    pub fn set_auth(&mut self, auth: bool) {
        if !self.probing() {
            self.auth = auth;
        }
    }

    /// Starts probing every definition on a background thread through
    /// `prober`, and with Log in with ssh also logs in to the plan's
    /// contradicting same-name sets through `login` (D40). `notify` runs
    /// after each result, to wake the front end. False while probing or
    /// with nothing to probe.
    pub fn probe(
        &mut self,
        prober: Arc<dyn Prober>,
        login: Arc<dyn Prober>,
        notify: impl Fn() + Clone + Send + 'static,
    ) -> bool {
        if self.probing() || self.report.findings.is_empty() {
            return false;
        }
        let targets = self.report.probe_targets(DEFAULT_TIMEOUT);
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let work = targets.clone();
        let stop = Arc::clone(&cancel);
        let wake = notify.clone();
        std::thread::spawn(move || {
            run_probes(
                &work,
                prober.as_ref(),
                DEFAULT_JOBS,
                Some(&stop),
                &mut |i, r| {
                    if tx.send((i, r)).is_ok() {
                        wake();
                    }
                },
            );
        });
        self.error = None;
        self.messages.clear();
        // Only a login decides a contradicting same-name set (D40), so the
        // plan is probed with Log in with ssh alone.
        if self.auth {
            self.probe_login(login, notify);
        }
        self.run = Some(ProbeRun {
            pending: vec![true; targets.len()],
            targets,
            rx,
            cancel,
        });
        true
    }

    /// The write Apply asks for: the selected finding's recommendation;
    /// `None` while probing, for a fold, or with nothing to apply.
    pub fn apply_op(&self) -> Option<Op> {
        let i = self.selected?;
        let f = &self.report.findings[i];
        if self.probing() || f.recommendation.action.is_none_or(|a| a == Fix::Fold) {
            return None;
        }
        Some(Op::Cleanup {
            report: Box::new(self.report.clone()),
            findings: vec![i],
        })
    }

    /// The write Apply all asks for: every recommendation but folds, as
    /// `--apply` takes them; `None` while probing or with none.
    pub fn apply_all_op(&self) -> Option<Op> {
        let chosen = self.report.applicable();
        if self.probing() || chosen.is_empty() {
            return None;
        }
        Some(Op::Cleanup {
            report: Box::new(self.report.clone()),
            findings: chosen,
        })
    }

    /// The write Fold asks for on the selected same-target finding; `None`
    /// while probing or for any other finding.
    pub fn fold_op(&self) -> Option<Op> {
        let f = self.selected_finding()?;
        if self.probing() || f.recommendation.action != Some(Fix::Fold) {
            return None;
        }
        Some(Op::Fold {
            finding: Box::new(f.clone()),
            hosts: f.definitions[1..].iter().map(|d| d.name.clone()).collect(),
        })
    }

    /// After a write: `message` (when it succeeded) and the findings of
    /// `ws` read again, with the probe results of unchanged blocks kept.
    pub fn wrote(&mut self, message: Option<String>, ws: &Workspace, env: &Env) {
        if let Some(m) = message {
            self.messages = vec![m];
            self.error = None;
        }
        self.update(ws.cleanup_report(None, env));
    }
}
