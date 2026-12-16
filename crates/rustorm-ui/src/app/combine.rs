//! The Combine dialog: merge two or more config files into one. Each
//! conflict resolves automatically where the core's plan decides it
//! (D39–D41), with its reason; the conflicts that need you are shown side
//! by side, line against line, and decided chunk by chunk or whole with
//! Keep or Replace before anything is written. Each file can send its
//! hosts into a section (docs/cli.md, combine).

use crate::combine::status_lines;
use crate::diff::Take;
use rustorm_core::{HostDecision, DEFAULT_JOBS, DEFAULT_TIMEOUT};

pub use crate::combine::{CombineFile, CombineView};

use super::App;

/// What a click in the dialog asks for, applied after drawing.
pub enum Action {
    /// Probe with ssh was checked, unchecked or stopped.
    AutomaticProbe(bool),
    Base(usize),
    Choose(usize, bool),
    AddPath,
    Output(bool),
    Retire(bool),
    Decide(String, HostDecision),
    /// Take one side of one chunk of a conflict.
    Take(String, usize, Take),
    /// The Section field of file `i` changed.
    Section(usize, String),
    Probe,
    Write,
    Close,
    /// A text field changed; recompute the preview.
    Edited,
}

impl App {
    /// The open Combine dialog.
    pub fn combine(&self) -> Option<&CombineView> {
        self.combine.as_ref()
    }

    /// Opens the Combine dialog, as the sidebar button does: not while the
    /// editor holds unsaved text. The root is the base; no other file is
    /// chosen yet.
    pub fn open_combine(&mut self) {
        if self.editor_dirty() {
            return;
        }
        let home = self.home();
        self.combine = Some(CombineView::open(
            &self.ws,
            &self.load_indices(),
            home.as_deref(),
        ));
    }

    /// Makes file `i` of the dialog the base.
    pub fn combine_set_base(&mut self, i: usize) {
        self.combine_action(Action::Base(i));
    }

    /// Checks or unchecks file `i` of the dialog as an input.
    pub fn combine_choose(&mut self, i: usize, chosen: bool) {
        self.combine_action(Action::Choose(i, chosen));
    }

    /// Adds `path` (`~/` expands) as a chosen input, as Add a file does.
    pub fn combine_add_path(&mut self, path: &str) {
        if let Some(v) = &mut self.combine {
            *v.path_entry_mut() = path.to_string();
        }
        self.combine_action(Action::AddPath);
    }

    /// Sends the result to `path` (`~/` expands), or to the base when
    /// `None`.
    pub fn combine_set_output(&mut self, path: Option<&str>) {
        if let Some(v) = &mut self.combine {
            *v.output_mut() = path.unwrap_or_default().to_string();
        }
        self.combine_action(Action::Output(path.is_some()));
    }

    /// Checks or unchecks Retire merged files.
    pub fn combine_set_retire(&mut self, retire: bool) {
        self.combine_action(Action::Retire(retire));
    }

    /// Decides the conflict `name`, as its Keep or Replace button does.
    pub fn combine_decide(&mut self, name: &str, decision: HostDecision) {
        self.combine_action(Action::Decide(name.to_string(), decision));
    }

    /// Takes one side of chunk `chunk` of the conflict `name`, as the
    /// chunk's ◀, + and ▶ buttons do.
    pub fn combine_take(&mut self, name: &str, chunk: usize, take: Take) {
        self.combine_action(Action::Take(name.to_string(), chunk, take));
    }

    /// Sets the section every host of file `i` joins; empty keeps the
    /// file's own sections.
    pub fn combine_set_section(&mut self, i: usize, section: &str) {
        self.combine_action(Action::Section(i, section.to_string()));
    }

    /// Starts the login probes of the automatic plan on a background
    /// thread, as Probe does (D40). False when nothing needs a probe or
    /// probes are running.
    pub fn combine_probe(&mut self) -> bool {
        let prober = self.login_prober();
        let wake = self.wake.clone();
        let Some(auto) = self.combine.as_mut().and_then(CombineView::auto_mut) else {
            return false;
        };
        auto.probe(prober, DEFAULT_TIMEOUT, DEFAULT_JOBS, move || {
            if let Some(wake) = &wake {
                wake();
            }
        })
    }

    /// Records the probe results that landed; once the run ends the
    /// preview is computed again from the probed plan. True when any
    /// landed.
    pub fn combine_poll(&mut self) -> bool {
        let home = self.home();
        let landed = self
            .combine
            .as_mut()
            .is_some_and(|v| v.poll(home.as_deref()));
        if landed && self.automatic_probes {
            self.combine_probe();
        }
        landed
    }

    /// Writes the merge, as Write does. Refused while a conflict is
    /// undecided, while the editor holds unsaved text, and when an input
    /// changed since the preview, which is then recomputed. True when
    /// the file was written.
    pub fn combine_write(&mut self) -> bool {
        self.combine_action(Action::Write);
        self.combine.is_none()
    }

    /// Closes the dialog, as Cancel and Esc do; nothing is written.
    pub fn close_combine(&mut self) {
        self.combine = None;
    }

    /// Runs `action`, as its control does.
    pub fn combine_action(&mut self, action: Action) {
        let home = self.home();
        let home = home.as_deref();
        let Some(view) = &mut self.combine else {
            return;
        };
        match action {
            Action::Base(i) => view.set_base(i, home),
            Action::Choose(i, chosen) => view.choose(i, chosen, home),
            Action::AddPath => view.add_path(home),
            Action::Output(other) => view.set_output_other(other, home),
            Action::Retire(retire) => view.set_retire(retire, home),
            Action::Decide(name, decision) => view.decide(&name, decision, home),
            Action::Take(name, chunk, take) => view.take(&name, chunk, take, home),
            Action::Section(i, section) => view.set_section(i, &section, home),
            Action::Edited => view.recompute(home),
            Action::Probe => {
                self.combine_probe();
            }
            Action::AutomaticProbe(enabled) => self.set_automatic_probes(enabled),
            Action::Write => {
                self.write_combine();
            }
            Action::Close => self.combine = None,
        }
        if self.automatic_probes {
            self.combine_probe();
        }
    }

    /// Commits the dialog's merge through the core, as `rustorm combine`
    /// does, then reloads the workspace.
    fn write_combine(&mut self) {
        let blocked = self.editor_dirty();
        let home = self.home();
        let home = home.as_deref();
        let Some(view) = &mut self.combine else {
            return;
        };
        if blocked {
            return;
        }
        let existed = view.output_path(home).exists();
        match view.commit(self.write, home) {
            None => {}
            Some(Ok(outcome)) => {
                let lines = status_lines(&outcome);
                self.combine = None;
                if existed && !self.write.no_backup {
                    let backup = rustorm_core::backup_path(&outcome.output);
                    if backup.exists() {
                        self.last_backup = Some(backup);
                    }
                }
                self.reload_after_external_write();
                self.status = lines.join(" ");
            }
            Some(Err(e)) => self.status = format!("error: {e}"),
        }
    }
}
