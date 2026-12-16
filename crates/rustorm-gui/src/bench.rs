//! `--bench`: runs the shared benchmark script in the egui window.

use std::process::ExitCode;

use rustorm_gui::App;
use rustorm_ui::bench::{Bench, Scenario, WINDOW};

/// The app with the benchmark around each frame.
struct BenchApp {
    app: App,
    bench: Bench,
}

impl eframe::App for BenchApp {
    /// eframe calls this once per frame, before egui sees the input.
    fn raw_input_hook(&mut self, ctx: &egui::Context, _input: &mut egui::RawInput) {
        let y = self.app.table_scroll_y();
        let step = self.bench.frame_begin(&mut self.app, y);
        if step.redraw {
            ctx.request_repaint();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.app.show(ui);
        self.bench.frame_built(&self.app);
    }
}

/// Runs `scenario` over `app`, prints its report and exits.
pub fn run(mut app: App, scenario: Scenario) -> ExitCode {
    let bench = match Bench::new(scenario, "egui") {
        Ok(b) => b,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(2);
        }
    };
    bench.prepare(&mut app);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(app.title())
            .with_inner_size([WINDOW.0, WINDOW.1]),
        centered: true,
        ..Default::default()
    };
    let window = BenchApp { app, bench };
    if let Err(e) = eframe::run_native("rustorm", options, Box::new(|_| Ok(Box::new(window)))) {
        eprintln!("error: {e}");
    }
    // A finished run exits from inside the benchmark.
    ExitCode::FAILURE
}
