//! `rustorm-gpui [--config <FILE>] [--no-backup]`: opens the rustorm window.

use std::path::PathBuf;
use std::process::ExitCode;

#[cfg(target_os = "macos")]
use rustorm_ui::bench::Scenario;

const USAGE: &str = "usage: rustorm-gpui [--config <FILE>] [--no-backup]

Options:
  -c, --config <FILE>  the ssh config to edit (default: $RUSTORM_CONFIG, then ~/.ssh/config)
      --no-backup      write without the <file>~ backup
      --bench <NAME>   run a benchmark scenario under rustorm-bench (macOS)
  -h, --help           print this help
  -V, --version        print the version";

/// The parsed flags: the config path, whether to skip backups, and the
/// benchmark scenario to run.
struct Args {
    config: Option<PathBuf>,
    no_backup: bool,
    #[cfg(target_os = "macos")]
    bench: Option<Scenario>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1);
    let mut config = None;
    let mut no_backup = false;
    #[cfg(target_os = "macos")]
    let mut bench = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("rustorm-gpui {}", rustorm_core::version());
                std::process::exit(0);
            }
            "-c" | "--config" => {
                config = Some(PathBuf::from(args.next().ok_or("--config needs a FILE")?));
            }
            s if s.starts_with("--config=") => {
                config = Some(PathBuf::from(&s["--config=".len()..]));
            }
            "--no-backup" => no_backup = true,
            #[cfg(target_os = "macos")]
            "--bench" => {
                bench = Some(args.next().ok_or("--bench needs a NAME")?.parse()?);
            }
            other => return Err(format!("unexpected argument {other}")),
        }
    }
    Ok(Args {
        config,
        no_backup,
        #[cfg(target_os = "macos")]
        bench,
    })
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let Some(path) = rustorm_core::resolve_config_path(args.config.as_deref()) else {
        eprintln!("error: no home directory; give --config <FILE>");
        return ExitCode::from(3);
    };
    let mut model = match rustorm_gpui::model::App::new(path) {
        Ok(a) => a.with_write_options(rustorm_core::WriteOptions {
            no_backup: args.no_backup,
        }),
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(3);
        }
    };
    model.set_automatic_probes(true);
    #[cfg(target_os = "macos")]
    if let Some(scenario) = args.bench {
        return rustorm_gpui::bench::run(model, scenario);
    }
    gpui::Application::new().run(move |cx| {
        rustorm_gpui::init(cx);
        cx.on_action(|_: &rustorm_gpui::actions::Quit, cx| {
            // Quit with no window focused; a focused window asks first.
            if cx.windows().is_empty() {
                cx.quit();
            }
        });
        if let Err(e) = rustorm_gpui::open(cx, model, rustorm_gpui::DEFAULT_SIZE) {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
        cx.activate(true);
    });
    ExitCode::SUCCESS
}
