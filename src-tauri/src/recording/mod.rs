//! Meeting recording's core (spec §2, §3): Teams call detection, arms, matching a call to a calendar
//! meeting, ad-hoc meetings, and the recorder's state for the snapshot and plugins. Nothing here
//! runs unless a plugin turned the `recording` feature on (`RecorderSink::active`); a recording
//! going when it turns off finishes normally.
//!
//! The watcher (`watch`) asks the detector once a second, with no lock held, and tells the
//! [`Recorder`] when a call starts or ends. Recording starts only from the person's choice: an
//! arm ([`Arms`], Record or Join & record before the call), Record during it, or the "Always"
//! setting; otherwise the call is only offered ([`RecorderEvent::Offer`]). Stop ends the part
//! being recorded, and nothing starts again by itself until that call ends; Record again makes a
//! new part of the same meeting. One recording at a time.
//!
//! Lock order: the recorder's turn, then whatever its sink takes (`Core`'s meeting lock and
//! repository). `Core` reads the state ([`Recorder::state`]) without the turn and never calls the
//! recorder while holding its own locks.
pub mod arms;
pub mod detect;
pub mod live;
pub mod matching;
pub mod settings;
pub mod speech;
pub mod voices;
pub mod watch;

pub use arms::{Arm, ArmBy, Arms};
pub use matching::{meeting_for_call, Match};
pub use settings::RecordingSettings;

use crate::workspace::models::{Record, Result, WorkspaceError};
use serde::Serialize;
use settings::{Live, When};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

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
    #[allow(dead_code)] // Capture (a later task).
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
    Stopped {
        stamp: String,
        reason: StopReason,
    },
    #[allow(dead_code)] // Speech (a later task).
    Transcribed {
        stamp: String,
        ok: bool,
    },
    #[allow(dead_code)] // Capture (a later task).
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
    /// The Teams meetings on the selected calendars a call at `now` may be.
    fn events_now(&self, now: i64) -> Vec<Record>;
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

/// Unix milliseconds now.
pub type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

/// The part being recorded.
#[derive(Debug, Clone)]
struct Part {
    stamp: String,
    meeting_id: String,
    since: i64,
    live: LiveState,
}

#[derive(Debug, Default)]
struct Inner {
    /// The Teams call on now.
    call: Option<CallInfo>,
    /// The meeting this call records into: its own, or the one an earlier part made.
    meeting: Option<String>,
    part: Option<Part>,
}

pub struct Recorder {
    sink: Arc<dyn RecorderSink>,
    arms: Arms,
    clock: Clock,
    /// One step at a time: the watcher's and the person's.
    turn: Mutex<()>,
    inner: Mutex<Inner>,
    quitting: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn time(v: &serde_json::Value) -> Option<i64> {
    v.as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp())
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
        })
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
        if lock(&self.inner).call.is_some() {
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
        {
            let mut inner = lock(&self.inner);
            inner.call = Some(call.clone());
            inner.meeting = call.meeting_id.clone();
        }
        self.sink.emit(RecorderEvent::CallStarted(call.clone()));
        if self.recording() {
            return;
        }
        let settings = self.sink.settings();
        if self.arms.take(at, &call).is_some() {
            self.start(&call, at, None, &settings);
            return;
        }
        let when = if call.meeting_id.is_some() {
            settings.calendar
        } else {
            settings.other_calls
        };
        match when {
            When::Always => self.start(&call, at, None, &settings),
            When::Ask => self.sink.emit(RecorderEvent::Offer(call)),
            When::Manual => {}
        }
    }

    /// Teams let the microphone go and no rejoin came: the call and its recording are over.
    pub fn call_ended(&self) {
        let _turn = self.turn();
        let Some(call) = lock(&self.inner).call.take() else {
            return;
        };
        let recording = self.close(StopReason::CallEnded);
        lock(&self.inner).meeting = None;
        if self.sink.active() {
            self.sink.emit(RecorderEvent::CallEnded {
                stamp: call.stamp,
                recording,
            });
        }
    }

    /// The computer slept (the wall clock jumped): the part being recorded closes.
    pub fn slept(&self) {
        let _turn = self.turn();
        self.close(StopReason::ComputerSlept);
    }

    /// Connect quits: the part being recorded closes, and the watcher stops.
    pub fn quit(&self) {
        self.quitting.store(true, Ordering::SeqCst);
        let _turn = self.turn();
        self.close(StopReason::Quit);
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
            Some(call) => self.start(&call, now, meeting, &self.sink.settings()),
            None => self.arm(meeting, ArmBy::Record, now),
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
                self.start(&call, now, Some(meeting_id), &self.sink.settings())
            }
            _ => self.arm(Some(meeting_id), ArmBy::JoinRecord, now),
        }
        Ok(())
    }

    /// Stop: ends the part being recorded. Nothing starts again by itself until the call ends.
    #[allow(dead_code)] // The popup and the top bar (later tasks).
    pub fn stop(&self) {
        let _turn = self.turn();
        self.close(StopReason::User);
    }

    /// Drops the arm waiting for a call.
    #[allow(dead_code)] // The top bar (a later task).
    pub fn cancel(&self) {
        let _turn = self.turn();
        self.arms.cancel();
    }

    fn ready(&self) -> Result<()> {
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

    fn arm(&self, meeting_id: Option<String>, by: ArmBy, now: i64) {
        let times = meeting_id.as_ref().and_then(|id| {
            self.sink
                .events_now(now)
                .into_iter()
                .find(|e| &e.id == id)
                .map(|e| (time(&e.data["start"]), time(&e.data["end"])))
        });
        let (start, end) = times.unwrap_or_default();
        self.arms.set(Arm {
            meeting_id,
            start,
            end,
            at: now,
            by,
        });
    }

    /// Starts a part of `call` at `at`, into `meeting` when given, else the meeting this call
    /// records into, else a new ad-hoc meeting.
    fn start(&self, call: &CallInfo, at: i64, meeting: Option<String>, s: &RecordingSettings) {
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
        };
        let stamp = part.stamp.clone();
        {
            let mut inner = lock(&self.inner);
            inner.meeting = Some(meeting_id.clone());
            inner.part = Some(part);
        }
        self.sink.emit(RecorderEvent::Started { stamp, meeting_id });
    }

    /// Ends the part being recorded, if any; says whether one was.
    fn close(&self, reason: StopReason) -> bool {
        let Some(part) = lock(&self.inner).part.take() else {
            return false;
        };
        self.sink.emit(RecorderEvent::Stopped {
            stamp: part.stamp,
            reason,
        });
        true
    }
}

#[cfg(test)]
pub(crate) mod testkit {
    //! A sink the tests set and read, and a recorder over it with a clock they move.
    use super::*;
    use std::sync::atomic::AtomicI64;

    #[derive(Default)]
    pub struct FakeSink {
        pub on: AtomicBool,
        pub settings: Mutex<RecordingSettings>,
        pub events: Mutex<Vec<Record>>,
        pub emitted: Mutex<Vec<RecorderEvent>>,
        pub adhoc: Mutex<Vec<String>>,
    }

    impl RecorderSink for FakeSink {
        fn events_now(&self, _now: i64) -> Vec<Record> {
            lock(&self.events).clone()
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

        /// `secs` seconds of the watcher's steps with Teams holding the mic or not.
        fn run(&mut self, secs: usize, held: bool) {
            self.mic.hold(held);
            for _ in 0..secs {
                let t = self.clock.fetch_add(1000, Ordering::SeqCst) + 1000;
                self.watcher.step(&self.rec, t);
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
                RecorderEvent::Stopped {
                    stamp: stamp(TEN),
                    reason: StopReason::CallEnded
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
                reason: StopReason::User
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
        // 30 s late is still a step (a busy machine), over 30 s the computer slept.
        rig.clock.fetch_add(29_000, Ordering::SeqCst);
        rig.run(1, true);
        assert!(rig.told().is_empty());
        rig.clock.fetch_add(30_000, Ordering::SeqCst);
        rig.run(1, true);
        assert_eq!(
            rig.told(),
            [RecorderEvent::Stopped {
                stamp: stamp(TEN),
                reason: StopReason::ComputerSlept
            }]
        );
        // The call goes on after the sleep: it isn't recorded again by itself.
        rig.run(10, true);
        assert!(rig.told().is_empty());
        assert!(!rig.rec.recording());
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
        assert_eq!(
            rig.told(),
            [RecorderEvent::Stopped {
                stamp: part,
                reason: StopReason::CallEnded
            }]
        );
    }

    #[test]
    fn armed_meeting_ignores_other_calls() {
        // Join & record 20 minutes before the meeting: the arm waits for its call until it ends.
        let mut rig = Rig::at(TEN - 20 * 60);
        lock(&rig.sink.events).push(event("early", "Early chat", TEN - 15 * 60, 10));
        rig.rec.join_record("sync".into()).unwrap();
        let RecorderState::Armed(arm) = rig.rec.state() else {
            panic!("armed: {:?}", rig.rec.state())
        };
        assert_eq!(
            (arm.meeting_id.as_deref(), arm.end, arm.by),
            (Some("sync"), Some(TEN + 30 * 60), ArmBy::JoinRecord)
        );
        // A call matched to another meeting doesn't take it.
        rig.clock.store((TEN - 15 * 60) * 1000, Ordering::SeqCst);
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
        rig.clock.store(TEN * 1000, Ordering::SeqCst);
        rig.told();
        rig.run(2, true);
        assert_eq!(
            Rig::started(&rig.told()),
            [(stamp(TEN + 1), "sync".to_string())]
        );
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
}
