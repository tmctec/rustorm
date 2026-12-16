//! `--bench`: runs the shared benchmark script in the gpui window.

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;

use gpui::{App, Entity, Window};
use rustorm_ui::bench::{Bench, Scenario, WINDOW};

use crate::model::App as Model;
use crate::RustormWindow;

/// One frame. gpui calls this from the display link, right before it draws
/// the window if anything changed, so the draw that follows shows the model
/// as it is here.
fn frame(
    bench: Rc<RefCell<Bench>>,
    view: Entity<RustormWindow>,
    window: &mut Window,
    cx: &mut App,
) {
    let step = view.update(cx, |v, cx| {
        let y = v.table_scroll_y().into();
        let mut bench = bench.borrow_mut();
        let step = bench.frame_begin(&mut v.model, y);
        if step.redraw {
            cx.notify();
        }
        bench.frame_built(&v.model);
        step
    });
    if step.watch {
        window.on_next_frame(move |window, cx| frame(bench, view, window, cx));
    }
}

/// Runs `scenario` over `model`, prints its report and exits.
pub fn run(mut model: Model, scenario: Scenario) -> ExitCode {
    let bench = match Bench::new(scenario, "gpui") {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    bench.prepare(&mut model);
    gpui::Application::new().run(move |cx| {
        crate::init(cx);
        let opened = crate::open(cx, model, WINDOW).and_then(|handle| {
            handle.update(cx, |_, window, cx| {
                let view = cx.entity();
                window.on_next_frame(move |window, cx| {
                    frame(Rc::new(RefCell::new(bench)), view, window, cx)
                });
            })
        });
        if let Err(e) = opened {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
        cx.activate(true);
    });
    // A finished run exits from inside the benchmark.
    ExitCode::FAILURE
}
