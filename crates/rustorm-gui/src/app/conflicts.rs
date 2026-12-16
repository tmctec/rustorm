//! The Conflicts dialog: every host defined in two workspace files. The
//! automatic panel on top shows the core's resolution plan (D39–D41): how
//! many hosts resolve automatically, the reason for each, one Apply for
//! all of them, and the hosts that need you, each with a choice of side.
//! Below it, each pair of the reconcile report, live and copy, can be
//! decided by hand (docs/cli.md, reconcile).

use egui::{Button, Color32, Label, RichText, Ui};
use rustorm_core::{Outcome, Pair, PairKind, Pick};
use rustorm_ui::app::ConflictAction as Action;
use rustorm_ui::conflicts::{differs, ConflictsView, RetireView};

use super::{set_label, App};
use crate::auto::AutoPlan;

const DIALOG_W: f32 = 900.0;
const SIDE_W: f32 = 440.0;
const ROW_H: f32 = 20.0;

impl App {
    pub(super) fn conflicts_dialog(&mut self, ctx: &egui::Context) {
        let Some(view) = &mut self.conflicts else {
            return;
        };
        view.auto_mut().poll();
        let modal = egui::Modal::new(egui::Id::new("conflicts"));
        let mut action = None;
        let response = modal.show(ctx, |ui| {
            if let Some(view) = &self.conflicts {
                action = self.draw_conflicts(ui, view);
            }
        });
        if action.is_none() && response.should_close() && self.dialog.is_none() {
            action = Some(Action::Close);
        }
        if let Some(a) = action {
            self.conflict_action(a);
        }
    }

    fn draw_conflicts(&self, ui: &mut Ui, view: &ConflictsView) -> Option<Action> {
        let mut action = None;
        let blocked = self.editor_dirty();
        let weak = ui.visuals().weak_text_color();
        ui.set_width(DIALOG_W);
        ui.heading("Conflicts");
        ui.label(view.summary());
        if let Some(e) = view.error() {
            ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {e}"));
        }
        ui.add_space(4.0);
        draw_auto(
            ui,
            view.auto(),
            blocked,
            self.automatic_probes(),
            &mut action,
        );
        ui.separator();
        ui.label(RichText::new("By pair").strong());
        let widths = [200.0, 250.0, 250.0, 170.0];
        ui.horizontal(|ui| {
            for (w, title) in widths.iter().zip(["Host", "Live", "Copy", "Kind"]) {
                ui.add_sized([*w, ROW_H], Label::new(RichText::new(title).strong()));
            }
        });
        egui::ScrollArea::vertical()
            .id_salt("conflicts-list")
            .max_height(200.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for i in view.order() {
                    let p = &view.report().items[i];
                    ui.horizontal(|ui| {
                        let resp = ui.add_sized(
                            [widths[0], ROW_H],
                            Button::selectable(view.selected_index() == Some(i), &p.name),
                        );
                        set_label(ui, resp.id, &format!("{} in {}", p.name, p.copy.label));
                        if resp.clicked() {
                            action = Some(Action::Select(i));
                        }
                        let live = p.live.as_ref().map_or("—".to_string(), |l| l.label.clone());
                        ui.add_sized([widths[1], ROW_H], Label::new(live).truncate());
                        ui.add_sized([widths[2], ROW_H], Label::new(&p.copy.label).truncate());
                        let kind = view.kind_text(p);
                        let text = if view.is_open(p) {
                            RichText::new(kind).color(ui.visuals().warn_fg_color)
                        } else {
                            RichText::new(kind).color(weak)
                        };
                        ui.add_sized([widths[3], ROW_H], Label::new(text));
                    });
                }
            });
        ui.separator();
        if let Some(p) = view.selected() {
            self.draw_pair(ui, view, p, blocked, &mut action);
        }
        ui.separator();
        match view.retire() {
            Some(r) => draw_retire(ui, r, blocked, &mut action),
            None => {
                ui.horizontal(|ui| {
                    let selected = view.selected();
                    let file_identical = view.file_has_identical();
                    let hover = selected.map_or(String::new(), |s| {
                        format!("Remove every identical copy from {}", s.copy.label)
                    });
                    if ui
                        .add_enabled(!blocked && file_identical, Button::new("Drop identical"))
                        .on_hover_text(hover)
                        .clicked()
                    {
                        action = Some(Action::DropIdentical);
                    }
                    if let Some(s) = selected {
                        let name = s
                            .copy
                            .file
                            .file_name()
                            .map_or(String::new(), |n| n.to_string_lossy().to_string());
                        if ui
                            .add_enabled(
                                !blocked && s.copy.index != 0,
                                Button::new(format!("Retire {name}")),
                            )
                            .on_hover_text(format!(
                                "Move {} to ~/.ssh/retired/ once every host in it is resolved",
                                s.copy.label
                            ))
                            .clicked()
                        {
                            action = Some(Action::AskRetire);
                        }
                    }
                    if ui.button("Close").clicked() {
                        action = Some(Action::Close);
                    }
                });
            }
        }
        action
    }

    /// The selected pair: both blocks side by side, live on the left, the
    /// differing lines highlighted; the decision buttons; and for a
    /// conflict the per-key chooser.
    fn draw_pair(
        &self,
        ui: &mut Ui,
        view: &ConflictsView,
        p: &Pair,
        blocked: bool,
        action: &mut Option<Action>,
    ) {
        let weak = ui.visuals().weak_text_color();
        let mark = Color32::from_rgba_unmultiplied(230, 160, 0, 60);
        if let Some(note) = &p.note {
            ui.label(RichText::new(format!("note: {note}")).color(weak));
        }
        ui.horizontal_top(|ui| {
            let sides = [("live", p.live.as_ref()), ("copy", Some(&p.copy))];
            for (side, block) in sides {
                ui.vertical(|ui| {
                    ui.set_width(SIDE_W);
                    let Some(b) = block else {
                        ui.label(RichText::new("live  (no other file defines it)").strong());
                        return;
                    };
                    ui.label(RichText::new(format!("{side}  {}:{}", b.label, b.line)).strong());
                    egui::ScrollArea::vertical()
                        .id_salt(("conflicts-side", side))
                        .max_height(200.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for line in b.text.lines() {
                                let mut text = RichText::new(line).monospace();
                                if differs(p, line) {
                                    text = text.background_color(mark);
                                }
                                ui.label(text);
                            }
                        });
                });
            }
        });
        ui.add_space(4.0);
        if p.kind == PairKind::Conflict {
            ui.label(RichText::new("Per key").strong());
            for (k, (diff, pick)) in p.keys.iter().zip(view.picks()).enumerate() {
                ui.horizontal(|ui| {
                    let values = |v: &[String]| {
                        if v.is_empty() {
                            "(unset)".to_string()
                        } else {
                            v.join("; ")
                        }
                    };
                    ui.add_sized([150.0, ROW_H], Label::new(&diff.key).truncate());
                    ui.add_sized(
                        [250.0, ROW_H],
                        Label::new(RichText::new(values(&diff.live)).monospace()).truncate(),
                    );
                    ui.add_sized(
                        [250.0, ROW_H],
                        Label::new(RichText::new(values(&diff.copy)).monospace()).truncate(),
                    );
                    for (word, value) in [("live", Pick::Live), ("copy", Pick::Copy)] {
                        let resp =
                            ui.add_enabled(!blocked, Button::selectable(*pick == value, word));
                        set_label(ui, resp.id, &format!("{} {word}", diff.key));
                        if resp.clicked() {
                            *action = Some(Action::Pick(k, value));
                        }
                    }
                });
            }
        } else {
            ui.label(
                RichText::new("identical: Drop identical removes the copy from its file")
                    .color(weak),
            );
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let conflict = p.kind == PairKind::Conflict;
            if conflict {
                if ui
                    .add_enabled(!blocked, Button::new("Keep live"))
                    .on_hover_text(format!(
                        "Keep {}; write nothing",
                        p.live.as_ref().map_or("", |l| l.label.as_str())
                    ))
                    .clicked()
                {
                    *action = Some(Action::KeepLive);
                }
                if ui
                    .add_enabled(!blocked, Button::new("Take copy"))
                    .on_hover_text(
                        "The live block takes the copy's settings; its Host line and place stay",
                    )
                    .clicked()
                {
                    *action = Some(Action::TakeCopy);
                }
                if ui
                    .add_enabled(!blocked, Button::new("Apply keys"))
                    .on_hover_text("Take the keys marked copy; keep the rest")
                    .clicked()
                {
                    *action = Some(Action::ApplyKeys);
                }
            }
            if ui.button("Skip").clicked() {
                *action = Some(Action::Skip);
            }
        });
    }
}

/// The automatic panel: the plan's count, Probe and Apply, then one reason
/// line per host. A host that needs you offers one Use button per side.
fn draw_auto(
    ui: &mut Ui,
    auto: &AutoPlan,
    blocked: bool,
    automatic_ssh_probes: bool,
    action: &mut Option<Action>,
) {
    let weak = ui.visuals().weak_text_color();
    let plan = auto.plan();
    let probing = auto.probing();
    let resolved = auto.resolved().len();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Automatic").strong());
        ui.label(auto.summary());
        let unprobed = auto.unprobed();
        if ui
            .add_enabled(!probing && unprobed > 0, Button::new("Probe"))
            .on_hover_text(
                "Log in with ssh to each definition of the hosts whose values contradict",
            )
            .on_disabled_hover_text(if probing {
                "Probes are running"
            } else {
                "No host needs a probe"
            })
            .clicked()
        {
            *action = Some(Action::Probe);
        }
        if let Some((done, hosts)) = auto.progress() {
            ui.label(
                RichText::new(format!(
                    "probing {hosts} host{}: {done} result{} so far",
                    if hosts == 1 { "" } else { "s" },
                    if done == 1 { "" } else { "s" }
                ))
                .color(weak),
            );
        }
        let hint = if blocked {
            "Save or discard the editor first"
        } else if probing {
            "Wait for the probes, or close"
        } else {
            "No host is resolved"
        };
        if ui
            .add_enabled(
                !blocked && !probing && resolved > 0,
                Button::new(format!("Apply ({resolved})")),
            )
            .on_hover_text("Write every resolved host after a backup")
            .on_disabled_hover_text(hint)
            .clicked()
        {
            *action = Some(Action::ApplyAuto);
        }
    });
    if let Some(enabled) = super::automatic_probe_controls(ui, automatic_ssh_probes, probing) {
        *action = Some(Action::AutomaticProbe(enabled));
    }
    egui::ScrollArea::vertical()
        .id_salt("conflicts-auto")
        .max_height(110.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (i, it) in plan.items.iter().enumerate() {
                if it.outcome == Outcome::Resolved {
                    ui.label(RichText::new(it.line()).color(weak));
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.label(RichText::new(it.line()).color(ui.visuals().warn_fg_color));
                    for (s, side) in it.sides.iter().enumerate() {
                        let word = format!("Use {}:{}", side.block.label, side.block.line);
                        let resp = ui.add_enabled(!probing, Button::new(&word));
                        set_label(ui, resp.id, &format!("{word} for {}", it.name));
                        if resp.clicked() {
                            *action = Some(Action::Choose(i, s));
                        }
                    }
                });
            }
        });
}

/// The Retire confirmation; once refused, what blocks it, with Add and
/// Leave out on each orphan.
fn draw_retire(ui: &mut Ui, r: &RetireView, blocked: bool, action: &mut Option<Action>) {
    ui.heading(format!("Retire {}?", r.label));
    ui.label("It moves to ~/.ssh/retired/ and leaves the Include glob. No file is deleted.");
    if r.refused {
        if r.blockers.is_empty() {
            ui.label("Nothing blocks it now.");
        } else {
            ui.colored_label(
                ui.visuals().error_fg_color,
                format!("Not retired; undecided: {}.", r.blockers.join(", ")),
            );
            for b in &r.blockers {
                ui.label(RichText::new(format!("• {b}")).monospace());
            }
        }
        for (i, o) in r.orphans.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.add_sized([200.0, ROW_H], Label::new(format!("orphan {}", o.name)));
                let add = ui.add_enabled(!blocked, Button::new("Add"));
                set_label(ui, add.id, &format!("Add {}", o.name));
                if add.clicked() {
                    *action = Some(Action::AddOrphan(i));
                }
                let out = ui.add_enabled(!blocked, Button::new("Leave out"));
                set_label(ui, out.id, &format!("Leave out {}", o.name));
                if out.clicked() {
                    *action = Some(Action::LeaveOut(i));
                }
            });
        }
    }
    ui.horizontal(|ui| {
        if ui.button("Cancel").clicked() {
            *action = Some(Action::CancelRetire);
        }
        if ui.add_enabled(!blocked, Button::new("Retire")).clicked() {
            *action = Some(Action::Retire);
        }
    });
}
