//! The Cleanup dialog: every duplicate host in the workspace, probed on a
//! background thread, applied through the reconcile engine (docs/cli.md,
//! cleanup). Same-name sets carry the automatic resolution (D39–D41): the
//! dialog counts what resolves automatically and what needs you, Apply all
//! writes every automatic resolution, and with Log in with ssh the
//! contradicting sets are decided by login (D40).

use egui::{Button, Color32, Label, RichText, Ui};
use rustorm_core::{Action as Fix, FindingKind};

use rustorm_ui::app::CleanupAction as Action;
use rustorm_ui::cleanup::{recommendation_text, CleanupView};

use super::{set_label, App};

const DIALOG_W: f32 = 900.0;
const ROW_H: f32 = 20.0;

fn status_color(ui: &Ui, text: &str) -> Color32 {
    match text {
        "works" => {
            if ui.visuals().dark_mode {
                Color32::from_rgb(0x6c, 0xd0, 0x7a)
            } else {
                Color32::from_rgb(0x1a, 0x7f, 0x37)
            }
        }
        "probing…" | "not probed" | "needs --auth" => ui.visuals().weak_text_color(),
        _ => ui.visuals().error_fg_color,
    }
}

impl App {
    pub(super) fn cleanup_dialog(&mut self, ctx: &egui::Context) {
        let Some(view) = &mut self.cleanup else {
            return;
        };
        view.poll();
        let modal = egui::Modal::new(egui::Id::new("cleanup"));
        let mut action = None;
        let response = modal.show(ctx, |ui| {
            if let Some(view) = &self.cleanup {
                action = self.draw_cleanup(ui, view);
            }
        });
        if action.is_none() && response.should_close() && self.dialog.is_none() {
            action = Some(Action::Close);
        }
        if let Some(a) = action {
            self.cleanup_action(a);
        }
    }

    fn draw_cleanup(&self, ui: &mut Ui, view: &CleanupView) -> Option<Action> {
        let mut action = None;
        let blocked = self.editor_dirty();
        let weak = ui.visuals().weak_text_color();
        ui.set_width(DIALOG_W);
        ui.heading("Clean up duplicates");
        ui.label(view.report().summary());
        if !view.report().findings.is_empty() {
            ui.label(view.auto_summary());
            if let Some(enabled) =
                super::automatic_probe_controls(ui, self.automatic_probes(), view.auto().probing())
            {
                action = Some(Action::AutomaticProbe(enabled));
            }
        }
        for m in view.messages() {
            ui.label(m);
        }
        if let Some(e) = view.error() {
            ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {e}"));
        }
        ui.add_space(4.0);
        let need_you = view.auto().need_you();
        if !need_you.is_empty() {
            ui.label(RichText::new("Need your choice").strong());
            egui::ScrollArea::vertical()
                .id_salt("cleanup-choices")
                .max_height(85.0)
                .show(ui, |ui| {
                    for i in need_you {
                        let item = &view.auto().plan().items[i];
                        ui.label(item.line());
                        ui.horizontal_wrapped(|ui| {
                            for (s, side) in item.sides.iter().enumerate() {
                                let label = format!("Use {}:{}", side.block.label, side.block.line);
                                let button = ui.add_enabled(!view.probing(), Button::new(&label));
                                set_label(ui, button.id, &format!("{label} for {}", item.name));
                                if button.clicked() {
                                    action = Some(Action::Choose(i, s));
                                }
                            }
                        });
                    }
                });
            ui.separator();
        }
        let widths = [110.0, 260.0, 500.0];
        if !view.report().findings.is_empty() {
            ui.horizontal(|ui| {
                for (w, title) in widths.iter().zip(["Kind", "Hosts", "Recommendation"]) {
                    ui.add_sized([*w, ROW_H], Label::new(RichText::new(title).strong()));
                }
            });
        }
        egui::ScrollArea::vertical()
            .id_salt("cleanup-list")
            .max_height(180.0)
            .min_scrolled_height(180.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_min_height(180.0);
                for (i, f) in view.report().findings.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add_sized([widths[0], ROW_H], Label::new(f.kind.label()));
                        let resp = ui.add_sized(
                            [widths[1], ROW_H],
                            Button::selectable(view.selected() == Some(i), f.names.join(", ")),
                        );
                        set_label(
                            ui,
                            resp.id,
                            &format!("{}: {}", f.kind.label(), f.names.join(", ")),
                        );
                        if resp.clicked() {
                            action = Some(Action::Select(i));
                        }
                        let text = recommendation_text(&f.recommendation.text);
                        let color = if f.recommendation.action.is_some() {
                            ui.visuals().text_color()
                        } else {
                            weak
                        };
                        ui.add_sized(
                            [widths[2], ROW_H],
                            Label::new(RichText::new(text).color(color)).truncate(),
                        );
                    });
                }
            });
        ui.separator();
        let selected = view.selected_finding();
        egui::ScrollArea::vertical()
            .id_salt("cleanup-detail")
            .max_height(150.0)
            .min_scrolled_height(150.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_min_height(150.0);
                if let Some(f) = selected {
                    ui.label(RichText::new(f.heading()).strong());
                    egui::Grid::new("cleanup-defs")
                        .num_columns(4)
                        .spacing([16.0, 4.0])
                        .show(ui, |ui| {
                            for d in &f.definitions {
                                let lead = if f.kind == FindingKind::SameTarget {
                                    d.name.clone()
                                } else {
                                    d.role.label().to_string()
                                };
                                ui.label(RichText::new(&lead).monospace());
                                ui.label(
                                    RichText::new(format!("{}:{}", d.block.label, d.block.line))
                                        .monospace(),
                                );
                                ui.label(RichText::new(&d.target).monospace());
                                let status = view.status_text(d);
                                let resp = ui.label(
                                    RichText::new(format!("● {status}"))
                                        .color(status_color(ui, status)),
                                );

                                if let Some(detail) = &d.detail {
                                    resp.on_hover_text(detail);
                                }
                                ui.end_row();
                            }
                        });
                    ui.add_space(4.0);
                    ui.label(format!(
                        "Recommendation: {}.",
                        recommendation_text(&f.recommendation.text)
                    ));
                }
            });
        ui.separator();
        let probing = view.probing();
        let none = view.report().findings.is_empty();
        let applicable = view.report().applicable().len();
        let action_of = selected.and_then(|f| f.recommendation.action);
        let (left, right) = egui::Sides::new().show(
            ui,
            |ui| {
                let mut action = None;
                if ui
                    .add_enabled(!probing && !none, Button::new("Probe"))
                    .on_hover_text(if view.auth() {
                        "Log in to each definition with ssh in BatchMode"
                    } else {
                        "Open a TCP connection to each definition's port; no data is sent"
                    })
                    .on_disabled_hover_text(if none {
                        "Nothing to probe"
                    } else {
                        "Probes are running"
                    })
                    .clicked()
                {
                    action = Some(Action::Probe);
                }
                let mut auth = view.auth();
                if ui
                    .add_enabled(!probing, egui::Checkbox::new(&mut auth, "Log in with ssh"))
                    .on_hover_text("Probe with ssh -o BatchMode=yes <name> true, as --auth does")
                    .changed()
                {
                    action = Some(Action::Auth(auth));
                }
                if let Some((done, total)) = view.progress() {
                    ui.add(
                        egui::ProgressBar::new(done as f32 / total.max(1) as f32)
                            .desired_width(160.0)
                            .text(format!("{done} of {total} probed")),
                    );
                }
                if let Some((done, hosts)) = view.auto().progress() {
                    ui.label(
                        RichText::new(format!(
                            "logging in to {hosts} host{}: {done} result{} so far",
                            if hosts == 1 { "" } else { "s" },
                            if done == 1 { "" } else { "s" }
                        ))
                        .color(weak),
                    );
                }
                action
            },
            |ui| {
                let mut action = None;
                let busy = if blocked {
                    Some("Save or discard the editor first")
                } else if probing {
                    Some("Wait for the probes, or close")
                } else {
                    None
                };
                let can_apply = busy.is_none() && action_of.is_some_and(|a| a != Fix::Fold);
                if ui
                    .add_enabled(can_apply, Button::new("Apply"))
                    .on_hover_text("Apply the selected recommendation after a backup")
                    .on_disabled_hover_text(busy.unwrap_or(match action_of {
                        Some(Fix::Fold) => "A same-target finding folds with Fold",
                        _ => "The selected finding has nothing to apply",
                    }))
                    .clicked()
                {
                    action = Some(Action::Apply);
                }
                if ui
                    .add_enabled(
                        busy.is_none() && applicable > 0,
                        Button::new(format!("Apply all ({applicable})")),
                    )
                    .on_hover_text("Apply every recommendation except folds")
                    .on_disabled_hover_text(
                        busy.unwrap_or("No finding has a recommendation to apply"),
                    )
                    .clicked()
                {
                    action = Some(Action::ApplyAll);
                }
                if ui
                    .add_enabled(
                        busy.is_none() && action_of == Some(Fix::Fold),
                        Button::new("Fold"),
                    )
                    .on_hover_text(
                        "Add the other names to the first name's Host line and remove their blocks",
                    )
                    .on_disabled_hover_text(
                        busy.unwrap_or("Select a same-target finding whose settings match"),
                    )
                    .clicked()
                {
                    action = Some(Action::Fold);
                }
                if ui.button("Close").clicked() {
                    action = Some(Action::Close);
                }
                action
            },
        );
        action.or(left).or(right)
    }
}
