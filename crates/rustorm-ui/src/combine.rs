//! The Combine dialog's state: the files, the base, the output, the
//! automatic plan of `--on-conflict auto` (D39–D41) with its logins, the
//! decisions for the conflicts that need you, chunk by chunk or whole,
//! the section each file's hosts join, and the preview, recomputed on
//! every change (docs/cli.md, combine).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rustorm_core::{
    display_path, CombineOutcome, CombinePreview, CombineRequest, Error, HostDecision,
    HostDecisions, OnConflict, Workspace, WriteOptions,
};

use crate::auto::AutoPlan;
use crate::diff::{BlockDiff, Take};

/// One file the dialog can combine: a loaded workspace file or a typed
/// path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CombineFile {
    /// The path the core reads, absolute for a loaded file.
    pub path: PathBuf,
    /// The path as the dialog shows it (`~/...`).
    pub label: String,
    /// True when the file is merged into the base.
    pub chosen: bool,
    /// True for a path typed into the dialog rather than a loaded file.
    pub typed: bool,
    /// The section every host of this file joins; empty keeps the
    /// file's own sections.
    pub section: String,
}

/// The open Combine dialog.
#[derive(Debug)]
pub struct CombineView {
    files: Vec<CombineFile>,
    base: usize,
    /// The Add a file field.
    path_entry: String,
    /// True when the result goes to `output` instead of the base.
    output_other: bool,
    /// The Another file field.
    output: String,
    retire: bool,
    decisions: HostDecisions,
    /// The chunk choices of each conflict merged chunk by chunk.
    takes: BTreeMap<String, Vec<Take>>,
    /// The merged block of each conflict whose chunk choices mix sides.
    merged: BTreeMap<String, String>,
    /// The automatic plan of the chosen inputs; `None` until two are
    /// chosen.
    auto: Option<AutoPlan>,
    preview: Option<CombinePreview>,
    /// Why there is no preview, or why the last write was refused.
    error: Option<String>,
}

impl CombineView {
    /// Every file the dialog offers, loaded files first in load order, then
    /// typed paths.
    pub fn files(&self) -> &[CombineFile] {
        &self.files
    }

    /// The index into [`CombineView::files`] of the base.
    pub fn base(&self) -> usize {
        self.base
    }

    /// The current preview; `None` until two files are chosen or while
    /// the inputs cannot be read.
    pub fn preview(&self) -> Option<&CombinePreview> {
        self.preview.as_ref()
    }

    /// The automatic plan of the chosen inputs, with its probes.
    pub fn auto(&self) -> Option<&AutoPlan> {
        self.auto.as_ref()
    }

    /// `1 resolved automatically, 2 need you.`: the preview's conflicts
    /// the plan resolved, and those still undecided.
    pub fn auto_summary(&self) -> Option<String> {
        let p = self.preview.as_ref()?;
        Some(format!(
            "{} resolved automatically, {} need you.",
            p.report.resolved.len(),
            p.undecided().len()
        ))
    }

    /// The decision for the conflict `name`.
    pub fn decision(&self, name: &str) -> Option<HostDecision> {
        self.decisions.get(name).copied()
    }

    /// True when Retire merged files is checked.
    pub fn retire(&self) -> bool {
        self.retire
    }

    /// Why there is no preview, or the last refused write's message.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// True when every conflict is decided and the output is named, so
    /// Write is enabled.
    pub fn ready(&self) -> bool {
        self.preview.as_ref().is_some_and(CombinePreview::is_ready)
            && (!self.output_other || !self.output.trim().is_empty())
            && !self.auto.as_ref().is_some_and(AutoPlan::probing)
    }

    /// The inputs in merge order: the base, then each other chosen file in
    /// list order.
    pub fn inputs(&self) -> Vec<PathBuf> {
        let mut out = vec![self.files[self.base].path.clone()];
        out.extend(
            self.files
                .iter()
                .enumerate()
                .filter(|(i, f)| *i != self.base && f.chosen)
                .map(|(_, f)| f.path.clone()),
        );
        out
    }

    /// The chosen files in merge order, as [`CombineView::inputs`], with
    /// their sections.
    fn sections(&self) -> BTreeMap<PathBuf, String> {
        let base = std::iter::once(&self.files[self.base]);
        let others = self
            .files
            .iter()
            .enumerate()
            .filter(|(i, f)| *i != self.base && f.chosen)
            .map(|(_, f)| f);
        base.chain(others)
            .filter(|f| !f.section.trim().is_empty())
            .map(|f| (f.path.clone(), f.section.trim().to_string()))
            .collect()
    }

    fn request(
        &self,
        decisions: HostDecisions,
        merged: BTreeMap<String, String>,
        home: Option<&Path>,
    ) -> CombineRequest {
        let output = self
            .output_other
            .then(|| expand(self.output.trim(), home))
            .filter(|p| !p.as_os_str().is_empty());
        CombineRequest {
            inputs: self.inputs(),
            output,
            policy: OnConflict::Auto,
            decisions,
            retire: self.retire,
            sections: self.sections(),
            merged,
        }
    }

    /// Reads the inputs again and renders the merge with the decisions
    /// that still name a conflict.
    pub fn recompute(&mut self, home: Option<&Path>) {
        self.preview = None;
        if self.inputs().len() < 2 {
            self.error = None;
            self.auto = None;
            return;
        }
        match self
            .request(HostDecisions::new(), BTreeMap::new(), home)
            .resolve(home)
        {
            Ok(fresh) => match &mut self.auto {
                Some(a) => a.replace(fresh),
                None => self.auto = Some(AutoPlan::new(fresh)),
            },
            Err(e) => {
                self.error = Some(e.to_string());
                self.auto = None;
                return;
            }
        }
        let plan = self.auto.as_ref().map(AutoPlan::plan);
        let plain = match self
            .request(HostDecisions::new(), BTreeMap::new(), home)
            .preview_with(home, plan)
        {
            Ok(p) => p,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        let named = |name: &String| plain.conflicts.iter().any(|c| c.name == *name);
        self.decisions.retain(|name, _| named(name));
        self.merged.retain(|name, _| named(name));
        self.takes.retain(|name, _| named(name));
        if self.decisions.is_empty() && self.merged.is_empty() {
            self.preview = Some(plain);
            self.error = None;
            return;
        }
        match self
            .request(self.decisions.clone(), self.merged.clone(), home)
            .preview_with(home, plan)
        {
            Ok(p) => {
                self.preview = Some(p);
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// The output as the preview's summary names it.
    pub fn output_path(&self, home: Option<&Path>) -> PathBuf {
        if self.output_other && !self.output.trim().is_empty() {
            expand(self.output.trim(), home)
        } else {
            self.files[self.base].path.clone()
        }
    }
}

/// `~/x` against `home`, on Windows `~\x` too and with `\` throughout;
/// anything else as typed.
pub fn expand(text: &str, home: Option<&Path>) -> PathBuf {
    let rest = text
        .strip_prefix("~/")
        .or_else(|| cfg!(windows).then(|| text.strip_prefix("~\\")).flatten());
    match (rest, home) {
        (Some(rest), Some(h)) => h.join(rest).components().collect(),
        _ => PathBuf::from(text),
    }
}

/// `path` with the home directory shown as `~`.
pub fn tilde(path: &Path, home: Option<&Path>) -> String {
    display_path(path, home)
}

impl CombineView {
    /// The dialog over `files` (loaded files first, in load order), the
    /// first one the base and no other chosen.
    pub fn new(files: Vec<CombineFile>) -> CombineView {
        CombineView {
            files,
            base: 0,
            path_entry: String::new(),
            output_other: false,
            output: String::new(),
            retire: false,
            decisions: HostDecisions::new(),
            takes: BTreeMap::new(),
            merged: BTreeMap::new(),
            auto: None,
            preview: None,
            error: None,
        }
    }

    /// The dialog over the loaded files of `ws`, in `load` order, labelled
    /// against `home`.
    pub fn open(ws: &Workspace, load: &[usize], home: Option<&Path>) -> CombineView {
        CombineView::new(
            load.iter()
                .map(|&i| CombineFile {
                    path: ws.abs(i),
                    label: tilde(&ws.abs(i), home),
                    chosen: false,
                    typed: false,
                    section: String::new(),
                })
                .collect(),
        )
    }

    /// The automatic plan, to probe and poll.
    pub fn auto_mut(&mut self) -> Option<&mut AutoPlan> {
        self.auto.as_mut()
    }

    /// The Add a file field.
    pub fn path_entry(&self) -> &str {
        &self.path_entry
    }

    /// The Add a file field, to edit.
    pub fn path_entry_mut(&mut self) -> &mut String {
        &mut self.path_entry
    }

    /// True when the result goes to the Another file path.
    pub fn output_other(&self) -> bool {
        self.output_other
    }

    /// The output path typed beside Another file.
    pub fn output(&self) -> &str {
        &self.output
    }

    /// The Another file field, to edit; [`CombineView::recompute`] after.
    pub fn output_mut(&mut self) -> &mut String {
        &mut self.output
    }

    /// The decisions made, by host.
    pub fn decisions(&self) -> &HostDecisions {
        &self.decisions
    }

    /// Shows `message` as the dialog's error, or clears it.
    pub fn set_error(&mut self, message: Option<String>) {
        self.error = message;
    }

    /// Makes file `i` the base.
    pub fn set_base(&mut self, i: usize, home: Option<&Path>) {
        if i < self.files.len() {
            self.base = i;
            self.recompute(home);
        }
    }

    /// Checks or unchecks file `i` as an input.
    pub fn choose(&mut self, i: usize, chosen: bool, home: Option<&Path>) {
        if i < self.files.len() {
            self.files[i].chosen = chosen;
            self.recompute(home);
        }
    }

    /// Adds the Add a file field's path (`~/` expands) as a chosen input,
    /// or chooses the listed file it names; a path that is not a file is
    /// refused with `<path>: no such file.`
    pub fn add_path(&mut self, home: Option<&Path>) {
        let text = self.path_entry.trim().to_string();
        if text.is_empty() {
            return;
        }
        let path = expand(&text, home);
        if !path.is_file() {
            self.error = Some(format!("{text}: no such file."));
            return;
        }
        let abs = rustorm_core::absolute_path(&path);
        match self
            .files
            .iter()
            .position(|f| rustorm_core::absolute_path(&f.path) == abs)
        {
            Some(i) => self.files[i].chosen = true,
            None => self.files.push(CombineFile {
                label: tilde(&path, home),
                path,
                chosen: true,
                typed: true,
                section: String::new(),
            }),
        }
        self.path_entry.clear();
        self.recompute(home);
    }

    /// Sends the result to the Another file path (`true`) or the base.
    pub fn set_output_other(&mut self, other: bool, home: Option<&Path>) {
        self.output_other = other;
        self.recompute(home);
    }

    /// Checks or unchecks Retire merged files.
    pub fn set_retire(&mut self, retire: bool, home: Option<&Path>) {
        self.retire = retire;
        self.recompute(home);
    }

    /// Decides the conflict `name` whole: every chunk from one side.
    pub fn decide(&mut self, name: &str, decision: HostDecision, home: Option<&Path>) {
        self.merged.remove(name);
        self.takes.remove(name);
        self.decisions.insert(name.to_string(), decision);
        self.recompute(home);
    }

    /// The side-by-side diff of the conflict `name`: its earlier block
    /// against its later block.
    pub fn diff(&self, name: &str) -> Option<BlockDiff> {
        let c = self
            .preview
            .as_ref()?
            .conflicts
            .iter()
            .find(|c| c.name == name)?;
        Some(BlockDiff::new(&c.first_text, &c.second_text))
    }

    /// The side each chunk of the conflict `name` takes: all `Earlier`
    /// under Keep, all `Later` under Replace, the chunk choices of a
    /// merged block; `None` while undecided.
    pub fn takes(&self, name: &str) -> Option<Vec<Take>> {
        if let Some(t) = self.takes.get(name) {
            return Some(t.clone());
        }
        let chunks = self.diff(name)?.chunks;
        let side = match self.decisions.get(name)? {
            HostDecision::Keep => Take::Earlier,
            HostDecision::Replace => Take::Later,
        };
        Some(vec![side; chunks])
    }

    /// Takes `take` for chunk `chunk` of the conflict `name`; the other
    /// chunks keep their side (`Earlier` while undecided). All `Earlier`
    /// is Keep, all `Later` is Replace; a mix writes the merged block.
    pub fn take(&mut self, name: &str, chunk: usize, take: Take, home: Option<&Path>) {
        let Some(diff) = self.diff(name) else {
            return;
        };
        if chunk >= diff.chunks {
            return;
        }
        let mut takes = self
            .takes(name)
            .unwrap_or_else(|| vec![Take::Earlier; diff.chunks]);
        takes[chunk] = take;
        self.decisions.remove(name);
        self.merged.remove(name);
        self.takes.remove(name);
        if takes.iter().all(|t| *t == Take::Earlier) {
            self.decisions.insert(name.to_string(), HostDecision::Keep);
        } else if takes.iter().all(|t| *t == Take::Later) {
            self.decisions
                .insert(name.to_string(), HostDecision::Replace);
        } else {
            self.merged.insert(name.to_string(), diff.compose(&takes));
            self.takes.insert(name.to_string(), takes);
        }
        self.recompute(home);
    }

    /// The Section field of file `i`, to edit; [`CombineView::recompute`]
    /// after.
    pub fn section_mut(&mut self, i: usize) -> Option<&mut String> {
        self.files.get_mut(i).map(|f| &mut f.section)
    }

    /// Sets the section every host of file `i` joins; empty keeps the
    /// file's own sections.
    pub fn set_section(&mut self, i: usize, name: &str, home: Option<&Path>) {
        if let Some(f) = self.files.get_mut(i) {
            f.section = name.to_string();
            self.recompute(home);
        }
    }

    /// True while the automatic plan's logins run.
    pub fn probing(&self) -> bool {
        self.auto.as_ref().is_some_and(AutoPlan::probing)
    }

    /// Records the login results that landed; once the run ends the
    /// preview is computed again from the probed plan. True when any
    /// landed.
    pub fn poll(&mut self, home: Option<&Path>) -> bool {
        let Some(auto) = &mut self.auto else {
            return false;
        };
        let landed = auto.poll();
        if landed && !auto.probing() {
            self.recompute(home);
        }
        landed
    }

    /// Why Write is disabled, in the dialog's words; `None` when ready.
    pub fn write_hint(&self) -> Option<&'static str> {
        if self.ready() {
            return None;
        }
        Some(if self.probing() {
            "Wait for the probes, or cancel"
        } else if self.preview.is_none() {
            "Choose at least two files"
        } else if !self.preview.as_ref().is_some_and(CombinePreview::is_ready) {
            "Decide every conflict first"
        } else {
            "Name the output file first"
        })
    }

    /// Writes the merge through the core, as `rustorm combine` does: the
    /// inputs read again and checked against the preview, the automatic
    /// plan's resolutions and the decisions applied, the output backed up.
    /// Refused unless [`CombineView::ready`]. On a stale input the preview
    /// is computed again; every refusal becomes the dialog's error.
    pub fn commit(
        &mut self,
        options: WriteOptions,
        home: Option<&Path>,
    ) -> Option<rustorm_core::Result<CombineOutcome>> {
        if !self.ready() {
            return None;
        }
        let preview = self.preview.as_ref()?;
        let request = self.request(self.decisions.clone(), self.merged.clone(), home);
        let plan = self.auto.as_ref().map(AutoPlan::plan);
        let result = request.commit_with(Some(&preview.fingerprints), options, home, plan);
        if let Err(e) = &result {
            if matches!(e, Error::CombineStale(_)) {
                self.recompute(home);
            }
            self.error = Some(e.to_string());
        }
        Some(result)
    }
}

/// The status after a write, as `rustorm combine` prints it: one reason
/// line per conflict resolved automatically, the `Host *` lines, `Warning:
/// Include ...` for each input an `Include` still loads that was not
/// retired, the summary, and one line per retired file.
pub fn status_lines(outcome: &CombineOutcome) -> Vec<String> {
    let mut lines: Vec<String> = outcome
        .report
        .resolved
        .iter()
        .map(|r| format!("{}: {}.", r.name, r.reason))
        .collect();
    for a in &outcome.report.added {
        lines.push(format!(
            "Host *: {} {} added from {}.",
            a.key,
            a.value,
            a.from.display()
        ));
    }
    for k in &outcome.report.skipped {
        lines.push(format!(
            "Host *: {} {} from {} skipped, keeping {}.",
            k.key,
            k.value,
            k.from.display(),
            k.kept
        ));
    }
    let moved = |p: &Path| {
        outcome
            .retired
            .iter()
            .any(|r| r.to.is_some() && r.from == p)
    };
    for w in outcome.report.includes.iter().filter(|w| !moved(&w.loads)) {
        lines.push(format!(
            "Warning: Include {} in {} still loads {}.",
            w.pattern,
            w.file.display(),
            w.loads.display()
        ));
    }
    lines.push(outcome.report.summary(Some(&outcome.output)));
    lines.extend(outcome.retired.iter().map(|r| r.message()));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Messages show the expanded path, so it holds one kind of separator.
    #[test]
    fn expand_joins_home_with_the_native_separator() {
        let home = Path::new(if cfg!(windows) {
            r"C:\Users\me"
        } else {
            "/home/me"
        });
        let want = home.join(".ssh").join("old").join("extra");
        let shown = |text: &str| expand(text, Some(home)).display().to_string();
        assert_eq!(shown("~/.ssh/old/extra"), want.display().to_string());
        if cfg!(windows) {
            assert_eq!(shown(r"~\.ssh\old\extra"), want.display().to_string());
        }
        assert_eq!(expand("~/x", None), Path::new("~/x"));
        assert_eq!(expand("~other/x", Some(home)), Path::new("~other/x"));
    }
}
