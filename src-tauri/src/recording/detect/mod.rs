//! Teams call detection (spec §2): a call starts when Teams takes the microphone and ends when it
//! has let it go for [`RELEASE_MS`], told only after a further [`REJOIN_MS`] grace in case the
//! person rejoins, so a rejoin within it is the same call. A [`CallDetector`] answers whether Teams
//! holds the microphone now (Core Audio process objects on macOS, capture sessions on Windows);
//! [`CallTracker`] turns those answers, asked once a second, into [`CallEvent`]s.
#[cfg(test)]
pub mod fake;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(windows)]
pub mod windows;

/// The microphone let go this long (ms) ends the call...
pub const RELEASE_MS: i64 = 2_000;
/// ...told this much later (ms), when no rejoin came.
pub const REJOIN_MS: i64 = 10_000;

/// Whether Teams holds the microphone now. Asked once a second from the watcher, with no lock of
/// Connect's held.
pub trait CallDetector: Send {
    fn teams_mic(&mut self) -> bool;
}

/// A call's start or end, in Unix milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallEvent {
    Started {
        at: i64,
    },
    /// `at` is when Teams let the microphone go.
    Ended {
        at: i64,
    },
}

/// The call as the detector's answers tell it.
#[derive(Debug, Default)]
pub struct CallTracker {
    on: bool,
    /// When Teams let the microphone go, while the call may still be rejoined.
    released: Option<i64>,
}

impl CallTracker {
    /// One answer of the detector at `now_ms`: `held` is whether Teams holds the microphone.
    pub fn step(&mut self, now_ms: i64, held: bool) -> Option<CallEvent> {
        if held {
            self.released = None;
            if self.on {
                return None;
            }
            self.on = true;
            return Some(CallEvent::Started { at: now_ms });
        }
        if !self.on {
            return None;
        }
        let since = *self.released.get_or_insert(now_ms);
        if now_ms - since < RELEASE_MS + REJOIN_MS {
            return None;
        }
        self.on = false;
        self.released = None;
        Some(CallEvent::Ended { at: since })
    }
}

/// This computer's detector: none where Connect can't tell (it then never sees a call).
pub fn system() -> Box<dyn CallDetector> {
    #[cfg(target_os = "macos")]
    return Box::new(macos::MacDetector);
    #[cfg(windows)]
    return Box::new(self::windows::WinDetector);
    #[cfg(not(any(target_os = "macos", windows)))]
    return Box::new(Silent);
}

#[cfg(not(any(target_os = "macos", windows)))]
struct Silent;
#[cfg(not(any(target_os = "macos", windows)))]
impl CallDetector for Silent {
    fn teams_mic(&mut self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tracker asked once a second over `held` (one answer per second from 0 ms).
    fn run(held: &[bool]) -> Vec<CallEvent> {
        let mut t = CallTracker::default();
        held.iter()
            .enumerate()
            .filter_map(|(i, h)| t.step(i as i64 * 1000, *h))
            .collect()
    }

    fn seconds(on: bool, n: usize) -> Vec<bool> {
        vec![on; n]
    }

    #[test]
    fn mic_held_starts_a_call() {
        let mut held = seconds(false, 3);
        held.extend(seconds(true, 5));
        assert_eq!(run(&held), [CallEvent::Started { at: 3000 }]);
        assert_eq!(run(&seconds(false, 30)), []);
    }

    #[test]
    fn release_for_2s_ends_it() {
        // Held 5 s, let go at 5 s and not taken again: the call ended at 5 s, told once the grace
        // after the 2 s release is over.
        let mut held = seconds(true, 5);
        held.extend(seconds(false, 30));
        assert_eq!(
            run(&held),
            [CallEvent::Started { at: 0 }, CallEvent::Ended { at: 5000 }]
        );
        let mut t = CallTracker::default();
        t.step(0, true);
        assert_eq!(t.step(5000, false), None);
        assert_eq!(t.step(5000 + RELEASE_MS + REJOIN_MS - 1, false), None);
        assert_eq!(
            t.step(5000 + RELEASE_MS + REJOIN_MS, false),
            Some(CallEvent::Ended { at: 5000 })
        );
        // A blip shorter than the release is no end at all.
        let mut held = seconds(true, 5);
        held.push(false);
        held.extend(seconds(true, 20));
        assert_eq!(run(&held), [CallEvent::Started { at: 0 }]);
    }

    #[test]
    fn rejoin_within_grace_is_one_call() {
        let mut held = seconds(true, 5);
        held.extend(seconds(false, 8));
        held.extend(seconds(true, 10));
        assert_eq!(run(&held), [CallEvent::Started { at: 0 }]);
    }
}
