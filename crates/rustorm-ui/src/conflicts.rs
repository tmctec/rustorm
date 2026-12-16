//! The Conflicts dialog's state: the automatic resolution plan of every
//! duplicate set (D39–D41), and each pair of the reconcile report, live
//! and copy, decided by hand (docs/cli.md, reconcile). A front end draws
//! it, turns clicks into [`PairAction`]s, and runs the [`Op`]s it returns.

use std::path::PathBuf;

use rustorm_core::{
    canonical_key, is_meta_key, parse_meta_line, Decision, Env, KeyPick, Outcome, Pair, PairKind,
    Pick, ReconcileReport, ResolvePlan, Workspace,
};

use crate::auto::AutoPlan;
use crate::ops::{Op, PairDecision};

/// The open Conflicts dialog.
#[derive(Debug)]
pub struct ConflictsView {
    report: ReconcileReport,
    /// The automatic resolution plan of every duplicate set.
    auto: AutoPlan,
    /// Index into `report.items`.
    selected: Option<usize>,
    /// Pairs decided without a write this session (kept live, keys that
    /// kept a difference, orphans left out), as (name, copy file).
    kept: Vec<(String, PathBuf)>,
    /// The per-key chooser, one pick per key of the selected pair.
    picks: Vec<Pick>,
    retire: Option<RetireView>,
    error: Option<String>,
}

/// The Retire confirmation inside the Conflicts dialog.
#[derive(Debug, Clone)]
pub struct RetireView {
    /// The file, absolute.
    pub file: PathBuf,
    /// The file as messages print it (`~/...`).
    pub label: String,
    /// True once a retire was refused; `blockers` and `orphans` are then
    /// kept current.
    pub refused: bool,
    /// What blocks it: `lab-1 (conflict)`, `printer (orphan)`, ...
    pub blockers: Vec<String>,
    /// The file's undecided orphans, each offered Add and Leave out.
    pub orphans: Vec<Pair>,
}

/// A decision on the selected pair, or on an orphan of the Retire
/// confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairAction {
    /// Keep live; nothing is written, the pair counts as decided.
    KeepLive,
    /// The live block takes the copy's settings.
    TakeCopy,
    /// Take the keys marked copy; keep the rest.
    ApplyKeys,
    /// Drop every identical copy from the selected pair's copy file.
    DropIdentical,
    /// Add orphan `i` of the Retire confirmation to the main config.
    AddOrphan(usize),
    /// Leave orphan `i` out.
    LeaveOut(usize),
}

/// The reconcile write a [`PairAction`] asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairRequest {
    /// The write to run.
    pub op: Op,
    /// The pairs kept live once it succeeds; pass them to
    /// [`ConflictsView::set_kept`].
    pub kept: Vec<(String, PathBuf)>,
}

impl ConflictsView {
    /// The dialog on `report` and `plan`, the first pair in list order
    /// selected.
    pub fn new(report: ReconcileReport, plan: ResolvePlan) -> ConflictsView {
        let mut view = ConflictsView {
            report,
            auto: AutoPlan::new(plan),
            selected: None,
            kept: Vec::new(),
            picks: Vec::new(),
            retire: None,
            error: None,
        };
        view.select(view.order().first().copied());
        view
    }

    /// The dialog on `ws`, or `None` when no host is duplicated.
    pub fn open(ws: &Workspace, env: &Env) -> Option<ConflictsView> {
        let report = ws.reconcile_report(None);
        (!report.items.is_empty()).then(|| ConflictsView::new(report, ws.resolve_plan(None, env)))
    }

    /// The report the dialog shows.
    pub fn report(&self) -> &ReconcileReport {
        &self.report
    }

    /// The automatic panel: the plan, its probes and choices.
    pub fn auto(&self) -> &AutoPlan {
        &self.auto
    }

    /// The automatic panel, to probe, poll and choose.
    pub fn auto_mut(&mut self) -> &mut AutoPlan {
        &mut self.auto
    }

    /// True when `p` was kept live (or its orphan left out) this session.
    pub fn is_kept(&self, p: &Pair) -> bool {
        self.kept
            .iter()
            .any(|(n, c)| p.answers_to(n) && p.copy.file == *c)
    }

    /// The names decided without a write, which retire counts as decided.
    pub fn decided(&self) -> Vec<String> {
        self.kept.iter().map(|(n, _)| n.clone()).collect()
    }

    /// The pairs kept live this session, as (name, copy file).
    pub fn kept(&self) -> &[(String, PathBuf)] {
        &self.kept
    }

    /// Records the pairs kept live, after a [`PairRequest`]'s write.
    pub fn set_kept(&mut self, kept: Vec<(String, PathBuf)>) {
        self.kept = kept;
    }

    /// Conflicts kept live this session.
    pub fn kept_count(&self) -> usize {
        self.report
            .items
            .iter()
            .filter(|p| p.kind == PairKind::Conflict && self.is_kept(p))
            .count()
    }

    /// The report's summary, with `; N kept live` when any were.
    pub fn summary(&self) -> String {
        let mut summary = self.report.summary();
        let kept = self.kept_count();
        if kept > 0 {
            summary.push_str(&format!("; {kept} kept live"));
        }
        summary
    }

    /// Item indices in list order: undecided conflicts, identical pairs,
    /// then conflicts kept live.
    pub fn order(&self) -> Vec<usize> {
        let items = &self.report.items;
        let open = |i: &usize| items[*i].kind == PairKind::Conflict && !self.is_kept(&items[*i]);
        let all: Vec<usize> = (0..items.len()).collect();
        let mut out: Vec<usize> = all.iter().copied().filter(open).collect();
        out.extend(
            all.iter()
                .filter(|&&i| items[i].kind == PairKind::Identical),
        );
        out.extend(
            all.iter()
                .filter(|&&i| items[i].kind == PairKind::Conflict && self.is_kept(&items[i])),
        );
        out
    }

    /// The list's kind column for `p`: `conflict`, `conflict · labels
    /// only` when only metadata differs, `identical`, or `kept live`.
    pub fn kind_text(&self, p: &Pair) -> String {
        match p.kind {
            PairKind::Conflict if self.is_kept(p) => "kept live".to_string(),
            PairKind::Conflict if p.keys.iter().all(|k| is_meta_key(&k.key)) => {
                "conflict · labels only".to_string()
            }
            PairKind::Conflict => "conflict".to_string(),
            PairKind::Identical => "identical".to_string(),
            PairKind::Orphan => "orphan".to_string(),
        }
    }

    /// True when `p` is a conflict still to decide, which the list marks.
    pub fn is_open(&self, p: &Pair) -> bool {
        p.kind == PairKind::Conflict && !self.is_kept(p)
    }

    /// The selected pair.
    pub fn selected(&self) -> Option<&Pair> {
        self.selected.map(|i| &self.report.items[i])
    }

    /// The selected pair's index into the report's items.
    pub fn selected_index(&self) -> Option<usize> {
        self.selected
    }

    /// The lines of the selected pair highlighted as differing: (live,
    /// copy).
    pub fn marked_lines(&self) -> (Vec<String>, Vec<String>) {
        let Some(p) = self.selected() else {
            return (Vec::new(), Vec::new());
        };
        let marked = |text: &str| {
            text.lines()
                .filter(|l| differs(p, l))
                .map(str::to_string)
                .collect()
        };
        (
            p.live.as_ref().map(|l| marked(&l.text)).unwrap_or_default(),
            marked(&p.copy.text),
        )
    }

    /// The per-key chooser's picks for the selected pair.
    pub fn picks(&self) -> &[Pick] {
        &self.picks
    }

    /// Sets the pick of key `k` of the selected pair.
    pub fn set_pick(&mut self, k: usize, pick: Pick) {
        if let Some(p) = self.picks.get_mut(k) {
            *p = pick;
        }
    }

    /// True when the selected pair's copy file holds an identical copy,
    /// so Drop identical has work.
    pub fn file_has_identical(&self) -> bool {
        self.selected().is_some_and(|s| {
            self.report
                .items
                .iter()
                .any(|p| p.kind == PairKind::Identical && p.copy.file == s.copy.file)
        })
    }

    /// The Retire confirmation, when open.
    pub fn retire(&self) -> Option<&RetireView> {
        self.retire.as_ref()
    }

    /// The last refused decision's message.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Shows `message` as the refused decision's, or clears it.
    pub fn set_error(&mut self, message: Option<String>) {
        self.error = message;
    }

    /// Selects item `i` (or nothing), resetting the per-key picks to live.
    pub fn select(&mut self, i: Option<usize>) {
        self.selected = i;
        self.picks = vec![Pick::Live; self.selected().map_or(0, |p| p.keys.len())];
    }

    /// Selects the next pair in list order, wrapping.
    pub fn skip(&mut self) {
        let order = self.order();
        let at = self
            .selected
            .and_then(|s| order.iter().position(|&i| i == s))
            .map_or(0, |a| (a + 1) % order.len().max(1));
        self.select(order.get(at).copied());
        self.error = None;
    }

    /// Records the user's choice of side `side` for the 'need you' item
    /// `item` of the plan; a refusal becomes the dialog's error.
    pub fn choose(&mut self, item: usize, side: usize) {
        self.error = self.auto.decide(item, side).err().map(|e| e.to_string());
    }

    /// Opens the Retire confirmation for the selected pair's copy file.
    pub fn ask_retire(&mut self) {
        if let Some(p) = self.selected() {
            self.retire = Some(RetireView {
                file: p.copy.file.clone(),
                label: p.copy.label.clone(),
                refused: false,
                blockers: Vec::new(),
                orphans: Vec::new(),
            });
        }
    }

    /// Closes the Retire confirmation.
    pub fn cancel_retire(&mut self) {
        self.retire = None;
    }

    /// The write Retire asks for, while the confirmation is open.
    pub fn retire_op(&self) -> Option<Op> {
        self.retire.as_ref().map(|r| Op::Retire {
            file: r.file.clone(),
            decided: self.decided(),
        })
    }

    /// Marks the open Retire as refused, so it lists what blocks it.
    pub fn retire_refused(&mut self) {
        if let Some(r) = &mut self.retire {
            r.refused = true;
        }
    }

    /// The write `action` asks for on the selected pair (or an orphan of
    /// the Retire confirmation); `None` when it has nothing to act on.
    pub fn request(&self, action: PairAction) -> Option<PairRequest> {
        let reconcile = |decisions: Vec<PairDecision>, scope: Option<PathBuf>, keep| {
            let mut kept = self.kept.clone();
            kept.extend(keep);
            PairRequest {
                op: Op::Reconcile {
                    decisions,
                    scope,
                    kept: kept.clone(),
                },
                kept,
            }
        };
        match action {
            PairAction::KeepLive => {
                let p = self.selected()?;
                let key = vec![(p.name.clone(), p.copy.file.clone())];
                Some(reconcile(vec![decision(p, Decision::KeepLive)], None, key))
            }
            PairAction::TakeCopy => {
                let p = self.selected()?;
                Some(reconcile(
                    vec![decision(p, Decision::TakeCopy)],
                    None,
                    Vec::new(),
                ))
            }
            PairAction::ApplyKeys => {
                let p = self.selected()?;
                let picks: Vec<KeyPick> = p
                    .keys
                    .iter()
                    .zip(&self.picks)
                    .map(|(k, pick)| KeyPick {
                        key: k.key.clone(),
                        pick: *pick,
                    })
                    .collect();
                let keep = if self.picks.contains(&Pick::Live) {
                    vec![(p.name.clone(), p.copy.file.clone())]
                } else {
                    Vec::new()
                };
                Some(reconcile(
                    vec![decision(p, Decision::Keys(picks))],
                    None,
                    keep,
                ))
            }
            PairAction::DropIdentical => {
                let p = self.selected()?;
                let d: Vec<PairDecision> = self
                    .report
                    .items
                    .iter()
                    .filter(|q| q.kind == PairKind::Identical && q.copy.file == p.copy.file)
                    .map(|q| decision(q, Decision::DropIdentical))
                    .collect();
                Some(reconcile(d, None, Vec::new()))
            }
            PairAction::AddOrphan(i) | PairAction::LeaveOut(i) => {
                let r = self.retire.as_ref()?;
                let o = r.orphans.get(i)?;
                let scope = Some(r.file.clone());
                Some(if matches!(action, PairAction::AddOrphan(_)) {
                    reconcile(vec![decision(o, Decision::Add)], scope, Vec::new())
                } else {
                    let keep = vec![(o.name.clone(), o.copy.file.clone())];
                    reconcile(vec![decision(o, Decision::KeepLive)], scope, keep)
                })
            }
        }
    }

    /// The write Apply asks for: every resolved item of the plan; `None`
    /// while probing or when nothing is resolved.
    pub fn apply_op(&self) -> Option<Op> {
        if self.auto.probing() || self.auto.resolved().is_empty() {
            return None;
        }
        Some(Op::Resolve {
            plan: Box::new(self.auto.plan().clone()),
        })
    }

    /// The status after Apply wrote `plan`, as `rustorm reconcile --apply`
    /// prints it: `written` (each resolution and retired file), each host
    /// that needs you, then the count.
    pub fn applied_status(plan: &ResolvePlan, summary: &str, written: &str) -> String {
        let mut lines = vec![written.to_string()];
        lines.extend(
            plan.items
                .iter()
                .filter(|i| i.outcome == Outcome::NeedYou)
                .map(|i| i.line()),
        );
        lines.push(summary.to_string());
        lines
            .into_iter()
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Reads `ws` again after a write or a refusal: the list, the plan
    /// (keeping the probe results and choices of unchanged items) and an
    /// open Retire's blockers. False when no pair is left, so the dialog
    /// closes.
    pub fn rereport(&mut self, ws: &Workspace, env: &Env) -> bool {
        let report = ws.reconcile_report(None);
        if report.items.is_empty() {
            return false;
        }
        self.update(report);
        self.auto.replace(ws.resolve_plan(None, env));
        let Some(r) = &self.retire else {
            return true;
        };
        match (0..ws.files.len()).find(|&i| ws.abs(i) == r.file) {
            None => self.retire = None,
            Some(i) if r.refused => {
                let blockers = ws.retire_blockers(i, &self.decided());
                let orphans = orphans_in(ws, i, self);
                if let Some(r) = &mut self.retire {
                    r.blockers = blockers;
                    r.orphans = orphans;
                }
            }
            Some(_) => {}
        }
        true
    }

    fn key_of(&self, i: usize) -> (String, PathBuf) {
        let p = &self.report.items[i];
        (p.name.clone(), p.copy.file.clone())
    }

    /// Takes a fresh report, keeping the selection on the same pair when it
    /// is still undecided, else on the pair now at its place in the list.
    fn update(&mut self, report: ReconcileReport) {
        let before = self
            .selected
            .map(|i| (self.key_of(i), self.report.items[i].kind));
        let at = self
            .selected
            .and_then(|s| self.order().iter().position(|&i| i == s))
            .unwrap_or(0);
        self.report = report;
        let order = self.order();
        let same = before.as_ref().and_then(|((n, c), kind)| {
            order.iter().copied().find(|&i| {
                let p = &self.report.items[i];
                p.answers_to(n) && p.copy.file == *c && p.kind == *kind && !self.is_kept(p)
            })
        });
        match same {
            Some(i) if self.report.items[i].keys.len() == self.picks.len() => {
                self.selected = Some(i);
            }
            Some(i) => self.select(Some(i)),
            None => self.select(order.get(at.min(order.len().saturating_sub(1))).copied()),
        }
    }
}

/// True when `line` of one of `p`'s blocks sets a key whose values differ.
pub fn differs(p: &Pair, line: &str) -> bool {
    let t = line.trim();
    let key = if t.starts_with('#') {
        parse_meta_line(t).map(|(k, _)| k.name().to_string())
    } else {
        t.split(|c: char| c.is_whitespace() || c == '=')
            .next()
            .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("host"))
            .map(canonical_key)
    };
    key.is_some_and(|k| p.keys.iter().any(|d| d.key.eq_ignore_ascii_case(&k)))
}

fn decision(p: &Pair, decision: Decision) -> PairDecision {
    PairDecision {
        name: p.name.clone(),
        copy: p.copy.file.clone(),
        live_text: p.live.as_ref().map(|l| l.text.clone()),
        copy_text: p.copy.text.clone(),
        decision,
    }
}

/// The undecided orphans of file `i`.
fn orphans_in(ws: &Workspace, i: usize, view: &ConflictsView) -> Vec<Pair> {
    ws.reconcile_report(Some(&[i]))
        .items
        .into_iter()
        .filter(|p| p.kind == PairKind::Orphan && !view.is_kept(p))
        .collect()
}
