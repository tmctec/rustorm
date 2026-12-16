//! The macOS side of the benchmark: clocks, the window's state, posted
//! keys, and the time each frame reaches the display.

use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use block2::RcBlock;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{msg_send, sel, MainThreadMarker};
use objc2_app_kit::{
    NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSWindow, NSWindowOcclusionState,
};
use objc2_foundation::{NSPoint, NSString};

use super::{Settings, WHEEL_AT};

extern "C" {
    fn clock_gettime_nsec_np(clock: libc::clockid_t) -> u64;
}

/// Nanoseconds on the clock Metal stamps presented frames with.
pub fn now_ns() -> u64 {
    // SAFETY: takes a clock id and returns a number.
    unsafe { clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) }
}

/// CPU time of the calling thread, in nanoseconds.
pub fn thread_cpu_ns() -> u64 {
    // SAFETY: as in `now_ns`.
    unsafe { clock_gettime_nsec_np(libc::CLOCK_THREAD_CPUTIME_ID) }
}

/// CPU time of every thread of the process, in nanoseconds.
pub fn process_cpu_ns() -> u64 {
    // SAFETY: as in `now_ns`.
    unsafe { clock_gettime_nsec_np(libc::CLOCK_PROCESS_CPUTIME_ID) }
}

/// The highest physical footprint the process has had.
pub fn peak_footprint() -> u64 {
    // SAFETY: the buffer is a `rusage_info_v4`, which flavor 4 fills.
    unsafe {
        let mut info: libc::rusage_info_v4 = std::mem::zeroed();
        let ok = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            (&mut info as *mut libc::rusage_info_v4).cast(),
        );
        if ok == 0 {
            info.ri_lifetime_max_phys_footprint
        } else {
            0
        }
    }
}

/// The app's window as macOS sees it.
#[derive(Debug, Clone, Copy)]
pub struct WindowState {
    /// Some part of it is on screen.
    pub visible: bool,
    /// It takes the keyboard, in the active app.
    pub key: bool,
    pub number: isize,
}

fn window(app: &NSApplication) -> Option<objc2::rc::Retained<NSWindow>> {
    app.keyWindow().or_else(|| app.windows().firstObject())
}

/// The window's state, or none before there is one. Main thread only.
pub fn window_state() -> Option<WindowState> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new()?);
    let w = window(&app)?;
    Some(WindowState {
        visible: w.isVisible() && w.occlusionState().contains(NSWindowOcclusionState::Visible),
        key: w.isKeyWindow() && app.isActive(),
        number: w.windowNumber(),
    })
}

/// The window's size and display. Main thread only.
pub fn settings() -> Settings {
    let mut s = Settings {
        profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
        .into(),
        ..Settings::default()
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return s;
    };
    if let Some(w) = window(&NSApplication::sharedApplication(mtm)) {
        if let Some(v) = w.contentView() {
            let size = v.frame().size;
            (s.width, s.height) = (size.width, size.height);
        }
        s.scale = w.backingScaleFactor();
        if let Some(screen) = w.screen() {
            s.refresh_hz = screen.maximumFramesPerSecond() as i64;
        }
    }
    s
}

/// The US-layout key code of `c`.
fn key_code(c: char) -> u16 {
    match c {
        'p' => 35,
        'r' => 15,
        'o' => 31,
        'd' => 2,
        'w' => 13,
        'e' => 14,
        'b' => 11,
        '-' => 27,
        '0' => 29,
        '1' => 18,
        '.' => 47,
        '\u{7f}' => 51,
        _ => unreachable!("no key code for {c:?}"),
    }
}

/// Posts a press and a release of `c` to the app's own event queue, the
/// queue the keyboard fills. Any thread may call it.
pub fn post_key(c: char, window: isize) {
    let text = NSString::from_str(&c.to_string());
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind,
            NSPoint::new(0., 0.),
            NSEventModifierFlags::empty(),
            now_ns() as f64 / 1e9,
            window,
            None,
            &text,
            &text,
            false,
            key_code(c),
        );
        if let Some(event) = event {
            // SAFETY: AppKit documents postEvent:atStart: as callable from
            // any thread; NSApp exists once a window shows.
            unsafe {
                let app: *mut AnyObject =
                    msg_send![objc2::class!(NSApplication), sharedApplication];
                let _: () = msg_send![app, postEvent: &*event, atStart: false];
            }
        }
    }
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGEventCreateScrollWheelEvent2(
        source: *const AnyObject,
        unit: u32,
        wheels: u32,
        y: i32,
        x: i32,
        z: i32,
    ) -> *mut AnyObject;
    fn CGEventSetLocation(event: *mut AnyObject, at: NSPoint);
    fn CGEventSetIntegerValueField(event: *mut AnyObject, field: u32, value: i64);
    fn CFRelease(event: *mut AnyObject);
}

/// Scrolls `dy` points over the table through `-scrollWheel:` on the view
/// under [`WHEEL_AT`], where AppKit delivers a trackpad's events. `began`
/// opens the gesture. Main thread only, outside any frame.
pub fn wheel(dy: i32, began: bool) {
    const UNIT_PIXEL: u32 = 0;
    // The CGEventField number of the scroll phase: 1 began, 2 changed.
    const PHASE: u32 = 99;
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(content) =
        window(&NSApplication::sharedApplication(mtm)).and_then(|w| w.contentView())
    else {
        return;
    };
    let Some(primary) = objc2_app_kit::NSScreen::screens(mtm).firstObject() else {
        return;
    };
    let at = NSPoint::new(
        WHEEL_AT.0.into(),
        content.frame().size.height - f64::from(WHEEL_AT.1),
    );
    let Some(view) = content.hitTest(at) else {
        return;
    };
    // An event with no window reports its screen location as the location
    // in the window, so the point in the window is given as the screen's.
    // CoreGraphics counts down from the main display's top.
    let on_screen = NSPoint::new(at.x, primary.frame().size.height - at.y);
    // SAFETY: the functions take plain values and an event this block
    // creates, checks and releases; the view is done with it on return.
    unsafe {
        let event = CGEventCreateScrollWheelEvent2(std::ptr::null(), UNIT_PIXEL, 1, dy, 0, 0);
        if event.is_null() {
            return;
        }
        CGEventSetLocation(event, on_screen);
        CGEventSetIntegerValueField(event, PHASE, if began { 1 } else { 2 });
        let ns: *mut NSEvent =
            msg_send![objc2::class!(NSEvent), eventWithCGEvent: event.cast::<std::ffi::c_void>()];
        if let Some(ns) = ns.as_ref() {
            view.scrollWheel(ns);
        }
        CFRelease(event);
    }
}

// ----- presented frames ------------------------------------------------------

/// The drawables the app asked for and when each reached the display.
#[derive(Default)]
struct Frames {
    /// Drawables asked for so far.
    asked: u64,
    /// (drawable, time shown) for each one shown.
    shown: Vec<(u64, u64)>,
    /// The mark the next drawable takes.
    pending: Option<usize>,
    /// (mark, drawable).
    marks: Vec<(usize, u64)>,
}

static FRAMES: Mutex<Frames> = Mutex::new(Frames {
    asked: 0,
    shown: Vec::new(),
    pending: None,
    marks: Vec::new(),
});
static SHOWN: Condvar = Condvar::new();
static NEXT_DRAWABLE: OnceLock<Imp> = OnceLock::new();

fn frames() -> MutexGuard<'static, Frames> {
    FRAMES.lock().unwrap_or_else(|e| e.into_inner())
}

type NextDrawable = unsafe extern "C-unwind" fn(*mut AnyObject, Sel) -> *mut AnyObject;

/// `-[CAMetalLayer nextDrawable]`, with a note of when its drawable shows.
unsafe extern "C-unwind" fn next_drawable(layer: *mut AnyObject, cmd: Sel) -> *mut AnyObject {
    let n = {
        let mut f = frames();
        f.asked += 1;
        let n = f.asked;
        if let Some(mark) = f.pending.take() {
            f.marks.push((mark, n));
        }
        n
    };
    let original: NextDrawable = std::mem::transmute(*NEXT_DRAWABLE.get().expect("watch_frames"));
    let drawable = original(layer, cmd);
    if !drawable.is_null() {
        let block = RcBlock::new(move |d: *mut AnyObject| {
            let at: f64 = msg_send![d, presentedTime];
            if at > 0. {
                frames().shown.push((n, (at * 1e9) as u64));
                SHOWN.notify_all();
            }
        });
        let _: () = msg_send![drawable, addPresentedHandler: &*block];
    }
    drawable
}

/// Starts noting when frames reach the display. Both toolkits draw through
/// `CAMetalLayer`, so one hook times both. Call it once, before the window
/// opens.
pub fn watch_frames() -> Result<(), String> {
    let class = AnyClass::get(c"CAMetalLayer").ok_or("no CAMetalLayer")?;
    let method = class
        .instance_method(sel!(nextDrawable))
        .ok_or("no nextDrawable")?;
    NEXT_DRAWABLE
        .set(method.implementation())
        .map_err(|_| "frames are already watched")?;
    // SAFETY: the replacement has the method's signature and calls the
    // original, which is stored above.
    unsafe {
        method.set_implementation(std::mem::transmute::<NextDrawable, Imp>(next_drawable));
    }
    Ok(())
}

/// When the first frame reached the display.
pub fn first_shown() -> Option<u64> {
    frames().shown.iter().map(|s| s.1).min()
}

/// Drawables the app has asked for.
pub fn asked() -> u64 {
    frames().asked
}

/// Marks the next drawable as the one that carries `mark`.
pub fn mark_next(mark: usize) {
    frames().pending = Some(mark);
}

/// Waits until the drawable marked `mark`, or one after it, shows.
pub fn wait_shown(mark: usize, limit: Duration) -> Option<u64> {
    let find = |f: &Frames| {
        let n = f.marks.iter().find(|m| m.0 == mark)?.1;
        f.shown.iter().filter(|s| s.0 >= n).map(|s| s.1).min()
    };
    let (f, _) = SHOWN
        .wait_timeout_while(frames(), limit, |f| find(f).is_none())
        .unwrap_or_else(|e| e.into_inner());
    find(&f)
}
