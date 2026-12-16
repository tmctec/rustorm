//! The Conflicts dialog: every host defined in two workspace files. The
//! automatic panel on top shows the core's resolution plan (D39–D41): how
//! many hosts resolve automatically, the reason for each, one Apply for
//! all of them, and the hosts that need you, each with a choice of side.
//! Below it, each pair of the reconcile report, live and copy, can be
//! decided by hand (docs/cli.md, reconcile).

use std::sync::Arc;

use crate::conflicts::PairAction;
use rustorm_core::{Pick, DEFAULT_JOBS, DEFAULT_TIMEOUT};

pub use crate::conflicts::{ConflictsView, RetireView};

use super::App;

/// What a click in the dialog asks for, applied after drawing.
pub enum Action {
    /// Probe with ssh was checked, unchecked or stopped.
    AutomaticProbe(bool),
    Probe,
    Choose(usize, usize),
    ApplyAuto,
    Select(usize),
    Pick(usize, Pick),
    KeepLive,
    TakeCopy,
    ApplyKeys,
    Skip,
    DropIdentical,
    AskRetire,
    CancelRetire,
    Retire,
    AddOrphan(usize),
    LeaveOut(usize),
    Close,
}

impl App {
    /// Pairs in the reconcile report: the count the sidebar's Conflicts…
    /// button shows.
    pub fn conflict_count(&self) -> usize {
        self.conflict_total
    }

    /// The open Conflicts dialog.
    pub fn conflicts(&self) -> Option<&ConflictsView> {
        self.conflicts.as_ref()
    }

    /// Opens the Conflicts dialog, as the sidebar button does: not while
    /// the editor holds unsaved text, nor when no host is duplicated.
    pub fn open_conflicts(&mut self) {
        if self.editor_dirty() {
            return;
        }
        if let Some(view) = ConflictsView::open(&self.ws, &self.env) {
            self.conflicts = Some(view);
            if self.automatic_probes {
                self.conflicts_probe();
            }
        }
    }

    /// Starts the login probes of the automatic plan on a background
    /// thread, as Probe does: each side of every host whose values
    /// contradict, through the injected prober or ssh (D40). False when
    /// nothing needs a probe or probes are running.
    pub fn conflicts_probe(&mut self) -> bool {
        let prober = self.login_prober();
        let wake = self.wake.clone();
        let Some(view) = &mut self.conflicts else {
            return false;
        };
        view.set_error(None);
        view.auto_mut()
            .probe(prober, DEFAULT_TIMEOUT, DEFAULT_JOBS, move || {
                if let Some(wake) = &wake {
                    wake();
                }
            })
    }

    /// Records the probe results that landed. True when any did.
    pub fn conflicts_poll(&mut self) -> bool {
        self.conflicts.as_mut().is_some_and(|v| v.auto_mut().poll())
    }

    /// Chooses side `side` of the 'need you' item `item`, as its Use
    /// button does. Nothing is written until Apply.
    pub fn conflicts_choose(&mut self, item: usize, side: usize) {
        self.conflict_action(Action::Choose(item, side));
    }

    /// Writes every resolved item of the automatic plan, as Apply does.
    /// Refused while probing or while the editor holds unsaved text. True
    /// when the files were written.
    pub fn conflicts_apply_auto(&mut self) -> bool {
        self.apply_auto()
    }

    /// Closes the Conflicts dialog, as Close and Esc do: running probes are
    /// abandoned and nothing is written.
    pub fn close_conflicts(&mut self) {
        self.conflicts = None;
    }

    /// The prober the automatic plans log in with: the injected one, else
    /// ssh (`$RUSTORM_SSH`).
    pub(super) fn login_prober(&self) -> Arc<dyn rustorm_core::Prober> {
        match &self.prober {
            Some(p) => Arc::clone(p),
            None => Arc::new(rustorm_core::SshProber::from_env()),
        }
    }

    /// Re-reports after a write or a refusal: the sidebar count, the
    /// dialog's list and an open Retire's blockers. The dialog closes when
    /// no pair remains.
    pub(super) fn rereport(&mut self) {
        let report = self.ws.reconcile_report(None);
        self.conflict_total = report.items.len();
        self.conflict_summary = report.summary();
        if let Some(view) = &mut self.conflicts {
            if !view.rereport(&self.ws, &self.env) {
                self.conflicts = None;
            }
        }
    }

    /// Runs the reconcile write `action` asks for; its pairs kept live
    /// join the session's once it succeeds. A refusal (a pair changed
    /// since the report) re-reports.
    fn decide(&mut self, action: PairAction) -> bool {
        let Some(request) = self.conflicts.as_ref().and_then(|v| v.request(action)) else {
            return false;
        };
        let ok = self.run(request.op);
        if let Some(view) = &mut self.conflicts {
            if ok {
                view.set_kept(request.kept);
                view.set_error(None);
            }
        }
        self.rereport();
        ok
    }

    /// Runs `action`, as its control does.
    pub fn conflict_action(&mut self, action: Action) {
        let Some(view) = &mut self.conflicts else {
            return;
        };
        match action {
            Action::Probe => {
                self.conflicts_probe();
            }
            Action::AutomaticProbe(enabled) => self.set_automatic_probes(enabled),
            Action::Choose(item, side) => view.choose(item, side),
            Action::ApplyAuto => {
                self.apply_auto();
            }
            Action::Select(i) => {
                view.select(Some(i));
                view.set_error(None);
            }
            Action::Pick(k, pick) => view.set_pick(k, pick),
            Action::Skip => view.skip(),
            Action::KeepLive => {
                self.decide(PairAction::KeepLive);
            }
            Action::TakeCopy => {
                self.decide(PairAction::TakeCopy);
            }
            Action::ApplyKeys => {
                self.decide(PairAction::ApplyKeys);
            }
            Action::DropIdentical => {
                self.decide(PairAction::DropIdentical);
            }
            Action::AskRetire => view.ask_retire(),
            Action::CancelRetire => view.cancel_retire(),
            Action::Retire => {
                let Some(op) = view.retire_op() else {
                    return;
                };
                if !self.run(op) {
                    if let Some(v) = &mut self.conflicts {
                        v.retire_refused();
                    }
                }
                self.rereport();
            }
            Action::AddOrphan(i) => {
                self.decide(PairAction::AddOrphan(i));
            }
            Action::LeaveOut(i) => {
                self.decide(PairAction::LeaveOut(i));
            }
            Action::Close => self.conflicts = None,
        }
    }

    /// Writes every resolved item of the plan the dialog shows, then
    /// retires each backup-named file left with no host. The status reads
    /// as `rustorm reconcile --apply` prints: each resolution, each retired
    /// file, each host that needs you, then the count.
    fn apply_auto(&mut self) -> bool {
        let blocked = self.editor_dirty();
        let Some(view) = &self.conflicts else {
            return false;
        };
        let Some(op) = view.apply_op().filter(|_| !blocked) else {
            return false;
        };
        let plan = view.auto().plan().clone();
        let summary = view.auto().summary();
        if !self.run(op) {
            self.rereport();
            return false;
        }
        self.status = ConflictsView::applied_status(&plan, &summary, &self.status);
        if let Some(view) = &mut self.conflicts {
            view.set_error(None);
        }
        true
    }
}
