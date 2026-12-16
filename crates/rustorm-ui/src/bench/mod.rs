//! The benchmark both desktop interfaces run under `--bench <scenario>`.
//!
//! The script, the clocks and the result format live here; a front end
//! calls [`Bench::frame_begin`] and [`Bench::frame_built`] and carries out
//! the returned [`Step`]. crates/rustorm-bench/README.md defines every
//! figure and where the toolkits differ. The driver is macOS only.

use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
mod driver;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use driver::{Bench, Step};

/// The window's content size in points, on every run.
pub const WINDOW: (f32, f32) = (1280., 800.);
/// Where the scripted wheel points: over the table's rows, in points from
/// the content's top left.
pub const WHEEL_AT: (f32, f32) = (420., 450.);
/// Points each scripted wheel event scrolls.
pub const WHEEL_STEP: f32 = 40.;
/// Wheel events in one direction before the script turns round.
pub const WHEEL_LEG: usize = 25;
/// The table size from which the scroll is short.
pub const MANY_HOSTS: usize = 5_000;
/// The characters typed into the global filter; `\u{7f}` is Delete.
pub const KEYS: &str = "prod\u{7f}\u{7f}\u{7f}\u{7f}web-1\u{7f}\u{7f}\u{7f}\u{7f}\u{7f}10.1";
/// Length of the idle window.
pub const IDLE_SECS: u64 = 10;
/// The environment variable holding the [`now_ns`] reading the runner took
/// just before it started the process.
pub const SPAWNED_ENV: &str = "RUSTORM_BENCH_SPAWNED_NS";

/// What a run does once the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scenario {
    /// Stops at the first presented frame.
    ColdStart,
    /// Scrolls the Hosts table, one wheel event per frame.
    Scroll,
    /// Types [`KEYS`] into the global filter.
    Filter,
    /// Leaves the window alone for [`IDLE_SECS`].
    Idle,
}

impl Scenario {
    /// Every scenario, in the order the runner uses.
    pub const ALL: [Scenario; 4] = [
        Scenario::ColdStart,
        Scenario::Scroll,
        Scenario::Filter,
        Scenario::Idle,
    ];

    /// The name on the command line and in the results.
    pub fn name(self) -> &'static str {
        match self {
            Scenario::ColdStart => "cold-start",
            Scenario::Scroll => "scroll",
            Scenario::Filter => "filter",
            Scenario::Idle => "idle",
        }
    }
}

impl std::str::FromStr for Scenario {
    type Err = String;

    fn from_str(s: &str) -> Result<Scenario, String> {
        Scenario::ALL
            .into_iter()
            .find(|x| x.name() == s)
            .ok_or_else(|| format!("unknown bench scenario {s}"))
    }
}

/// The settings both runs of a pair must share.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Content size in points.
    pub width: f64,
    /// Content size in points.
    pub height: f64,
    /// Device pixels per point.
    pub scale: f64,
    /// The display's highest refresh rate.
    pub refresh_hz: i64,
    /// `release` or `debug`.
    pub profile: String,
}

/// What one run prints on stdout, as one line of JSON.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// `egui` or `gpui`.
    pub toolkit: String,
    /// The scenario's name.
    pub scenario: String,
    /// Rows the table holds with no filter.
    pub hosts: usize,
    /// Files the workspace loaded.
    pub files: usize,
    /// The window and build settings.
    pub settings: Settings,
    /// Why the run does not count; empty on a good run.
    pub problems: Vec<String>,
    /// Process start to the first frame on the display.
    pub cold_start_ms: f64,
    /// Process start to the first frame handed to the GPU.
    pub cold_start_submitted_ms: f64,
    /// Main-thread CPU time of each measured scroll frame.
    pub frame_cpu_us: Vec<f64>,
    /// CPU time of all threads over each measured scroll frame.
    pub frame_process_cpu_us: Vec<f64>,
    /// Points the table moved over the whole scroll, both ways summed.
    pub scroll_path: f64,
    /// Wall time of the measured scroll frames.
    pub scroll_wall_ms: f64,
    /// Key posted to the frame that shows it on the display, per key.
    pub latency_ms: Vec<f64>,
    /// Key posted to that frame handed to the GPU, per key.
    pub latency_submitted_ms: Vec<f64>,
    /// CPU time over the idle window as a percentage of one core.
    pub idle_cpu_percent: f64,
    /// Drawables the app asked for during the idle window.
    pub idle_drawables: u64,
    /// CPU time of the whole process at the end, by its own clock.
    pub process_cpu_ms: f64,
    /// Highest physical footprint, which includes GPU memory.
    pub peak_footprint_bytes: u64,
}

impl Report {
    /// Rounds the per-sample figures to a thousandth, past which the
    /// clocks say nothing.
    pub fn round(&mut self) {
        for v in [
            &mut self.frame_cpu_us,
            &mut self.frame_process_cpu_us,
            &mut self.latency_ms,
            &mut self.latency_submitted_ms,
        ] {
            for x in v.iter_mut() {
                *x = (*x * 1e3).round() / 1e3;
            }
        }
    }
}

/// The text in the filter after each of [`KEYS`].
pub fn texts() -> Vec<String> {
    let mut text = String::new();
    KEYS.chars()
        .map(|c| {
            if c == '\u{7f}' {
                text.pop();
            } else {
                text.push(c);
            }
            text.clone()
        })
        .collect()
}

/// Scroll frames drawn before the measured ones, and the measured ones. A
/// front end that lays out every row needs a third of a second per frame on
/// the largest fixture, and a run has 60 seconds.
pub fn scroll_script(hosts: usize) -> (usize, usize) {
    if hosts < MANY_HOSTS {
        (2 * WHEEL_LEG, 300)
    } else {
        (10, 50)
    }
}

/// The direction of scroll step `i`: negative scrolls down the table.
pub fn wheel(i: usize) -> f32 {
    if (i / WHEEL_LEG).is_multiple_of(2) {
        -WHEEL_STEP
    } else {
        WHEEL_STEP
    }
}

#[cfg(target_os = "macos")]
pub use mac::now_ns;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scroll_stays_in_a_small_table() {
        for hosts in [100, 10_000] {
            let (warmup, frames) = scroll_script(hosts);
            let mut y = 0.;
            let mut low: f32 = 0.;
            for i in 0..warmup + frames {
                y += wheel(i);
                assert!(y <= 0.);
                low = low.min(y);
            }
            assert_eq!(low, -1000.);
            assert!(hosts >= MANY_HOSTS || y == 0.);
        }
    }

    #[test]
    fn every_key_changes_the_text() {
        let t = texts();
        assert_eq!(t.len(), KEYS.chars().count());
        assert_eq!(t.last().unwrap(), "10.1");
        assert!(t.windows(2).all(|w| w[0] != w[1]));
    }

    #[test]
    fn scenario_names_round_trip() {
        for s in Scenario::ALL {
            assert_eq!(s.name().parse::<Scenario>(), Ok(s));
        }
        assert!("nope".parse::<Scenario>().is_err());
    }
}
