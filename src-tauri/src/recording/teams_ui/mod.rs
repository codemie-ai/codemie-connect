//! Teams window reader (spec §6): follows Teams' mute button, sees who speaks (the speaking ring
//! on the video tiles) and lists the people, through macOS Accessibility (`macos`) and Windows UI
//! Automation (`windows`), while a call is recorded. It works within a CPU budget so Teams is
//! never slowed (Echo's whole-window reads every 3 s cost Teams 10–20%; the target is +3%).
//!
//! - Cached elements: the call window, the mute button and the tiles are found once
//!   ([`TeamsUi::locate`]) and re-read in place. The window is searched again only when a cached
//!   element dies (misses [`MISSES_DEAD`] reads in a row), at most every [`FULL_READ_MIN_S`]; the
//!   platform caps one search near a second, taking Teams' windows in turn ([`Turns`]).
//! - Reads only when they matter: mute every [`MUTE_EVERY_MS`]; tiles every
//!   [`SPEAKING_EVERY_MS`] only while the remote track has speech; people and the call timer on
//!   start, then every [`PEOPLE_EVERY_S`]. The timer counts only once it is seen ticking.
//! - Each round of reads is timed ([`Budget`]): over [`BUDGET_SHARE`] of wall time in a minute
//!   stretches every interval until it fits; mute reads stay within [`MUTE_EVERY_MAX`].
//! - Share hold-off: Teams' share tray or picker, or the call window leaving the tree, pauses
//!   every read for [`HOLD_OFF_S`] (reads landing on Teams then can make the share fail); a tray
//!   still up after [`SHARE_HOLDS_MAX`] of them in a row is taken for something else.
//! - Fails open by time alone: a mute answer holds for [`MUTE_FAIL_OPEN_S`] ([`Muted`]), so a
//!   reader that is slow, blocked or stopped lets the mic through. A missing element is logged
//!   once and done without.
//! - Times are monotonic ([`Instant`]); the files carry seconds since the part's start.
//!
//! Wiring contract (the recording session starts it when `follow_mute || read_names`):
//! 1. `let wiring = Wiring::default();` share `wiring.voice` with the capture writer's voice
//!    detector (set while the remote track has speech). The capture zeros the mic while
//!    `wiring.muted.at(Instant::now())` or the manual mute is on, checked per chunk: it turns
//!    false by itself [`MUTE_FAIL_OPEN_S`] after the last muted answer.
//! 2. `ReaderLoop::new(ui, part_folder, t0, wiring.clone()).start()`, with `ui` from [`system`]
//!    and `t0` the session's start: its own thread at low priority, writing `speaking.jsonl`
//!    (`{t, names}`), `people.json` (`["name", …]`) and `mute.jsonl` (`{from, to}`) into the part
//!    folder.
//! 3. `wiring.call` holds the window's title and Teams' call timer for
//!    `matching::meeting_for_call` (`began` = now − [`CallFacts::timer_s`]). `wiring.sharing` is
//!    set while Teams' share tray or picker holds the reads off (the live transcript's
//!    `PauseWhy::Sharing`); `wiring.held` while any hold-off lasts (a hidden call window too).
//! 4. When the part ends, set `wiring.stop` and join the handle (about a second at most: a
//!    platform call is capped, and the reader checks `stop` between calls). It closes an open
//!    mute span and clears `muted`, `sharing` and `held`.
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
/// A mute answer holds this long (s); unread longer, the mic counts as unmuted.
pub const MUTE_FAIL_OPEN_S: u64 = 5;

/// How often the loop wakes: the voice flag's edges and the stop flag are seen within it.
const TICK: Duration = Duration::from_millis(100);
/// A share tray up this many hold-offs in a row is taken for something else (a flyout holding
/// the focus that says it's a dialog): the reads go on.
const SHARE_HOLDS_MAX: u8 = 4;
/// Mute reads stay this close whatever the budget, so a healthy reader's answers never lapse.
const MUTE_EVERY_MAX: Duration = Duration::from_secs(3);
/// The most the budget stretches the intervals.
const FACTOR_MAX: f64 = 10.0;
/// An element that answered is dead after this many misses in a row (one is a hiccup).
const MISSES_DEAD: u8 = 2;
/// The call timer counts once a second read this much after the first shows it ticking.
const TIMER_CHECK: Duration = Duration::from_secs(3);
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
/// The platforms' notes ([`TeamsUi::notes`]).
const ENGLISH_MUTE: &str =
    "Recording: Teams' mute is followed by its English label (no language-neutral state found).";
const SEARCH_CUT: &str =
    "Recording: a search of Teams' window ran out of time; what it missed is searched again later.";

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
/// the window and caches its elements (the one whole-window search, capped near a second); the
/// rest re-read cached elements and answer `None` when theirs is missing, dead or unreadable.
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
    /// What the platform did without, or a less certain way, since asked: the reader logs each
    /// line once a call.
    fn notes(&mut self) -> Vec<&'static str> {
        Vec::new()
    }
    /// The reader's stop flag: a long call (a search) ends early once it is set.
    fn stop_with(&mut self, _stop: Arc<AtomicBool>) {}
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

/// The reader's time in Teams. Every interval stretches by one factor (at most [`FACTOR_MAX`])
/// so the reads' cost fits [`BUDGET_SHARE`] of the last [`BUDGET_WINDOW_S`]. A periodic round
/// counts at its cost at the base intervals (its time × the factor its gap was set with): 30 ms
/// rounds every 500 ms (6%) end up 1.5 s apart. A one-off read (a search, people) counts at its
/// real cost and waits until it alone fits ([`Budget::after`]).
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
    /// A periodic round of reads took `took`, ending at `now`.
    pub fn spent(&mut self, took: Duration, now: Instant) {
        self.add(took.as_secs_f64() * self.factor, now);
    }

    /// A one-off read took `took`, ending at `now`.
    pub fn spent_once(&mut self, took: Duration, now: Instant) {
        self.add(took.as_secs_f64(), now);
    }

    fn add(&mut self, cost: f64, now: Instant) {
        let window = Duration::from_secs(BUDGET_WINDOW_S);
        self.rounds.push_back((now, cost));
        while self
            .rounds
            .front()
            .is_some_and(|(at, _)| now.duration_since(*at) > window)
        {
            self.rounds.pop_front();
        }
        let demand = self.rounds.iter().map(|(_, s)| s).sum::<f64>() / BUDGET_WINDOW_S as f64;
        self.factor = (demand / BUDGET_SHARE).clamp(1.0, FACTOR_MAX);
    }

    /// `base`, stretched to fit the budget.
    pub fn stretch(&self, base: Duration) -> Duration {
        base.mul_f64(self.factor)
    }

    /// The wait before a one-off read that took `took` runs again: `base` stretched, and long
    /// enough for it alone to fit.
    pub fn after(&self, base: Duration, took: Duration) -> Duration {
        self.stretch(base).max(took.div_f64(BUDGET_SHARE))
    }
}

/// Teams shows the microphone muted: each answer holds for [`MUTE_FAIL_OPEN_S`], so the mic is
/// let through by time alone when the reader is slow, blocked or stopped.
#[derive(Debug, Default)]
pub struct Muted(Mutex<Option<Instant>>);

impl Muted {
    /// Whether the mic counts as muted at `now`.
    pub fn at(&self, now: Instant) -> bool {
        lock(&self.0).is_some_and(|until| now < until)
    }

    fn set(&self, until: Option<Instant>) {
        *lock(&self.0) = until;
    }
}

/// A window's search, as the platform's `locate` runs it ([`Turns::find`]).
enum Look<T> {
    /// The call window: what was found in it.
    Found(T),
    /// Searched through: not the call window.
    NotHere,
    /// Out of time: the search goes on from there next time.
    Paused,
}

/// The order `locate` searches Teams' windows in, within one time limit: one window later each
/// time, so a window that takes all the time can't starve the rest, and a window's search cut
/// short goes on where it stopped. `W` is a window, `S` its search.
struct Turns<W, S> {
    next: usize,
    paused: Vec<(W, S)>,
}

impl<W, S> Default for Turns<W, S> {
    fn default() -> Self {
        Turns {
            next: 0,
            paused: Vec::new(),
        }
    }
}

impl<W: Clone, S> Turns<W, S> {
    /// `look`s through `windows` until one is the call window; each gets its paused search, or
    /// a new one from `start`. `same` tells whether two handles are one window.
    fn find<T>(
        &mut self,
        windows: &[W],
        same: impl Fn(&W, &W) -> bool,
        start: impl Fn(&W) -> S,
        mut look: impl FnMut(&W, &mut S) -> Look<T>,
    ) -> Option<T> {
        let first = self.next % windows.len().max(1);
        self.next = self.next.wrapping_add(1);
        // Searches of windows that went are dropped with this.
        let mut paused = std::mem::take(&mut self.paused);
        for window in windows[first..].iter().chain(&windows[..first]) {
            let mut search = match paused.iter().position(|(w, _)| same(w, window)) {
                Some(i) => paused.swap_remove(i).1,
                None => start(window),
            };
            match look(window, &mut search) {
                Look::Found(t) => {
                    self.paused.clear();
                    return Some(t);
                }
                Look::NotHere => {}
                Look::Paused => self.paused.push((window.clone(), search)),
            }
        }
        None
    }
}

/// What the reader saw of the call, for matching it to a meeting.
#[derive(Debug, Clone, Default)]
pub struct CallFacts {
    /// The call window's title.
    pub title: Option<String>,
    /// Teams' call timer (seconds) and when it was read; only once seen ticking.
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
    /// Out: Teams shows the microphone muted ([`Muted::at`]).
    pub muted: Arc<Muted>,
    /// Out: the reader holds off for Teams' share tray or picker.
    pub sharing: Arc<AtomicBool>,
    /// Out: the reader holds off (for a share, or a call window gone).
    pub held: Arc<AtomicBool>,
    /// In: stops the reader (within about a second).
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
#[derive(Default)]
struct Did {
    mute: bool,
    tiles: bool,
    people: bool,
    /// The time spent in one-off reads (a search, people and the timer).
    once: Duration,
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
    locate_took: Duration,
    people_took: Duration,
    hold_until: Option<Instant>,
    /// Share hold-offs in a row (the tray seen again as each ended).
    shares: u8,
    /// Which elements answered since the last `locate` (their `None` then is a miss), and their
    /// misses in a row.
    answered: [bool; 3],
    misses: [u8; 3],
    next_mute: Instant,
    next_tiles: Instant,
    next_people: Instant,
    next_timer: Option<Instant>,
    /// The last timer reading, to see it tick.
    timer_seen: Option<(u32, Instant)>,
    /// Until when the last muted answer holds (as published in `wiring.muted`).
    mute_until: Option<Instant>,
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
    /// Follow Teams' mute (`follow_mute`).
    follow_mute: bool,
    /// Read the tiles and the people (`read_names`).
    read_names: bool,
}

impl ReaderLoop {
    /// The reader of the part in `folder` that started at `started`.
    pub fn new(
        mut ui: Box<dyn TeamsUi>,
        folder: PathBuf,
        started: Instant,
        wiring: Wiring,
    ) -> ReaderLoop {
        ui.stop_with(wiring.stop.clone());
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
            locate_took: Duration::ZERO,
            people_took: Duration::ZERO,
            hold_until: None,
            shares: 0,
            answered: [false; 3],
            misses: [0; 3],
            next_mute: started,
            next_tiles: started,
            next_people: started,
            next_timer: None,
            timer_seen: None,
            mute_until: None,
            mute_from: None,
            voice_from: None,
            spans: Vec::new(),
            probe_at: None,
            ring: None,
            samples: VecDeque::new(),
            since_try: 0,
            people: Vec::new(),
            follow_mute: true,
            read_names: true,
        }
    }

    /// Which reads run: Teams' mute (`follow_mute`), the speaking tiles and the people
    /// (`read_names`). The window, the share hold-off, the title and the timer are read either way.
    pub fn reading(mut self, follow_mute: bool, read_names: bool) -> ReaderLoop {
        (self.follow_mute, self.read_names) = (follow_mute, read_names);
        self
    }

    /// Runs the reader on its own low-priority thread until `wiring.stop` is set.
    pub fn start(mut self) -> std::io::Result<JoinHandle<()>> {
        std::thread::Builder::new()
            .name("teams-ui".into())
            .spawn(move || {
                super::capture::priority::lower_current_thread();
                while !self.stopping() {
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

    fn stopping(&self) -> bool {
        self.wiring.stop.load(SeqCst)
    }

    /// One tick at `now`: the voice flag, then the reads that are due (none while held off).
    fn step(&mut self, now: Instant) {
        let t = self.secs(now);
        self.follow_voice(now, t);
        let held = self.hold_until.is_some_and(|until| now < until);
        if !held && self.hold_until.take().is_some() {
            self.wiring.sharing.store(false, SeqCst);
            self.wiring.held.store(false, SeqCst);
        }
        if !held {
            let begun = (self.clock)();
            let did = self.round(now, t);
            let end = (self.clock)();
            if did.mute || did.tiles {
                let periodic = end
                    .saturating_duration_since(begun)
                    .saturating_sub(did.once);
                self.budget.spent(periodic, end);
            }
            if !did.once.is_zero() {
                self.budget.spent_once(did.once, end);
            }
            if did.mute {
                let every = self.budget.stretch(Duration::from_millis(MUTE_EVERY_MS));
                self.next_mute = now + every.min(MUTE_EVERY_MAX);
            }
            if did.tiles {
                self.next_tiles = now
                    + self
                        .budget
                        .stretch(Duration::from_millis(SPEAKING_EVERY_MS));
            }
            if did.people {
                let base = Duration::from_secs(PEOPLE_EVERY_S);
                self.next_people = now + self.budget.after(base, self.people_took);
            }
        }
        for line in self.ui.notes() {
            self.note(line, line);
        }
        self.settle_mute(now, t);
    }

    /// The reads due at `now`, checking `stop` between calls.
    fn round(&mut self, now: Instant, t: f64) -> Did {
        let mut did = Did::default();
        if !self.located || self.relocate {
            let wait = self
                .budget
                .after(Duration::from_secs(FULL_READ_MIN_S), self.locate_took);
            if self
                .last_locate
                .is_none_or(|at| now.duration_since(at) >= wait)
            {
                self.last_locate = Some(now);
                self.relocate = false;
                let begun = (self.clock)();
                let window = self.ui.locate();
                self.locate_took = (self.clock)().saturating_duration_since(begun);
                did.once = self.locate_took;
                let Some(window) = window else {
                    self.located = false;
                    self.note(
                        "window",
                        "Recording: Teams' call window wasn't found (no Accessibility permission, or Teams changed); recording without its mute, speakers and people.",
                    );
                    if self.had_window {
                        self.hold_off(now, false);
                    }
                    return did;
                };
                self.located = true;
                self.had_window = true;
                (self.answered, self.misses) = ([false; 3], [0; 3]);
                (self.next_mute, self.next_tiles, self.next_people) = (now, now, now);
                lock(&self.wiring.call).title = window.title;
            } else if !self.located {
                return did;
            }
        }
        if now >= self.next_mute && !self.stopping() {
            did.mute = true;
            if !self.ui.sharing() {
                self.shares = 0;
            } else if self.shares < SHARE_HOLDS_MAX {
                self.shares += 1;
                self.hold_off(now, true);
                return did;
            } else {
                self.note(
                    "share",
                    "Recording: Teams' share tray seemed up for minutes; its window is read again.",
                );
            }
            if self.follow_mute {
                match self.ui.muted() {
                    Some(muted) => {
                        self.seen(MUTE);
                        let at = (self.clock)();
                        self.mute_until = muted.then(|| at + Duration::from_secs(MUTE_FAIL_OPEN_S));
                        self.wiring.muted.set(self.mute_until);
                    }
                    None => self.lost(MUTE),
                }
            }
        }
        let probe = self.voice_from.is_none() && self.probe_at.is_some_and(|at| now >= at);
        let voiced = self.voice_from.is_some() && now >= self.next_tiles;
        if self.read_names && self.located && (probe || voiced) && !self.stopping() {
            did.tiles = true;
            self.probe_at = None;
            match self.ui.speaking() {
                Some(tiles) => {
                    self.seen(TILES);
                    self.lit(t, tiles);
                }
                None => self.lost(TILES),
            }
        }
        let people = now >= self.next_people;
        let timer = self.next_timer.is_some_and(|at| now >= at);
        if self.located && (people || timer) && !self.stopping() {
            let begun = (self.clock)();
            if people {
                did.people = true;
                if self.read_names {
                    match self.ui.people() {
                        Some(names) => {
                            self.seen(PEOPLE);
                            self.joined(names);
                        }
                        None => self.lost(PEOPLE),
                    }
                }
            }
            self.read_timer();
            let took = (self.clock)().saturating_duration_since(begun);
            if people {
                self.people_took = took;
            }
            did.once += took;
        }
        did
    }

    fn seen(&mut self, which: usize) {
        self.answered[which] = true;
        self.misses[which] = 0;
    }

    /// An element read `None`: never found since the last search (said once), or missed. Missed
    /// [`MISSES_DEAD`] times in a row it died: search again (a dead mute button means the window
    /// went, so nothing is read until then).
    fn lost(&mut self, which: usize) {
        if !self.answered[which] {
            let (key, line) = MISSING[which];
            return self.note(key, line);
        }
        self.misses[which] += 1;
        if self.misses[which] < MISSES_DEAD {
            return;
        }
        (self.answered[which], self.misses[which]) = (false, 0);
        if which == MUTE {
            self.located = false;
        } else {
            self.relocate = true;
        }
    }

    /// The call timer, trusted once it ticks: a second read [`TIMER_CHECK`] after the first must
    /// have moved with the clock (a chat's "14:05" doesn't).
    fn read_timer(&mut self) {
        let Some(s) = self.ui.timer_s() else {
            return;
        };
        let at = (self.clock)();
        let ticking = self.timer_seen.is_some_and(|(before, then)| {
            let expected = f64::from(before) + at.duration_since(then).as_secs_f64();
            s > before && (f64::from(s) - expected).abs() <= 2.0
        });
        if ticking {
            lock(&self.wiring.call).timer = Some((s, at));
        }
        self.next_timer = (self.timer_seen.is_none() && !ticking).then(|| at + TIMER_CHECK);
        self.timer_seen = Some((s, at));
    }

    /// Every read pauses for [`HOLD_OFF_S`]; `sharing` when Teams' share tray or picker is why.
    fn hold_off(&mut self, now: Instant, sharing: bool) {
        self.hold_until = Some(now + Duration::from_secs(HOLD_OFF_S));
        self.wiring.held.store(true, SeqCst);
        if sharing {
            self.wiring.sharing.store(true, SeqCst);
        }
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

    /// `mute.jsonl`: a span opens with a muted answer and closes with an unmuted one, or when the
    /// last muted answer ran out.
    fn settle_mute(&mut self, now: Instant, t: f64) {
        if self.mute_until.is_some_and(|until| now < until) {
            if self.mute_from.is_none() {
                self.mute_from = Some(t);
            }
        } else {
            self.close_mute(now, t);
        }
    }

    fn close_mute(&mut self, now: Instant, t: f64) {
        let Some(from) = self.mute_from.take() else {
            return;
        };
        let to = match self.mute_until {
            Some(until) if until < now => self.secs(until),
            _ => t,
        };
        self.append("mute.jsonl", &[json!({ "from": from, "to": to })]);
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
        self.close_mute(now, t);
        self.mute_until = None;
        self.wiring.muted.set(None);
        self.wiring.sharing.store(false, SeqCst);
        self.wiring.held.store(false, SeqCst);
        // The window's title and the call timer, kept for later naming.
        let facts = lock(&self.wiring.call).clone();
        if facts.title.is_some() || facts.timer.is_some() {
            let line = json!({ "title": facts.title, "timerS": facts.timer_s(now) });
            let path = self.folder.join("call.json");
            if let Err(e) = std::fs::write(&path, format!("{line}\n")) {
                self.note(
                    "files",
                    &format!(
                        "Recording: the Teams reader couldn't write {}: {e}",
                        path.display()
                    ),
                );
            }
        }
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
        run_wired(ui, clock, Wiring::default())
    }

    fn run_wired(ui: FakeUi, clock: &FakeClock, wiring: Wiring) -> Run {
        let dir = tempfile::tempdir().unwrap();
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
            self.wiring.muted.at(self.clock.now())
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
        assert!(r.wiring.held.load(SeqCst));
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
        r.until(31.0, quiet);
        assert!(
            r.wiring.held.load(SeqCst),
            "the call window went: every read holds off"
        );
        assert!(!r.sharing(), "but that's no share");
        r.until(300.0, quiet);
        assert!(!r.muted());
        assert_eq!(
            r.logs.lock().unwrap().len(),
            1,
            "{:?}",
            r.logs.lock().unwrap()
        );
        assert!(times(&r.calls, "locate").len() <= 12);
        // Two misses in a row: the mute button died with the window.
        assert!(times(&r.calls, "muted").iter().all(|t| *t < 10.7));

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

    /// Whether the capture sees the mic muted at `now`.
    fn mute_on(wiring: &Wiring, now: Instant) -> bool {
        wiring.muted.at(now)
    }

    #[test]
    fn a_blocked_search_lets_the_mic_through_after_5s() {
        // Muted in Teams throughout. The tiles die at 20 s; the search for them (at 30 s) blocks
        // for 20 s, while the capture keeps checking the mute every second.
        let clock = FakeClock::new();
        let wiring = Wiring::default();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (w, c, s) = (wiring.clone(), clock.clone(), seen.clone());
        let mut ui = FakeUi::new(&clock);
        ui.muted = Box::new(|_| Some(true));
        ui.speaking = Box::new(|t| (t < 20.0).then(Vec::new));
        ui.locate = Box::new(move |t| {
            for _ in 0..(if t > 1.0 { 20 } else { 0 }) {
                c.advance(Duration::from_secs(1));
                s.lock().unwrap().push((c.secs(), mute_on(&w, c.now())));
            }
            Some(CallWindow { title: None })
        });
        let mut r = run_wired(ui, &clock, wiring);
        r.until(60.0, |_| true);
        let muted = times(&r.calls, "muted");
        let seen = seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 20, "one blocked search");
        let last = muted
            .iter()
            .rev()
            .find(|t| **t < seen[0].0)
            .copied()
            .unwrap();
        for (t, on) in &seen {
            assert_eq!(
                *on,
                *t < last + 5.0,
                "at {t} (last mute read {last}): {seen:?}"
            );
        }
        assert!(
            mute_on(&r.wiring, r.clock.now()),
            "read again after the search"
        );
    }

    #[test]
    fn stop_ends_a_blocked_search_within_a_second() {
        // A search that would take 20 s, on the reader's own thread; the platform ends it early
        // once the stop flag the reader gave it is set.
        #[derive(Default)]
        struct Slow(Option<Arc<AtomicBool>>);
        impl TeamsUi for Slow {
            fn stop_with(&mut self, stop: Arc<AtomicBool>) {
                self.0 = Some(stop);
            }
            fn locate(&mut self) -> Option<CallWindow> {
                let begun = Instant::now();
                let stopped = || self.0.as_ref().is_some_and(|s| s.load(SeqCst));
                while begun.elapsed() < Duration::from_secs(20) && !stopped() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Some(CallWindow { title: None })
            }
            fn muted(&mut self) -> Option<bool> {
                panic!("read after stop")
            }
            fn speaking(&mut self) -> Option<Vec<Tile>> {
                None
            }
            fn people(&mut self) -> Option<Vec<String>> {
                panic!("read after stop")
            }
            fn timer_s(&mut self) -> Option<u32> {
                None
            }
            fn sharing(&mut self) -> bool {
                panic!("read after stop")
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let wiring = Wiring::default();
        let mut reader = ReaderLoop::new(
            Box::<Slow>::default(),
            dir.path().to_path_buf(),
            Instant::now(),
            wiring.clone(),
        );
        reader.log = Box::new(|_| {});
        let handle = reader.start().unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let asked = Instant::now();
        wiring.stop.store(true, SeqCst);
        handle.join().expect("no read after stop");
        assert!(
            asked.elapsed() < Duration::from_secs(1),
            "{:?}",
            asked.elapsed()
        );
    }

    #[test]
    fn slow_searches_for_a_missing_window_keep_mute_reads_close() {
        // Each search takes 2 s; the call window is missing for 12 min, then back.
        let clock = FakeClock::new();
        let mut ui = FakeUi::new(&clock);
        ui.cost = Box::new(|name| Duration::from_millis(if name == "locate" { 2_000 } else { 1 }));
        ui.locate = Box::new(|t| (t >= 720.0).then_some(CallWindow { title: None }));
        ui.muted = Box::new(|_| Some(true));
        let mut r = run(ui, &clock);
        r.until(960.0, quiet);
        let searches = times(&r.calls, "locate");
        assert!(searches.len() as f64 * 2.0 <= 0.025 * 960.0, "{searches:?}");
        let back = *searches.last().unwrap();
        assert!((720.0..830.0).contains(&back), "{searches:?}");
        let reads: Vec<f64> = times(&r.calls, "muted")
            .into_iter()
            .filter(|t| *t > back)
            .collect();
        assert!(reads.len() > 20, "{reads:?}");
        assert!(
            reads
                .windows(2)
                .all(|w| w[1] - w[0] < MUTE_FAIL_OPEN_S as f64 - 1.0),
            "{reads:?}"
        );
        assert!(mute_on(&r.wiring, r.clock.now()));
    }

    #[test]
    fn a_mute_label_that_never_reads_is_said_once_and_fails_open() {
        // The window is found, but the mute button's label isn't one the reader knows (Teams in
        // another language): every mute read answers nothing.
        let clock = FakeClock::new();
        let mut ui = FakeUi::new(&clock);
        ui.muted = Box::new(|_| None);
        let mut r = run(ui, &clock);
        r.until(120.0, quiet);
        assert!(!mute_on(&r.wiring, r.clock.now()));
        let logs = r.logs.lock().unwrap().clone();
        assert_eq!(logs.len(), 1, "{logs:?}");
        assert!(logs[0].contains("mute button"), "{logs:?}");
        assert_eq!(
            times(&r.calls, "locate").len(),
            1,
            "never found is not dead"
        );
        assert!(r.lines("mute.jsonl").is_empty());
    }

    #[test]
    fn every_window_gets_its_turn_and_a_cut_search_goes_on() {
        // A window: how many elements its search reads (1 ms each), and which is the mute button.
        // Each `locate` has a second; returns which `locate` found the mute button.
        fn found_by(windows: &[(usize, Option<usize>)], tries: usize) -> Option<usize> {
            let mut turns = Turns::<usize, usize>::default();
            let ids: Vec<usize> = (0..windows.len()).collect();
            (1..=tries).find(|_| {
                let mut left = 1_000;
                let found = turns.find(
                    &ids,
                    |a, b| a == b,
                    |_| 0,
                    |&w, read| {
                        let (size, mute) = windows[w];
                        while *read < size {
                            if left == 0 {
                                return Look::Paused;
                            }
                            left -= 1;
                            if Some(*read) == mute {
                                return Look::Found(w);
                            }
                            *read += 1;
                        }
                        Look::NotHere
                    },
                );
                found.is_some()
            })
        }
        // Teams' main window takes 5 s to search; the call window comes second.
        assert_eq!(found_by(&[(5_000, None), (400, Some(300))], 5), Some(2));
        assert_eq!(
            found_by(&[(400, None), (5_000, None), (400, Some(300))], 5),
            Some(3)
        );
        // The mute button 2.5 s into the call window's search.
        assert_eq!(found_by(&[(4_000, Some(2_500))], 5), Some(3));
    }

    #[test]
    fn a_share_tray_that_never_closes_holds_off_four_times_at_most() {
        // A flyout keeps the focus and says it's a dialog from 10 s on.
        let clock = FakeClock::new();
        let mut ui = FakeUi::new(&clock);
        ui.sharing = Box::new(|t| t >= 10.0);
        ui.muted = Box::new(|_| Some(true));
        let mut r = run(ui, &clock);
        r.until(200.0, quiet);
        let held = r.calls_between(10.1, 129.9);
        assert!(held.iter().all(|(n, _)| *n == "sharing"), "{held:?}");
        assert_eq!(held.len(), 3, "{held:?}");
        assert!(times(&r.calls, "muted").iter().any(|t| *t > 130.0));
        assert!(r.muted());
        assert!(!r.sharing() && !r.wiring.held.load(SeqCst));
        assert_eq!(
            r.logs.lock().unwrap().len(),
            1,
            "{:?}",
            r.logs.lock().unwrap()
        );
    }

    #[test]
    fn a_timer_that_does_not_tick_is_not_trusted() {
        // The first text reading like a timer is a chat's "14:05": it never moves.
        let clock = FakeClock::new();
        let mut ui = FakeUi::new(&clock);
        ui.timer_s = Box::new(|_| Some(14 * 60 + 5));
        let mut r = run(ui, &clock);
        r.until(150.0, quiet);
        assert!(r.wiring.call.lock().unwrap().timer.is_none());
        assert!(times(&r.calls, "timer_s").len() <= 5);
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
