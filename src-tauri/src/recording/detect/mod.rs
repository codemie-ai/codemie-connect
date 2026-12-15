//! Teams call detection (spec §2): a call starts when Teams takes the microphone and ends when it
//! has let it go for [`RELEASE_MS`], told only after a further [`REJOIN_MS`] grace in case the
//! person rejoins. A rejoin within it is told ([`CallEvent::Resumed`]): the recorder asks Teams'
//! call window whether it's the same call. A [`CallDetector`] answers whether Teams
//! holds the microphone now (Core Audio process objects on macOS, capture sessions on Windows);
//! [`CallTracker`] turns those answers, asked once a second, into [`CallEvent`]s.
//!
//! For Record now's any call, [`mic_apps`] answers which apps other than Connect hold the
//! microphone, named by [`app_name`].
#[cfg(test)]
pub mod fake;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(windows)]
pub mod windows;

use std::collections::HashSet;

/// The apps that name an any call ("Zoom call · 14:05", spec addendum): macOS bundle ids, matched
/// by prefix (a helper's id extends its app's)...
const BUNDLES: [(&str, &str); 7] = [
    ("us.zoom.xos", "Zoom"),
    ("com.tinyspeck.slackmacgap", "Slack"),
    ("com.microsoft.teams2", "Teams"),
    ("com.microsoft.teams", "Teams"),
    ("com.cisco.webex", "Webex"),
    ("com.hnc.Discord", "Discord"),
    ("com.apple.FaceTime", "FaceTime"),
];
/// ...and Windows executables, lowercase, matched whole (and `webex*.exe`, in [`app_name`]).
const EXES: [(&str, &str); 6] = [
    ("zoom.exe", "Zoom"),
    ("slack.exe", "Slack"),
    ("ms-teams.exe", "Teams"),
    ("teams.exe", "Teams"),
    ("discord.exe", "Discord"),
    ("ciscocollabhost.exe", "Webex"),
];

/// The name of the app with macOS bundle id or lowercase Windows executable `id` ("Zoom"), when
/// the spec's table names it; `None` for any other app, a browser among them.
pub fn app_name(id: &str) -> Option<&'static str> {
    BUNDLES
        .iter()
        .find(|(bundle, _)| id.starts_with(bundle))
        .or_else(|| EXES.iter().find(|(exe, _)| id == *exe))
        .map(|(_, name)| *name)
        .or_else(|| (id.starts_with("webex") && id.ends_with(".exe")).then_some("Webex"))
}

/// The apps holding the microphone, from the bundle ids or executables of the processes doing
/// so: one entry per app the table names (its helpers counted once), one `None` per other id.
fn apps(ids: impl IntoIterator<Item = String>) -> Vec<Option<String>> {
    let mut seen = HashSet::new();
    ids.into_iter()
        .filter_map(|id| {
            let name = app_name(&id);
            let key = (name, if name.is_some() { String::new() } else { id });
            seen.insert(key).then(|| name.map(str::to_string))
        })
        .collect()
}

/// The apps other than Connect (every process of its own id left out) holding the microphone
/// now, one entry each: `Some(name)` when [`app_name`] names it ([`super::MicApps`]). Kept
/// briefly for every caller, as [`CallDetector::teams_mic`]'s answer is.
pub fn mic_apps() -> Vec<Option<String>> {
    #[cfg(target_os = "macos")]
    return macos::mic_apps();
    #[cfg(windows)]
    return self::windows::mic_apps();
    #[cfg(not(any(target_os = "macos", windows)))]
    return Vec::new();
}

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
    /// Teams took the microphone again after letting it go for [`RELEASE_MS`] at least, within
    /// the grace: `released` is when it let go. The same call or the next one.
    Resumed {
        released: i64,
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
            let released = self.released.take();
            if self.on {
                return released
                    .filter(|r| now_ms - r >= RELEASE_MS)
                    .map(|released| CallEvent::Resumed { released });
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
    fn rejoin_within_grace_is_told() {
        // Let go at 5 s, taken again at 13 s: told, with when it let go; the call goes on.
        let mut held = seconds(true, 5);
        held.extend(seconds(false, 8));
        held.extend(seconds(true, 10));
        assert_eq!(
            run(&held),
            [
                CallEvent::Started { at: 0 },
                CallEvent::Resumed { released: 5000 }
            ]
        );
        // A blip shorter than the release is not a rejoin.
        let mut t = CallTracker::default();
        t.step(0, true);
        t.step(5000, false);
        assert_eq!(t.step(5000 + RELEASE_MS - 1, true), None);
        t.step(9000, false);
        assert_eq!(
            t.step(9000 + RELEASE_MS, true),
            Some(CallEvent::Resumed { released: 9000 })
        );
    }

    /// The spec addendum's table, row by row, and apps it doesn't name.
    #[test]
    fn app_name_follows_the_table() {
        let named = [
            ("us.zoom.xos", "Zoom"),
            ("com.tinyspeck.slackmacgap", "Slack"),
            ("com.microsoft.teams2", "Teams"),
            ("com.microsoft.teams", "Teams"),
            ("com.cisco.webex", "Webex"),
            ("com.hnc.Discord", "Discord"),
            ("com.apple.FaceTime", "FaceTime"),
            ("zoom.exe", "Zoom"),
            ("slack.exe", "Slack"),
            ("ms-teams.exe", "Teams"),
            ("teams.exe", "Teams"),
            ("discord.exe", "Discord"),
            ("webex.exe", "Webex"),
            ("ciscocollabhost.exe", "Webex"),
            // Helpers extend their app's bundle id; `webex*.exe` is any Webex executable.
            ("com.microsoft.teams2.helper.renderer", "Teams"),
            ("com.cisco.webexmeetingsapp", "Webex"),
            ("webexhost.exe", "Webex"),
        ];
        for (id, name) in named {
            assert_eq!(app_name(id), Some(name), "{id}");
        }
        for id in [
            "com.google.Chrome",
            "chrome.exe",
            "com.apple.Safari",
            "",
            "webex",
        ] {
            assert_eq!(app_name(id), None, "{id}");
        }
    }

    /// An app holding the mic from several processes (its helpers) is one entry; apps the table
    /// doesn't name are one `None` each.
    #[test]
    fn an_app_with_several_processes_counts_once() {
        let ids = [
            "com.microsoft.teams2.helper.renderer",
            "com.google.Chrome.helper",
            "com.microsoft.teams2",
            "com.google.Chrome.helper",
            "com.apple.WebKit.GPU",
        ];
        assert_eq!(
            apps(ids.map(String::from)),
            [Some("Teams".to_string()), None, None]
        );
        assert_eq!(apps(Vec::new()), Vec::<Option<String>>::new());
    }
}
