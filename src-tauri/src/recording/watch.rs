//! The watcher thread: ticks every [`TICK`], works once a second ([`WORK_MS`]) at low priority.
//! Each step reads the wall clock (a jump over [`SLEPT_MS`] means the computer slept), then, while
//! the feature is on or a recording finishes, asks the detector (no lock held) and tells the
//! [`Recorder`] what its answers mean. While the feature is off a step is one cached check.
use super::detect::{CallDetector, CallEvent, CallTracker};
use super::Recorder;
use std::sync::Arc;
use std::time::Duration;

pub const TICK: Duration = Duration::from_millis(250);
pub const WORK_MS: i64 = 1_000;
/// A wall-clock jump over this (ms) between two steps closes the recording: the computer slept.
pub const SLEPT_MS: i64 = 30_000;

pub struct Watcher {
    detector: Box<dyn CallDetector>,
    tracker: CallTracker,
    last: Option<i64>,
}

impl Watcher {
    pub fn new(detector: Box<dyn CallDetector>) -> Watcher {
        Watcher {
            detector,
            tracker: CallTracker::default(),
            last: None,
        }
    }

    /// One step at `now_ms` (Unix milliseconds).
    pub fn step(&mut self, recorder: &Recorder, now_ms: i64) {
        if self
            .last
            .is_some_and(|last| (now_ms - last).abs() > SLEPT_MS)
        {
            recorder.slept();
        }
        self.last = Some(now_ms);
        if !recorder.sink.active() && !recorder.recording() {
            recorder.off();
            self.tracker = CallTracker::default();
            return;
        }
        let held = self.detector.teams_mic();
        match self.tracker.step(now_ms, held) {
            Some(CallEvent::Started { at }) => recorder.call_started(at.div_euclid(1000)),
            Some(CallEvent::Ended { .. }) => recorder.call_ended(),
            None => {}
        }
    }
}

/// Starts the watcher thread; it ends when Connect quits ([`Recorder::quit`]).
pub fn start(recorder: Arc<Recorder>, detector: Box<dyn CallDetector>) {
    let spawned = std::thread::Builder::new()
        .name("recorder-watch".into())
        .spawn(move || {
            lower_priority();
            let mut watcher = Watcher::new(detector);
            let mut worked: Option<i64> = None;
            while !recorder.quitting() {
                std::thread::sleep(TICK);
                let now = recorder.now_ms();
                // Once a second; a clock set back counts as a second gone.
                if worked.is_some_and(|w| (0..WORK_MS).contains(&(now - w))) {
                    continue;
                }
                worked = Some(now);
                watcher.step(&recorder, now);
            }
        });
    if let Err(e) = spawned {
        crate::commands::logger::write_line(
            &format!("Recording: the call watcher didn't start: {e}"),
            "stderr",
        );
    }
}

/// The watcher yields to the person's work: utility QoS on macOS, below normal on Windows.
fn lower_priority() {
    #[cfg(target_os = "macos")]
    // SAFETY: sets this thread's own QoS class.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    #[cfg(windows)]
    // SAFETY: lowers this thread's own priority.
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}
