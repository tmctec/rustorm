//! [`RustormWindow`]: the whole rustorm window as a gpui view over the
//! toolkit-free [`Model`].
//!
//! Every control reads the model and writes it through its methods; this
//! file only lays out and routes input. Each frame starts in
//! [`RustormWindow::render`] (see [`crate::frame`]).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    canvas, deferred, div, point, prelude::*, px, uniform_list, AnyElement, App, ClickEvent,
    Context, ElementId, Entity, FocusHandle, Focusable, FontWeight, Hsla, MouseButton, Pixels,
    ScrollHandle, SharedString, Subscription, UniformListScrollHandle, Window,
};
use rustorm_core::{FileState, KeyGroup};

use crate::actions::*;
use crate::frame;
use crate::input::{InputEvent, TextInput};
use rustorm_ui::rows::{Column, HostRow, SortDir};
use crate::model::{App as Model, CloseOutcome, Dialog, FormMode, Tab, DISCARD_ALL_LABEL, DISCARD_LABEL};
use crate::theme::Theme;

/// Height of one table row.
pub const ROW_H: f32 = 22.;

/// A panel edge the mouse drags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Edge {
    Sidebar,
    Detail,
}

/// The text under the mouse after a pause on a control.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.global::<Theme>();
        div()
            .max_w(px(420.))
            .px(px(6.))
            .py(px(3.))
            .rounded(px(4.))
            .bg(t.panel)
            .text_color(t.text)
            .text_size(px(12.))
            .border_1()
            .border_color(t.border)
            .child(self.0.clone())
    }
}

/// The rustorm window.
pub struct RustormWindow {
    /// The state every control reads and writes.
    pub model: Model,
    focus: FocusHandle,
    /// Text fields by key (`filter:all`, `form:name`, `settings:3`, ...).
    fields: HashMap<String, Entity<TextInput>>,
    _subscriptions: Vec<Subscription>,
    /// The config editor.
    pub editor: Entity<TextInput>,
    /// The file the editor field shows, and each file's last selection.
    editor_file: usize,
    editor_cursors: HashMap<usize, std::ops::Range<usize>>,
    editor_scroll: ScrollHandle,
    table_scroll: UniformListScrollHandle,
    detail_scroll: ScrollHandle,
    /// The rows the table shows this frame.
    visible: Rc<Vec<HostRow>>,
    /// The open drop-down: a settings row's choices, a tags menu, a word
    /// menu.
    open_menu: Option<String>,
    /// Settings groups opened or closed by hand, by (all, group).
    groups: HashMap<(bool, &'static str), bool>,
    /// Whether All settings is expanded.
    settings_open: bool,
    /// The last title set on the window.
    title: String,
    /// Whether Combine's Merged text is expanded.
    pub(crate) merged_open: bool,
    /// The widths of the sidebar and the detail panel.
    sidebar_w: Pixels,
    detail_w: Pixels,
    /// The panel edge being dragged.
    resizing: Option<Edge>,
    /// Whether a dialog was open on the last frame.
    modal_was_open: bool,
    /// The editor's cursor and text length on the last frame, to scroll
    /// to the cursor when it moves.
    editor_seen: Option<(usize, usize)>,
    /// A field Tab moves on from, and whether Tab goes backwards.
    tab_from: Option<(Option<String>, bool)>,
    /// How many times each tooltip was drawn this frame, for its id.
    tips: std::cell::RefCell<HashMap<String, usize>>,
    /// Keys whose field takes focus on the next frame, with everything
    /// selected when the flag is set.
    focus_next: Option<(String, bool)>,
    /// Field keys built this frame, in Tab order; fields not built are
    /// dropped.
    built: Vec<String>,
    /// The test selectors drawn this frame (debug builds only).
    drawn: std::cell::RefCell<HashSet<String>>,
}

impl RustormWindow {
    /// The window over `model`.
    pub fn new(mut model: Model, window: &mut Window, cx: &mut Context<Self>) -> RustormWindow {
        // Probe threads wake the window through a channel; each wake polls
        // the open dialog and redraws.
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<()>();
        model.wake = Some(std::sync::Arc::new(move || {
            let _ = tx.unbounded_send(());
        }));
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while rx.next().await.is_some() {
                while rx.try_recv().is_ok() {}
                let alive = this.update(cx, |w, cx| {
                    w.model.poll_probes();
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let editor = cx.new(TextInput::code);
        let sub = cx.subscribe(&editor, |this: &mut Self, input, ev: &InputEvent, cx| {
            if *ev == InputEvent::Changed {
                let text = input.read(cx).text().to_string();
                this.model.set_editor_text(text);
                this.model.editor_edited();
                cx.notify();
            }
        });
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            cx.set_global(Theme::for_appearance(window.appearance()));
            cx.notify();
        });
        let focus = cx.focus_handle();
        window.focus(&focus);
        let close_view = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            close_view
                .update(cx, |this, cx| {
                    let out = this.model.close();
                    cx.notify();
                    out == CloseOutcome::Close
                })
                .unwrap_or(true)
        });
        RustormWindow {
            model,
            focus,
            fields: HashMap::new(),
            _subscriptions: vec![sub, appearance],
            editor,
            editor_file: usize::MAX,
            editor_cursors: HashMap::new(),
            editor_scroll: ScrollHandle::new(),
            table_scroll: UniformListScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            visible: Rc::new(Vec::new()),
            open_menu: None,
            groups: HashMap::new(),
            settings_open: false,
            title: String::new(),
            merged_open: true,
            sidebar_w: px(190.),
            detail_w: px(340.),
            resizing: None,
            modal_was_open: false,
            editor_seen: None,
            tab_from: None,
            tips: Default::default(),
            focus_next: None,
            built: Vec::new(),
            drawn: Default::default(),
        }
    }

    // ----- text fields ---------------------------------------------------

    /// The field `key`, created on first use, showing `value`.
    pub(crate) fn field(
        &mut self,
        key: &str,
        placeholder: &str,
        value: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Entity<TextInput> {
        self.built.push(key.to_string());
        let entity = match self.fields.get(key) {
            Some(e) => e.clone(),
            None => {
                let placeholder = placeholder.to_string();
                let e = cx.new(|cx| TextInput::new(cx, placeholder));
                let k = key.to_string();
                cx.subscribe(&e, move |this: &mut Self, input, ev: &InputEvent, cx| {
                    let text = input.read(cx).text().to_string();
                    this.on_field(&k, &text, *ev, cx);
                    cx.notify();
                })
                .detach();
                self.fields.insert(key.to_string(), e.clone());
                e
            }
        };
        entity.update(cx, |i, cx| {
            i.enabled = enabled;
            i.set_text(value, cx);
        });
        entity
    }

    /// The editor's vertical scroll offset: 0 at the top, negative below.
    pub fn editor_scroll_y(&self) -> Pixels {
        self.editor_scroll.offset().y
    }

    /// How far down the host table is scrolled.
    pub fn table_scroll_y(&self) -> Pixels {
        -self.table_scroll.0.borrow().base_handle.offset().y
    }

    /// The field `key` if it was built.
    pub fn field_entity(&self, key: &str) -> Option<Entity<TextInput>> {
        self.fields.get(key).cloned()
    }

    fn on_field(&mut self, key: &str, text: &str, ev: InputEvent, cx: &mut Context<Self>) {
        match ev {
            InputEvent::Changed => self.field_changed(key, text),
            InputEvent::Submit => self.field_submit(key, text, cx),
            InputEvent::Tab => {
                if key == "settings:add" {
                    self.accept_setting();
                } else {
                    self.tab_from = Some((Some(key.to_string()), false));
                }
            }
            InputEvent::BackTab => self.tab_from = Some((Some(key.to_string()), true)),
            InputEvent::Cancel => {}
        }
    }

    fn field_changed(&mut self, key: &str, text: &str) {
        let m = &mut self.model;
        if key == "filter:all" {
            m.filters.global = text.to_string();
        } else if let Some(col) = key.strip_prefix("filter:") {
            if let Some(c) = Column::ALL.iter().find(|c| c.title() == col) {
                *m.filters.get_mut(*c) = text.to_string();
            }
        } else if let Some(f) = key.strip_prefix("form:") {
            if let Some(form) = m.form_mut() {
                match f {
                    "name" => form.name = text.to_string(),
                    "uri" => form.uri = text.to_string(),
                    "identity" => form.identity = text.to_string(),
                    "section" => form.section = text.to_string(),
                    _ => {}
                }
            }
        } else if key == "dialog" {
            match m.dialog_mut() {
                Some(Dialog::Clone { new_name, .. }) => *new_name = text.to_string(),
                Some(Dialog::AddSection { name, .. }) => *name = text.to_string(),
                Some(Dialog::RenameSection { name, .. }) => *name = text.to_string(),
                Some(Dialog::Move { section, .. }) => *section = text.to_string(),
                _ => {}
            }
        } else if key == "settings:add" {
            m.set_settings_add_text(text);
        } else if let Some(i) = key.strip_prefix("settings:").and_then(|i| i.parse().ok()) {
            m.set_setting(i, text);
        } else if key == "combine:path" {
            if let Some(v) = &mut m.combine {
                *v.path_entry_mut() = text.to_string();
            }
        } else if let Some(i) = key
            .strip_prefix("combine:section:")
            .and_then(|i| i.parse().ok())
        {
            m.combine_set_section(i, text);
        } else if key == "combine:output" {
            m.combine_set_output(Some(text));
        }
    }

    fn field_submit(&mut self, key: &str, text: &str, cx: &mut Context<Self>) {
        match key {
            "dialog" => {
                self.model.submit_dialog();
            }
            "settings:add" => self.accept_setting(),
            "combine:path" => {
                self.model.combine_add_path(text);
            }
            _ => {}
        }
        let _ = cx;
    }

    fn accept_setting(&mut self) {
        if let Some(i) = self.model.settings_add_accept() {
            self.settings_open = true;
            self.focus_next = Some((format!("settings:{i}"), true));
        }
    }

    // ----- actions ---------------------------------------------------------

    fn act(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Model)) {
        f(&mut self.model);
        cx.notify();
    }

    fn on_add_host(&mut self, _: &AddHost, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.open_add());
        self.focus_next = Some(("form:name".into(), false));
    }

    fn on_save(&mut self, _: &Save, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| {
            m.save_current();
        });
    }

    fn on_discard(&mut self, _: &DiscardChanges, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.discard_editor());
    }

    fn on_reload(&mut self, _: &ReloadFromDisk, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.discard_editor());
    }

    fn on_combine(&mut self, _: &CombineFiles, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.open_combine());
    }

    fn on_quit(&mut self, _: &Quit, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.request_close());
    }

    fn on_delete(&mut self, _: &DeleteHost, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.ask_delete());
    }

    fn on_clone(&mut self, _: &CloneHost, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.ask_clone());
        self.focus_next = Some(("dialog".into(), false));
    }

    fn on_find(&mut self, _: &Find, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.find());
    }

    fn on_cleanup(&mut self, _: &CleanUpDuplicates, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.open_cleanup());
    }

    fn on_conflicts(&mut self, _: &Conflicts, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.open_conflicts());
    }

    fn on_hosts(&mut self, _: &ShowHosts, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.tab = Tab::Hosts);
    }

    fn on_editor(&mut self, _: &ShowEditor, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |m| m.tab = Tab::Editor);
    }

    fn on_cancel(&mut self, _: &Cancel, window: &mut Window, cx: &mut Context<Self>) {
        if self.open_menu.take().is_some() {
            cx.notify();
            return;
        }
        let typing = !self.focus.is_focused(window);
        if self.model.dialog().is_some() {
            self.model.close_dialog();
        } else if self.model.cleanup().is_some() {
            self.model.close_cleanup();
        } else if self.model.combine().is_some() {
            self.model.close_combine();
        } else if self.model.conflicts().is_some() {
            self.model.conflict_action(crate::model::ConflictAction::Close);
        } else if !typing && self.model.tab == Tab::Hosts {
            self.model.close_form();
        } else if typing {
            window.focus(&self.focus);
        }
        cx.notify();
    }

    fn on_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        if self.model.tab == Tab::Hosts && !self.model.modal_open() {
            self.act(cx, |m| m.step_selection(1));
            self.scroll_to_selected();
        }
    }

    fn on_previous(&mut self, _: &SelectPrevious, _: &mut Window, cx: &mut Context<Self>) {
        if self.model.tab == Tab::Hosts && !self.model.modal_open() {
            self.act(cx, |m| m.step_selection(-1));
            self.scroll_to_selected();
        }
    }

    /// Return with no field focused: an alert's default button, Cancel.
    fn on_confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.model.dialog(),
            Some(Dialog::ConfirmDelete(_) | Dialog::UnsavedCloseAll(_))
        ) {
            self.act(cx, |m| m.close_dialog());
        }
    }

    fn on_next_field(&mut self, _: &NextField, _: &mut Window, cx: &mut Context<Self>) {
        self.tab_from = Some((None, false));
        cx.notify();
    }

    /// Moves focus for a Tab pressed since the last frame: through the
    /// enabled fields in drawing order, only the dialog's while one is open.
    fn follow_tab(&mut self, cx: &mut Context<Self>) {
        let Some((from, back)) = self.tab_from.take() else {
            return;
        };
        let modal = self.model.modal_open();
        let keys: Vec<&String> = self
            .built
            .iter()
            .filter(|k| (*k == "dialog" || k.starts_with("combine:")) == modal)
            .filter(|k| self.fields.get(*k).is_some_and(|f| f.read(cx).enabled))
            .collect();
        if keys.is_empty() {
            return;
        }
        let at = from.and_then(|f| keys.iter().position(|k| **k == f));
        let next = match (at, back) {
            (Some(i), false) => (i + 1) % keys.len(),
            (Some(i), true) => (i + keys.len() - 1) % keys.len(),
            (None, _) => 0,
        };
        self.focus_next = Some((keys[next].clone(), true));
    }

    fn scroll_to_selected(&mut self) {
        let names = self.model.visible_names();
        if let Some(i) = self.model.selected().and_then(|s| names.iter().position(|n| n == s)) {
            self.table_scroll.scroll_to_item(i, gpui::ScrollStrategy::Center);
        }
    }

    /// Handles a close the model asked for (Quit, the alert's buttons).
    fn follow_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.close_pending() {
            self.model.close();
        }
        if self.model.is_closing() {
            window.remove_window();
            cx.quit();
        }
    }

    // ----- layout ------------------------------------------------------------

    /// Tags an element for tests: records `selector` as drawn this frame
    /// and returns it for `debug_selector`. A no-op in release builds.
    pub(crate) fn sel(&self, selector: String) -> impl FnOnce() -> String {
        #[cfg(debug_assertions)]
        self.drawn.borrow_mut().insert(selector.clone());
        move || selector
    }

    /// True when the last frame drew an element tagged `selector`.
    pub fn drawn(&self, selector: &str) -> bool {
        self.drawn.borrow().contains(selector)
    }

    /// Every selector the last frame drew.
    pub fn drawn_all(&self) -> Vec<String> {
        let mut v: Vec<String> = self.drawn.borrow().iter().cloned().collect();
        v.sort();
        v
    }

    fn theme(cx: &App) -> Theme {
        cx.global::<Theme>().clone()
    }

    /// `el` with `text` shown while the mouse rests on it.
    pub(crate) fn tip(&self, text: impl Into<SharedString>, el: impl IntoElement) -> AnyElement {
        let text: SharedString = text.into();
        if text.is_empty() {
            return el.into_any_element();
        }
        let n = {
            let mut tips = self.tips.borrow_mut();
            let n = tips.entry(text.to_string()).or_insert(0);
            *n += 1;
            *n
        };
        let _ = self.sel(format!("tip:{text}"));
        div()
            .id(ElementId::Name(format!("tip-{n}-{text}").into()))
            .tooltip(move |_, cx| cx.new(|_| Tip(text.clone())).into())
            .child(el)
            .into_any_element()
    }

    /// The strip between two panels that drags `edge`.
    fn resize_handle(&self, edge: Edge, cx: &mut Context<Self>) -> AnyElement {
        let name = match edge {
            Edge::Sidebar => "resize:sidebar",
            Edge::Detail => "resize:detail",
        };
        div()
            .id(name)
            .debug_selector(self.sel(name.into()))
            .w(px(5.))
            .h_full()
            .flex_none()
            .cursor_col_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.resizing = Some(edge);
                    cx.stop_propagation();
                }),
            )
            .into_any_element()
    }

    fn on_mouse_move(&mut self, e: &gpui::MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edge) = self.resizing else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            self.resizing = None;
            return;
        }
        match edge {
            Edge::Sidebar => self.sidebar_w = e.position.x.clamp(px(140.), px(480.)),
            Edge::Detail => {
                self.detail_w = (window.viewport_size().width - e.position.x).clamp(px(260.), px(700.));
            }
        }
        cx.notify();
    }

    /// A push button; `on` runs on click while `enabled`.
    pub(crate) fn button(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        enabled: bool,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = Self::theme(cx);
        let id: SharedString = id.into();
        let label: SharedString = label.into();
        let sel = format!("button:{id}");
        div()
            .id(ElementId::Name(id))
            .debug_selector(self.sel(sel))
            .px(px(8.))
            .py(px(2.))
            .rounded(px(4.))
            .border_1()
            .border_color(t.border)
            .bg(t.button)
            .text_color(if enabled { t.text } else { t.weak })
            .when(enabled, |b| {
                b.cursor_pointer()
                    .hover(|s| s.bg(t.button_hover))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        on(this, window, cx);
                        this.follow_close(window, cx);
                        cx.notify();
                    }))
            })
            .child(label)
            .into_any_element()
    }

    /// A selectable row of the sidebar or a list.
    pub(crate) fn selectable(
        &self,
        id: impl Into<SharedString>,
        selected: bool,
        content: impl IntoElement,
        cx: &mut Context<Self>,
        on: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let t = Self::theme(cx);
        let id: SharedString = id.into();
        let sel = format!("item:{id}");
        div()
            .id(ElementId::Name(id))
            .debug_selector(self.sel(sel))
            .px(px(6.))
            .py(px(1.))
            .rounded(px(3.))
            .cursor_pointer()
            .when(selected, |d| d.bg(t.selected))
            .when(!selected, |d| d.hover(|s| s.bg(t.button_hover)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                on(this, window, cx);
                cx.notify();
            }))
            .child(content)
            .into_any_element()
    }

    /// Text tagged for tests: `selector` names it in the rendered frame.
    pub(crate) fn tagged(&self, selector: String, text: impl Into<SharedString>, color: Hsla) -> AnyElement {
        div()
            .debug_selector(self.sel(selector))
            .text_color(color)
            .child(text.into())
            .into_any_element()
    }

    fn sidebar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Self::theme(cx);
        let multi = self.model.is_multi();
        let dirty = self.model.editor_dirty();
        let total = self.model.rows().len();
        let all_selected = self.model.filters.sidebar.is_none() && self.model.filters.file.is_none();
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .w(self.sidebar_w)
            .flex_none()
            .h_full()
            .p(px(8.))
            .bg(t.panel)
            .border_r_1()
            .border_color(t.border)
            .id("sidebar")
            .overflow_y_scroll()
            .child(div().text_size(px(16.)).font_weight(FontWeight::BOLD).child("Sections"));
        let all_label = format!("All hosts  {total}");
        col = col.child(self.selectable(
            "all-hosts",
            all_selected,
            self.tagged(format!("sidebar:{all_label}"), all_label.clone(), t.text),
            cx,
            |this, _, _| this.model.show_all_hosts(),
        ));
        let sections = self.model.file_sections().to_vec();
        for s in &sections {
            let file = multi.then_some(s.index);
            let selected = self.model.filters.sidebar.as_deref() == Some(s.name.as_str())
                && self.model.filters.section_file == file;
            let text = if s.catch_all {
                format!("{}  {}  (catch-all)", s.name, s.hosts)
            } else {
                format!("{}  {}", s.name, s.hosts)
            };
            let shared = multi
                && sections
                    .iter()
                    .any(|o| o.index != s.index && o.name.eq_ignore_ascii_case(&s.name));
            let mut content = div().flex().flex_row().gap(px(6.)).child(self.tagged(
                format!("sidebar:{text}"),
                text.clone(),
                t.text,
            ));
            if shared {
                content = content.child(div().text_color(t.weak).child(self.model.workspace().file_name(s.index)));
            }
            let name = s.name.clone();
            let row = self.selectable(
                format!("section-{}-{}", s.index, s.name),
                selected,
                content,
                cx,
                move |this, _, _| this.model.toggle_section(&name, file),
            );
            let path = if multi { self.model.workspace().display(s.index) } else { String::new() };
            col = col.child(self.tip(path, row));
        }
        let picked = self.model.filters.sidebar.is_some();
        let rename = self.button("Rename section…", "Rename section…", picked && !dirty, cx, |this, _, _| {
            this.model.ask_rename_section();
            this.focus_next = Some(("dialog".into(), true));
        });
        let unsaved = "Save or discard the editor first";
        col = col
            .child(div().h(px(6.)))
            .child(self.button("New section…", "New section…", !dirty, cx, |this, _, _| {
                this.model.ask_add_section();
                this.focus_next = Some(("dialog".into(), false));
            }))
            .child(self.tip(if picked { "" } else { "Select a section first" }, rename));
        if multi {
            let n = self.model.conflict_count();
            let label = if n > 0 { format!("Conflicts…  {n}") } else { "Conflicts…".to_string() };
            let tip = if n == 0 {
                "No host is defined in two files".to_string()
            } else if dirty {
                unsaved.to_string()
            } else {
                self.model.conflict_summary().to_string()
            };
            let button = self.button("Conflicts…", label, n > 0 && !dirty, cx, |this, _, _| this.model.open_conflicts());
            col = col.child(div().h(px(10.))).child(self.tip(tip, button));
        }
        col = col.child(div().h(px(if multi { 4. } else { 10. })));
        let button = self.button("Combine…", "Combine…", !dirty, cx, |this, _, _| this.model.open_combine());
        col = col.child(self.tip(if dirty { unsaved } else { "Merge two or more config files into one" }, button));
        let n = self.model.cleanup_count();
        let label = if n > 0 { format!("Cleanup…  {n}") } else { "Cleanup…".to_string() };
        let button = self.button("Cleanup…", label, !dirty, cx, |this, _, _| this.model.open_cleanup());
        let tip = if dirty { unsaved.to_string() } else { self.model.cleanup_summary().to_string() };
        col = col.child(self.tip(tip, button));
        if multi {
            col = col
                .child(div().h(px(10.)))
                .child(div().text_size(px(16.)).font_weight(FontWeight::BOLD).child("Files"));
            let ws = self.model.workspace();
            let entries: Vec<_> = ws.load_order.clone();
            for entry in entries {
                let name = entry
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                let indent = px(12. * entry.depth as f32);
                match entry.state {
                    FileState::Loaded(i) => {
                        let hosts = self.model.workspace().files[i].config.host_count();
                        let dot = if self.model.file_dirty(i) { "  •" } else { "" };
                        let text = format!("{name}  {hosts}{dot}");
                        let selected = self.model.filters.file == Some(i);
                        let item = self.selectable(
                            format!("file-{i}"),
                            selected,
                            self.tagged(format!("file:{text}"), text.clone(), t.text),
                            cx,
                            move |this, _, _| this.model.toggle_file(i),
                        );
                        let path = self.model.workspace().display(i);
                        col = col.child(div().pl(indent).child(self.tip(path, item)));
                    }
                    FileState::Unreadable(reason) => {
                        let text = format!("{name}  cannot read");
                        let tip = format!("{} ({reason})", self.model.workspace().display_path(&entry.path));
                        let label = self.tagged(format!("file:{text}"), text, t.weak);
                        col = col.child(div().pl(indent).child(self.tip(tip, label)));
                    }
                }
            }
        }
        col.into_any_element()
    }

    fn tabs(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Self::theme(cx);
        let tab = self.model.tab;
        let mut row = div().flex().flex_row().gap(px(4.)).px(px(8.)).py(px(4.)).border_b_1().border_color(t.border);
        for (label, which) in [("Hosts", Tab::Hosts), ("Editor", Tab::Editor)] {
            row = row.child(self.selectable(
                format!("tab-{label}"),
                tab == which,
                div().child(label),
                cx,
                move |this, _, _| this.model.tab = which,
            ));
        }
        row.into_any_element()
    }

    fn column_width(column: Column) -> Pixels {
        px(match column {
            Column::File => 90.,
            Column::Section => 110.,
            Column::Host => 170.,
            Column::User => 100.,
            Column::HostName => 160.,
            Column::Port => 60.,
            Column::Proxy => 130.,
            Column::Jump => 130.,
        })
    }

    fn hosts_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let _t = Self::theme(cx);
        let dirty = self.model.editor_dirty();
        let global = self.model.filters.global.clone();
        let filter_all = self.field("filter:all", "Filter all columns", &global, true, cx);
        if self.model.take_focus_filter() {
            window.focus(&filter_all.focus_handle(cx));
        }
        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(4.))
            .child(self.button("Add Host", "Add Host", !dirty, cx, |this, _, _| {
                this.model.open_add();
                this.focus_next = Some(("form:name".into(), false));
            }))
            .child(div().w(px(260.)).debug_selector(self.sel("field:filter all".into())).child(filter_all));
        if self.model.filters.active() {
            bar = bar.child(self.button("Clear filters", "Clear filters", true, cx, |this, _, _| this.model.filters.clear()));
        }
        let body = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .child(self.table(cx))
            .when(self.model.form().is_some(), |d| {
                d.child(self.resize_handle(Edge::Detail, cx)).child(self.detail_panel(cx))
            });
        div().flex().flex_col().size_full().child(bar).child(body).into_any_element()
    }

    fn table(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Self::theme(cx);
        let multi = self.model.is_multi();
        let columns: &'static [Column] = Column::shown(multi);
        let sort = self.model.sort;
        let mut header = div().flex().flex_row().border_b_1().border_color(t.border).py(px(2.));
        for &column in columns {
            let arrow = match sort {
                Some((c, SortDir::Ascending)) if c == column => " ▲",
                Some((c, SortDir::Descending)) if c == column => " ▼",
                _ => "",
            };
            let title = format!("{}{arrow}", column.title());
            let value = self.model.filters.get(column).to_string();
            let key = format!("filter:{}", column.title());
            let input = self.field(&key, "filter", &value, true, cx);
            let sel = format!("header:{}", column.title());
            let fsel = format!("field:filter {}", column.title());
            let cell = div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .px(px(4.))
                .when(column == Column::Jump, |d| d.flex_1().min_w(Self::column_width(column)))
                .when(column != Column::Jump, |d| d.w(Self::column_width(column)))
                .child(
                    div()
                        .id(ElementId::Name(format!("header-{}", column.title()).into()))
                        .debug_selector(self.sel(sel))
                        .font_weight(FontWeight::BOLD)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.model.click_header(column);
                            cx.notify();
                        }))
                        .child(title),
                )
                .child(div().debug_selector(self.sel(fsel)).child(input));
            header = header.child(cell);
        }
        let visible = self.visible.clone();
        let count = visible.len();
        let list = uniform_list(
            "hosts",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let t = Self::theme(cx);
                let rows = this.visible.clone();
                let selected = this.model.selected().map(str::to_string);
                let multi = this.model.is_multi();
                let columns: &'static [Column] = Column::shown(multi);
                range
                    .map(|ix| {
                        let row = &rows[ix];
                        let is_sel = selected.as_deref() == Some(row.name.as_str());
                        let mut tr = div()
                            .id(ix)
                            .w_full()
                            .flex()
                            .flex_row()
                            .h(px(ROW_H))
                            .items_center()
                            .cursor_pointer()
                            .when(ix % 2 == 1, |d| d.bg(t.stripe))
                            .when(is_sel, |d| d.bg(t.selected));
                        let name = row.name.clone();
                        let sel = format!("row:{}", row.name);
                        let _ = this.sel(format!("rowix:{ix:06}:{}", row.name));
                        tr = tr.debug_selector(this.sel(sel)).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.model.select(&name);
                                cx.notify();
                            },
                        ));
                        for &column in columns {
                            let cell = div()
                                .px(px(4.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .when(column == Column::Jump, |d| d.flex_1().min_w(Self::column_width(column)))
                                .when(column != Column::Jump, |d| d.w(Self::column_width(column)));
                            let cell = if column == Column::Host {
                                let mut c = cell.flex().flex_row().gap(px(4.)).child(row.name.clone());
                                if !row.aliases.is_empty() {
                                    c = c.child(div().text_color(t.weak).child(row.aliases.join(" ")));
                                }
                                c
                            } else {
                                let text = row.display(column);
                                let csel = format!("cell:{}:{}", row.name, column.title());
                                if text.is_empty() {
                                    cell.text_color(t.weak).child("—")
                                } else if column != Column::File && row.inherited(column) {
                                    let isel = format!("inherited:{}:{}", row.name, column.title());
                                    cell.italic()
                                        .text_color(t.weak)
                                        .debug_selector(this.sel(isel))
                                        .child(this.tip("inherited from Host * or the environment", text))
                                } else if column == Column::File {
                                    let path = this.model.workspace().display(row.file);
                                    cell.debug_selector(this.sel(csel)).child(this.tip(path, text))
                                } else {
                                    cell.debug_selector(this.sel(csel)).child(text)
                                }
                            };
                            tr = tr.child(cell);
                        }
                        tr
                    })
                    .collect()
            }),
        )
        .track_scroll(self.table_scroll.clone())
        .flex_1();
        let mut table = div().flex().flex_col().flex_1().min_w_0().h_full().child(header);
        if count == 0 {
            let empty = if self.model.rows().is_empty() {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .pt(px(12.))
                    .child(self.tagged("empty:no hosts yet".into(), "no hosts yet", t.text))
                    .child(self.button("Add Host… empty", "Add Host…", !self.model.editor_dirty(), cx, |this, _, _| {
                        this.model.open_add();
                    }))
            } else {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(6.))
                    .pt(px(12.))
                    .child(self.tagged("empty:no hosts match".into(), "no hosts match", t.text))
                    .child(self.button("Clear all filters", "Clear all filters", true, cx, |this, _, _| {
                        this.model.filters.clear()
                    }))
            };
            table = table.child(empty);
        } else {
            table = table.child(list);
        }
        table.into_any_element()
    }

    fn detail_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Self::theme(cx);
        let blocked = self.model.editor_dirty();
        let multi = self.model.is_multi();
        let Some(form) = self.model.form().cloned() else {
            return div().into_any_element();
        };
        let adding = form.mode == FormMode::Add;
        let meta = if adding {
            Default::default()
        } else {
            self.model.selected_row().map(|r| r.meta.clone()).unwrap_or_default()
        };
        let mut panel = div()
            .id("detail")
            .track_scroll(&self.detail_scroll)
            .overflow_y_scroll()
            .w(self.detail_w)
            .flex_none()
            .h_full()
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .border_l_1()
            .border_color(t.border)
            .child(
                div()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child(if adding { "Add host" } else { "Edit host" }),
            );
        if !adding && !meta.is_empty() {
            let mut line = div().flex().flex_row().flex_wrap().gap(px(4.));
            if let Some(l) = &meta.location {
                line = line.child(div().text_color(t.weak).child("📍")).child(self.tagged(format!("meta:location:{l}"), l.clone(), t.text));
            }
            for tag in &meta.tags {
                line = line.child(
                    div().px(px(4.)).rounded(px(3.)).bg(t.stripe).text_size(px(11.)).child(self.tagged(format!("meta:tag:{tag}"), tag.clone(), t.text)),
                );
            }
            panel = panel.child(line);
            for n in &meta.note {
                panel = panel.child(self.tagged(format!("meta:note:{n}"), n.clone(), t.weak));
            }
        }
        let fields = [
            ("Name", "name", form.name.clone(), "vps"),
            ("Connection URI", "uri", form.uri.clone(), "user@host:port"),
            ("Identity file", "identity", form.identity.clone(), "~/.ssh/id_ed25519"),
            ("Section", "section", form.section.clone(), if adding { "catch-all" } else { "" }),
        ];
        for (label, key, value, hint) in fields {
            let input = self.field(&format!("form:{key}"), hint, &value, true, cx);
            let sel = format!("field:{label}");
            panel = panel.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(110.)).child(label))
                    .child(div().flex_1().debug_selector(self.sel(sel)).child(input)),
            );
        }
        let names = self.model.section_names();
        if !names.is_empty() {
            let mut row = div().flex().flex_row().flex_wrap().gap(px(4.)).child(div().text_color(t.weak).child("sections:"));
            for s in names {
                let name = s.clone();
                row = row.child(self.button(format!("section-pick-{s}"), s, true, cx, move |this, _, _| {
                    if let Some(f) = this.model.form_mut() {
                        f.section = name.clone();
                    }
                }));
            }
            panel = panel.child(row);
        }
        if let Some(err) = &form.error {
            panel = panel.child(self.tagged(format!("form-error:{err}"), format!("⚠ {err}"), t.error));
        }
        if blocked {
            panel = panel.child(self.tagged("form:blocked".into(), "Save or discard the editor first", t.warn));
        }
        let mut actions = div().flex().flex_row().gap(px(6.)).child(self.button("Save", "Save", !blocked, cx, |this, _, _| {
            this.model.save_form();
        }));
        actions = actions.child(self.button("Cancel", "Cancel", true, cx, |this, _, _| this.model.close_form()));
        if multi && !adding {
            let button = self.button("Show in Editor", "Show in Editor", true, cx, |this, _, _| {
                if let Some(s) = this.model.selected().map(str::to_string) {
                    this.model.open_in_editor(&s);
                }
            });
            actions = actions.child(self.tip("Open the file that holds this host at its Host line", button));
        }
        panel = panel.child(actions);
        if !adding {
            panel = panel.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.))
                    .pt(px(4.))
                    .border_t_1()
                    .border_color(t.border)
                    .child(self.button("Clone…", "Clone…", !blocked, cx, |this, _, _| {
                        this.model.ask_clone();
                        this.focus_next = Some(("dialog".into(), false));
                    }))
                    .child(self.button("Move to Section…", "Move to Section…", !blocked, cx, |this, _, _| {
                        this.model.ask_move();
                        this.focus_next = Some(("dialog".into(), false));
                    }))
                    .child(self.button("Delete…", "Delete…", !blocked, cx, |this, _, _| this.model.ask_delete())),
            );
            if self.model.settings().is_some() {
                panel = panel.child(self.settings_section(blocked, cx));
            }
        }
        panel.into_any_element()
    }

    fn settings_section(&mut self, blocked: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = Self::theme(cx);
        let open = self.settings_open;
        let mut sec = div().flex().flex_col().gap(px(4.)).pt(px(4.)).border_t_1().border_color(t.border).child(
            div()
                .id("all-settings")
                .debug_selector(self.sel("button:All settings".into()))
                .cursor_pointer()
                .font_weight(FontWeight::BOLD)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.settings_open = !this.settings_open;
                    cx.notify();
                }))
                .child(if open { "▾ All settings" } else { "▸ All settings" }),
        );
        if !open {
            return sec.into_any_element();
        }
        let all = self.model.settings_show_all();
        sec = sec.child(
            div()
                .flex()
                .flex_row()
                .gap(px(4.))
                .items_center()
                .child("Show")
                .child(self.selectable("show-filled", !all, div().child("Filled"), cx, |this, _, _| this.model.set_settings_show_all(false)))
                .child(self.selectable("show-all", all, div().child("All"), cx, |this, _, _| this.model.set_settings_show_all(true))),
        );
        let shown = self.model.settings_shown_rows();
        let focus = self.model.take_settings_focus();
        if let Some(i) = focus {
            self.focus_next = Some((format!("settings:{i}"), true));
        }
        let known_tags = self.model.known_tags();
        for group in KeyGroup::ALL {
            let rows: Vec<usize> = {
                let d = self.model.settings().unwrap();
                shown.iter().copied().filter(|&i| d.rows[i].spec.group == group).collect()
            };
            if rows.is_empty() {
                continue;
            }
            let title = group.title();
            let gopen = *self.groups.get(&(all, title)).unwrap_or(&!all);
            let gsel = format!("group:{title}");
            sec = sec.child(
                div()
                    .id(ElementId::Name(format!("group-{title}").into()))
                    .debug_selector(self.sel(gsel))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let cur = *this.groups.get(&(all, title)).unwrap_or(&!all);
                        this.groups.insert((all, title), !cur);
                        cx.notify();
                    }))
                    .child(format!("{} {title}", if gopen { "▾" } else { "▸" })),
            );
            if !gopen {
                continue;
            }
            for i in rows {
                sec = sec.child(self.setting_row(i, blocked, &known_tags, cx));
            }
        }
        if !all {
            let add = self.model.settings_add_text().to_string();
            let input = self.field("settings:add", "type a keyword", &add, !blocked, cx);
            sec = sec.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(90.)).child("Add setting"))
                    .child(div().flex_1().debug_selector(self.sel("field:Add setting".into())).child(input)),
            );
            let matches = self.model.settings_add_matches();
            if let Some((first, rest)) = matches.split_first() {
                let mut line = div().flex().flex_row().flex_wrap().gap(px(6.)).child(
                    div().font_weight(FontWeight::BOLD).child(self.tagged(format!("add-first:{first}"), format!("→ {first}"), t.text)),
                );
                for m in rest.iter().take(6) {
                    line = line.child(div().text_color(t.weak).child(*m));
                }
                sec = sec.child(line);
            }
            if let Some(e) = self.model.settings_add_error() {
                sec = sec.child(self.tagged(format!("add-error:{e}"), e.to_string(), t.error));
            }
        }
        let pending = self.model.settings_pending();
        let changed = self.model.settings().is_some_and(|d| d.rows.iter().any(|r| r.changed()));
        sec = sec.child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.))
                .child(self.button("Save settings", "Save settings", !blocked && pending, cx, |this, _, _| {
                    this.model.save_settings();
                }))
                .child(self.button("Reset", "Reset", changed, cx, |this, _, _| this.model.reset_settings())),
        );
        if let Some(e) = self.model.settings_error() {
            sec = sec.child(self.tagged(format!("settings-error:{e}"), format!("⚠ {e}"), t.error));
        }
        sec.into_any_element()
    }

    fn setting_row(&mut self, i: usize, blocked: bool, known_tags: &[String], cx: &mut Context<Self>) -> AnyElement {
        let t = Self::theme(cx);
        let row = self.model.settings().unwrap().rows[i].clone();
        let key = row.spec.key;
        let label = if row.changed() { format!("{key} •") } else { key.to_string() };
        let mut line = div().flex().flex_row().items_center().gap(px(6.)).child(div().w(px(150.)).child(label));
        let menu_key = format!("menu:{i}");
        let menu_open = self.open_menu.as_deref() == Some(menu_key.as_str());
        if key == "tags" {
            let tags = rustorm_core::split_tags(&row.value);
            let mut chips = div().flex().flex_row().flex_wrap().gap(px(4.));
            for (n, tag) in tags.iter().enumerate() {
                let all = tags.clone();
                let button = self.button(format!("tag-remove-{tag}"), format!("{tag} ×"), !blocked, cx, move |this, _, _| {
                    let mut v = all.clone();
                    v.remove(n);
                    this.model.set_setting(i, &v.join(", "));
                });
                chips = chips.child(self.tip("Remove tag", button));
            }
            let unused: Vec<String> = known_tags.iter().filter(|k| !tags.iter().any(|t| t.eq_ignore_ascii_case(k))).cloned().collect();
            if !unused.is_empty() {
                let mk = menu_key.clone();
                chips = chips.child(self.button(format!("tags-menu-{i}"), "▾", !blocked, cx, move |this, _, _| {
                    this.open_menu = if this.open_menu.as_deref() == Some(mk.as_str()) { None } else { Some(mk.clone()) };
                }));
                if menu_open {
                    let mut items = div().flex().flex_col().bg(t.field).border_1().border_color(t.border).p(px(4.));
                    for k in unused {
                        let tags = tags.clone();
                        items = items.child(self.button(format!("tag-pick-{k}"), k.clone(), true, cx, move |this, _, _| {
                            let mut v = tags.clone();
                            v.push(k.clone());
                            this.model.set_setting(i, &v.join(", "));
                            this.open_menu = None;
                        }));
                    }
                    chips = chips.child(deferred(gpui::anchored().child(items)));
                }
            }
            let input = self.field(&format!("settings:{i}"), "prod, austin, db", &row.value, !blocked, cx);
            let sel = format!("field:setting {key}");
            line = line.child(div().flex().flex_col().flex_1().gap(px(2.)).child(chips).child(div().debug_selector(self.sel(sel)).child(input)));
        } else if !row.typed() {
            let shown = if row.value.is_empty() {
                match &row.inherited {
                    Some(v) => format!("— ({v} from Host *)"),
                    None => "—".to_string(),
                }
            } else {
                row.value.clone()
            };
            let mk = menu_key.clone();
            let mut dd = div().flex().flex_col().flex_1().child(self.button(format!("choice-{i}"), format!("{shown} ▾"), !blocked, cx, move |this, _, _| {
                this.open_menu = if this.open_menu.as_deref() == Some(mk.as_str()) { None } else { Some(mk.clone()) };
            }));
            if menu_open {
                let mut items = div().flex().flex_col().bg(t.field).border_1().border_color(t.border).p(px(4.)).child(self.button(format!("choice-{i}-not set"), "not set", true, cx, move |this, _, _| {
                    this.model.set_setting(i, "");
                    this.open_menu = None;
                }));
                for w in row.choices().unwrap_or_default() {
                    let w = (*w).to_string();
                    items = items.child(self.button(format!("choice-{i}-{w}"), w.clone(), true, cx, move |this, _, _| {
                        this.model.set_setting(i, &w);
                        this.open_menu = None;
                    }));
                }
                dd = dd.child(deferred(gpui::anchored().child(items)));
            }
            line = line.child(dd);
        } else {
            let hint = row.inherited.as_ref().map(|v| format!("{v} (from Host *)")).unwrap_or_default();
            let input = self.field(&format!("settings:{i}"), &hint, &row.value, !blocked, cx);
            let sel = format!("field:setting {key}:{i}");
            let mut cell = div().flex().flex_row().flex_1().gap(px(4.)).child(div().flex_1().debug_selector(self.sel(sel)).child(input));
            if let Some(words) = row.choices() {
                let mk = menu_key.clone();
                cell = cell.child(self.button(format!("words-{i}"), "▾", !blocked, cx, move |this, _, _| {
                    this.open_menu = if this.open_menu.as_deref() == Some(mk.as_str()) { None } else { Some(mk.clone()) };
                }));
                if menu_open {
                    let mut items = div().flex().flex_col().bg(t.field).border_1().border_color(t.border).p(px(4.));
                    for w in words {
                        let w = (*w).to_string();
                        items = items.child(self.button(format!("word-{i}-{w}"), w.clone(), true, cx, move |this, _, _| {
                            this.model.set_setting(i, &w);
                            this.open_menu = None;
                        }));
                    }
                    cell = cell.child(deferred(gpui::anchored().child(items)));
                }
            }
            if row.spec.multi && !row.value.is_empty() {
                cell = cell.child(self.button(format!("clear-{i}"), "−", !blocked, cx, move |this, _, _| this.model.set_setting(i, "")));
            }
            line = line.child(cell);
        }
        let mut out = div().flex().flex_col().child(line);
        if let Some(p) = row.problem() {
            out = out.child(self.tagged(format!("problem:{key} {p}"), format!("{key} {p}"), t.error));
        }
        out.into_any_element()
    }

    fn editor_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Self::theme(cx);
        let current = self.model.current_file();
        let current_dirty = self.model.file_dirty(current);
        let switched = self.editor_file != current;
        // Keep each file's cursor when switching files.
        if switched {
            if self.editor_file != usize::MAX {
                let sel = self.editor.read(cx).selection();
                self.editor_cursors.insert(self.editor_file, sel);
            }
            let text = self.model.editor_text().to_string();
            let restore = self.editor_cursors.get(&current).cloned();
            self.editor.update(cx, |e, cx| {
                e.set_text(&text, cx);
                e.select_range(restore.unwrap_or(0..0), cx);
            });
            self.editor_file = current;
        } else {
            let text = self.model.editor_text().to_string();
            self.editor.update(cx, |e, cx| e.set_text(&text, cx));
        }
        let viewport = window.viewport_size().height;
        if switched {
            self.editor_seen = None;
        }
        let seen = {
            let e = self.editor.read(cx);
            (e.cursor(), e.text().len())
        };
        if self.editor_seen.is_some_and(|s| s != seen) {
            self.scroll_to_cursor(window, cx);
        }
        self.editor_seen = Some(seen);
        if let Some(line) = self.model.take_goto_line() {
            let lh = px(18.);
            self.editor.update(cx, |e, cx| e.cursor_to_line(line, cx));
            window.focus(&self.editor.focus_handle(cx));
            self.editor_scroll.set_offset(point(px(0.), -(lh * (line.saturating_sub(1)) as f32)));
            self.editor_seen = None;
        }
        self.editor.update(cx, |e, _| e.tail_room = viewport);
        let mut bar = div().flex().flex_row().items_center().gap(px(8.)).px(px(8.)).py(px(4.));
        if self.model.is_multi() {
            let label = self.file_label(current);
            let mk = "menu:editor-file".to_string();
            let open = self.open_menu.as_deref() == Some(mk.as_str());
            let mut sel = div().flex().flex_col().child(self.button("editor file", format!("{label} ▾"), true, cx, move |this, _, _| {
                this.open_menu = if this.open_menu.as_deref() == Some(mk.as_str()) { None } else { Some(mk.clone()) };
            }));
            if open {
                let mut items = div().flex().flex_col().bg(t.field).border_1().border_color(t.border).p(px(4.));
                for entry in self.model.workspace().load_order.clone() {
                    match entry.state {
                        FileState::Loaded(i) => {
                            let label = self.file_label(i);
                            items = items.child(self.button(format!("editor-file-{i}"), label, true, cx, move |this, _, _| {
                                this.model.select_file(i);
                                this.open_menu = None;
                            }));
                        }
                        FileState::Unreadable(_) => {
                            let text = format!("{}  cannot read", self.model.workspace().display_path(&entry.path));
                            items = items.child(div().text_color(t.weak).child(text));
                        }
                    }
                }
                sel = sel.child(deferred(gpui::anchored().child(items)));
            }
            bar = bar.child("File").child(sel);
        }
        bar = bar
            .child(self.button("editor Save", "Save", current_dirty, cx, |this, _, _| {
                this.model.save_editor();
            }))
            .child(self.button("editor Discard Changes", "Discard Changes", current_dirty, cx, |this, _, _| this.model.discard_editor()));
        if let Some(err) = self.model.editor_error() {
            bar = bar.child(self.tagged(format!("editor-error:{err}"), format!("⚠ {err}"), t.error));
        }
        let editor = div()
            .id("editor-scroll")
            .track_scroll(&self.editor_scroll)
            .overflow_scroll()
            .flex_1()
            .min_h_0()
            .bg(t.field)
            .debug_selector(self.sel("editor".into()))
            .child(self.editor.clone());
        div().flex().flex_col().size_full().child(bar).child(editor).into_any_element()
    }

    /// Scrolls the editor just enough to show the cursor.
    fn scroll_to_cursor(&mut self, window: &Window, cx: &mut Context<Self>) {
        let view = self.editor_scroll.bounds().size;
        if view.height <= px(0.) {
            return;
        }
        let (line, column) = {
            let e = self.editor.read(cx);
            (e.cursor_line(), e.cursor_column())
        };
        let lh = px(18.);
        let col = crate::input::advance(&Self::theme(cx), window);
        let follow = |offset: Pixels, at: Pixels, size: Pixels, view: Pixels| {
            if at < -offset {
                -at
            } else if at + size > -offset + view {
                view - at - size
            } else {
                offset
            }
        };
        let at = self.editor_scroll.offset();
        self.editor_scroll.set_offset(point(
            follow(at.x, col * column as f32, col * 3., view.width),
            follow(at.y, lh * (line - 1) as f32, lh * 1.5, view.height),
        ));
    }

    fn file_label(&self, i: usize) -> String {
        let dot = if self.model.file_dirty(i) { " •" } else { "" };
        format!("{}{dot}", self.model.workspace().display(i))
    }

    fn status_bar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Self::theme(cx);
        let m = &self.model;
        let multi = m.is_multi();
        let current = m.current_file();
        let file = if multi { m.workspace().display(current) } else { m.path().display().to_string() };
        let saved = if m.file_dirty(current) {
            ("● unsaved changes".to_string(), t.warn)
        } else if m.editor_dirty() {
            ("● unsaved changes in other files".to_string(), t.warn)
        } else {
            ("saved".to_string(), t.text)
        };
        let backup = if multi {
            let b = m.workspace().backup_path_for(current);
            format!("backup: {}", m.workspace().display_path(&b))
        } else {
            match m.last_backup() {
                Some(b) => format!("last backup: {}", b.display()),
                None => "no backup yet".to_string(),
            }
        };
        let sep = || div().w(px(1.)).h(px(14.)).bg(t.border);
        let mut bar = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .h(px(24.))
            .bg(t.panel)
            .border_t_1()
            .border_color(t.border)
            .child(self.tagged(format!("status:file:{file}"), file.clone(), t.text))
            .child(sep())
            .child(self.tagged(format!("status:saved:{}", saved.0), saved.0.clone(), saved.1))
            .child(sep())
            .child(self.tagged(format!("status:backup:{backup}"), backup.clone(), t.text));
        let status = m.status().to_string();
        if !status.is_empty() {
            let color = if status.starts_with("error:") { t.error } else { t.text };
            bar = bar.child(sep()).child(self.tagged(format!("status:message:{status}"), status, color));
        }
        bar.into_any_element()
    }

    /// A dialog's heading, tagged `dialog:<text>`.
    pub(crate) fn heading(&self, s: String) -> gpui::Div {
        div()
            .text_size(px(16.))
            .font_weight(FontWeight::BOLD)
            .debug_selector(self.sel(format!("dialog:{s}")))
            .child(s)
    }

    fn error_line(&self, e: &Option<String>, color: Hsla) -> Option<AnyElement> {
        e.as_ref()
            .map(|e| self.tagged(format!("dialog-error:{e}"), format!("⚠ {e}"), color))
    }

    /// The small dialogs and alerts.
    fn dialog_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = Self::theme(cx);
        let dialog = self.model.dialog()?.clone();
        let mut b = div().flex().flex_col().gap(px(8.)).w(px(420.)).p(px(16.)).bg(t.bg).border_1().border_color(t.border).rounded(px(6.));
        let cancel = self.button("dialog Cancel", "Cancel", true, cx, |this, _, _| this.model.close_dialog());
        match dialog {
            Dialog::ConfirmDelete(name) => {
                let del = div()
                    .id("dialog-delete")
                    .debug_selector(self.sel("button:Delete".into()))
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(t.error)
                    .text_color(gpui::white())
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.model.confirm_delete();
                        cx.notify();
                    }))
                    .child("Delete");
                b = b
                    .child(self.heading(format!("Delete host {name}?")))
                    .child("The Host block and the comments directly above it are removed. A backup goes to the config file with a ~ suffix.")
                    .child(div().flex().flex_row().gap(px(8.)).child(cancel).child(del));
            }
            Dialog::Clone { source, new_name, error } => {
                let input = self.field("dialog", "", &new_name, true, cx);
                b = b
                    .child(self.heading(format!("Clone {source}")))
                    .child("New name")
                    .child(div().debug_selector(self.sel("field:dialog".into())).child(input))
                    .children(self.error_line(&error, t.error))
                    .child(div().flex().flex_row().gap(px(8.)).child(cancel).child(self.button("dialog Clone", "Clone", true, cx, |this, _, _| {
                        this.model.submit_dialog();
                    })));
            }
            Dialog::AddSection { name, error } => {
                let input = self.field("dialog", "", &name, true, cx);
                b = b
                    .child(self.heading("New section".into()))
                    .child("Section name")
                    .child(div().debug_selector(self.sel("field:dialog".into())).child(input))
                    .children(self.error_line(&error, t.error))
                    .child(div().flex().flex_row().gap(px(8.)).child(cancel).child(self.button("Add section", "Add section", true, cx, |this, _, _| {
                        this.model.submit_dialog();
                    })));
            }
            Dialog::RenameSection { old, name, error, .. } => {
                let input = self.field("dialog", "", &name, true, cx);
                b = b
                    .child(self.heading(format!("Rename section {old}")))
                    .child("New section name")
                    .child(div().debug_selector(self.sel("field:dialog".into())).child(input))
                    .children(self.error_line(&error, t.error))
                    .child(div().flex().flex_row().gap(px(8.)).child(cancel).child(self.button("Rename", "Rename", true, cx, |this, _, _| {
                        this.model.submit_dialog();
                    })));
            }
            Dialog::Move { name, section, error } => {
                let input = self.field("dialog", "", &section, true, cx);
                let mut picks = div().flex().flex_row().flex_wrap().gap(px(4.));
                for s in self.model.section_names() {
                    let n = s.clone();
                    picks = picks.child(self.button(format!("move-pick-{s}"), s, true, cx, move |this, _, _| {
                        if let Some(Dialog::Move { section, .. }) = this.model.dialog_mut() {
                            *section = n.clone();
                        }
                    }));
                }
                b = b
                    .child(self.heading(format!("Move {name} to section")))
                    .child("Section")
                    .child(div().debug_selector(self.sel("field:dialog".into())).child(input))
                    .child(picks)
                    .children(self.error_line(&error, t.error))
                    .child(div().flex().flex_row().gap(px(8.)).child(cancel).child(self.button("Move", "Move", true, cx, |this, _, _| {
                        this.model.submit_dialog();
                    })));
            }
            Dialog::Conflict(op) => {
                let names = op.hosts().join(", ");
                b = b
                    .child(self.heading(format!("{names} changed on disk")))
                    .child("The file was edited outside rustorm and reloaded. Overwrite applies your change on top of the reloaded file.")
                    .child(div().flex().flex_row().gap(px(8.)).child(cancel).child(self.button("Overwrite", "Overwrite", true, cx, |this, _, _| {
                        this.model.submit_dialog();
                    })));
            }
            Dialog::EditorConflict => {
                b = b
                    .child(self.heading("The config file changed on disk".into()))
                    .child("Saving replaces the whole file with the editor text. Discard Changes loads the file from disk instead.")
                    .child(div().flex().flex_row().gap(px(8.)).child(cancel).child(self.button("Overwrite", "Overwrite", true, cx, |this, _, _| {
                        this.model.submit_dialog();
                    })));
            }
            Dialog::UnsavedClose => {
                let h = if self.model.is_multi() {
                    format!("Save changes to {}?", self.model.workspace().display(self.model.current_file()))
                } else {
                    "Save changes to the config file?".to_string()
                };
                b = b
                    .child(self.heading(h))
                    .child("The editor has unsaved changes.")
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.))
                            .child(cancel)
                            .child(self.button(DISCARD_LABEL, DISCARD_LABEL, true, cx, |this, _, _| this.model.close_discarding()))
                            .child(self.button("dialog Save", "Save", true, cx, |this, _, _| {
                                this.model.close_saving();
                            })),
                    );
            }
            Dialog::UnsavedCloseAll(names) => {
                b = b.child(self.heading(format!("Save changes to {} files?", names.len()))).child("These files have unsaved changes:");
                for n in &names {
                    b = b.child(div().font_family(t.mono.clone()).child(format!("• {n}")));
                }
                b = b.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.))
                        .child(cancel)
                        .child(self.button(DISCARD_ALL_LABEL, DISCARD_ALL_LABEL, true, cx, |this, _, _| this.model.close_discarding()))
                        .child(self.button("Save All", "Save All", true, cx, |this, _, _| {
                            this.model.close_saving();
                        })),
                );
            }
        }
        Some(Self::modal(b.into_any_element(), cx))
    }

    /// `content` centered over a dimmed window that takes every click.
    pub(crate) fn modal(content: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let _ = cx;
        div()
            .id("modal")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::rgba(0x00000060))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(content)
            .into_any_element()
    }
}

impl Focusable for RustormWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for RustormWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        frame::frame_started();
        self.model.poll_probes();
        if self.model.close_pending() {
            self.follow_close(window, cx);
        }
        let title = self.model.title();
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let t = Self::theme(cx);
        self.built.clear();
        self.drawn.borrow_mut().clear();
        self.tips.borrow_mut().clear();
        let modal = self.model.modal_open();
        if modal && !self.modal_was_open {
            // Keys go to the dialog, not to the field behind it.
            window.focus(&self.focus);
        }
        self.modal_was_open = modal;
        self.visible = Rc::new(self.model.visible_rows());
        let main = match self.model.tab {
            Tab::Hosts => self.hosts_tab(window, cx),
            Tab::Editor => self.editor_tab(window, cx),
        };
        let tabs = self.tabs(cx);
        let sidebar = self.sidebar(cx);
        let status = self.status_bar(cx);
        let dialogs = self.big_dialogs(cx);
        let overlay = self.dialog_overlay(cx);
        // Record the editor's view for the model.
        let (sel, ghost) = {
            let e = self.editor.read(cx);
            let focused = e.focus_handle(cx).is_focused(window);
            (Some(e.char_selection()), if focused { e.ghost().map(str::to_string) } else { None })
        };
        if self.model.tab == Tab::Editor {
            self.model.set_editor_view(sel, ghost);
        }
        self.follow_tab(cx);
        if let Some((key, all)) = self.focus_next.take() {
            if let Some(f) = self.fields.get(&key).cloned() {
                window.focus(&f.focus_handle(cx));
                if all {
                    f.update(cx, |i, cx| i.select_everything(cx));
                }
            } else {
                self.focus_next = Some((key, all));
            }
        }
        let built = std::mem::take(&mut self.built);
        self.fields.retain(|k, _| built.contains(k));
        let dirty = self.model.editor_dirty();
        let has_sel = self.model.selected().is_some() && !dirty;
        let conflicts_ok = self.model.is_multi() && self.model.conflict_count() > 0 && !dirty;
        let current_dirty = self.model.file_dirty(self.model.current_file());
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(t.bg)
            .text_color(t.text)
            .text_size(px(13.))
            .on_action(cx.listener(Self::on_cancel))
            .on_action(cx.listener(Self::on_quit))
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_next_field))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .when(!modal, |d| {
                d.on_action(cx.listener(Self::on_add_host))
                    .on_action(cx.listener(Self::on_save))
                    .on_action(cx.listener(Self::on_find))
                    .on_action(cx.listener(Self::on_hosts))
                    .on_action(cx.listener(Self::on_editor))
                    .on_action(cx.listener(Self::on_next))
                    .on_action(cx.listener(Self::on_previous))
                    .when(current_dirty, |d| d.on_action(cx.listener(Self::on_discard)))
                    .when(!current_dirty, |d| d.on_action(cx.listener(Self::on_reload)))
                    .when(!dirty, |d| {
                        d.on_action(cx.listener(Self::on_combine)).on_action(cx.listener(Self::on_cleanup))
                    })
                    .when(has_sel, |d| {
                        d.on_action(cx.listener(Self::on_delete)).on_action(cx.listener(Self::on_clone))
                    })
                    .when(conflicts_ok, |d| d.on_action(cx.listener(Self::on_conflicts)))
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .child(sidebar)
                    .child(self.resize_handle(Edge::Sidebar, cx))
                    .child(div().flex().flex_col().flex_1().min_w_0().child(tabs).child(main)),
            )
            .child(status)
            .children(dialogs)
            .children(overlay)
            .child(
                canvas(|_, _, _| {}, |_, _, _, _| frame::frame_painted())
                    .absolute()
                    .size_0(),
            )
    }
}
