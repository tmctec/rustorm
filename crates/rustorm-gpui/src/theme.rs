//! The window's colors, light and dark, and the editor's highlight palette.

use gpui::{App, Global, Hsla, SharedString, WindowAppearance};
use rustorm_core::SpanKind;

/// The colors every view draws with, kept as a gpui global.
#[derive(Debug, Clone)]
pub struct Theme {
    /// True for the dark palette.
    pub dark: bool,
    /// Window background.
    pub bg: Hsla,
    /// Sidebar, menu bar and status bar background.
    pub panel: Hsla,
    /// Text field background.
    pub field: Hsla,
    /// Normal text.
    pub text: Hsla,
    /// Weak text: inherited values, hints, counts.
    pub weak: Hsla,
    /// Borders and separators.
    pub border: Hsla,
    /// Selected rows, focused fields, the cursor.
    pub accent: Hsla,
    /// A selected row's background.
    pub selected: Hsla,
    /// Text selection.
    pub selection: Hsla,
    /// Every second table row.
    pub stripe: Hsla,
    /// Error text and the destructive button.
    pub error: Hsla,
    /// Warning text ("unsaved changes").
    pub warn: Hsla,
    /// "works" in Cleanup.
    pub good: Hsla,
    /// Button background.
    pub button: Hsla,
    /// Hovered button background.
    pub button_hover: Hsla,
    /// The editor's font family.
    pub mono: SharedString,
}

impl Global for Theme {}

fn hex(rgb: u32) -> Hsla {
    gpui::rgb(rgb).into()
}

impl Theme {
    /// The palette for `dark` or light appearance.
    pub fn new(dark: bool) -> Theme {
        if dark {
            Theme {
                dark,
                bg: hex(0x1b1b1b),
                panel: hex(0x252525),
                field: hex(0x101010),
                text: hex(0xd8d8d8),
                weak: hex(0x8c8c8c),
                border: hex(0x3c3c3c),
                accent: hex(0x5a9bf6),
                selected: hex(0x2f4f7a),
                selection: gpui::rgba(0x5a9bf655).into(),
                stripe: hex(0x212121),
                error: hex(0xf85149),
                warn: hex(0xe3b341),
                good: hex(0x6cd07a),
                button: hex(0x333333),
                button_hover: hex(0x444444),
                mono: "Menlo".into(),
            }
        } else {
            Theme {
                dark,
                bg: hex(0xf8f8f8),
                panel: hex(0xefefef),
                field: hex(0xffffff),
                text: hex(0x1f1f1f),
                weak: hex(0x6e6e6e),
                border: hex(0xcfcfcf),
                accent: hex(0x2463d1),
                selected: hex(0xc9dcf8),
                selection: gpui::rgba(0x2463d140).into(),
                stripe: hex(0xf1f1f1),
                error: hex(0xc62828),
                warn: hex(0x9a6700),
                good: hex(0x1a7f37),
                button: hex(0xe4e4e4),
                button_hover: hex(0xd6d6d6),
                mono: "Menlo".into(),
            }
        }
    }

    /// The palette matching the system appearance.
    pub fn for_appearance(appearance: WindowAppearance) -> Theme {
        Theme::new(matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ))
    }

    /// Installs the palette for the system appearance as the global theme.
    pub fn install(cx: &mut App) {
        let theme = Theme::for_appearance(cx.window_appearance());
        cx.set_global(theme);
    }

    /// The editor color of `kind`, the same palette rustorm-gui draws.
    pub fn span(&self, kind: SpanKind) -> Hsla {
        hex(span_rgb(kind, self.dark))
    }
}

/// The `0xRRGGBB` editor color of `kind` on a dark (`dark`) or light
/// background: one color per kind, ProxyCommand and ProxyJump apart from
/// each other and from Value, each with 4.5:1 contrast.
pub fn span_rgb(kind: SpanKind, dark: bool) -> u32 {
    if dark {
        match kind {
            SpanKind::Comment => 0x8b949e,
            SpanKind::Banner => 0xd2a8ff,
            SpanKind::HostKeyword => 0xff7b72,
            SpanKind::HostName => 0xffa657,
            SpanKind::Alias => 0xe3b341,
            SpanKind::Key => 0x79c0ff,
            SpanKind::Value | SpanKind::Whitespace => 0xd0d7de,
            SpanKind::ProxyCommand => 0x7ee787,
            SpanKind::ProxyJump => 0x56d4dd,
            SpanKind::Unknown => 0xf85149,
        }
    } else {
        match kind {
            SpanKind::Comment => 0x57606a,
            SpanKind::Banner => 0x8250df,
            SpanKind::HostKeyword => 0xcf222e,
            SpanKind::HostName => 0x953800,
            SpanKind::Alias => 0x6f4400,
            SpanKind::Key => 0x0550ae,
            SpanKind::Value | SpanKind::Whitespace => 0x24292f,
            SpanKind::ProxyCommand => 0x116329,
            SpanKind::ProxyJump => 0x055d69,
            SpanKind::Unknown => 0xa40e26,
        }
    }
}
