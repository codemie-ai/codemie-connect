//! The watcher thread: ticks every [`TICK`], works once a second ([`WORK_MS`]) at low priority.
//! Each step reads two clocks: the wall clock and the awake clock ([`awake_ms`], monotonic, stopped
//! while the computer sleeps). The call tracker runs on the awake clock, so a stall or a clock set
//! back doesn't move it; the wall clock running ahead of the awake one by over [`SLEPT_MS`] means
//! the computer slept, and the recording closes when it was last seen awake. Then, while the
//! feature is on, it asks the detector (no lock held) and tells the [`Recorder`] what its answers
//! mean, lets a Teams call's part check its window still shows that call ([`Recorder::call_tick`]),
//! and lets an any-call part see who holds the microphone ([`Recorder::any_tick`]). While
//! the feature is off a step is one cached check; a part still recording closes.
use super::detect::{CallDetector, CallEvent, CallTracker};
use super::Recorder;
use std::sync::Arc;
use std::time::Duration;

pub const TICK: Duration = Duration::from_millis(250);
pub const WORK_MS: i64 = 1_000;
/// The wall clock running this far (ms) ahead of the awake clock between two steps: the computer
/// slept, and the recording closes.
pub const SLEPT_MS: i64 = 30_000;

pub struct Watcher {
    detector: Box<dyn CallDetector>,
    tracker: CallTracker,
    /// The last step's wall and awake clocks (ms).
    last: Option<(i64, i64)>,
}

impl Watcher {
    pub fn new(detector: Box<dyn CallDetector>) -> Watcher {
        Watcher {
            detector,
            tracker: CallTracker::default(),
            last: None,
        }
    }

    /// One step at `wall_ms` (Unix milliseconds) and `awake_ms` (the awake clock).
    pub fn step(&mut self, recorder: &Recorder, wall_ms: i64, awake_ms: i64) {
        if let Some((wall, awake)) = self.last {
            if (wall_ms - wall) - (awake_ms - awake) > SLEPT_MS {
                recorder.slept(wall.div_euclid(1000));
            }
        }
        self.last = Some((wall_ms, awake_ms));
        if !recorder.sink.active() {
            recorder.off();
            self.tracker = CallTracker::default();
            return;
        }
        let held = self.detector.teams_mic();
        match self.tracker.step(awake_ms, held) {
            Some(CallEvent::Started { .. }) => recorder.call_started(wall_ms.div_euclid(1000)),
            // When Teams let go, on the wall clock.
            Some(CallEvent::Ended { at }) => {
                recorder.call_ended((wall_ms - (awake_ms - at)).div_euclid(1000))
            }
            // The same call, or the next one: Teams' call window tells.
            Some(CallEvent::Resumed { released }) => recorder.call_resumed(
                (wall_ms - (awake_ms - released)).div_euclid(1000),
                wall_ms.div_euclid(1000),
            ),
            None => {}
        }
        // A recorded call's window moved to another call while Teams kept the microphone.
        recorder.call_tick(wall_ms.div_euclid(1000));
        // Record now's any call ends a while after the other apps let go of the microphone.
        recorder.any_tick(wall_ms.div_euclid(1000));
    }
}

/// Starts the watcher thread; it ends when Connect quits ([`Recorder::quit`]).
pub fn start(recorder: Arc<Recorder>, detector: Box<dyn CallDetector>) {
    let spawned = std::thread::Builder::new()
        .name("recorder-watch".into())
        .spawn(move || {
            super::capture::priority::lower_current_thread();
            let mut watcher = Watcher::new(detector);
            let mut worked: Option<i64> = None;
            loop {
                std::thread::sleep(TICK);
                if recorder.quitting() {
                    break;
                }
                recorder.sync_mute();
                let awake = awake_ms();
                if worked.is_some_and(|w| awake - w < WORK_MS) {
                    continue;
                }
                worked = Some(awake);
                watcher.step(&recorder, recorder.now_ms(), awake);
            }
        });
    if let Err(e) = spawned {
        crate::commands::logger::write_line(
            &format!("Recording: the call watcher didn't start: {e}"),
            "stderr",
        );
    }
}

/// Milliseconds on a monotonic clock that stops while the computer sleeps: `Instant` on macOS
/// (`CLOCK_UPTIME_RAW`) and Linux, the unbiased interrupt time on Windows (`Instant` there counts
/// sleep).
fn awake_ms() -> i64 {
    #[cfg(windows)]
    {
        let mut t = 0u64;
        // SAFETY: writes the time into `t`.
        unsafe {
            let _ = windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime(&mut t);
        }
        (t / 10_000) as i64
    }
    #[cfg(not(windows))]
    {
        static BASE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        BASE.get_or_init(std::time::Instant::now)
            .elapsed()
            .as_millis() as i64
    }
}
