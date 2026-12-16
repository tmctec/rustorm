//! `rustorm-bench`: generates the benchmark fixtures and runs the matrix.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use rustorm_bench::fixture;
use rustorm_ui::bench::Scenario;

#[derive(Parser)]
#[command(version, about = "Benchmarks rustorm-gui against rustorm-gpui")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Write one synthetic home per size into DIR/<hosts>
    Generate {
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
        #[arg(long, value_delimiter = ',', default_value = "100,1000,10000")]
        hosts: Vec<usize>,
        #[arg(long, default_value_t = fixture::SEED)]
        seed: u64,
    },
    /// Replace the invalid entries of BASE with the entries of RERUN
    Merge { base: PathBuf, rerun: PathBuf },
    /// Run both release binaries on every fixture and write one results file
    Run {
        /// The rustorm-gui release binary
        #[arg(long)]
        egui: PathBuf,
        /// The rustorm-gpui release binary
        #[arg(long)]
        gpui: PathBuf,
        /// Where the fixtures are, or go when missing
        #[arg(long, value_name = "DIR")]
        fixtures: PathBuf,
        #[arg(long, value_delimiter = ',', default_value = "100,1000,10000")]
        hosts: Vec<usize>,
        #[arg(long, default_value_t = fixture::SEED)]
        seed: u64,
        /// cold-start, scroll, filter or idle
        #[arg(
            long,
            value_delimiter = ',',
            default_value = "cold-start,scroll,filter,idle"
        )]
        scenarios: Vec<Scenario>,
        /// Valid pairs each scenario needs on each fixture
        #[arg(long, default_value_t = 10)]
        runs: usize,
        /// Valid pairs cold-start needs: each yields one sample
        #[arg(long, default_value_t = 20)]
        cold_runs: usize,
        /// The highest load average a matrix starts under
        #[arg(long, default_value_t = 4.)]
        max_load: f64,
        /// Seconds the keyboard and mouse must rest before each pair
        #[arg(long, default_value_t = 30)]
        quiet: u64,
        /// Seconds before a run is killed and its entry is invalid
        #[arg(long, default_value_t = 60)]
        timeout: u64,
        /// Accept a busy machine and mark the file as no result
        #[arg(long)]
        smoke: bool,
        /// Give gpui a fixture of this size, to prove a mismatch is caught
        #[arg(long, value_name = "N")]
        gpui_hosts: Option<usize>,
        /// The results file
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
    },
}

fn main() -> anyhow::Result<()> {
    match Cli::parse().command {
        Command::Generate { out, hosts, seed } => {
            for n in hosts {
                let home = out.join(n.to_string());
                fixture::generate(&home, n, seed)?;
                println!("{n} {}", fixture::digest(&home)?);
            }
            Ok(())
        }
        Command::Merge { base, rerun } => {
            let read = |p: &PathBuf| -> anyhow::Result<serde_json::Value> {
                Ok(serde_json::from_str(&std::fs::read_to_string(p)?)?)
            };
            let merged = rustorm_bench::results::merge(read(&base)?, read(&rerun)?)?;
            std::fs::write(&base, merged.to_string() + "\n")?;
            Ok(())
        }
        #[cfg(not(target_os = "macos"))]
        Command::Run { .. } => anyhow::bail!("the benchmark runs on macOS"),
        #[cfg(target_os = "macos")]
        Command::Run {
            egui,
            gpui,
            fixtures,
            hosts,
            seed,
            scenarios,
            runs,
            cold_runs,
            max_load,
            quiet,
            timeout,
            smoke,
            gpui_hosts,
            out,
        } => {
            anyhow::ensure!(
                runs > 0 && cold_runs > 0 && !hosts.is_empty(),
                "nothing to run"
            );
            let entries = rustorm_bench::runner::run(&rustorm_bench::runner::Plan {
                binaries: [("egui".to_string(), egui), ("gpui".to_string(), gpui)].into(),
                fixtures: std::path::absolute(fixtures)?,
                hosts,
                seed,
                scenarios,
                runs,
                cold_runs,
                max_load,
                quiet: std::time::Duration::from_secs(quiet),
                timeout: std::time::Duration::from_secs(timeout),
                smoke,
                gpui_hosts,
                out: out.clone(),
            })?;
            for e in &entries {
                println!(
                    "{:>6} {:<10} {}",
                    e.fixture_hosts,
                    e.scenario.name(),
                    e.status
                );
                for r in &e.reasons {
                    println!("         {r}");
                }
            }
            println!("{}", out.display());
            anyhow::ensure!(
                entries.iter().all(|e| e.status == "valid"),
                "some entries are invalid"
            );
            Ok(())
        }
    }
}
