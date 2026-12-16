//! The Combine dialog: merge two or more config files into one. Each
//! conflict resolves automatically where the core's plan decides it
//! (D39–D41), with its reason; the conflicts that need you are shown side
//! by side, line against line, and decided chunk by chunk or whole with
//! Keep or Replace before anything is written. Each file can send its
//! hosts into a section (docs/cli.md, combine).

use std::path::Path;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Button, Color32, FontId, Label, Rect, RichText, Sense, Stroke, TextEdit, Ui, Vec2};
use rustorm_core::{HostDecision, PreviewConflict};
use rustorm_ui::app::CombineAction as Action;
use rustorm_ui::combine::{tilde, CombineView};
use rustorm_ui::diff::{BlockDiff, DiffRow, RowKind, Take};

use super::{set_label, App};

const DIALOG_W: f32 = 900.0;
const ROW_H: f32 = 20.0;
/// The gutter between the two sides of a conflict, holding each chunk's
/// buttons.
const GUTTER_W: f32 = 84.0;

impl App {
    pub(super) fn combine_dialog(&mut self, ctx: &egui::Context) {
        if self.combine.is_none() {
            return;
        }
        self.combine_poll();
        let modal = egui::Modal::new(egui::Id::new("combine"));
        let mut action = None;
        let response = modal.show(ctx, |ui| {
            action = self.draw_combine(ui);
        });
        if action.is_none() && response.should_close() && self.dialog.is_none() {
            action = Some(Action::Close);
        }
        if let Some(a) = action {
            self.combine_action(a);
        }
    }

    fn draw_combine(&mut self, ui: &mut Ui) -> Option<Action> {
        let blocked = self.editor_dirty();
        let home = self.home_dir();
        let automatic = self.automatic_probes();
        let home = home.as_deref();
        let view = self.combine.as_mut()?;
        let mut action = None;
        let weak = ui.visuals().weak_text_color();
        ui.set_width(DIALOG_W);
        ui.horizontal(|ui| {
            ui.heading("Combine files");
            if let Some(enabled) = super::automatic_probe_controls(ui, automatic, view.probing()) {
                action = Some(Action::AutomaticProbe(enabled));
            }
        });
        ui.label(
            RichText::new(
                "Merges every chosen file into the base. Nothing is written until Write.",
            )
            .color(weak),
        );
        let max = (ui.ctx().content_rect().height() - 300.0).clamp(220.0, 640.0);
        egui::ScrollArea::vertical()
            .id_salt("combine-body")
            .max_height(max)
            .min_scrolled_height(max)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_min_height(max);
                ui.add_space(4.0);
                ui.label(RichText::new("Files").strong());
                for i in 0..view.files().len() {
                    let f = view.files()[i].clone();
                    let is_base = view.base() == i;
                    ui.horizontal(|ui| {
                        let base = ui.radio(is_base, "Base");
                        set_label(ui, base.id, &format!("Base {}", f.label));
                        if base.clicked() {
                            action = Some(Action::Base(i));
                        }
                        let mut chosen = f.chosen || is_base;
                        let check = ui.add_enabled(
                            !is_base,
                            egui::Checkbox::new(&mut chosen, "Merge"),
                        );
                        set_label(ui, check.id, &format!("Merge {}", f.label));
                        if check.changed() {
                            action = Some(Action::Choose(i, chosen));
                        }
                        if let Some(section) = view.section_mut(i) {
                            let field = ui
                                .add_enabled(
                                    chosen,
                                    TextEdit::singleline(section)
                                        .hint_text("section")
                                        .desired_width(120.0),
                                )
                                .on_hover_text(
                                    "Every host of this file joins this section; empty keeps the file's own sections",
                                );
                            set_label(ui, field.id, &format!("Section for {}", f.label));
                            if field.changed() {
                                action = Some(Action::Edited);
                            }
                        }
                        let mut text = RichText::new(&f.label).monospace();
                        if f.typed {
                            text = text.italics();
                        }
                        ui.add(Label::new(text).truncate());
                    });
                }
                ui.horizontal(|ui| {
                    let l = ui.label("Add a file:");
                    let field = ui
                        .add(
                            TextEdit::singleline(view.path_entry_mut())
                                .hint_text("~/.ssh/old/config")
                                .desired_width(420.0),
                        )
                        .labelled_by(l.id);
                    set_label(ui, field.id, "File to add");
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui
                        .add_enabled(!view.path_entry().trim().is_empty(), Button::new("Add"))
                        .clicked()
                        || enter
                    {
                        action = Some(Action::AddPath);
                    }
                });
                ui.add_space(6.0);
                ui.label(RichText::new("Output").strong());
                ui.horizontal(|ui| {
                    let base_label = format!("Base ({})", view.files()[view.base()].label);
                    if ui.radio(!view.output_other(), base_label).clicked() {
                        action = Some(Action::Output(false));
                    }
                    let other = ui.radio(view.output_other(), "Another file:");
                    if other.clicked() {
                        action = Some(Action::Output(true));
                    }
                    let field = ui
                        .add_enabled(
                            view.output_other(),
                            TextEdit::singleline(view.output_mut())
                                .hint_text("~/.ssh/config.merged")
                                .desired_width(360.0),
                        )
                        .labelled_by(other.id);
                    set_label(ui, field.id, "Output file");
                    if field.changed() {
                        action = Some(Action::Edited);
                    }
                });
                let mut retire = view.retire();
                let check = ui
                    .checkbox(&mut retire, "Retire merged files")
                    .on_hover_text(
                        "After the write, move each merged file an Include still loads to ~/.ssh/retired/",
                    );
                if check.changed() {
                    action = Some(Action::Retire(retire));
                }
                if view.retire() {
                    if let Some(p) = view.preview() {
                        for input in view.inputs().iter().skip(1) {
                            let label = tilde(input, home);
                            let line = if p.retirable.contains(input) {
                                format!("    {label} moves to ~/.ssh/retired/")
                            } else {
                                format!("    {label} stays: no Include loads it")
                            };
                            ui.label(RichText::new(line).color(weak));
                        }
                    }
                }
                ui.separator();
                draw_preview(ui, view, home, blocked, &mut action);
            });
        ui.separator();
        if let Some(e) = view.error() {
            ui.colored_label(ui.visuals().error_fg_color, format!("⚠ {e}"));
        }
        let (_, footer) = egui::Sides::new().show(
            ui,
            |_ui| {},
            |ui| {
                let mut action = None;
                let hint = if blocked {
                    "Save or discard the editor first"
                } else {
                    view.write_hint().unwrap_or("Name the output file first")
                };
                if ui
                    .add_enabled(!blocked && view.ready(), Button::new("Write"))
                    .on_hover_text("Write the merged text after a backup")
                    .on_disabled_hover_text(hint)
                    .clicked()
                {
                    action = Some(Action::Write);
                }
                if ui.button("Cancel").clicked() {
                    action = Some(Action::Close);
                }
                if !view.ready() || blocked {
                    ui.label(RichText::new(hint).color(weak));
                }
                action
            },
        );
        action.or(footer)
    }
}

/// The preview: the summary, Host * notes, Include warnings, each conflict
/// with both blocks and Keep / Replace, and the merged text.
fn draw_preview(
    ui: &mut Ui,
    view: &CombineView,
    home: Option<&Path>,
    blocked: bool,
    action: &mut Option<Action>,
) {
    let weak = ui.visuals().weak_text_color();
    ui.label(RichText::new("Preview").strong());
    let Some(p) = view.preview() else {
        let text = if view.error().is_some() {
            "No preview: see the message below."
        } else {
            "Choose a base and at least one file to merge into it."
        };
        ui.label(RichText::new(text).color(weak));
        return;
    };
    ui.label(p.report.summary(Some(&view.output_path(home))));
    for a in &p.report.added {
        ui.label(format!(
            "Host *: {} {} added from {}.",
            a.key,
            a.value,
            tilde(&a.from, home)
        ));
    }
    for k in &p.report.skipped {
        ui.label(format!(
            "Host *: {} {} from {} skipped, keeping {}.",
            k.key,
            k.value,
            tilde(&k.from, home),
            k.kept
        ));
    }
    for w in &p.report.includes {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "Include {} in {} still loads {}.",
                w.pattern,
                tilde(&w.file, home),
                tilde(&w.loads, home)
            ),
        );
    }
    if !p.conflicts.is_empty() {
        ui.add_space(4.0);
        let undecided = p.undecided().len();
        ui.label(
            RichText::new(format!(
                "Conflicts: {} · {undecided} undecided",
                p.conflicts.len()
            ))
            .strong(),
        );
        draw_auto(ui, view, action);
    }
    for c in &p.conflicts {
        if c.rule.is_some_and(|r| !r.needs_you()) && !c.explicit {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&c.name).strong());
                ui.label(RichText::new(c.reason.as_deref().unwrap_or_default()).color(weak));
            });
            continue;
        }
        ui.add_space(4.0);
        if let Some(reason) = c.reason.as_deref().filter(|_| !c.explicit) {
            ui.label(RichText::new(reason).color(ui.visuals().warn_fg_color));
        }
        let diff = BlockDiff::new(&c.first_text, &c.second_text);
        let takes = view.takes(&c.name);
        ui.horizontal(|ui| {
            ui.label(RichText::new(&c.name).strong());
            let state = match (c.decision, &takes) {
                (None, _) => RichText::new("undecided").color(ui.visuals().warn_fg_color),
                (Some(_), Some(t)) if c.merged.is_some() => {
                    RichText::new(merged_state(t)).color(weak)
                }
                (Some(HostDecision::Keep), _) => {
                    RichText::new("keep the earlier block").color(weak)
                }
                (Some(HostDecision::Replace), _) => {
                    RichText::new("replace with the later block").color(weak)
                }
            };
            ui.label(state);
        });
        draw_diff(ui, c, &diff, takes.as_deref(), home, blocked, action);
        ui.horizontal(|ui| {
            let decided = view.decision(&c.name);
            for (word, value, hover) in [
                (
                    "Keep",
                    HostDecision::Keep,
                    format!(
                        "Keep the block from {}; drop the later one",
                        tilde(&c.first, home)
                    ),
                ),
                (
                    "Replace",
                    HostDecision::Replace,
                    format!(
                        "Put the block from {} in the earlier block's place",
                        tilde(&c.second, home)
                    ),
                ),
            ] {
                let resp = ui
                    .add_enabled(!blocked, Button::selectable(decided == Some(value), word))
                    .on_hover_text(hover);
                set_label(ui, resp.id, &format!("{word} {}", c.name));
                if resp.clicked() {
                    *action = Some(Action::Decide(c.name.clone(), value));
                }
            }
        });
    }
    ui.add_space(4.0);
    egui::CollapsingHeader::new("Merged text")
        .id_salt("combine-merged")
        .default_open(true)
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("combine-text")
                .max_height(260.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for line in p.text.lines() {
                        ui.add_sized(
                            [DIALOG_W - 40.0, ROW_H - 4.0],
                            Label::new(RichText::new(line).monospace()).truncate(),
                        );
                    }
                });
        });
}

/// `merged: 2 changes from the earlier block, 1 from the later, 1 from both`.
fn merged_state(takes: &[Take]) -> String {
    let n = |t: Take| takes.iter().filter(|x| **x == t).count();
    let mut parts = vec![
        format!(
            "{} change{} from the earlier block",
            n(Take::Earlier),
            if n(Take::Earlier) == 1 { "" } else { "s" }
        ),
        format!("{} from the later", n(Take::Later)),
    ];
    if n(Take::Both) > 0 {
        parts.push(format!("{} from both", n(Take::Both)));
    }
    format!("merged: {}", parts.join(", "))
}

/// The fills of the side-by-side view, for light and dark themes.
struct Palette {
    changed: Color32,
    span: Color32,
    one_side: Color32,
    filler: Color32,
}

impl Palette {
    fn of(ui: &Ui) -> Palette {
        if ui.visuals().dark_mode {
            Palette {
                changed: Color32::from_rgb(30, 50, 80),
                span: Color32::from_rgb(52, 88, 140),
                one_side: Color32::from_rgb(28, 66, 40),
                filler: Color32::from_gray(38),
            }
        } else {
            Palette {
                changed: Color32::from_rgb(221, 234, 251),
                span: Color32::from_rgb(166, 198, 242),
                one_side: Color32::from_rgb(212, 240, 212),
                filler: Color32::from_gray(238),
            }
        }
    }
}

/// One side of one row: its fill, then its text, the differing span
/// marked; a side the decision drops is struck through and dimmed.
#[allow(clippy::too_many_arguments)]
fn paint_cell(ui: &Ui, rect: Rect, row: &DiffRow, earlier: bool, dropped: bool, pal: &Palette) {
    let text = if earlier { &row.earlier } else { &row.later };
    let fill = match (row.kind, text) {
        (RowKind::Equal, _) => Color32::TRANSPARENT,
        (_, None) => pal.filler,
        (RowKind::Changed, _) => pal.changed,
        _ => pal.one_side,
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, fill);
    let Some(text) = text else {
        return;
    };
    let font = FontId::monospace(12.0);
    let mut color = ui.visuals().text_color();
    if dropped {
        color = ui.visuals().weak_text_color();
    }
    let strike = if dropped {
        Stroke::new(1.0, color)
    } else {
        Stroke::NONE
    };
    let plain = TextFormat {
        font_id: font.clone(),
        color,
        strikethrough: strike,
        ..Default::default()
    };
    let mut job = LayoutJob::default();
    let span = row
        .spans
        .as_ref()
        .map(|(a, b)| if earlier { a.clone() } else { b.clone() });
    match span {
        Some(r) if !r.is_empty() => {
            job.append(&text[..r.start], 0.0, plain.clone());
            job.append(
                &text[r.clone()],
                0.0,
                TextFormat {
                    background: pal.span,
                    ..plain.clone()
                },
            );
            job.append(&text[r.end..], 0.0, plain);
        }
        _ => job.append(text, 0.0, plain),
    }
    job.wrap = TextWrapping {
        max_width: rect.width() - 8.0,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let pos = rect.left_center() + Vec2::new(4.0, -galley.size().y / 2.0);
    painter.galley(pos, galley, color);
}

/// A chunk button's glyph, painted so no font needs it: a triangle
/// pointing at the side it takes, or a plus for both.
fn paint_glyph(ui: &Ui, rect: Rect, take: Take) {
    let c = rect.center();
    let color = ui.visuals().text_color();
    let painter = ui.painter();
    match take {
        Take::Both => {
            let s = Stroke::new(1.5, color);
            painter.line_segment([c - Vec2::new(5.0, 0.0), c + Vec2::new(5.0, 0.0)], s);
            painter.line_segment([c - Vec2::new(0.0, 5.0), c + Vec2::new(0.0, 5.0)], s);
        }
        Take::Earlier | Take::Later => {
            let d = if take == Take::Earlier { -1.0 } else { 1.0 };
            let points = vec![
                c + Vec2::new(5.0 * d, 0.0),
                c + Vec2::new(-4.0 * d, -5.0),
                c + Vec2::new(-4.0 * d, 5.0),
            ];
            painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
        }
    }
}

/// A conflict side by side, as Meld shows two files: the earlier block
/// on the left, the later on the right, equal lines on one row, changed
/// lines tinted with the differing characters marked, and a line only
/// one side has opposite a gap. The gutter beside each chunk holds ◀
/// (take the earlier lines), + (both) and ▶ (the later lines); once
/// decided, the lines the merged block drops are struck through.
fn draw_diff(
    ui: &mut Ui,
    c: &PreviewConflict,
    diff: &BlockDiff,
    takes: Option<&[Take]>,
    home: Option<&Path>,
    blocked: bool,
    action: &mut Option<Action>,
) {
    let pal = Palette::of(ui);
    let width = ui.available_width().min(DIALOG_W - 24.0);
    let side = (width - GUTTER_W) / 2.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (word, file, w) in [
            ("earlier", Some(&c.first), side),
            ("", None, GUTTER_W),
            ("later", Some(&c.second), side),
        ] {
            let text = file.map_or(String::new(), |f| format!("{word}  {}", tilde(f, home)));
            ui.allocate_ui_with_layout(
                Vec2::new(w, ROW_H),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(w);
                    ui.add_space(4.0);
                    ui.add(Label::new(RichText::new(text).strong()).truncate());
                },
            );
        }
    });
    let spacing = ui.spacing().item_spacing.y;
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut started = std::collections::HashSet::new();
    for (n, row) in diff.rows.iter().enumerate() {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, ROW_H), Sense::hover());
        let left = Rect::from_min_size(rect.min, Vec2::new(side, ROW_H));
        let gutter = Rect::from_min_size(left.right_top(), Vec2::new(GUTTER_W, ROW_H));
        let right = Rect::from_min_size(gutter.right_top(), Vec2::new(side, ROW_H));
        let take = row
            .chunk
            .and_then(|k| takes.and_then(|t| t.get(k).copied()));
        let dropped = |earlier| take.is_some_and(|t| !BlockDiff::keeps(t, earlier));
        for (rect, earlier) in [(left, true), (right, false)] {
            paint_cell(ui, rect, row, earlier, dropped(earlier), &pal);
            let text = if earlier { &row.earlier } else { &row.later };
            if let Some(text) = text {
                let id = ui.id().with(("diff", &c.name, n, earlier));
                let resp = ui.interact(rect, id, Sense::hover());
                let side = if earlier { "earlier" } else { "later" };
                let state = if dropped(earlier) { ", dropped" } else { "" };
                set_label(ui, resp.id, &format!("{side}: {text}{state}"));
                if text.chars().count() * 7 > rect.width() as usize {
                    resp.on_hover_text(text);
                }
            }
        }
        let Some(k) = row.chunk.filter(|k| started.insert(*k)) else {
            continue;
        };
        let mut x = gutter.left() + 4.0;
        for (value, hover) in [
            (Take::Earlier, "Use the earlier lines of this change"),
            (
                Take::Both,
                "Use both: the earlier lines, then the later lines",
            ),
            (Take::Later, "Use the later lines of this change"),
        ] {
            let at = Rect::from_min_size(egui::pos2(x, gutter.top()), Vec2::new(24.0, ROW_H));
            x += 26.0;
            let resp = ui
                .put(at, Button::selectable(take == Some(value), "").small())
                .on_hover_text(hover);
            paint_glyph(ui, at, value);
            let word = match value {
                Take::Earlier => "earlier",
                Take::Both => "both",
                Take::Later => "later",
            };
            set_label(
                ui,
                resp.id,
                &format!("Use {word} for change {} of {}", k + 1, c.name),
            );
            if resp.clicked() && !blocked {
                *action = Some(Action::Take(c.name.clone(), k, value));
            }
        }
    }
    ui.spacing_mut().item_spacing.y = spacing;
}

/// The automatic line of the preview: the count of conflicts the plan
/// resolved and of those that need you, and Probe while a contradicting
/// conflict was not logged in to.
fn draw_auto(ui: &mut Ui, view: &CombineView, action: &mut Option<Action>) {
    let Some(auto) = view.auto() else {
        return;
    };
    let weak = ui.visuals().weak_text_color();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Automatic").strong());
        if let Some(summary) = view.auto_summary() {
            ui.label(summary);
        }
        let probing = auto.probing();
        if ui
            .add_enabled(!probing && auto.unprobed() > 0, Button::new("Probe"))
            .on_hover_text(
                "Log in with ssh to each definition of the hosts whose values contradict",
            )
            .on_disabled_hover_text(if probing {
                "Probes are running"
            } else {
                "No conflict needs a probe"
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
    });
}
