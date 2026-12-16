//! The automatic resolution panel's state (docs/cli.md D39–D41), shared by
//! the Conflicts and Combine dialogs: the plan, a login probe run on a
//! background thread, and the user's choices for the items that need them.
//! It holds no toolkit types, so any front end can draw it.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Duration;

use rustorm_core::{Outcome, ProbeEvent, Prober, ResolveItem, ResolvePlan, Rule};

/// What the probe thread sends: each result as it lands, then the probed
/// plan.
enum Landed {
    Event(ProbeEvent),
    Done(Box<ResolvePlan>),
}

/// A login probe run in flight.
struct PlanRun {
    rx: Receiver<Landed>,
    cancel: Arc<AtomicBool>,
    landed: Vec<ProbeEvent>,
    hosts: usize,
}

impl Drop for PlanRun {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

impl std::fmt::Debug for PlanRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlanRun")
            .field("landed", &self.landed.len())
            .field("hosts", &self.hosts)
            .finish_non_exhaustive()
    }
}

/// The automatic plan a dialog shows.
#[derive(Debug)]
pub struct AutoPlan {
    plan: ResolvePlan,
    run: Option<PlanRun>,
}

/// The items' identity across re-reads: the file and text of every side.
fn key(it: &ResolveItem) -> Vec<(PathBuf, String)> {
    it.sides
        .iter()
        .map(|s| (s.block.file.clone(), s.block.text.clone()))
        .collect()
}

/// Carries onto `onto` every decision of `from` (rules, probe results,
/// choices) for an item whose sides are unchanged; other items stay as
/// `onto` has them.
fn carry_matching(from: &ResolvePlan, onto: &mut ResolvePlan) {
    let mut from = from.clone();
    from.items
        .retain(|it| onto.items.iter().any(|o| key(o) == key(it)));
    from.cancelled = false;
    // Every remaining item matches, so carrying cannot fail.
    let _ = from.carry(onto);
}

impl AutoPlan {
    /// The panel for `plan`, not probed yet.
    pub fn new(plan: ResolvePlan) -> AutoPlan {
        AutoPlan { plan, run: None }
    }

    /// The plan as decided so far.
    pub fn plan(&self) -> &ResolvePlan {
        &self.plan
    }

    /// `2 resolved automatically, 1 need you.`, or with choices made
    /// `2 resolved automatically, 1 by your choice, 0 need you.`
    pub fn summary(&self) -> String {
        let choices = self
            .plan
            .items
            .iter()
            .filter(|i| i.rule == Rule::YourChoice)
            .count();
        let by_you = if choices > 0 {
            format!(", {choices} by your choice")
        } else {
            String::new()
        };
        format!(
            "{} resolved automatically{by_you}, {} need you.",
            self.plan.automatic(),
            self.plan.need_you
        )
    }

    /// Items one Apply writes: resolved by a rule or by a choice.
    pub fn resolved(&self) -> Vec<usize> {
        (0..self.plan.items.len())
            .filter(|&i| self.plan.items[i].outcome == Outcome::Resolved)
            .collect()
    }

    /// Items left for the user.
    pub fn need_you(&self) -> Vec<usize> {
        self.plan.need_you_items()
    }

    /// Items whose values contradict and that no login decided yet.
    pub fn unprobed(&self) -> usize {
        self.plan
            .items
            .iter()
            .filter(|i| i.rule == Rule::NotProbed)
            .count()
    }

    /// True while the login probes run.
    pub fn probing(&self) -> bool {
        self.run.is_some()
    }

    /// (results landed, hosts being probed) of the run in flight.
    pub fn progress(&self) -> Option<(usize, usize)> {
        self.run.as_ref().map(|r| (r.landed.len(), r.hosts))
    }

    /// The results landed so far in the run in flight.
    pub fn landed(&self) -> &[ProbeEvent] {
        self.run.as_ref().map_or(&[], |r| r.landed.as_slice())
    }

    /// Starts logging in to every side of each contradicting item, and to
    /// its merged candidates where no side logs in, on a background thread
    /// (D40). `notify` runs after each result, to wake the front end.
    /// False when a run is in flight or nothing needs a probe.
    pub fn probe(
        &mut self,
        prober: Arc<dyn Prober>,
        timeout: Duration,
        jobs: usize,
        notify: impl Fn() + Send + 'static,
    ) -> bool {
        let hosts = self.unprobed();
        if self.run.is_some() || hosts == 0 {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&cancel);
        let mut plan = self.plan.clone();
        std::thread::spawn(move || {
            plan.probe(prober.as_ref(), timeout, jobs, Some(&stop), &mut |e| {
                if tx.send(Landed::Event(e.clone())).is_ok() {
                    notify();
                }
            });
            if !plan.cancelled && tx.send(Landed::Done(Box::new(plan))).is_ok() {
                notify();
            }
        });
        self.run = Some(PlanRun {
            rx,
            cancel,
            landed: Vec::new(),
            hosts,
        });
        true
    }

    /// Takes the results that landed since the last call, and the probed
    /// plan once the run ends. True when anything landed.
    pub fn poll(&mut self) -> bool {
        let Some(run) = &mut self.run else {
            return false;
        };
        let mut any = false;
        let mut done = None;
        while let Ok(m) = run.rx.try_recv() {
            any = true;
            match m {
                Landed::Event(e) => run.landed.push(e),
                Landed::Done(plan) => done = Some(plan),
            }
        }
        if let Some(probed) = done {
            self.run = None;
            carry_matching(&probed, &mut self.plan);
            self.plan.probed = true;
        }
        any
    }

    /// Stops the run in flight; its results are dropped and nothing is
    /// written.
    pub fn cancel(&mut self) {
        self.run = None;
    }

    /// Records the user's choice for a 'need you' item: side `side` wins
    /// (`your choice`). Refused while probing.
    pub fn decide(&mut self, item: usize, side: usize) -> rustorm_core::Result<()> {
        if self.run.is_some() {
            return Err(rustorm_core::Error::Usage(
                "wait for the probes to finish.".to_string(),
            ));
        }
        self.plan.decide(item, side)
    }

    /// Takes a plan built again from the files as they are now, keeping
    /// the probe results and choices of every item whose sides are
    /// unchanged.
    pub fn replace(&mut self, fresh: ResolvePlan) {
        let old = std::mem::replace(&mut self.plan, fresh);
        carry_matching(&old, &mut self.plan);
    }
}
