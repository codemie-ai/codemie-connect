//! Teams window reader (spec §6): follows Teams' mute button, sees who speaks (the speaking ring
//! on the video tiles) and lists the people, through macOS Accessibility (`macos`) and Windows UI
//! Automation (`windows`), while a call is recorded. It works within a CPU budget so Teams is
//! never slowed (Echo's whole-window reads every 3 s cost Teams 10–20%; the target is +3%).
//!
//! - Cached elements: the call window, the mute button and the tiles are found once
//!   ([`TeamsUi::locate`]) and re-read in place. The window is searched again only when a cached
//!   element dies, at most every [`FULL_READ_MIN_S`].
//! - Reads only when they matter: mute every [`MUTE_EVERY_MS`]; tiles every
//!   [`SPEAKING_EVERY_MS`] only while the remote track has speech; people and the call timer on
//!   start, then every [`PEOPLE_EVERY_S`].
//! - Each round of reads is timed ([`Budget`]): over [`BUDGET_SHARE`] of wall time in a minute
//!   stretches every interval until it fits.
//! - Share hold-off: Teams' share tray or picker, or the call window leaving the tree, pauses
//!   every read for [`HOLD_OFF_S`] (reads landing on Teams then can make the share fail).
//! - Fails open: mute unread for [`MUTE_FAIL_OPEN_S`] lets the mic through; a missing element is
//!   logged once and done without.
//! - Times are monotonic ([`Instant`]); the files carry seconds since the part's start.
//!
//! Wiring contract (the recording session starts it when `follow_mute || read_names`):
//! 1. `let wiring = Wiring::default();` share `wiring.voice` with the capture writer's voice
//!    detector (set while the remote track has speech), and OR `wiring.muted` with the manual
//!    mute into the session's `mute` flag.
//! 2. `ReaderLoop::new(ui, part_folder, t0, wiring.clone()).start()`, with `ui` from [`system`]
//!    and `t0` the session's start: its own thread at low priority, writing `speaking.jsonl`
//!    (`{t, names}`), `people.json` (`["name", …]`) and `mute.jsonl` (`{from, to}`) into the part
//!    folder.
//! 3. `wiring.call` holds the window's title and Teams' call timer for
//!    `matching::meeting_for_call` (`began` = now − [`CallFacts::timer_s`]); `wiring.sharing` is
//!    set while it holds off (the live transcript's `PauseWhy::Sharing`).
//! 4. When the part ends, set `wiring.stop` and join the handle: it closes an open mute span and
//!    clears `muted` and `sharing`.
#![allow(dead_code)] // Started with a recording session by a later task.
#[cfg(test)]
pub mod fake;
#[cfg(target_os = "macos")]
pub mod macos;
pub mod ring;
#[cfg(windows)]
pub mod windows;

pub use ring::calibrate;

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The reader's share of wall time, at most, over [`BUDGET_WINDOW_S`].
pub const BUDGET_SHARE: f64 = 0.02;
pub const BUDGET_WINDOW_S: u64 = 60;
/// The mute button is read this often (ms).
pub const MUTE_EVERY_MS: u64 = 500;
/// The tiles are read this often (ms), only while the remote track has speech.
pub const SPEAKING_EVERY_MS: u64 = 500;
/// People and the call timer are read on start, then this often (s).
pub const PEOPLE_EVERY_S: u64 = 60;
/// The window is searched again at most this often (s).
pub const FULL_READ_MIN_S: u64 = 30;
/// Every read pauses this long (s) for Teams' share tray or picker, or a call window gone.
pub const HOLD_OFF_S: u64 = 30;
/// Mute unread this long (s) counts as unmuted.
pub const MUTE_FAIL_OPEN_S: u64 = 5;

/// How often the loop wakes: the voice flag's edges and the stop flag are seen within it.
const TICK: Duration = Duration::from_millis(100);
/// While the ring isn't known, the tiles are read once this long after the speech stops: the
/// silences it must be off in (reads come only with speech otherwise, and F1 needs both).
const QUIET_PROBE: Duration = Duration::from_millis(1_500);
/// Calibration is tried every this many tile reads...
const CALIBRATE_EVERY: usize = 20;
/// ...over the last this many (about 5 min of speech).
const CALIBRATION_KEEP: usize = 600;

/// Teams' microphone button: an HTML id (AXDOMIdentifier on macOS, AutomationId on Windows; the
/// same web app on both). The window holding it is the call window.
const MUTE_ID: &str = "microphone-button";
/// How English Teams labels the user's own tile ("Myself video, Ann Lee, …").
const SELF_TILE: &str = "Myself video";

/// Teams' call window, when found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallWindow {
    /// The meeting or chat the call is in, as the window is titled.
    pub title: Option<String>,
}

/// A video tile: the person's name and the classes of the tile's element and a few inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tile {
    pub name: String,
    pub classes: Vec<String>,
}

/// Teams' call window as the platform reads it, from the reader's thread only. `locate` finds
/// the window and caches its elements (the one whole-window search); the rest re-read cached
/// elements and answer `None` when theirs is missing, dead or unreadable.
pub trait TeamsUi: Send {
    fn locate(&mut self) -> Option<CallWindow>;
    /// Teams shows the microphone muted.
    fn muted(&mut self) -> Option<bool>;
    /// The tiles and their classes now.
    fn speaking(&mut self) -> Option<Vec<Tile>>;
    /// The names on the call's tiles.
    fn people(&mut self) -> Option<Vec<String>>;
    /// Teams' call timer: seconds since the call began.
    fn timer_s(&mut self) -> Option<u32>;
    /// Teams' share tray or picker is up.
    fn sharing(&mut self) -> bool;
}

/// This computer's Teams window reader, where there is one.
pub fn system() -> Option<Box<dyn TeamsUi>> {
    #[cfg(target_os = "macos")]
    return Some(Box::<macos::MacUi>::default());
    #[cfg(windows)]
    return Some(Box::<self::windows::WinUi>::default());
    #[cfg(not(any(target_os = "macos", windows)))]
    return None;
}

/// The reader's time in Teams, measured per round of reads. Every interval stretches by one
/// factor so that the rounds' cost at the base intervals (each round's time × the factor its gap
/// was set with) fits [`BUDGET_SHARE`] of [`BUDGET_WINDOW_S`]: 30 ms rounds every 500 ms (6%)
/// end up 1.5 s apart.
#[derive(Debug)]
pub struct Budget {
    rounds: VecDeque<(Instant, f64)>,
    factor: f64,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget {
            rounds: VecDeque::new(),
            factor: 1.0,
        }
    }
}

impl Budget {
    /// A round of reads took `took`, ending at `now`.
    pub fn spent(&mut self, took: Duration, now: Instant) {
        let window = Duration::from_secs(BUDGET_WINDOW_S);
        self.rounds
            .push_back((now, took.as_secs_f64() * self.factor));
        while self
            .rounds
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > window)
        {
            self.rounds.pop_front();
        }
        let demand = self.rounds.iter().map(|(_, s)| s).sum::<f64>() / BUDGET_WINDOW_S as f64;
        self.factor = (demand / BUDGET_SHARE).max(1.0);
    }

    /// `base`, stretched to fit the budget.
    pub fn stretch(&self, base: Duration) -> Duration {
        base.mul_f64(self.factor)
    }
}

/// What the reader saw of the call, for matching it to a meeting.
#[derive(Debug, Clone, Default)]
pub struct CallFacts {
    /// The call window's title.
    pub title: Option<String>,
    /// Teams' call timer (seconds) and when it was read.
    pub timer: Option<(u32, Instant)>,
}

impl CallFacts {
    /// The call timer at `now`: seconds since the call began.
    pub fn timer_s(&self, now: Instant) -> Option<u32> {
        let (s, at) = self.timer?;
        Some(s.saturating_add(now.saturating_duration_since(at).as_secs() as u32))
    }
}

/// The reader's handles, shared with the recording (the wiring contract above).
#[derive(Clone, Default)]
pub struct Wiring {
    /// In: the remote track has speech now.
    pub voice: Arc<AtomicBool>,
    /// Out: Teams shows the microphone muted (false when unknown).
    pub muted: Arc<AtomicBool>,
    /// Out: the reader holds off for Teams' share tray or picker, or a call window gone.
    pub sharing: Arc<AtomicBool>,
    /// In: stops the reader (within a tick, or a read's timeout).
    pub stop: Arc<AtomicBool>,
    /// Out: the call window's title and Teams' call timer.
    pub call: Arc<Mutex<CallFacts>>,
}

/// The cached elements, by index into `ReaderLoop::answered`.
const MUTE: usize = 0;
const TILES: usize = 1;
const PEOPLE: usize = 2;
/// What is said, once a call, when one is never found.
const MISSING: [(&str, &str); 3] = [
    (
        "mute",
        "Recording: Teams' mute button wasn't found or read; the microphone is recorded as is.",
    ),
    (
        "tiles",
        "Recording: Teams' video tiles weren't found; who speaks isn't seen.",
    ),
    ("people", "Recording: Teams' participants weren't found."),
];

/// The reads one round made.
#[derive(Default, PartialEq)]
struct Did {
    locate: bool,
    mute: bool,
    tiles: bool,
    people: bool,
}

/// The reader of one recorded part (see the module's wiring contract).
pub struct ReaderLoop {
    ui: Box<dyn TeamsUi>,
    folder: PathBuf,
    started: Instant,
    wiring: Wiring,
    clock: Box<dyn Fn() -> Instant + Send>,
    log: Box<dyn FnMut(&str) + Send>,
    budget: Budget,
    /// What was logged once already.
    noted: Vec<&'static str>,
    /// The call window's elements are cached; otherwise only `locate` runs.
    located: bool,
    /// A cached tile or the people's stage died: search again when allowed.
    relocate: bool,
    /// A call window was found (so its leaving holds the reads off).
    had_window: bool,
    last_locate: Option<Instant>,
    hold_until: Option<Instant>,
    /// Which elements answered since the last `locate`: their `None` then means they died.
    answered: [bool; 3],
    next_mute: Instant,
    next_tiles: Instant,
    next_people: Instant,
    /// The last mute answer and when; `mute_ok` while it's followed (read fine, no hold-off).
    mute: Option<(bool, Instant)>,
    mute_ok: bool,
    mute_from: Option<f64>,
    voice_from: Option<f64>,
    /// Voiced spans, kept until the ring is known.
    spans: Vec<(f64, f64)>,
    probe_at: Option<Instant>,
    ring: Option<String>,
    /// Tile reads, kept until the ring is known.
    samples: VecDeque<(f64, Vec<Tile>)>,
    since_try: usize,
    people: Vec<String>,
}

impl ReaderLoop {
    /// The reader of the part in `folder` that started at `started`.
    pub fn new(
        ui: Box<dyn TeamsUi>,
        folder: PathBuf,
        started: Instant,
        wiring: Wiring,
    ) -> ReaderLoop {
        ReaderLoop {
            ui,
            folder,
            started,
            wiring,
            clock: Box::new(Instant::now),
            log: Box::new(|line| crate::commands::logger::write_line(line, "info")),
            budget: Budget::default(),
            noted: Vec::new(),
            located: false,
            relocate: false,
            had_window: false,
            last_locate: None,
            hold_until: None,
            answered: [false; 3],
            next_mute: started,
            next_tiles: started,
            next_people: started,
            mute: None,
            mute_ok: false,
            mute_from: None,
            voice_from: None,
            spans: Vec::new(),
            probe_at: None,
            ring: None,
            samples: VecDeque::new(),
            since_try: 0,
            people: Vec::new(),
        }
    }

    /// Runs the reader on its own low-priority thread until `wiring.stop` is set.
    pub fn start(mut self) -> std::io::Result<JoinHandle<()>> {
        std::thread::Builder::new()
            .name("teams-ui".into())
            .spawn(move || {
                lower_priority();
                while !self.wiring.stop.load(SeqCst) {
                    let now = (self.clock)();
                    self.step(now);
                    let after = (self.clock)();
                    if let Some(rest) = (now + TICK).checked_duration_since(after) {
                        std::thread::sleep(rest);
                    }
                }
                let now = (self.clock)();
                self.finish(now);
            })
    }

    /// One tick at `now`: the voice flag, then the reads that are due (none while held off).
    fn step(&mut self, now: Instant) {
        let t = self.secs(now);
        self.follow_voice(now, t);
        let held = self.hold_until.is_some_and(|until| now < until);
        if !held && self.hold_until.take().is_some() {
            self.wiring.sharing.store(false, SeqCst);
        }
        if !held {
            let begun = (self.clock)();
            let did = self.round(now, t);
            if did != Did::default() {
                let end = (self.clock)();
                self.budget.spent(end.saturating_duration_since(begun), end);
                let next = |base: Duration| now + self.budget.stretch(base);
                if did.mute {
                    self.next_mute = next(Duration::from_millis(MUTE_EVERY_MS));
                }
                if did.tiles {
                    self.next_tiles = next(Duration::from_millis(SPEAKING_EVERY_MS));
                }
                if did.people {
                    self.next_people = next(Duration::from_secs(PEOPLE_EVERY_S));
                }
            }
        }
        self.settle_mute(now, t);
    }

    /// The reads due at `now`.
    fn round(&mut self, now: Instant, t: f64) -> Did {
        let mut did = Did::default();
        if !self.located || self.relocate {
            let full_read = self.budget.stretch(Duration::from_secs(FULL_READ_MIN_S));
            if self
                .last_locate
                .is_none_or(|at| now.duration_since(at) >= full_read)
            {
                did.locate = true;
                self.last_locate = Some(now);
                self.relocate = false;
                let Some(window) = self.ui.locate() else {
                    self.located = false;
                    self.mute_ok = false;
                    self.note(
                        "window",
                        "Recording: Teams' call window wasn't found (no Accessibility permission, or Teams changed); recording without its mute, speakers and people.",
                    );
                    if self.had_window {
                        self.hold_off(now);
                    }
                    return did;
                };
                self.located = true;
                self.had_window = true;
                self.answered = [false; 3];
                (self.next_mute, self.next_tiles, self.next_people) = (now, now, now);
                lock(&self.wiring.call).title = window.title;
            } else if !self.located {
                return did;
            }
        }
        if now >= self.next_mute {
            did.mute = true;
            if self.ui.sharing() {
                self.hold_off(now);
                return did;
            }
            match self.ui.muted() {
                Some(muted) => {
                    self.answered[MUTE] = true;
                    self.mute = Some((muted, now));
                    self.mute_ok = true;
                }
                None => {
                    self.mute_ok = false;
                    self.lost(MUTE);
                }
            }
        }
        let probe = self.voice_from.is_none() && self.probe_at.is_some_and(|at| now >= at);
        if self.located && (probe || (self.voice_from.is_some() && now >= self.next_tiles)) {
            did.tiles = true;
            self.probe_at = None;
            match self.ui.speaking() {
                Some(tiles) => {
                    self.answered[TILES] = true;
                    self.lit(t, tiles);
                }
                None => self.lost(TILES),
            }
        }
        if self.located && now >= self.next_people {
            did.people = true;
            match self.ui.people() {
                Some(names) => {
                    self.answered[PEOPLE] = true;
                    self.joined(names);
                }
                None => self.lost(PEOPLE),
            }
            if let Some(s) = self.ui.timer_s() {
                lock(&self.wiring.call).timer = Some((s, now));
            }
        }
        did
    }

    /// An element read `None`: never found since the last search (said once), or died (search
    /// again; a dead mute button means the window went, so nothing is read until then).
    fn lost(&mut self, which: usize) {
        if !self.answered[which] {
            let (key, line) = MISSING[which];
            return self.note(key, line);
        }
        self.answered[which] = false;
        if which == MUTE {
            self.located = false;
        } else {
            self.relocate = true;
        }
    }

    fn hold_off(&mut self, now: Instant) {
        self.hold_until = Some(now + Duration::from_secs(HOLD_OFF_S));
        self.mute_ok = false;
        self.wiring.sharing.store(true, SeqCst);
    }

    /// The voice flag's edges: spans while the ring is learned, and a quiet probe after each.
    fn follow_voice(&mut self, now: Instant, t: f64) {
        match (self.wiring.voice.load(SeqCst), self.voice_from) {
            (true, None) => {
                self.voice_from = Some(t);
                self.probe_at = None;
            }
            (false, Some(from)) => {
                self.voice_from = None;
                if self.ring.is_none() {
                    self.spans.push((from, t));
                    self.probe_at = Some(now + QUIET_PROBE);
                }
            }
            _ => {}
        }
    }

    /// The mute flag: the last answer while followed, or for [`MUTE_FAIL_OPEN_S`] after it.
    fn settle_mute(&mut self, now: Instant, t: f64) {
        let fresh = Duration::from_secs(MUTE_FAIL_OPEN_S);
        let on =
            matches!(self.mute, Some((true, at)) if self.mute_ok || now.duration_since(at) < fresh);
        self.set_mute(on, t);
    }

    fn set_mute(&mut self, on: bool, t: f64) {
        if self.wiring.muted.swap(on, SeqCst) == on {
            return;
        }
        if on {
            self.mute_from = Some(t);
        } else if let Some(from) = self.mute_from.take() {
            self.append("mute.jsonl", &[json!({ "from": from, "to": t })]);
        }
    }

    /// A tile read: a `speaking.jsonl` line once the ring is known, else kept to learn it.
    fn lit(&mut self, t: f64, tiles: Vec<Tile>) {
        if let Some(ring) = &self.ring {
            let line = lit_line(t, &tiles, ring);
            return self.append("speaking.jsonl", &[line]);
        }
        if self.samples.len() == CALIBRATION_KEEP {
            self.samples.pop_front();
        }
        self.samples.push_back((t, tiles));
        self.since_try += 1;
        if self.since_try < CALIBRATE_EVERY {
            return;
        }
        self.since_try = 0;
        let mut spans = self.spans.clone();
        if let Some(from) = self.voice_from {
            spans.push((from, t + 0.001));
        }
        let Some(ring) = calibrate(self.samples.make_contiguous(), &spans) else {
            return;
        };
        (self.log)(&format!(
            "Recording: Teams' speaking ring is the tiles' \"{ring}\" class."
        ));
        let lines: Vec<Value> = self
            .samples
            .drain(..)
            .map(|(t, tiles)| lit_line(t, &tiles, &ring))
            .collect();
        self.append("speaking.jsonl", &lines);
        self.spans.clear();
        self.probe_at = None;
        self.ring = Some(ring);
    }

    /// People read: `people.json` lists everyone seen, in order, when someone new shows.
    fn joined(&mut self, names: Vec<String>) {
        let before = self.people.len();
        for name in names {
            if !self.people.contains(&name) {
                self.people.push(name);
            }
        }
        if self.people.len() == before {
            return;
        }
        let path = self.folder.join("people.json");
        let tmp = self.folder.join("people.json.tmp");
        let body = serde_json::to_vec(&self.people).unwrap_or_default();
        if let Err(e) = std::fs::write(&tmp, body).and_then(|()| std::fs::rename(&tmp, &path)) {
            self.note(
                "files",
                &format!(
                    "Recording: the Teams reader couldn't write {}: {e}",
                    path.display()
                ),
            );
        }
    }

    fn append(&mut self, file: &str, lines: &[Value]) {
        let path = self.folder.join(file);
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| {
                let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
                f.write_all(text.as_bytes())
            });
        if let Err(e) = written {
            self.note(
                "files",
                &format!(
                    "Recording: the Teams reader couldn't write {}: {e}",
                    path.display()
                ),
            );
        }
    }

    fn note(&mut self, key: &'static str, line: &str) {
        if !self.noted.contains(&key) {
            self.noted.push(key);
            (self.log)(line);
        }
    }

    /// The reader stops at `now`: an open mute span ends, the flags clear.
    fn finish(&mut self, now: Instant) {
        let t = self.secs(now);
        self.set_mute(false, t);
        self.wiring.sharing.store(false, SeqCst);
        if self.ring.is_none() && !self.samples.is_empty() {
            self.note(
                "ring",
                "Recording: Teams' speaking ring wasn't learned in this call; who speaks isn't named from it.",
            );
        }
    }

    /// Seconds since the part's start, to the millisecond.
    fn secs(&self, now: Instant) -> f64 {
        now.saturating_duration_since(self.started).as_millis() as f64 / 1000.0
    }
}

fn lit_line(t: f64, tiles: &[Tile], ring: &str) -> Value {
    let names: Vec<&str> = tiles
        .iter()
        .filter(|tile| tile.classes.iter().any(|c| c == ring))
        .map(|tile| tile.name.as_str())
        .collect();
    json!({ "t": t, "names": names })
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Teams' call timer ("36:28", "1:02:03") in seconds; the same in every language.
fn timer_text_s(text: &str) -> Option<u32> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    let digits = |p: &&str| !p.is_empty() && p.len() <= 2 && p.bytes().all(|b| b.is_ascii_digit());
    if !(2..=3).contains(&parts.len())
        || !parts.iter().all(digits)
        || parts[1..].iter().any(|p| p.len() != 2)
    {
        return None;
    }
    let mut total = 0u32;
    for (i, p) in parts.iter().enumerate() {
        let n: u32 = p.parse().ok()?;
        if i > 0 && n >= 60 {
            return None;
        }
        total = total * 60 + n;
    }
    Some(total)
}

/// A tile's label → the person's name: its first comma-separated part ("Ann Lee, video is on,
/// muted"); the user's own tile ("Myself video, Ann Lee, …", English Teams only) by its second.
fn tile_name(label: &str) -> Option<String> {
    let mut parts = label.split(',').map(str::trim);
    let first = parts.next()?;
    let name = if first == SELF_TILE {
        parts.next()?
    } else {
        first
    };
    name.chars()
        .any(char::is_alphabetic)
        .then(|| name.to_string())
}

/// Muted? from the mute button's label, English only: "Unmute …" ⇒ muted, "Mute …" ⇒ live.
fn muted_from_label(label: &str) -> Option<bool> {
    let label = label.trim_start().to_ascii_lowercase();
    if label.starts_with("unmute") {
        Some(true)
    } else if label.starts_with("mute") {
        Some(false)
    } else {
        None
    }
}

/// The reader yields to the person's work (and to Teams): utility QoS on macOS, below normal on
/// Windows.
fn lower_priority() {
    #[cfg(target_os = "macos")]
    // SAFETY: sets this thread's own QoS class.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    #[cfg(windows)]
    // SAFETY: lowers this thread's own priority.
    unsafe {
        use ::windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{times, Calls, FakeClock, FakeUi};
    use super::*;
    use std::sync::atomic::Ordering::SeqCst;

    struct Run {
        reader: ReaderLoop,
        clock: FakeClock,
        wiring: Wiring,
        calls: Calls,
        logs: Arc<Mutex<Vec<String>>>,
        dir: tempfile::TempDir,
    }

    fn run(ui: FakeUi, clock: &FakeClock) -> Run {
        let dir = tempfile::tempdir().unwrap();
        let wiring = Wiring::default();
        let logs = Arc::new(Mutex::new(Vec::new()));
        let calls = ui.calls.clone();
        let mut reader = ReaderLoop::new(
            Box::new(ui),
            dir.path().to_path_buf(),
            clock.start(),
            wiring.clone(),
        );
        let c = clock.clone();
        reader.clock = Box::new(move || c.now());
        let l = logs.clone();
        reader.log = Box::new(move |s| l.lock().unwrap().push(s.to_string()));
        Run {
            reader,
            clock: clock.clone(),
            wiring,
            calls,
            logs,
            dir,
        }
    }

    fn quiet(_: f64) -> bool {
        false
    }

    impl Run {
        /// Steps the reader once a tick until `until` seconds, the voice flag set by `voice(t)`.
        fn until(&mut self, until: f64, voice: impl Fn(f64) -> bool) {
            while self.clock.secs() < until {
                let now = self.clock.now();
                self.wiring.voice.store(voice(self.clock.secs()), SeqCst);
                self.reader.step(now);
                self.clock.at_least(now + TICK);
            }
        }

        fn finish(&mut self) {
            let now = self.clock.now();
            self.reader.finish(now);
        }

        fn muted(&self) -> bool {
            self.wiring.muted.load(SeqCst)
        }

        fn sharing(&self) -> bool {
            self.wiring.sharing.load(SeqCst)
        }

        fn lines(&self, file: &str) -> Vec<serde_json::Value> {
            std::fs::read_to_string(self.dir.path().join(file))
                .unwrap_or_default()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        }

        fn calls_between(&self, from: f64, to: f64) -> Vec<(&'static str, f64)> {
            self.calls
                .lock()
                .unwrap()
                .iter()
                .filter(|(_, t)| *t > from && *t < to)
                .cloned()
                .collect()
        }
    }

    fn secs(v: &serde_json::Value) -> f64 {
        v.as_f64().unwrap()
    }

    #[test]
    fn mute_spans_zero_the_mic() {
        let clock = FakeClock::new();
        let mut ui = FakeUi::new(&clock);
        ui.muted = Box::new(|t| Some((10.0..20.0).contains(&t) || t >= 25.0));
        let mut r = run(ui, &clock);
        r.until(9.0, quiet);
        assert!(!r.muted());
        r.until(15.0, quiet);
        assert!(r.muted(), "muted in Teams: the capture zeros the mic");
        r.until(22.0, quiet);
        assert!(!r.muted());
        r.until(30.0, quiet);
        assert!(r.muted());
        r.finish();
        assert!(!r.muted());
        let spans = r.lines("mute.jsonl");
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert!((10.0..10.6).contains(&secs(&spans[0]["from"])), "{spans:?}");
        assert!((20.0..20.6).contains(&secs(&spans[0]["to"])), "{spans:?}");
        // A span still open when the reader stops ends there.
        assert!((25.0..25.6).contains(&secs(&spans[1]["from"])), "{spans:?}");
        assert!((30.0..30.2).contains(&secs(&spans[1]["to"])), "{spans:?}");
    }

    #[test]
    fn no_reads_while_nobody_speaks() {
        let clock = FakeClock::new();
        let mut r = run(FakeUi::new(&clock), &clock);
        r.until(60.0, quiet);
        assert_eq!(times(&r.calls, "speaking").len(), 0);
        assert!(times(&r.calls, "muted").len() >= 100);
        // Remote speech: the tiles are read every 500 ms while it lasts.
        r.until(71.0, |t| (60.0..70.0).contains(&t));
        let reads = times(&r.calls, "speaking");
        assert!(reads.len() >= 18, "{reads:?}");
        assert!(reads.iter().all(|t| (60.0..71.0).contains(t)), "{reads:?}");
    }

    #[test]
    fn budget_stretches_intervals_over_2_percent() {
        let start = Instant::now();
        let mut b = Budget::default();
        for i in 0..120 {
            b.spent(
                Duration::from_millis(30),
                start + Duration::from_millis(500 * i),
            );
        }
        assert!(b.stretch(Duration::from_millis(500)) >= Duration::from_millis(1500));
        // Cheap reads keep their pace.
        let mut b = Budget::default();
        for i in 0..120 {
            b.spent(
                Duration::from_millis(1),
                start + Duration::from_millis(500 * i),
            );
        }
        assert_eq!(
            b.stretch(Duration::from_millis(500)),
            Duration::from_millis(500)
        );
        // The reader follows it: 30 ms mute reads end up 1.5 s apart.
        let clock = FakeClock::new();
        let mut ui = FakeUi::new(&clock);
        ui.cost = Box::new(|name| Duration::from_millis(if name == "muted" { 30 } else { 0 }));
        let mut r = run(ui, &clock);
        r.until(180.0, quiet);
        let reads: Vec<f64> = times(&r.calls, "muted")
            .into_iter()
            .filter(|t| *t >= 120.0)
            .collect();
        assert!(
            (36..=42).contains(&reads.len()),
            "{} reads in the last minute",
            reads.len()
        );
        assert!(reads.windows(2).all(|w| w[1] - w[0] >= 1.45), "{reads:?}");
    }

    #[test]
    fn share_ui_holds_every_reader_for_30s() {
        let clock = FakeClock::new();
        let mut ui = FakeUi::new(&clock);
        ui.sharing = Box::new(|t| (10.0..12.0).contains(&t));
        ui.muted = Box::new(|_| Some(true));
        ui.speaking = Box::new(|_| Some(vec![]));
        let mut r = run(ui, &clock);
        r.until(9.0, |_| true);
        assert!(r.muted());
        r.until(20.0, |_| true);
        assert!(r.sharing());
        assert!(!r.muted(), "mute unread for 5 s fails open");
        r.until(60.0, |_| true);
        assert!(!r.sharing());
        assert!(r.muted());
        let held = r.calls_between(10.1, 40.0);
        assert!(held.is_empty(), "read during the hold-off: {held:?}");
        let after = r.calls_between(40.0, 60.0);
        for name in ["sharing", "muted", "speaking"] {
            assert!(
                after.iter().any(|(n, _)| *n == name),
                "{name} after the hold-off"
            );
        }
    }

    #[test]
    fn reader_without_elements_fails_open_and_logs_once() {
        // The call window and its elements vanish at 10 s and are never found again.
        let clock = FakeClock::new();
        let mut ui = FakeUi::new(&clock);
        ui.locate = Box::new(|t| (t < 10.0).then_some(CallWindow { title: None }));
        ui.muted = Box::new(|t| (t < 10.0).then_some(true));
        let mut r = run(ui, &clock);
        r.until(5.0, quiet);
        assert!(r.muted());
        r.until(16.0, quiet);
        assert!(!r.muted(), "fails open within 5 s");
        r.until(300.0, quiet);
        assert!(!r.muted());
        assert_eq!(
            r.logs.lock().unwrap().len(),
            1,
            "{:?}",
            r.logs.lock().unwrap()
        );
        assert!(times(&r.calls, "locate").len() <= 12);
        assert!(times(&r.calls, "muted").iter().all(|t| *t < 10.2));

        // Never found at all: the mic stays as is, one line in the log.
        let clock = FakeClock::new();
        let mut ui = FakeUi::new(&clock);
        ui.locate = Box::new(|_| None);
        let mut r = run(ui, &clock);
        r.until(300.0, quiet);
        assert!(!r.muted());
        assert_eq!(
            r.logs.lock().unwrap().len(),
            1,
            "{:?}",
            r.logs.lock().unwrap()
        );
        assert_eq!(times(&r.calls, "muted").len(), 0);
        assert!(times(&r.calls, "locate").len() <= 11);
    }

    #[test]
    fn cached_elements_are_reread_not_refound() {
        let clock = FakeClock::new();
        let mut r = run(FakeUi::new(&clock), &clock);
        r.until(60.0, quiet);
        assert_eq!(times(&r.calls, "locate").len(), 1);
        assert!(times(&r.calls, "muted").len() >= 100);
    }

    #[test]
    fn speaking_and_people_files_name_who_was_lit() {
        // Ann talks 0–10 s, Bo 20–30 s; the ring is "x9a", "tile" is on every tile.
        let clock = FakeClock::new();
        let mut ui = FakeUi::new(&clock);
        let talking = |t: f64| (0.0..10.0).contains(&t) || (20.0..30.0).contains(&t);
        ui.speaking = Box::new(|t| {
            let tile = |name: &str, lit: bool| Tile {
                name: name.into(),
                classes: if lit {
                    vec!["tile".into(), "x9a".into()]
                } else {
                    vec!["tile".into()]
                },
            };
            Some(vec![
                tile("Ann", (0.5..10.0).contains(&t)),
                tile("Bo", (20.5..30.0).contains(&t)),
                tile("Cy", false),
            ])
        });
        ui.people = Box::new(|t| {
            Some(if t < 30.0 {
                vec!["Ann".into()]
            } else {
                vec!["Ann".into(), "Bo".into()]
            })
        });
        ui.timer_s = Box::new(|t| Some(125 + t as u32));
        let mut r = run(ui, &clock);
        r.until(65.0, talking);
        r.finish();
        let lines = r.lines("speaking.jsonl");
        assert!(lines.len() >= 30, "{lines:?}");
        let names = |l: &serde_json::Value| l["names"].as_array().unwrap().clone();
        for l in &lines {
            let t = secs(&l["t"]);
            if (1.0..10.0).contains(&t) {
                assert_eq!(names(l), [serde_json::json!("Ann")], "{l}");
            }
            if (21.0..30.0).contains(&t) {
                assert_eq!(names(l), [serde_json::json!("Bo")], "{l}");
            }
        }
        let people: Vec<String> = serde_json::from_str(
            &std::fs::read_to_string(r.dir.path().join("people.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(people, ["Ann", "Bo"]);
        let call = r.wiring.call.lock().unwrap().clone();
        assert_eq!(call.title.as_deref(), Some("Weekly sync"));
        let timer = call.timer_s(r.clock.now()).unwrap();
        assert!((189..=191).contains(&timer), "{timer}");
    }

    #[test]
    fn timer_tiles_and_mute_labels_are_read() {
        assert_eq!(timer_text_s("36:28"), Some(36 * 60 + 28));
        assert_eq!(timer_text_s(" 1:02:03 "), Some(3723));
        for not in ["", "12", "1:2", "0:75", "a:bc", "1:02:03:04", "Ann Lee"] {
            assert_eq!(timer_text_s(not), None, "{not}");
        }
        assert_eq!(
            tile_name("Ann Lee, video is on, muted").as_deref(),
            Some("Ann Lee")
        );
        assert_eq!(
            tile_name("Myself video, Ann Lee, muted").as_deref(),
            Some("Ann Lee")
        );
        assert_eq!(tile_name(" , 12").as_deref(), None);
        assert_eq!(muted_from_label("Unmute (⌘+Shift+M)"), Some(true));
        assert_eq!(muted_from_label("Mute (⌘+Shift+M)"), Some(false));
        assert_eq!(muted_from_label("Stummschalten"), None);
    }
}
