//! `rustorm-gui [--config <FILE>]`: opens the rustorm window.

use std::path::PathBuf;
use std::process::ExitCode;

use rustorm_gui::App;
#[cfg(target_os = "macos")]
use rustorm_ui::bench::Scenario;

#[cfg(target_os = "macos")]
mod bench;

const USAGE: &str = "usage: rustorm-gui [--config <FILE>] [--no-backup]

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
                println!("rustorm-gui {}", rustorm_core::version());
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

/// The app as the window shows it: logins on open, backups unless
/// `no_backup`.
fn launch_app(path: PathBuf, no_backup: bool) -> anyhow::Result<App> {
    Ok(App::new(path)?
        .with_automatic_ssh_probes()
        .with_write_options(rustorm_core::WriteOptions { no_backup }))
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
    let app = match launch_app(path, args.no_backup) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("error: {e}");
            return ExitCode::from(3);
        }
    };
    #[cfg(target_os = "macos")]
    if let Some(scenario) = args.bench {
        return bench::run(app, scenario);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(app.title())
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([900.0, 560.0]),
        ..Default::default()
    };
    match eframe::run_native("rustorm", options, Box::new(|_cc| Ok(Box::new(app)))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use rustorm_core::{ProbeResult, ProbeStatus, ProbeTarget, Prober};

    use super::launch_app;

    #[derive(Default)]
    struct Count(AtomicUsize);

    impl Prober for Count {
        fn probe(&self, _: &ProbeTarget) -> ProbeResult {
            self.0.fetch_add(1, Ordering::SeqCst);
            ProbeResult {
                status: ProbeStatus::Works,
                detail: None,
            }
        }
    }

    /// The launched app has Probe with ssh on: opening Conflicts logs in
    /// without a click.
    #[test]
    fn the_launched_app_probes_on_open() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("copy");
        std::fs::write(&copy, "Host box\n    HostName 192.0.2.2\n").unwrap();
        let root = dir.path().join("config");
        std::fs::write(
            &root,
            format!(
                "Include {}\n\nHost box\n    HostName 192.0.2.1\n",
                copy.display()
            ),
        )
        .unwrap();
        let count = Arc::new(Count::default());
        let mut app = launch_app(root, false).unwrap().with_prober(count.clone());
        app.open_conflicts();
        assert!(app.conflicts().unwrap().auto().probing());
        let until = Instant::now() + Duration::from_secs(10);
        while app.conflicts().unwrap().auto().probing() {
            assert!(Instant::now() < until, "the logins never finished");
            std::thread::sleep(Duration::from_millis(5));
            app.conflicts_poll();
        }
        assert_eq!(count.0.load(Ordering::SeqCst), 2);
    }
}
