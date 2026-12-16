//! ssh_config syntax highlighting for the editor, driven by the core lexer
//! and the palette of [`rustorm_ui::highlight`].

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Stroke};
use rustorm_core::{lex_document, SpanKind};
use rustorm_ui::highlight::{kind_of_rgb, rgb, underlined};

/// The color of `kind` on a dark (`dark`) or light background. Every kind
/// the editor can show has its own color, and each palette keeps 4.5:1
/// contrast against egui's editor background.
pub fn color(kind: SpanKind, dark: bool) -> Color32 {
    let hex = rgb(kind, dark);
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Lays out `text` as a [`LayoutJob`] with one section per lexer span,
/// colored by its [`SpanKind`]. Unknown text is also underlined, so it does
/// not rely on color alone.
pub fn highlight_job(text: &str, dark: bool, font: FontId) -> LayoutJob {
    let mut job = LayoutJob::default();
    for span in lex_document(text) {
        let mut format = TextFormat::simple(font.clone(), color(span.kind, dark));
        if underlined(span.kind) {
            format.underline = Stroke::new(1.0, color(span.kind, dark));
        }
        job.append(&text[span.start..span.end], 0.0, format);
    }
    job
}

/// The [`SpanKind`] each section of a job built by [`highlight_job`]
/// carries, found by its color.
pub fn kind_of(color32: Color32, dark: bool) -> Option<SpanKind> {
    let [r, g, b, _] = color32.to_array();
    kind_of_rgb(
        (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
        dark,
    )
}
