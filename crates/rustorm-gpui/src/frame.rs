//! The two points every frame passes: [`frame_started`] when the root view
//! renders and [`frame_painted`] when its last element paints, so a bench
//! can time each frame from one place.

use std::cell::Cell;
use std::time::Instant;

thread_local! {
    static STARTED: Cell<Option<Instant>> = const { Cell::new(None) };
    static FRAMES: Cell<u64> = const { Cell::new(0) };
}

/// The root view started building a frame.
pub fn frame_started() {
    STARTED.with(|s| s.set(Some(Instant::now())));
}

/// The frame's last element painted; the frame goes to the GPU next.
pub fn frame_painted() {
    FRAMES.with(|f| f.set(f.get() + 1));
}

/// Frames painted on this thread so far.
pub fn frames() -> u64 {
    FRAMES.with(|f| f.get())
}

/// When the frame being built started.
pub fn started_at() -> Option<Instant> {
    STARTED.with(|s| s.get())
}
