//! The meeting popup: a small window over other apps as a Teams meeting starts, with Join
//! and Close (Settings › Notifications › Meeting popup; Echo asks the same way). It works while
//! Connect's main window is hidden: the background loop picks the meetings due
//! ([`Core::meeting_alerts_round`]) and opens the `meeting-alert` window (`ui/meeting-alert.html`),
//! which reads what to list with `meeting_alert_state`, answers with `meeting_alert_act` and asks
//! for its height with `meeting_alert_fit`. Each occurrence pops up once; what was shown is kept
//! in memory, so a restart within the window shows a meeting again.
use super::{
    graph,
    models::*,
    repository::{record_selected, source_permitted},
    Core, WorkspaceState,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use tauri::Manager;

/// The popup window's label.
pub const LABEL: &str = "meeting-alert";
/// The lead times Settings offers, in minutes before the start; 0 (at the start) by default.
pub const LEAD_MIN: [i64; 6] = [0, 1, 2, 5, 10, 15];
/// A meeting that already started still pops up this long after its start: Connect was asleep,
/// or launched at login just after it began.
pub const LATE: i64 = 5 * 60;
/// The background loop looks for due meetings every this many ticks (seconds).
pub const ROUND_TICKS: u64 = 5;
/// Shown occurrences are remembered this long after their start.
const KEEP_SHOWN: i64 = 24 * 3600;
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
    pub title: String,
    pub start: String,
    pub end: String,
    pub organizer: Option<String>,
    /// The first people invited, rooms left out, for their faces (initials).
    pub people: Vec<Person>,
    /// How many people are invited, rooms left out.
    pub attendees: usize,
    /// The sample Settings › Notifications shows; Join only closes it.
    pub preview: bool,
}

/// Someone invited: the name gives the initials, the address the colour, as elsewhere in Connect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Person {
    pub name: String,
    pub address: String,
}

/// What the popup has shown and what its window lists now.
#[derive(Debug, Default)]
pub struct Alerts {
    /// Occurrences already shown (`key` → start), so each pops up once.
    shown: HashMap<String, i64>,
    /// What the window lists, soonest first.
    open: Vec<Alert>,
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
    let start = graph::timestamp(event.data["start"].as_str().unwrap_or(""));
    let end = graph::timestamp(event.data["end"].as_str().unwrap_or(""));
    start > 0
        && alertable(event)
        && now >= start - lead_min * 60
        && now < start + LATE
        && (end <= 0 || now < end)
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

fn alert_of(event: &Record, key: String) -> Alert {
    let d = &event.data;
    // The calendar keeps the first 50 people; `attendeeCount` counts them all.
    let listed = d["attendees"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let invited: Vec<&Value> = listed.iter().filter(|a| a["type"] != "resource").collect();
    let unlisted = usize::try_from(d["attendeeCount"].as_u64().unwrap_or(0))
        .unwrap_or(0)
        .saturating_sub(listed.len());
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
        title: text(&d["title"]).unwrap_or_else(|| "Untitled meeting".into()),
        start: d["start"].as_str().unwrap_or("").into(),
        end: d["end"].as_str().unwrap_or("").into(),
        organizer: text(&d["organizer"]["name"]).or_else(|| text(&d["organizer"]["address"])),
        people,
        attendees: invited.len() + unlisted,
        preview: false,
    }
}

impl Alerts {
    /// One look at `now` over the account's events that start around it: drops what ended and
    /// adds the meetings that became due. `lead_min` is `None` while the popup is off, which
    /// clears the list but a preview. Returns whether the list changed.
    pub fn step(&mut self, events: &[Record], now: i64, lead_min: Option<i64>) -> bool {
        self.shown.retain(|_, start| *start > now - KEEP_SHOWN);
        let before = self.open.len();
        self.open.retain(|a| {
            let end = graph::timestamp(&a.end);
            a.preview || (lead_min.is_some() && (end <= 0 || end > now))
        });
        let mut changed = self.open.len() != before;
        let Some(lead) = lead_min else {
            return changed;
        };
        for e in events.iter().filter(|e| due(e, now, lead)) {
            let start = graph::timestamp(e.data["start"].as_str().unwrap_or(""));
            let key = format!("{}@{start}", e.id);
            if self.shown.insert(key.clone(), start).is_none() {
                self.open.push(alert_of(e, key));
                changed = true;
            }
        }
        self.open
            .sort_by_key(|a| (graph::timestamp(&a.start), a.key.clone()));
        changed
    }

    /// Replaces any earlier preview with a sample meeting starting `lead_min` minutes from `now`.
    pub fn preview(&mut self, now: i64, lead_min: i64) {
        let start = now + lead_min * 60;
        let at = |t: i64| {
            chrono::DateTime::from_timestamp(t, 0)
                .map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string())
                .unwrap_or_default()
        };
        self.open.retain(|a| !a.preview);
        self.open.insert(
            0,
            Alert {
                key: format!("preview@{now}"),
                event_id: String::new(),
                title: "Weekly team sync".into(),
                start: at(start),
                end: at(start + 30 * 60),
                organizer: None,
                people: Vec::new(),
                attendees: 0,
                preview: true,
            },
        );
    }

    pub fn find(&self, key: &str) -> Option<&Alert> {
        self.open.iter().find(|a| a.key == key)
    }

    pub fn remove(&mut self, key: &str) {
        self.open.retain(|a| a.key != key);
    }

    pub fn clear(&mut self) {
        self.open.clear();
    }

    pub fn open(&self) -> &[Alert] {
        &self.open
    }
}

impl Core {
    fn alerts(&self) -> std::sync::MutexGuard<'_, Alerts> {
        self.meeting_alerts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The background loop's look: the meetings that became due pop up, the ones that ended
    /// leave the popup, and the window opens, changes or closes to match.
    pub(crate) fn meeting_alerts_round(&self, now: i64) {
        let (lead, events) = match self.alert_events(now) {
            Ok(found) => found,
            Err(e) => {
                log::warn!("meeting popup: the calendar wasn't read: {}", e.message);
                return;
            }
        };
        let (changed, count) = {
            let mut alerts = self.alerts();
            (alerts.step(&events, now, lead), alerts.open().len())
        };
        if changed {
            self.sync_alert_window(count);
        }
    }

    /// The lead time (`None` while the popup is off) and the active account's events, as the
    /// active workspace shows them, that start between [`LATE`] ago and the lead time from now.
    fn alert_events(&self, now: i64) -> Result<(Option<i64>, Vec<Record>)> {
        let r = self.repo()?;
        let s = r.settings()?;
        if !s.meeting_popup {
            return Ok((None, Vec::new()));
        }
        let lead = s.meeting_popup_min;
        let Some(c) = s
            .active_connection
            .as_deref()
            .and_then(|id| r.connection(id).ok())
        else {
            return Ok((Some(lead), Vec::new()));
        };
        let w = r.workspace(&s.active_workspace)?;
        if w.archived || w.connection_id.as_deref() != Some(&c.id) {
            return Ok((Some(lead), Vec::new()));
        }
        let events = r
            .events_starting(&c.id, now - LATE, now + lead * 60)?
            .into_iter()
            .filter(|e| record_selected(e, &w) && source_permitted(e, &c))
            .collect();
        Ok((Some(lead), events))
    }

    /// Settings › Notifications › Preview: a sample meeting in the popup, at the lead time chosen.
    pub(crate) fn popup_preview(&self, now: i64) -> Result<Value> {
        let lead = self.repo()?.settings()?.meeting_popup_min;
        let count = {
            let mut alerts = self.alerts();
            alerts.preview(now, lead);
            alerts.open().len()
        };
        self.sync_alert_window(count);
        Ok(json!({"shown": true}))
    }

    /// What the popup window draws: the meetings, the time zone they are shown in and the theme.
    pub(crate) fn popup_view(&self) -> Result<Value> {
        let s = self.repo()?.settings()?;
        Ok(json!({
            "alerts": self.alerts().open(),
            "timeZone": s.time_zone,
            "theme": s.theme,
        }))
    }

    /// Join (opens the meeting's link, a Teams link in the Teams app) or Close one meeting.
    pub(crate) fn popup_act(&self, key: &str, action: &str) -> Result<Value> {
        if !matches!(action, "join" | "close") {
            return Err(WorkspaceError::new("validation", "Choose Join or Close."));
        }
        let Some(alert) = self.alerts().find(key).cloned() else {
            return self.popup_view();
        };
        if action == "join" && !alert.preview {
            let url = self.alert_join_url(&alert)?;
            graph::open_url(&url)?;
        }
        let count = {
            let mut alerts = self.alerts();
            alerts.remove(key);
            alerts.open().len()
        };
        if count == 0 {
            self.sync_alert_window(0);
        }
        self.popup_view()
    }

    /// The meeting's Teams link as the calendar has it now.
    fn alert_join_url(&self, alert: &Alert) -> Result<String> {
        let r = self.repo()?;
        let c = r
            .settings()?
            .active_connection
            .ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
        let event = r.record("event", &alert.event_id, Some(c.as_str()), None)?;
        teams_link(&event)
            .map(String::from)
            .ok_or_else(|| WorkspaceError::new("validation", "This meeting has no Teams link now."))
    }

    /// The popup window closed by itself (⌘W): what it listed goes with it.
    pub(crate) fn popup_closed(&self) {
        self.alerts().clear();
    }

    /// Opens the popup window for `count` meetings, tells an open one to draw again, or closes
    /// it when nothing is left. Nothing happens without an application (unit tests).
    fn sync_alert_window(&self, count: usize) {
        let Some(app) = self.app.clone() else { return };
        match app.get_webview_window(LABEL) {
            Some(w) if count == 0 => {
                let _ = w.destroy();
            }
            Some(_) => {
                use tauri::Emitter;
                let _ = app.emit_to(LABEL, "meeting-alert:changed", ());
            }
            None if count == 0 => {}
            None => {
                if let Err(e) = open_window(&app) {
                    log::warn!("meeting popup: the window didn't open: {e}");
                }
            }
        }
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
    core_of(&state)?.popup_view()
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
    core_of(&state)?.popup_act(&key, &action)
}

/// Sizes the popup to what it drew (`height`, logical pixels), keeps it in the top-right corner
/// and shows it.
#[tauri::command]
pub async fn meeting_alert_fit(
    call: tauri::ipc::Request<'_>,
    window: tauri::WebviewWindow,
    height: f64,
) -> Result<Value> {
    crate::plugins::caller::require_main_frame(&call)?;
    popup_only(&window)?;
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
