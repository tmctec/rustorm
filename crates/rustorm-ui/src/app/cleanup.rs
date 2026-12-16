//! The Cleanup dialog: every duplicate host in the workspace, probed on a
//! background thread, applied through the reconcile engine (docs/cli.md,
//! cleanup). Same-name sets carry the automatic resolution (D39–D41): the
//! dialog counts what resolves automatically and what needs you, Apply all
//! writes every automatic resolution, and with Log in with ssh the
//! contradicting sets are decided by login (D40).

use std::sync::Arc;

use rustorm_core::{Prober, SshProber, TcpProber};

pub use crate::cleanup::{recommendation_text, CleanupView};

use super::App;
use crate::ops::Op;

/// What a click in the dialog asks for, applied after drawing.
pub enum Action {
    /// Probe with ssh was checked, unchecked or stopped.
    AutomaticProbe(bool),
    Select(usize),
    Auth(bool),
    Probe,
    /// Take side `.1` of the automatic plan's item `.0`.
    Choose(usize, usize),
    Apply,
    ApplyAll,
    Fold,
    Close,
}

impl App {
    /// Findings in the cleanup report: the count the sidebar's Cleanup…
    /// button shows.
    pub fn cleanup_count(&self) -> usize {
        self.cleanup_total
    }

    /// The open Cleanup dialog.
    pub fn cleanup(&self) -> Option<&CleanupView> {
        self.cleanup.as_ref()
    }

    /// Uses `prober` for every Cleanup probe, with or without Log in with
    /// ssh, in place of the TCP connect and the ssh login. Tests and the
    /// parity crate inject a deterministic one.
    pub fn set_prober(&mut self, prober: Arc<dyn Prober>) {
        self.prober = Some(prober);
    }

    /// [`App::set_prober`] as a builder.
    pub fn with_prober(mut self, prober: Arc<dyn Prober>) -> App {
        self.set_prober(prober);
        self
    }

    /// Opens the Cleanup dialog, as the sidebar button does: not while the
    /// editor holds unsaved text. With no duplicates it reads `no
    /// duplicates in N hosts.` and every action is disabled.
    pub fn open_cleanup(&mut self) {
        if self.editor_dirty() {
            return;
        }
        let report = self.ws.cleanup_report(None, &self.env);
        self.cleanup = Some(CleanupView::new(report));
        if self.automatic_probes {
            self.cleanup_probe_login();
        }
    }

    pub(super) fn cleanup_probe_login(&mut self) -> bool {
        let prober = self.login_prober();
        let wake = self.wake.clone();
        self.cleanup.as_mut().is_some_and(|view| {
            view.probe_login(prober, move || {
                if let Some(wake) = &wake {
                    wake();
                }
            })
        })
    }

    /// Selects finding `i` of the dialog.
    pub fn cleanup_select(&mut self, i: usize) {
        self.cleanup_action(Action::Select(i));
    }

    /// Checks or unchecks Log in with ssh (`--auth`).
    pub fn cleanup_set_auth(&mut self, auth: bool) {
        self.cleanup_action(Action::Auth(auth));
    }

    /// Starts probing every definition on a background thread, as Probe
    /// does. Results land as they finish; [`App::cleanup_poll`] or the
    /// next frame records them.
    pub fn cleanup_probe(&mut self) {
        self.cleanup_action(Action::Probe);
    }

    /// Records the probe results that landed. True when any did.
    pub fn cleanup_poll(&mut self) -> bool {
        self.cleanup.as_mut().is_some_and(CleanupView::poll)
    }

    /// Applies the selected finding's recommendation, as Apply does.
    pub fn cleanup_apply(&mut self) -> bool {
        self.cleanup_action(Action::Apply)
    }

    /// Applies every recommendation except folds, as Apply all does.
    pub fn cleanup_apply_all(&mut self) -> bool {
        self.cleanup_action(Action::ApplyAll)
    }

    /// Folds the selected same-target finding, as Fold does.
    pub fn cleanup_fold(&mut self) -> bool {
        self.cleanup_action(Action::Fold)
    }

    /// Closes the dialog, as Close and Esc do: running probes are
    /// abandoned and nothing is written.
    pub fn close_cleanup(&mut self) {
        self.cleanup = None;
    }

    fn prober_for(&self, auth: bool) -> Arc<dyn Prober> {
        match &self.prober {
            Some(p) => Arc::clone(p),
            None if auth => Arc::new(SshProber::from_env()),
            None => Arc::new(TcpProber),
        }
    }

    /// Runs one cleanup write through [`App::run`] and re-reports.
    fn cleanup_write(&mut self, op: Op) -> bool {
        let ok = self.run(op);
        let message = ok.then(|| self.status.clone());
        if let Some(view) = &mut self.cleanup {
            view.wrote(message, &self.ws, &self.env);
        }
        ok
    }

    /// Runs `action`, as its control does.
    pub fn cleanup_action(&mut self, action: Action) -> bool {
        let blocked = self.editor_dirty();
        let prober = self.prober_for(self.cleanup.as_ref().is_some_and(CleanupView::auth));
        let login = self.prober_for(true);
        let wake = self.wake.clone();
        let Some(view) = &mut self.cleanup else {
            return false;
        };
        let op = match action {
            Action::Select(i) => {
                view.select(i);
                return false;
            }
            Action::Auth(auth) => {
                view.set_auth(auth);
                return false;
            }
            Action::Probe => {
                return view.probe(prober, login, move || {
                    if let Some(wake) = &wake {
                        wake();
                    }
                });
            }
            Action::AutomaticProbe(enabled) => {
                self.set_automatic_probes(enabled);
                return false;
            }
            Action::Choose(item, side) => {
                view.choose(item, side);
                return false;
            }
            Action::Close => {
                self.cleanup = None;
                return false;
            }
            Action::Apply => view.apply_op(),
            Action::ApplyAll => view.apply_all_op(),
            Action::Fold => view.fold_op(),
        };
        match op {
            Some(op) if !blocked => self.cleanup_write(op),
            _ => false,
        }
    }
}
