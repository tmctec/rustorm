//! The Conflicts, Combine and Cleanup dialogs, drawn over the window. Each
//! reads its rustorm-ui view through the model and sends clicks back as
//! the model's dialog actions.

use gpui::{div, prelude::*, px, AnyElement, Context, FontWeight, Hsla, SharedString};
use rustorm_core::{Action as Fix, FindingKind, HostDecision, Outcome, PairKind, Pick};
use rustorm_ui::auto::AutoPlan;
use rustorm_ui::cleanup::recommendation_text;
use rustorm_ui::combine::tilde;
use rustorm_ui::diff::{BlockDiff, RowKind, Take};
use rustorm_ui::conflicts::differs;

use crate::model::{CleanupAction, CombineAction, ConflictAction};
use crate::theme::Theme;
use crate::window::RustormWindow;

const DIALOG_W: f32 = 900.;
const SIDE_W: f32 = 440.;
/// The gutter between the two sides of a conflict, holding each chunk's
/// buttons.
const GUTTER_W: f32 = 84.;

/// Why a write waits while the editor holds unsaved text.
const UNSAVED: &str = "Save or discard the editor first";

/// What Probe does, or why it is disabled.
fn probe_tip(probing: bool, unprobed: usize, none: &'static str) -> &'static str {
    if probing {
        "Probes are running"
    } else if unprobed == 0 {
        none
    } else {
        "Log in with ssh to each definition of the hosts whose values contradict"
    }
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

impl RustormWindow {
    /// The open Conflicts, Combine or Cleanup dialog.
    pub(crate) fn big_dialogs(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (body, footer) = if self.model.conflicts().is_some() {
            (self.conflicts_dialog(cx), None)
        } else if self.model.combine().is_some() {
            let body = self.combine_dialog(cx);
            (body, Some(self.combine_footer(cx)))
        } else if self.model.cleanup().is_some() {
            (self.cleanup_dialog(cx), None)
        } else {
            return None;
        };
        let t = cx.global::<Theme>().clone();
        let scroll = div()
            .id("big-dialog")
            .debug_selector(self.sel("dialog-scroll".into()))
            .flex_shrink()
            .min_h(px(0.))
            .overflow_y_scroll()
            // A full dialog scrolls; its rows keep their height.
            .child(div().flex_none().child(body));
        let boxed = div()
            .w(px(DIALOG_W + 32.))
            .max_h(px(720.))
            .p(px(16.))
            .bg(t.bg)
            .border_1()
            .border_color(t.border)
            .rounded(px(6.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(scroll)
            .children(footer)
            .into_any_element();
        Some(Self::modal(boxed, cx))
    }

    /// A radio button, tagged `radio:<id>`.
    fn radio(
        &self,
        id: impl Into<SharedString>,
        on: bool,
        label: impl Into<SharedString>,
        enabled: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut gpui::Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let id: SharedString = id.into();
        let label: SharedString = label.into();
        let mark = if on { "◉" } else { "○" };
        let _ = self.sel(format!("radio:{id}:{}", if on { "on" } else { "off" }));
        self.button(format!("radio {id}"), format!("{mark} {label}"), enabled, cx, f)
    }

    /// A checkbox, tagged `check:<id>:on|off`.
    fn checkbox(
        &self,
        id: impl Into<SharedString>,
        on: bool,
        label: impl Into<SharedString>,
        enabled: bool,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut gpui::Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let id: SharedString = id.into();
        let label: SharedString = label.into();
        let mark = if on { "☑" } else { "☐" };
        let _ = self.sel(format!("check:{id}:{}", if on { "on" } else { "off" }));
        self.button(format!("check {id}"), format!("{mark} {label}"), enabled, cx, f)
    }

    fn strong(&self, text: impl Into<SharedString>) -> AnyElement {
        div().font_weight(FontWeight::BOLD).child(text.into()).into_any_element()
    }

    fn mono(&self, text: impl Into<SharedString>, t: &Theme) -> gpui::Div {
        div().font_family(t.mono.clone()).text_size(px(12.)).child(text.into())
    }

    fn automatic_probe_controls(&self, probing: bool, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.model.automatic_probes();
        div()
            .flex()
            .flex_row()
            .gap(px(8.))
            .child(self.tip(
                "Log in with ssh on open to each definition of the hosts whose values contradict",
                self.checkbox(
                    "automatic probes",
                    enabled,
                    "Probe with ssh",
                    true,
                    cx,
                    move |this, _, _| this.model.set_automatic_probes(!enabled),
                ),
            ))
            .when(probing, |row| {
                row.child(self.button("stop automatic probe", "Stop", true, cx, |this, _, _| {
                    this.model.set_automatic_probes(false);
                }))
            })
            .into_any_element()
    }

    /// The automatic panel of the Conflicts dialog: the summary, Probe,
    /// Apply (N), and a line per item: the reason for each resolved host,
    /// and a Use button per side for each one that needs you.
    fn auto_panel(&self, auto: &AutoPlan, blocked: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.global::<Theme>().clone();
        let probing = auto.probing();
        let resolved = auto.resolved().len();
        let summary = auto.summary();
        let mut row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.))
            .child(self.strong("Automatic"))
            .child(self.tagged(format!("auto:summary:{summary}"), summary.clone(), t.text))
            .child(self.tip(
                probe_tip(probing, auto.unprobed(), "No host needs a probe"),
                self.button("Probe", "Probe", !probing && auto.unprobed() > 0, cx, |this, _, _| {
                    this.model.conflict_action(ConflictAction::Probe);
                }),
            ));
        if let Some((done, hosts)) = auto.progress() {
            let text = format!("probing {}: {}", plural(hosts, "host"), plural(done, "result") + " so far");
            row = row.child(self.tagged(format!("auto:progress:{text}"), text, t.weak));
        }
        let tip = if blocked {
            UNSAVED
        } else if probing {
            "Wait for the probes, or close"
        } else if resolved == 0 {
            "No host is resolved"
        } else {
            "Write every resolved host after a backup"
        };
        let button = self.button(
            "Apply auto",
            format!("Apply ({resolved})"),
            !blocked && !probing && resolved > 0,
            cx,
            |this, _, _| this.model.conflict_action(ConflictAction::ApplyAuto),
        );
        row = row.child(self.tip(tip, button));
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(row)
            .child(self.automatic_probe_controls(probing, cx));
        for (i, it) in auto.plan().items.iter().enumerate() {
            let line = it.line();
            if it.outcome == Outcome::Resolved {
                list = list.child(self.tagged(format!("auto:resolved:{line}"), line, t.weak));
                continue;
            }
            let mut r = div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.))
                .items_center()
                .child(self.tagged(format!("auto:need:{line}"), line, t.warn));
            for (s, side) in it.sides.iter().enumerate() {
                let word = format!("Use {}:{}", side.block.label, side.block.line);
                r = r.child(self.button(format!("{word} for {}", it.name), word, !probing, cx, move |this, _, _| {
                    this.model.conflict_action(ConflictAction::Choose(i, s));
                }));
            }
            list = list.child(r);
        }
        list.into_any_element()
    }

    fn conflicts_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.global::<Theme>().clone();
        let blocked = self.model.editor_dirty();
        let Some(view) = self.model.conflicts() else {
            return div().into_any_element();
        };
        let summary = view.summary();
        let error = view.error().map(str::to_string);
        let auto = self.auto_panel(view.auto(), blocked, cx);
        let view = self.model.conflicts().unwrap();
        let mut d = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(self.heading("Conflicts".into()))
            .child(self.tagged(format!("conflicts:summary:{summary}"), summary, t.text));
        if let Some(e) = error {
            d = d.child(self.tagged(format!("conflicts:error:{e}"), format!("⚠ {e}"), t.error));
        }
        d = d.child(auto).child(div().h(px(1.)).bg(t.border)).child(self.strong("By pair"));
        let widths = [200., 250., 250., 170.];
        let mut header = div().flex().flex_row();
        for (w, title) in widths.iter().zip(["Host", "Live", "Copy", "Kind"]) {
            header = header.child(div().w(px(*w)).font_weight(FontWeight::BOLD).child(title));
        }
        d = d.child(header);
        let order = view.order();
        let selected = view.selected_index();
        let rows: Vec<(usize, String, String, String, String, bool)> = order
            .iter()
            .map(|&i| {
                let p = &view.report().items[i];
                let live = p.live.as_ref().map_or("—".to_string(), |l| l.label.clone());
                let open = view.is_open(p);
                (i, p.name.clone(), live, p.copy.label.clone(), view.kind_text(p), open)
            })
            .collect();
        let mut list = div().id("conflicts-list").max_h(px(200.)).overflow_y_scroll();
        for (i, name, live, copy, kind, open) in rows {
            let item = self.selectable(format!("pair-{i}"), selected == Some(i), div().child(name.clone()), cx, move |this, _, _| {
                this.model.conflict_action(ConflictAction::Select(i));
            });
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(div().w(px(widths[0])).child(item))
                    .child(div().w(px(widths[1])).overflow_hidden().whitespace_nowrap().child(live))
                    .child(div().w(px(widths[2])).overflow_hidden().whitespace_nowrap().child(copy.clone()))
                    .child(self.tagged(format!("pair:{name}:{copy}:{kind}"), kind, if open { t.warn } else { t.weak })),
            );
        }
        d = d.child(list).child(div().h(px(1.)).bg(t.border));
        if let Some(pair) = self.pair_panel(blocked, cx) {
            d = d.child(pair).child(div().h(px(1.)).bg(t.border));
        }
        let view = self.model.conflicts().unwrap();
        match view.retire().cloned() {
            Some(r) => {
                d = d.child(self.heading(format!("Retire {}?", r.label))).child("It moves to ~/.ssh/retired/ and leaves the Include glob. No file is deleted.");
                if r.refused {
                    if r.blockers.is_empty() {
                        d = d.child("Nothing blocks it now.");
                    } else {
                        let msg = format!("Not retired; undecided: {}.", r.blockers.join(", "));
                        d = d.child(self.tagged(format!("retire:refused:{msg}"), msg, t.error));
                        for b in &r.blockers {
                            d = d.child(self.mono(format!("• {b}"), &t));
                        }
                    }
                    for (i, o) in r.orphans.iter().enumerate() {
                        d = d.child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.))
                                .items_center()
                                .child(div().w(px(200.)).child(format!("orphan {}", o.name)))
                                .child(self.button(format!("Add {}", o.name), "Add", !blocked, cx, move |this, _, _| this.model.conflict_action(ConflictAction::AddOrphan(i))))
                                .child(self.button(format!("Leave out {}", o.name), "Leave out", !blocked, cx, move |this, _, _| this.model.conflict_action(ConflictAction::LeaveOut(i)))),
                        );
                    }
                }
                d = d.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.))
                        .child(self.button("retire Cancel", "Cancel", true, cx, |this, _, _| this.model.conflict_action(ConflictAction::CancelRetire)))
                        .child(self.button("Retire", "Retire", !blocked, cx, |this, _, _| this.model.conflict_action(ConflictAction::Retire))),
                );
            }
            None => {
                let has_identical = view.file_has_identical();
                let retire = view.selected().map(|s| {
                    let name = s.copy.file.file_name().map_or(String::new(), |n| n.to_string_lossy().to_string());
                    (name, s.copy.label.clone(), s.copy.index != 0)
                });
                let tip = retire.as_ref().map_or(String::new(), |(_, label, _)| format!("Remove every identical copy from {label}"));
                let button = self.button("Drop identical", "Drop identical", !blocked && has_identical, cx, |this, _, _| {
                    this.model.conflict_action(ConflictAction::DropIdentical)
                });
                let mut row = div().flex().flex_row().gap(px(6.)).child(self.tip(tip, button));
                if let Some((name, label, ok)) = retire {
                    let button = self.button(format!("Retire {name}"), format!("Retire {name}"), !blocked && ok, cx, |this, _, _| {
                        this.model.conflict_action(ConflictAction::AskRetire)
                    });
                    row = row.child(self.tip(format!("Move {label} to ~/.ssh/retired/ once every host in it is resolved"), button));
                }
                row = row.child(self.button("conflicts Close", "Close", true, cx, |this, _, _| this.model.conflict_action(ConflictAction::Close)));
                d = d.child(row);
            }
        }
        d.into_any_element()
    }

    /// The selected pair: both blocks side by side, live left, differing
    /// lines marked; the per-key chooser; Keep live, Take copy, Apply keys
    /// and Skip.
    fn pair_panel(&self, blocked: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = cx.global::<Theme>().clone();
        let view = self.model.conflicts()?;
        let p = view.selected()?.clone();
        let picks = view.picks().to_vec();
        let mark: Hsla = gpui::rgba(0xe6a0003c).into();
        let mut d = div().flex().flex_col().gap(px(4.));
        if let Some(note) = &p.note {
            d = d.child(div().text_color(t.weak).child(format!("note: {note}")));
        }
        let mut sides = div().flex().flex_row().gap(px(8.));
        for (side, block) in [("live", p.live.as_ref()), ("copy", Some(&p.copy))] {
            let mut col = div().w(px(SIDE_W)).flex().flex_col();
            match block {
                None => col = col.child(self.strong("live  (no other file defines it)")),
                Some(b) => {
                    col = col.child(self.strong(format!("{side}  {}:{}", b.label, b.line)));
                    for line in b.text.lines() {
                        let m = self.mono(line.to_string(), &t);
                        col = col.child(if differs(&p, line) { m.bg(mark) } else { m });
                    }
                }
            }
            sides = sides.child(col);
        }
        d = d.child(sides);
        if p.kind == PairKind::Conflict {
            d = d.child(self.strong("Per key"));
            let values = |v: &[String]| if v.is_empty() { "(unset)".to_string() } else { v.join("; ") };
            for (k, (diff, pick)) in p.keys.iter().zip(&picks).enumerate() {
                let mut row = div()
                    .flex()
                    .flex_row()
                    .gap(px(6.))
                    .items_center()
                    .child(div().w(px(150.)).child(diff.key.clone()))
                    .child(self.mono(values(&diff.live), &t).w(px(250.)))
                    .child(self.mono(values(&diff.copy), &t).w(px(250.)));
                for (word, value) in [("live", Pick::Live), ("copy", Pick::Copy)] {
                    let on = *pick == value;
                    let _ = self.sel(format!("pick:{}:{word}:{}", diff.key, if on { "on" } else { "off" }));
                    row = row.child(self.button(format!("{} {word}", diff.key), if on { format!("● {word}") } else { word.to_string() }, !blocked, cx, move |this, _, _| {
                        this.model.conflict_action(ConflictAction::Pick(k, value));
                    }));
                }
                d = d.child(row);
            }
        } else {
            d = d.child(div().text_color(t.weak).child("identical: Drop identical removes the copy from its file"));
        }
        let mut row = div().flex().flex_row().gap(px(6.));
        if p.kind == PairKind::Conflict {
            let live = p.live.as_ref().map_or("", |l| l.label.as_str());
            let keep = self.button("Keep live", "Keep live", !blocked, cx, |this, _, _| this.model.conflict_action(ConflictAction::KeepLive));
            let take = self.button("Take copy", "Take copy", !blocked, cx, |this, _, _| this.model.conflict_action(ConflictAction::TakeCopy));
            let keys = self.button("Apply keys", "Apply keys", !blocked, cx, |this, _, _| this.model.conflict_action(ConflictAction::ApplyKeys));
            row = row
                .child(self.tip(format!("Keep {live}; write nothing"), keep))
                .child(self.tip("The live block takes the copy's settings; its Host line and place stay", take))
                .child(self.tip("Take the keys marked copy; keep the rest", keys));
        }
        row = row.child(self.button("Skip", "Skip", true, cx, |this, _, _| this.model.conflict_action(ConflictAction::Skip)));
        Some(d.child(row).into_any_element())
    }

    fn combine_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.global::<Theme>().clone();
        let blocked = self.model.editor_dirty();
        let home = self.model.home_dir();
        let home = home.as_deref();
        let view = self.model.combine().unwrap();
        let files = view.files().to_vec();
        let base = view.base();
        let path_entry = view.path_entry().to_string();
        let output_other = view.output_other();
        let output = view.output().to_string();
        let retire = view.retire();
        let probing = view.auto().is_some_and(AutoPlan::probing);
        let mut d = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.heading("Combine files".into()))
            .child(div().text_color(t.weak).child("Merges every chosen file into the base. Nothing is written until Write."))
            .child(self.automatic_probe_controls(probing, cx))
            .child(self.strong("Files"));
        for (i, f) in files.iter().enumerate() {
            let chosen = f.chosen || base == i;
            let mut label = self.mono(f.label.clone(), &t);
            if f.typed {
                label = label.italic();
            }
            let section = self.field(&format!("combine:section:{i}"), "section", &f.section, chosen, cx);
            d = d.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.))
                    .items_center()
                    .child(self.radio(format!("Base {}", f.label), base == i, "Base", true, cx, move |this, _, _| this.model.combine_action(CombineAction::Base(i))))
                    .child(self.checkbox(format!("Merge {}", f.label), chosen, "Merge", base != i, cx, move |this, _, _| this.model.combine_action(CombineAction::Choose(i, !chosen))))
                    .child(self.tip(
                        "Every host of this file joins this section; empty keeps the file's own sections",
                        div().w(px(120.)).debug_selector(self.sel(format!("field:Section for {}", f.label))).child(section),
                    ))
                    .child(label),
            );
        }
        let entry = self.field("combine:path", "~/.ssh/old/config", &path_entry, true, cx);
        d = d.child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.))
                .items_center()
                .child("Add a file:")
                .child(div().w(px(420.)).debug_selector(self.sel("field:File to add".into())).child(entry))
                .child(self.button("combine Add", "Add", !path_entry.trim().is_empty(), cx, |this, _, _| this.model.combine_action(CombineAction::AddPath))),
        );
        let base_label = format!("Base ({})", files.get(base).map_or(String::new(), |f| f.label.clone()));
        let out = self.field("combine:output", "~/.ssh/config.merged", &output, output_other, cx);
        d = d.child(self.strong("Output")).child(
            div()
                .flex()
                .flex_row()
                .gap(px(6.))
                .items_center()
                .child(self.radio("output base", !output_other, base_label, true, cx, |this, _, _| this.model.combine_action(CombineAction::Output(false))))
                .child(self.radio("output other", output_other, "Another file:", true, cx, |this, _, _| this.model.combine_action(CombineAction::Output(true))))
                .child(div().w(px(360.)).debug_selector(self.sel("field:Output file".into())).child(out)),
        );
        let check = self.checkbox("Retire merged files", retire, "Retire merged files", true, cx, move |this, _, _| this.model.combine_action(CombineAction::Retire(!retire)));
        d = d.child(div().flex().child(self.tip("After the write, move each merged file an Include still loads to ~/.ssh/retired/", check)));
        let view = self.model.combine().unwrap();
        if view.retire() {
            if let Some(p) = view.preview() {
                for input in view.inputs().iter().skip(1) {
                    let label = tilde(input, home);
                    let line = if p.retirable.contains(input) {
                        format!("    {label} moves to ~/.ssh/retired/")
                    } else {
                        format!("    {label} stays: no Include loads it")
                    };
                    d = d.child(self.tagged(format!("combine:retire:{}", line.trim()), line, t.weak));
                }
            }
        }
        d.child(div().h(px(1.)).bg(t.border)).child(self.combine_preview(blocked, cx)).into_any_element()
    }

    /// The Combine dialog's footer, outside its scrolling body: the error,
    /// Write, Cancel and why Write is disabled.
    fn combine_footer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.global::<Theme>().clone();
        let blocked = self.model.editor_dirty();
        let mut d = div().flex().flex_col().gap(px(6.)).child(div().h(px(1.)).bg(t.border));
        let view = self.model.combine().unwrap();
        if let Some(e) = view.error() {
            d = d.child(self.tagged(format!("combine:error:{e}"), format!("⚠ {e}"), t.error));
        }
        let ready = view.ready();
        let hint = if blocked { UNSAVED } else { view.write_hint().unwrap_or("Name the output file first") };
        let write = self.button("Write", "Write", !blocked && ready, cx, |this, _, _| this.model.combine_action(CombineAction::Write));
        let tip = if blocked || !ready { hint } else { "Write the merged text after a backup" };
        let mut footer = div()
            .flex()
            .flex_row()
            .gap(px(6.))
            .justify_end()
            .child(self.tip(tip, write))
            .child(self.button("combine Cancel", "Cancel", true, cx, |this, _, _| this.model.combine_action(CombineAction::Close)));
        if !ready || blocked {
            footer = footer.child(self.tagged(format!("combine:hint:{hint}"), hint, t.weak));
        }
        d.child(footer).into_any_element()
    }

    /// The Combine preview: the summary, Host * notes, Include warnings,
    /// the automatic line, each conflict, and the merged text.
    fn combine_preview(&mut self, blocked: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.global::<Theme>().clone();
        let home = self.model.home_dir();
        let home = home.as_deref();
        let view = self.model.combine().unwrap();
        let mut d = div().flex().flex_col().gap(px(3.)).child(self.strong("Preview"));
        let Some(p) = view.preview().cloned() else {
            let text = if view.error().is_some() { "No preview: see the message below." } else { "Choose a base and at least one file to merge into it." };
            return d.child(self.tagged(format!("combine:nopreview:{text}"), text, t.weak)).into_any_element();
        };
        let summary = p.report.summary(Some(&view.output_path(home)));
        d = d.child(self.tagged(format!("combine:summary:{summary}"), summary, t.text));
        for a in &p.report.added {
            d = d.child(format!("Host *: {} {} added from {}.", a.key, a.value, tilde(&a.from, home)));
        }
        for k in &p.report.skipped {
            d = d.child(format!("Host *: {} {} from {} skipped, keeping {}.", k.key, k.value, tilde(&k.from, home), k.kept));
        }
        for w in &p.report.includes {
            let text = format!("Include {} in {} still loads {}.", w.pattern, tilde(&w.file, home), tilde(&w.loads, home));
            d = d.child(self.tagged(format!("combine:include:{text}"), text, t.warn));
        }
        if !p.conflicts.is_empty() {
            let undecided = p.undecided().len();
            let head = format!("Conflicts: {} · {undecided} undecided", p.conflicts.len());
            d = d.child(div().font_weight(FontWeight::BOLD).child(self.tagged(format!("combine:conflicts:{head}"), head, t.text)));
            if let Some(auto) = view.auto() {
                let probing = auto.probing();
                let unprobed = auto.unprobed();
                let progress = auto.progress();
                let summary = view.auto_summary();
                let mut row = div().flex().flex_row().gap(px(8.)).items_center().child(self.strong("Automatic"));
                if let Some(s) = summary {
                    row = row.child(self.tagged(format!("combine:auto:{s}"), s, t.text));
                }
                let button = self.button("combine Probe", "Probe", !probing && unprobed > 0, cx, |this, _, _| {
                    this.model.combine_action(CombineAction::Probe);
                });
                row = row.child(self.tip(probe_tip(probing, unprobed, "No conflict needs a probe"), button));
                if let Some((done, hosts)) = progress {
                    let text = format!("probing {}: {} so far", plural(hosts, "host"), plural(done, "result"));
                    row = row.child(self.tagged(format!("combine:progress:{text}"), text, t.weak));
                }
                d = d.child(row);
            }
        }
        let view = self.model.combine().unwrap();
        let decisions: Vec<Option<HostDecision>> = p.conflicts.iter().map(|c| view.decision(&c.name)).collect();
        for (c, decided) in p.conflicts.iter().zip(decisions) {
            if c.rule.is_some_and(|r| !r.needs_you()) && !c.explicit {
                let reason = c.reason.clone().unwrap_or_default();
                d = d.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(6.))
                        .child(self.strong(c.name.clone()))
                        .child(self.tagged(format!("combine:resolved:{}:{reason}", c.name), reason, t.weak)),
                );
                continue;
            }
            if let Some(reason) = c.reason.clone().filter(|_| !c.explicit) {
                d = d.child(self.tagged(format!("combine:need:{}:{reason}", c.name), reason, t.warn));
            }
            let diff = BlockDiff::new(&c.first_text, &c.second_text);
            let takes = view.takes(&c.name);
            let (state, color) = match (c.decision, &takes) {
                (None, _) => ("undecided".to_string(), t.warn),
                (Some(_), Some(tk)) if c.merged.is_some() => (merged_state(tk), t.weak),
                (Some(HostDecision::Keep), _) => ("keep the earlier block".to_string(), t.weak),
                (Some(HostDecision::Replace), _) => ("replace with the later block".to_string(), t.weak),
            };
            d = d.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(6.))
                    .child(self.strong(c.name.clone()))
                    .child(self.tagged(format!("combine:state:{}:{state}", c.name), state, color)),
            );
            d = d.child(self.combine_diff(&c.name, (&c.first, &c.second), &diff, takes.as_deref(), home, blocked, cx));
            let mut row = div().flex().flex_row().gap(px(6.));
            for (word, value) in [("Keep", HostDecision::Keep), ("Replace", HostDecision::Replace)] {
                let name = c.name.clone();
                let on = decided == Some(value);
                let button = self.button(format!("{word} {}", c.name), if on { format!("● {word}") } else { word.to_string() }, !blocked, cx, move |this, _, _| {
                    this.model.combine_action(CombineAction::Decide(name.clone(), value));
                });
                let tip = match value {
                    HostDecision::Keep => format!("Keep the block from {}; drop the later one", tilde(&c.first, home)),
                    HostDecision::Replace => format!("Put the block from {} in the earlier block's place", tilde(&c.second, home)),
                };
                row = row.child(self.tip(tip, button));
            }
            d = d.child(row);
        }
        let open = self.merged_open;
        d = d.child(
            div()
                .id("combine-merged")
                .debug_selector(self.sel("button:Merged text".into()))
                .cursor_pointer()
                .font_weight(FontWeight::BOLD)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.merged_open = !this.merged_open;
                    cx.notify();
                }))
                .child(if open { "▾ Merged text" } else { "▸ Merged text" }),
        );
        if !open {
            return d.into_any_element();
        }
        let mut text = div().id("combine-text").max_h(px(260.)).overflow_y_scroll();
        for (i, line) in p.text.lines().enumerate() {
            // An empty line keeps its height.
            let line = if line.is_empty() { " " } else { line };
            text = text.child(
                self.mono(line.to_string(), &t)
                    .debug_selector(self.sel(format!("merged:{i}")))
                    .whitespace_nowrap()
                    .overflow_hidden(),
            );
        }
        d.child(text).into_any_element()
    }

    /// A conflict side by side, as Meld shows two files: the earlier block
    /// on the left, the later on the right, equal lines on one row,
    /// changed lines tinted with the differing characters marked, and a
    /// line only one side has opposite a gap. The gutter beside each chunk
    /// holds ◀ (take the earlier lines), + (both) and ▶ (the later lines);
    /// once decided, the lines the merged block drops are struck through.
    #[allow(clippy::too_many_arguments)]
    fn combine_diff(
        &self,
        name: &str,
        files: (&std::path::Path, &std::path::Path),
        diff: &BlockDiff,
        takes: Option<&[Take]>,
        home: Option<&std::path::Path>,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.global::<Theme>().clone();
        let (changed, span, one_side, filler) = if t.dark {
            (gpui::rgb(0x1e3250), gpui::rgb(0x34588c), gpui::rgb(0x1c4228), gpui::rgb(0x262626))
        } else {
            (gpui::rgb(0xddeafb), gpui::rgb(0xa6c6f2), gpui::rgb(0xd4f0d4), gpui::rgb(0xeeeeee))
        };
        let mut col = div().flex().flex_col().child(
            div()
                .flex()
                .flex_row()
                .child(div().w(px(SIDE_W)).child(self.strong(format!("earlier  {}", tilde(files.0, home)))))
                .child(div().w(px(GUTTER_W)))
                .child(div().w(px(SIDE_W)).child(self.strong(format!("later  {}", tilde(files.1, home))))),
        );
        let mut started = std::collections::HashSet::new();
        for (n, row) in diff.rows.iter().enumerate() {
            let take = row.chunk.and_then(|k| takes.and_then(|tk| tk.get(k).copied()));
            let mut line = div().flex().flex_row().h(px(20.)).items_center();
            for earlier in [true, false] {
                let text = if earlier { &row.earlier } else { &row.later };
                let fill: Hsla = match (row.kind, text) {
                    (RowKind::Equal, _) => gpui::transparent_black(),
                    (_, None) => filler.into(),
                    (RowKind::Changed, _) => changed.into(),
                    _ => one_side.into(),
                };
                let dropped = take.is_some_and(|tk| !BlockDiff::keeps(tk, earlier));
                let side = if earlier { "earlier" } else { "later" };
                let mut cell = div()
                    .w(px(SIDE_W))
                    .h_full()
                    .px(px(4.))
                    .flex()
                    .flex_row()
                    .items_center()
                    .overflow_hidden()
                    .bg(fill)
                    .font_family(t.mono.clone())
                    .text_size(px(12.))
                    .whitespace_nowrap()
                    .text_color(if dropped { t.weak } else { t.text });
                if let Some(text) = text {
                    let state = if dropped { ", dropped" } else { "" };
                    cell = cell.debug_selector(self.sel(format!("combine:diff:{name}:{n}:{side}: {text}{state}")));
                    let r = row.spans.as_ref().map(|(a, b)| if earlier { a.clone() } else { b.clone() });
                    let piece = |s: &str| {
                        let d = div().whitespace_nowrap().child(s.to_string());
                        if dropped {
                            d.line_through()
                        } else {
                            d
                        }
                    };
                    match r {
                        Some(r) if !r.is_empty() => {
                            cell = cell
                                .child(piece(&text[..r.start]))
                                .child(piece(&text[r.clone()]).bg(span))
                                .child(piece(&text[r.end..]));
                        }
                        _ => cell = cell.child(piece(text)),
                    }
                }
                if earlier {
                    line = line.child(cell);
                    let mut gutter = div().w(px(GUTTER_W)).flex().flex_row().gap(px(2.)).justify_center();
                    if let Some(k) = row.chunk.filter(|k| started.insert(*k)) {
                        for (glyph, value, word, tip) in [
                            ("◀", Take::Earlier, "earlier", "Use the earlier lines of this change"),
                            ("+", Take::Both, "both", "Use both: the earlier lines, then the later lines"),
                            ("▶", Take::Later, "later", "Use the later lines of this change"),
                        ] {
                            let host = name.to_string();
                            let button = self.selectable(
                                format!("Use {word} for change {} of {name}", k + 1),
                                take == Some(value),
                                glyph,
                                cx,
                                move |this, _, _| {
                                    if !blocked {
                                        this.model.combine_action(CombineAction::Take(host.clone(), k, value));
                                    }
                                },
                            );
                            gutter = gutter.child(self.tip(tip, button));
                        }
                    }
                    line = line.child(gutter);
                } else {
                    line = line.child(cell);
                }
            }
            col = col.child(line);
        }
        col.into_any_element()
    }

    fn cleanup_dialog(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.global::<Theme>().clone();
        let blocked = self.model.editor_dirty();
        let view = self.model.cleanup().unwrap();
        let summary = view.report().summary();
        let login_probing = view.auto().probing();
        let mut d = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(self.heading("Clean up duplicates".into()))
            .child(self.tagged(format!("cleanup:summary:{summary}"), summary, t.text));
        if !view.report().findings.is_empty() {
            let auto = view.auto_summary();
            d = d
                .child(self.tagged(format!("cleanup:auto:{auto}"), auto, t.text))
                .child(self.automatic_probe_controls(login_probing, cx));
        }
        for m in view.messages() {
            d = d.child(self.tagged(format!("cleanup:message:{m}"), m.clone(), t.text));
        }
        if let Some(e) = view.error() {
            d = d.child(self.tagged(format!("cleanup:error:{e}"), format!("⚠ {e}"), t.error));
        }
        let need_you = view.auto().need_you();
        if !need_you.is_empty() {
            d = d.child(self.strong("Need your choice"));
            let mut list = div().id("cleanup-choices").max_h(px(100.)).overflow_y_scroll().flex().flex_col().gap(px(2.));
            for i in need_you {
                let item = &view.auto().plan().items[i];
                let line = item.line();
                list = list.child(self.tagged(format!("cleanup:need:{line}"), line, t.warn));
                let mut row = div().flex().flex_row().flex_wrap().gap(px(6.));
                for (s, side) in item.sides.iter().enumerate() {
                    let word = format!("Use {}:{}", side.block.label, side.block.line);
                    row = row.child(self.button(format!("{word} for {}", item.name), word, !view.probing(), cx, move |this, _, _| {
                        this.model.cleanup_action(CleanupAction::Choose(i, s));
                    }));
                }
                list = list.child(row);
            }
            d = d.child(list).child(div().h(px(1.)).bg(t.border));
        }
        let widths = [110., 260., 500.];
        let findings: Vec<(String, String, String, bool)> = view
            .report()
            .findings
            .iter()
            .map(|f| (f.kind.label().to_string(), f.names.join(", "), recommendation_text(&f.recommendation.text), f.recommendation.action.is_some()))
            .collect();
        if !findings.is_empty() {
            let mut header = div().flex().flex_row();
            for (w, title) in widths.iter().zip(["Kind", "Hosts", "Recommendation"]) {
                header = header.child(div().w(px(*w)).font_weight(FontWeight::BOLD).child(title));
            }
            d = d.child(header);
        }
        let selected = view.selected();
        let mut list = div().id("cleanup-list").h(px(180.)).overflow_y_scroll();
        for (i, (kind, names, rec, actionable)) in findings.into_iter().enumerate() {
            let item = self.selectable(format!("finding-{i}"), selected == Some(i), div().child(names.clone()), cx, move |this, _, _| {
                this.model.cleanup_action(CleanupAction::Select(i));
            });
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(div().w(px(widths[0])).child(self.tagged(format!("finding:{i}:{kind}:{names}"), kind, t.text)))
                    .child(div().w(px(widths[1])).child(item))
                    .child(div().w(px(widths[2])).overflow_hidden().whitespace_nowrap().child(self.tagged(format!("finding:{i}:rec:{rec}"), rec, if actionable { t.text } else { t.weak }))),
            );
        }
        d = d.child(list).child(div().h(px(1.)).bg(t.border));
        let view = self.model.cleanup().unwrap();
        let mut detail = div().id("cleanup-detail").h(px(150.)).overflow_y_scroll().flex().flex_col().gap(px(2.));
        let sel_finding = view.selected_finding().cloned();
        if let Some(f) = &sel_finding {
            detail = detail.child(self.strong(f.heading()));
            for def in &f.definitions {
                let lead = if f.kind == FindingKind::SameTarget { def.name.clone() } else { def.role.label().to_string() };
                let status = view.status_text(def);
                let color = match status {
                    "works" => t.good,
                    "probing…" | "not probed" | "needs --auth" => t.weak,
                    _ => t.error,
                };
                let at = format!("{}:{}", def.block.label, def.block.line);
                detail = detail.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(16.))
                        .child(self.mono(lead, &t).w(px(120.)))
                        .child(self.mono(at.clone(), &t).w(px(260.)))
                        .child(self.mono(def.target.clone(), &t).w(px(240.)))
                        .child(self.tip(
                            def.detail.clone().unwrap_or_default(),
                            self.tagged(format!("def:{at}:{status}"), format!("● {status}"), color),
                        )),
                );
            }
            let rec = format!("Recommendation: {}.", recommendation_text(&f.recommendation.text));
            detail = detail.child(self.tagged(format!("cleanup:recommendation:{rec}"), rec, t.text));
        }
        d = d.child(detail).child(div().h(px(1.)).bg(t.border));
        let view = self.model.cleanup().unwrap();
        let probing = view.probing();
        let none = view.report().findings.is_empty();
        let applicable = view.report().applicable().len();
        let action_of = sel_finding.as_ref().and_then(|f| f.recommendation.action);
        let auth = view.auth();
        let progress = view.progress();
        let login = view.auto().progress();
        let mut left = div()
            .flex()
            .flex_row()
            .gap(px(6.))
            .items_center()
            .child(self.tip(
                if none {
                    "Nothing to probe"
                } else if probing {
                    "Probes are running"
                } else if auth {
                    "Log in to each definition with ssh in BatchMode"
                } else {
                    "Open a TCP connection to each definition's port; no data is sent"
                },
                self.button("cleanup Probe", "Probe", !probing && !none, cx, |this, _, _| {
                    this.model.cleanup_action(CleanupAction::Probe);
                }),
            ))
            .child(self.tip(
                "Probe with ssh -o BatchMode=yes <name> true, as --auth does",
                self.checkbox("Log in with ssh", auth, "Log in with ssh", !probing, cx, move |this, _, _| {
                    this.model.cleanup_action(CleanupAction::Auth(!auth));
                }),
            ));
        if let Some((done, total)) = progress {
            let frac = done as f32 / total.max(1) as f32;
            let text = format!("{done} of {total} probed");
            left = left.child(
                div()
                    .w(px(160.))
                    .h(px(16.))
                    .rounded(px(3.))
                    .bg(t.stripe)
                    .child(div().h_full().w(px(160. * frac)).bg(t.accent))
                    .child(div().absolute().child(self.tagged(format!("cleanup:progress:{text}"), text, t.text))),
            );
        }
        if let Some((done, hosts)) = login {
            let text = format!("logging in to {}: {} so far", plural(hosts, "host"), plural(done, "result"));
            left = left.child(self.tagged(format!("cleanup:login:{text}"), text, t.weak));
        }
        let why = if blocked {
            Some(UNSAVED)
        } else if probing {
            Some("Wait for the probes, or close")
        } else {
            None
        };
        let busy = why.is_some();
        let can_apply = !busy && action_of.is_some_and(|a| a != Fix::Fold);
        let can_fold = !busy && action_of == Some(Fix::Fold);
        let apply_tip = why.unwrap_or(match action_of {
            Some(Fix::Fold) => "A same-target finding folds with Fold",
            Some(_) => "Apply the selected recommendation after a backup",
            None => "The selected finding has nothing to apply",
        });
        let all_tip = why.unwrap_or(if applicable > 0 {
            "Apply every recommendation except folds"
        } else {
            "No finding has a recommendation to apply"
        });
        let fold_tip = why.unwrap_or(if can_fold {
            "Add the other names to the first name's Host line and remove their blocks"
        } else {
            "Select a same-target finding whose settings match"
        });
        let right = div()
            .flex()
            .flex_row()
            .gap(px(6.))
            .child(self.tip(apply_tip, self.button("Apply", "Apply", can_apply, cx, |this, _, _| {
                this.model.cleanup_action(CleanupAction::Apply);
            })))
            .child(self.tip(all_tip, self.button("Apply all", format!("Apply all ({applicable})"), !busy && applicable > 0, cx, |this, _, _| {
                this.model.cleanup_action(CleanupAction::ApplyAll);
            })))
            .child(self.tip(fold_tip, self.button("Fold", "Fold", can_fold, cx, |this, _, _| {
                this.model.cleanup_action(CleanupAction::Fold);
            })))
            .child(self.button("cleanup Close", "Close", true, cx, |this, _, _| {
                this.model.cleanup_action(CleanupAction::Close);
            }));
        d.child(div().flex().flex_row().justify_between().child(left).child(right)).into_any_element()
    }
}

/// `merged: 2 changes from the earlier block, 1 from the later, 1 from both`.
fn merged_state(takes: &[Take]) -> String {
    let n = |t: Take| takes.iter().filter(|x| **x == t).count();
    let mut parts = vec![
        format!("{} change{} from the earlier block", n(Take::Earlier), if n(Take::Earlier) == 1 { "" } else { "s" }),
        format!("{} from the later", n(Take::Later)),
    ];
    if n(Take::Both) > 0 {
        parts.push(format!("{} from both", n(Take::Both)));
    }
    format!("merged: {}", parts.join(", "))
}
