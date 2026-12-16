//! Meeting recording's core (spec §2, §3): Teams call detection, arms, matching a call to a calendar
//! meeting, ad-hoc meetings, and the recorder's state for the snapshot and plugins. Nothing here
//! runs unless a plugin turned the `recording` feature on (`RecorderSink::active`); a recording
//! going when it turns off closes within a second ([`StopReason::FeatureOff`]), and its final
//! pass waits until the feature is on again.
//!
//! The watcher (`watch`) asks the detector once a second, with no lock held, and tells the
//! [`Recorder`] when a call starts or ends. Recording starts only from the person's choice, and
//! a Teams call's always by taking an arm ([`Arms`]): one written before the call (Record, Join &
//! record), or written and taken at once (Record during the call, the calendar's "Always"
//! setting); otherwise the call is only offered ([`RecorderEvent::Offer`]). Other calls are never
//! recorded by themselves: their "Always" is Ask (spec §3). Stop ends the part
//! being recorded, and nothing starts again by itself until that call ends; Record again makes a
//! new part of the same meeting. One recording at a time.
//!
//! Record now for any call ([`Recorder::record_any`], spec addendum 2026-12-13) starts a part at
//! once ([`ArmBy::Any`]) with no Teams call to follow: from [`Capture::open_any`], with no window
//! reader, into the calendar meeting on now or a new ad-hoc one. A Teams call starting or ending
//! meanwhile leaves it be. It ends by itself [`MIC_LET_GO_S`] after the last other app lets go
//! of the microphone ([`Recorder::any_tick`], [`MicApps`]), if one held it during the part.
//! Pressed with no other app on the microphone, it records a meeting in the room: the mic all the
//! time, until Stop (2026-12-15). With a Teams call on, Record now records that call, as Record
//! does.
//!
//! Lock order: the recorder's turn, then whatever its sink takes (`Core`'s meeting lock and
//! repository, the popup's turn). `Core` reads the state ([`Recorder::state`]) without the turn
//! and never calls the recorder while holding its own locks.
//!
//! Threads: no recorder or popup work on the main thread, and no window work under the
//! recorder's turn. A window build or a monitor read waits for the main thread (on Windows a
//! build in an event handler deadlocks), and the main thread may be waiting for the turn. So the
//! tray runs its actions and Quit on a thread of their own (`workspace::tray_menu_event`), and
//! the popup has one worker that alone opens and closes its window (`meeting_alert::Popup`):
//! the sink's `emit` changes the popup's list and returns. Only Connect's exit
//! (`RunEvent::Exit`) closes a part on the main thread, which then waits for the turn alone.
pub mod arms;
pub mod capture;
pub mod detect;
pub mod finish;
pub mod live;
pub mod matching;
#[cfg(test)]
mod perf_tests;
#[cfg_attr(test, allow(dead_code))] // Tests use setup's fake system.
pub mod permissions;
pub mod settings;
pub mod setup;
pub mod speech;
pub mod teams_ui;
mod transcribe;
pub mod tray;
pub mod voices;
pub mod watch;

/// Where a recorder gets the Teams window reader (a test gives a fake one). Without a platform
/// reader, or in tests, there is none.
pub type UiMaker = Box<dyn Fn() -> Option<Box<dyn teams_ui::TeamsUi>> + Send + Sync>;

/// The apps other than Connect holding the microphone now, one entry each: `Some(name)` when the
/// spec's table names the app ("Zoom"), `None` for any other (a browser). Asked with no lock held.
pub type MicApps = Box<dyn Fn() -> Vec<Option<String>> + Send + Sync>;

/// An any-call part ends this long (seconds) after the last app holding the mic let it go.
pub const MIC_LET_GO_S: i64 = 60;

/// The label of a Teams call's ad-hoc meeting title: "Teams call · 14:05".
pub const TEAMS_CALL: &str = "Teams call";

pub use arms::{Arm, ArmBy, Arms};
pub use matching::{meeting_for_call, Match};
pub use settings::RecordingSettings;

use crate::workspace::models::{Record, Result, WorkspaceError};
use serde::Serialize;
use settings::{Live, When};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::Instant;

/// A Teams call. Times are Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CallInfo {
    /// `YYYY-MM-DD_HHMMSS` (local time) of its start: the call's key, as in Echo.
    pub stamp: String,
    pub started: i64,
    /// The matched meeting's title, or the call window's.
    pub title: Option<String>,
    /// The people the call window shows.
    pub people: Vec<String>,
    /// The calendar meeting it is (its event id).
    pub meeting_id: Option<String>,
}

/// What Teams' call window shows, read once ([`Recorder::read_call`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CallSeen {
    /// The call's name from the window's title ([`matching::call_title`]); `None` when the window
    /// shows one of Teams' own pages.
    pub title: Option<String>,
    /// The names on the call's tiles (with "Read names" on).
    pub people: Vec<String>,
    /// Teams' call timer when asked for: seconds since the call began.
    pub timer_s: Option<u32>,
}

/// Where Record from the window or the tray records ([`Recorder::record_pick`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordInto {
    /// Where Connect can tell; it asks ([`Choose`]) when it can't.
    Pick,
    /// The calendar meeting the person picked.
    Meeting(String),
    /// A new call of its own, the person said.
    NewCall,
}

/// Record couldn't tell what is being recorded: nothing started, and the person picks one of
/// `meetings` or a new call named `call`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choose {
    /// The new call's name: "Teams call" for a Teams call, else Record now's "Zoom call" or "Call".
    pub call: String,
    /// The calendar meetings on now.
    pub meetings: Vec<matching::MeetingOnNow>,
}

/// A recorded Teams call whose window shows another call that began at least this long
/// (seconds) after the part started is the next call ([`Recorder::call_tick`]); a call that rang
/// first starts its timer when answered.
pub const SWITCH_AFTER_S: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PauseWhy {
    Sharing,
    Busy,
}

/// The live transcript of the part being recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "mode", content = "why", rename_all = "camelCase")]
pub enum LiveState {
    Live,
    Paused(PauseWhy),
    After,
}

/// What the recorder is doing, as the snapshot carries it (`recorder`). While the feature is off
/// it is `{"state": "idle"}`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum RecorderState {
    /// `call`: a Teams call on now that isn't recorded.
    Idle {
        #[serde(skip_serializing_if = "Option::is_none")]
        call: Option<CallInfo>,
    },
    Armed(Arm),
    /// `by`: which kind of part records; `any` (Record now) follows no Teams call, so the
    /// window speaks of the call, not of Teams.
    Recording {
        stamp: String,
        meeting_id: String,
        since: i64,
        live: LiveState,
        by: ArmBy,
    },
    /// A part's final pass: `progress` is decoded seconds over all seconds (0..=1). `call`: a
    /// Teams call on now, as in `Idle` (Record then records it).
    Transcribing {
        stamp: String,
        meeting_id: String,
        progress: f32,
        #[serde(skip_serializing_if = "Option::is_none")]
        call: Option<CallInfo>,
    },
}

impl Default for RecorderState {
    fn default() -> Self {
        RecorderState::Idle { call: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    User,
    CallEnded,
    ComputerSlept,
    Quit,
    /// Capture couldn't start.
    Failed,
    /// The `recording` feature turned off (its plugin was turned off or removed).
    FeatureOff,
}

impl StopReason {
    /// As plugins hear it (`recording_stopped`'s `reason`).
    pub fn as_str(self) -> &'static str {
        match self {
            StopReason::User => "user",
            StopReason::CallEnded => "call_ended",
            StopReason::ComputerSlept => "computer_slept",
            StopReason::Quit => "quit",
            StopReason::Failed => "failed",
            StopReason::FeatureOff => "feature_off",
        }
    }
}

/// What the recorder tells its sink.
#[derive(Debug, Clone, PartialEq)]
pub enum RecorderEvent {
    /// A call nobody chose to record: the popup offers it.
    Offer(CallInfo),
    Started {
        stamp: String,
        meeting_id: String,
    },
    /// A part stopped at `at` (Unix seconds); it started at `since`.
    Stopped {
        stamp: String,
        meeting_id: String,
        reason: StopReason,
        since: i64,
        at: i64,
    },
    /// Part `stamp`'s final pass ended; `error` (code, message) when it failed.
    Transcribed {
        stamp: String,
        meeting_id: String,
        ok: bool,
        error: Option<(String, String)>,
    },
    /// A track of part `stamp` (`mic`, `remote`, or `both`) wasn't captured, for `reason`.
    Problem {
        stamp: String,
        meeting_id: String,
        track: String,
        reason: String,
    },
    /// The state changed by itself (a pass's progress, the live transcript paused): the window
    /// reads it again.
    Changed,
    /// New lines of part `stamp`'s live transcript (text only): the window shows them at once.
    Live {
        stamp: String,
        meeting_id: String,
        lines: Vec<live::Say>,
    },
    /// A Teams call started (plugins' `call_started`).
    CallStarted(CallInfo),
    /// It ended (`call_ended`); `recording`: a part of it was being recorded when it ended.
    CallEnded {
        stamp: String,
        recording: bool,
    },
}

/// Where the recorder reads the calendar and settings and tells what happened (`Core`).
pub trait RecorderSink: Send + Sync {
    /// The Teams meetings on the selected calendars a call at `now` may be: those starting in
    /// [`matching::window`].
    fn events_now(&self, now: i64) -> Vec<Record>;
    /// Every meeting (Teams or not) with someone other than the person in it, on the selected
    /// calendars, Record now at `now` may join: those starting in [`matching::window`].
    fn calendar_now(&self, now: i64) -> Vec<Record>;
    /// The start and end (Unix seconds) of calendar meeting `id`, whenever it is.
    fn meeting_times(&self, id: &str) -> Option<(i64, i64)>;
    fn settings(&self) -> RecordingSettings;
    /// Whether the `recording` feature is on. Asked once a second: kept cheap.
    fn active(&self) -> bool;
    fn emit(&self, e: RecorderEvent);
    /// The ad-hoc meeting of call `stamp` (`call:<stamp>`), made once. With no `title` it is
    /// titled "`label` · 14:05": [`TEAMS_CALL`], "Zoom call" or "Call". `by` [`ArmBy::Any`]:
    /// Record now's call, which isn't a Teams call.
    fn ensure_adhoc(
        &self,
        stamp: &str,
        title: Option<&str>,
        people: &[String],
        start: i64,
        label: &str,
        by: ArmBy,
    ) -> String;
    /// Meeting `meeting_id`'s folder, made now when it has none: a part's transcript goes in
    /// its `recording/<stamp>/`.
    fn meeting_dir(&self, meeting_id: &str) -> Result<PathBuf>;
    /// The person's name as Connect knows it (the mic track's speaker); empty when unknown.
    fn my_name(&self) -> String;
    /// Saves whether this computer keeps up with the live transcript, and with the mic's too
    /// (Settings' `liveCapable` and `liveMic`).
    fn set_live_capable(&self, capable: bool, mic: bool);
}

/// `YYYY-MM-DD_HHMMSS` of `at` (Unix seconds) in local time.
pub fn stamp(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .unwrap_or_default()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d_%H%M%S")
        .to_string()
}

/// The label of an any call's ad-hoc meeting title, from the apps holding the mic ([`MicApps`]):
/// "Zoom call" after the one the table names; "Call" when there is none, several, or one it
/// doesn't name (a browser).
fn call_label(apps: &[Option<String>]) -> String {
    match apps {
        [Some(name)] => format!("{name} call"),
        _ => "Call".into(),
    }
}

/// Where parts are captured: `<root>/recordings/<stamp>/`, from the sources `open` gives (the
/// app's: the microphone Teams uses and Teams' audio), or `open_any` for Record now's any call
/// (the microphone and what the computer plays, Connect left out). `open_any`'s `room`: no other
/// app held the microphone when Record now was pressed, so the mic is recorded all the time.
pub struct Capture {
    pub root: PathBuf,
    pub open: Box<dyn Fn() -> capture::Result<capture::Sources> + Send + Sync>,
    pub open_any: Box<dyn Fn(bool) -> capture::Result<capture::Sources> + Send + Sync>,
}

/// Unix milliseconds now.
pub type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

/// The part being recorded.
#[derive(Debug, Clone)]
struct Part {
    stamp: String,
    meeting_id: String,
    since: i64,
    live: LiveState,
    /// The arm that started it; [`ArmBy::Any`] for Record now's any call.
    by: ArmBy,
    /// An any-call part: another app held the microphone during it.
    held: bool,
    /// An any-call part started with no other app on the microphone: a meeting in the room. Its
    /// mic records all the time and it ends only when stopped.
    room: bool,
    /// An any-call part: when the last app holding the microphone let it go (Unix seconds).
    released: Option<i64>,
}

impl Part {
    /// An any-call part sees at `at` (Unix seconds) whether another app holds the microphone.
    /// Answers when it was let go, once the part ends: [`MIC_LET_GO_S`] after that, and only if
    /// one held it during the part. A room's part never ends so.
    fn mic_seen(&mut self, held: bool, at: i64) -> Option<i64> {
        if self.room {
            return None;
        }
        if held {
            self.held = true;
            self.released = None;
            return None;
        }
        if !self.held {
            return None;
        }
        let released = *self.released.get_or_insert(at);
        (at - released >= MIC_LET_GO_S).then_some(released)
    }
}

/// The Teams window reader of the part being recorded.
struct Reading {
    wiring: teams_ui::Wiring,
    handle: JoinHandle<()>,
}

#[derive(Debug, Default)]
struct Inner {
    /// The Teams call on now.
    call: Option<CallInfo>,
    /// The meeting this call records into: its own, or the one an earlier part made.
    meeting: Option<String>,
    /// The meeting the last any-call part recorded into: Record now joins it again while it is on.
    any_meeting: Option<String>,
    part: Option<Part>,
    /// When the last part started: the next starts a second later at least, so its stamp differs.
    last_start: Option<i64>,
    /// Don't record: the meeting whose next call the "Always" setting leaves ([`Recorder::skip`]).
    skip: Option<String>,
    /// The call's name as its window showed it ([`CallSeen::title`]), when it was read.
    window: Option<String>,
    /// Whether the call's meeting (or that it has none) is known: its window named the call, Join
    /// & record armed it, or the person picked. Record asks no more then.
    known: bool,
}

pub struct Recorder {
    /// Itself, for the speech thread it starts.
    me: Weak<Recorder>,
    sink: Arc<dyn RecorderSink>,
    arms: Arms,
    clock: Clock,
    /// One step at a time: the watcher's and the person's.
    turn: Mutex<()>,
    inner: Mutex<Inner>,
    quitting: AtomicBool,
    /// Set once by the app; without it parts are listed but nothing is captured.
    capture: OnceLock<Capture>,
    /// Set once by the app; without it no app holds the microphone.
    mic_apps: OnceLock<MicApps>,
    /// The part being captured.
    session: Mutex<Option<capture::Session>>,
    /// "Mute recording of my mic" (the top bar).
    manual_mute: AtomicBool,
    /// What the session's mic follows: `manual_mute` or the window reader's mute ([`Recorder::sync_mute`]).
    mic_mute: Arc<AtomicBool>,
    /// A part is closing: the mic's mute stays as it was until its files are closed.
    closing: AtomicBool,
    /// Makes the Teams window reader of a part.
    ui: Mutex<UiMaker>,
    /// The part's window reader, while it runs (stopped before the session's files are closed).
    reader: Mutex<Option<Reading>>,
    /// The speech thread's queue and the pass under way.
    speech: transcribe::Speech,
    /// The start's recovery of a crash's parts is under way ([`Recorder::recovering`]): Record
    /// waits for it.
    recovery: (Mutex<bool>, std::sync::Condvar),
}

/// How long Record waits for the start's recovery before it refuses.
const RECOVERY_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Record refused while the start's recovery of a crash's parts runs.
pub fn recovery_busy() -> WorkspaceError {
    WorkspaceError::new("busy", "Recording is getting ready. Try again in a moment.")
}

/// The part is closing while it lives: the mic's mute is held, and let go again on drop (a
/// panic included).
struct Closing<'a>(&'a Recorder);

impl<'a> Closing<'a> {
    fn hold(rec: &'a Recorder) -> Closing<'a> {
        // Hold the mic's mute as it is (Teams' included) until the files are closed.
        rec.sync_mute();
        rec.closing.store(true, Ordering::SeqCst);
        Closing(rec)
    }
}

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        self.0.closing.store(false, Ordering::SeqCst);
        self.0.sync_mute();
    }
}

/// What the meeting shows about track `t`, if anything: it failed, or it holds nothing (its
/// device never opened: no System Audio Recording permission, a microphone that won't open). A
/// reopen that failed on a track that did capture isn't one: Teams' processes change as a call
/// ends, and the last reopen may fail on a good track. In Record now's part (`any`) the call
/// audio is whatever the computer plays, so an empty one that opened is silence, not a problem.
fn track_problem(t: &capture::TrackStats, any: bool) -> Option<String> {
    if let Some(e) = &t.error {
        return Some(e.clone());
    }
    if t.samples > 0 {
        return None;
    }
    match &t.open_error {
        Some(e) => Some(format!("its device didn't open: {e}")),
        None if any && t.name == "remote" => None,
        None => Some("nothing was captured".into()),
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Recorder {
    pub fn new(sink: Arc<dyn RecorderSink>) -> Arc<Recorder> {
        Self::with_clock(sink, Box::new(|| chrono::Utc::now().timestamp_millis()))
    }

    pub fn with_clock(sink: Arc<dyn RecorderSink>, clock: Clock) -> Arc<Recorder> {
        Arc::new_cyclic(|me| Recorder {
            me: me.clone(),
            sink,
            arms: Arms::default(),
            clock,
            turn: Mutex::new(()),
            inner: Mutex::new(Inner::default()),
            quitting: AtomicBool::new(false),
            capture: OnceLock::new(),
            mic_apps: OnceLock::new(),
            session: Mutex::new(None),
            manual_mute: AtomicBool::new(false),
            mic_mute: Arc::default(),
            closing: AtomicBool::new(false),
            ui: Mutex::new(Box::new(
                || {
                    if cfg!(test) {
                        None
                    } else {
                        teams_ui::system()
                    }
                },
            )),
            reader: Mutex::new(None),
            speech: transcribe::Speech::default(),
            recovery: Default::default(),
        })
    }

    /// Tests: the window reader parts get.
    #[cfg(test)]
    pub(crate) fn set_teams_ui(&self, ui: UiMaker) {
        *lock(&self.ui) = ui;
    }

    pub fn now_ms(&self) -> i64 {
        (self.clock)()
    }

    fn now(&self) -> i64 {
        self.now_ms().div_euclid(1000)
    }

    fn turn(&self) -> MutexGuard<'_, ()> {
        lock(&self.turn)
    }

    pub fn recording(&self) -> bool {
        lock(&self.inner).part.is_some()
    }

    /// Whether part `stamp` is the one being recorded now.
    pub fn records_part(&self, stamp: &str) -> bool {
        lock(&self.inner)
            .part
            .as_ref()
            .is_some_and(|p| p.stamp == stamp)
    }

    /// Meeting `id` was deleted: the call on now no longer records into it and Record now
    /// doesn't join it again; the next part makes a meeting of its own.
    pub fn forget_meeting(&self, id: &str) {
        let mut inner = lock(&self.inner);
        if inner.meeting.as_deref() == Some(id) {
            inner.meeting = None;
        }
        if inner.any_meeting.as_deref() == Some(id) {
            inner.any_meeting = None;
        }
    }

    pub fn quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    /// Whether a Teams call is on now, whatever the recorder does (the tray).
    pub fn in_call(&self) -> bool {
        lock(&self.inner).call.is_some()
    }

    /// What the recorder does now, for the snapshot and `echo.read('recording')`.
    pub fn state(&self) -> RecorderState {
        if let Some(p) = &lock(&self.inner).part {
            return RecorderState::Recording {
                stamp: p.stamp.clone(),
                meeting_id: p.meeting_id.clone(),
                since: p.since,
                live: p.live,
                by: p.by,
            };
        }
        if !self.sink.active() {
            return RecorderState::default();
        }
        if let Some(arm) = self.arms.peek(self.now()) {
            return RecorderState::Armed(arm);
        }
        if let Some((stamp, meeting_id, progress)) = self.speech.current() {
            return RecorderState::Transcribing {
                stamp,
                meeting_id,
                progress,
                call: lock(&self.inner).call.clone(),
            };
        }
        RecorderState::Idle {
            call: lock(&self.inner).call.clone(),
        }
    }

    /// Teams took the microphone at `at` (Unix seconds): a call started. It records when an arm
    /// is its own or its setting says Always; otherwise it is offered (Ask) or left (Manual).
    pub fn call_started(&self, at: i64) {
        // Its window, read before the turn with no lock held: its title tells which call it is.
        let seen = self.read_call(false);
        let _turn = self.turn();
        if self.quitting() || lock(&self.inner).call.is_some() {
            return;
        }
        let mut call = CallInfo {
            stamp: stamp(at),
            started: at,
            title: None,
            people: Vec::new(),
            meeting_id: None,
        };
        if !self.sink.active() {
            // The recording going (the feature turned off meanwhile) finishes; nothing new.
            lock(&self.inner).call = Some(call);
            return;
        }
        let events = self.sink.events_now(at);
        let window = seen.as_ref().and_then(|s| s.title.clone());
        let mut matched = meeting_for_call(at, &events, window.as_deref(), None);
        // Record waiting for a meeting's call (the meeting page) is taken by the call its time
        // matches, whatever its window is titled: the person said which call it is.
        if !matches!(matched, Match::Meeting(_)) {
            if let Match::Meeting(id) = meeting_for_call(at, &events, None, None) {
                if self.arms.peek(at).and_then(|a| a.meeting_id).as_ref() == Some(&id) {
                    matched = Match::Meeting(id);
                }
            }
        }
        match matched {
            Match::Meeting(id) => {
                call.title = events
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(|e| e.data["title"].as_str())
                    .map(String::from);
                call.meeting_id = Some(id);
            }
            // Another call, or none on the calendar: named after its window, with its people.
            Match::Other | Match::Unmatched => {
                call.title = window.clone();
                call.people = seen.map(|s| s.people).unwrap_or_default();
            }
        }
        let recording = self.recording();
        let mut armed = if recording {
            None
        } else {
            self.arms.take(at, &call)
        };
        // Join & record's call is its meeting's, whatever it matched.
        let joined = armed.as_ref().and_then(|a| a.meeting_id.clone());
        if let Some(id) = &joined {
            if call.meeting_id.as_ref() != Some(id) {
                call.title = None;
                call.meeting_id = Some(id.clone());
            }
        }
        {
            let mut inner = lock(&self.inner);
            inner.call = Some(call.clone());
            inner.meeting = call.meeting_id.clone();
            inner.known = window.is_some() || joined.is_some();
            inner.window = window;
        }
        self.sink.emit(RecorderEvent::CallStarted(call.clone()));
        if recording {
            return;
        }
        let settings = self.sink.settings();
        if armed.is_none() {
            let when = match (&call.meeting_id, settings.other_calls) {
                (Some(id), _) if settings.calendar == When::Always && self.skipped(id) => When::Ask,
                (Some(_), _) => settings.calendar,
                (None, When::Always) => When::Ask,
                (None, when) => when,
            };
            match when {
                When::Always => armed = self.arm_now(&call, ArmBy::Always, at),
                When::Ask => self.sink.emit(RecorderEvent::Offer(call.clone())),
                When::Manual => {}
            }
        }
        if let Some(arm) = armed {
            self.start(&call, at, arm.meeting_id, arm.by, &settings);
        }
    }

    /// Teams let the microphone go at `at` (Unix seconds) and no rejoin came: the call and its
    /// recording are over. An any-call part isn't the call's: it goes on.
    pub fn call_ended(&self, at: i64) {
        let _turn = self.turn();
        let Some(call) = lock(&self.inner).call.take() else {
            return;
        };
        let recording = self.recording_a_call() && self.close(StopReason::CallEnded, at);
        {
            let mut inner = lock(&self.inner);
            inner.meeting = None;
            inner.window = None;
            inner.known = false;
        }
        if self.sink.active() {
            self.sink.emit(RecorderEvent::CallEnded {
                stamp: call.stamp,
                recording,
            });
        }
        // The final passes that waited for the call go on now.
        self.wake_waiting();
    }

    /// Teams took the microphone again at `now`, after letting it go at `released` (Unix
    /// seconds), within the grace: the same call, unless its window now shows another one. Then
    /// the call ended when Teams let go (its recording closes there) and the next starts now. A
    /// window that can't be read, or that shows the call as before, is the same call; so is one
    /// whose timer says the call began before Teams let go.
    pub fn call_resumed(&self, released: i64, now: i64) {
        if lock(&self.inner).call.is_none() {
            return;
        }
        let Some(was) = self.call_name() else {
            return;
        };
        let Some(seen) = self.read_call(true) else {
            return;
        };
        let Some(title) = seen.title.as_deref() else {
            return;
        };
        let began = seen.timer_s.map(|s| now - i64::from(s));
        if matching::same_title(&was, title) || began.is_some_and(|b| b < released) {
            return;
        }
        log::info!("recording: Teams took the microphone again for another call");
        self.call_ended(released);
        self.call_started(now);
    }

    /// The watcher's step at `now` (Unix seconds): while a Teams call's part records, its window
    /// reader may see the window move to another call while Teams keeps the microphone (one call
    /// right after another). When the window shows another call's name and its timer says it
    /// began [`SWITCH_AFTER_S`] after the part started, the call ended when the next one began,
    /// and that one starts. The reader's title alone never ends it: Teams' compact view retitles
    /// the window during the same call.
    pub fn call_tick(&self, now: i64) {
        let Some(facts) = lock(&self.reader)
            .as_ref()
            .map(|r| lock(&r.wiring.call).clone())
        else {
            return;
        };
        let Some(title) = facts.title.as_deref().and_then(matching::call_title) else {
            return;
        };
        let since = {
            let mut inner = lock(&self.inner);
            let Some(since) = inner
                .part
                .as_ref()
                .filter(|p| p.by != ArmBy::Any)
                .map(|p| p.since)
            else {
                return;
            };
            if inner.call.is_none() {
                return;
            }
            // The first name the reader read is the call's when its start couldn't read one.
            let was = inner.window.clone();
            match was {
                Some(was) if !matching::same_title(&was, &title) => since,
                Some(_) => return,
                None => {
                    inner.window = Some(title);
                    return;
                }
            }
        };
        let Some(s) = facts.timer_s(Instant::now()) else {
            return;
        };
        let began = now - i64::from(s);
        if began < since + SWITCH_AFTER_S {
            return;
        }
        log::info!("recording: Teams' call window moved to another call");
        self.call_ended(began);
        self.call_started(now);
    }

    /// The call's name as its window showed it, or as its part's reader read it.
    fn call_name(&self) -> Option<String> {
        let window = lock(&self.inner).window.clone();
        window.or_else(|| {
            let title = lock(&self.reader)
                .as_ref()
                .and_then(|r| lock(&r.wiring.call).title.clone())?;
            matching::call_title(&title)
        })
    }

    /// Teams' call window now, read once with no lock held (a second or so at most): `None` when
    /// neither "Follow Teams' mute" nor "Read names" lets Connect read Teams, the feature is off,
    /// or no call window can be read. `timer`: read the call timer too.
    fn read_call(&self, timer: bool) -> Option<CallSeen> {
        let s = self.sink.settings();
        if !(s.follow_mute || s.read_names) || !self.sink.active() {
            return None;
        }
        let mut ui = (lock(&self.ui))()?;
        let window = ui.locate()?;
        let people = if s.read_names {
            ui.people().unwrap_or_default()
        } else {
            Vec::new()
        };
        let timer_s = if timer { ui.timer_s() } else { None };
        Some(CallSeen {
            title: window.title.as_deref().and_then(matching::call_title),
            people,
            timer_s,
        })
    }

    /// The computer slept after `at` (Unix seconds), the last time it was seen awake: the part
    /// being recorded closes then.
    pub fn slept(&self, at: i64) {
        let _turn = self.turn();
        self.close(StopReason::ComputerSlept, at);
    }

    /// Connect quits: the part being recorded closes, nothing starts after, and the watcher stops.
    pub fn quit(&self) {
        self.quitting.store(true, Ordering::SeqCst);
        let _turn = self.turn();
        self.close(StopReason::Quit, self.now());
        self.quit_speech();
    }

    /// The feature is off: a part being recorded closes (its final pass waits until the feature
    /// is on again), the call is forgotten and the arm dropped.
    fn off(&self) {
        let _turn = self.turn();
        self.close(StopReason::FeatureOff, self.now());
        let mut inner = lock(&self.inner);
        inner.call = None;
        inner.meeting = None;
        self.arms.cancel();
    }

    /// Record (popup, top bar, tray, meeting page): records the call on now, into `meeting` when
    /// given (else the meeting it records into, or a new ad-hoc one); with no call on, arms the
    /// next call, or `meeting`'s.
    pub fn record_now(&self, meeting: Option<String>) -> Result<()> {
        self.wait_recovered()?;
        let _turn = self.turn();
        self.ready()?;
        let now = self.now();
        let call = lock(&self.inner).call.clone();
        match call {
            Some(call) => self.record_call(&call, meeting, now),
            None => self.arms.set(self.new_arm(meeting, ArmBy::Record, now)),
        }
        Ok(())
    }

    /// Record now (top bar, tray, meeting page): records any call (Zoom, Google Meet, a
    /// browser's) at once, into `meeting` when given, else the calendar meeting on now, else a new
    /// ad-hoc meeting named after the one app holding the mic. With a Teams call on, it records
    /// that call, as [`Recorder::record_now`] does.
    pub fn record_any(&self, meeting: Option<String>) -> Result<()> {
        self.wait_recovered()?;
        let _turn = self.turn();
        self.ready()?;
        let now = self.now();
        let call = lock(&self.inner).call.clone();
        if let Some(call) = call {
            self.record_call(&call, meeting, now);
            return Ok(());
        }
        let apps = self.mic_apps_now();
        let at = self.next_start(now);
        let meeting_id = meeting.unwrap_or_else(|| self.any_meeting(now, at, &apps));
        let held = !apps.is_empty();
        self.start_part(meeting_id, at, ArmBy::Any, held, &self.sink.settings());
        Ok(())
    }

    /// Record (`any`: Record now) from the window or the tray, into `into`. [`RecordInto::Pick`]
    /// records where Connect can tell and otherwise asks: `Some` is the choice, and nothing
    /// started. A Teams call whose window named it (or Join & record's) records as matched; one
    /// not named yet has its window read now: a title naming a meeting records into it, another
    /// title makes a call of its own, and an unreadable window with a calendar meeting on now
    /// asks. Record now with no Teams call asks while a calendar meeting is on, and records a new
    /// call otherwise; Record with none arms the next call.
    pub fn record_pick(&self, any: bool, into: RecordInto) -> Result<Option<Choose>> {
        let record = |meeting: Option<String>| {
            if any {
                self.record_any(meeting)
            } else {
                self.record_now(meeting)
            }
        };
        match into {
            RecordInto::Meeting(id) => {
                record(Some(id))?;
                lock(&self.inner).known = true;
                return Ok(None);
            }
            RecordInto::NewCall => return self.record_new(any, None).map(|()| None),
            RecordInto::Pick => {}
        }
        self.check_ready()?;
        let (call, known) = {
            let inner = lock(&self.inner);
            (inner.call.clone(), inner.known)
        };
        let now = self.now();
        let Some(call) = call else {
            if !any {
                return record(None).map(|()| None);
            }
            let meetings = matching::meetings_on_now(now, &self.sink.calendar_now(now));
            if meetings.is_empty() {
                return record(None).map(|()| None);
            }
            let call = call_label(&self.mic_apps_now());
            return Ok(Some(Choose { call, meetings }));
        };
        if known {
            return record(None).map(|()| None);
        }
        // Not named yet: its window, read with no lock held.
        let seen = self.read_call(false);
        if let Some(title) = seen.as_ref().and_then(|s| s.title.clone()) {
            lock(&self.inner).window = Some(title.clone());
            let events = self.sink.events_now(call.started);
            return match meeting_for_call(call.started, &events, Some(&title), None) {
                Match::Meeting(id) => self.record_pick(any, RecordInto::Meeting(id)),
                Match::Other | Match::Unmatched => self.record_new(any, seen).map(|()| None),
            };
        }
        let meetings = matching::meetings_on_now(now, &self.sink.calendar_now(now));
        if meetings.is_empty() {
            return record(None).map(|()| None);
        }
        Ok(Some(Choose {
            call: TEAMS_CALL.into(),
            meetings,
        }))
    }

    /// Records a call of its own, no calendar meeting's: the Teams call on now, named after its
    /// window as `seen` read it; else Record now's any call, named after the app holding the mic.
    /// Record with no call on arms the next call.
    fn record_new(&self, any: bool, seen: Option<CallSeen>) -> Result<()> {
        self.wait_recovered()?;
        let _turn = self.turn();
        self.ready()?;
        let now = self.now();
        let call = lock(&self.inner).call.clone();
        let Some(mut call) = call else {
            if !any {
                self.arms.set(self.new_arm(None, ArmBy::Record, now));
                return Ok(());
            }
            let apps = self.mic_apps_now();
            let at = self.next_start(now);
            let label = call_label(&apps);
            let id = self
                .sink
                .ensure_adhoc(&stamp(at), None, &[], at, &label, ArmBy::Any);
            self.start_part(id, at, ArmBy::Any, !apps.is_empty(), &self.sink.settings());
            return Ok(());
        };
        if let Some(seen) = seen {
            call.title = seen.title;
            call.people = seen.people;
        } else if call.meeting_id.is_some() {
            // Named after the meeting it isn't: the ad-hoc meeting takes its own name.
            call.title = None;
        }
        call.meeting_id = None;
        {
            let mut inner = lock(&self.inner);
            inner.call = Some(call.clone());
            inner.meeting = None;
            inner.known = true;
        }
        self.record_call(&call, None, now);
        Ok(())
    }

    /// The watcher's step at `at` (Unix seconds) while the feature is on: an any-call part ends
    /// [`MIC_LET_GO_S`] after the last other app let go of the microphone, closed when it let go
    /// ([`StopReason::CallEnded`]). The apps are asked with no lock held, and only while an
    /// any-call part records.
    pub fn any_tick(&self, at: i64) {
        let Some(stamp) = self.any_part() else {
            return;
        };
        let held = !self.mic_apps_now().is_empty();
        let _turn = self.turn();
        let ended = lock(&self.inner)
            .part
            .as_mut()
            .filter(|p| p.stamp == stamp)
            .and_then(|p| p.mic_seen(held, at));
        if let Some(released) = ended {
            self.close(StopReason::CallEnded, released);
        }
    }

    /// What tells which other apps hold the microphone, set once when the app starts.
    pub fn set_mic_apps(&self, f: MicApps) {
        if self.mic_apps.set(f).is_err() {
            log::warn!("recording: the microphone's apps were set already");
        }
    }

    /// The apps other than Connect holding the microphone now: none until [`MicApps`] is set.
    fn mic_apps_now(&self) -> Vec<Option<String>> {
        self.mic_apps.get().map(|apps| apps()).unwrap_or_default()
    }

    /// The stamp of the part being recorded when it is an any-call part.
    fn any_part(&self) -> Option<String> {
        lock(&self.inner)
            .part
            .as_ref()
            .filter(|p| p.by == ArmBy::Any)
            .map(|p| p.stamp.clone())
    }

    /// Whether the part being recorded is a Teams call's (not an any-call part).
    fn recording_a_call(&self) -> bool {
        lock(&self.inner)
            .part
            .as_ref()
            .is_some_and(|p| p.by != ArmBy::Any)
    }

    /// The meeting Record now at `now` records into: the last any-call part's calendar meeting
    /// while it is still on (Stop, then Record now, is a second part of it); else the calendar
    /// meeting on now (any platform, picked by time); else a new ad-hoc one with part `at`'s
    /// stamp, named after the one app in `apps`.
    fn any_meeting(&self, now: i64, at: i64, apps: &[Option<String>]) -> String {
        let last = lock(&self.inner).any_meeting.clone();
        if let Some(id) = last {
            // An ad-hoc meeting has no calendar times: a new one is made.
            if self
                .sink
                .meeting_times(&id)
                .is_some_and(|(_, end)| now < end)
            {
                return id;
            }
        }
        matching::meeting_on_now(now, &self.sink.calendar_now(now)).unwrap_or_else(|| {
            self.sink
                .ensure_adhoc(&stamp(at), None, &[], at, &call_label(apps), ArmBy::Any)
        })
    }

    /// Record during `call`: a part of it starts now, into `meeting` when given.
    fn record_call(&self, call: &CallInfo, meeting: Option<String>, now: i64) {
        if let Some(arm) = self.arm_now(call, ArmBy::Record, now) {
            let into = meeting.or(arm.meeting_id);
            self.start(call, now, into, arm.by, &self.sink.settings());
        }
    }

    /// Whether a recording can be armed now (the start's recovery done, waiting a short while
    /// for it, not quitting, the feature on, nothing recording): Join & record checks it before
    /// it opens Teams.
    pub fn check_ready(&self) -> Result<()> {
        self.wait_recovered()?;
        self.ready()
    }

    /// Whether the start's recovery is done, without waiting (the tray).
    pub fn recovery_done(&self) -> bool {
        !*lock(&self.recovery.0)
    }

    /// Join & record: records `meeting_id`'s call, now when it is on, else when it starts.
    pub fn join_record(&self, meeting_id: String) -> Result<()> {
        self.wait_recovered()?;
        let _turn = self.turn();
        self.ready()?;
        let now = self.now();
        let call = lock(&self.inner).call.clone();
        match call {
            Some(call) if call.meeting_id.as_ref() == Some(&meeting_id) => {
                if let Some(arm) = self.arm_now(&call, ArmBy::JoinRecord, now) {
                    self.start(&call, now, arm.meeting_id, arm.by, &self.sink.settings());
                }
            }
            _ => self
                .arms
                .set(self.new_arm(Some(meeting_id), ArmBy::JoinRecord, now)),
        }
        Ok(())
    }

    /// Stop: ends the part being recorded. Nothing starts again by itself until the call ends.
    pub fn stop(&self) {
        let _turn = self.turn();
        self.close(StopReason::User, self.now());
    }

    /// The start's recovery of a crash's parts ([`capture::recover`]) begins: nothing records
    /// until [`Recorder::recovered`], so a new part's folder never meets it.
    pub fn recovering(&self) {
        *lock(&self.recovery.0) = true;
    }

    /// The start's recovery is done: Record goes on.
    pub fn recovered(&self) {
        *lock(&self.recovery.0) = false;
        self.recovery.1.notify_all();
    }

    /// Waits up to [`RECOVERY_WAIT`] for the start's recovery; refuses while it still runs.
    fn wait_recovered(&self) -> Result<()> {
        let busy = lock(&self.recovery.0);
        let (busy, _) = self
            .recovery
            .1
            .wait_timeout_while(busy, RECOVERY_WAIT, |busy| *busy)
            .unwrap_or_else(PoisonError::into_inner);
        if *busy {
            return Err(recovery_busy());
        }
        Ok(())
    }

    /// Where parts are captured, set once when the app starts.
    pub fn set_capture(&self, capture: Capture) {
        if self.capture.set(capture).is_err() {
            log::warn!("recording: capture was set already");
        }
    }

    /// "Mute recording of my mic": the mic track writes zeros while it's on (or while Teams
    /// shows the person muted).
    pub fn set_manual_mute(&self, on: bool) {
        self.manual_mute.store(on, Ordering::SeqCst);
        self.sync_mute();
    }

    /// Brings the mic's mute up to `manual || reader`: on each watcher tick (250 ms) and at once
    /// when the person mutes.
    pub fn sync_mute(&self) {
        self.sync_mute_at(Instant::now());
    }

    /// [`Self::sync_mute`] at `now`: the window reader's answer holds only
    /// [`teams_ui::MUTE_FAIL_OPEN_S`] seconds, so a reader that stalls lets the mic through.
    fn sync_mute_at(&self, now: Instant) {
        if self.closing.load(Ordering::SeqCst) {
            return;
        }
        let reading = lock(&self.reader)
            .as_ref()
            .is_some_and(|r| r.wiring.muted.at(now));
        let muted = self.manual_mute.load(Ordering::SeqCst) || reading;
        self.mic_mute.store(muted, Ordering::SeqCst);
    }

    /// Starts the window reader of the part in `work` when a setting asks for it, the feature is
    /// on and this computer has one. Its voice flag is the session's remote-track flag.
    fn start_reader(
        &self,
        work: &std::path::Path,
        voice: Arc<AtomicBool>,
        t0: Instant,
        s: &RecordingSettings,
    ) {
        if !(s.follow_mute || s.read_names) || !self.sink.active() {
            return;
        }
        let Some(ui) = (lock(&self.ui))() else {
            return;
        };
        let wiring = teams_ui::Wiring {
            voice,
            ..Default::default()
        };
        let reader = teams_ui::ReaderLoop::new(ui, work.to_path_buf(), t0, wiring.clone())
            .reading(s.follow_mute, s.read_names);
        match reader.start() {
            Ok(handle) => {
                *lock(&self.reader) = Some(Reading { wiring, handle });
            }
            Err(e) => capture::note(&format!("the Teams reader didn't start: {e}")),
        }
    }

    /// Stops the window reader and waits for it (about a second at most): its files are written
    /// before the session's are finished. The mic stays as it was until the session is closed.
    fn stop_reader(&self) {
        let Some(reading) = lock(&self.reader).take() else {
            return;
        };
        reading.wiring.stop.store(true, Ordering::SeqCst);
        if reading.handle.join().is_err() {
            capture::note("the Teams reader stopped with an error");
        }
    }

    /// Drops the arm waiting for a call.
    pub fn cancel(&self) {
        let _turn = self.turn();
        self.arms.cancel();
    }

    /// Don't record (the popup's Always card): the "Always" setting leaves `meeting_id`'s next
    /// call, which is offered instead.
    pub fn skip(&self, meeting_id: String) {
        let _turn = self.turn();
        lock(&self.inner).skip = Some(meeting_id);
    }

    /// Whether Don't record was chosen for `meeting_id`'s call; it is then used up.
    fn skipped(&self, meeting_id: &str) -> bool {
        let mut inner = lock(&self.inner);
        let skipped = inner.skip.as_deref() == Some(meeting_id);
        if skipped {
            inner.skip = None;
        }
        skipped
    }

    fn ready(&self) -> Result<()> {
        if self.quitting() {
            return Err(WorkspaceError::new("quitting", "Connect is quitting."));
        }
        if !self.sink.active() {
            return Err(WorkspaceError::new(
                "recording_off",
                "Meeting recording is off. Turn it on with Meeting Recorder in Settings › Plugins.",
            ));
        }
        if self.recording() {
            return Err(WorkspaceError::new(
                "busy",
                "Connect records one call at a time. Stop this recording first.",
            ));
        }
        Ok(())
    }

    /// An arm for `meeting_id`'s call (any call for `None`), with its meeting's times.
    fn new_arm(&self, meeting_id: Option<String>, by: ArmBy, at: i64) -> Arm {
        let times = meeting_id
            .as_deref()
            .and_then(|id| self.sink.meeting_times(id));
        Arm {
            meeting_id,
            start: times.map(|t| t.0),
            end: times.map(|t| t.1),
            at,
            by,
        }
    }

    /// Writes an arm for `call`, on now, and takes it: the one way every recording starts. An
    /// arm waiting for another meeting's call stays.
    fn arm_now(&self, call: &CallInfo, by: ArmBy, at: i64) -> Option<Arm> {
        let waiting = self.arms.peek(at);
        self.arms.set(self.new_arm(call.meeting_id.clone(), by, at));
        let taken = self.arms.take(at, call);
        if let Some(w) = waiting {
            self.arms.set(w);
        }
        taken
    }

    /// When a part asked to start at `at` starts: a second after the last one at least, so its
    /// stamp differs, and at a second whose stamp has no folder yet (the hour a clock goes back
    /// repeats local times, and a stamp is local time).
    fn next_start(&self, at: i64) -> i64 {
        let mut at = lock(&self.inner)
            .last_start
            .map_or(at, |last| at.max(last + 1));
        if let Some(c) = self.capture.get() {
            while capture::work_dir(&c.root, &stamp(at)).exists() {
                at += 1;
            }
        }
        at
    }

    /// Starts a part of `call` at `at`, into `meeting` when given, else the meeting this call
    /// records into, else a new ad-hoc meeting.
    fn start(
        &self,
        call: &CallInfo,
        at: i64,
        meeting: Option<String>,
        by: ArmBy,
        s: &RecordingSettings,
    ) {
        let meeting = meeting.or_else(|| lock(&self.inner).meeting.clone());
        let meeting_id = meeting.unwrap_or_else(|| {
            self.sink.ensure_adhoc(
                &call.stamp,
                call.title.as_deref(),
                &call.people,
                call.started,
                TEAMS_CALL,
                by,
            )
        });
        self.start_part(meeting_id, at, by, false, s);
    }

    /// Starts a part at `at` (or a second after the last) into `meeting_id`. A Teams call's part
    /// is captured from [`Capture::open`] with the window reader, and the call records into its
    /// meeting from then on; an any-call part ([`ArmBy::Any`]) from [`Capture::open_any`] with no
    /// reader, and the call's meeting is left as it is. `held`: another app held the mic then;
    /// an any-call part without one records the room.
    fn start_part(
        &self,
        meeting_id: String,
        at: i64,
        by: ArmBy,
        held: bool,
        s: &RecordingSettings,
    ) {
        let at = self.next_start(at);
        let any = by == ArmBy::Any;
        let room = any && !held;
        let part = Part {
            stamp: stamp(at),
            meeting_id: meeting_id.clone(),
            since: at,
            live: if s.live == Live::After {
                LiveState::After
            } else {
                LiveState::Live
            },
            by,
            held,
            room,
            released: None,
        };
        let stamp = part.stamp.clone();
        {
            let mut inner = lock(&self.inner);
            if any {
                inner.any_meeting = Some(meeting_id.clone());
            } else {
                inner.meeting = Some(meeting_id.clone());
            }
            inner.part = Some(part);
            inner.last_start = Some(at);
        }
        let failed = self.capture.get().and_then(|c| {
            let work = capture::work_dir(&c.root, &stamp);
            let mute = self.mic_mute.clone();
            let t0 = Instant::now();
            let opened = if any { (c.open_any)(room) } else { (c.open)() };
            match opened.and_then(|src| capture::Session::start(&work, src, mute, t0)) {
                Ok(session) => {
                    if !any {
                        self.start_reader(&work, session.voice(), t0, s);
                    }
                    *lock(&self.session) = Some(session);
                    None
                }
                Err(e) => Some(e),
            }
        });
        self.sink.emit(RecorderEvent::Started {
            stamp: stamp.clone(),
            meeting_id: meeting_id.clone(),
        });
        if let Some(reason) = failed {
            capture::note(&format!("part {stamp} wasn't captured: {reason}"));
            self.sink.emit(RecorderEvent::Problem {
                stamp,
                meeting_id,
                track: "both".into(),
                reason,
            });
            self.close(StopReason::Failed, at);
            return;
        }
        // The live transcript, when it may run.
        self.poke_speech();
    }

    /// Ends the part being recorded, if any, at `at`; says whether one was.
    fn close(&self, reason: StopReason, at: i64) -> bool {
        let Some(part) = lock(&self.inner).part.take() else {
            return false;
        };
        let captured = {
            let _closing = Closing::hold(self);
            self.stop_reader();
            let session = lock(&self.session).take();
            session.map(|session| session.stop(reason))
        };
        // The call ended, or the next began, before the recording stopped: its pass ends there,
        // as long after the audio's start as `at` is after the part's.
        if matches!(reason, StopReason::CallEnded | StopReason::ComputerSlept) {
            if let (Some(meta), Some(c)) = (captured.as_ref(), self.capture.get()) {
                let work = capture::work_dir(&c.root, &part.stamp);
                capture::cut_at(&work, meta, meta.start + (at - part.since).max(0) * 1000);
            }
        }
        // The reader is gone and the files closed: the mic follows the manual mute alone.
        for t in captured.iter().flat_map(|m| m.tracks.iter()) {
            if let Some(reason) = track_problem(t, part.by == ArmBy::Any) {
                self.sink.emit(RecorderEvent::Problem {
                    stamp: part.stamp.clone(),
                    meeting_id: part.meeting_id.clone(),
                    track: t.name.clone(),
                    reason,
                });
            }
        }
        self.sink.emit(RecorderEvent::Stopped {
            stamp: part.stamp.clone(),
            meeting_id: part.meeting_id.clone(),
            reason,
            since: part.since,
            at: at.max(part.since),
        });
        // Its final pass: whatever tracks were captured.
        // (Not while Connect quits: the next start's recovery queues it.)
        if captured.is_some() && reason != StopReason::Failed && !self.quitting() {
            self.transcribe(part.stamp, part.meeting_id);
        }
        true
    }
}

#[cfg(test)]
pub(crate) mod testkit {
    //! A sink the tests set and read, and a recorder over it with a clock they move.
    use super::*;
    use std::sync::atomic::AtomicI64;

    fn time(v: &serde_json::Value) -> Option<i64> {
        v.as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map(|t| t.timestamp())
    }

    #[derive(Default)]
    pub struct FakeSink {
        pub on: AtomicBool,
        pub settings: Mutex<RecordingSettings>,
        pub events: Mutex<Vec<Record>>,
        pub emitted: Mutex<Vec<RecorderEvent>>,
        pub adhoc: Mutex<Vec<String>>,
        /// The label each ad-hoc meeting's title got ("Teams call", "Zoom call", "Call").
        pub labels: Mutex<Vec<String>>,
        /// The kind of part each ad-hoc meeting was made for.
        pub adhoc_by: Mutex<Vec<ArmBy>>,
        /// Where meetings' folders are made (`<root>/<id>`); none: `meeting_dir` fails.
        pub meetings: Mutex<Option<PathBuf>>,
    }

    impl FakeSink {
        /// `events` starting in [`matching::window`] of `now`.
        fn starting(&self, now: i64) -> Vec<Record> {
            let (from, to) = matching::window(now);
            lock(&self.events)
                .iter()
                .filter(|e| time(&e.data["start"]).is_some_and(|s| (from..=to).contains(&s)))
                .cloned()
                .collect()
        }
    }

    impl RecorderSink for FakeSink {
        /// As `Core` gives them: the Teams ones starting in [`matching::window`].
        fn events_now(&self, now: i64) -> Vec<Record> {
            let mut events = self.starting(now);
            events.retain(|e| {
                e.data["joinUrl"]
                    .as_str()
                    .is_some_and(|u| u.starts_with("https://teams.microsoft.com/"))
            });
            events
        }
        /// Every meeting starting in [`matching::window`], Teams or not.
        fn calendar_now(&self, now: i64) -> Vec<Record> {
            self.starting(now)
        }
        fn meeting_times(&self, id: &str) -> Option<(i64, i64)> {
            let events = lock(&self.events);
            let e = events.iter().find(|e| e.id == id)?;
            Some((time(&e.data["start"])?, time(&e.data["end"])?))
        }
        fn settings(&self) -> RecordingSettings {
            lock(&self.settings).clone()
        }
        fn active(&self) -> bool {
            self.on.load(Ordering::SeqCst)
        }
        fn emit(&self, e: RecorderEvent) {
            lock(&self.emitted).push(e);
        }
        fn ensure_adhoc(
            &self,
            stamp: &str,
            _: Option<&str>,
            _: &[String],
            _: i64,
            label: &str,
            by: ArmBy,
        ) -> String {
            lock(&self.adhoc).push(stamp.into());
            lock(&self.labels).push(label.into());
            lock(&self.adhoc_by).push(by);
            format!("call:{stamp}")
        }
        fn meeting_dir(&self, meeting_id: &str) -> Result<PathBuf> {
            let root = lock(&self.meetings)
                .clone()
                .ok_or_else(|| WorkspaceError::new("folder_unwritable", "No meetings folder."))?;
            Ok(root.join(meeting_id.replace(':', "_")))
        }
        fn my_name(&self) -> String {
            "Taylor Morgan".into()
        }
        fn set_live_capable(&self, capable: bool, mic: bool) {
            let mut s = lock(&self.settings);
            s.live_capable = Some(capable);
            s.live_mic = Some(mic);
        }
    }

    /// A recorder over a [`FakeSink`] (feature on), its clock at `at_ms`.
    pub fn recorder(at_ms: i64) -> (Arc<FakeSink>, Arc<Recorder>, Arc<AtomicI64>) {
        let sink = Arc::new(FakeSink::default());
        sink.on.store(true, Ordering::SeqCst);
        let clock = Arc::new(AtomicI64::new(at_ms));
        let read = clock.clone();
        let rec = Recorder::with_clock(sink.clone(), Box::new(move || read.load(Ordering::SeqCst)));
        (sink, rec, clock)
    }

    /// A Teams meeting on the calendar.
    pub fn event(id: &str, title: &str, start: i64, minutes: i64) -> Record {
        let at = |t: i64| {
            chrono::DateTime::from_timestamp(t, 0)
                .unwrap()
                .format("%Y-%m-%dT%H:%M:%SZ")
                .to_string()
        };
        Record {
            id: id.into(),
            kind: "event".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "calendar:cal".into(),
            revision: "r".into(),
            updated_at: 0,
            data: serde_json::json!({"title": title, "start": at(start),
                "end": at(start + minutes * 60), "joinUrl": "https://teams.microsoft.com/l/x"}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::detect::fake::FakeDetector;
    use super::testkit::{event, recorder, FakeSink};
    use super::watch::Watcher;
    use super::*;
    use std::sync::atomic::AtomicI64;

    /// 10:00 UTC on a weekday.
    const TEN: i64 = 1_800_007_200;

    struct Rig {
        sink: Arc<FakeSink>,
        rec: Arc<Recorder>,
        clock: Arc<AtomicI64>,
        /// The awake clock (ms): stops while the computer sleeps.
        awake: i64,
        mic: FakeDetector,
        watcher: Watcher,
    }

    impl Rig {
        /// The feature on, a 30-minute "Weekly sync" at 10:00, the clock at `at` (seconds).
        fn at(at: i64) -> Rig {
            let (sink, rec, clock) = recorder(at * 1000);
            *lock(&sink.events) = vec![event("sync", "Weekly sync", TEN, 30)];
            let mic = FakeDetector::default();
            let watcher = Watcher::new(Box::new(mic.clone()));
            Rig {
                sink,
                rec,
                clock,
                awake: 0,
                mic,
                watcher,
            }
        }

        fn settings(&self, change: impl FnOnce(&mut RecordingSettings)) {
            change(&mut lock(&self.sink.settings));
        }

        fn now(&self) -> i64 {
            self.clock.load(Ordering::SeqCst) / 1000
        }

        /// Moves the wall clock to `at` (seconds), as a sleep does.
        fn set_clock(&self, at: i64) {
            self.clock.store(at * 1000, Ordering::SeqCst);
        }

        /// `secs` seconds with no step, both clocks running: a busy computer.
        fn stall(&mut self, secs: i64) {
            self.clock.fetch_add(secs * 1000, Ordering::SeqCst);
            self.awake += secs * 1000;
        }

        /// `secs` seconds asleep: the wall clock runs, the awake clock doesn't.
        fn sleep(&mut self, secs: i64) {
            self.clock.fetch_add(secs * 1000, Ordering::SeqCst);
        }

        /// The part being recorded's arm.
        fn part_by(&self) -> Option<ArmBy> {
            lock(&self.rec.inner).part.as_ref().map(|p| p.by)
        }

        /// `secs` seconds of the watcher's steps with Teams holding the mic or not.
        fn run(&mut self, secs: usize, held: bool) {
            self.mic.hold(held);
            for _ in 0..secs {
                let t = self.clock.fetch_add(1000, Ordering::SeqCst) + 1000;
                self.awake += 1000;
                self.watcher.step(&self.rec, t, self.awake);
            }
        }

        /// The events told since the last look.
        fn told(&self) -> Vec<RecorderEvent> {
            std::mem::take(&mut *lock(&self.sink.emitted))
        }

        fn started(events: &[RecorderEvent]) -> Vec<(String, String)> {
            events
                .iter()
                .filter_map(|e| match e {
                    RecorderEvent::Started { stamp, meeting_id } => {
                        Some((stamp.clone(), meeting_id.clone()))
                    }
                    _ => None,
                })
                .collect()
        }
    }

    #[test]
    fn unchosen_call_is_only_offered() {
        let mut rig = Rig::at(TEN - 2);
        rig.run(1, false);
        rig.run(60, true);
        let told = rig.told();
        let started = stamp(TEN);
        let call = CallInfo {
            stamp: started.clone(),
            started: TEN,
            title: Some("Weekly sync".into()),
            people: Vec::new(),
            meeting_id: Some("sync".into()),
        };
        assert_eq!(
            told,
            [
                RecorderEvent::CallStarted(call.clone()),
                RecorderEvent::Offer(call.clone())
            ]
        );
        assert_eq!(rig.rec.state(), RecorderState::Idle { call: Some(call) });
        // An ad-hoc call is offered too, by its own setting, and makes no meeting until recorded.
        rig.run(13, false);
        assert!(matches!(
            rig.told()[..],
            [RecorderEvent::CallEnded {
                recording: false,
                ..
            }]
        ));
        *lock(&rig.sink.events) = Vec::new();
        rig.run(1, true);
        let told = rig.told();
        assert!(
            matches!(&told[..], [RecorderEvent::CallStarted(_), RecorderEvent::Offer(c)] if c.meeting_id.is_none()),
            "{told:?}"
        );
        assert!(lock(&rig.sink.adhoc).is_empty());
        // Manual: not even offered.
        rig.run(13, false);
        rig.told();
        rig.settings(|s| s.other_calls = When::Manual);
        rig.run(5, true);
        assert!(matches!(rig.told()[..], [RecorderEvent::CallStarted(_)]));
    }

    #[test]
    fn always_setting_records_matched_meeting() {
        let mut rig = Rig::at(TEN - 1);
        rig.settings(|s| s.calendar = When::Always);
        rig.run(3, true);
        let told = rig.told();
        assert_eq!(Rig::started(&told), [(stamp(TEN), "sync".to_string())]);
        assert!(!told.iter().any(|e| matches!(e, RecorderEvent::Offer(_))));
        assert_eq!(
            rig.rec.state(),
            RecorderState::Recording {
                stamp: stamp(TEN),
                meeting_id: "sync".into(),
                since: TEN,
                live: LiveState::Live,
                by: ArmBy::Always,
            }
        );
        // The call ends: so does the recording, and plugins hear the call was recorded.
        rig.run(20, false);
        assert_eq!(
            rig.told(),
            [
                // It stopped when Teams let the microphone go.
                RecorderEvent::Stopped {
                    stamp: stamp(TEN),
                    meeting_id: "sync".into(),
                    reason: StopReason::CallEnded,
                    since: TEN,
                    at: TEN + 3,
                },
                RecorderEvent::CallEnded {
                    stamp: stamp(TEN),
                    recording: true
                }
            ]
        );
        assert_eq!(rig.rec.state(), RecorderState::Idle { call: None });
        // Always is for calendar meetings: an ad-hoc call is still only offered.
        *lock(&rig.sink.events) = Vec::new();
        rig.run(1, true);
        assert!(Rig::started(&rig.told()).is_empty());
    }

    #[test]
    fn stop_holds_until_the_call_ends() {
        let mut rig = Rig::at(TEN - 1);
        rig.settings(|s| s.calendar = When::Always);
        rig.run(2, true);
        assert_eq!(Rig::started(&rig.told()).len(), 1);
        rig.rec.stop();
        assert_eq!(
            rig.told(),
            [RecorderEvent::Stopped {
                stamp: stamp(TEN),
                meeting_id: "sync".into(),
                reason: StopReason::User,
                since: TEN,
                at: TEN + 1,
            }]
        );
        // The same call goes on for a minute: it isn't recorded again by itself.
        rig.run(60, true);
        assert!(rig.told().is_empty());
        assert!(matches!(
            rig.rec.state(),
            RecorderState::Idle { call: Some(_) }
        ));
        // Once it has ended, the next call is the setting's again.
        rig.run(13, false);
        assert_eq!(
            rig.told(),
            [RecorderEvent::CallEnded {
                stamp: stamp(TEN),
                recording: false
            }]
        );
        rig.run(1, true);
        assert_eq!(Rig::started(&rig.told()).len(), 1);
    }

    #[test]
    fn second_part_joins_the_same_meeting() {
        let mut rig = Rig::at(TEN + 3600);
        rig.run(1, true);
        rig.told();
        rig.rec.record_now(None).unwrap();
        let first = Rig::started(&rig.told());
        let call = stamp(TEN + 3600 + 1);
        assert_eq!(first, [(stamp(rig.now()), format!("call:{call}"))]);
        rig.run(30, true);
        rig.rec.stop();
        rig.run(30, true);
        rig.told();
        // Record again: a new part, in the same ad-hoc meeting, made once.
        rig.rec.record_now(None).unwrap();
        let second = Rig::started(&rig.told());
        assert_eq!(second, [(stamp(rig.now()), format!("call:{call}"))]);
        assert_ne!(first[0].0, second[0].0);
        assert_eq!(*lock(&rig.sink.adhoc), [call]);
        assert_eq!(*lock(&rig.sink.labels), [TEAMS_CALL]);
        assert_eq!(*lock(&rig.sink.adhoc_by), [ArmBy::Record]);
    }

    #[test]
    fn a_deleted_call_meeting_is_made_again_for_the_next_part() {
        let mut rig = Rig::at(TEN + 3600);
        rig.run(1, true);
        rig.told();
        rig.rec.record_now(None).unwrap();
        Rig::started(&rig.told());
        let call = stamp(TEN + 3600 + 1);
        rig.run(30, true);
        rig.rec.stop();
        rig.run(30, true);
        rig.told();
        // "Delete recordings…" took the call's meeting: Record again in the same call doesn't
        // record into the deleted record, it makes the meeting again.
        rig.rec.forget_meeting(&format!("call:{call}"));
        rig.rec.record_now(None).unwrap();
        assert_eq!(
            Rig::started(&rig.told()),
            [(stamp(rig.now()), format!("call:{call}"))]
        );
        assert_eq!(*lock(&rig.sink.adhoc), [call.clone(), call]);
        // Another meeting's id leaves the call's alone.
        rig.rec.forget_meeting("call:other");
        assert_eq!(
            lock(&rig.rec.inner).meeting.as_deref(),
            Some(format!("call:{}", stamp(TEN + 3600 + 1)).as_str())
        );
    }

    #[test]
    fn one_recording_at_a_time() {
        let mut rig = Rig::at(TEN - 1);
        rig.settings(|s| s.calendar = When::Always);
        rig.run(2, true);
        rig.told();
        let busy = rig.rec.record_now(None).unwrap_err();
        assert_eq!(busy.code, "busy");
        assert_eq!(
            rig.rec.join_record("other".into()).unwrap_err().code,
            "busy"
        );
        rig.rec.record_now(Some("other".into())).unwrap_err();
        // A second call told while this one records isn't recorded.
        rig.rec.call_started(TEN + 5);
        rig.run(30, true);
        assert!(Rig::started(&rig.told()).is_empty());
        assert!(matches!(
            rig.rec.state(),
            RecorderState::Recording { meeting_id, .. } if meeting_id == "sync"
        ));
    }

    #[test]
    fn wall_clock_jump_closes_with_computer_slept() {
        let mut rig = Rig::at(TEN - 1);
        rig.settings(|s| s.calendar = When::Always);
        rig.run(2, true);
        rig.told();
        // 30 s asleep is still a step, over 30 s the computer slept: the part closes when it was
        // last seen awake, not when it woke.
        rig.sleep(29);
        rig.run(1, true);
        assert!(rig.told().is_empty());
        let awake = rig.now();
        rig.sleep(40);
        rig.run(1, true);
        assert_eq!(
            rig.told(),
            [RecorderEvent::Stopped {
                stamp: stamp(TEN),
                meeting_id: "sync".into(),
                reason: StopReason::ComputerSlept,
                since: TEN,
                at: awake,
            }]
        );
        // The call goes on after the sleep: it isn't recorded again by itself.
        rig.run(10, true);
        assert!(rig.told().is_empty());
        assert!(!rig.rec.recording());
    }

    #[test]
    fn a_stall_is_not_sleep() {
        // A busy computer (App Nap, low priority) misses 40 s of steps; both clocks ran.
        let mut rig = Rig::at(TEN - 1);
        rig.settings(|s| s.calendar = When::Always);
        rig.run(2, true);
        rig.told();
        rig.stall(40);
        rig.run(5, true);
        assert!(rig.told().is_empty());
        assert!(rig.rec.recording());
        // A clock set back an hour is no sleep either, and the call goes on.
        rig.set_clock(TEN - 3600);
        rig.run(5, true);
        assert!(rig.told().is_empty());
        assert!(rig.rec.recording());
    }

    #[test]
    fn every_start_takes_an_arm() {
        // Join & record for a later meeting, written over 10 minutes before this call.
        let mut rig = Rig::at(TEN - 11 * 60);
        lock(&rig.sink.events).push(event("later", "Later", TEN + 3600, 30));
        rig.settings(|s| s.calendar = When::Always);
        rig.rec.join_record("later".into()).unwrap();
        let waiting = rig.rec.arms.peek(rig.now());
        rig.run(11 * 60, false);
        rig.run(1, true);
        // Always records through an arm of its own; the one waiting stays.
        assert_eq!(Rig::started(&rig.told()).len(), 1);
        assert_eq!(rig.part_by(), Some(ArmBy::Always));
        assert_eq!(rig.rec.arms.peek(rig.now()), waiting);
        // So does Record during the call.
        rig.rec.stop();
        rig.rec.record_now(None).unwrap();
        assert_eq!(rig.part_by(), Some(ArmBy::Record));
        assert_eq!(rig.rec.arms.peek(rig.now()), waiting);
        // And Join & record when its call is on.
        rig.rec.stop();
        rig.rec.join_record("sync".into()).unwrap();
        assert_eq!(rig.part_by(), Some(ArmBy::JoinRecord));
        assert_eq!(rig.rec.arms.peek(rig.now()), waiting);
        // Nothing starts once Connect quits.
        rig.rec.quit();
        assert_eq!(rig.rec.record_now(None).unwrap_err().code, "quitting");
    }

    #[test]
    fn inactive_feature_does_nothing() {
        let mut rig = Rig::at(TEN - 1);
        rig.settings(|s| s.calendar = When::Always);
        rig.sink.on.store(false, Ordering::SeqCst);
        rig.run(60, true);
        assert!(rig.told().is_empty());
        assert_eq!(rig.mic.asked(), 0, "the detector isn't even asked");
        assert_eq!(rig.rec.state(), RecorderState::Idle { call: None });
        assert_eq!(rig.rec.record_now(None).unwrap_err().code, "recording_off");
        assert_eq!(
            rig.rec.join_record("sync".into()).unwrap_err().code,
            "recording_off"
        );
        // Turned off with an arm waiting: the arm goes.
        rig.sink.on.store(true, Ordering::SeqCst);
        rig.run(13, false);
        rig.rec.join_record("sync".into()).unwrap();
        assert!(matches!(rig.rec.state(), RecorderState::Armed(_)));
        rig.sink.on.store(false, Ordering::SeqCst);
        rig.run(1, false);
        rig.sink.on.store(true, Ordering::SeqCst);
        assert!(!matches!(rig.rec.state(), RecorderState::Armed(_)));
        // A recording going when it turns off closes at the next step (B-I1): nothing records
        // unseen, and its final pass waits until the feature is on again.
        rig.settings(|s| s.calendar = When::Ask);
        rig.run(1, true);
        rig.rec.record_now(None).unwrap();
        let part = Rig::started(&rig.told())[0].0.clone();
        rig.sink.on.store(false, Ordering::SeqCst);
        rig.run(1, true);
        assert!(!rig.rec.recording());
        let told = rig.told();
        assert!(
            matches!(&told[..], [RecorderEvent::Stopped { stamp, reason: StopReason::FeatureOff, .. }] if *stamp == part),
            "{told:?}"
        );
        assert_eq!(StopReason::FeatureOff.as_str(), "feature_off");
        // The call is forgotten.
        rig.run(10, true);
        assert!(rig.told().is_empty());
        assert_eq!(rig.rec.state(), RecorderState::Idle { call: None });
        assert!(lock(&rig.rec.inner).call.is_none());
    }

    #[test]
    fn armed_meeting_ignores_other_calls() {
        // Join & record 25 minutes before the meeting: the arm waits for its call until it ends.
        let mut rig = Rig::at(TEN - 25 * 60);
        lock(&rig.sink.events).push(event("early", "Early chat", TEN - 15 * 60, 10));
        rig.rec.join_record("sync".into()).unwrap();
        let RecorderState::Armed(arm) = rig.rec.state() else {
            panic!("armed: {:?}", rig.rec.state())
        };
        assert_eq!(
            (arm.meeting_id.as_deref(), arm.end, arm.by),
            (Some("sync"), Some(TEN + 30 * 60), ArmBy::JoinRecord)
        );
        // A call matched to another meeting, over 10 minutes later, doesn't take it.
        rig.set_clock(TEN - 14 * 60);
        rig.run(5, true);
        let told = rig.told();
        assert!(Rig::started(&told).is_empty(), "{told:?}");
        assert!(
            matches!(&told[1], RecorderEvent::Offer(c) if c.meeting_id.as_deref() == Some("early"))
        );
        rig.run(13, false);
        // Nor does a call the window says is something else.
        let other = meeting_for_call(
            TEN,
            &lock(&rig.sink.events),
            Some("Call with Anna Koval"),
            None,
        );
        assert_eq!(other, Match::Other);
        let call = CallInfo {
            stamp: stamp(TEN),
            started: TEN,
            title: None,
            people: Vec::new(),
            meeting_id: None,
        };
        assert_eq!(rig.rec.arms.take(TEN, &call), None);
        // Its own call does, past the 15 minutes an arm lasts otherwise.
        rig.set_clock(TEN);
        rig.told();
        rig.run(2, true);
        assert_eq!(
            Rig::started(&rig.told()),
            [(stamp(TEN + 1), "sync".to_string())]
        );
    }

    #[test]
    fn join_record_takes_the_next_call_within_10_min() {
        // Join & record opens the meeting in Teams: the next call, a minute later, is that
        // meeting's, though it is too early to match it.
        let mut rig = Rig::at(TEN - 20 * 60);
        rig.rec.join_record("sync".into()).unwrap();
        rig.run(60, false);
        rig.run(1, true);
        let told = rig.told();
        assert_eq!(
            Rig::started(&told),
            [(stamp(TEN - 19 * 60 + 1), "sync".to_string())]
        );
        assert!(!told.iter().any(|e| matches!(e, RecorderEvent::Offer(_))));
        assert!(lock(&rig.sink.adhoc).is_empty());
        // Past 10 minutes, a call that isn't the meeting's leaves the arm waiting.
        let mut rig = Rig::at(TEN - 25 * 60);
        rig.rec.join_record("sync".into()).unwrap();
        rig.run(11 * 60, false);
        rig.run(1, true);
        assert!(Rig::started(&rig.told()).is_empty());
        assert!(matches!(rig.rec.state(), RecorderState::Armed(_)));
    }

    #[test]
    fn other_calls_always_is_asked() {
        // Other calls are Ask or Manual (spec §3): Always there is Ask.
        let mut rig = Rig::at(TEN + 3600);
        rig.settings(|s| {
            s.calendar = When::Always;
            s.other_calls = When::Always;
        });
        rig.run(2, true);
        let told = rig.told();
        assert!(Rig::started(&told).is_empty(), "{told:?}");
        assert!(
            matches!(&told[..], [RecorderEvent::CallStarted(_), RecorderEvent::Offer(c)] if c.meeting_id.is_none())
        );
    }

    /// The lines the live pass decoded are told to the window, text only, with the part they
    /// belong to; nothing is told with no part being recorded, or for another part's folder.
    #[test]
    fn new_live_lines_are_told_to_the_window() {
        let mut rig = Rig::at(TEN - 1);
        rig.settings(|s| s.calendar = When::Always);
        let say = |n: usize, who: &str, text: &str| live::Say {
            n,
            who: who.into(),
            text: text.into(),
            at: 1.0,
        };
        let root = tempfile::tempdir().unwrap();
        rig.rec
            .tell_live(&root.path().join("x"), vec![say(0, "You", "Hi.")]);
        assert!(rig.told().is_empty(), "no part, nothing told");
        rig.run(1, true);
        rig.told();
        let RecorderState::Recording { stamp, .. } = rig.rec.state() else {
            panic!("recording");
        };
        // A pass still working on an earlier part's folder says nothing.
        rig.rec.tell_live(
            &root.path().join("2027-01-15_090000"),
            vec![say(0, "You", "Old.")],
        );
        assert!(
            rig.told().is_empty(),
            "another part's lines are not this part's"
        );
        rig.rec.tell_live(&root.path().join(&stamp), vec![]);
        assert!(rig.told().is_empty(), "no lines, nothing told");
        rig.rec
            .tell_live(&root.path().join(&stamp), vec![say(1, "You", "Hello.")]);
        match &rig.told()[..] {
            [RecorderEvent::Live {
                stamp: s,
                meeting_id,
                lines,
            }] => {
                assert_eq!((s, meeting_id.as_str()), (&stamp, "sync"));
                assert_eq!((lines[0].n, lines[0].who.as_str()), (1, "You"));
                assert_eq!(lines[0].text, "Hello.");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn stop_then_record_in_the_same_second_is_a_new_part() {
        let mut rig = Rig::at(TEN - 1);
        rig.settings(|s| s.calendar = When::Always);
        rig.run(1, true);
        rig.rec.stop();
        rig.rec.record_now(None).unwrap();
        let parts = Rig::started(&rig.told());
        assert_eq!(parts.len(), 2);
        assert_ne!(parts[0].0, parts[1].0, "two parts, two stamps");
        assert_eq!(parts[1].1, "sync");
    }

    #[test]
    fn contract_fixture_recorder_states() {
        let mut rig = Rig::at(TEN - 120);
        let mut states = vec![rig.rec.state()];
        rig.rec.join_record("sync".into()).unwrap();
        states.push(rig.rec.state());
        rig.rec.cancel();
        rig.run(60, true);
        states.push(rig.rec.state());
        rig.rec.record_now(None).unwrap();
        states.push(rig.rec.state());
        states.push(RecorderState::Transcribing {
            stamp: stamp(TEN),
            meeting_id: "sync".into(),
            progress: 0.62,
            call: None,
        });
        // A part of any call (Record now), as native's state gives it.
        let RecorderState::Recording {
            meeting_id, live, ..
        } = states[3].clone()
        else {
            panic!("not recording: {:?}", states[3]);
        };
        states.push(RecorderState::Recording {
            stamp: stamp(TEN),
            meeting_id,
            since: TEN,
            live,
            by: ArmBy::Any,
        });
        // An earlier part transcribing while a Teams call is on.
        let RecorderState::Idle { call: Some(call) } = &states[2] else {
            panic!("not in a call: {:?}", states[2]);
        };
        states.push(RecorderState::Transcribing {
            stamp: stamp(TEN),
            meeting_id: "sync".into(),
            progress: 0.62,
            call: Some(call.clone()),
        });
        rig.sink.on.store(false, Ordering::SeqCst);
        rig.rec.stop();
        states.push(rig.rec.state());
        // Stamps are local time: pinned, so the file doesn't change with the time zone.
        let text = serde_json::to_string(&states)
            .unwrap()
            .replace(&stamp(TEN - 119), "2027-01-15_095801")
            .replace(&stamp(TEN - 60), "2027-01-15_095900")
            .replace(&stamp(TEN), "2027-01-15_100000");
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        crate::plugins::testkit::contract_fixture("recorder-states.json", &value);
    }

    #[test]
    fn stamps_are_local_time() {
        let t = chrono::NaiveDate::from_ymd_opt(2027, 1, 15)
            .unwrap()
            .and_hms_opt(14, 5, 9)
            .unwrap()
            .and_local_timezone(chrono::Local)
            .unwrap()
            .timestamp();
        assert_eq!(stamp(t), "2027-01-15_140509");
    }

    /// "Mute recording of my mic" (the top bar) zeros the mic track; without it the mic records.
    #[test]
    fn manual_mute_zeros_the_mic() {
        use capture::fake::{sine, until, Fake, Seen};
        let dir = tempfile::tempdir().unwrap();
        let mut rig = Rig::at(TEN - 2);
        let seen: Arc<Mutex<Vec<Arc<Seen>>>> = Arc::default();
        let opened = seen.clone();
        rig.rec.set_capture(Capture {
            root: dir.path().into(),
            open: Box::new(move || {
                let mic = Fake::live(sine(None, 0.0, 0.5, 48_000, 10.0, 0.5));
                let remote = Fake::live(sine(None, 0.0, 0.5, 48_000, 10.0, 0.5));
                lock(&opened).extend([mic.seen.clone(), remote.seen.clone()]);
                Ok(capture::Sources {
                    mic: Box::new(mic),
                    remote: Box::new(remote),
                })
            }),
            open_any: Box::new(|_| Err("no devices in this test".into())),
        });
        rig.run(1, false);
        rig.run(2, true);
        for (manual, muted) in [(true, true), (false, false)] {
            rig.rec.set_manual_mute(manual);
            rig.rec.record_now(None).unwrap();
            let RecorderState::Recording { stamp, .. } = rig.rec.state() else {
                panic!("not recording: {:?}", rig.rec.state());
            };
            until(|| lock(&seen).iter().all(|s| s.done.load(Ordering::SeqCst)));
            rig.rec.stop();
            let mic: Vec<i16> =
                hound::WavReader::open(capture::work_dir(dir.path(), &stamp).join("mic.wav"))
                    .unwrap()
                    .samples::<i16>()
                    .map(|s| s.unwrap())
                    .collect();
            assert!(mic.len() >= 7_000, "{}", mic.len());
            assert_eq!(mic.iter().all(|v| *v == 0), muted, "manual {manual}");
            rig.clock.fetch_add(2_000, Ordering::SeqCst);
        }
    }
    /// What a scripted Teams window answers, and what was asked of it.
    #[derive(Default)]
    struct Script {
        muted: AtomicBool,
        /// After this many mute answers the window stops answering until the reader stops.
        stall_after: std::sync::atomic::AtomicUsize,
        title: Mutex<Option<String>>,
        asked: Mutex<Vec<&'static str>>,
        stop: Mutex<Option<Arc<AtomicBool>>>,
        /// The mic is let flow once the reader is let go.
        open_on_stop: AtomicBool,
    }

    impl Script {
        fn new() -> Arc<Script> {
            let s = Script::default();
            s.stall_after.store(usize::MAX, Ordering::SeqCst);
            Arc::new(s)
        }

        fn asked(&self, what: &str) -> usize {
            lock(&self.asked).iter().filter(|w| **w == what).count()
        }
    }

    struct ScriptedUi {
        script: Arc<Script>,
        order: Arc<Mutex<Vec<&'static str>>>,
        answered: usize,
        /// Opened (and given time to drain) when the reader is let go.
        gate: Arc<AtomicBool>,
    }

    impl teams_ui::TeamsUi for ScriptedUi {
        fn locate(&mut self) -> Option<teams_ui::CallWindow> {
            lock(&self.script.asked).push("locate");
            Some(teams_ui::CallWindow {
                title: lock(&self.script.title).clone(),
            })
        }
        fn muted(&mut self) -> Option<bool> {
            lock(&self.script.asked).push("muted");
            if self.answered >= self.script.stall_after.load(Ordering::SeqCst) {
                let stop = lock(&self.script.stop).clone().unwrap();
                while !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                return None;
            }
            self.answered += 1;
            Some(self.script.muted.load(Ordering::SeqCst))
        }
        fn speaking(&mut self) -> Option<Vec<teams_ui::Tile>> {
            lock(&self.script.asked).push("speaking");
            Some(vec![teams_ui::Tile {
                name: "Ann Lee".into(),
                classes: vec!["ring".into()],
            }])
        }
        fn people(&mut self) -> Option<Vec<String>> {
            lock(&self.script.asked).push("people");
            Some(vec!["Ann Lee".into()])
        }
        fn timer_s(&mut self) -> Option<u32> {
            None
        }
        fn sharing(&mut self) -> bool {
            false
        }
        fn stop_with(&mut self, stop: Arc<AtomicBool>) {
            *lock(&self.script.stop) = Some(stop);
        }
    }

    impl Drop for ScriptedUi {
        fn drop(&mut self) {
            lock(&self.order).push("reader");
            if self.script.open_on_stop.load(Ordering::SeqCst) {
                self.gate.store(true, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
    }

    /// A mic that gives nothing until the test opens it, and says when it is let go.
    struct Gated {
        inner: capture::fake::Fake,
        open: Arc<AtomicBool>,
        order: Arc<Mutex<Vec<&'static str>>>,
    }

    impl capture::Source for Gated {
        fn poll(&mut self) -> capture::SourceHealth {
            self.inner.poll()
        }
        fn drain(&mut self, out: &mut Vec<capture::Chunk>) {
            if self.open.load(Ordering::SeqCst) {
                self.inner.drain(out);
            }
        }
        fn reopen(&mut self) -> capture::Result<()> {
            self.inner.reopen()
        }
    }

    impl Drop for Gated {
        fn drop(&mut self) {
            lock(&self.order).push("mic");
        }
    }

    /// A rig whose parts are captured from fake sources (the mic held until `open`) and whose
    /// Teams windows are `scripts`, one per part.
    struct Reading {
        rig: Rig,
        dir: tempfile::TempDir,
        scripts: Arc<Mutex<Vec<Arc<Script>>>>,
        open: Arc<AtomicBool>,
        order: Arc<Mutex<Vec<&'static str>>>,
        seen: Arc<Mutex<Vec<Arc<capture::fake::Seen>>>>,
    }

    impl Reading {
        /// `make` gives each part's script.
        fn new(rig: Rig, make: impl Fn() -> Arc<Script> + Send + Sync + 'static) -> Reading {
            use capture::fake::{sine, Fake};
            let dir = tempfile::tempdir().unwrap();
            let scripts: Arc<Mutex<Vec<Arc<Script>>>> = Arc::default();
            let order: Arc<Mutex<Vec<&'static str>>> = Arc::default();
            let open = Arc::new(AtomicBool::new(true));
            let seen: Arc<Mutex<Vec<Arc<capture::fake::Seen>>>> = Arc::default();
            let (o, ord, sn) = (open.clone(), order.clone(), seen.clone());
            rig.rec.set_capture(Capture {
                root: dir.path().into(),
                open: Box::new(move || {
                    let mic = Fake::live(sine(None, 0.0, 0.5, 48_000, 10.0, 0.5));
                    let remote = Fake::live(sine(None, 0.0, 0.5, 48_000, 10.0, 0.5));
                    lock(&sn).extend([mic.seen.clone(), remote.seen.clone()]);
                    Ok(capture::Sources {
                        mic: Box::new(Gated {
                            inner: mic,
                            open: o.clone(),
                            order: ord.clone(),
                        }),
                        remote: Box::new(remote),
                    })
                }),
                open_any: Box::new(|_| -> capture::Result<capture::Sources> {
                    panic!("a Teams call's part doesn't open the any-call sources")
                }),
            });
            let (sc, ord, gate) = (scripts.clone(), order.clone(), open.clone());
            rig.rec.set_teams_ui(Box::new(move || {
                let script = make();
                lock(&sc).push(script.clone());
                Some(Box::new(ScriptedUi {
                    script,
                    order: ord.clone(),
                    answered: 0,
                    gate: gate.clone(),
                }))
            }));
            Reading {
                rig,
                dir,
                scripts,
                open,
                order,
                seen,
            }
        }

        /// Records the call on now; answers the part's folder.
        fn record(&self) -> std::path::PathBuf {
            self.rig.rec.record_now(None).unwrap();
            let RecorderState::Recording { stamp, .. } = self.rig.rec.state() else {
                panic!("not recording: {:?}", self.rig.rec.state());
            };
            capture::work_dir(self.dir.path(), &stamp)
        }

        fn script(&self, part: usize) -> Arc<Script> {
            lock(&self.scripts)[part].clone()
        }

        /// Stops the part once its tracks drained; answers the mic's samples.
        fn stop(&self, work: &std::path::Path) -> Vec<i16> {
            capture::fake::until(|| {
                lock(&self.seen)
                    .iter()
                    .all(|s| s.done.load(Ordering::SeqCst))
            });
            self.rig.rec.stop();
            hound::WavReader::open(work.join("mic.wav"))
                .unwrap()
                .samples::<i16>()
                .map(|s| s.unwrap())
                .collect()
        }

        fn rig_mut(&mut self) -> &mut Rig {
            &mut self.rig
        }
    }

    /// A rig in a call (feature on), settings changed by `change`.
    fn in_call(change: impl FnOnce(&mut RecordingSettings)) -> Rig {
        let mut rig = Rig::at(TEN - 2);
        rig.settings(change);
        rig.run(1, false);
        rig.run(2, true);
        rig
    }

    #[test]
    fn reader_starts_with_a_part_only_when_a_setting_is_on() {
        use capture::fake::until;
        // Both off: no reader is even made.
        let mut r = Reading::new(
            in_call(|s| (s.follow_mute, s.read_names) = (false, false)),
            Script::new,
        );
        let work = r.record();
        assert!(lock(&r.scripts).is_empty(), "no reader");
        r.stop(&work);
        // Follow mute only: mute is read, nobody is named.
        r.rig_mut()
            .settings(|s| (s.follow_mute, s.read_names) = (true, false));
        let work = r.record();
        let script = r.script(0);
        until(|| script.asked("muted") > 0);
        std::thread::sleep(std::time::Duration::from_millis(400));
        r.stop(&work);
        assert_eq!((script.asked("people"), script.asked("speaking")), (0, 0));
        assert!(!work.join("people.json").exists());
        assert!(!work.join("speaking.jsonl").exists());
        // Read names only: names are read, mute is left alone.
        r.rig_mut().clock.fetch_add(2_000, Ordering::SeqCst);
        r.rig_mut()
            .settings(|s| (s.follow_mute, s.read_names) = (false, true));
        let work = r.record();
        let script = r.script(1);
        until(|| work.join("people.json").exists());
        r.stop(&work);
        assert_eq!(script.asked("muted"), 0);
        // The files stay in the part's work folder.
        assert!(work.starts_with(r.dir.path().join("recordings")));
        // Feature off: nothing is made.
        let before = lock(&r.scripts).len();
        r.rig.sink.on.store(false, Ordering::SeqCst);
        r.rig.rec.start_reader(
            &work,
            Arc::default(),
            Instant::now(),
            &RecordingSettings::default(),
        );
        assert_eq!(lock(&r.scripts).len(), before);
        assert!(lock(&r.rig.rec.reader).is_none());
    }

    #[test]
    fn reader_stops_before_the_part_closes() {
        let r = Reading::new(in_call(|_| {}), || {
            let s = Script::new();
            *lock(&s.title) = Some("Retro | Microsoft Teams".into());
            s
        });
        let work = r.record();
        r.script(0).muted.store(true, Ordering::SeqCst);
        capture::fake::until(|| r.script(0).asked("muted") > 0);
        r.stop(&work);
        // The reader was let go before the mic's source was; its mute span was closed on stop.
        assert_eq!(*lock(&r.order), ["reader", "mic"]);
        let mute = std::fs::read_to_string(work.join("mute.jsonl")).unwrap();
        assert_eq!(mute.lines().count(), 1, "{mute}");
        // Nothing holds the mic muted now.
        assert!(!r.rig.rec.mic_mute.load(Ordering::SeqCst));
        // The window's title is kept for later naming; the timer was never seen ticking.
        let call: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(work.join("call.json")).unwrap())
                .unwrap();
        assert_eq!(call["title"], "Retro | Microsoft Teams");
    }

    #[test]
    fn reader_mute_zeroes_the_mic_and_fails_open() {
        use capture::fake::until;
        let r = Reading::new(in_call(|_| {}), || {
            let s = Script::new();
            s.muted.store(true, Ordering::SeqCst);
            s
        });
        let rec = r.rig.rec.clone();
        // Teams shows the person muted: the mic is zeros.
        r.open.store(false, Ordering::SeqCst);
        let work = r.record();
        until(|| {
            rec.sync_mute();
            rec.mic_mute.load(Ordering::SeqCst)
        });
        r.open.store(true, Ordering::SeqCst);
        let mic = r.stop(&work);
        assert!(mic.len() >= 7_000, "{}", mic.len());
        assert!(mic.iter().all(|v| *v == 0));
        // The window answers muted once, then stalls: after 5 s the mic is let through.
        r.rig.clock.fetch_add(2_000, Ordering::SeqCst);
        lock(&r.seen).clear();
        r.open.store(false, Ordering::SeqCst);
        let work = r.record();
        let script = r.script(1);
        script.stall_after.store(1, Ordering::SeqCst);
        until(|| {
            rec.sync_mute();
            rec.mic_mute.load(Ordering::SeqCst)
        });
        let muted_at = Instant::now();
        // Still muted a little before the 5 s are up...
        std::thread::sleep(std::time::Duration::from_millis(1_500));
        rec.sync_mute();
        assert!(rec.mic_mute.load(Ordering::SeqCst), "held for 5 s");
        until(|| {
            rec.sync_mute();
            !rec.mic_mute.load(Ordering::SeqCst)
        });
        assert!(muted_at.elapsed() >= std::time::Duration::from_secs(3));
        r.open.store(true, Ordering::SeqCst);
        let mic = r.stop(&work);
        assert!(mic.iter().any(|v| *v != 0), "the mic is let through");
    }

    #[test]
    fn mic_stays_muted_until_the_part_is_closed() {
        let r = Reading::new(in_call(|_| {}), || {
            let s = Script::new();
            s.muted.store(true, Ordering::SeqCst);
            s.open_on_stop.store(true, Ordering::SeqCst);
            s
        });
        let rec = r.rig.rec.clone();
        // The watcher's tick, going on all the while.
        let ticking = Arc::new(AtomicBool::new(true));
        let tick = {
            let (rec, on) = (rec.clone(), ticking.clone());
            std::thread::spawn(move || {
                while on.load(Ordering::SeqCst) {
                    rec.sync_mute();
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            })
        };
        r.open.store(false, Ordering::SeqCst);
        let work = r.record();
        capture::fake::until(|| rec.mic_mute.load(Ordering::SeqCst));
        // Stop: the mic flows only once the reader is let go, and is still muted then.
        rec.stop();
        ticking.store(false, Ordering::SeqCst);
        tick.join().unwrap();
        let mic: Vec<i16> = hound::WavReader::open(work.join("mic.wav"))
            .unwrap()
            .samples::<i16>()
            .map(|s| s.unwrap())
            .collect();
        assert!(
            mic.len() >= 7_000,
            "the mic flowed during the stop: {}",
            mic.len()
        );
        assert!(mic.iter().all(|v| *v == 0), "unzeroed samples at stop");
        assert!(
            !rec.mic_mute.load(Ordering::SeqCst),
            "free again once closed"
        );
    }

    /// A rig in a call (live after the call) whose parts are captured from fake sources into
    /// `dir`, with meetings' folders under `dir/meetings` and speech from `script`. No final pass
    /// runs until the call ends (`rig.rec.call_ended(rig.now())`).
    fn speaking(
        script: &Arc<finish::testkit::Script>,
        log: &finish::testkit::Log,
    ) -> (Rig, tempfile::TempDir) {
        use capture::fake::{sine, Fake};
        let dir = tempfile::tempdir().unwrap();
        let rig = in_call(|s| s.live = Live::After);
        rig.rec.set_capture(Capture {
            root: dir.path().into(),
            open: Box::new(|| {
                Ok(capture::Sources {
                    mic: Box::new(Fake::live(sine(None, 0.0, 0.5, 48_000, 2.0, 0.5))),
                    remote: Box::new(Fake::live(sine(None, 0.0, 0.5, 48_000, 2.0, 0.5))),
                })
            }),
            open_any: Box::new(|_| Err("no devices in this test".into())),
        });
        *lock(&rig.sink.meetings) = Some(dir.path().join("meetings"));
        let (s, l) = (script.clone(), log.clone());
        rig.rec
            .set_transcriber(Box::new(move || finish::testkit::transcriber(&s, &l)));
        (rig, dir)
    }

    /// The parts told transcribed so far, and whether each pass worked.
    fn transcribed(rig: &Rig) -> Vec<(String, bool)> {
        lock(&rig.sink.emitted)
            .iter()
            .filter_map(|e| match e {
                RecorderEvent::Transcribed { stamp, ok, .. } => Some((stamp.clone(), *ok)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn final_pass_yields_to_a_new_recording() {
        use capture::fake::until;
        use finish::testkit::{count, part, said, utterances, Log, Script};
        let script = Arc::new(Script {
            delay: std::time::Duration::from_millis(150),
            ..Default::default()
        });
        *script.pieces.lock().unwrap() =
            (0..6).map(|i| said(&format!("Line number {i}."))).collect();
        let log = Log::default();
        let (rig, dir) = speaking(&script, &log);
        rig.rec.call_ended(rig.now());
        part(
            dir.path(),
            "2027-01-15_090000",
            &[],
            &utterances(6, 1.0, 1.0),
        );
        rig.rec
            .transcribe("2027-01-15_090000".into(), "sync".into());
        until(|| count(&log, "decode") >= 1);
        assert!(
            matches!(rig.rec.state(), RecorderState::Transcribing { ref stamp, .. } if stamp == "2027-01-15_090000"),
            "{:?}",
            rig.rec.state()
        );
        // A call starts and records: the pass waits between utterances.
        rig.rec.call_started(rig.now());
        rig.rec.record_now(None).unwrap();
        assert!(matches!(rig.rec.state(), RecorderState::Recording { .. }));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let paused = count(&log, "decode");
        std::thread::sleep(std::time::Duration::from_millis(900));
        assert_eq!(
            count(&log, "decode"),
            paused,
            "nothing decoded while a call records"
        );
        assert!(paused < 6, "{paused}");
        let (_, _, progress) = rig.rec.speech.current().unwrap();
        assert!(progress < 1.0, "{progress}");
        assert!(transcribed(&rig).is_empty());
        // The recording stops: the pass still waits while the call goes on.
        rig.rec.stop();
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert_eq!(count(&log, "decode"), paused, "nor while the call goes on");
        // The call ends: the pass goes on and ends; the new part's pass follows.
        rig.rec.call_ended(rig.now());
        until(|| transcribed(&rig).len() == 2);
        let first = &transcribed(&rig)[0];
        assert_eq!(first, &("2027-01-15_090000".to_string(), true));
        assert!(count(&log, "decode") >= 6);
        let segments = dir
            .path()
            .join("meetings/sync/recording/2027-01-15_090000/segments.json");
        let segments: Vec<finish::RecSegment> =
            serde_json::from_slice(&std::fs::read(segments).unwrap()).unwrap();
        assert_eq!(segments.len(), 6);
    }

    /// A pass transcribing while a Teams call is on carries the call, as idle does: the top bar's
    /// menu then offers Record this call, as the tray does, not Record next Teams call.
    #[test]
    fn transcribing_during_a_teams_call_carries_the_call() {
        use capture::fake::until;
        use finish::testkit::{count, part, said, utterances, Log, Script};
        let script = Arc::new(Script {
            delay: std::time::Duration::from_millis(150),
            ..Default::default()
        });
        *script.pieces.lock().unwrap() =
            (0..6).map(|i| said(&format!("Line number {i}."))).collect();
        let log = Log::default();
        let (rig, dir) = speaking(&script, &log);
        rig.rec.call_ended(rig.now());
        part(
            dir.path(),
            "2027-01-15_090000",
            &[],
            &utterances(6, 1.0, 1.0),
        );
        rig.rec
            .transcribe("2027-01-15_090000".into(), "sync".into());
        until(|| count(&log, "decode") >= 1);
        assert!(
            matches!(
                rig.rec.state(),
                RecorderState::Transcribing { call: None, .. }
            ),
            "{:?}",
            rig.rec.state()
        );
        rig.rec.call_started(rig.now());
        let call = lock(&rig.rec.inner).call.clone();
        assert!(call.is_some());
        let RecorderState::Transcribing { call: told, .. } = rig.rec.state() else {
            panic!("not transcribing: {:?}", rig.rec.state());
        };
        assert_eq!(told, call, "the call on now");
        // The call ends: the pass goes on and ends.
        rig.rec.call_ended(rig.now());
        until(|| transcribed(&rig).len() == 1);
    }

    #[test]
    fn failure_writes_transcribe_error_and_is_not_retried() {
        use capture::fake::until;
        use finish::testkit::{count, part, utterances, Log, Script};
        let script = Arc::new(Script {
            fail: true,
            ..Default::default()
        });
        let log = Log::default();
        let (rig, dir) = speaking(&script, &log);
        rig.rec.call_ended(rig.now());
        let speech = utterances(2, 1.0, 1.0);
        let work = part(dir.path(), "2027-01-15_090000", &speech, &speech);
        rig.rec
            .transcribe("2027-01-15_090000".into(), "sync".into());
        until(|| !transcribed(&rig).is_empty());
        assert_eq!(
            transcribed(&rig),
            [("2027-01-15_090000".to_string(), false)]
        );
        let error = lock(&rig.sink.emitted).iter().find_map(|e| match e {
            RecorderEvent::Transcribed { error, .. } => error.clone(),
            _ => None,
        });
        assert_eq!(error.unwrap().0, "speech_failed");
        let written = std::fs::read_to_string(work.join(capture::TRANSCRIBE_ERROR)).unwrap();
        assert!(written.starts_with("speech_failed: "), "{written}");
        // The audio stays for Retry; nothing tries again by itself.
        assert!(work.join("mic.wav").exists());
        let decodes = count(&log, "decode");
        assert_eq!(capture::recover(dir.path()), Vec::<PathBuf>::new());
        rig.rec
            .transcribe("2027-01-15_090000".into(), "sync".into());
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert_eq!(count(&log, "decode"), decodes);
        assert_eq!(transcribed(&rig).len(), 1);
        assert!(matches!(rig.rec.state(), RecorderState::Idle { .. }));
    }

    #[test]
    fn transcribed_event_emitted_once_per_part() {
        use capture::fake::until;
        use finish::testkit::{part, utterances, Log, Script};
        let (script, log) = (Arc::new(Script::default()), Log::default());
        let (rig, dir) = speaking(&script, &log);
        rig.rec.call_ended(rig.now());
        let speech = utterances(1, 1.0, 1.0);
        for stamp in ["2027-01-15_080000", "2027-01-15_090000"] {
            part(dir.path(), stamp, &speech, &speech);
        }
        for stamp in [
            "2027-01-15_080000",
            "2027-01-15_080000",
            "2027-01-15_090000",
            "2027-01-15_080000",
        ] {
            rig.rec.transcribe(stamp.into(), "sync".into());
        }
        until(|| transcribed(&rig).len() >= 2);
        // A part recorded and stopped here is transcribed too, once (when its call ends).
        rig.rec.call_started(rig.now());
        rig.rec.record_now(None).unwrap();
        let RecorderState::Recording { stamp, .. } = rig.rec.state() else {
            panic!("not recording: {:?}", rig.rec.state());
        };
        std::thread::sleep(std::time::Duration::from_millis(300));
        rig.rec.stop();
        rig.rec.call_ended(rig.now());
        until(|| transcribed(&rig).len() >= 3);
        rig.rec.transcribe(stamp.clone(), "sync".into());
        rig.rec
            .transcribe("2027-01-15_090000".into(), "sync".into());
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert_eq!(
            transcribed(&rig),
            [
                ("2027-01-15_080000".to_string(), true),
                ("2027-01-15_090000".to_string(), true),
                (stamp, true)
            ]
        );
    }

    #[test]
    fn closing_flag_cleared_after_a_panic() {
        let (_, rec, _) = recorder(TEN * 1000);
        rec.set_manual_mute(true);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _closing = Closing::hold(&rec);
            assert!(rec.closing.load(Ordering::SeqCst));
            panic!("session.stop panicked");
        }));
        assert!(caught.is_err());
        assert!(
            !rec.closing.load(Ordering::SeqCst),
            "the closing flag is let go"
        );
        // The mic follows the person's mute again.
        rec.set_manual_mute(false);
        assert!(!rec.mic_mute.load(Ordering::SeqCst));
    }

    /// A device that never opens (System Audio Recording not allowed).
    struct Closed;

    impl capture::Source for Closed {
        fn poll(&mut self) -> capture::SourceHealth {
            capture::SourceHealth::Reopen
        }
        fn drain(&mut self, _: &mut Vec<capture::Chunk>) {}
        fn reopen(&mut self) -> capture::Result<()> {
            Err("System Audio Recording isn't allowed".into())
        }
    }

    /// The problems told so far: track and reason.
    fn problems(rig: &Rig) -> Vec<(String, String)> {
        lock(&rig.sink.emitted)
            .iter()
            .filter_map(|e| match e {
                RecorderEvent::Problem { track, reason, .. } => {
                    Some((track.clone(), reason.clone()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_track_that_never_opened_is_a_problem_on_its_part() {
        use capture::fake::{sine, Fake};
        let dir = tempfile::tempdir().unwrap();
        let rig = in_call(|s| s.live = Live::After);
        rig.rec.set_capture(Capture {
            root: dir.path().into(),
            open: Box::new(|| {
                Ok(capture::Sources {
                    mic: Box::new(Fake::live(sine(None, 0.0, 0.5, 48_000, 2.0, 0.5))),
                    remote: Box::new(Closed),
                })
            }),
            open_any: Box::new(|_| Err("no devices in this test".into())),
        });
        rig.rec.record_now(None).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        rig.rec.stop();
        let problems = problems(&rig);
        assert_eq!(
            problems,
            [(
                "remote".to_string(),
                "its device didn't open: System Audio Recording isn't allowed".to_string()
            )]
        );
    }

    #[test]
    fn final_pass_waits_while_the_feature_is_off() {
        use capture::fake::until;
        use finish::testkit::{count, part, said, utterances, Log, Script};
        let script = Arc::new(Script {
            delay: std::time::Duration::from_millis(150),
            ..Default::default()
        });
        *script.pieces.lock().unwrap() =
            (0..6).map(|i| said(&format!("Line number {i}."))).collect();
        let log = Log::default();
        let (rig, dir) = speaking(&script, &log);
        rig.rec.call_ended(rig.now());
        part(
            dir.path(),
            "2027-01-15_090000",
            &[],
            &utterances(6, 1.0, 1.0),
        );
        rig.rec
            .transcribe("2027-01-15_090000".into(), "sync".into());
        until(|| count(&log, "decode") >= 1);
        // The feature goes off: the pass waits, its model let go.
        rig.sink.on.store(false, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(300));
        let paused = count(&log, "decode");
        std::thread::sleep(std::time::Duration::from_millis(900));
        assert_eq!(count(&log, "decode"), paused, "nothing decoded while off");
        assert!(paused < 6, "{paused}");
        assert_eq!(count(&log, "engine-"), 1, "the model is let go");
        assert!(transcribed(&rig).is_empty());
        // On again: it goes on and ends.
        rig.sink.on.store(true, Ordering::SeqCst);
        until(|| transcribed(&rig).len() == 1);
        assert_eq!(transcribed(&rig), [("2027-01-15_090000".to_string(), true)]);
    }

    #[test]
    fn no_final_pass_starts_while_a_call_is_on() {
        use capture::fake::until;
        use finish::testkit::{count, part, utterances, Log, Script};
        let (script, log) = (Arc::new(Script::default()), Log::default());
        let (rig, dir) = speaking(&script, &log);
        let speech = utterances(1, 1.0, 1.0);
        part(dir.path(), "2027-01-15_090000", &speech, &speech);
        rig.rec.record_now(None).unwrap();
        rig.rec
            .transcribe("2027-01-15_090000".into(), "sync".into());
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert!(rig.rec.speech.current().is_none(), "not started");
        assert_eq!(count(&log, "decode"), 0);
        // Stopped, its call still on: still nothing.
        rig.rec.stop();
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert_eq!(count(&log, "decode"), 0, "not while the call goes on");
        rig.rec.call_ended(rig.now());
        until(|| transcribed(&rig).len() == 2);
        assert_eq!(transcribed(&rig)[0].0, "2027-01-15_090000");
    }

    /// The probe counts the whole process's CPU, so it waits until no call is on (recorded or
    /// not), and runs after a pass once the call ended.
    #[test]
    fn the_live_probe_waits_until_no_call_is_on() {
        use capture::fake::until;
        use finish::testkit::{part, utterances, Log, Script};
        let (script, log) = (Arc::new(Script::default()), Log::default());
        let (rig, dir) = speaking(&script, &log);
        rig.settings(|s| {
            s.live = Live::Adaptive;
            s.live_capable = None;
        });
        let speech = utterances(1, 1.0, 1.0);
        part(dir.path(), "2027-01-15_080000", &speech, &speech);
        rig.rec
            .transcribe("2027-01-15_080000".into(), "sync".into());
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert!(transcribed(&rig).is_empty(), "no pass while a call is on");
        assert_eq!(lock(&rig.sink.settings).live_capable, None, "nor the probe");
        rig.rec.call_ended(rig.now());
        until(|| transcribed(&rig).len() == 1);
        until(|| lock(&rig.sink.settings).live_capable.is_some());
    }

    /// A computer probed before the mic's rule existed (`liveCapable` stored, `liveMic` not) is
    /// probed again after a pass, so the rule applies to it too.
    /// Adaptive and During both use the stored `liveMic`, so both probe for it after a pass
    /// (a fast CPU-only computer gets the live mic without Try it).
    #[test]
    fn the_live_probe_runs_again_for_the_mic() {
        use capture::fake::until;
        use finish::testkit::{part, utterances, Log, Script};
        for live in [Live::Adaptive, Live::During] {
            let (script, log) = (Arc::new(Script::default()), Log::default());
            let (rig, dir) = speaking(&script, &log);
            rig.settings(|s| {
                s.live = live;
                s.live_capable = Some(true);
                s.live_mic = None;
            });
            rig.rec.call_ended(rig.now());
            let speech = utterances(1, 1.0, 1.0);
            part(dir.path(), "2027-01-15_090000", &speech, &speech);
            rig.rec
                .transcribe("2027-01-15_090000".into(), "sync".into());
            until(|| lock(&rig.sink.settings).live_mic.is_some());
        }
    }

    #[test]
    fn a_panic_in_a_pass_fails_its_part_and_the_thread_goes_on() {
        use capture::fake::until;
        use finish::testkit::{part, utterances, Log, Script};
        let (script, log) = (Arc::new(Script::default()), Log::default());
        script
            .panic_once
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let (rig, dir) = speaking(&script, &log);
        rig.rec.call_ended(rig.now());
        let speech = utterances(1, 1.0, 1.0);
        let first = part(dir.path(), "2027-01-15_080000", &speech, &speech);
        part(dir.path(), "2027-01-15_090000", &speech, &speech);
        for stamp in ["2027-01-15_080000", "2027-01-15_090000"] {
            rig.rec.transcribe(stamp.into(), "sync".into());
        }
        until(|| transcribed(&rig).len() == 2);
        assert_eq!(
            transcribed(&rig),
            [
                ("2027-01-15_080000".to_string(), false),
                ("2027-01-15_090000".to_string(), true)
            ]
        );
        let written = std::fs::read_to_string(first.join(capture::TRANSCRIBE_ERROR)).unwrap();
        assert!(written.starts_with("speech_failed: "), "{written}");
        assert!(rig.rec.speech.current().is_none());
    }

    /// Only a track that holds nothing reports its device not opening: a good track whose last
    /// reopen failed as the call ended isn't a problem.
    #[test]
    fn a_failed_reopen_on_a_track_that_captured_is_no_problem() {
        let t = |samples, error: Option<&str>, open: Option<&str>| capture::TrackStats {
            name: "remote".into(),
            samples,
            error: error.map(String::from),
            open_error: open.map(String::from),
            ..Default::default()
        };
        assert_eq!(
            track_problem(&t(48_000, None, Some("Teams went away")), false),
            None
        );
        assert_eq!(track_problem(&t(48_000, None, None), false), None);
        assert_eq!(
            track_problem(&t(0, None, Some("not allowed")), false).as_deref(),
            Some("its device didn't open: not allowed")
        );
        assert_eq!(
            track_problem(&t(0, None, None), false).as_deref(),
            Some("nothing was captured")
        );
        assert_eq!(
            track_problem(
                &t(48_000, Some("couldn't write the audio: full"), None),
                false
            )
            .as_deref(),
            Some("couldn't write the audio: full")
        );
    }

    /// Record now's call audio is whatever the computer plays: with nothing playing the tap has
    /// nothing to give, which is silence, not a failure. A device that didn't open still is one.
    #[test]
    fn an_any_call_part_with_nothing_playing_is_no_problem() {
        let t = |samples, open: Option<&str>| capture::TrackStats {
            name: "remote".into(),
            samples,
            open_error: open.map(String::from),
            ..Default::default()
        };
        assert_eq!(track_problem(&t(0, None), true), None);
        assert_eq!(
            track_problem(&t(0, Some("not allowed")), true).as_deref(),
            Some("its device didn't open: not allowed")
        );
        // The microphone holding nothing is still a problem: it writes silence while no app has it.
        let mic = capture::TrackStats {
            name: "mic".into(),
            ..Default::default()
        };
        assert_eq!(
            track_problem(&mic, true).as_deref(),
            Some("nothing was captured")
        );
    }

    /// A part whose files are gone fails at once (`recording_failed`) instead of staying
    /// `transcribing`.
    #[test]
    fn a_part_whose_files_are_gone_fails() {
        use capture::fake::until;
        use finish::testkit::{Log, Script};
        let (script, log) = (Arc::new(Script::default()), Log::default());
        let (rig, _dir) = speaking(&script, &log);
        rig.rec.call_ended(rig.now());
        rig.rec
            .transcribe("2027-01-15_090000".into(), "sync".into());
        until(|| transcribed(&rig).len() == 1);
        let error = lock(&rig.sink.emitted).iter().find_map(|e| match e {
            RecorderEvent::Transcribed { error, .. } => error.clone(),
            _ => None,
        });
        assert_eq!(
            error,
            Some((
                "recording_failed".to_string(),
                "The recording's files are gone.".to_string()
            ))
        );
    }

    /// Record waits for the start's recovery of a crash's parts (a short while), then refuses.
    #[test]
    fn record_waits_for_the_start_recovery() {
        let (_sink, rec, _clock) = testkit::recorder(0);
        rec.recovering();
        let waiting = rec.clone();
        let t0 = std::time::Instant::now();
        let done = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            waiting.recovered();
        });
        rec.record_now(None).unwrap();
        assert!(
            t0.elapsed() >= std::time::Duration::from_millis(300),
            "it waited"
        );
        done.join().unwrap();
        rec.stop();
        rec.recovering();
        assert!(!rec.recovery_done(), "the tray refuses at once");
        let t0 = std::time::Instant::now();
        let e = rec.record_now(None).unwrap_err();
        assert_eq!(
            e.message,
            "Recording is getting ready. Try again in a moment."
        );
        assert!(t0.elapsed() >= RECOVERY_WAIT, "a short wait, not a hang");
        // Join & record's check before Teams opens (`setup::act`, the popup) refuses too.
        assert_eq!(rec.check_ready().unwrap_err().message, e.message);
    }

    /// Retry clears the part's error and its count of passes that never ended, and transcribes
    /// it.
    #[test]
    fn retry_clears_the_error_and_the_attempts() {
        use capture::fake::until;
        use finish::testkit::{count, part, utterances, Log, Script};
        let script = Arc::new(Script {
            delay: std::time::Duration::from_millis(300),
            ..Default::default()
        });
        let log = Log::default();
        let (rig, dir) = speaking(&script, &log);
        rig.rec.call_ended(rig.now());
        let speech = utterances(1, 1.0, 1.0);
        let work = part(dir.path(), "2027-01-15_090000", &speech, &speech);
        std::fs::write(work.join(finish::ATTEMPT), "2\n").unwrap();
        finish::fail(&work, &finish::crashed());
        std::fs::write(work.join(finish::ATTEMPT), "2\n").unwrap();
        rig.rec
            .retry("2027-01-15_090000".into(), "sync".into())
            .unwrap();
        until(|| count(&log, "decode") >= 1);
        assert_eq!(finish::attempts(&work), 1, "counted from zero again");
        until(|| transcribed(&rig).len() == 1);
        assert_eq!(transcribed(&rig), [("2027-01-15_090000".to_string(), true)]);
        assert!(!work.join(capture::TRANSCRIBE_ERROR).exists());
        assert!(!work.join(finish::ATTEMPT).exists());
    }

    /// An hour after the "Weekly sync" began: no calendar meeting is on.
    const FREE: i64 = TEN + 3600;

    /// The apps other than Connect holding the mic, as the test sets them.
    fn mic_holders(rig: &Rig) -> Arc<Mutex<Vec<Option<String>>>> {
        let holders: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
        let read = holders.clone();
        rig.rec.set_mic_apps(Box::new(move || lock(&read).clone()));
        holders
    }

    fn zoom() -> Vec<Option<String>> {
        vec![Some("Zoom".into())]
    }

    #[test]
    fn record_any_starts_at_once_into_a_new_call_meeting() {
        let rig = Rig::at(FREE);
        rig.rec.record_any(None).unwrap();
        let part = stamp(FREE);
        assert_eq!(
            rig.told(),
            [RecorderEvent::Started {
                stamp: part.clone(),
                meeting_id: format!("call:{part}"),
            }]
        );
        assert_eq!(rig.part_by(), Some(ArmBy::Any));
        // The snapshot says it is an any-call part: the window names the call, not Teams.
        assert!(matches!(
            rig.rec.state(),
            RecorderState::Recording {
                since: FREE,
                by: ArmBy::Any,
                ..
            }
        ));
        // Its meeting is made for it, with the part's stamp, and titled "Call · 11:00".
        assert_eq!(*lock(&rig.sink.adhoc), [part]);
        assert_eq!(*lock(&rig.sink.labels), ["Call"]);
        // No Teams call is made up for it.
        assert!(lock(&rig.rec.inner).call.is_none());
        assert!(lock(&rig.rec.inner).meeting.is_none());
    }

    #[test]
    fn record_any_names_the_one_app_holding_the_mic() {
        let rig = Rig::at(FREE);
        let holders = mic_holders(&rig);
        for apps in [
            zoom(),
            vec![Some("Zoom".into()), Some("Slack".into())],
            vec![None],
            vec![],
        ] {
            *lock(&holders) = apps;
            rig.rec.record_any(None).unwrap();
            rig.rec.stop();
            rig.clock.fetch_add(60_000, Ordering::SeqCst);
        }
        assert_eq!(
            *lock(&rig.sink.labels),
            ["Zoom call", "Call", "Call", "Call"]
        );
        // Each Record now with no meeting on makes a meeting of its own.
        assert_eq!(lock(&rig.sink.adhoc).len(), 4);
    }

    #[test]
    fn record_any_joins_the_calendar_meeting_on_now() {
        let rig = Rig::at(FREE);
        // A meeting with no Teams link (a room, another app's call) that began 5 minutes ago.
        let mut standup = event("standup", "Stand-up", FREE - 5 * 60, 15);
        standup.data.as_object_mut().unwrap().remove("joinUrl");
        lock(&rig.sink.events).push(standup);
        assert!(
            rig.sink.events_now(FREE).iter().all(|e| e.id != "standup"),
            "not a Teams meeting"
        );
        rig.rec.record_any(None).unwrap();
        assert_eq!(
            Rig::started(&rig.told()),
            [(stamp(FREE), "standup".to_string())]
        );
        assert!(lock(&rig.sink.adhoc).is_empty());
        // A meeting the caller names is the one recorded into.
        rig.rec.stop();
        rig.clock.fetch_add(2_000, Ordering::SeqCst);
        rig.rec.record_any(Some("other".into())).unwrap();
        assert_eq!(
            Rig::started(&rig.told()),
            [(stamp(FREE + 2), "other".to_string())]
        );
    }

    /// Record now after a meeting has ended makes a new call, even within 30 minutes of the
    /// meeting's start: that window is for a Teams call joined late, and Record now isn't one.
    /// Sync 10:00–10:15, Record now at 10:27.
    #[test]
    fn record_any_after_the_meeting_ended_makes_a_new_call() {
        let rig = Rig::at(TEN + 27 * 60);
        let mut sync = event("sync", "Sync", TEN, 15);
        sync.data.as_object_mut().unwrap().remove("joinUrl");
        *lock(&rig.sink.events) = vec![sync];
        rig.rec.record_any(None).unwrap();
        assert_eq!(lock(&rig.sink.adhoc).len(), 1);
        assert_ne!(Rig::started(&rig.told())[0].1, "sync");
    }

    /// Stop, then Record now again late in a meeting: the new part joins the meeting the last one
    /// did while that is still on, not the next one starting within 10 minutes. A 14:00–14:30 (no
    /// Teams link), B 14:30–15:00.
    #[test]
    fn record_any_again_keeps_the_meeting_still_on() {
        const TWO: i64 = TEN + 4 * 3600;
        let rig = Rig::at(TWO + 60);
        let mut a = event("a", "Partner call", TWO, 30);
        a.data.as_object_mut().unwrap().remove("joinUrl");
        *lock(&rig.sink.events) = vec![a, event("b", "Design review", TWO + 30 * 60, 30)];
        rig.rec.record_any(None).unwrap();
        rig.set_clock(TWO + 21 * 60);
        rig.rec.stop();
        rig.set_clock(TWO + 22 * 60);
        rig.rec.record_any(None).unwrap();
        let into: Vec<String> = Rig::started(&rig.told())
            .into_iter()
            .map(|(_, m)| m)
            .collect();
        assert_eq!(into, ["a", "a"]);
        // Once A has ended, the calendar picks again: B.
        rig.rec.stop();
        rig.set_clock(TWO + 30 * 60);
        rig.rec.record_any(None).unwrap();
        assert_eq!(Rig::started(&rig.told())[0].1, "b");
        assert!(lock(&rig.sink.adhoc).is_empty());
    }

    #[test]
    fn record_any_with_a_teams_call_on_records_that_call() {
        let r = Reading::new(in_call(|_| {}), Script::new);
        r.rig.told();
        r.rig.rec.record_any(None).unwrap();
        assert_eq!(r.rig.part_by(), Some(ArmBy::Record));
        assert_eq!(
            Rig::started(&r.rig.told()),
            [(stamp(r.rig.now()), "sync".to_string())]
        );
        assert_eq!(lock(&r.scripts).len(), 1, "the window reader started");
        assert!(lock(&r.rig.sink.labels).is_empty());
        let RecorderState::Recording { stamp, by, .. } = r.rig.rec.state() else {
            panic!("not recording: {:?}", r.rig.rec.state());
        };
        assert_eq!(by, ArmBy::Record, "a Teams call's part");
        r.stop(&capture::work_dir(r.dir.path(), &stamp));
    }

    #[test]
    fn teams_call_ending_leaves_an_any_part_recording() {
        let mut rig = Rig::at(FREE);
        rig.rec.record_any(None).unwrap();
        let any = Rig::started(&rig.told());
        // A Teams call starts and ends while it records: it isn't offered, and the part goes on.
        rig.run(1, false);
        assert!(!rig.rec.in_call());
        rig.run(5, true);
        assert!(rig.rec.in_call(), "the tray hears the call is on");
        rig.run(13, false);
        assert!(!rig.rec.in_call());
        let told = rig.told();
        assert!(
            matches!(
                &told[..],
                [
                    RecorderEvent::CallStarted(_),
                    RecorderEvent::CallEnded {
                        recording: false,
                        ..
                    }
                ]
            ),
            "{told:?}"
        );
        assert!(rig.rec.recording());
        assert_eq!(rig.part_by(), Some(ArmBy::Any));
        // Once it stops, the next Teams call records into a meeting of its own.
        rig.rec.stop();
        rig.told();
        rig.run(1, true);
        rig.rec.record_now(None).unwrap();
        let call = lock(&rig.rec.inner).call.clone().unwrap();
        let next = Rig::started(&rig.told());
        assert_eq!(next, [(stamp(rig.now()), format!("call:{}", call.stamp))]);
        assert_ne!(next[0].1, any[0].1);
        assert_eq!(*lock(&rig.sink.labels), ["Call", TEAMS_CALL]);
        // Record now's meeting is marked as no Teams call; the Teams call's isn't.
        assert_eq!(*lock(&rig.sink.adhoc_by), [ArmBy::Any, ArmBy::Record]);
    }

    #[test]
    fn any_part_stops_60s_after_the_mic_is_let_go() {
        let rig = Rig::at(FREE);
        let holders = mic_holders(&rig);
        *lock(&holders) = zoom();
        rig.rec.record_any(None).unwrap();
        let (stamp, meeting_id) = Rig::started(&rig.told()).remove(0);
        for t in FREE..FREE + 10 {
            rig.rec.any_tick(t);
        }
        lock(&holders).clear();
        for t in FREE + 10..=FREE + 69 {
            rig.rec.any_tick(t);
        }
        assert!(rig.rec.recording(), "59 s after the mic was let go");
        assert!(rig.told().is_empty());
        rig.rec.any_tick(FREE + 70);
        assert!(!rig.rec.recording());
        assert_eq!(
            rig.told(),
            [RecorderEvent::Stopped {
                stamp,
                meeting_id,
                reason: StopReason::CallEnded,
                since: FREE,
                at: FREE + 10,
            }]
        );
    }

    /// A stamp is local time, which repeats in the hour a clock goes back: a part never takes a
    /// stamp whose folder is there, so deleting one part can't take another's audio.
    #[test]
    fn a_part_never_takes_a_stamp_whose_folder_is_there() {
        let dir = tempfile::tempdir().unwrap();
        let rig = Rig::at(FREE);
        rig.rec.set_capture(Capture {
            root: dir.path().into(),
            open: Box::new(|| Err("no devices in this test".into())),
            open_any: Box::new(|_| Err("no devices in this test".into())),
        });
        std::fs::create_dir_all(capture::work_dir(dir.path(), &stamp(FREE))).unwrap();
        rig.rec.record_any(None).unwrap();
        let started = Rig::started(&rig.told());
        assert_eq!(started[0].0, stamp(FREE + 1));
    }

    #[test]
    fn any_part_without_a_mic_holder_never_stops_by_itself() {
        // Record now before anyone joins: nothing has held the mic yet.
        let rig = Rig::at(FREE);
        mic_holders(&rig);
        rig.rec.record_any(None).unwrap();
        for t in FREE..=FREE + 3600 {
            rig.rec.any_tick(t);
        }
        assert!(rig.rec.recording());
    }

    /// Record now with no other app on the mic: a meeting in the room. An app taking the mic and
    /// letting it go meanwhile doesn't end it; only Stop does.
    #[test]
    fn record_now_with_no_app_on_the_mic_records_the_room_until_stopped() {
        let rig = Rig::at(FREE);
        let holders = mic_holders(&rig);
        rig.rec.record_any(None).unwrap();
        let (stamp, meeting_id) = Rig::started(&rig.told()).remove(0);
        for t in FREE..FREE + 300 {
            rig.rec.any_tick(t);
        }
        // Another app holds the mic for ten minutes, then lets it go.
        *lock(&holders) = zoom();
        for t in FREE + 300..FREE + 900 {
            rig.rec.any_tick(t);
        }
        lock(&holders).clear();
        for t in FREE + 900..FREE + 3600 {
            rig.rec.any_tick(t);
        }
        assert!(
            rig.rec.recording(),
            "the room's part ends only when stopped"
        );
        assert!(rig.told().is_empty());
        rig.rec.stop();
        assert!(matches!(
            &rig.told()[..],
            [RecorderEvent::Stopped { stamp: s, meeting_id: m, reason: StopReason::User, .. }]
                if *s == stamp && *m == meeting_id
        ));
    }

    #[test]
    fn any_part_keeps_going_when_the_mic_comes_back() {
        let mut rig = Rig::at(FREE);
        let holders = mic_holders(&rig);
        *lock(&holders) = zoom();
        rig.rec.record_any(None).unwrap();
        let (stamp, _) = Rig::started(&rig.told()).remove(0);
        // The watcher's steps: let go for 30 s, then held again.
        lock(&holders).clear();
        rig.run(30, false);
        *lock(&holders) = zoom();
        rig.run(40, false);
        assert_eq!(rig.now(), FREE + 70);
        assert!(rig.rec.recording());
        // Let go again: the 60 s count from then.
        lock(&holders).clear();
        rig.run(60, false);
        assert!(rig.rec.recording());
        rig.run(1, false);
        let told = rig.told();
        assert!(
            matches!(
                &told[..],
                [RecorderEvent::Stopped { stamp: s, reason: StopReason::CallEnded, at, .. }]
                    if *s == stamp && *at == FREE + 71
            ),
            "{told:?}"
        );
    }

    #[test]
    fn record_any_refuses_like_record() {
        let rig = Rig::at(FREE);
        rig.sink.on.store(false, Ordering::SeqCst);
        assert_eq!(rig.rec.record_any(None).unwrap_err().code, "recording_off");
        rig.sink.on.store(true, Ordering::SeqCst);
        rig.rec.record_any(None).unwrap();
        assert_eq!(rig.rec.record_any(None).unwrap_err().code, "busy");
        rig.rec.quit();
        assert_eq!(rig.rec.record_any(None).unwrap_err().code, "quitting");
    }

    #[test]
    fn any_part_opens_open_any_and_no_reader() {
        use capture::fake::{sine, until, Fake, Seen};
        let dir = tempfile::tempdir().unwrap();
        let rig = Rig::at(FREE);
        let seen: Arc<Mutex<Vec<Arc<Seen>>>> = Arc::default();
        let opened = seen.clone();
        rig.rec.set_capture(Capture {
            root: dir.path().into(),
            open: Box::new(|| -> capture::Result<capture::Sources> {
                panic!("an any-call part doesn't open Teams' sources")
            }),
            open_any: Box::new(move |room: bool| {
                // Nobody else holds the mic in this test: the room is recorded.
                assert!(room, "opened as a call's");
                let mic = Fake::live(sine(None, 0.0, 0.5, 48_000, 10.0, 0.5));
                let remote = Fake::live(sine(None, 0.0, 0.5, 48_000, 10.0, 0.5));
                lock(&opened).extend([mic.seen.clone(), remote.seen.clone()]);
                Ok(capture::Sources {
                    mic: Box::new(mic),
                    remote: Box::new(remote),
                })
            }),
        });
        // A window reader is there to be made: one started by mistake would run.
        let made = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = made.clone();
        rig.rec.set_teams_ui(Box::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
            Some(Box::new(ScriptedUi {
                script: Script::new(),
                order: Arc::default(),
                answered: 0,
                gate: Arc::default(),
            }))
        }));
        rig.rec.record_any(None).unwrap();
        let RecorderState::Recording { stamp, .. } = rig.rec.state() else {
            panic!("not recording: {:?}", rig.rec.state());
        };
        until(|| lock(&seen).iter().all(|s| s.done.load(Ordering::SeqCst)));
        // While it records: no window reader runs.
        assert!(lock(&rig.rec.reader).is_none());
        rig.rec.stop();
        let work = capture::work_dir(dir.path(), &stamp);
        for track in ["mic.wav", "remote.wav"] {
            let samples = hound::WavReader::open(work.join(track)).unwrap().len();
            assert!(samples >= 7_000, "{track}: {samples}");
        }
        assert_eq!(made.load(Ordering::SeqCst), 0, "no window reader is made");
    }

    /// Teams' call window as a test shows it: its title (`None`: no window to read) and its
    /// timer; its tiles name Kim Park.
    type Shown = Arc<Mutex<(Option<String>, Option<u32>)>>;

    fn window(rig: &Rig) -> Shown {
        let shown: Shown = Arc::default();
        let read = shown.clone();
        rig.rec.set_teams_ui(Box::new(move || {
            let clock = teams_ui::fake::FakeClock::new();
            let mut ui = teams_ui::fake::FakeUi::new(&clock);
            let (title, timer) = (read.clone(), read.clone());
            ui.locate = Box::new(move |_| {
                lock(&title)
                    .0
                    .clone()
                    .map(|t| teams_ui::CallWindow { title: Some(t) })
            });
            ui.timer_s = Box::new(move |_| lock(&timer).1);
            ui.people = Box::new(|_| Some(vec!["Kim Park".into()]));
            Some(Box::new(ui))
        }));
        shown
    }

    fn show(shown: &Shown, title: Option<&str>, timer: Option<u32>) {
        *lock(shown) = (title.map(String::from), timer);
    }

    fn the_call(rig: &Rig) -> CallInfo {
        lock(&rig.rec.inner).call.clone().expect("a call is on")
    }

    /// TC-038's way: a call at a meeting's time is the meeting's only when its window names it.
    #[test]
    fn the_call_window_title_tells_which_call_it_is() {
        let mut rig = Rig::at(TEN - 2);
        let shown = window(&rig);
        show(&shown, Some("Weekly sync | Microsoft Teams"), None);
        rig.run(1, false);
        rig.run(2, true);
        assert_eq!(the_call(&rig).meeting_id.as_deref(), Some("sync"));
        assert!(lock(&rig.rec.inner).known);
        // Named: Record asks nothing.
        assert_eq!(rig.rec.record_pick(true, RecordInto::Pick).unwrap(), None);
        assert!(matches!(
            rig.rec.state(),
            RecorderState::Recording { meeting_id, .. } if meeting_id == "sync"
        ));
        rig.run(13, false);
        // Another call at the meeting's time: one of its own, named after its window.
        show(&shown, Some("Sam Roe, Kim Park | Microsoft Teams"), None);
        rig.run(2, true);
        let call = the_call(&rig);
        assert_eq!(call.meeting_id, None);
        assert_eq!(call.title.as_deref(), Some("Sam Roe, Kim Park"));
        assert_eq!(call.people, ["Kim Park"]);
        rig.run(13, false);
        // A window that can't be read: by its time, as before, and not known.
        show(&shown, None, None);
        rig.run(2, true);
        assert_eq!(the_call(&rig).meeting_id.as_deref(), Some("sync"));
        assert!(!lock(&rig.rec.inner).known);
    }

    /// Record from a meeting's page waits for that meeting's call: taken by the call its time
    /// matches, whatever the window's title.
    #[test]
    fn record_waiting_for_a_meeting_takes_its_call_whatever_the_title() {
        let mut rig = Rig::at(TEN - 60);
        let shown = window(&rig);
        show(&shown, Some("Meeting in General | Microsoft Teams"), None);
        rig.rec.record_now(Some("sync".into())).unwrap();
        rig.run(1, false);
        rig.run(2, true);
        assert_eq!(the_call(&rig).meeting_id.as_deref(), Some("sync"));
        assert!(matches!(
            rig.rec.state(),
            RecorderState::Recording { meeting_id, .. } if meeting_id == "sync"
        ));
    }

    #[test]
    fn a_rejoin_is_the_same_call_unless_the_window_shows_another() {
        let mut rig = Rig::at(TEN - 2);
        let shown = window(&rig);
        show(&shown, Some("Weekly sync | Microsoft Teams"), None);
        rig.run(1, false);
        rig.run(2, true);
        rig.rec.record_now(None).unwrap();
        let call = the_call(&rig).stamp;
        // Dropped for 5 s, back in the same meeting: one call, one part.
        rig.run(5, false);
        rig.run(2, true);
        // Back with Teams showing a chat over the call (its compact view): the same.
        rig.run(5, false);
        show(&shown, Some("Chat | Anna Koval | Microsoft Teams"), None);
        rig.run(2, true);
        // Another title, but a timer saying the call began before Teams let go: the same.
        rig.run(5, false);
        show(&shown, Some("Anna Koval | Microsoft Teams"), Some(600));
        rig.run(2, true);
        assert!(rig.rec.recording());
        assert_eq!(the_call(&rig).stamp, call);
        rig.told();
        // Another call taken 8 s after Teams let go: the recording ends at the release, and the
        // next call is one of its own.
        let released = rig.now() + 1;
        rig.run(8, false);
        show(&shown, Some("Sam Roe | Microsoft Teams"), Some(3));
        rig.run(1, true);
        let told = rig.told();
        assert!(
            told.iter().any(|e| matches!(e,
                RecorderEvent::Stopped { reason: StopReason::CallEnded, at, .. } if *at == released)),
            "{told:?}"
        );
        assert!(!rig.rec.recording());
        let next = the_call(&rig);
        assert_ne!(next.stamp, call);
        assert_eq!(next.title.as_deref(), Some("Sam Roe"));
        assert_eq!(next.meeting_id, None);
    }

    #[test]
    fn a_window_moved_to_another_call_ends_the_part_when_that_one_began() {
        let mut rig = Rig::at(TEN - 2);
        let shown = window(&rig);
        show(&shown, Some("Weekly sync | Microsoft Teams"), None);
        rig.run(1, false);
        rig.run(2, true);
        rig.rec.record_now(None).unwrap();
        // The part's window reader, its facts set by the test.
        let wiring = teams_ui::Wiring::default();
        *lock(&rig.rec.reader) = Some(super::Reading {
            wiring: wiring.clone(),
            handle: std::thread::spawn(|| {}),
        });
        let facts = |title: &str, timer: u32| {
            *lock(&wiring.call) = teams_ui::CallFacts {
                title: Some(title.into()),
                timer: Some((timer, Instant::now())),
            };
        };
        rig.run(300, true);
        // Teams' compact view: Teams' page, the call's timer. Goes on.
        facts("Chat | Anna Koval | Microsoft Teams", 300);
        rig.run(2, true);
        // Another name, but the timer of a call that began before the part: goes on.
        facts("Anna Koval | Microsoft Teams", 303);
        rig.run(2, true);
        assert!(rig.rec.recording());
        rig.told();
        // A call that began 2 minutes ago, named otherwise: the part ended then, and it starts.
        show(&shown, Some("Sam Roe | Microsoft Teams"), None);
        facts("Sam Roe | Microsoft Teams", 120);
        rig.run(1, true);
        let began = rig.now() - 120;
        let told = rig.told();
        assert!(
            told.iter().any(|e| matches!(e,
                RecorderEvent::Stopped { reason: StopReason::CallEnded, at, .. } if (*at - began).abs() <= 1)),
            "{told:?}"
        );
        assert_eq!(the_call(&rig).title.as_deref(), Some("Sam Roe"));
        assert!(!rig.rec.recording());
    }

    #[test]
    fn record_now_asks_while_a_meeting_is_on_and_it_cant_tell() {
        // No Teams call; Zoom holds the mic; "Weekly sync" (10:00–10:30) is on.
        let rig = Rig::at(TEN + 5 * 60);
        *lock(&mic_holders(&rig)) = zoom();
        let choose = rig
            .rec
            .record_pick(true, RecordInto::Pick)
            .unwrap()
            .expect("asks");
        assert_eq!(choose.call, "Zoom call");
        let ids: Vec<&str> = choose.meetings.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["sync"]);
        assert!(!rig.rec.recording(), "nothing started");
        crate::plugins::testkit::contract_fixture(
            "recording-choose.json",
            &serde_json::json!({"recorder": rig.rec.state(), "choose": choose}),
        );
        // A new call, picked: a meeting of its own.
        assert_eq!(
            rig.rec.record_pick(true, RecordInto::NewCall).unwrap(),
            None
        );
        assert_eq!(*lock(&rig.sink.labels), ["Zoom call"]);
        rig.rec.stop();
        // The meeting, picked: into it.
        rig.clock.fetch_add(1000, Ordering::SeqCst);
        let picked = RecordInto::Meeting("sync".into());
        assert_eq!(rig.rec.record_pick(true, picked).unwrap(), None);
        assert!(matches!(
            rig.rec.state(),
            RecorderState::Recording { meeting_id, by: ArmBy::Any, .. } if meeting_id == "sync"
        ));
        rig.rec.stop();
        // Record (not now) with no call on: arms the next call, asking nothing.
        assert_eq!(rig.rec.record_pick(false, RecordInto::Pick).unwrap(), None);
        assert!(matches!(rig.rec.state(), RecorderState::Armed(_)));
        rig.rec.cancel();
        // No meeting on: a new call at once, as before.
        rig.set_clock(FREE);
        assert_eq!(rig.rec.record_pick(true, RecordInto::Pick).unwrap(), None);
        assert!(rig.rec.recording());
    }

    #[test]
    fn record_during_a_teams_call_reads_its_window_when_it_isnt_named() {
        let mut rig = Rig::at(TEN - 2);
        let shown = window(&rig);
        // Not read at its start, nor now, with "Weekly sync" on: asks.
        rig.run(1, false);
        rig.run(2, true);
        let choose = rig
            .rec
            .record_pick(false, RecordInto::Pick)
            .unwrap()
            .expect("asks");
        assert_eq!(choose.call, TEAMS_CALL);
        assert_eq!(choose.meetings[0].id, "sync");
        assert!(!rig.rec.recording());
        // Readable now, naming another call: a call of its own, named after its window.
        show(&shown, Some("Sam Roe | Microsoft Teams"), None);
        assert_eq!(rig.rec.record_pick(false, RecordInto::Pick).unwrap(), None);
        let own = format!("call:{}", stamp(TEN));
        assert!(matches!(
            rig.rec.state(),
            RecorderState::Recording { meeting_id, .. } if meeting_id == own
        ));
        assert_eq!(the_call(&rig).title.as_deref(), Some("Sam Roe"));
        rig.rec.stop();
        // Known now: Record again asks nothing, into the same meeting.
        show(&shown, None, None);
        rig.clock.fetch_add(1000, Ordering::SeqCst);
        assert_eq!(rig.rec.record_pick(true, RecordInto::Pick).unwrap(), None);
        assert!(matches!(
            rig.rec.state(),
            RecorderState::Recording { meeting_id, .. } if meeting_id == own
        ));
        rig.rec.stop();
        // A new call, picked during a meeting's call: its own meeting, not the meeting's.
        rig.run(13, false);
        rig.run(2, true);
        assert_eq!(the_call(&rig).meeting_id.as_deref(), Some("sync"));
        assert_eq!(
            rig.rec.record_pick(false, RecordInto::NewCall).unwrap(),
            None
        );
        let call = the_call(&rig);
        assert_eq!(call.meeting_id, None);
        assert!(matches!(
            rig.rec.state(),
            RecorderState::Recording { meeting_id, .. } if meeting_id == format!("call:{}", call.stamp)
        ));
    }

    /// Join & record's call is its meeting's: Record during it asks nothing.
    #[test]
    fn join_and_record_knows_its_call() {
        let mut rig = Rig::at(TEN - 60);
        window(&rig);
        rig.rec.join_record("sync".into()).unwrap();
        rig.run(2, true);
        assert_eq!(the_call(&rig).meeting_id.as_deref(), Some("sync"));
        assert!(lock(&rig.rec.inner).known);
    }
}
