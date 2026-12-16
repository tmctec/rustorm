//! [`App`]: the whole rustorm window as an `eframe::App`, drawing the
//! state it shares with rustorm-gpui ([`rustorm_ui::app::App`]).

use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::Arc;

use egui::{
    Button, Color32, FontId, Key, KeyboardShortcut, Modifiers, RichText, Sense, TextEdit, Ui,
    ViewportCommand,
};
use egui_extras::{Column as TableColumn, TableBuilder};
use rustorm_core::{Env, FileState, KeyGroup, Prober, SettingsDraft, WriteOptions};

mod cleanup;
mod combine;
mod conflicts;

use rustorm_ui::app::{self as state, CloseOutcome, SettingsView};
pub use rustorm_ui::app::{
    recommendation_text, CleanupView, CombineFile, CombineView, ConflictsView, Dialog, Form,
    FormMode, RetireView, Tab, DISCARD_ALL_LABEL, DISCARD_LABEL,
};
use rustorm_ui::completion;

use crate::highlight::highlight_job;
use crate::rows::{Column, SortDir};

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const ADD: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const FIND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const EDITOR: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);
const TAB_HOSTS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num1);
const TAB_EDITOR: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num2);

/// The rustorm desktop app. Build it with [`App::new`] from a config path
/// and run it with eframe, or drive [`App::show`] from any `egui::Ui`. It
/// derefs to the shared state, whose methods do what each control does.
pub struct App {
    state: state::App,
    /// The editor TextEdit's id, from the last frame it showed.
    editor_id: Option<egui::Id>,
    /// The window title last sent to the viewport.
    title: String,
    /// How far down the host table is scrolled, from the last frame.
    table_scroll_y: f32,
}

impl Deref for App {
    type Target = state::App;

    fn deref(&self) -> &state::App {
        &self.state
    }
}

impl DerefMut for App {
    fn deref_mut(&mut self) -> &mut state::App {
        &mut self.state
    }
}

impl From<state::App> for App {
    fn from(state: state::App) -> App {
        App {
            state,
            editor_id: None,
            title: String::new(),
            table_scroll_y: 0.0,
        }
    }
}

impl App {
    /// Loads `path` (a missing file opens empty and is not created) and
    /// every file its `Include` lines load, with the process's `$USER` and
    /// home directory.
    pub fn new(path: impl Into<PathBuf>) -> anyhow::Result<App> {
        state::App::new(path).map(App::from)
    }

    /// Like [`App::new`] with an explicit environment; `env.home` also
    /// resolves `~/` and relative `Include` patterns.
    pub fn with_env(path: impl Into<PathBuf>, env: Env) -> anyhow::Result<App> {
        state::App::with_env(path, env).map(App::from)
    }

    /// Probes contradicting definitions automatically when a dialog opens
    /// or new Combine inputs create conflicts.
    pub fn with_automatic_ssh_probes(mut self) -> App {
        self.state = self.state.with_automatic_ssh_probes();
        self
    }

    /// Makes every write with `options`; `no_backup` skips the `<file>~`
    /// backup, as `--no-backup` does.
    pub fn with_write_options(mut self, options: WriteOptions) -> App {
        self.state = self.state.with_write_options(options);
        self
    }

    /// Uses `prober` for every probe, in place of the TCP connect and the
    /// ssh login.
    pub fn with_prober(mut self, prober: Arc<dyn Prober>) -> App {
        self.state = self.state.with_prober(prober);
        self
    }

    /// How far down the host table is scrolled, in points.
    pub fn table_scroll_y(&self) -> f32 {
        self.table_scroll_y
    }

    // ----- drawing -------------------------------------------------------------

    /// Draws the whole window into `ui` and handles its input.
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let repaint = ctx.clone();
        self.wake = Some(Arc::new(move || repaint.request_repaint()));
        self.handle_close(&ctx);
        self.handle_shortcuts(&ctx);
        let title = self.title();
        if title != self.title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.title = title;
        }

        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        egui::Panel::left("sections")
            .resizable(true)
            .default_size(190.0)
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default_margins().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Hosts, "Hosts");
                ui.selectable_value(&mut self.tab, Tab::Editor, "Editor");
            });
            ui.separator();
            match self.tab {
                Tab::Hosts => self.hosts_tab(ui),
                Tab::Editor => self.editor_tab(ui),
            }
        });
        self.conflicts_dialog(&ctx);
        self.combine_dialog(&ctx);
        self.cleanup_dialog(&ctx);
        self.dialogs(&ctx);
    }

    fn handle_close(&mut self, ctx: &egui::Context) {
        let requested = ctx.input(|i| i.viewport().close_requested())
            || std::mem::take(&mut self.close_requested);
        if !requested {
            return;
        }
        match self.close() {
            CloseOutcome::Ask => ctx.send_viewport_cmd(ViewportCommand::CancelClose),
            CloseOutcome::Close => ctx.send_viewport_cmd(ViewportCommand::Close),
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.modal_open() {
            return;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&SAVE)) {
            self.save_current();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&ADD)) {
            self.open_add();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&FIND)) {
            self.find();
        }
        if ctx.input_mut(|i| i.consume_shortcut(&EDITOR) || i.consume_shortcut(&TAB_EDITOR)) {
            self.tab = Tab::Editor;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&TAB_HOSTS)) {
            self.tab = Tab::Hosts;
        }
        let typing = ctx.memory(|m| m.focused().is_some());
        if !typing && self.tab == Tab::Hosts {
            let delete = ctx.input(|i| {
                i.key_pressed(Key::Delete) || (i.modifiers.command && i.key_pressed(Key::Backspace))
            });
            if delete {
                self.ask_delete();
            }
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.close_form();
            }
            if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
                self.step_selection(1);
            }
            if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
                self.step_selection(-1);
            }
        }
    }

    fn menu_bar(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let sc = |s: &KeyboardShortcut| ctx.format_shortcut(s);
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| {
                if ui
                    .add(Button::new("Add Host").shortcut_text(sc(&ADD)))
                    .clicked()
                {
                    self.open_add();
                }
                if ui
                    .add(Button::new("Save").shortcut_text(sc(&SAVE)))
                    .clicked()
                {
                    self.save_current();
                }
                let current_dirty = self.file_dirty(self.current);
                if ui
                    .add_enabled(current_dirty, Button::new("Discard Changes"))
                    .clicked()
                {
                    self.discard_editor();
                }
                if ui
                    .add_enabled(!current_dirty, Button::new("Reload from Disk"))
                    .clicked()
                {
                    self.discard_editor();
                }
                ui.separator();
                if ui
                    .add_enabled(!self.editor_dirty(), Button::new("Combine Files…"))
                    .clicked()
                {
                    self.open_combine();
                }
                ui.separator();
                if ui.button("Quit").clicked() {
                    self.request_close();
                }
            });
            ui.menu_button("Edit", |ui| {
                let has_sel = self.selected.is_some() && !self.editor_dirty();
                if ui
                    .add_enabled(has_sel, Button::new("Delete Host…").shortcut_text("Delete"))
                    .clicked()
                {
                    self.ask_delete();
                }
                if ui
                    .add_enabled(has_sel, Button::new("Clone Host…"))
                    .clicked()
                {
                    self.ask_clone();
                }
                if ui
                    .add(Button::new("Find").shortcut_text(sc(&FIND)))
                    .clicked()
                {
                    self.find();
                }
                ui.separator();
                if ui
                    .add_enabled(!self.editor_dirty(), Button::new("Clean Up Duplicates…"))
                    .clicked()
                {
                    self.open_cleanup();
                }
                if self.is_multi()
                    && ui
                        .add_enabled(
                            self.conflict_total > 0 && !self.editor_dirty(),
                            Button::new("Conflicts…"),
                        )
                        .clicked()
                {
                    self.open_conflicts();
                }
            });
            ui.menu_button("View", |ui| {
                if ui
                    .add(Button::new("Hosts").shortcut_text(sc(&TAB_HOSTS)))
                    .clicked()
                {
                    self.tab = Tab::Hosts;
                }
                if ui
                    .add(Button::new("Editor").shortcut_text(sc(&EDITOR)))
                    .clicked()
                {
                    self.tab = Tab::Editor;
                }
            });
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let multi = self.is_multi();
        ui.horizontal(|ui| {
            if multi {
                ui.label(self.ws.display(self.current));
            } else {
                ui.label(self.path().display().to_string());
            }
            ui.separator();
            if self.file_dirty(self.current) {
                ui.label(RichText::new("● unsaved changes").color(ui.visuals().warn_fg_color));
            } else if self.editor_dirty() {
                ui.label(
                    RichText::new("● unsaved changes in other files")
                        .color(ui.visuals().warn_fg_color),
                );
            } else {
                ui.label("saved");
            }
            ui.separator();
            if multi {
                let backup = self.ws.backup_path_for(self.current);
                ui.label(format!("backup: {}", self.ws.display_path(&backup)));
            } else {
                match &self.last_backup {
                    Some(b) => ui.label(format!("last backup: {}", b.display())),
                    None => ui.label("no backup yet"),
                };
            }
            if !self.status.is_empty() {
                ui.separator();
                if self.status.starts_with("error:") {
                    ui.colored_label(ui.visuals().error_fg_color, &self.status);
                } else {
                    ui.label(&self.status);
                }
            }
        });
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let multi = self.is_multi();
        ui.heading("Sections");
        let total = self.rows.len();
        if ui
            .selectable_label(
                self.filters.sidebar.is_none() && self.filters.file.is_none(),
                format!("All hosts  {total}"),
            )
            .clicked()
        {
            self.show_all_hosts();
        }
        let weak = ui.visuals().weak_text_color();
        for s in self.file_sections.clone() {
            let file = multi.then_some(s.index);
            let selected = self.filters.sidebar.as_deref() == Some(s.name.as_str())
                && self.filters.section_file == file;
            let text = if s.catch_all {
                format!("{}  {}  (catch-all)", s.name, s.hosts)
            } else {
                format!("{}  {}", s.name, s.hosts)
            };
            let shared = multi
                && self
                    .file_sections
                    .iter()
                    .any(|o| o.index != s.index && o.name.eq_ignore_ascii_case(&s.name));
            let label: egui::WidgetText = if shared {
                let mut job = egui::text::LayoutJob::default();
                let style = ui.style().clone();
                RichText::new(text).append_to(
                    &mut job,
                    &style,
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
                RichText::new(format!("  {}", self.ws.file_name(s.index)))
                    .color(weak)
                    .append_to(
                        &mut job,
                        &style,
                        egui::FontSelection::Default,
                        egui::Align::Center,
                    );
                job.into()
            } else {
                text.into()
            };
            let resp = ui.selectable_label(selected, label);
            let resp = if multi {
                resp.on_hover_text(self.ws.display(s.index))
            } else {
                resp
            };
            if resp.clicked() {
                self.toggle_section(&s.name, file);
            }
        }
        ui.add_space(6.0);
        if ui
            .add_enabled(!self.editor_dirty(), Button::new("New section…"))
            .clicked()
        {
            self.ask_add_section();
        }
        let picked = self.filters.sidebar.is_some();
        if ui
            .add_enabled(
                picked && !self.editor_dirty(),
                Button::new("Rename section…"),
            )
            .on_disabled_hover_text("Select a section first")
            .clicked()
        {
            self.ask_rename_section();
        }
        if multi {
            ui.add_space(10.0);
            let n = self.conflict_total;
            let label = if n > 0 {
                format!("Conflicts…  {n}")
            } else {
                "Conflicts…".to_string()
            };
            let resp = ui
                .add_enabled(n > 0 && !self.editor_dirty(), Button::new(label))
                .on_hover_text(&self.conflict_summary)
                .on_disabled_hover_text(if n == 0 {
                    "No host is defined in two files"
                } else {
                    "Save or discard the editor first"
                });
            if resp.clicked() {
                self.open_conflicts();
            }
        }
        ui.add_space(if multi { 4.0 } else { 10.0 });
        let dirty = self.editor_dirty();
        if ui
            .add_enabled(!dirty, Button::new("Combine…"))
            .on_hover_text("Merge two or more config files into one")
            .on_disabled_hover_text("Save or discard the editor first")
            .clicked()
        {
            self.open_combine();
        }
        let n = self.cleanup_total;
        let label = if n > 0 {
            format!("Cleanup…  {n}")
        } else {
            "Cleanup…".to_string()
        };
        if ui
            .add_enabled(!dirty, Button::new(label))
            .on_hover_text(&self.cleanup_summary)
            .on_disabled_hover_text("Save or discard the editor first")
            .clicked()
        {
            self.open_cleanup();
        }
        if multi {
            ui.add_space(10.0);
            ui.heading("Files");
            self.files_list(ui);
        }
    }

    /// The sidebar's Files list: every file in load order with its host
    /// count and `•` while it has unsaved editor text.
    fn files_list(&mut self, ui: &mut Ui) {
        let weak = ui.visuals().weak_text_color();
        for entry in self.ws.load_order.clone() {
            let indent = 12.0 * entry.depth as f32;
            let name = entry
                .path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            ui.horizontal(|ui| {
                ui.add_space(indent);
                match entry.state {
                    FileState::Loaded(i) => {
                        let hosts = self.ws.files[i].config.host_count();
                        let dot = if self.file_dirty(i) { "  •" } else { "" };
                        let selected = self.filters.file == Some(i);
                        let resp = ui
                            .selectable_label(selected, format!("{name}  {hosts}{dot}"))
                            .on_hover_text(self.ws.display(i));
                        if resp.clicked() {
                            self.toggle_file(i);
                        }
                    }
                    FileState::Unreadable(reason) => {
                        ui.label(RichText::new(format!("{name}  cannot read")).color(weak))
                            .on_hover_text(format!(
                                "{} ({reason})",
                                self.ws.display_path(&entry.path)
                            ));
                    }
                }
            });
        }
    }

    fn hosts_tab(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.editor_dirty(), Button::new("Add Host"))
                .clicked()
            {
                self.open_add();
            }
            let resp = ui.add(
                TextEdit::singleline(&mut self.filters.global)
                    .hint_text("Filter all columns")
                    .desired_width(260.0),
            );
            set_label(ui, resp.id, "filter all");
            if self.take_focus_filter() {
                resp.request_focus();
            }
            if self.filters.active() && ui.button("Clear filters").clicked() {
                self.filters.clear();
            }
        });
        ui.add_space(4.0);
        if self.form.is_some() {
            egui::Panel::right("detail")
                .resizable(true)
                .default_size(320.0)
                .show(ui, |ui| self.detail_panel(ui));
        }
        egui::CentralPanel::default_margins().show(ui, |ui| self.table(ui));
    }

    fn table(&mut self, ui: &mut Ui) {
        let visible = self.visible_rows();
        ui.style_mut().interaction.selectable_labels = false;
        let weak = ui.visuals().weak_text_color();
        let mut clicked_header: Option<Column> = None;
        let mut clicked_row: Option<String> = None;
        let sort = self.sort;
        let selected = self.selected.clone();
        let state = &mut self.state;
        let filters = &mut state.filters;
        let ws = &state.ws;
        let columns = Column::shown(ws.is_multi());
        let scrolled = TableBuilder::new(ui)
            .id_salt("hosts")
            .striped(true)
            .sense(Sense::click())
            .columns(
                TableColumn::auto().at_least(70.0).resizable(true),
                columns.len() - 1,
            )
            .column(TableColumn::remainder().at_least(80.0))
            .header(50.0, |mut header| {
                for &column in columns {
                    header.col(|ui| {
                        ui.vertical(|ui| {
                            let arrow = match sort {
                                Some((c, SortDir::Ascending)) if c == column => " ▲",
                                Some((c, SortDir::Descending)) if c == column => " ▼",
                                _ => "",
                            };
                            let label = format!("{}{arrow}", column.title());
                            if ui
                                .add(Button::new(RichText::new(label).strong()).frame(false))
                                .on_hover_text("Sort")
                                .clicked()
                            {
                                clicked_header = Some(column);
                            }
                            let resp = ui.add(
                                TextEdit::singleline(filters.get_mut(column))
                                    .hint_text("filter")
                                    .desired_width(f32::INFINITY),
                            );
                            set_label(ui, resp.id, &format!("filter {}", column.title()));
                        });
                    });
                }
            })
            .body(|mut body| {
                for row in &visible {
                    body.row(22.0, |mut tr| {
                        tr.set_selected(selected.as_deref() == Some(row.name.as_str()));
                        for &column in columns {
                            tr.col(|ui| {
                                if column == Column::Host {
                                    ui.label(&row.name);
                                    if !row.aliases.is_empty() {
                                        ui.label(RichText::new(row.aliases.join(" ")).color(weak));
                                    }
                                    return;
                                }
                                let text = row.display(column);
                                if column == Column::File {
                                    ui.label(text).on_hover_text(ws.display(row.file));
                                    return;
                                }
                                if text.is_empty() {
                                    ui.label(RichText::new("—").color(weak));
                                } else if row.inherited(column) {
                                    ui.label(RichText::new(text).italics().color(weak))
                                        .on_hover_text("inherited from Host * or the environment");
                                } else {
                                    ui.label(text);
                                }
                            });
                        }
                        if tr.response().clicked() {
                            clicked_row = Some(row.name.clone());
                        }
                    });
                }
            });
        self.table_scroll_y = scrolled.state.offset.y;
        if visible.is_empty() {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                if self.rows.is_empty() {
                    ui.label("no hosts yet");
                    if ui
                        .add_enabled(!self.editor_dirty(), Button::new("Add Host…"))
                        .clicked()
                    {
                        self.open_add();
                    }
                } else {
                    ui.label("no hosts match");
                    if ui.button("Clear all filters").clicked() {
                        self.filters.clear();
                    }
                }
            });
        }
        if let Some(column) = clicked_header {
            self.click_header(column);
        }
        if let Some(name) = clicked_row {
            self.select(&name);
        }
    }

    fn detail_panel(&mut self, ui: &mut Ui) {
        let blocked = self.editor_dirty();
        let multi = self.is_multi();
        let section_names = self.section_names();
        let meta = self
            .selected_row()
            .map(|r| r.meta.clone())
            .unwrap_or_default();
        let Some(form) = self.form.as_mut() else {
            return;
        };
        let adding = form.mode == FormMode::Add;
        ui.heading(if adding { "Add host" } else { "Edit host" });
        if !adding && !meta.is_empty() {
            meta_summary(ui, &meta);
        }
        ui.add_space(6.0);
        egui::Grid::new("form")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                field(ui, "Name", &mut form.name, "vps");
                field(ui, "Connection URI", &mut form.uri, "user@host:port");
                field(ui, "Identity file", &mut form.identity, "~/.ssh/id_ed25519");
                field(
                    ui,
                    "Section",
                    &mut form.section,
                    if adding { "catch-all" } else { "" },
                );
            });
        if !section_names.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("sections:").color(ui.visuals().weak_text_color()));
                for s in &section_names {
                    if ui.small_button(s).clicked() {
                        form.section = s.clone();
                    }
                }
            });
        }
        if let Some(err) = &form.error {
            ui.add_space(4.0);
            ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {err}"));
        }
        if blocked {
            ui.add_space(4.0);
            ui.colored_label(
                ui.visuals().warn_fg_color,
                "Save or discard the editor first",
            );
        }
        ui.add_space(8.0);
        let mut save = false;
        let mut cancel = false;
        let mut delete = false;
        let mut clone = false;
        let mut move_to = false;
        let mut show_in_editor = false;
        ui.horizontal(|ui| {
            save = ui.add_enabled(!blocked, Button::new("Save")).clicked();
            cancel = ui.button("Cancel").clicked();
            if multi && !adding {
                show_in_editor = ui
                    .button("Show in Editor")
                    .on_hover_text("Open the file that holds this host at its Host line")
                    .clicked();
            }
        });
        if !adding {
            ui.separator();
            ui.horizontal(|ui| {
                clone = ui.add_enabled(!blocked, Button::new("Clone…")).clicked();
                move_to = ui
                    .add_enabled(!blocked, Button::new("Move to Section…"))
                    .clicked();
                delete = ui.add_enabled(!blocked, Button::new("Delete…")).clicked();
            });
        }
        if save {
            self.save_form();
        }
        if cancel {
            self.close_form();
        }
        if delete {
            self.ask_delete();
        }
        if clone {
            self.ask_clone();
        }
        if show_in_editor {
            if let Some(s) = self.selected.clone() {
                self.open_in_editor(&s);
            }
        }
        if move_to {
            self.ask_move();
        }
        if !adding {
            self.settings_section(ui, blocked);
        }
    }

    /// The All settings section of the detail panel: every keyword the host
    /// can set, grouped, a control per value type (docs/gui.md).
    fn settings_section(&mut self, ui: &mut Ui, blocked: bool) {
        if self.settings.is_none() || self.form.is_none() {
            return;
        }
        ui.separator();
        let mut save = false;
        let mut reset = false;
        let known_tags = self.known_tags();
        egui::CollapsingHeader::new("All settings")
            .id_salt("all-settings")
            .show(ui, |ui| {
                let state = &mut self.state;
                let Some(draft) = state.settings.as_mut() else {
                    return;
                };
                let weak = ui.visuals().weak_text_color();
                let err = ui.visuals().error_fg_color;
                let view = &mut state.settings_view;
                ui.horizontal(|ui| {
                    ui.label("Show");
                    ui.selectable_value(&mut view.all, false, "Filled");
                    ui.selectable_value(&mut view.all, true, "All");
                });
                let shown: Vec<usize> = if view.all {
                    (0..draft.rows.len()).collect()
                } else {
                    draft.filled_rows()
                };
                let mode = if view.all { "all" } else { "filled" };
                egui::ScrollArea::vertical()
                    .id_salt("all-settings-scroll")
                    .max_height(460.0)
                    .show(ui, |ui| {
                        ui.add_enabled_ui(!blocked, |ui| {
                            for group in KeyGroup::ALL {
                                if !shown.iter().any(|&i| draft.rows[i].spec.group == group) {
                                    continue;
                                }
                                egui::CollapsingHeader::new(group.title())
                                    .id_salt(("settings-group", mode, group.title()))
                                    .default_open(!view.all)
                                    .show(ui, |ui| {
                                        settings_group(
                                            ui,
                                            draft,
                                            group,
                                            &shown,
                                            &mut view.focus,
                                            &known_tags,
                                            weak,
                                            err,
                                        );
                                    });
                            }
                        });
                    });
                if !view.all {
                    add_setting(ui, draft, view, blocked, weak, err);
                }
                let changes = draft.changes();
                let pending = changes.as_ref().is_ok_and(|c| !c.is_empty());
                ui.horizontal(|ui| {
                    save = ui
                        .add_enabled(!blocked && pending, Button::new("Save settings"))
                        .clicked();
                    reset = ui
                        .add_enabled(draft.rows.iter().any(|r| r.changed()), Button::new("Reset"))
                        .clicked();
                });
                if let Some(e) = &state.settings_error {
                    ui.colored_label(err, format!("⚠ {e}"));
                }
            });
        if save {
            self.save_settings();
        }
        if reset {
            self.reset_settings();
        }
    }

    fn editor_tab(&mut self, ui: &mut Ui) {
        let current_dirty = self.file_dirty(self.current);
        ui.horizontal(|ui| {
            if self.is_multi() {
                self.file_selector(ui);
                ui.separator();
            }
            if ui.add_enabled(current_dirty, Button::new("Save")).clicked() {
                self.save_editor();
            }
            if ui
                .add_enabled(current_dirty, Button::new("Discard Changes"))
                .clicked()
            {
                self.discard_editor();
            }
            if let Some(err) = &self.editor_error {
                ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {err}"));
            }
        });
        ui.separator();
        let dark = ui.visuals().dark_mode;
        let font = FontId::monospace(13.0);
        let mut layouter = |ui: &Ui, buf: &dyn egui::TextBuffer, _wrap: f32| {
            let mut job = highlight_job(buf.as_str(), dark, font.clone());
            job.wrap.max_width = f32::INFINITY;
            ui.ctx().fonts_mut(|f| f.layout_job(job))
        };
        let goto = self.take_goto_line();
        let current = self.current;
        let salt = self.ws.files[current].path.clone();
        let buffer = &mut self.state.buffers[current];
        let margin = egui::Margin::symmetric(4, 2);
        // Row tops within the text, laid out as the editor lays it out.
        let row_tops: Vec<f32> = layouter(ui, &*buffer, f32::INFINITY)
            .rows
            .iter()
            .map(|r| r.rect().top())
            .collect();
        let mut scroll = egui::ScrollArea::both()
            .id_salt(("editor-scroll", &salt))
            .auto_shrink(false);
        if let Some(&top) = goto.and_then(|line| row_tops.get(line.saturating_sub(1))) {
            scroll = scroll.vertical_scroll_offset(f32::from(margin.top) + top);
        }
        let mut changed = false;
        let editor_id = self.editor_id;
        let mut ghost = None;
        let mut selection = None;
        let mut new_id = None;
        scroll.show(ui, |ui| {
            if let Some(id) = editor_id.filter(|id| ui.memory(|m| m.has_focus(*id))) {
                changed |= complete_in_editor(ui, id, buffer);
            }
            let out = TextEdit::multiline(buffer)
                .id_salt(("editor", &salt))
                .code_editor()
                .margin(margin)
                .desired_width(f32::INFINITY)
                .desired_rows(30)
                .layouter(&mut layouter)
                .show(ui);
            let resp = out.response.clone();
            set_label(ui, resp.id, "config editor");
            new_id = Some(resp.id);
            changed |= resp.changed();
            if let Some(range) = out.cursor_range {
                let (a, b) = (
                    usize::from(range.primary.index),
                    usize::from(range.secondary.index),
                );
                selection = Some((a.min(b), a.max(b)));
                if a == b && resp.has_focus() {
                    if let Some(hint) = completion::ghost(buffer, a) {
                        let at = out.galley.pos_from_cursor(range.primary);
                        ui.painter().text(
                            out.galley_pos + at.right_top().to_vec2(),
                            egui::Align2::LEFT_TOP,
                            &hint,
                            FontId::monospace(13.0),
                            ui.visuals().weak_text_color(),
                        );
                        ghost = Some(hint);
                    }
                }
            }
            // Room below the text for the last row to scroll to the top.
            let last = f32::from(margin.top) + row_tops.last().copied().unwrap_or(0.0);
            ui.add_space((last + ui.clip_rect().height() - resp.rect.height()).max(0.0));
            if let Some(line) = goto {
                let char_index: usize = buffer
                    .split_inclusive('\n')
                    .take(line.saturating_sub(1))
                    .map(|l| l.chars().count())
                    .sum();
                let mut state = TextEdit::load_state(ui.ctx(), resp.id).unwrap_or_default();
                state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(
                        egui::text::CCursor::new(char_index),
                    )));
                TextEdit::store_state(ui.ctx(), resp.id, state);
                resp.request_focus();
            }
        });
        if changed {
            self.editor_edited();
        }
        self.editor_id = new_id;
        self.set_editor_view(selection, ghost);
    }

    /// The popup above the editor that picks the file it shows: every file
    /// in load order, `•` on each with unsaved text; unreadable files are
    /// listed but cannot be picked.
    fn file_selector(&mut self, ui: &mut Ui) {
        let label = |app: &App, i: usize| {
            let dot = if app.file_dirty(i) { " •" } else { "" };
            format!("{}{dot}", app.ws.display(i))
        };
        let l = ui.label("File");
        let mut picked = self.current;
        let resp = egui::ComboBox::from_id_salt("editor-file")
            .selected_text(label(self, self.current))
            .width(320.0)
            .show_ui(ui, |ui| {
                for entry in &self.ws.load_order {
                    match &entry.state {
                        FileState::Loaded(i) => {
                            ui.selectable_value(&mut picked, *i, label(self, *i));
                        }
                        FileState::Unreadable(_) => {
                            ui.add_enabled(
                                false,
                                Button::selectable(
                                    false,
                                    format!("{}  cannot read", self.ws.display_path(&entry.path)),
                                ),
                            );
                        }
                    }
                }
            });
        let resp = resp.response.labelled_by(l.id);
        set_label(ui, resp.id, "editor file");
        if picked != self.current {
            self.select_file(picked);
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        let modal = egui::Modal::new(egui::Id::new("dialog"));
        let mut close = false;
        let shown = dialog.clone();
        let response = modal.show(ctx, |ui| {
            ui.set_max_width(420.0);
            match shown {
                Dialog::ConfirmDelete(name) => {
                    ui.heading(format!("Delete host {name}?"));
                    ui.label("The Host block and the comments directly above it are removed. A backup goes to the config file with a ~ suffix.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let cancel = ui.button("Cancel");
                        if ui.memory(|m| m.focused().is_none()) {
                            cancel.request_focus();
                        }
                        let delete = ui.add(
                            Button::new(RichText::new("Delete").color(Color32::WHITE))
                                .fill(ui.visuals().error_fg_color),
                        );
                        if cancel.clicked() {
                            close = true;
                        }
                        if delete.clicked() {
                            self.confirm_delete();
                            close = true;
                        }
                    });
                }
                Dialog::Clone {
                    source,
                    mut new_name,
                    error,
                } => {
                    ui.heading(format!("Clone {source}"));
                    let l = ui.label("New name");
                    let resp = ui.text_edit_singleline(&mut new_name).labelled_by(l.id);
                    if ui.memory(|m| m.focused().is_none()) {
                        resp.request_focus();
                    }
                    if let Some(e) = &error {
                        ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {e}"));
                    }
                    let mut go = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                        go |= ui.button("Clone").clicked();
                    });
                    self.dialog = Some(Dialog::Clone {
                        source: source.clone(),
                        new_name: new_name.clone(),
                        error,
                    });
                    if go && !close {
                        self.submit_dialog();
                    }
                }
                Dialog::AddSection { mut name, error } => {
                    ui.heading("New section");
                    let l = ui.label("Section name");
                    let resp = ui.text_edit_singleline(&mut name).labelled_by(l.id);
                    if ui.memory(|m| m.focused().is_none()) {
                        resp.request_focus();
                    }
                    if let Some(e) = &error {
                        ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {e}"));
                    }
                    let mut go = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                        go |= ui.button("Add section").clicked();
                    });
                    self.dialog = Some(Dialog::AddSection {
                        name: name.clone(),
                        error,
                    });
                    if go && !close {
                        self.submit_dialog();
                    }
                }
                Dialog::RenameSection {
                    old,
                    file,
                    mut name,
                    error,
                } => {
                    ui.heading(format!("Rename section {old}"));
                    let l = ui.label("New section name");
                    let resp = ui.text_edit_singleline(&mut name).labelled_by(l.id);
                    if ui.memory(|m| m.focused().is_none()) {
                        resp.request_focus();
                    }
                    if let Some(e) = &error {
                        ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {e}"));
                    }
                    let mut go = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                        go |= ui.button("Rename").clicked();
                    });
                    self.dialog = Some(Dialog::RenameSection {
                        old: old.clone(),
                        file,
                        name: name.clone(),
                        error,
                    });
                    if go && !close {
                        self.submit_dialog();
                    }
                }
                Dialog::Move {
                    name,
                    mut section,
                    error,
                } => {
                    ui.heading(format!("Move {name} to section"));
                    let l = ui.label("Section");
                    ui.text_edit_singleline(&mut section).labelled_by(l.id);
                    ui.horizontal_wrapped(|ui| {
                        for s in self.section_names() {
                            if ui.small_button(&s).clicked() {
                                section = s;
                            }
                        }
                    });
                    if let Some(e) = &error {
                        ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {e}"));
                    }
                    let mut go = false;
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                        go = ui.button("Move").clicked();
                    });
                    self.dialog = Some(Dialog::Move {
                        name: name.clone(),
                        section: section.clone(),
                        error,
                    });
                    if go && !close {
                        self.submit_dialog();
                    }
                }
                Dialog::Conflict(op) => {
                    let names = op.hosts().join(", ");
                    ui.heading(format!("{names} changed on disk"));
                    ui.label("The file was edited outside rustorm and reloaded. Overwrite applies your change on top of the reloaded file.");
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                        if ui.button("Overwrite").clicked() {
                            self.submit_dialog();
                            close = true;
                        }
                    });
                }
                Dialog::EditorConflict => {
                    ui.heading("The config file changed on disk");
                    ui.label("Saving replaces the whole file with the editor text. Discard Changes loads the file from disk instead.");
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                        if ui.button("Overwrite").clicked() {
                            self.submit_dialog();
                            close = true;
                        }
                    });
                }
                Dialog::UnsavedClose => {
                    if self.is_multi() {
                        ui.heading(format!(
                            "Save changes to {}?",
                            self.ws.display(self.current)
                        ));
                    } else {
                        ui.heading("Save changes to the config file?");
                    }
                    ui.label("The editor has unsaved changes.");
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                        if ui.button(DISCARD_LABEL).clicked() {
                            self.close_discarding();
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                            close = true;
                        }
                        if ui.button("Save").clicked() {
                            if self.close_saving() {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                            close = true;
                        }
                    });
                }
                Dialog::UnsavedCloseAll(names) => {
                    ui.heading(format!("Save changes to {} files?", names.len()));
                    ui.label("These files have unsaved changes:");
                    for n in &names {
                        ui.label(RichText::new(format!("• {n}")).monospace());
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let cancel = ui.button("Cancel");
                        if ui.memory(|m| m.focused().is_none()) {
                            cancel.request_focus();
                        }
                        if cancel.clicked() {
                            close = true;
                        }
                        if ui.button(DISCARD_ALL_LABEL).clicked() {
                            self.close_discarding();
                            ctx.send_viewport_cmd(ViewportCommand::Close);
                            close = true;
                        }
                        if ui.button("Save All").clicked() {
                            if self.close_saving() {
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                            close = true;
                        }
                    });
                }
            }
        });
        let same = self
            .dialog
            .as_ref()
            .is_some_and(|d| std::mem::discriminant(d) == std::mem::discriminant(&dialog));
        if same && (close || response.should_close()) {
            self.dialog = None;
        }
    }
}

fn set_label(ui: &Ui, id: egui::Id, label: &str) {
    ui.ctx()
        .accesskit_node_builder(id, |b| b.set_label(label.to_string()));
}

fn field(ui: &mut Ui, label: &str, value: &mut String, hint: &str) {
    let l = ui.label(label);
    ui.add(
        TextEdit::singleline(value)
            .hint_text(hint)
            .desired_width(200.0),
    )
    .labelled_by(l.id);
    ui.end_row();
}

fn automatic_probe_controls(ui: &mut Ui, mut enabled: bool, probing: bool) -> Option<bool> {
    ui.horizontal(|ui| {
        let changed = ui
            .checkbox(&mut enabled, "Probe with ssh")
            .on_hover_text(
                "Log in with ssh on open to each definition of the hosts whose values contradict",
            )
            .changed();
        let stop = probing && ui.button("Stop").clicked();
        if stop {
            Some(false)
        } else {
            changed.then_some(enabled)
        }
    })
    .inner
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

/// One group of the All settings section: a row per value, the control
/// fitting the keyword's type, the problem with a value under it.
/// The selected host's metadata under the detail panel's heading: location,
/// tags as chips, note lines (docs/cli.md, Host metadata).
fn meta_summary(ui: &mut Ui, meta: &rustorm_core::HostMeta) {
    let weak = ui.visuals().weak_text_color();
    ui.horizontal_wrapped(|ui| {
        if let Some(l) = &meta.location {
            ui.label(RichText::new("📍").color(weak));
            ui.label(l);
        }
        for t in &meta.tags {
            ui.label(
                RichText::new(t)
                    .small()
                    .background_color(ui.visuals().faint_bg_color),
            );
        }
    });
    for n in &meta.note {
        ui.label(RichText::new(n).color(weak));
    }
}

/// The tags row: one chip per tag with a remove button, a menu of the tags
/// other hosts use, and a field to type new ones (comma-separated).
fn tags_row(ui: &mut Ui, value: &mut String, known: &[String]) {
    let mut tags = rustorm_core::split_tags(value);
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        let mut remove = None;
        for (i, t) in tags.iter().enumerate() {
            if ui
                .small_button(format!("{t} ×"))
                .on_hover_text("Remove tag")
                .clicked()
            {
                remove = Some(i);
            }
        }
        if let Some(i) = remove {
            tags.remove(i);
            changed = true;
        }
        let unused: Vec<&String> = known
            .iter()
            .filter(|k| !tags.iter().any(|t| t.eq_ignore_ascii_case(k)))
            .collect();
        if !unused.is_empty() {
            ui.menu_button("▾", |ui| {
                for k in unused {
                    if ui.button(k).clicked() {
                        tags.push(k.clone());
                        changed = true;
                        ui.close();
                    }
                }
            });
        }
    });
    if changed {
        *value = tags.join(", ");
    }
}

// One row of controls per keyword of the group; the arguments are the
// view state the rows share, which a struct would only rename.
#[allow(clippy::too_many_arguments)]
fn settings_group(
    ui: &mut Ui,
    draft: &mut SettingsDraft,
    group: KeyGroup,
    shown: &[usize],
    focus: &mut Option<usize>,
    known_tags: &[String],
    weak: Color32,
    err: Color32,
) {
    let mut grow = None;
    egui::Grid::new(("settings-grid", group.title()))
        .num_columns(2)
        .min_col_width(190.0)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            for (i, row) in draft.rows.iter_mut().enumerate() {
                if row.spec.group != group || !shown.contains(&i) {
                    continue;
                }
                let key = row.spec.key;
                let label = if row.changed() {
                    RichText::new(format!("{key} •"))
                } else {
                    RichText::new(key)
                };
                ui.label(label);
                let before = row.value.clone();
                if key == "tags" {
                    ui.vertical(|ui| {
                        tags_row(ui, &mut row.value, known_tags);
                        let resp = ui.add(
                            TextEdit::singleline(&mut row.value)
                                .hint_text(RichText::new("prod, austin, db").color(weak))
                                .desired_width(220.0),
                        );
                        set_label(ui, resp.id, key);
                        if *focus == Some(i) {
                            focus_all(ui, &resp, row.value.chars().count());
                            *focus = None;
                        }
                    });
                } else if !row.typed() {
                    let shown = if row.value.is_empty() {
                        match &row.inherited {
                            Some(v) => format!("— ({v} from Host *)"),
                            None => "—".to_string(),
                        }
                    } else {
                        row.value.clone()
                    };
                    let resp = egui::ComboBox::from_id_salt(("setting", i))
                        .width(220.0)
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut row.value, String::new(), "not set");
                            for w in row.choices().unwrap_or_default() {
                                ui.selectable_value(&mut row.value, (*w).to_string(), *w);
                            }
                        });
                    set_label(ui, resp.response.id, key);
                    if *focus == Some(i) {
                        resp.response.scroll_to_me(Some(egui::Align::Center));
                        *focus = None;
                    }
                } else {
                    ui.horizontal(|ui| {
                        let hint = row
                            .inherited
                            .as_ref()
                            .map(|v| format!("{v} (from Host *)"))
                            .unwrap_or_default();
                        let resp = ui.add(
                            TextEdit::singleline(&mut row.value)
                                .hint_text(RichText::new(hint).color(weak))
                                .desired_width(220.0),
                        );
                        set_label(ui, resp.id, key);
                        if *focus == Some(i) {
                            focus_all(ui, &resp, row.value.chars().count());
                            *focus = None;
                        }
                        if let Some(words) = row.choices() {
                            ui.menu_button("▾", |ui| {
                                for w in words {
                                    if ui.button(*w).clicked() {
                                        row.value = (*w).to_string();
                                        ui.close();
                                    }
                                }
                            });
                        }
                        if row.spec.multi && !row.value.is_empty() && ui.small_button("−").clicked()
                        {
                            row.value.clear();
                        }
                    });
                }
                ui.end_row();
                if let Some(p) = row.problem() {
                    ui.label("");
                    ui.colored_label(err, format!("{key} {p}"));
                    ui.end_row();
                }
                if row.value != before {
                    grow = Some(i);
                }
            }
        });
    if let Some(i) = grow {
        draft.grow(i);
    }
}

/// Focuses the text field `resp` with its whole value selected, so typing
/// replaces it.
fn focus_all(ui: &Ui, resp: &egui::Response, len: usize) {
    resp.request_focus();
    resp.scroll_to_me(Some(egui::Align::Center));
    let mut state = TextEdit::load_state(ui.ctx(), resp.id).unwrap_or_default();
    state
        .cursor
        .set_char_range(Some(egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(len),
        )));
    TextEdit::store_state(ui.ctx(), resp.id, state);
}

/// The filled view's Add setting field: typed text is matched against the
/// keywords (see [`SettingsDraft::complete`]) and Tab or Enter adds the
/// first match with its premade value, focused and selected.
fn add_setting(
    ui: &mut Ui,
    draft: &mut SettingsDraft,
    view: &mut SettingsView,
    blocked: bool,
    weak: Color32,
    err: Color32,
) {
    let id = ui.make_persistent_id("settings-add");
    let tab = !blocked
        && ui.memory(|m| m.has_focus(id))
        && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab));
    let mut accept = tab;
    ui.horizontal(|ui| {
        let label = ui.label("Add setting");
        let resp = ui.add_enabled(
            !blocked,
            TextEdit::singleline(&mut view.add)
                .id(id)
                .hint_text("type a keyword")
                .desired_width(200.0),
        );
        resp.clone().labelled_by(label.id);
        set_label(ui, resp.id, "Add setting");
        if resp.changed() {
            view.add_error = None;
        }
        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            accept = true;
        }
    });
    let matches = view.matches(draft);
    if let Some((first, rest)) = matches.split_first() {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(format!("→ {first}")).strong());
            for m in rest.iter().take(6) {
                ui.label(RichText::new(*m).color(weak));
            }
        });
    }
    if let Some(e) = &view.add_error {
        ui.colored_label(err, e.as_str());
    }
    if accept {
        view.accept(draft);
    }
}

/// Keyword completion in the raw editor, before the TextEdit sees this
/// frame's input: Space on a line whose first word has a completion
/// accepts it (keyword, a space and the premade value, selected);
/// Ctrl+Space swaps a yes/no or choice value under the cursor. True when
/// the buffer changed.
fn complete_in_editor(ui: &mut Ui, id: egui::Id, buffer: &mut String) -> bool {
    let Some(mut state) = TextEdit::load_state(ui.ctx(), id) else {
        return false;
    };
    let Some(range) = state.cursor.char_range() else {
        return false;
    };
    let at = usize::from(range.primary.index);
    let select = |state: &mut egui::widgets::text_edit::TextEditState, (a, b): (usize, usize)| {
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(a),
                egui::text::CCursor::new(b),
            )));
    };
    if ui.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Space)) {
        let Some(selection) = completion::swap(buffer, at) else {
            return false;
        };
        select(&mut state, selection);
        TextEdit::store_state(ui.ctx(), id, state);
        return true;
    }
    if range.primary.index != range.secondary.index || completion::ghost(buffer, at).is_none() {
        return false;
    }
    let space = ui.input_mut(|i| {
        let pos = i
            .events
            .iter()
            .position(|e| matches!(e, egui::Event::Text(t) if t == " "));
        pos.map(|p| i.events.remove(p)).is_some()
    });
    if !space {
        return false;
    }
    let Some(selection) = completion::accept(buffer, at) else {
        return false;
    };
    select(&mut state, selection);
    TextEdit::store_state(ui.ctx(), id, state);
    true
}
