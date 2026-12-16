//! rustorm-gpui: the gpui desktop interface to rustorm, beside the egui
//! rustorm-gui, with the same layout, controls, flows and written bytes.
//!
//! [`RustormWindow`] draws the toolkit-free [`model::App`]; [`open`] opens
//! it in a window. See docs/gui.md.

pub mod actions;
#[cfg(target_os = "macos")]
pub mod bench;
mod dialogs;
pub mod frame;
pub mod input;
pub mod theme;
pub mod window;

use gpui::{px, size, App, AppContext, Bounds, Entity, WindowBounds, WindowHandle, WindowOptions, TitlebarOptions};

/// The window's state, shared with rustorm-gui.
pub use rustorm_ui::app as model;
pub use window::RustormWindow;

/// The default window size, in points.
pub const DEFAULT_SIZE: (f32, f32) = (1200., 760.);
/// The minimum window size, in points.
pub const MIN_SIZE: (f32, f32) = (900., 560.);

/// Installs the theme, the key bindings and the menus.
pub fn init(cx: &mut App) {
    theme::Theme::install(cx);
    input::bind_keys(cx);
    actions::bind_keys(cx);
    cx.set_menus(actions::menus());
}

/// Opens the rustorm window over `model` at `size` (points).
pub fn open(cx: &mut App, model: model::App, size_pt: (f32, f32)) -> anyhow::Result<WindowHandle<RustormWindow>> {
    let bounds = Bounds::centered(None, size(px(size_pt.0), px(size_pt.1)), cx);
    let title = model.title();
    let handle = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
            titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| RustormWindow::new(model, window, cx)),
    )?;
    Ok(handle)
}

/// The view inside `handle`.
pub fn view(handle: &WindowHandle<RustormWindow>, cx: &mut App) -> Option<Entity<RustormWindow>> {
    handle.update(cx, |_, _, cx| cx.entity()).ok()
}
