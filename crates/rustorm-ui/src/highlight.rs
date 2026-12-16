//! The editor's ssh_config highlighting palette, keyed by the core
//! lexer's [`SpanKind`]. A front end lays out `lex_document`'s spans in
//! these colors.

use rustorm_core::SpanKind;

/// Every kind the editor can show, in palette order.
pub const KINDS: [SpanKind; 10] = [
    SpanKind::Comment,
    SpanKind::Banner,
    SpanKind::HostKeyword,
    SpanKind::HostName,
    SpanKind::Alias,
    SpanKind::Key,
    SpanKind::Value,
    SpanKind::ProxyCommand,
    SpanKind::ProxyJump,
    SpanKind::Unknown,
];

/// The color of `kind` as `0xRRGGBB` on a dark (`dark`) or light
/// background. Every kind has its own color, and each palette keeps 4.5:1
/// contrast against the editor background.
pub fn rgb(kind: SpanKind, dark: bool) -> u32 {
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

/// The kind whose color is `hex` in the dark or light palette.
pub fn kind_of_rgb(hex: u32, dark: bool) -> Option<SpanKind> {
    KINDS.into_iter().find(|k| rgb(*k, dark) == hex)
}

/// True when `kind` is also underlined, so it does not rely on color
/// alone.
pub fn underlined(kind: SpanKind) -> bool {
    kind == SpanKind::Unknown
}
