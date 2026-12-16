//! [`Bench`]: the script, stepped once per frame by the front end.

use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

use dispatch2::DispatchQueue;
use rustorm_core::{ProbeResult, ProbeStatus, ProbeTarget, Prober};

use super::{mac, scroll_script, texts, wheel, Report, Scenario, IDLE_SECS, KEYS};
use crate::app::App;

/// Frames drawn back to back before a scenario starts.
const SETTLE: Duration = Duration::from_secs(1);
/// The rest between the last drawn frame and the idle window.
const REST: Duration = Duration::from_secs(2);
/// How long the window may take to get the keyboard.
const KEY_LIMIT: Duration = Duration::from_secs(8);

/// What the front end does in the frame it has begun.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Step {
    /// Draw this frame even if nothing changed, and then another.
    pub redraw: bool,
    /// Call [`Bench::frame_begin`] again before the next frame, whether or
    /// not one is drawn.
    pub watch: bool,
}

/// Counts probes; a benchmark makes none.
#[derive(Default)]
struct NoProbes(AtomicUsize);

impl Prober for NoProbes {
    fn probe(&self, _: &ProbeTarget) -> ProbeResult {
        self.0.fetch_add(1, Ordering::SeqCst);
        ProbeResult {
            status: ProbeStatus::Timeout,
            detail: None,
        }
    }
}

/// A key on its way to the display.
struct Key {
    mark: usize,
    text: String,
}

#[derive(Default)]
struct Shared {
    report: Mutex<Report>,
    /// The posted key no frame holds yet.
    key: Mutex<Option<Key>>,
    /// When the frame holding each key went to the GPU.
    submitted: Mutex<Vec<(usize, u64)>>,
    probes: Arc<NoProbes>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Shared {
    fn problem(&self, text: &str) {
        let mut r = lock(&self.report);
        if !r.problems.iter().any(|p| p == text) {
            r.problems.push(text.to_string());
        }
    }

    /// Prints the report and ends the process.
    fn finish(&self) -> ! {
        let probes = self.probes.0.load(Ordering::SeqCst);
        if probes > 0 {
            self.problem(&format!("{probes} probes ran"));
        }
        let mut r = lock(&self.report);
        r.peak_footprint_bytes = mac::peak_footprint();
        r.process_cpu_ms = mac::process_cpu_ns() as f64 / 1e6;
        let line = serde_json::to_string(&*r).expect("a report is plain data");
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
        // SAFETY: the report is flushed and the app holds nothing else;
        // exit handlers of two GPU stacks would only add time.
        unsafe { libc::_exit(0) }
    }
}

#[derive(Debug, Clone, Copy)]
enum Phase {
    /// Until the first frame shows.
    Starting,
    Settling(Instant),
    Scrolling(usize),
    /// The filter takes the keyboard while this many frames draw.
    Focusing(usize),
    Typing,
    Idling,
}

/// The clocks at the start of a frame.
#[derive(Clone, Copy)]
struct Clocks {
    thread: u64,
    process: u64,
}

/// A run of one scenario.
pub struct Bench {
    scenario: Scenario,
    spawned: u64,
    began: bool,
    phase: Phase,
    last: Option<Clocks>,
    scroll_from: u64,
    last_y: Option<f32>,
    shared: Arc<Shared>,
}

impl Bench {
    /// A run of `scenario` in the GUI built on `toolkit`. Call it before
    /// the window opens.
    pub fn new(scenario: Scenario, toolkit: &str) -> Result<Bench, String> {
        let spawned = std::env::var(super::SPAWNED_ENV)
            .ok()
            .and_then(|v| v.parse().ok())
            .ok_or("--bench runs under rustorm-bench, which times the start")?;
        mac::watch_frames()?;
        let shared = Arc::new(Shared::default());
        {
            let mut r = lock(&shared.report);
            r.toolkit = toolkit.into();
            r.scenario = scenario.name().into();
            let (_, frames) = scroll_script(0);
            r.frame_cpu_us.reserve(frames);
            r.frame_process_cpu_us.reserve(frames);
        }
        Ok(Bench {
            scenario,
            spawned,
            began: false,
            phase: Phase::Starting,
            last: None,
            scroll_from: 0,
            last_y: None,
            shared,
        })
    }

    /// Stops `app` from probing: a benchmark never logs in anywhere.
    pub fn prepare(&self, app: &mut App) {
        app.set_automatic_probes(false);
        app.set_prober(self.shared.probes.clone());
    }

    /// The first work of a frame. `scroll_y` is how far down the table is
    /// scrolled, in points, as of the last frame.
    pub fn frame_begin(&mut self, app: &mut App, scroll_y: f32) -> Step {
        let clocks = Clocks {
            thread: mac::thread_cpu_ns(),
            process: mac::process_cpu_ns(),
        };
        if !self.began {
            self.began = true;
            let (shared, spawned) = (self.shared.clone(), self.spawned);
            // Runs once the main thread has handed this frame over.
            DispatchQueue::main().exec_async(move || {
                lock(&shared.report).cold_start_submitted_ms = ms(spawned, mac::now_ns());
            });
        }
        let window = mac::window_state();
        if !matches!(self.phase, Phase::Starting | Phase::Settling(_)) {
            self.check(window);
        }
        let go = Step {
            redraw: true,
            watch: true,
        };
        match self.phase {
            Phase::Starting => {
                if let Some(at) = mac::first_shown() {
                    {
                        let mut r = lock(&self.shared.report);
                        r.cold_start_ms = ms(self.spawned, at);
                        r.hosts = app.rows().len();
                        r.files = app.workspace().files.len();
                        r.settings = mac::settings();
                    }
                    if self.scenario == Scenario::ColdStart {
                        self.shared.finish();
                    }
                    self.phase = Phase::Settling(Instant::now());
                }
                go
            }
            Phase::Settling(since) => {
                let ready = window.is_some_and(|w| w.visible && w.key);
                if since.elapsed() >= SETTLE && ready {
                    // The window may have moved or been resized as it opened.
                    lock(&self.shared.report).settings = mac::settings();
                    self.phase = match self.scenario {
                        Scenario::Scroll => Phase::Scrolling(0),
                        Scenario::Filter => {
                            app.find();
                            Phase::Focusing(10)
                        }
                        _ => {
                            self.idle();
                            Phase::Idling
                        }
                    };
                    if matches!(self.phase, Phase::Idling) {
                        return Step::default();
                    }
                } else if since.elapsed() > KEY_LIMIT {
                    self.check(window);
                    self.shared.finish();
                }
                go
            }
            Phase::Scrolling(i) => {
                let (warmup, frames) = scroll_script(lock(&self.shared.report).hosts);
                self.scrolled(i, warmup, clocks, scroll_y);
                if i == warmup + frames {
                    self.shared.finish();
                }
                self.phase = Phase::Scrolling(i + 1);
                // Between this frame and the next, as a trackpad's would be.
                DispatchQueue::main().exec_async(move || {
                    if i == 0 {
                        mac::wheel(0, true);
                    }
                    mac::wheel(wheel(i) as i32, false);
                });
                go
            }
            Phase::Focusing(left) => {
                if left > 0 {
                    self.phase = Phase::Focusing(left - 1);
                    return go;
                }
                self.phase = Phase::Typing;
                self.type_keys(window.map_or(0, |w| w.number));
                Step {
                    watch: true,
                    ..Step::default()
                }
            }
            Phase::Typing => Step {
                watch: true,
                ..Step::default()
            },
            Phase::Idling => Step::default(),
        }
    }

    /// The frame's interface is built, or is certain to hold `app` as it
    /// is, and its drawable is not asked for yet.
    pub fn frame_built(&mut self, app: &App) {
        if !matches!(self.phase, Phase::Typing) {
            return;
        }
        let mut key = lock(&self.shared.key);
        if key.as_ref().is_some_and(|k| k.text == app.filters.global) {
            let mark = key.take().expect("checked above").mark;
            mac::mark_next(mark);
            let shared = self.shared.clone();
            DispatchQueue::main().exec_async(move || {
                lock(&shared.submitted).push((mark, mac::now_ns()));
            });
        }
    }

    fn check(&self, window: Option<mac::WindowState>) {
        check(&self.shared, window);
    }

    /// Records the frame that ends as step `i` begins.
    fn scrolled(&mut self, i: usize, warmup: usize, now: Clocks, y: f32) {
        let mut r = lock(&self.shared.report);
        if let Some(last) = self.last_y.replace(y) {
            r.scroll_path += f64::from((y - last).abs());
        }
        if i == warmup {
            self.scroll_from = mac::now_ns();
        } else if i > warmup {
            let last = self.last.expect("set on the frame before");
            r.frame_cpu_us.push((now.thread - last.thread) as f64 / 1e3);
            r.frame_process_cpu_us
                .push((now.process - last.process) as f64 / 1e3);
            r.scroll_wall_ms = ms(self.scroll_from, mac::now_ns());
        }
        self.last = Some(now);
    }

    /// Types [`KEYS`], each key once the one before it shows.
    fn type_keys(&self, window: isize) {
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let mut posted = Vec::new();
            for (mark, (c, text)) in KEYS.chars().zip(texts()).enumerate() {
                // Uneven gaps spread the keys over the refresh interval.
                sleep(Duration::from_micros(
                    100_000 + (mark as u64 * 7_919) % 33_000,
                ));
                *lock(&shared.key) = Some(Key { mark, text });
                let at = mac::now_ns();
                mac::post_key(c, window);
                posted.push(at);
                let Some(shown) = mac::wait_shown(mark, Duration::from_secs(10)) else {
                    // A covered window explains it; otherwise the key is lost.
                    on_main(&shared);
                    if lock(&shared.report).problems.is_empty() {
                        shared.problem(&format!("key {} never showed", mark + 1));
                    }
                    shared.finish();
                };
                lock(&shared.report).latency_ms.push(ms(at, shown));
            }
            on_main(&shared);
            {
                let submitted = lock(&shared.submitted);
                let mut r = lock(&shared.report);
                for (mark, at) in submitted.iter() {
                    r.latency_submitted_ms.push(ms(posted[*mark], *at));
                }
            }
            shared.finish();
        });
    }

    /// Measures the idle window from a thread that sleeps through it.
    fn idle(&self) {
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            sleep(REST);
            on_main(&shared);
            let (cpu, asked, from) = (mac::process_cpu_ns(), mac::asked(), mac::now_ns());
            sleep(Duration::from_secs(IDLE_SECS));
            let used = mac::process_cpu_ns() - cpu;
            let wall = mac::now_ns() - from;
            on_main(&shared);
            {
                let mut r = lock(&shared.report);
                r.idle_cpu_percent = used as f64 / wall as f64 * 100.;
                r.idle_drawables = mac::asked() - asked;
            }
            shared.finish();
        });
    }
}

fn ms(from: u64, to: u64) -> f64 {
    (to as f64 - from as f64) / 1e6
}

/// Checks the window from another thread.
fn on_main(shared: &Arc<Shared>) {
    let s = shared.clone();
    DispatchQueue::main().exec_sync(move || check(&s, mac::window_state()));
}

/// macOS slows or stops drawing in a covered window, and both toolkits
/// treat a window without the keyboard differently.
fn check(shared: &Shared, window: Option<mac::WindowState>) {
    if !window.is_some_and(|w| w.visible) {
        shared.problem("the window was covered or off screen");
    } else if !window.is_some_and(|w| w.key) {
        shared.problem("the window did not have the keyboard");
    }
}
