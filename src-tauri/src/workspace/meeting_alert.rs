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
use super::{
    graph,
    models::*,
    repository::{record_selected, source_permitted, Repository},
    Core, WorkspaceState,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use tauri::Manager;

/// The popup window's label.
pub const LABEL: &str = "meeting-alert";
/// The popup window's commands: the only ones it may run.
pub const COMMANDS: [&str; 3] = [
    "meeting_alert_state",
    "meeting_alert_act",
    "meeting_alert_fit",
];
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

/// One meeting the popup lists. No join link reaches the window: Join goes back by `key`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
}

/// Someone invited: the name gives the initials, the address the colour, as elsewhere in Connect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Person {
    pub name: String,
    pub address: String,
}

/// The popup's list, and the lock that takes its turns (a round, Join or Close, Preview, a read)
/// one at a time, so a turn's window change always follows the list that turn left.
#[derive(Debug, Default)]
pub struct Popup {
    turn: Mutex<()>,
    alerts: Mutex<Alerts>,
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
}

/// Whether a calendar event gets a popup at all: a Teams meeting (one with a Teams join link)
/// that isn't cancelled, declined or all-day. A meeting without one has nothing to join from it.
pub fn alertable(event: &Record) -> bool {
    let d = &event.data;
    let declined = d["response"]
        .as_str()
        .is_some_and(|r| r.eq_ignore_ascii_case("declined"));
    teams_link(event).is_some() && d["allDay"] != true && d["cancelled"] != true && !declined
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
    }
}

impl Alerts {
    /// One look at `now`. Open cards follow the calendar first: `current` gives a card's meeting
    /// as the main window shows it now, `None` once it is gone or hidden (signed out, another
    /// account or workspace, its calendar left out). A card leaves when its meeting is no longer
    /// a Teams meeting to go to (cancelled, declined, no link), moved to another time or over;
    /// otherwise it shows the meeting's latest title and people. Then the meetings in `due_events`
    /// that became due pop up, from `account`. `lead_min` is `None` while the popup is off, which
    /// clears the list but a preview. Returns whether the list changed.
    pub fn step(
        &mut self,
        now: i64,
        lead_min: Option<i64>,
        due_events: &[Record],
        account: &str,
        current: impl Fn(&Alert) -> Option<Record>,
    ) -> bool {
        self.shown.retain(|_, start| *start > now - KEEP_SHOWN);
        let mut open: Vec<Alert> = self
            .open
            .iter()
            .filter_map(|a| {
                if a.preview {
                    return Some(a.clone());
                }
                lead_min?;
                let e = current(a)?;
                let (start, end) = span(&e);
                let still =
                    alertable(&e) && start == graph::timestamp(&a.start) && (end <= 0 || now < end);
                still.then(|| alert_of(&e, a.key.clone(), &a.account))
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
                    open.push(alert_of(e, key, account));
                }
            }
        }
        open.sort_by_key(|a| (graph::timestamp(&a.start), a.key.clone()));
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
        let at = |t: i64| {
            chrono::DateTime::from_timestamp(t, 0)
                .map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
                .unwrap_or_default()
        };
        let key = format!("preview@{now}");
        self.open.retain(|a| !a.preview);
        self.open.insert(
            0,
            Alert {
                key: key.clone(),
                event_id: String::new(),
                account: String::new(),
                title: "Weekly team sync".into(),
                start: at(start),
                end: at(start + 30 * 60),
                organizer: None,
                people: Vec::new(),
                attendees: 0,
                attendees_partial: false,
                preview: true,
            },
        );
        self.revision += 1;
        key
    }

    pub fn find(&self, key: &str) -> Option<&Alert> {
        self.open.iter().find(|a| a.key == key)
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

/// The calendar the popup reads, as the main window shows it: the settings, and the active
/// workspace with its signed-in account (`None` while there is none: signed out, disconnected,
/// asking to sign in again or another account's workspace).
fn calendar_of(r: &Repository) -> Result<(Settings, Option<(Connection, Workspace)>)> {
    let scope = r.snapshot_scope()?;
    let calendar = scope.visible.map(|c| (c, scope.active));
    Ok((scope.settings, calendar))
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

    /// One turn of the popup at a time. Never taken on the main thread: a turn can wait on it
    /// for a window change.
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
        if let Err(e) = self.sync_alert_window(now) {
            log::warn!("meeting popup: {}", e.message);
        }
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
        let r = self.repo()?;
        let (s, calendar) = calendar_of(&r)?;
        let lead = s.meeting_popup.then_some(s.meeting_popup_min);
        let due_events = match (&calendar, lead) {
            (Some((c, w)), Some(lead)) => r
                .events_starting(&c.id, now - LATE, now + lead * 60)?
                .into_iter()
                .filter(|e| record_selected(e, w) && source_permitted(e, c))
                .collect(),
            _ => Vec::new(),
        };
        let account = calendar.as_ref().map_or("", |(c, _)| c.id.as_str());
        self.alerts().step(now, lead, &due_events, account, |a| {
            current_event(&r, calendar.as_ref(), a)
        });
        Ok(())
    }

    /// Settings › Notifications › Preview: a sample meeting in the popup, at the lead time chosen.
    /// Says so when the window can't open.
    pub(crate) fn popup_preview(&self, now: i64) -> Result<Value> {
        let _turn = self.popup_turn();
        let lead = self.repo()?.settings()?.meeting_popup_min;
        let key = self.alerts().preview(now, lead);
        if let Err(e) = self.sync_alert_window(now) {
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
            self.sync_alert_window(now)?;
        }
        self.popup_list()
    }

    fn popup_list(&self) -> Result<Value> {
        let s = self.repo()?.settings()?;
        let alerts = self.alerts();
        Ok(json!({
            "alerts": alerts.open(),
            "revision": alerts.revision(),
            "timeZone": s.time_zone,
            "theme": s.theme,
        }))
    }

    /// Join (opens the meeting's Teams link) or Close one meeting. Join follows the calendar
    /// first: a meeting cancelled, moved or hidden since it popped up leaves instead, and Join
    /// says why.
    pub(crate) fn popup_act(&self, key: &str, action: &str, now: i64) -> Result<Value> {
        if !matches!(action, "join" | "close") {
            return Err(WorkspaceError::new("validation", "Choose Join or Close."));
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
                graph::open_url(&self.alert_join_url(&alert)?)?;
            }
        }
        self.alerts().remove(key);
        if self.alerts().open().is_empty() {
            self.sync_alert_window(now)?;
        }
        self.popup_list()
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

    /// Makes the window match the list, within a turn so it reads the list that turn left: closes
    /// it when the list is empty, opens it when it is missing, and tells it to draw again until it
    /// says it drew the latest list; one that hasn't within [`REDRAW_WAIT`] seconds closes and
    /// opens anew at the next round. Nothing happens without an application (unit tests).
    fn sync_alert_window(&self, now: i64) -> Result<()> {
        let Some(app) = self.app.clone() else {
            return Ok(());
        };
        let (empty, waited) = {
            let mut a = self.alerts();
            a.waiting_since = if a.undrawn() {
                a.waiting_since.or(Some(now))
            } else {
                None
            };
            (a.open.is_empty(), a.waiting_since.map(|t| now - t))
        };
        match app.get_webview_window(LABEL) {
            Some(w) if empty => {
                let _ = w.destroy();
            }
            None if empty => {}
            Some(w) => match waited {
                None => {}
                Some(waited) if waited >= REDRAW_WAIT => {
                    log::warn!("meeting popup: the window didn't draw its list; it opens again");
                    let _ = w.destroy();
                    self.alerts().waiting_since = None;
                }
                Some(_) => {
                    use tauri::Emitter;
                    let _ = app.emit_to(LABEL, "meeting-alert:changed", ());
                }
            },
            None => {
                open_window(&app).map_err(|e| {
                    WorkspaceError::new("io", format!("The meeting popup didn't open: {e}"))
                })?;
                self.alerts().waiting_since = Some(now);
            }
        }
        Ok(())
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
            let _ = w.show();
        }
    });
    Ok(())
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
    use objc2_app_kit::{NSWindow, NSWindowButton, NSWindowCollectionBehavior};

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
    core_of(&state)?.popup_act(&key, &action, now())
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
        let _ = window.show();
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
