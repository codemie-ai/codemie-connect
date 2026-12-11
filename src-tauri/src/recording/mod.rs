//! Meeting recording's core (spec §2, §3): Teams call detection, arms, matching a call to a calendar
//! meeting, ad-hoc meetings, and the recorder's state for the snapshot and plugins. Nothing here
//! runs unless a plugin turned the `recording` feature on (`RecorderSink::active`); a recording
//! going when it turns off finishes normally.
//!
//! The watcher (`watch`) asks the detector once a second, with no lock held, and tells the
//! [`Recorder`] when a call starts or ends. Recording starts only from the person's choice, and
//! always by taking an arm ([`Arms`]): one written before the call (Record, Join & record), or
//! written and taken at once (Record during the call, the calendar's "Always" setting); otherwise
//! the call is only offered ([`RecorderEvent::Offer`]). Other calls are never recorded by
//! themselves: their "Always" is Ask (spec §3). Stop ends the part
//! being recorded, and nothing starts again by itself until that call ends; Record again makes a
//! new part of the same meeting. One recording at a time.
//!
//! Lock order: the recorder's turn, then whatever its sink takes (`Core`'s meeting lock and
//! repository). `Core` reads the state ([`Recorder::state`]) without the turn and never calls the
//! recorder while holding its own locks.
pub mod arms;
pub mod capture;
pub mod detect;
pub mod live;
pub mod matching;
#[allow(dead_code)] // Settings › Recording and Health show it (a later task).
pub mod permissions;
pub mod settings;
pub mod speech;
pub mod teams_ui;
pub mod voices;
pub mod watch;

/// Where a recorder gets the Teams window reader (a test gives a fake one). Without a platform
/// reader, or in tests, there is none.
pub type UiMaker = Box<dyn Fn() -> Option<Box<dyn teams_ui::TeamsUi>> + Send + Sync>;

pub use arms::{Arm, ArmBy, Arms};
pub use matching::{meeting_for_call, Match};
pub use settings::RecordingSettings;

use crate::workspace::models::{Record, Result, WorkspaceError};
use serde::Serialize;
use settings::{Live, When};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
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
    #[allow(dead_code)] // Paused by capture and speech (later tasks).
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
    Recording {
        stamp: String,
        meeting_id: String,
        since: i64,
        live: LiveState,
    },
    #[allow(dead_code)] // Speech (a later task).
    Transcribing {
        stamp: String,
        meeting_id: String,
        progress: f32,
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
    #[allow(dead_code)] // Speech (a later task).
    Transcribed {
        stamp: String,
        ok: bool,
    },
    /// A track of part `stamp` (`mic`, `remote`, or `both`) wasn't captured, for `reason`.
    Problem {
        stamp: String,
        track: String,
        reason: String,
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
    /// The start and end (Unix seconds) of calendar meeting `id`, whenever it is.
    fn meeting_times(&self, id: &str) -> Option<(i64, i64)>;
    fn settings(&self) -> RecordingSettings;
    /// Whether the `recording` feature is on. Asked once a second: kept cheap.
    fn active(&self) -> bool;
    fn emit(&self, e: RecorderEvent);
    /// The ad-hoc meeting of call `stamp` (`call:<stamp>`), made once.
    fn ensure_adhoc(
        &self,
        stamp: &str,
        title: Option<&str>,
        people: &[String],
        start: i64,
    ) -> String;
}

/// `YYYY-MM-DD_HHMMSS` of `at` (Unix seconds) in local time.
pub fn stamp(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .unwrap_or_default()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d_%H%M%S")
        .to_string()
}

/// Where parts are captured: `<root>/recordings/<stamp>/`, from the sources `open` gives (the
/// app's: the microphone Teams uses and Teams' audio).
pub struct Capture {
    pub root: PathBuf,
    pub open: Box<dyn Fn() -> capture::Result<capture::Sources> + Send + Sync>,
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
    /// The arm that started it.
    #[cfg_attr(not(test), allow(dead_code))] // Read by tests; the top bar's (a later task).
    by: ArmBy,
}

/// The Teams window reader of the part being recorded.
struct Reading {
    wiring: teams_ui::Wiring,
    handle: JoinHandle<()>,
    /// The title and whether a timer were last matched on ([`Recorder::refine_call`]).
    tried: Option<(String, bool)>,
}

#[derive(Debug, Default)]
struct Inner {
    /// The Teams call on now.
    call: Option<CallInfo>,
    /// The meeting this call records into: its own, or the one an earlier part made.
    meeting: Option<String>,
    part: Option<Part>,
    /// When the last part started: the next starts a second later at least, so its stamp differs.
    last_start: Option<i64>,
    /// Don't record: the meeting whose next call the "Always" setting leaves ([`Recorder::skip`]).
    skip: Option<String>,
}

pub struct Recorder {
    sink: Arc<dyn RecorderSink>,
    arms: Arms,
    clock: Clock,
    /// One step at a time: the watcher's and the person's.
    turn: Mutex<()>,
    inner: Mutex<Inner>,
    quitting: AtomicBool,
    /// Set once by the app; without it parts are listed but nothing is captured.
    capture: OnceLock<Capture>,
    /// The part being captured.
    session: Mutex<Option<capture::Session>>,
    /// "Mute recording of my mic" (the top bar).
    manual_mute: AtomicBool,
    /// Teams shows the person muted, as the window reader sees it.
    reader_mute: Arc<AtomicBool>,
    /// What the session's mic follows: `manual_mute || reader_mute` ([`Recorder::sync_mute`]).
    mic_mute: Arc<AtomicBool>,
    /// Makes the Teams window reader of a part.
    ui: Mutex<UiMaker>,
    /// The part's window reader, while it runs (stopped before the session's files are closed).
    reader: Mutex<Option<Reading>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Recorder {
    pub fn new(sink: Arc<dyn RecorderSink>) -> Arc<Recorder> {
        Self::with_clock(sink, Box::new(|| chrono::Utc::now().timestamp_millis()))
    }

    pub fn with_clock(sink: Arc<dyn RecorderSink>, clock: Clock) -> Arc<Recorder> {
        Arc::new(Recorder {
            sink,
            arms: Arms::default(),
            clock,
            turn: Mutex::new(()),
            inner: Mutex::new(Inner::default()),
            quitting: AtomicBool::new(false),
            capture: OnceLock::new(),
            session: Mutex::new(None),
            manual_mute: AtomicBool::new(false),
            reader_mute: Arc::default(),
            mic_mute: Arc::default(),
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

    pub fn quitting(&self) -> bool {
        self.quitting.load(Ordering::SeqCst)
    }

    /// What the recorder does now, for the snapshot and `echo.read('recording')`.
    pub fn state(&self) -> RecorderState {
        if let Some(p) = &lock(&self.inner).part {
            return RecorderState::Recording {
                stamp: p.stamp.clone(),
                meeting_id: p.meeting_id.clone(),
                since: p.since,
                live: p.live,
            };
        }
        if !self.sink.active() {
            return RecorderState::default();
        }
        if let Some(arm) = self.arms.peek(self.now()) {
            return RecorderState::Armed(arm);
        }
        RecorderState::Idle {
            call: lock(&self.inner).call.clone(),
        }
    }

    /// Teams took the microphone at `at` (Unix seconds): a call started. It records when an arm
    /// is its own or its setting says Always; otherwise it is offered (Ask) or left (Manual).
    pub fn call_started(&self, at: i64) {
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
        if let Match::Meeting(id) = meeting_for_call(at, &events, None, None) {
            call.title = events
                .iter()
                .find(|e| e.id == id)
                .and_then(|e| e.data["title"].as_str())
                .map(String::from);
            call.meeting_id = Some(id);
        }
        let recording = self.recording();
        let mut armed = if recording {
            None
        } else {
            self.arms.take(at, &call)
        };
        // Join & record's call is its meeting's, whatever it matched.
        if let Some(id) = armed.as_ref().and_then(|a| a.meeting_id.clone()) {
            if call.meeting_id.as_ref() != Some(&id) {
                call.title = None;
                call.meeting_id = Some(id);
            }
        }
        {
            let mut inner = lock(&self.inner);
            inner.call = Some(call.clone());
            inner.meeting = call.meeting_id.clone();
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
    /// recording are over.
    pub fn call_ended(&self, at: i64) {
        let _turn = self.turn();
        let Some(call) = lock(&self.inner).call.take() else {
            return;
        };
        let recording = self.close(StopReason::CallEnded, at);
        lock(&self.inner).meeting = None;
        if self.sink.active() {
            self.sink.emit(RecorderEvent::CallEnded {
                stamp: call.stamp,
                recording,
            });
        }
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
    }

    /// The feature is off and nothing records: the call is forgotten and the arm dropped.
    fn off(&self) {
        let _turn = self.turn();
        let mut inner = lock(&self.inner);
        if inner.part.is_none() {
            inner.call = None;
            inner.meeting = None;
            self.arms.cancel();
        }
    }

    /// Record (popup, top bar, tray, meeting page): records the call on now, into `meeting` when
    /// given (else the meeting it records into, or a new ad-hoc one); with no call on, arms the
    /// next call, or `meeting`'s.
    #[allow(dead_code)] // The popup and the top bar (later tasks).
    pub fn record_now(&self, meeting: Option<String>) -> Result<()> {
        let _turn = self.turn();
        self.ready()?;
        let now = self.now();
        let call = lock(&self.inner).call.clone();
        match call {
            Some(call) => {
                if let Some(arm) = self.arm_now(&call, ArmBy::Record, now) {
                    let into = meeting.or(arm.meeting_id);
                    self.start(&call, now, into, arm.by, &self.sink.settings());
                }
            }
            None => self.arms.set(self.new_arm(meeting, ArmBy::Record, now)),
        }
        Ok(())
    }

    /// Join & record: records `meeting_id`'s call, now when it is on, else when it starts.
    #[allow(dead_code)] // The popup and the top bar (later tasks).
    pub fn join_record(&self, meeting_id: String) -> Result<()> {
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
    #[allow(dead_code)] // The popup and the top bar (later tasks).
    pub fn stop(&self) {
        let _turn = self.turn();
        self.close(StopReason::User, self.now());
    }

    /// Where parts are captured, set once when the app starts.
    pub fn set_capture(&self, capture: Capture) {
        if self.capture.set(capture).is_err() {
            log::warn!("recording: capture was set already");
        }
    }

    /// "Mute recording of my mic": the mic track writes zeros while it's on (or while Teams
    /// shows the person muted).
    #[allow(dead_code)] // The top bar (a later task).
    pub fn set_manual_mute(&self, on: bool) {
        self.manual_mute.store(on, Ordering::SeqCst);
        self.sync_mute();
    }

    /// The flag the Teams window reader sets while Teams shows the person muted.
    #[allow(dead_code)] // The window reader (a later task).
    pub fn reader_mute(&self) -> Arc<AtomicBool> {
        self.reader_mute.clone()
    }

    /// Brings the mic's mute up to `manual || reader`: on each watcher tick (250 ms) and at once
    /// when the person mutes.
    pub fn sync_mute(&self) {
        self.sync_mute_at(Instant::now());
    }

    /// [`Self::sync_mute`] at `now`: the window reader's answer holds only
    /// [`teams_ui::MUTE_FAIL_OPEN_S`] seconds, so a reader that stalls lets the mic through.
    fn sync_mute_at(&self, now: Instant) {
        let reading = lock(&self.reader)
            .as_ref()
            .is_some_and(|r| r.wiring.muted.at(now));
        let muted = self.manual_mute.load(Ordering::SeqCst)
            || self.reader_mute.load(Ordering::SeqCst)
            || reading;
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
                *lock(&self.reader) = Some(Reading {
                    wiring,
                    handle,
                    tried: None,
                });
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

    /// What the window reader saw of the call (its title and timer) goes to the matching again:
    /// when it names another meeting than the call matched at its start, the call (as the
    /// snapshot and later parts see it) is that meeting. The part being recorded stays in the
    /// meeting it started in; there is no re-attribution.
    pub fn refine_call(&self) {
        let facts = {
            let reader = lock(&self.reader);
            let Some(r) = reader.as_ref() else {
                return;
            };
            let facts = lock(&r.wiring.call).clone();
            facts
        };
        let Some(title) = facts.title.clone() else {
            return;
        };
        let _turn = self.turn();
        let key = (title.clone(), facts.timer.is_some());
        match lock(&self.reader).as_mut() {
            Some(r) if r.tried.as_ref() != Some(&key) => r.tried = Some(key),
            _ => return,
        }
        let now = self.now();
        let began = facts.timer_s(Instant::now()).map(|s| now - i64::from(s));
        let (call, joined) = {
            let inner = lock(&self.inner);
            let by = inner.part.as_ref().map(|p| p.by);
            (inner.call.clone(), by == Some(ArmBy::JoinRecord))
        };
        // Join & record's call is its meeting's, whatever the window says.
        let Some(mut call) = call.filter(|_| !joined) else {
            return;
        };
        let events = self.sink.events_now(call.started);
        match meeting_for_call(call.started, &events, Some(&title), began) {
            Match::Meeting(id) if call.meeting_id.as_ref() != Some(&id) => {
                call.title = events
                    .iter()
                    .find(|e| e.id == id)
                    .and_then(|e| e.data["title"].as_str())
                    .map(String::from);
                call.meeting_id = Some(id);
            }
            _ if call.title.is_none() => call.title = Some(title),
            _ => return,
        }
        lock(&self.inner).call = Some(call);
    }

    /// Drops the arm waiting for a call.
    #[allow(dead_code)] // The top bar (a later task).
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
        let at = lock(&self.inner)
            .last_start
            .map_or(at, |last| at.max(last + 1));
        let meeting = meeting.or_else(|| lock(&self.inner).meeting.clone());
        let meeting_id = meeting.unwrap_or_else(|| {
            self.sink.ensure_adhoc(
                &call.stamp,
                call.title.as_deref(),
                &call.people,
                call.started,
            )
        });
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
        };
        let stamp = part.stamp.clone();
        {
            let mut inner = lock(&self.inner);
            inner.meeting = Some(meeting_id.clone());
            inner.part = Some(part);
            inner.last_start = Some(at);
        }
        let failed = self.capture.get().and_then(|c| {
            let work = capture::work_dir(&c.root, &stamp);
            let mute = self.mic_mute.clone();
            let t0 = Instant::now();
            match (c.open)().and_then(|src| capture::Session::start(&work, src, mute, t0)) {
                Ok(session) => {
                    self.start_reader(&work, session.voice(), t0, s);
                    *lock(&self.session) = Some(session);
                    None
                }
                Err(e) => Some(e),
            }
        });
        self.sink.emit(RecorderEvent::Started {
            stamp: stamp.clone(),
            meeting_id,
        });
        if let Some(reason) = failed {
            capture::note(&format!("part {stamp} wasn't captured: {reason}"));
            self.sink.emit(RecorderEvent::Problem {
                stamp,
                track: "both".into(),
                reason,
            });
            self.close(StopReason::Failed, at);
        }
    }

    /// Ends the part being recorded, if any, at `at`; says whether one was.
    fn close(&self, reason: StopReason, at: i64) -> bool {
        let Some(part) = lock(&self.inner).part.take() else {
            return false;
        };
        self.stop_reader();
        let session = lock(&self.session).take();
        if let Some(session) = session {
            for t in session.stop(reason).tracks {
                if let Some(reason) = t.error {
                    self.sink.emit(RecorderEvent::Problem {
                        stamp: part.stamp.clone(),
                        track: t.name,
                        reason,
                    });
                }
            }
        }
        // The reader is gone and the files closed: the mic follows the manual mute alone.
        self.sync_mute();
        self.sink.emit(RecorderEvent::Stopped {
            stamp: part.stamp,
            meeting_id: part.meeting_id,
            reason,
            since: part.since,
            at: at.max(part.since),
        });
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
    }

    impl RecorderSink for FakeSink {
        /// As `Core` gives them: those starting in [`matching::window`].
        fn events_now(&self, now: i64) -> Vec<Record> {
            let (from, to) = matching::window(now);
            lock(&self.events)
                .iter()
                .filter(|e| time(&e.data["start"]).is_some_and(|s| (from..=to).contains(&s)))
                .cloned()
                .collect()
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
        fn ensure_adhoc(&self, stamp: &str, _: Option<&str>, _: &[String], _: i64) -> String {
            lock(&self.adhoc).push(stamp.into());
            format!("call:{stamp}")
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
        // A recording going when it turns off finishes with its call.
        rig.settings(|s| s.calendar = When::Ask);
        rig.run(1, true);
        rig.rec.record_now(None).unwrap();
        let part = Rig::started(&rig.told())[0].0.clone();
        rig.sink.on.store(false, Ordering::SeqCst);
        rig.run(10, true);
        assert!(rig.rec.recording());
        rig.run(13, false);
        let told = rig.told();
        assert!(
            matches!(&told[..], [RecorderEvent::Stopped { stamp, reason: StopReason::CallEnded, .. }] if *stamp == part),
            "{told:?}"
        );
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

    /// "Mute recording of my mic" (the top bar) or Teams showing the person muted (the window
    /// reader's flag, synced on each watcher tick) zeros the mic track; with neither it records.
    #[test]
    fn manual_mute_or_reader_mute_zeros_the_mic() {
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
        });
        rig.run(1, false);
        rig.run(2, true);
        for (manual, reader, muted) in [
            (true, false, true),
            (false, true, true),
            (false, false, false),
        ] {
            rig.rec.set_manual_mute(manual);
            rig.rec.reader_mute().store(reader, Ordering::SeqCst);
            rig.rec.sync_mute();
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
            assert_eq!(
                mic.iter().all(|v| *v == 0),
                muted,
                "manual {manual}, reader {reader}"
            );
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
            });
            let (sc, ord) = (scripts.clone(), order.clone());
            rig.rec.set_teams_ui(Box::new(move || {
                let script = make();
                lock(&sc).push(script.clone());
                Some(Box::new(ScriptedUi {
                    script,
                    order: ord.clone(),
                    answered: 0,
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
        let r = Reading::new(in_call(|_| {}), Script::new);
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
    fn call_window_title_reaches_matching() {
        use capture::fake::until;
        // Two meetings near the call's start: without the window, the nearer one is taken.
        let rig = Rig::at(TEN + 58);
        *lock(&rig.sink.events) = vec![
            event("plan", "Planning", TEN, 30),
            event("retro", "Retro", TEN + 300, 30),
        ];
        rig.settings(|s| s.calendar = When::Always);
        let r = Reading::new(rig, || {
            let s = Script::new();
            *lock(&s.title) = Some("Retro | Microsoft Teams".into());
            s
        });
        let mut r = r;
        r.rig_mut().run(1, false);
        r.rig_mut().run(2, true);
        assert!(matches!(
            r.rig.rec.state(),
            RecorderState::Recording { meeting_id, .. } if meeting_id == "plan"
        ));
        let call = || lock(&r.rig.rec.inner).call.clone().unwrap();
        assert_eq!(call().meeting_id.as_deref(), Some("plan"));
        // The window reader finds the title: the call is the Retro now.
        until(|| {
            r.rig.rec.refine_call();
            call().meeting_id.as_deref() == Some("retro")
        });
        assert_eq!(call().title.as_deref(), Some("Retro"));
        // The part stays where it started; the next one is the Retro's.
        assert!(matches!(
            r.rig.rec.state(),
            RecorderState::Recording { meeting_id, .. } if meeting_id == "plan"
        ));
        r.rig.rec.stop();
        r.rig.clock.fetch_add(2_000, Ordering::SeqCst);
        r.rig.rec.record_now(None).unwrap();
        assert!(matches!(
            r.rig.rec.state(),
            RecorderState::Recording { meeting_id, .. } if meeting_id == "retro"
        ));
    }
}
