//! The meeting popup: a small window over other apps as a Teams meeting starts, with Join
//! and Close (Settings › Notifications › Meeting popup; Echo asks the same way). It works while
//! Connect's main window is hidden: the background loop picks the meetings due
//! ([`Core::meeting_alerts_round`]) and opens the `meeting-alert` window (`ui/meeting-alert.html`),
//! which reads what to list with `meeting_alert_state`, answers with `meeting_alert_act` and says
//! what it drew with `meeting_alert_fit`; it may run no other command
//! (`plugins::caller::app_page_only`). Open cards follow the calendar as the main window shows
//! it, so a meeting cancelled, moved or hidden (signed out, another account or workspace) leaves
//! the popup. Each occurrence pops up once; what was shown is kept in memory, so a restart
//! within the window shows a meeting again.
//!
//! While a plugin turns the `recording` feature on, the cards offer recording (spec §4): Join &
//! record or "Recorded when you join" on a meeting's card, Record once you're in its call, a card
//! for a Teams call that is no meeting, and Waiting and Recording cards. The recorder's events
//! reach the popup at once ([`Core::popup_heard`]); with the feature off every card is today's.
use super::{
    graph, meetings,
    models::*,
    repository::{record_selected, source_permitted, Repository},
    Core, WorkspaceState,
};
use crate::recording::{settings::When, CallInfo, RecorderEvent, RecorderState};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use tauri::Manager;

/// The popup window's label.
pub const LABEL: &str = "meeting-alert";
/// The popup window's commands: the only ones it may run.
pub const COMMANDS: [&str; 3] = [
    "meeting_alert_state",
    "meeting_alert_act",
    "meeting_alert_fit",
];
/// The recording cards' actions, while the `recording` feature is on.
const RECORDING_ACTIONS: [&str; 6] = [
    "join_record",
    "record",
    "not_now",
    "cancel",
    "stop",
    "dont_record",
];
/// Whether the popup's `action` hands the keyboard back to the app the person was in: every
/// button but Join and Join & record, which leave for Teams. A click on the popup makes Connect
/// the active app; without this, Connect's main window comes forward once the popup closes.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // Only macOS hands focus back.
fn gives_focus_back(action: &str) -> bool {
    !matches!(action, "join" | "join_record")
}

/// The lead times Settings offers, in minutes before the start; 0 (at the start) by default.
pub const LEAD_MIN: [i64; 6] = [0, 1, 2, 5, 10, 15];
/// A meeting that already started still pops up this long after its start: Connect was asleep,
/// or launched at login just after it began.
pub const LATE: i64 = 5 * 60;
/// The background loop looks for due meetings every this many ticks (seconds).
pub const ROUND_TICKS: u64 = 5;
/// Shown occurrences are remembered this long after their start.
const KEEP_SHOWN: i64 = 24 * 3600;
/// A window that hasn't drawn its latest list this long (seconds) is built again.
const REDRAW_WAIT: i64 = 15;
/// The popup's width, its height limits and its gap from the screen's corner (logical pixels).
const WIDTH: f64 = 372.0;
const MIN_HEIGHT: f64 = 96.0;
const MAX_HEIGHT: f64 = 560.0;
const MARGIN: f64 = 14.0;
/// Faces on a meeting's card, as Today's Up next shows them; the others are counted.
const FACES: usize = 4;
/// An ad-hoc call's card hides this long (seconds) after the call started, unanswered.
pub const CALL_OFFER_S: i64 = 120;
/// A "Recording" card hides this long (seconds) after the recording started.
pub const RECORDING_CARD_S: i64 = 5;

/// One meeting the popup lists. No join link reaches the window: Join goes back by `key`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    /// `<event id>@<start>`: one occurrence, so a moved meeting pops up again.
    pub key: String,
    #[serde(skip)]
    pub event_id: String,
    /// The account the meeting is in.
    #[serde(skip)]
    pub account: String,
    pub title: String,
    pub start: String,
    pub end: String,
    pub organizer: Option<String>,
    /// The first people invited, rooms left out, for their faces (initials).
    pub people: Vec<Person>,
    /// How many people are invited, rooms left out.
    pub attendees: usize,
    /// `attendees` counts only the people the calendar kept (the first 50): the event was synced
    /// before Connect counted them all, so there may be more.
    pub attendees_partial: bool,
    /// The sample Settings › Notifications shows; Join only closes it.
    pub preview: bool,
    /// A calendar meeting, or a Teams call that is none (ad-hoc, keyed `call:<stamp>`).
    #[serde(skip_serializing_if = "AlertKind::is_meeting")]
    pub kind: AlertKind,
    /// You're in this meeting's Teams call now.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub in_call: bool,
    /// What the card offers to record; `Off` (recording off, or Manual) is today's card.
    #[serde(skip_serializing_if = "RecordOffer::is_off")]
    pub record: RecordOffer,
    #[serde(skip_serializing_if = "Phase::is_offer")]
    pub phase: Phase,
    /// Don't record was chosen: the Always setting leaves this meeting's call.
    #[serde(skip)]
    pub dont: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AlertKind {
    #[default]
    Meeting,
    Call,
}

impl AlertKind {
    fn is_meeting(&self) -> bool {
        *self == AlertKind::Meeting
    }
}

impl Alert {
    /// Whether this is meeting record `id`'s card: a calendar meeting's (its event id) or an
    /// ad-hoc call's (`call:<stamp>`, its key).
    fn is_of(&self, id: &str) -> bool {
        !self.preview && (self.key == id || (self.kind.is_meeting() && self.event_id == id))
    }
}

/// What the "Calendar meetings" setting has meeting cards offer while the feature is `on`.
fn record_offer(on: bool, s: &Settings) -> Option<RecordOffer> {
    on.then_some(match s.meetings.recording.calendar {
        When::Ask => RecordOffer::Ask,
        When::Always => RecordOffer::Always,
        When::Manual => RecordOffer::Off,
    })
}

/// `offer` on a card where Don't record was chosen (`dont`): Always is then Ask.
fn offer_for(offer: RecordOffer, dont: bool) -> RecordOffer {
    if dont && offer == RecordOffer::Always {
        RecordOffer::Ask
    } else {
        offer
    }
}

/// What a meeting's card offers (spec §4): Join & record (Ask), "Recorded when you join" (Always),
/// or nothing (Off).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RecordOffer {
    Ask,
    Always,
    #[default]
    Off,
}

impl RecordOffer {
    fn is_off(&self) -> bool {
        *self == RecordOffer::Off
    }
}

/// Where the card is: offering, waiting for the call (Join & record), or recording since `since`
/// (Unix seconds).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Offer,
    Waiting,
    Recording {
        since: i64,
    },
}

impl Phase {
    fn is_offer(&self) -> bool {
        *self == Phase::Offer
    }
}

/// Someone invited: the name gives the initials, the address the colour, as elsewhere in Connect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Person {
    pub name: String,
    pub address: String,
}

/// The popup's list, and the lock that takes its turns (a round, Join or Close, Preview, a read)
/// one at a time. The window follows the list on the popup's own worker
/// ([`Popup::sync`]): a turn never waits for a window, which on macOS waits for the main thread
/// and on Windows deadlocks in an event handler.
#[derive(Default)]
pub struct Popup {
    turn: Mutex<()>,
    alerts: Arc<Mutex<Alerts>>,
    /// The window the worker opens and closes: the app's, or a test's; none in unit tests.
    window: OnceLock<Arc<dyn PopupWindow>>,
    /// The worker's queue, made at its first job.
    worker: Mutex<Option<mpsc::Sender<SyncJob>>>,
    /// Tests: the links Join opens, kept instead of opened.
    #[cfg(test)]
    pub(crate) opener: Mutex<TestOpener>,
}

/// The popup window as its worker changes it: the app's (`AppWindow`), or a test's.
pub(crate) trait PopupWindow: Send + Sync {
    fn is_open(&self) -> bool;
    /// Opens it hidden; it shows itself once it has drawn.
    fn open(&self) -> std::result::Result<(), String>;
    fn close(&self);
    /// Tells the open window to read its list again.
    fn redraw(&self);
}

/// A request to make the window match the list at `now`; `done` hears how it went.
struct SyncJob {
    now: i64,
    done: Option<mpsc::Sender<Result<()>>>,
}

impl Popup {
    /// The window the worker changes, set once.
    pub(crate) fn set_window(&self, window: Arc<dyn PopupWindow>) {
        if self.window.set(window).is_err() {
            log::warn!("meeting popup: its window was set already");
        }
    }

    /// Asks the worker to make the window match the list; returns at once. Without a window
    /// (unit tests) nothing happens.
    fn sync(&self, now: i64) {
        self.queue(now, None);
    }

    /// As [`Popup::sync`], and waits for the window (Preview says when it can't open). Never
    /// called within a turn or on the main thread.
    fn sync_wait(&self, now: i64) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        if !self.queue(now, Some(tx)) {
            return Ok(());
        }
        rx.recv().unwrap_or(Ok(()))
    }

    /// Queues a job, starting the worker at the first; whether a worker took it.
    fn queue(&self, now: i64, done: Option<mpsc::Sender<Result<()>>>) -> bool {
        let Some(window) = self.window.get().cloned() else {
            return false;
        };
        let mut worker = self.worker.lock().unwrap_or_else(PoisonError::into_inner);
        let mut job = SyncJob { now, done };
        if let Some(tx) = worker.as_ref() {
            match tx.send(job) {
                Ok(()) => return true,
                Err(mpsc::SendError(back)) => job = back,
            }
        }
        let (tx, rx) = mpsc::channel::<SyncJob>();
        let alerts = self.alerts.clone();
        let spawned = std::thread::Builder::new()
            .name("meeting-popup".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    // Jobs that queued meanwhile are one: the list as it is now.
                    let mut jobs = vec![first];
                    jobs.extend(rx.try_iter());
                    let now = jobs.iter().map(|j| j.now).max().unwrap_or_default();
                    let result = sync_window(&alerts, &*window, now);
                    if let Err(e) = &result {
                        log::warn!("meeting popup: {}", e.message);
                    }
                    for done in jobs.into_iter().filter_map(|j| j.done) {
                        let _ = done.send(result.clone());
                    }
                }
            });
        if let Err(e) = spawned {
            log::warn!("meeting popup: its worker didn't start: {e}");
            return false;
        }
        let _ = tx.send(job);
        *worker = Some(tx);
        true
    }
}

/// Makes the window match the list: closes it when the list is empty, opens it when it is
/// missing, and tells it to draw again until it says it drew the latest list; one that hasn't
/// within [`REDRAW_WAIT`] seconds closes and opens anew at the next round. The worker's alone;
/// the list's lock is never held across a window change.
fn sync_window(alerts: &Mutex<Alerts>, w: &dyn PopupWindow, now: i64) -> Result<()> {
    let lock = || alerts.lock().unwrap_or_else(PoisonError::into_inner);
    let (empty, waited) = {
        let mut a = lock();
        a.waiting_since = if a.undrawn() {
            a.waiting_since.or(Some(now))
        } else {
            None
        };
        (a.open.is_empty(), a.waiting_since.map(|t| now - t))
    };
    match (w.is_open(), empty) {
        (true, true) => w.close(),
        (false, true) => {}
        (true, false) => match waited {
            None => {}
            Some(waited) if waited >= REDRAW_WAIT => {
                log::warn!("meeting popup: the window didn't draw its list; it opens again");
                w.close();
                lock().waiting_since = None;
            }
            Some(_) => w.redraw(),
        },
        (false, false) => {
            w.open().map_err(|e| {
                WorkspaceError::new("io", format!("The meeting popup didn't open: {e}"))
            })?;
            lock().waiting_since = Some(now);
        }
    }
    Ok(())
}

/// The app's popup window.
pub(crate) struct AppWindow(pub tauri::AppHandle);

impl PopupWindow for AppWindow {
    fn is_open(&self) -> bool {
        self.0.get_webview_window(LABEL).is_some()
    }
    fn open(&self) -> std::result::Result<(), String> {
        open_window(&self.0).map_err(|e| e.to_string())
    }
    fn close(&self) {
        // Not while Connect is the active app only because of a click on the popup: macOS would
        // bring the main window forward until the person's app or Teams came back.
        #[cfg(target_os = "macos")]
        mac::wait_until_away(&self.0);
        if let Some(w) = self.0.get_webview_window(LABEL) {
            let _ = w.destroy();
        }
    }
    fn redraw(&self) {
        use tauri::Emitter;
        let _ = self.0.emit_to(LABEL, "meeting-alert:changed", ());
    }
}

#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct TestOpener {
    pub opened: Vec<String>,
    /// Opening fails.
    pub fail: bool,
}

/// What the popup has shown and what its window lists now.
#[derive(Debug, Default)]
pub struct Alerts {
    /// Occurrences already shown (account and `key` → start), so each pops up once.
    shown: HashMap<(String, String), i64>,
    /// What the window lists, soonest first.
    open: Vec<Alert>,
    /// Counts the changes to `open`; the window says which one it drew (`meeting_alert_fit`).
    revision: u64,
    drawn: u64,
    /// Since when the window has had a list it hasn't drawn.
    waiting_since: Option<i64>,
    /// What meeting cards offer to record (Settings › Recording "Calendar meetings"); `None`
    /// while the `recording` feature is off.
    recording: Option<RecordOffer>,
    /// The recorder has no arm and records nothing: a Waiting card has nothing to wait for.
    arm_gone: bool,
}

/// Whether a calendar event gets a popup at all: a Teams meeting (one with a Teams join link)
/// that is [`attended`]. A meeting without one has nothing to join from it.
pub fn alertable(event: &Record) -> bool {
    teams_link(event).is_some() && attended(event)
}

/// Vacation, sick leave and other time out of the office: on the calendar, but not a meeting.
pub fn is_leave(event: &Record) -> bool {
    event.data["showAs"] == "oof"
}

/// Whether a calendar event is a meeting the person may be in: not cancelled, declined,
/// all-day or out of office (leave).
pub fn attended(event: &Record) -> bool {
    let d = &event.data;
    let declined = d["response"]
        .as_str()
        .is_some_and(|r| r.eq_ignore_ascii_case("declined"));
    d["allDay"] != true && !is_leave(event) && d["cancelled"] != true && !declined
}

/// Whether someone other than the person (`me`, their address) is in `event`: an attendee who
/// isn't a room, or an organizer when the person isn't. Focus time, Lunch and other blocks of
/// the person's own have nobody else.
pub fn with_others(event: &Record, me: &str) -> bool {
    let d = &event.data;
    let other = |p: &Value| {
        p["address"]
            .as_str()
            .map(str::trim)
            .is_some_and(|a| !a.is_empty() && !a.eq_ignore_ascii_case(me.trim()))
    };
    let organizer = d["isOrganizer"] != true && other(&d["organizer"]);
    organizer
        || d["attendees"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|a| a["type"] != "resource" && other(a))
}

/// Whether `event` is due a popup at `now`, `lead_min` minutes before it starts: from then until
/// [`LATE`] after the start, and never once it has ended.
pub fn due(event: &Record, now: i64, lead_min: i64) -> bool {
    let (start, end) = span(event);
    start > 0
        && alertable(event)
        && now >= start - lead_min * 60
        && now < start + LATE
        && (end <= 0 || now < end)
}

/// The event's start and end, Unix seconds (0 when missing).
pub(crate) fn span(event: &Record) -> (i64, i64) {
    let at = |k: &str| graph::timestamp(event.data[k].as_str().unwrap_or(""));
    (at("start"), at("end"))
}

/// The event's join link when it is a Teams one: https on a Teams host (work, personal or
/// government cloud).
fn teams_link(event: &Record) -> Option<&str> {
    let link = event.data["joinUrl"].as_str()?.trim();
    let url = url::Url::parse(link).ok()?;
    let host = url.host_str()?;
    let teams = [
        "teams.microsoft.com",
        "teams.live.com",
        "teams.microsoft.us",
    ]
    .iter()
    .any(|t| host == *t || host.ends_with(&format!(".{t}")));
    (url.scheme() == "https" && teams).then_some(link)
}

/// `at` (Unix seconds) as the popup writes times.
fn iso(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
        .unwrap_or_default()
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

fn alert_of(event: &Record, key: String, account: &str) -> Alert {
    let d = &event.data;
    let listed = d["attendees"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let invited: Vec<&Value> = listed.iter().filter(|a| a["type"] != "resource").collect();
    // The calendar keeps the first 50 attendees and counts the people among all of them
    // (`peopleCount`); an event synced before that has only its total, rooms included.
    let counted = d["peopleCount"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok());
    let total = d["attendeeCount"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0);
    let people = invited
        .iter()
        .take(FACES)
        .filter_map(|a| {
            let address = text(&a["address"]).unwrap_or_default();
            let name = text(&a["name"]).unwrap_or_else(|| address.clone());
            (!name.is_empty()).then_some(Person { name, address })
        })
        .collect();
    Alert {
        key,
        event_id: event.id.clone(),
        account: account.into(),
        title: text(&d["title"]).unwrap_or_else(|| "Untitled meeting".into()),
        start: d["start"].as_str().unwrap_or("").into(),
        end: d["end"].as_str().unwrap_or("").into(),
        organizer: text(&d["organizer"]["name"]).or_else(|| text(&d["organizer"]["address"])),
        people,
        attendees: counted.unwrap_or(invited.len()),
        attendees_partial: counted.is_none() && total > listed.len(),
        preview: false,
        ..Default::default()
    }
}

impl Alerts {
    /// One look at `now`. Open cards follow the calendar first: `current` gives a card's meeting
    /// as the main window shows it now, `None` once it is gone or hidden (signed out, another
    /// account or workspace, its calendar left out). A card leaves when its meeting is no longer
    /// a Teams meeting to go to (cancelled, declined, no link), moved to another time or over;
    /// otherwise it shows the meeting's latest title and people. Then the meetings in `due_events`
    /// that became due pop up, from `account`. `lead_min` is `None` while the popup is off, which
    /// clears the list but a preview, and, while recording is on, the cards in a call, waiting for
    /// one or recording. A Recording card leaves [`RECORDING_CARD_S`] after it started and an
    /// ad-hoc call's [`CALL_OFFER_S`] after the call did. Returns whether the list changed.
    pub fn step(
        &mut self,
        now: i64,
        lead_min: Option<i64>,
        due_events: &[Record],
        account: &str,
        current: impl Fn(&Alert) -> Option<Record>,
    ) -> bool {
        self.shown.retain(|_, start| *start > now - KEEP_SHOWN);
        let recording = self.recording;
        let mut open: Vec<Alert> = self
            .open
            .iter()
            .filter_map(|a| {
                if a.preview {
                    return Some(a.clone());
                }
                if let Phase::Recording { since } = a.phase {
                    return (now < since + RECORDING_CARD_S).then(|| a.clone());
                }
                if a.phase == Phase::Waiting && self.arm_gone {
                    return None;
                }
                if a.kind == AlertKind::Call {
                    let unanswered = now < graph::timestamp(&a.start) + CALL_OFFER_S;
                    return (recording.is_some() && unanswered).then(|| a.clone());
                }
                let held = recording.is_some() && (a.in_call || a.phase == Phase::Waiting);
                if !held {
                    lead_min?;
                }
                let e = current(a)?;
                let (start, end) = span(&e);
                let still =
                    alertable(&e) && start == graph::timestamp(&a.start) && (end <= 0 || now < end);
                still.then(|| {
                    let mut b = alert_of(&e, a.key.clone(), &a.account);
                    if let Some(offer) = recording {
                        b.record = offer_for(offer, a.dont);
                        b.in_call = a.in_call;
                        b.phase = a.phase;
                        b.dont = a.dont;
                    }
                    b
                })
            })
            .collect();
        if let Some(lead) = lead_min {
            for e in due_events.iter().filter(|e| due(e, now, lead)) {
                let start = span(e).0;
                let key = format!("{}@{start}", e.id);
                if self
                    .shown
                    .insert((account.to_string(), key.clone()), start)
                    .is_none()
                {
                    open.push(Alert {
                        record: recording.unwrap_or_default(),
                        ..alert_of(e, key, account)
                    });
                }
            }
        }
        sort(&mut open);
        let changed = open != self.open;
        if changed {
            self.open = open;
            self.revision += 1;
        }
        changed
    }

    /// Puts a sample meeting starting `lead_min` minutes from `now` first, in place of any
    /// earlier one; answers its key.
    pub fn preview(&mut self, now: i64, lead_min: i64) -> String {
        let start = now + lead_min * 60;
        let key = format!("preview@{now}");
        self.open.retain(|a| !a.preview);
        self.open.insert(
            0,
            Alert {
                key: key.clone(),
                event_id: String::new(),
                account: String::new(),
                title: "Weekly team sync".into(),
                start: iso(start),
                end: iso(start + 30 * 60),
                organizer: None,
                people: Vec::new(),
                attendees: 0,
                attendees_partial: false,
                preview: true,
                ..Default::default()
            },
        );
        self.revision += 1;
        key
    }

    pub fn find(&self, key: &str) -> Option<&Alert> {
        self.open.iter().find(|a| a.key == key)
    }

    /// Adds `a`, shown once (by `account` and its key, from `start`), in place of any card of
    /// the same key.
    fn add(&mut self, a: Alert, account: &str, start: i64) {
        self.shown
            .insert((account.to_string(), a.key.clone()), start);
        self.open.retain(|o| o.key != a.key);
        self.open.push(a);
        sort(&mut self.open);
        self.revision += 1;
    }

    /// Changes card `key` with `f`; says whether it changed.
    fn change(&mut self, key: &str, f: impl FnOnce(&mut Alert)) -> bool {
        let Some(a) = self.open.iter_mut().find(|a| a.key == key) else {
            return false;
        };
        let before = a.clone();
        f(a);
        let changed = *a != before;
        if changed {
            self.revision += 1;
        }
        changed
    }

    /// Takes the cards `gone` picks; says whether any were.
    fn drop_where(&mut self, gone: impl Fn(&Alert) -> bool) -> bool {
        let before = self.open.len();
        self.open.retain(|a| !gone(a));
        let changed = self.open.len() != before;
        if changed {
            self.revision += 1;
        }
        changed
    }

    pub fn remove(&mut self, key: &str) {
        let before = self.open.len();
        self.open.retain(|a| a.key != key);
        if self.open.len() != before {
            self.revision += 1;
        }
    }

    pub fn clear(&mut self) {
        if !self.open.is_empty() {
            self.open.clear();
            self.revision += 1;
        }
    }

    pub fn open(&self) -> &[Alert] {
        &self.open
    }

    /// Which list this is: it changes with every change to [`Self::open`].
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the window has yet to draw the latest list.
    pub fn undrawn(&self) -> bool {
        !self.open.is_empty() && self.drawn != self.revision
    }
}

/// Soonest first.
fn sort(open: &mut [Alert]) {
    open.sort_by_key(|a| (graph::timestamp(&a.start), a.key.clone()));
}

/// The calendar the popup reads, as the main window shows it: the settings, and the active
/// workspace with its signed-in account (`None` while there is none: signed out, disconnected,
/// asking to sign in again or another account's workspace).
fn calendar_of(r: &Repository) -> Result<(Settings, Option<(Connection, Workspace)>)> {
    let scope = r.snapshot_scope()?;
    let calendar = scope.visible.map(|c| (c, scope.active));
    Ok((scope.settings, calendar))
}

/// Calendar meeting `id`'s card as the main window shows the meeting, from the visible account,
/// with its start: `None` when it is hidden or no Teams meeting to go to.
fn event_card(
    r: &Repository,
    calendar: Option<&(Connection, Workspace)>,
    id: &str,
) -> Option<(Alert, i64)> {
    let (c, w) = calendar?;
    let e = r.record("event", id, Some(&c.id), None).ok()?;
    let start = span(&e).0;
    (record_selected(&e, w) && source_permitted(&e, c) && alertable(&e))
        .then(|| (alert_of(&e, format!("{id}@{start}"), &c.id), start))
}

/// The card of a Teams call that is no calendar meeting (`call:<stamp>`, its ad-hoc meeting's
/// id): titled and with the people the call window shows, else "Teams call · 14:05".
fn call_card(key: String, title: Option<&str>, people: &[String], start: i64, zone: &str) -> Alert {
    Alert {
        key,
        title: meetings::adhoc_title(title, crate::recording::TEAMS_CALL, start, zone),
        start: iso(start),
        people: people
            .iter()
            .take(FACES)
            .map(|name| Person {
                name: name.clone(),
                address: String::new(),
            })
            .collect(),
        attendees: people.len(),
        kind: AlertKind::Call,
        in_call: true,
        record: RecordOffer::Ask,
        ..Default::default()
    }
}

/// A card's meeting as the calendar has it now, while the main window shows it: from the card's
/// account, which is the visible one, and a calendar the workspace includes.
fn current_event(
    r: &Repository,
    calendar: Option<&(Connection, Workspace)>,
    a: &Alert,
) -> Option<Record> {
    let (c, w) = calendar?;
    if a.account != c.id {
        return None;
    }
    let e = r.record("event", &a.event_id, Some(&c.id), None).ok()?;
    (record_selected(&e, w) && source_permitted(&e, c)).then_some(e)
}

impl Core {
    fn alerts(&self) -> MutexGuard<'_, Alerts> {
        self.meeting_popup
            .alerts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// One turn of the popup at a time. A turn never waits for the window or the main thread
    /// (the worker changes the window, [`Popup::sync`]), so it may be taken anywhere, the
    /// recorder's turn and the main thread included.
    fn popup_turn(&self) -> MutexGuard<'_, ()> {
        self.meeting_popup
            .turn
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The background loop's look: open cards follow the calendar, the meetings that became due
    /// pop up, and the window opens, changes or closes to match, again each round until it has
    /// drawn the latest list.
    pub(crate) fn meeting_alerts_round(&self, now: i64) {
        let _turn = self.popup_turn();
        if let Err(e) = self.refresh_alerts(now) {
            log::warn!("meeting popup: the calendar wasn't read: {}", e.message);
        }
        self.meeting_popup.sync(now);
    }

    /// After a change made in Connect (signed out, another account or workspace, calendars left
    /// out, the popup turned off), open cards follow at once rather than at the next round.
    pub(crate) fn meeting_alerts_after_change(&self, now: i64) {
        let real = self.alerts().open().iter().any(|a| !a.preview);
        if real {
            self.meeting_alerts_round(now);
        }
    }

    /// Brings the list up to date with the calendar ([`Alerts::step`]).
    fn refresh_alerts(&self, now: i64) -> Result<()> {
        let on = self.recording_on();
        let r = self.repo()?;
        let (s, calendar) = calendar_of(&r)?;
        let recording = record_offer(on, &s);
        // With Ask, a meeting's card shows at its start even while the reminder popup is off.
        let lead = if s.meeting_popup {
            Some(s.meeting_popup_min)
        } else {
            (recording == Some(RecordOffer::Ask)).then_some(0)
        };
        let due_events = match (&calendar, lead) {
            (Some((c, w)), Some(lead)) => r
                .events_starting(&c.id, now - LATE, now + lead * 60)?
                .into_iter()
                .filter(|e| record_selected(e, w) && source_permitted(e, c))
                .collect(),
            _ => Vec::new(),
        };
        let account = calendar.as_ref().map_or("", |(c, _)| c.id.as_str());
        let mut alerts = self.alerts();
        alerts.recording = recording;
        alerts.arm_gone = on && matches!(self.recorder_state(), RecorderState::Idle { .. });
        alerts.step(now, lead, &due_events, account, |a| {
            current_event(&r, calendar.as_ref(), a)
        });
        Ok(())
    }

    /// Settings › Notifications › Preview: a sample meeting in the popup, at the lead time chosen.
    /// Says so when the window can't open.
    pub(crate) fn popup_preview(&self, now: i64) -> Result<Value> {
        let key = {
            let _turn = self.popup_turn();
            let lead = self.repo()?.settings()?.meeting_popup_min;
            self.alerts().preview(now, lead)
        };
        // Waited for outside the turn: the worker may wait for the main thread.
        if let Err(e) = self.meeting_popup.sync_wait(now) {
            let _turn = self.popup_turn();
            self.alerts().remove(&key);
            return Err(e);
        }
        Ok(json!({"shown": true}))
    }

    /// What the popup window draws: the meetings as the calendar has them now, which list this
    /// is (`revision`, for `meeting_alert_fit`), the time zone and the theme. The window closes
    /// when nothing is left.
    pub(crate) fn popup_view(&self, now: i64) -> Result<Value> {
        let _turn = self.popup_turn();
        self.refresh_alerts(now)?;
        if self.alerts().open().is_empty() {
            self.meeting_popup.sync(now);
        }
        self.popup_list()
    }

    fn popup_list(&self) -> Result<Value> {
        let on = self.recording_on();
        let s = self.repo()?.settings()?;
        let alerts = self.alerts();
        let mut view = json!({
            "alerts": alerts.open(),
            "revision": alerts.revision(),
            "timeZone": s.time_zone,
            "theme": s.theme,
        });
        // The Recording card's "Let people know you're recording" (Settings › Recording).
        if on {
            view["remindTell"] = json!(s.meetings.recording.remind_tell);
        }
        Ok(view)
    }

    /// Join (opens the meeting's Teams link) or Close one meeting. Join follows the calendar
    /// first: a meeting cancelled, moved or hidden since it popped up leaves instead, and Join
    /// says why. While recording is on, also the recording cards' actions ([`Self::popup_record`]).
    pub(crate) fn popup_act(&self, key: &str, action: &str, now: i64) -> Result<Value> {
        let recording = RECORDING_ACTIONS.contains(&action) && self.recording_on();
        if !matches!(action, "join" | "close") && !recording {
            return Err(WorkspaceError::new("validation", "Choose Join or Close."));
        }
        if recording {
            return self.popup_record(key, action, now);
        }
        let _turn = self.popup_turn();
        if action == "join" {
            self.refresh_alerts(now)?;
            let Some(alert) = self.alerts().find(key).cloned() else {
                return Err(WorkspaceError::new(
                    "validation",
                    "This meeting was cancelled or moved, or this workspace doesn't show it now.",
                ));
            };
            if !alert.preview {
                self.open_link(&self.alert_join_url(&alert)?)?;
            }
        }
        self.alerts().remove(key);
        if self.alerts().open().is_empty() {
            self.meeting_popup.sync(now);
        }
        self.popup_list()
    }

    /// A recording card's action: Join & record (opens the meeting's Teams link, then arms it;
    /// nothing is armed when the link doesn't open), Record, Not now, Cancel, Stop or Don't
    /// record. The recorder is never called within a popup turn: what it says comes back through
    /// one ([`Self::popup_heard`]).
    fn popup_record(&self, key: &str, action: &str, now: i64) -> Result<Value> {
        let recorder = self.recorder().ok_or_else(|| {
            WorkspaceError::new("recording_off", "Meeting recording isn't ready yet.")
        })?;
        let card = {
            let _turn = self.popup_turn();
            if action == "join_record" {
                self.refresh_alerts(now)?;
            }
            self.alerts().find(key).cloned()
        };
        match (&card, action) {
            (None, "join_record") => {
                return Err(WorkspaceError::new(
                    "validation",
                    "This meeting was cancelled or moved, or this workspace doesn't show it now.",
                ))
            }
            (None, _) => {}
            (Some(card), "join_record") => {
                // Teams opens only when the recording can arm.
                recorder.check_ready()?;
                self.open_link(&self.alert_join_url(card)?)?;
                recorder.join_record(card.event_id.clone())?;
            }
            (Some(card), "record") => {
                recorder.record_now(card.kind.is_meeting().then(|| card.event_id.clone()))?
            }
            (Some(_), "cancel") => recorder.cancel(),
            (Some(_), "stop") => recorder.stop(),
            (Some(card), "dont_record") => recorder.skip(card.event_id.clone()),
            (Some(_), _) => {}
        }
        let _turn = self.popup_turn();
        {
            let mut alerts = self.alerts();
            match action {
                // With no call on, the arm waits for the next one (a recording that started
                // already says so).
                "join_record" | "record" => alerts.change(key, |a| {
                    if a.phase == Phase::Offer {
                        a.phase = Phase::Waiting;
                    }
                }),
                "cancel" => alerts.change(key, |a| {
                    if a.phase == Phase::Waiting {
                        a.phase = Phase::Offer;
                    }
                }),
                "dont_record" => alerts.change(key, |a| {
                    a.dont = true;
                    a.record = offer_for(a.record, true);
                }),
                // Not now (the call stays shown, so it isn't offered again) and Stop.
                _ => {
                    alerts.remove(key);
                    true
                }
            };
        }
        if self.alerts().open().is_empty() {
            self.meeting_popup.sync(now);
        }
        self.popup_list()
    }

    /// What the recorder said, on the popup at once rather than at the next round: a call
    /// nobody chose to record is offered (its meeting's card with Record, or an ad-hoc call's
    /// card once per call); a recording that starts shows its card; one that stops, or a call
    /// that ends, takes its cards. Runs within the recorder's turn (`RecorderSink::emit`), and on
    /// the main thread when Connect quits: it changes the list and leaves the window to the
    /// worker, never waiting for it. `title` is a started recording's meeting title.
    pub(crate) fn popup_heard(&self, e: &RecorderEvent, title: &str) {
        let on = self.recording_on();
        let _turn = self.popup_turn();
        let changed = match e {
            RecorderEvent::Offer(call) if on => self.offer_call(call),
            RecorderEvent::Started { meeting_id, .. } if on => {
                self.show_recording(meeting_id, title)
            }
            RecorderEvent::Stopped { meeting_id, .. } => Ok(self
                .alerts()
                .drop_where(|a| matches!(a.phase, Phase::Recording { .. }) && a.is_of(meeting_id))),
            RecorderEvent::CallEnded { .. } => Ok(self
                .alerts()
                .drop_where(|a| a.in_call && a.phase == Phase::Offer)),
            _ => Ok(false),
        };
        match changed {
            Ok(true) => self.meeting_popup.sync(now()),
            Ok(false) => {}
            Err(e) => log::warn!(
                "meeting popup: the recorder's news wasn't shown: {}",
                e.message
            ),
        }
    }

    /// A call nobody chose to record: its meeting's card offers Record (and pops up again if it
    /// was closed); a call that is no meeting gets its own card, once.
    fn offer_call(&self, call: &CallInfo) -> Result<bool> {
        let r = self.repo()?;
        let (s, calendar) = calendar_of(&r)?;
        let mut alerts = self.alerts();
        let Some(id) = &call.meeting_id else {
            let key = format!("call:{}", call.stamp);
            if alerts.shown.contains_key(&(String::new(), key.clone())) {
                return Ok(false);
            }
            let card = call_card(
                key,
                call.title.as_deref(),
                &call.people,
                call.started,
                &s.time_zone,
            );
            alerts.add(card, "", call.started);
            return Ok(true);
        };
        let open = alerts
            .open
            .iter()
            .find(|a| a.is_of(id))
            .map(|a| a.key.clone());
        if let Some(key) = open {
            return Ok(alerts.change(&key, |a| {
                a.in_call = true;
                a.phase = Phase::Offer;
            }));
        }
        let Some((card, start)) = event_card(&r, calendar.as_ref(), id) else {
            return Ok(false);
        };
        let account = card.account.clone();
        let offer = record_offer(true, &s).unwrap_or_default();
        alerts.add(
            Alert {
                in_call: true,
                record: offer,
                ..card
            },
            &account,
            start,
        );
        Ok(true)
    }

    /// A recording started into meeting record `meeting_id`: its card says so, a new one when
    /// none is open.
    fn show_recording(&self, meeting_id: &str, title: &str) -> Result<bool> {
        let since = match self.recorder_state() {
            RecorderState::Recording { since, .. } => since,
            _ => now(),
        };
        let recording = Phase::Recording { since };
        let r = self.repo()?;
        let (s, calendar) = calendar_of(&r)?;
        let mut alerts = self.alerts();
        let open = alerts
            .open
            .iter()
            .find(|a| a.is_of(meeting_id))
            .map(|a| a.key.clone());
        if let Some(key) = open {
            return Ok(alerts.change(&key, |a| {
                a.in_call = true;
                a.phase = recording;
            }));
        }
        let (card, account, start) = if meeting_id.starts_with("call:") {
            let title = Some(title).filter(|t| !t.is_empty());
            let card = call_card(meeting_id.into(), title, &[], since, &s.time_zone);
            (card, String::new(), since)
        } else {
            let Some((card, start)) = event_card(&r, calendar.as_ref(), meeting_id) else {
                return Ok(false);
            };
            let account = card.account.clone();
            (card, account, start)
        };
        alerts.add(
            Alert {
                in_call: true,
                phase: recording,
                record: record_offer(true, &s).unwrap_or_default(),
                ..card
            },
            &account,
            start,
        );
        Ok(true)
    }

    /// Opens a meeting's Teams link (tests keep it instead).
    fn open_link(&self, url: &str) -> Result<()> {
        #[cfg(test)]
        {
            let mut opener = self
                .meeting_popup
                .opener
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if opener.fail {
                return Err(WorkspaceError::new("io", "Cannot open the system browser."));
            }
            opener.opened.push(url.into());
            Ok(())
        }
        #[cfg(not(test))]
        graph::open_url(url)
    }

    /// The meeting's Teams link as the calendar has it now, while the main window shows it.
    fn alert_join_url(&self, alert: &Alert) -> Result<String> {
        let r = self.repo()?;
        let (_, calendar) = calendar_of(&r)?;
        current_event(&r, calendar.as_ref(), alert)
            .as_ref()
            .and_then(teams_link)
            .map(String::from)
            .ok_or_else(|| WorkspaceError::new("validation", "This meeting has no Teams link now."))
    }

    /// The popup window closed by itself (⌘W): what it listed goes with it. Runs on the main
    /// thread, so it takes no turn.
    pub(crate) fn popup_closed(&self) {
        self.alerts().clear();
    }

    /// The window drew list `revision`; a late answer about an older list changes nothing.
    pub(crate) fn popup_drawn(&self, revision: u64) {
        let mut a = self.alerts();
        a.drawn = a.drawn.max(revision);
    }
}

/// Builds the popup hidden in the top-right corner of the main screen; the page shows it once
/// it has drawn and asked for its height (`meeting_alert_fit`), so it never flashes empty. It
/// floats over other apps and every desktop without taking the keyboard from the app in front.
fn open_window(app: &tauri::AppHandle) -> tauri::Result<()> {
    let builder = tauri::WebviewWindowBuilder::new(
        app,
        LABEL,
        tauri::WebviewUrl::App("meeting-alert.html".into()),
    )
    .title("Meeting")
    .inner_size(WIDTH, 160.0)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .always_on_top(true)
    .visible_on_all_workspaces(true)
    .skip_taskbar(true)
    .focused(false)
    .visible(false)
    .shadow(true);
    // A titled window with its title and buttons hidden keeps the system's rounded corners;
    // elsewhere the popup has no frame.
    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true)
        .accept_first_mouse(true);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.decorations(false);
    let builder = match crate::frame_windows::browser_args(app.config()) {
        Some(args) => builder.additional_browser_args(&args),
        None => builder,
    };
    let window = builder.build()?;
    if let Some((x, y)) = corner(&window, WIDTH) {
        let _ = window.set_position(tauri::LogicalPosition::new(x, y));
    }
    #[cfg(target_os = "macos")]
    {
        let w = window.clone();
        let _ = window.run_on_main_thread(move || mac::float(&w));
    }
    // Shown anyway if the page never asks for its height.
    let w = window.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        if !w.is_visible().unwrap_or(true) {
            show_beside(&w);
        }
    });
    Ok(())
}

/// Shows the popup and leaves the keyboard with the app in front. On Windows `show` would take it:
/// tao forgets `focused(false)` once a window is made.
fn show_beside(window: &tauri::WebviewWindow) {
    #[cfg(windows)]
    if let Ok(handle) = window.hwnd() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{ShowWindowAsync, SW_SHOWNOACTIVATE};
        // SAFETY: the handle of a window of this process; one closed meanwhile only fails the call.
        let _ = unsafe { ShowWindowAsync(HWND(handle.0), SW_SHOWNOACTIVATE) };
        return;
    }
    let _ = window.show();
}

/// The popup's top-left corner, logical pixels: the top-right of the work area of the screen it
/// is on (the main one when it has none yet).
fn corner(window: &tauri::WebviewWindow, width: f64) -> Option<(f64, f64)> {
    let monitor = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())?;
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    let right = f64::from(area.position.x) / scale + f64::from(area.size.width) / scale;
    let top = f64::from(area.position.y) / scale;
    Some((right - width - MARGIN, top + MARGIN))
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSApplicationActivationOptions, NSRunningApplication, NSWindow, NSWindowButton,
        NSWindowCollectionBehavior,
    };
    use objc2_core_graphics::{kCGNullWindowID, CGWindowListCopyWindowInfo, CGWindowListOption};
    use objc2_foundation::{ns_string, NSArray, NSDictionary, NSNumber, NSString};
    use std::time::{Duration, Instant};
    use tauri::Manager;

    /// How long a closing popup waits, at most, for another app to come forward.
    const AWAY_WAIT: Duration = Duration::from_millis(1_500);
    /// How often it looks meanwhile.
    const AWAY_LOOK: Duration = Duration::from_millis(15);

    /// Whether Connect is the active app. `NSRunningApplication` answers from any thread.
    fn connect_active() -> bool {
        NSRunningApplication::currentApplication().isActive()
    }

    /// The popup is about to close. A click on it made Connect the active app; when the person
    /// came from another app (its window is in front of Connect's), AppKit would hand the key
    /// window to Connect's main window the moment the popup goes, bringing it forward until that
    /// app (which Close gives the keyboard back to) or Teams (after Join) comes back. So the
    /// popup turns invisible at once and is left to close once Connect isn't the active app, for
    /// [`AWAY_WAIT`] at most. Runs on the popup's worker, never the main thread: the activation
    /// it waits for happens there.
    pub fn wait_until_away(app: &tauri::AppHandle) {
        if !connect_active() || app_before_click().is_none() {
            return;
        }
        if let Some(w) = app.get_webview_window(super::LABEL) {
            let window = w.clone();
            let _ = w.run_on_main_thread(move || fade_out(&window));
        }
        let until = Instant::now() + AWAY_WAIT;
        while connect_active() && Instant::now() < until {
            std::thread::sleep(AWAY_LOOK);
        }
    }

    /// Hides the popup without ordering it out: that would hand the key window on too.
    fn fade_out(window: &tauri::WebviewWindow) {
        let Ok(ptr) = window.ns_window() else { return };
        if ptr.is_null() {
            return;
        }
        // SAFETY: as in `float`: the window's live NSWindow, on the main thread.
        let ns: &NSWindow = unsafe { &*ptr.cast::<NSWindow>() };
        ns.setAlphaValue(0.0);
        ns.setIgnoresMouseEvents(true);
    }

    /// The app whose window was in front before a click on the popup made Connect active: the
    /// owner of the frontmost normal window on screen (the popup floats above them, so it isn't
    /// one). None when that window is Connect's own: the person was in Connect.
    pub fn app_before_click() -> Option<i32> {
        let list = CGWindowListCopyWindowInfo(
            CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
            kCGNullWindowID,
        )?;
        // SAFETY: a CFArray of CFDictionary is toll-free bridged with NSArray of NSDictionary,
        // and `list` outlives the borrow.
        let windows: &NSArray<NSDictionary<NSString, AnyObject>> =
            unsafe { &*(&*list as *const objc2_core_foundation::CFArray).cast() };
        let me = std::process::id() as i32;
        for w in windows.iter() {
            let number = |key: &NSString| {
                w.objectForKey(key)
                    .and_then(|v| v.downcast::<NSNumber>().ok())
                    .map(|n| n.intValue())
            };
            if number(ns_string!("kCGWindowLayer")) != Some(0) {
                continue;
            }
            let pid = number(ns_string!("kCGWindowOwnerPID"))?;
            return (pid != me).then_some(pid);
        }
        None
    }

    /// Makes app `pid` the active one again, its windows as they were.
    pub fn activate(pid: i32) {
        if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) {
            app.activateWithOptions(NSApplicationActivationOptions::empty());
        }
    }

    /// Hides the title bar's buttons and lets the popup show over full-screen apps too.
    pub fn float(window: &tauri::WebviewWindow) {
        let Ok(ptr) = window.ns_window() else { return };
        if ptr.is_null() {
            return;
        }
        // SAFETY: Tauri's `ns_window` is the window's live NSWindow, and this runs on the main
        // thread (`run_on_main_thread`), where AppKit wants it.
        let ns: &NSWindow = unsafe { &*ptr.cast::<NSWindow>() };
        for b in [
            NSWindowButton::CloseButton,
            NSWindowButton::MiniaturizeButton,
            NSWindowButton::ZoomButton,
        ] {
            if let Some(button) = ns.standardWindowButton(b) {
                button.setHidden(true);
            }
        }
        ns.setCollectionBehavior(
            ns.collectionBehavior()
                | NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
    }
}

fn popup_only(window: &tauri::WebviewWindow) -> Result<()> {
    if window.label() == LABEL {
        Ok(())
    } else {
        Err(WorkspaceError::new(
            "permission_required",
            "Only the meeting popup can do this.",
        ))
    }
}

fn core_of(state: &WorkspaceState) -> Result<&std::sync::Arc<Core>> {
    state.core.as_ref().ok_or_else(|| {
        WorkspaceError::new("storage_unavailable", "Workspace storage is unavailable.")
    })
}

/// The popup's meetings, time zone and theme.
#[tauri::command]
pub async fn meeting_alert_state(
    state: tauri::State<'_, WorkspaceState>,
    call: tauri::ipc::Request<'_>,
    window: tauri::WebviewWindow,
) -> Result<Value> {
    crate::plugins::caller::require_main_frame(&call)?;
    popup_only(&window)?;
    core_of(&state)?.popup_view(now())
}

/// Join or Close one meeting of the popup; answers what it lists then.
#[tauri::command]
pub async fn meeting_alert_act(
    state: tauri::State<'_, WorkspaceState>,
    call: tauri::ipc::Request<'_>,
    window: tauri::WebviewWindow,
    key: String,
    action: String,
) -> Result<Value> {
    crate::plugins::caller::require_main_frame(&call)?;
    popup_only(&window)?;
    // Which app was in front before the click, read before the popup can close.
    #[cfg(target_os = "macos")]
    let back = gives_focus_back(&action)
        .then(mac::app_before_click)
        .flatten();
    let out = core_of(&state)?.popup_act(&key, &action, now())?;
    #[cfg(target_os = "macos")]
    if let Some(pid) = back {
        let _ = window
            .app_handle()
            .run_on_main_thread(move || mac::activate(pid));
    }
    Ok(out)
}

/// The popup drew list `revision` (`meeting_alert_state`): sizes it to what it drew (`height`,
/// logical pixels), keeps it in the top-right corner and shows it.
#[tauri::command]
pub async fn meeting_alert_fit(
    state: tauri::State<'_, WorkspaceState>,
    call: tauri::ipc::Request<'_>,
    window: tauri::WebviewWindow,
    height: f64,
    revision: u64,
) -> Result<Value> {
    crate::plugins::caller::require_main_frame(&call)?;
    popup_only(&window)?;
    core_of(&state)?.popup_drawn(revision);
    let height = if height.is_finite() {
        height.clamp(MIN_HEIGHT, MAX_HEIGHT)
    } else {
        MIN_HEIGHT
    };
    let _ = window.set_size(tauri::LogicalSize::new(WIDTH, height));
    if let Some((x, y)) = corner(&window, WIDTH) {
        let _ = window.set_position(tauri::LogicalPosition::new(x, y));
    }
    if !window.is_visible().unwrap_or(false) {
        show_beside(&window);
    }
    Ok(json!({"height": height}))
}

/// A window is asked to close: when it is the popup (⌘W), what it listed goes with it. The popup's
/// own closing when nothing is left (`destroy`) doesn't ask.
pub fn window_closed(window: &tauri::Window) {
    if window.label() != LABEL {
        return;
    }
    if let Some(state) = window.try_state::<WorkspaceState>() {
        if let Some(core) = &state.core {
            core.popup_closed();
        }
    }
}

#[cfg(test)]
mod tests;
