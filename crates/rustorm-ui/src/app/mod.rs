//! [`App`]: the state of the rustorm window, with no toolkit types. Both
//! desktop interfaces draw it and send every click through its methods;
//! `rustorm_gui::App` wraps it for egui and `rustorm_gpui::RustormWindow`
//! draws it with gpui.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustorm_core::{
    premade_value, Config, Env, FileState, Prober, SectionSummary, SettingsDraft, Workspace,
    WorkspaceSection, WriteOptions,
};

mod cleanup;
mod combine;
mod conflicts;

pub use cleanup::{recommendation_text, Action as CleanupAction, CleanupView};
pub use combine::{Action as CombineAction, CombineFile, CombineView};
pub use conflicts::{Action as ConflictAction, ConflictsView, RetireView};

use crate::ops::{host_text, Op};
use crate::rows::{sort_rows, workspace_rows, Column, Filters, HostRow, SortDir};

/// The label of the button that closes without saving: "Don't Save" on
/// macOS, "Discard" elsewhere.
pub const DISCARD_LABEL: &str = if cfg!(target_os = "macos") {
    "Don't Save"
} else {
    "Discard"
};

/// The button that closes without saving several files: "Don't Save" on
/// macOS, "Discard All" elsewhere.
pub const DISCARD_ALL_LABEL: &str = if cfg!(target_os = "macos") {
    "Don't Save"
} else {
    "Discard All"
};

/// The main-area tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    /// The host table and detail panel.
    Hosts,
    /// The raw config editor.
    Editor,
}

/// Whether the detail form adds a host or edits one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormMode {
    /// A new host.
    Add,
    /// The host with this primary name.
    Edit(String),
}

/// The detail panel's fields: the web version's name, connection URI and
/// identity file, plus section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Form {
    /// Add or edit.
    pub mode: FormMode,
    /// Host name.
    pub name: String,
    /// `[user@]host[:port]`.
    pub uri: String,
    /// `IdentityFile`.
    pub identity: String,
    /// Section.
    pub section: String,
    /// The core's message for the last refused save.
    pub error: Option<String>,
}

impl Form {
    fn add() -> Form {
        Form {
            mode: FormMode::Add,
            name: String::new(),
            uri: String::new(),
            identity: String::new(),
            section: String::new(),
            error: None,
        }
    }

    fn edit(row: &HostRow) -> Form {
        Form {
            mode: FormMode::Edit(row.name.clone()),
            name: row.name.clone(),
            uri: row.uri(),
            identity: row.identity.clone().unwrap_or_default(),
            section: row.section.clone().unwrap_or_default(),
            error: None,
        }
    }

    fn op(&self) -> Op {
        match &self.mode {
            FormMode::Add => Op::Add {
                name: self.name.clone(),
                uri: self.uri.clone(),
                identity: self.identity.clone(),
                section: self.section.clone(),
            },
            FormMode::Edit(original) => Op::Edit {
                original: original.clone(),
                name: self.name.clone(),
                uri: self.uri.clone(),
                identity: self.identity.clone(),
                section: self.section.clone(),
            },
        }
    }
}

/// A modal alert or small dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    /// "Delete host <name>?"
    ConfirmDelete(String),
    /// Asks for the clone's name.
    Clone {
        /// The host to copy.
        source: String,
        /// The typed new name.
        new_name: String,
        /// The core's message for a refused clone.
        error: Option<String>,
    },
    /// Picks a destination section.
    Move {
        /// The host.
        name: String,
        /// The typed or picked section.
        section: String,
        /// The core's message for a refused move.
        error: Option<String>,
    },
    /// Asks for a section's new name.
    RenameSection {
        /// The section's current name.
        old: String,
        /// The file holding it, when another file holds a section of the
        /// same name.
        file: Option<usize>,
        /// The typed name.
        name: String,
        /// The core's message for a refused rename.
        error: Option<String>,
    },
    /// Asks for a new section's name.
    AddSection {
        /// The typed name.
        name: String,
        /// The core's message for a refused section.
        error: Option<String>,
    },
    /// The file changed on disk and the pending write touches a host that
    /// changed there too.
    Conflict(Op),
    /// The file changed on disk while the editor holds unsaved text.
    EditorConflict,
    /// Close requested with unsaved editor text in one file.
    UnsavedClose,
    /// Close requested with unsaved editor text in several files; each
    /// entry is a file's `~/` path.
    UnsavedCloseAll(Vec<String>),
}

/// The state of the rustorm window. Build it with [`App::new`] from a
/// config path. The fields are public so a front end can draw from several
/// at once; change them through the methods.
pub struct App {
    pub ws: Workspace,
    pub env: Env,
    pub rows: Vec<HostRow>,
    pub sections: Vec<SectionSummary>,
    pub file_sections: Vec<WorkspaceSection>,
    /// One editor buffer per file of the workspace.
    pub buffers: Vec<String>,
    /// The file the editor, title and status bar show.
    pub current: usize,
    /// A Host line to put the editor's cursor on at the next frame.
    pub goto_line: Option<usize>,
    /// The Host line the editor's cursor was last put on.
    pub editor_line: Option<usize>,
    /// The selected tab.
    pub tab: Tab,
    /// The sorted column and direction; `None` keeps the file order.
    pub sort: Option<(Column, SortDir)>,
    /// Every filter.
    pub filters: Filters,
    pub selected: Option<String>,
    pub form: Option<Form>,
    /// The selected host's All settings rows, as edited.
    pub settings: Option<SettingsDraft>,
    /// The last refused All settings save.
    pub settings_error: Option<String>,
    /// The keyword completion the editor shows after its cursor.
    pub editor_ghost: Option<String>,
    /// The editor's selection as character offsets, from its last frame.
    pub editor_selection: Option<(usize, usize)>,
    /// How All settings shows the draft: filled or all rows, and the Add
    /// setting field.
    pub settings_view: SettingsView,
    pub dialog: Option<Dialog>,
    /// The Conflicts dialog, drawn under any [`Dialog`].
    pub conflicts: Option<ConflictsView>,
    /// Pairs in the reconcile report, for the sidebar button.
    pub conflict_total: usize,
    /// The report's summary line, the button's hover text.
    pub conflict_summary: String,
    /// The Combine dialog.
    pub combine: Option<CombineView>,
    /// The Cleanup dialog.
    pub cleanup: Option<CleanupView>,
    /// Findings in the cleanup report, for the sidebar button.
    pub cleanup_total: usize,
    /// The cleanup report's summary line, the button's hover text.
    pub cleanup_summary: String,
    /// The prober Cleanup uses in place of the TCP connect and ssh login.
    pub prober: Option<Arc<dyn Prober>>,
    /// Whether a dialog logs in with ssh on open (Probe with ssh).
    pub automatic_probes: bool,
    /// Called from probe threads when a result lands, to redraw.
    pub wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// How every write is made: with the `<file>~` backup unless
    /// `--no-backup`.
    pub write: WriteOptions,
    pub editor_error: Option<String>,
    pub status: String,
    pub last_backup: Option<PathBuf>,
    pub focus_filter: bool,
    pub close_requested: bool,
    pub allow_close: bool,
    pub closing: bool,
}

impl App {
    /// Loads `path` (a missing file opens empty and is not created) and
    /// every file its `Include` lines load, with the process's `$USER` and
    /// home directory.
    pub fn new(path: impl Into<PathBuf>) -> anyhow::Result<App> {
        App::with_env(path, Env::from_process())
    }

    /// Like [`App::new`] with an explicit environment; `env.home` also
    /// resolves `~/` and relative `Include` patterns.
    pub fn with_env(path: impl Into<PathBuf>, env: Env) -> anyhow::Result<App> {
        let ws = Workspace::load_with_home(path.into(), env.home.as_deref())?;
        let mut app = App {
            buffers: ws.files.iter().map(|f| f.original.clone()).collect(),
            ws,
            env,
            rows: Vec::new(),
            sections: Vec::new(),
            file_sections: Vec::new(),
            current: 0,
            goto_line: None,
            editor_line: None,
            tab: Tab::Hosts,
            sort: None,
            filters: Filters::default(),
            selected: None,
            form: None,
            settings: None,
            settings_error: None,
            settings_view: SettingsView::default(),
            editor_ghost: None,
            editor_selection: None,
            dialog: None,
            conflicts: None,
            conflict_total: 0,
            conflict_summary: String::new(),
            combine: None,
            cleanup: None,
            cleanup_total: 0,
            cleanup_summary: String::new(),
            prober: None,
            automatic_probes: false,
            wake: None,
            write: WriteOptions::default(),
            editor_error: None,
            status: String::new(),
            last_backup: None,
            focus_filter: false,
            close_requested: false,
            allow_close: false,
            closing: false,
        };
        app.refresh();
        Ok(app)
    }

    // ----- state the UI and tests read -------------------------------------

    /// Probes contradicting definitions automatically when a dialog opens
    /// or new Combine inputs create conflicts.
    pub fn with_automatic_ssh_probes(mut self) -> App {
        self.automatic_probes = true;
        self
    }

    /// Makes every write with `options`; `no_backup` skips the `<file>~`
    /// backup, as `--no-backup` does.
    pub fn set_write_options(&mut self, options: WriteOptions) {
        self.write = options;
    }

    /// [`App::set_write_options`] as a builder.
    pub fn with_write_options(mut self, options: WriteOptions) -> App {
        self.write = options;
        self
    }

    /// How every write is made.
    pub fn write_options(&self) -> WriteOptions {
        self.write
    }

    /// The home directory: the environment's, else the process's
    /// ([`rustorm_core::home_dir`]).
    fn home(&self) -> Option<PathBuf> {
        self.env.home.clone().or_else(rustorm_core::home_dir)
    }

    /// The root config file path.
    pub fn path(&self) -> &Path {
        &self.ws.files[0].path
    }

    /// The workspace: the root and every file its `Include` lines load.
    pub fn workspace(&self) -> &Workspace {
        &self.ws
    }

    /// True when the workspace has several files, so the Files list, the
    /// editor's file selector and the file column show.
    pub fn is_multi(&self) -> bool {
        self.ws.is_multi()
    }

    /// The file the editor shows, an index into the workspace's files.
    pub fn current_file(&self) -> usize {
        self.current
    }

    /// Shows file `i` in the editor, keeping every buffer's text.
    pub fn select_file(&mut self, i: usize) {
        if i < self.buffers.len() {
            self.current = i;
            self.editor_error = None;
        }
    }

    /// True when file `i`'s buffer differs from the file as last loaded.
    pub fn file_dirty(&self, i: usize) -> bool {
        self.buffers
            .get(i)
            .is_some_and(|b| *b != self.ws.files[i].original)
    }

    /// Indices of the files with unsaved editor text, in load order.
    pub fn dirty_files(&self) -> Vec<usize> {
        self.load_indices()
            .into_iter()
            .filter(|&i| self.file_dirty(i))
            .collect()
    }

    /// The editor buffer of file `i`.
    pub fn buffer(&self, i: usize) -> &str {
        &self.buffers[i]
    }

    /// The 1-based line the editor's cursor was last put on, by
    /// [`App::open_in_editor`] or by the Editor tab showing a newly
    /// selected host.
    pub fn editor_line(&self) -> Option<usize> {
        self.editor_line
    }

    /// The keyword completion the editor offers after its cursor, as shown
    /// dimmed: the rest of the keyword, or ` → Keyword`.
    pub fn editor_suggestion(&self) -> Option<&str> {
        self.editor_ghost.as_deref()
    }

    /// The editor's selection (or cursor, when both ends match) as character
    /// offsets into the buffer, from the last frame.
    pub fn editor_selection(&self) -> Option<(usize, usize)> {
        self.editor_selection
    }

    /// The 1-based line the editor's cursor goes to when the Editor tab
    /// next shows: the `Host` line of a newly selected host.
    pub fn pending_editor_line(&self) -> Option<usize> {
        self.goto_line
    }

    /// The loaded files' indices in load order.
    fn load_indices(&self) -> Vec<usize> {
        self.ws
            .load_order
            .iter()
            .filter_map(|e| match e.state {
                FileState::Loaded(i) => Some(i),
                FileState::Unreadable(_) => None,
            })
            .collect()
    }

    /// Every host row in file order.
    pub fn rows(&self) -> &[HostRow] {
        &self.rows
    }

    /// The rows the table shows: filtered, then sorted.
    pub fn visible_rows(&self) -> Vec<HostRow> {
        let mut out: Vec<HostRow> = self
            .rows
            .iter()
            .filter(|r| self.filters.matches(r))
            .cloned()
            .collect();
        if let Some((column, dir)) = self.sort {
            sort_rows(&mut out, column, dir);
        }
        out
    }

    /// The names of [`App::visible_rows`], in table order.
    pub fn visible_names(&self) -> Vec<String> {
        self.visible_rows().into_iter().map(|r| r.name).collect()
    }

    /// The sections with host counts, catch-all last.
    pub fn sections(&self) -> &[SectionSummary] {
        &self.sections
    }

    /// The selected host.
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// The open detail form.
    pub fn form(&self) -> Option<&Form> {
        self.form.as_ref()
    }

    /// The open dialog.
    pub fn dialog(&self) -> Option<&Dialog> {
        self.dialog.as_ref()
    }

    /// The editor buffer of the selected file.
    pub fn editor_text(&self) -> &str {
        &self.buffers[self.current]
    }

    /// Replaces the selected file's editor buffer, as typing would.
    pub fn set_editor_text(&mut self, text: impl Into<String>) {
        self.buffers[self.current] = text.into();
    }

    /// The editor's last refusal ("line N: cannot parse: …").
    pub fn editor_error(&self) -> Option<&str> {
        self.editor_error.as_deref()
    }

    /// True when any file's editor buffer differs from the file as last
    /// loaded.
    pub fn editor_dirty(&self) -> bool {
        (0..self.buffers.len()).any(|i| self.file_dirty(i))
    }

    /// The status-bar message of the last operation.
    pub fn status(&self) -> &str {
        &self.status
    }

    /// The backup the last write made.
    pub fn last_backup(&self) -> Option<&Path> {
        self.last_backup.as_deref()
    }

    /// The window title: `rustorm — <root>`, plus `— <selected file>` on
    /// a workspace of several files, and ` •` while any file has unsaved
    /// editor text.
    pub fn title(&self) -> String {
        let file = if self.is_multi() {
            format!(" — {}", self.ws.display(self.current))
        } else {
            String::new()
        };
        format!(
            "rustorm — {}{file}{}",
            self.path().display(),
            if self.editor_dirty() { " •" } else { "" }
        )
    }

    /// Asks to close the window, as the close button or Cmd+Q does.
    pub fn request_close(&mut self) {
        self.close_requested = true;
    }

    /// True once the app has told the window to close.
    pub fn is_closing(&self) -> bool {
        self.closing
    }

    // ----- actions -----------------------------------------------------------

    fn refresh(&mut self) {
        self.rows = workspace_rows(&self.ws, &self.env);
        self.file_sections = self.ws.sections();
        self.sections = self.file_sections.iter().map(|s| s.summary()).collect();
        if let Some(sel) = &self.selected {
            if !self.rows.iter().any(|r| &r.name == sel) {
                self.selected = None;
            }
        }
        if self.filters.file.is_some_and(|f| f >= self.ws.files.len()) {
            self.filters.file = None;
        }
        self.rereport();
        let cleanup = self.ws.cleanup_report(None, &self.env);
        self.cleanup_total = cleanup.findings.len();
        self.cleanup_summary = cleanup.summary();
    }

    /// Reads the workspace again after a write the core made outside it
    /// (Combine), so the table, Files list and editor show the result.
    fn reload_after_external_write(&mut self) {
        match self.load_fresh() {
            Ok(fresh) => {
                self.adopt(fresh);
                self.editor_error = None;
                self.refresh();
                match self.selected.clone() {
                    Some(s) => self.select(&s),
                    None => self.form = self.form.take().filter(|f| f.mode == FormMode::Add),
                }
            }
            Err(e) => self.status = format!("error: {e}"),
        }
    }

    /// Replaces the workspace with `fresh`, matching files by path: a
    /// buffer with unsaved text keeps it, every other buffer takes the
    /// file's new text, and the selected file stays selected.
    fn adopt(&mut self, fresh: Workspace) {
        let old: Vec<(PathBuf, bool, String)> = self
            .ws
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.path.clone(), self.file_dirty(i), self.buffers[i].clone()))
            .collect();
        let current = self.ws.files[self.current].path.clone();
        let filter_file = self.filters.file.map(|i| self.ws.files[i].path.clone());
        let section_file = self
            .filters
            .section_file
            .map(|i| self.ws.files[i].path.clone());
        let index_of = |ws: &Workspace, p: &Path| ws.files.iter().position(|f| f.path == p);
        self.buffers = fresh
            .files
            .iter()
            .map(|f| match old.iter().find(|(p, _, _)| *p == f.path) {
                Some((_, true, text)) => text.clone(),
                _ => f.original.clone(),
            })
            .collect();
        self.current = index_of(&fresh, &current).unwrap_or(0);
        self.filters.file = filter_file.and_then(|p| index_of(&fresh, &p));
        self.filters.section_file = section_file.and_then(|p| index_of(&fresh, &p));
        self.ws = fresh;
    }

    fn load_fresh(&self) -> rustorm_core::Result<Workspace> {
        Workspace::load_with_home(self.ws.files[0].path.clone(), self.env.home.as_deref())
    }

    /// After a write to one file: when its `Include` lines changed the set
    /// of files, the workspace reloads so the new set shows.
    fn follow_includes(&mut self) {
        if let Ok(fresh) = self.load_fresh() {
            let paths = |ws: &Workspace| -> Vec<PathBuf> {
                ws.load_order.iter().map(|e| e.path.clone()).collect()
            };
            if paths(&fresh) != paths(&self.ws) {
                self.adopt(fresh);
            }
        }
    }

    fn disk_text(path: &Path) -> std::io::Result<String> {
        match std::fs::read_to_string(path) {
            Ok(t) => Ok(t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
            Err(e) => Err(e),
        }
    }

    /// Records the backup of file `i` when the write made one.
    fn note_backup(&mut self, i: usize, existed: bool) {
        let backup = self.ws.backup_path_for(i);
        if existed && !self.write.no_backup && backup.exists() {
            self.last_backup = Some(backup);
        }
    }

    /// Selects `name` and opens it in the detail form. A newly selected
    /// host also becomes the editor's: its file is selected there and the
    /// cursor goes to its `Host` line when the Editor tab next shows.
    pub fn select(&mut self, name: &str) {
        if self.selected.as_deref() != Some(name) {
            self.follow_host(name);
        }
        self.selected = Some(name.to_string());
        self.form = self.rows.iter().find(|r| r.name == name).map(Form::edit);
        self.settings = self.ws.find_host(name).map(|wl| {
            let defaults = self.ws.files.iter().find_map(|f| f.config.defaults());
            SettingsDraft::new(name, self.ws.host(wl), defaults)
        });
        self.settings_error = None;
        self.settings_view = SettingsView::default();
    }

    /// Points the editor at host `name` without leaving the Hosts tab: its
    /// file, and its `Host` line in that file's buffer (so unsaved edits
    /// that moved it are honored), else the line on disk.
    fn follow_host(&mut self, name: &str) {
        let Some(wl) = self.ws.find_host(name) else {
            return;
        };
        self.select_file(wl.file);
        let line =
            buffer_host_line(&self.buffers[wl.file], name).unwrap_or_else(|| self.ws.host_line(wl));
        self.goto_line = Some(line);
    }

    /// Moves the selection `delta` rows through the visible hosts.
    fn move_selection(&mut self, delta: isize) {
        let names = self.visible_names();
        if names.is_empty() {
            return;
        }
        let at = self
            .selected
            .as_ref()
            .and_then(|s| names.iter().position(|n| n == s));
        let next = match at {
            Some(i) => (i as isize + delta).clamp(0, names.len() as isize - 1) as usize,
            None => 0,
        };
        let name = names[next].clone();
        self.select(&name);
    }

    /// The selected host's All settings rows, as edited.
    pub fn settings(&self) -> Option<&SettingsDraft> {
        self.settings.as_ref()
    }

    /// True when All settings shows every keyword; false (the default each
    /// time a host is selected) when it shows only the filled ones.
    pub fn settings_show_all(&self) -> bool {
        self.settings_view.all
    }

    /// The All settings rows on screen, as indices into the draft's rows.
    pub fn settings_shown_rows(&self) -> Vec<usize> {
        match &self.settings {
            Some(d) if self.settings_view.all => (0..d.rows.len()).collect(),
            Some(d) => d.filled_rows(),
            None => Vec::new(),
        }
    }

    /// The Add setting field's message, e.g. "no matching keyword".
    pub fn settings_add_error(&self) -> Option<&str> {
        self.settings_view.add_error.as_deref()
    }

    /// The last refused All settings save.
    pub fn settings_error(&self) -> Option<&str> {
        self.settings_error.as_deref()
    }

    /// Writes the All settings changes of the selected host in one write.
    /// Refuses a value that does not fit its keyword, and writes nothing
    /// when nothing changed or the editor holds unsaved text.
    pub fn save_settings(&mut self) -> bool {
        let Some(draft) = &self.settings else {
            return false;
        };
        if self.editor_dirty() {
            return false;
        }
        let changes = match draft.changes() {
            Ok(c) => c,
            Err(e) => {
                self.status = format!("error: {e}");
                self.settings_error = Some(e);
                return false;
            }
        };
        if changes.is_empty() {
            self.status = "no changes.".to_string();
            return false;
        }
        let name = draft.host.clone();
        let ok = self.run(Op::Settings { name, changes });
        if !ok {
            if let Some(f) = &mut self.form {
                self.settings_error = f.error.take();
            }
        }
        ok
    }

    /// Opens the empty add form.
    pub fn open_add(&mut self) {
        self.selected = None;
        self.settings = None;
        self.form = Some(Form::add());
        self.tab = Tab::Hosts;
    }

    /// Opens the host `name` in the editor: selects the file that holds it
    /// and puts the cursor on its `Host` line. False when no file holds it.
    pub fn open_in_editor(&mut self, name: &str) -> bool {
        let Some(wl) = self.ws.find_host(name) else {
            return false;
        };
        let line = self.ws.host_line(wl);
        self.select_file(wl.file);
        self.tab = Tab::Editor;
        self.goto_line = Some(line);
        self.editor_line = Some(line);
        true
    }

    /// Runs `op` through the core and writes the files it changed,
    /// reloading first when a file changed on disk. Returns true when the
    /// write happened.
    pub fn run(&mut self, op: Op) -> bool {
        self.run_op(op, false)
    }

    fn fail(&mut self, message: String) {
        match &mut self.dialog {
            Some(Dialog::Clone { error, .. })
            | Some(Dialog::Move { error, .. })
            | Some(Dialog::AddSection { error, .. })
            | Some(Dialog::RenameSection { error, .. }) => *error = Some(message.clone()),
            _ if self.cleanup.is_some() => {
                if let Some(view) = &mut self.cleanup {
                    view.set_error(Some(message.clone()));
                }
            }
            _ if self.conflicts.is_some() => {
                if let Some(view) = &mut self.conflicts {
                    view.set_error(Some(message.clone()));
                }
            }
            _ => {
                if let Some(form) = &mut self.form {
                    form.error = Some(message.clone());
                }
            }
        }
        self.status = format!("error: {message}");
    }

    /// The first loaded file whose disk text differs from what the app
    /// last loaded; `Err` names a file that cannot be read.
    fn changed_on_disk(&self) -> Result<bool, String> {
        for f in &self.ws.files {
            match App::disk_text(&f.path) {
                Ok(t) if t != f.original => return Ok(true),
                Ok(_) => {}
                Err(e) => return Err(format!("cannot read {}: {e}", f.path.display())),
            }
        }
        Ok(false)
    }

    fn run_op(&mut self, op: Op, force: bool) -> bool {
        match self.changed_on_disk() {
            Err(e) => {
                self.fail(e);
                return false;
            }
            Ok(true) => {
                let fresh = match self.load_fresh() {
                    Ok(w) => w,
                    Err(e) => {
                        self.fail(e.to_string());
                        return false;
                    }
                };
                let conflict = !force
                    && op
                        .hosts()
                        .iter()
                        .any(|n| host_text(&self.ws, n) != host_text(&fresh, n));
                self.adopt(fresh);
                self.refresh();
                self.status = "reloaded: the file changed on disk.".to_string();
                if conflict {
                    self.dialog = Some(Dialog::Conflict(op));
                    return false;
                }
            }
            Ok(false) => {}
        }
        let mut ws = self.ws.clone();
        let outcome = match op.apply(&mut ws, &self.env, self.write) {
            Ok(o) => o,
            Err(e) => {
                self.fail(e.to_string());
                return false;
            }
        };
        let existed: Vec<bool> = self.ws.files.iter().map(|f| f.existed).collect();
        let previous = std::mem::replace(&mut self.ws, ws);
        let written = match self.ws.save(self.write) {
            Ok(w) => w,
            Err(e) => {
                self.ws = previous;
                self.fail(e.to_string());
                return false;
            }
        };
        let old_paths: Vec<PathBuf> = previous.files.iter().map(|f| f.path.clone()).collect();
        let clean: Vec<bool> = (0..previous.files.len())
            .map(|i| self.buffers[i] == previous.files[i].original)
            .collect();
        self.buffers = self
            .ws
            .files
            .iter()
            .map(|f| match old_paths.iter().position(|p| *p == f.path) {
                Some(j) if !clean[j] => self.buffers[j].clone(),
                _ => f.original.clone(),
            })
            .collect();
        for &i in &written {
            self.note_backup(i, existed.get(i).copied().unwrap_or(false));
        }
        let mut message = outcome.message;
        // A backup-named file left with no host moves to ~/.ssh/retired/
        // after the save, as `rustorm reconcile --apply` does.
        for &f in &outcome.retire {
            let said = match self.ws.retire_file(f) {
                Ok(change) => change.messages.join(" "),
                Err(e) => format!("Warning: {e}"),
            };
            if !message.is_empty() {
                message.push(' ');
            }
            message.push_str(&said);
        }
        self.editor_error = None;
        self.follow_includes();
        self.refresh();
        self.status = message;
        self.dialog = None;
        match outcome.select {
            Some(name) => self.select(&name),
            None if matches!(op, Op::AddSection { .. } | Op::RenameSection { .. }) => {}
            None if matches!(
                op,
                Op::Reconcile { .. } | Op::Retire { .. } | Op::Cleanup { .. } | Op::Fold { .. }
            ) =>
            {
                match self.selected.clone() {
                    Some(s) => self.select(&s),
                    None => self.form = self.form.take().filter(|f| f.mode == FormMode::Add),
                }
            }
            None => {
                self.selected = None;
                self.form = None;
            }
        }
        true
    }

    /// Saves the detail form (add or edit).
    pub fn save_form(&mut self) -> bool {
        match self.form.as_ref().map(Form::op) {
            Some(op) if !self.editor_dirty() => self.run(op),
            _ => false,
        }
    }

    /// Saves the selected file's editor buffer through the core, after its
    /// own backup. Refuses an unparsable line with its number; asks before
    /// replacing a file changed on disk. Other files are not written.
    pub fn save_editor(&mut self) -> bool {
        self.save_editor_inner(false)
    }

    fn save_editor_inner(&mut self, force: bool) -> bool {
        let i = self.current;
        let config = match Config::parse(&self.buffers[i]) {
            Ok(c) => c,
            Err(e) => {
                self.editor_error = Some(e.to_string());
                return false;
            }
        };
        if let Some((n, line)) = config.lines().enumerate().find(|(_, l)| l.is_unparsable()) {
            let message = format!("line {}: cannot parse: {}", n + 1, line.text().trim());
            self.status = format!("error: {message}");
            self.editor_error = Some(message);
            return false;
        }
        let path = self.ws.files[i].path.clone();
        match App::disk_text(&path) {
            Ok(disk) if disk != self.ws.files[i].original && !force => {
                self.dialog = Some(Dialog::EditorConflict);
                return false;
            }
            Ok(_) => {}
            Err(e) => {
                self.editor_error = Some(format!("cannot read {}: {e}", path.display()));
                return false;
            }
        }
        let mut config = config;
        config.sort_sections();
        let text = config.render();
        let existed = self.ws.files[i].existed;
        if let Err(e) = self.ws.save_text(i, &text, self.write) {
            self.editor_error = Some(e.to_string());
            return false;
        }
        self.buffers[i] = self.ws.files[i].original.clone();
        self.note_backup(i, existed);
        self.editor_error = None;
        self.follow_includes();
        self.refresh();
        self.status = if self.is_multi() {
            format!("Saved {}.", self.ws.display(self.current))
        } else {
            "Saved.".to_string()
        };
        if let Some(sel) = self.selected.clone() {
            self.select(&sel);
        }
        true
    }

    /// Restores the selected file's editor buffer from the file on disk.
    pub fn discard_editor(&mut self) {
        let i = self.current;
        match self.ws.reload_file(i) {
            Ok(()) => {
                self.buffers[i] = self.ws.files[i].original.clone();
                self.editor_error = None;
                self.follow_includes();
                self.refresh();
                self.status = "changes discarded.".to_string();
            }
            Err(e) => self.status = format!("error: {e}"),
        }
    }

    /// Saves every file with unsaved editor text, in load order. Stops at
    /// the first refused save with that file selected on the Editor tab.
    fn save_all(&mut self) -> bool {
        for i in self.dirty_files() {
            self.current = i;
            if !self.save_editor_inner(false) {
                self.tab = Tab::Editor;
                return false;
            }
        }
        true
    }
}

/// The 1-based line of the `Host` line naming `name` in `text`.
fn buffer_host_line(text: &str, name: &str) -> Option<usize> {
    text.lines()
        .position(|l| {
            let mut words = l.split_whitespace();
            words.next().is_some_and(|w| w.eq_ignore_ascii_case("host"))
                && words.any(|w| w.trim_matches('"') == name)
        })
        .map(|i| i + 1)
}

/// How the All settings section shows its draft.
#[derive(Debug, Clone, Default)]
pub struct SettingsView {
    /// Every keyword, instead of only the filled ones.
    pub all: bool,
    /// The Add setting field's text.
    pub add: String,
    /// "no matching keyword" after accepting text nothing matches.
    pub add_error: Option<String>,
    /// A row whose field takes focus on the next frame.
    pub focus: Option<usize>,
}

impl SettingsView {
    /// The keywords of `draft` the Add setting field offers for its text,
    /// first the one Tab or Enter adds.
    pub fn matches(&self, draft: &SettingsDraft) -> Vec<&'static str> {
        match self.add.trim() {
            "" => Vec::new(),
            typed => draft.complete(typed),
        }
    }

    /// Tab or Enter in Add setting: adds the first match to `draft` with
    /// its usual value and returns its row, to focus with the value
    /// selected.
    pub fn accept(&mut self, draft: &mut SettingsDraft) -> Option<usize> {
        if self.add.trim().is_empty() {
            return None;
        }
        let matches = self.matches(draft);
        let Some(key) = matches.first() else {
            self.add_error = Some("no matching keyword".to_string());
            return None;
        };
        let added = draft.add_key(key);
        if let Some(i) = added {
            if draft.rows[i].value.trim().is_empty() {
                if let Some(v) = premade_value(key) {
                    draft.rows[i].value = v.to_string();
                }
            }
            self.focus = Some(i);
        }
        self.add.clear();
        self.add_error = None;
        added
    }
}

/// What closing the window does, from [`App::close`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseOutcome {
    /// Nothing is unsaved: the window closes.
    Close,
    /// An alert asks first; the window stays open.
    Ask,
}

// ----- the toolkit-free half of the controls rustorm-gui draws ---------------
impl App {
    /// Whether opening a duplicate dialog starts SSH probes.
    pub fn automatic_probes(&self) -> bool {
        self.automatic_probes
    }

    /// Changes automatic SSH probing for this session.
    pub fn set_automatic_probes(&mut self, enabled: bool) {
        self.automatic_probes = enabled;
        if enabled {
            self.conflicts_probe();
            self.combine_probe();
            self.cleanup_probe_login();
        } else {
            if let Some(view) = &mut self.conflicts {
                view.auto_mut().cancel();
            }
            if let Some(auto) = self.combine.as_mut().and_then(CombineView::auto_mut) {
                auto.cancel();
            }
            if let Some(view) = &mut self.cleanup {
                view.stop_login();
            }
        }
    }

    /// The home directory `~/` expands to: the environment's, else the
    /// process's.
    pub fn home_dir(&self) -> Option<PathBuf> {
        self.home()
    }

    /// Records the probe results that landed in any open dialog. True when
    /// any did.
    pub fn poll_probes(&mut self) -> bool {
        let a = self.conflicts_poll();
        let b = self.combine_poll();
        let c = self.cleanup_poll();
        a || b || c
    }

    /// The close button or Quit: closes at once when nothing is unsaved,
    /// else opens the unsaved-changes alert and keeps the window open.
    pub fn close(&mut self) -> CloseOutcome {
        self.close_requested = false;
        let dirty = self.dirty_files();
        if !dirty.is_empty() && !self.allow_close {
            if dirty.len() == 1 {
                self.current = dirty[0];
                self.dialog = Some(Dialog::UnsavedClose);
            } else {
                let names = dirty.iter().map(|&i| self.ws.display(i)).collect();
                self.dialog = Some(Dialog::UnsavedCloseAll(names));
            }
            CloseOutcome::Ask
        } else {
            self.close_now();
            CloseOutcome::Close
        }
    }

    /// True once [`App::request_close`] asked for a close not yet handled.
    pub fn close_pending(&self) -> bool {
        self.close_requested
    }

    fn close_now(&mut self) {
        self.allow_close = true;
        self.closing = true;
    }

    /// The unsaved-changes alert's Don't Save / Discard All: closes
    /// without writing.
    pub fn close_discarding(&mut self) {
        self.dialog = None;
        self.close_now();
    }

    /// The unsaved-changes alert's Save / Save All: saves every dirty file,
    /// then closes; a refused save keeps the window open on that file.
    pub fn close_saving(&mut self) -> bool {
        self.dialog = None;
        let ok = self.save_all();
        if ok {
            self.close_now();
        }
        ok
    }

    /// Cmd+S and File > Save: the editor buffer on the Editor tab, the
    /// detail form on the Hosts tab.
    pub fn save_current(&mut self) -> bool {
        match self.tab {
            Tab::Editor => self.save_editor(),
            Tab::Hosts => self.save_form(),
        }
    }

    /// True while a modal (alert or dialog) is open, which blocks the
    /// window's shortcuts.
    pub fn modal_open(&self) -> bool {
        self.dialog.is_some()
            || self.conflicts.is_some()
            || self.combine.is_some()
            || self.cleanup.is_some()
    }

    /// Asks the next frame to focus the global filter (Cmd+F, Edit > Find).
    pub fn find(&mut self) {
        self.tab = Tab::Hosts;
        self.focus_filter = true;
    }

    /// Takes the request to focus the global filter.
    pub fn take_focus_filter(&mut self) -> bool {
        std::mem::take(&mut self.focus_filter)
    }

    /// Takes the Host line the editor's cursor goes to on this frame, and
    /// records it as the line the cursor was put on.
    pub fn take_goto_line(&mut self) -> Option<usize> {
        let line = self.goto_line.take();
        if line.is_some() {
            self.editor_line = line;
        }
        line
    }

    /// Records the editor's selection (character offsets) and completion
    /// hint from the last frame.
    pub fn set_editor_view(&mut self, selection: Option<(usize, usize)>, ghost: Option<String>) {
        self.editor_selection = selection;
        self.editor_ghost = ghost;
    }

    /// The editor's text changed by typing: clears its last refusal.
    pub fn editor_edited(&mut self) {
        self.editor_error = None;
    }

    /// Esc or Cancel in the detail panel: closes the form.
    pub fn close_form(&mut self) {
        self.form = None;
        self.selected = None;
    }

    /// The open detail form, for its fields to write into.
    pub fn form_mut(&mut self) -> Option<&mut Form> {
        self.form.as_mut()
    }

    /// The open alert or dialog, for its fields to write into.
    pub fn dialog_mut(&mut self) -> Option<&mut Dialog> {
        self.dialog.as_mut()
    }

    /// Closes the open alert or dialog (Cancel, Esc).
    pub fn close_dialog(&mut self) {
        self.dialog = None;
    }

    /// Up and Down in the table: moves the selection through the visible
    /// hosts.
    pub fn step_selection(&mut self, delta: isize) {
        self.move_selection(delta);
    }

    /// Delete, Edit > Delete Host…, Delete… in the panel: asks first.
    pub fn ask_delete(&mut self) {
        if self.editor_dirty() {
            return;
        }
        if let Some(s) = self.selected.clone() {
            self.dialog = Some(Dialog::ConfirmDelete(s));
        }
    }

    /// The Delete alert's Delete button.
    pub fn confirm_delete(&mut self) -> bool {
        let Some(Dialog::ConfirmDelete(name)) = self.dialog.clone() else {
            return false;
        };
        let ok = self.run(Op::Delete(name));
        if matches!(self.dialog, Some(Dialog::ConfirmDelete(_))) {
            self.dialog = None;
        }
        ok
    }

    /// Edit > Clone Host…, Clone… in the panel.
    pub fn ask_clone(&mut self) {
        self.open_clone();
    }

    fn open_clone(&mut self) {
        if let Some(s) = self.selected.clone() {
            self.dialog = Some(Dialog::Clone {
                new_name: String::new(),
                source: s,
                error: None,
            });
        }
    }

    /// Move to Section… in the panel.
    pub fn ask_move(&mut self) {
        if let Some(s) = self.selected.clone() {
            self.dialog = Some(Dialog::Move {
                name: s,
                section: String::new(),
                error: None,
            });
        }
    }

    /// New section… in the sidebar.
    pub fn ask_add_section(&mut self) {
        if self.editor_dirty() {
            return;
        }
        self.dialog = Some(Dialog::AddSection {
            name: String::new(),
            error: None,
        });
    }

    /// Rename section… in the sidebar, for the selected section.
    pub fn ask_rename_section(&mut self) {
        if self.editor_dirty() {
            return;
        }
        let Some(old) = self.filters.sidebar.clone() else {
            return;
        };
        let file = self.filters.section_file.filter(|&f| {
            self.file_sections
                .iter()
                .any(|o| o.index != f && o.name.eq_ignore_ascii_case(&old))
        });
        self.dialog = Some(Dialog::RenameSection {
            name: old.clone(),
            old,
            file,
            error: None,
        });
    }

    /// The open small dialog's main button: Clone, Add section, Rename,
    /// Move, or Overwrite on a changed-on-disk alert. True when it wrote.
    pub fn submit_dialog(&mut self) -> bool {
        let Some(dialog) = self.dialog.clone() else {
            return false;
        };
        match dialog {
            Dialog::ConfirmDelete(_) => self.confirm_delete(),
            Dialog::Clone {
                source, new_name, ..
            } => self.run(Op::Clone { source, new_name }),
            Dialog::AddSection { name, .. } => self.run(Op::AddSection { name }),
            Dialog::RenameSection {
                old, file, name, ..
            } => {
                let file = file.map(|i| self.ws.abs(i).display().to_string());
                let ok = self.run(Op::RenameSection {
                    old,
                    new: name,
                    file,
                });
                if ok {
                    self.filters.sidebar = None;
                    self.filters.section_file = None;
                }
                ok
            }
            Dialog::Move { name, section, .. } => self.run(Op::Move { name, section }),
            Dialog::Conflict(op) => {
                self.dialog = None;
                self.run_op(op, true)
            }
            Dialog::EditorConflict => {
                self.dialog = None;
                self.save_editor_inner(true)
            }
            Dialog::UnsavedClose | Dialog::UnsavedCloseAll(_) => self.close_saving(),
        }
    }

    /// The sidebar's All hosts row: clears the section and file filters.
    pub fn show_all_hosts(&mut self) {
        self.filters.sidebar = None;
        self.filters.section_file = None;
        self.filters.file = None;
    }

    /// The sections of every file, with the index of the file holding each.
    pub fn file_sections(&self) -> &[WorkspaceSection] {
        &self.file_sections
    }

    /// A click on a section row: selects it, or clears it when selected.
    pub fn toggle_section(&mut self, name: &str, file: Option<usize>) {
        let selected =
            self.filters.sidebar.as_deref() == Some(name) && self.filters.section_file == file;
        if selected {
            self.filters.sidebar = None;
            self.filters.section_file = None;
        } else {
            self.filters.sidebar = Some(name.to_string());
            self.filters.section_file = file;
        }
    }

    /// A click on a Files row: filters to the file and shows it in the
    /// editor, or clears the filter when selected.
    pub fn toggle_file(&mut self, i: usize) {
        if self.filters.file == Some(i) {
            self.filters.file = None;
        } else {
            self.filters.file = Some(i);
            self.select_file(i);
        }
    }

    /// A click on a column header: ascending, descending, then file order.
    pub fn click_header(&mut self, column: Column) {
        self.sort = match self.sort {
            Some((c, SortDir::Ascending)) if c == column => Some((column, SortDir::Descending)),
            Some((c, SortDir::Descending)) if c == column => None,
            _ => Some((column, SortDir::Ascending)),
        };
    }

    /// The reconcile report's summary line, the Conflicts… hover text.
    pub fn conflict_summary(&self) -> &str {
        &self.conflict_summary
    }

    /// The cleanup report's summary line, the Cleanup… hover text.
    pub fn cleanup_summary(&self) -> &str {
        &self.cleanup_summary
    }

    /// Every section name once, in load order, for the section buttons.
    pub fn section_names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for s in &self.sections {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(&s.name)) {
                out.push(s.name.clone());
            }
        }
        out
    }

    /// Every tag any host carries, once, sorted ignoring case; the tags
    /// row offers them.
    pub fn known_tags(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for r in &self.rows {
            for t in &r.meta.tags {
                if !out.iter().any(|o| o.eq_ignore_ascii_case(t)) {
                    out.push(t.clone());
                }
            }
        }
        out.sort_by_key(|t| t.to_lowercase());
        out
    }

    /// The selected host's row.
    pub fn selected_row(&self) -> Option<&HostRow> {
        let s = self.selected.as_ref()?;
        self.rows.iter().find(|r| &r.name == s)
    }

    // ----- All settings ------------------------------------------------------

    /// The All settings draft, for its controls to write into.
    pub fn settings_mut(&mut self) -> Option<&mut SettingsDraft> {
        self.settings.as_mut()
    }

    /// Filled or All.
    pub fn set_settings_show_all(&mut self, all: bool) {
        self.settings_view.all = all;
    }

    /// Writes `value` into row `i` of the draft, growing a repeatable
    /// keyword's empty field.
    pub fn set_setting(&mut self, i: usize, value: &str) {
        if let Some(d) = &mut self.settings {
            if let Some(r) = d.rows.get_mut(i) {
                if r.value != value {
                    r.value = value.to_string();
                    d.grow(i);
                }
            }
        }
    }

    /// The Add setting field's text.
    pub fn settings_add_text(&self) -> &str {
        &self.settings_view.add
    }

    /// Types into the Add setting field.
    pub fn set_settings_add_text(&mut self, text: &str) {
        if self.settings_view.add != text {
            self.settings_view.add = text.to_string();
            self.settings_view.add_error = None;
        }
    }

    /// The keywords the Add setting field offers for its text, first the
    /// one Tab or Enter adds.
    pub fn settings_add_matches(&self) -> Vec<&'static str> {
        self.settings
            .as_ref()
            .map_or(Vec::new(), |d| self.settings_view.matches(d))
    }

    /// Tab or Enter in Add setting: adds the first match with its usual
    /// value and returns its row, to focus with the value selected.
    pub fn settings_add_accept(&mut self) -> Option<usize> {
        if self.editor_dirty() {
            return None;
        }
        self.settings_view.accept(self.settings.as_mut()?)
    }

    /// Takes the row whose field takes focus on this frame.
    pub fn take_settings_focus(&mut self) -> Option<usize> {
        self.settings_view.focus.take()
    }

    /// Reset in All settings: restores the loaded values.
    pub fn reset_settings(&mut self) {
        if let Some(name) = self.selected.clone() {
            self.selected = None;
            let pending = self.goto_line;
            self.select(&name);
            self.goto_line = pending;
        }
    }

    /// Pending changes in the draft that Save settings would write.
    pub fn settings_pending(&self) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|d| d.changes().is_ok_and(|c| !c.is_empty()))
    }
}
