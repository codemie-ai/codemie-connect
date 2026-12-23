//! Personal Workspace domain. Installer orchestration continues to belong to the existing JS Engine.
pub mod actions;
mod ai;
mod ai_jobs;
pub(crate) mod analytics;
mod automations;
mod changes;
mod credentials;
#[cfg(target_os = "macos")]
mod curl;
pub mod geometry;
pub mod graph;
pub mod inbox;
mod mail_html;
pub(crate) mod markdown;
pub mod meeting_alert;
pub mod meetings;
pub mod menu_bar;
mod message_html;
pub(crate) mod message_text;
pub mod models;
mod org;
mod paths;
mod pictures;
mod plugin_calls;
pub(crate) mod plugin_data;
mod plugin_m365;
pub mod prompts;
pub(crate) mod reply_context;
pub mod repository;
pub mod schedules;
mod slots;
mod task_provider;
mod task_sync;
pub(crate) mod tasks;
mod today;
pub mod twin;
pub(crate) mod voice;
mod working_hours;

use crate::ai::{
    profiles::{DetectEnv, ProfileCache},
    runner::{ClaudeRunner, CliRunner},
};
use crate::storage::location::Resolved;
use models::*;
use paths::{acquire_lock, Lock, LOCK_WAIT};
pub use paths::{startup, CorePaths};
pub use plugin_data::EventSink;
use repository::Repository;
use serde_json::{json, Value};
use std::{
    fs::File,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, MutexGuard,
    },
    time::{Duration, Instant},
};
use tauri::{Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tokio_util::sync::CancellationToken;

pub struct WorkspaceState {
    pub core: Option<Arc<Core>>,
    /// Why a ready data folder did not open (another Connect owns it, a newer schema, a disk error).
    pub error: Option<String>,
    /// Where startup looked for the data and what it found (DESIGN 8).
    pub resolved: Resolved,
    /// Held by one restart, data-folder change or old-copy removal at a time.
    pub folder_guard: crate::storage::commands::FolderGuard,
}

/// A wait for the repository, or a hold of it, this long is logged with where it happened: every
/// window read waits for the repository, so a long hold is a slow window.
const REPO_SLOW: Duration = Duration::from_millis(500);

/// The repository, held. Dereferences to it; logs the place that held it [`REPO_SLOW`] or longer.
pub struct RepoGuard<'a> {
    guard: MutexGuard<'a, Repository>,
    since: Instant,
    by: &'static std::panic::Location<'static>,
}
impl std::ops::Deref for RepoGuard<'_> {
    type Target = Repository;
    fn deref(&self) -> &Repository {
        &self.guard
    }
}
impl std::ops::DerefMut for RepoGuard<'_> {
    fn deref_mut(&mut self) -> &mut Repository {
        &mut self.guard
    }
}
impl Drop for RepoGuard<'_> {
    fn drop(&mut self) {
        let held = self.since.elapsed();
        if held >= REPO_SLOW {
            log::info!(
                "Repository held {:.1} s at {}:{}",
                held.as_secs_f64(),
                self.by.file(),
                self.by.line()
            );
        }
    }
}

pub struct Core {
    repository: Mutex<Repository>,
    pub paths: CorePaths,
    owner_lock: File,
    /// Held inside a custom data folder, so two Macs can't share one drive.
    connect_lock: Option<File>,
    /// `None` only in unit tests, which have no webview runtime.
    app: Option<tauri::AppHandle>,
    pub auth_attempt: tokio::sync::Mutex<Option<String>>,
    pub auth_error: tokio::sync::Mutex<Option<String>>,
    pub session: tokio::sync::Mutex<graph::Session>,
    pub sync_lock: tokio::sync::Mutex<()>,
    /// Runs Claude for every AI feature (the CLI runner in production).
    runner: Arc<dyn ClaudeRunner>,
    /// Detected Claude profiles, cached for 30 s.
    profiles: ProfileCache,
    /// Cancelled when the app quits, so no Claude process outlives it.
    ai_cancel: CancellationToken,
    /// Job id -> the token of its Claude run, so Stop (`job_cancel`) ends the run at once.
    ai_jobs: Mutex<std::collections::HashMap<String, CancellationToken>>,
    /// The Microsoft reads an AI run makes (full Outlook text); faked in tests.
    graph_reads: Arc<dyn ai_jobs::GraphReads>,
    /// Runs the `codemie` CLI for the analytics page; faked in tests.
    analytics_cli: Arc<dyn analytics::cli::AnalyticsCli>,
    /// The one analytics fetch that may run, with how far it got (`analytics::fetch`).
    analytics_run: Mutex<Option<analytics::fetch::Progress>>,
    /// The analytics store in this Core's data root, opened on first use.
    analytics_store: std::sync::OnceLock<analytics::store::Store>,
    /// The CLI answered `view`, and no call failed since (`Core::cli_supports_view`).
    analytics_supported: AtomicBool,
    /// What `workspace:analytics` carried; tests have no window to hear it.
    #[cfg(test)]
    analytics_events: Mutex<Vec<Value>>,
    /// The session-log lines of failed CLI calls; tests keep them here, not in the user's log.
    #[cfg(test)]
    analytics_log: Mutex<Vec<String>>,
    graph_children: Mutex<std::collections::HashMap<String, tokio::process::Child>>,
    /// `{connectionId}:{calendarId}` -> last full calendarView refresh (unix seconds).
    calendar_refreshed: Mutex<std::collections::HashMap<String, i64>>,
    /// Connection id -> when finding its Teams channels last failed (unix seconds).
    channel_discovery_failed: Mutex<std::collections::HashMap<String, i64>>,
    /// The channel pages the workflow setup screen's preview read (`automation_preview`).
    preview_pages: tokio::sync::Mutex<automations::PreviewPages>,
    /// This sync round's claims: message id -> (workflow id, name, held back) of an outcome
    /// workflow whose run was queued for it, or that holds it back for a later round. Written by
    /// `automations_after_sync`, read once by `twin_after_sync`.
    workflow_claims: Mutex<std::collections::HashMap<String, (String, String, bool)>>,
    /// Held over both hooks of a sync round, so two rounds never share `workflow_claims`. Taken
    /// before any other lock.
    after_sync_hooks: Mutex<()>,
    /// Connection id -> its organisation (`org`), read off the gather path.
    orgs: Mutex<std::collections::HashMap<String, org::Org>>,
    /// Connection ids whose organisation read is under way.
    orgs_reading: Mutex<std::collections::HashSet<String>>,
    mutations: tokio::sync::Mutex<()>,
    pub stop: AtomicBool,
    /// The window runs setup or a CodeMie install; `workspace_installer_busy` is its one writer.
    pub installer_busy: AtomicBool,
    /// Set once Connect's own update has put the new app in place: Connect may quit still
    /// holding the update's flag (`exit_allowed`).
    pub quitting_for_update: AtomicBool,
    /// Set by `quiesce` while the data folder changes: the loop claims nothing and Microsoft
    /// reads stop. Unlike `stop`, `resume` lifts it.
    hold: AtomicBool,
    /// The database is closed for a data-folder change; requests are refused until `resume`.
    paused: AtomicBool,
    /// The background loop is in the middle of a round (claiming jobs, queueing a sync).
    loop_busy: AtomicBool,
    /// Claimed jobs whose executors have not finished.
    jobs_in_flight: AtomicUsize,
    /// `plugins_request` calls running (installs write into the data folder).
    plugin_ops: AtomicUsize,
    /// Twin replies being sent ([`TwinSend`]): an approved burst, a follow-up, an automatic reply.
    twin_sends: AtomicUsize,
    /// Where plugins hear what happened (`plugin_data`), once the plugin manager has started.
    events: std::sync::OnceLock<Arc<dyn EventSink>>,
    /// Async command caller into `PluginManager` (weakly bound, lock-free).
    plugin_caller: std::sync::OnceLock<Arc<dyn plugin_data::PluginCaller>>,
    /// Each plugin's `playbooks()` listing, as the picker last got it (`voice::playbooks`).
    pub(in crate::workspace) playbooks_cache:
        Mutex<std::collections::HashMap<String, voice::playbooks::CachedPlaybooks>>,
    /// The meetings plugins were told of (`meeting_soon`), with their start.
    meetings_told: Mutex<std::collections::HashMap<String, i64>>,
    /// The meeting popup's state: occurrences shown and the ones its window lists.
    pub(crate) meeting_popup: meeting_alert::Popup,
    /// Held by one writer of meeting records and transcript files at a time
    /// (`Core::meeting_lock`).
    meeting_writes: Mutex<()>,
    /// The user's home folder, where the default meetings root lives. Tests use a folder inside
    /// their temp data folder, so they never write into the real home.
    home: Option<PathBuf>,
    /// Pause in milliseconds between multi-line Reply Twin burst messages (~1400ms in app, 0ms in tests).
    pub(crate) twin_burst_pause_ms: AtomicU64,
    /// `(connectionId, workspaceId)` -> `(revision, scope_fingerprint)` last checked by `refresh_incidents`.
    incident_cursors: Mutex<std::collections::HashMap<(String, String), (i64, Value)>>,
    /// `(job_id, attempt)` pairs currently executing in this process so background ticks renew
    /// their leases before `claim_ready` can expire them across system sleep or long runs.
    running_claims: Mutex<std::collections::HashSet<(String, i64)>>,
    /// Heartbeat interval (ms) for renewing active job claims (`15_000` in app; adjustable in tests).
    pub(crate) claim_renew_ms: AtomicU64,
    /// The meeting recorder, as `Core` sees it ([`RecorderLink`]).
    recorder: RecorderLink,
    /// The counter sources behind the number beside the menu bar icon (`menu_bar`).
    menu_bar: Mutex<menu_bar::Sources>,
    /// A `workspace:changed` since the last recount: the next round counts again.
    menu_bar_dirty: AtomicBool,
    /// What the tray shows now; `None` until the first recount.
    menu_bar_shown: Mutex<Option<menu_bar::Display>>,
    /// The task provider's open tasks, held in memory only (`task_provider`).
    task_provider: Mutex<task_provider::ProviderList>,
}

/// What `Core` keeps for the meeting recorder (`crate::recording`), which has `Core` as its sink:
/// the recorder itself, weakly, so the two don't keep each other; and whether the `recording`
/// feature is on, read again after the plugins change (it reads their manifests).
#[derive(Default)]
struct RecorderLink {
    recorder: std::sync::OnceLock<std::sync::Weak<crate::recording::Recorder>>,
    /// Counts the plugin changes ([`Core::plugins_changed`]).
    plugins_changed: AtomicU64,
    /// `(changes counted, on)` when the feature was last read.
    active: Mutex<Option<(u64, bool)>>,
    /// What the menu bar's tooltip says of the recorder (`recording::tray::tray_tooltip`); the
    /// menu bar puts it before its count (`menu_bar::tooltip_with`).
    tray_tip: Mutex<Option<String>>,
}

/// The recorder reads the calendar and settings through `Core`, which lists its parts on their
/// meetings and tells plugins and the window what happened. Called with no lock of `Core`'s held.
impl crate::recording::RecorderSink for Core {
    /// The Teams meetings (not cancelled, declined or all-day) on the calendars the active
    /// workspace shows, starting in `recording::matching::window(now)`.
    fn events_now(&self, now: i64) -> Vec<Record> {
        self.calendar_starting(now, |e, _| meeting_alert::alertable(e))
    }

    /// Every meeting, Teams or not (not cancelled, declined or all-day), with someone other than
    /// the person in it, on the calendars the active workspace shows, starting in
    /// `recording::matching::window(now)`.
    fn calendar_now(&self, now: i64) -> Vec<Record> {
        self.calendar_starting(now, |e, c| {
            meeting_alert::attended(e) && meeting_alert::with_others(e, &c.email)
        })
    }

    /// The event `id` of the account the active workspace shows, whenever it starts.
    fn meeting_times(&self, id: &str) -> Option<(i64, i64)> {
        let r = self.repo().ok()?;
        let scope = r.snapshot_scope().ok()?;
        let c = scope.visible.as_ref()?;
        let e = r.record("event", id, Some(&c.id), None).ok()?;
        let (start, end) = meeting_alert::span(&e);
        (start > 0 && end > 0).then_some((start, end))
    }

    fn settings(&self) -> crate::recording::RecordingSettings {
        self.repo()
            .and_then(|r| r.settings())
            .map(|s| s.meetings.recording)
            .unwrap_or_default()
    }

    fn active(&self) -> bool {
        self.recording_on()
    }

    fn emit(&self, e: crate::recording::RecorderEvent) {
        use crate::recording::RecorderEvent as E;
        // Live lines are text for the window alone: the snapshot doesn't change.
        if let E::Live {
            stamp,
            meeting_id,
            lines,
        } = &e
        {
            self.emit_with(
                "recording:live",
                json!({"meetingId": meeting_id, "stamp": stamp, "lines": lines}),
            );
            return;
        }
        let mut title = String::new();
        match &e {
            E::CallStarted(call) => self.tell_call_started(&call.stamp),
            E::CallEnded { stamp, recording } => self.tell_call_ended(stamp, *recording),
            E::Started { stamp, meeting_id } => {
                title = self
                    .recording_part_started(meeting_id, stamp, now())
                    .unwrap_or_else(|e| {
                        log::warn!("recording: part {stamp} wasn't listed: {}", e.message);
                        String::new()
                    });
                self.tell_recording_started(stamp, &title);
            }
            E::Stopped {
                stamp,
                meeting_id,
                reason,
                since,
                at,
            } => {
                if let Err(e) = self.recording_part_stopped(meeting_id, stamp, *at, *reason) {
                    log::warn!("recording: part {stamp}'s end wasn't saved: {}", e.message);
                }
                self.tell_recording_stopped(stamp, at - since, reason.as_str());
            }
            E::Problem {
                stamp,
                meeting_id,
                track,
                reason,
            } => {
                if let Err(e) = self.recording_part_problem(meeting_id, stamp, track, reason) {
                    log::warn!(
                        "recording: part {stamp}'s problem wasn't saved: {}",
                        e.message
                    );
                }
            }
            E::Transcribed {
                stamp,
                meeting_id,
                error,
                ..
            } => {
                if let Err(e) = self.recording_transcribed(meeting_id, stamp, error.clone()) {
                    log::warn!(
                        "recording: part {stamp}'s transcript wasn't noted: {}",
                        e.message
                    );
                }
            }
            E::Offer(_) | E::Changed | E::Live { .. } => {}
        }
        // The popup offers the call and shows the recording at once.
        self.popup_heard(&e, &title);
        Core::emit(self, "workspace:changed");
    }

    fn ensure_adhoc(
        &self,
        stamp: &str,
        title: Option<&str>,
        people: &[String],
        start: i64,
        label: &str,
        by: crate::recording::ArmBy,
    ) -> String {
        self.ensure_adhoc_meeting(stamp, title, people, start, label, by)
            .unwrap_or_else(|e| {
                log::warn!(
                    "recording: call {stamp}'s meeting wasn't made: {}",
                    e.message
                );
                meetings::adhoc_id(stamp)
            })
    }

    fn meeting_dir(&self, meeting_id: &str) -> Result<std::path::PathBuf> {
        self.recording_folder(meeting_id)
    }

    /// The signed-in account's display name; empty when none is known.
    fn my_name(&self) -> String {
        let name = || -> Result<String> {
            let r = self.repo()?;
            let cid = r
                .settings()?
                .active_connection
                .ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft first."))?;
            Ok(r.connection(&cid)?.display_name)
        };
        name().unwrap_or_default()
    }

    fn set_live_capable(&self, capable: bool, mic: bool) {
        let save = || -> Result<()> {
            let mut r = self.repo()?;
            let mut s = r.settings()?;
            s.meetings.recording.live_capable = Some(capable);
            s.meetings.recording.live_mic = Some(mic);
            r.settings_update(&s)
        };
        match save() {
            Ok(()) => Core::emit(self, "workspace:changed"),
            Err(e) => log::warn!("recording: the live probe wasn't saved: {}", e.message),
        }
    }
}

impl Core {
    /// The events `keep` takes (with the account they are of) on the calendars the active
    /// workspace shows, starting in `recording::matching::window(now)`: what a call at `now` may
    /// be. Empty when unread.
    fn calendar_starting(
        &self,
        now: i64,
        keep: impl Fn(&Record, &Connection) -> bool,
    ) -> Vec<Record> {
        let (from, to) = crate::recording::matching::window(now);
        let read = || -> Result<Vec<Record>> {
            let r = self.repo()?;
            let scope = r.snapshot_scope()?;
            let Some(c) = scope.visible.as_ref() else {
                return Ok(Vec::new());
            };
            Ok(r.events_starting(&c.id, from, to)?
                .into_iter()
                .filter(|e| {
                    repository::record_selected(e, &scope.active)
                        && repository::source_permitted(e, c)
                        && keep(e, c)
                })
                .collect())
        };
        read().unwrap_or_else(|e| {
            log::warn!("recording: the calendar wasn't read: {}", e.message);
            Vec::new()
        })
    }
}

fn poisoned() -> WorkspaceError {
    WorkspaceError::new("storage", "Workspace storage needs an application restart.")
}

/// A data-folder change must not cut off a send on its way to Microsoft: its outcome would
/// be lost with the closed database.
fn refuse_while_sending(repo: &Repository) -> Result<()> {
    if repo.dispatching_actions()? > 0 {
        return Err(sending());
    }
    Ok(())
}
fn sending() -> WorkspaceError {
    WorkspaceError::new(
        "busy",
        "A message is being sent. Wait for it to finish, then try again.",
    )
}

/// Counts a Twin send as under way until it is dropped, for the whole burst: a data-folder
/// change is refused meanwhile, as for a `dispatching` action.
pub(in crate::workspace) struct TwinSend<'a>(&'a Core);
impl Drop for TwinSend<'_> {
    fn drop(&mut self) {
        self.0.twin_sends.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Owned [`TwinSend`] for background tasks spawned via `tokio::spawn` (`twin_approval_resolve`).
pub(in crate::workspace) struct OwnedTwinSend(Arc<Core>);
impl Drop for OwnedTwinSend {
    fn drop(&mut self) {
        self.0.twin_sends.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Tracks an in-flight `(job_id, attempt)` claim in [`Core::running_claims`] until dropped.
pub(in crate::workspace) struct ActiveClaimGuard<'a> {
    core: &'a Core,
    key: (String, i64),
}
impl Drop for ActiveClaimGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut set) = self.core.running_claims.lock() {
            set.remove(&self.key);
        }
    }
}

/// Counts a claimed job as running until its executor is done.
struct InFlight(Arc<Core>);
impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.jobs_in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Counts a plugin request as running until it is dropped, so a data-folder change waits for it.
pub struct PluginOp(Arc<Core>);
impl Drop for PluginOp {
    fn drop(&mut self) {
        self.0.plugin_ops.fetch_sub(1, Ordering::SeqCst);
    }
}
impl Core {
    pub fn open(app: tauri::AppHandle, paths: &CorePaths) -> Result<Arc<Self>> {
        // The bundled `codemie-claude` shim is searched after the user's own install.
        let extra_dirs: Vec<PathBuf> = app
            .path()
            .resource_dir()
            .map(|d| vec![d.join("bin")])
            .unwrap_or_default();
        let env = DetectEnv::system(extra_dirs.clone());
        Self::open_with(
            Some(app),
            paths,
            Arc::new(CliRunner::new(env.clone())),
            ProfileCache::system(extra_dirs),
            Arc::new(ai_jobs::LiveGraph),
            Arc::new(analytics::cli::CodemieCli::new(env)),
        )
    }
    fn open_with(
        app: Option<tauri::AppHandle>,
        paths: &CorePaths,
        runner: Arc<dyn ClaudeRunner>,
        profiles: ProfileCache,
        graph_reads: Arc<dyn ai_jobs::GraphReads>,
        analytics_cli: Arc<dyn analytics::cli::AnalyticsCli>,
    ) -> Result<Arc<Self>> {
        // Only the private folder is created and made owner-only. A custom data folder is the
        // user's: it is never created or chmodded here.
        std::fs::create_dir_all(&paths.private)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&paths.private, std::fs::Permissions::from_mode(0o700))?;
        }
        let owner_lock = acquire_lock(&paths.private.join("owner.lock"), Lock::Owner, LOCK_WAIT)?;
        let connect_lock = if paths.custom() {
            Some(acquire_lock(
                &paths.data.join("connect.lock"),
                Lock::DataFolder,
                LOCK_WAIT,
            )?)
        } else {
            None
        };
        // Earlier builds left `graph-read-*.headers` files in what is now the private folder.
        #[cfg(target_os = "macos")]
        curl::cleanup(&paths.private);
        #[cfg(not(any(test, feature = "test-support")))]
        let home = paths::home_dir();
        #[cfg(any(test, feature = "test-support"))]
        let home = Some(paths.data.join("home"));
        let burst_pause_ms = if app.is_some() { 1_400 } else { 0 };
        let core = Arc::new(Self {
            repository: Mutex::new(Repository::open(&paths.database())?),
            paths: paths.clone(),
            owner_lock,
            connect_lock,
            app,
            auth_attempt: Default::default(),
            auth_error: Default::default(),
            session: Default::default(),
            sync_lock: Default::default(),
            runner,
            profiles,
            ai_cancel: CancellationToken::new(),
            ai_jobs: Default::default(),
            graph_reads,
            analytics_cli,
            analytics_run: Default::default(),
            analytics_store: Default::default(),
            analytics_supported: AtomicBool::new(false),
            #[cfg(test)]
            analytics_events: Default::default(),
            #[cfg(test)]
            analytics_log: Default::default(),
            graph_children: Default::default(),
            calendar_refreshed: Default::default(),
            channel_discovery_failed: Default::default(),
            preview_pages: Default::default(),
            workflow_claims: Default::default(),
            after_sync_hooks: Mutex::default(),
            orgs: Default::default(),
            orgs_reading: Default::default(),
            mutations: Default::default(),
            stop: AtomicBool::new(false),
            installer_busy: AtomicBool::new(false),
            quitting_for_update: AtomicBool::new(false),
            hold: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            loop_busy: AtomicBool::new(false),
            jobs_in_flight: AtomicUsize::new(0),
            plugin_ops: AtomicUsize::new(0),
            twin_sends: AtomicUsize::new(0),
            events: std::sync::OnceLock::new(),
            plugin_caller: std::sync::OnceLock::new(),
            playbooks_cache: Default::default(),
            meetings_told: Default::default(),
            meeting_popup: Default::default(),
            meeting_writes: Default::default(),
            home,
            twin_burst_pause_ms: AtomicU64::new(burst_pause_ms),
            incident_cursors: Default::default(),
            running_claims: Default::default(),
            claim_renew_ms: AtomicU64::new(15_000),
            recorder: Default::default(),
            menu_bar: Mutex::new({
                let mut sources = menu_bar::Sources::default();
                sources.register(menu_bar::INBOX, "Inbox: needs you");
                sources.register(menu_bar::TASKS, "Tasks due today or overdue");
                sources
            }),
            menu_bar_dirty: AtomicBool::new(true),
            menu_bar_shown: Default::default(),
            task_provider: Default::default(),
        });
        if let Some(app) = &core.app {
            core.meeting_popup
                .set_window(Arc::new(meeting_alert::AppWindow(app.clone())));
        }
        Ok(core)
    }
    /// Counts a plugin request as running, or refuses it while the workspace is held for a
    /// data-folder change. Counted before `hold` is read, and `quiesce` sets `hold` before it
    /// reads the count: one of the two always sees the other.
    pub fn begin_plugin_op(self: &Arc<Self>) -> Result<PluginOp> {
        self.plugin_ops.fetch_add(1, Ordering::SeqCst);
        let op = PluginOp(self.clone());
        if self.is_held() {
            return Err(WorkspaceError::new(
                "busy",
                "Connect is changing its data folder. Try again in a moment.",
            ));
        }
        Ok(op)
    }
    /// Counts a Twin send as under way, or refuses it while the workspace is held for a
    /// data-folder change; like [`Core::begin_plugin_op`], counted before `hold` is read.
    pub(in crate::workspace) fn begin_twin_send(&self) -> Result<TwinSend<'_>> {
        self.twin_sends.fetch_add(1, Ordering::SeqCst);
        let send = TwinSend(self);
        if self.is_held() {
            return Err(WorkspaceError::new(
                "busy",
                "Connect is changing its data folder. Try again in a moment.",
            ));
        }
        Ok(send)
    }
    /// Owned [`Core::begin_twin_send`] for background sends (`tokio::spawn`).
    pub(in crate::workspace) fn begin_owned_twin_send(self: &Arc<Self>) -> Result<OwnedTwinSend> {
        self.twin_sends.fetch_add(1, Ordering::SeqCst);
        let send = OwnedTwinSend(self.clone());
        if self.is_held() {
            return Err(WorkspaceError::new(
                "busy",
                "Connect is changing its data folder. Try again in a moment.",
            ));
        }
        Ok(send)
    }
    pub(in crate::workspace) fn track_active_claim(
        &self,
        job_id: &str,
        attempt: i64,
    ) -> ActiveClaimGuard<'_> {
        let key = (job_id.to_string(), attempt);
        if let Ok(mut set) = self.running_claims.lock() {
            set.insert(key.clone());
        }
        ActiveClaimGuard { core: self, key }
    }
    /// Holds the workspace still for a data-folder change: the loop stops claiming jobs,
    /// Microsoft reads and running AI jobs are cancelled (drafts and summaries can be asked for
    /// again), the remaining jobs finish, then the database is checkpointed and closed. Only a
    /// send on its way to Microsoft refuses it; `wait` is a safety net for work that ignores
    /// cancellation. A refusal leaves everything running. Blocking: call it off the async runtime.
    pub fn quiesce(&self, wait: Duration) -> Result<()> {
        // The decision comes first: nothing is stopped or cancelled while a send is under way.
        refuse_while_sending(&*self.repo()?)?;
        // A Twin send counts itself before it reads `hold`, and `hold` is set here before the
        // count is read: one of the two always sees the other.
        self.hold.store(true, Ordering::SeqCst);
        if self.twin_sends.load(Ordering::SeqCst) > 0 {
            self.hold.store(false, Ordering::SeqCst);
            return Err(sending());
        }
        self.kill_graph_reads();
        self.stop_plugin_scripts();
        let result = self.close_when_idle(Instant::now() + wait);
        if result.is_err() {
            self.hold.store(false, Ordering::SeqCst);
        }
        result
    }
    fn close_when_idle(&self, deadline: Instant) -> Result<()> {
        let still_working = || {
            WorkspaceError::new(
                "busy",
                "Connect couldn’t stop its background work. Try again in a minute.",
            )
        };
        // A plugin install writes into the data folder: it finishes first (new ones are refused
        // while `hold` is set).
        while self.plugin_ops.load(Ordering::SeqCst) > 0 {
            if Instant::now() >= deadline {
                return Err(WorkspaceError::new(
                    "busy",
                    "Plugins are being installed — try again in a moment.",
                ));
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        // `hold` is set before `loop_busy` is read, and the loop sets `loop_busy` before it reads
        // `hold`, so once both read idle no new round can claim a job.
        while self.loop_busy.load(Ordering::SeqCst)
            || self.jobs_in_flight.load(Ordering::SeqCst) > 0
            || self.active_plugin_scripts() > 0
        {
            // On every pass: a draft that registers its Claude run late is stopped too.
            self.cancel_ai_runs();
            self.stop_plugin_scripts();
            if Instant::now() >= deadline {
                return Err(still_working());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        // An edit that is writing finishes first; one that starts later finds the database closed.
        let _edits = loop {
            match self.mutations.try_lock() {
                Ok(guard) => break guard,
                Err(_) if Instant::now() >= deadline => return Err(still_working()),
                Err(_) => std::thread::sleep(Duration::from_millis(25)),
            }
        };
        // Checked again under the database lock: a send marks itself `dispatching` under this
        // lock, so none can start between the check and the close.
        let mut repo = self.repo()?;
        refuse_while_sending(&repo)?;
        repo.close();
        self.paused.store(true, Ordering::SeqCst);
        Ok(())
    }
    /// Stops every running Claude run of a job; each job then ends as `cancelled`.
    fn cancel_ai_runs(&self) {
        if let Ok(runs) = self.ai_jobs.lock() {
            for cancel in runs.values() {
                cancel.cancel();
            }
        }
    }
    /// Undoes `quiesce` after a data-folder change failed: reopens the database and lets
    /// background work run again. A database that has gone away is never recreated empty: that
    /// reads as `storage_unavailable` and the workspace stays held.
    pub fn resume(&self) -> Result<()> {
        {
            let mut repo = self.repository.lock().map_err(|_| poisoned())?;
            if self.paused.load(Ordering::SeqCst) {
                *repo = Repository::open_existing(&self.paths.database())?;
                self.paused.store(false, Ordering::SeqCst);
            }
        }
        self.hold.store(false, Ordering::SeqCst);
        Ok(())
    }
    /// Whether a data-folder change holds the workspace (`quiesce` without `resume`).
    pub(crate) fn is_held(&self) -> bool {
        self.hold.load(Ordering::SeqCst) || self.paused.load(Ordering::SeqCst)
    }
    /// Microsoft reads stop when Connect quits or holds still for a data-folder change.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.hold.load(Ordering::SeqCst)
    }
    /// Before a restart: stops background work, closes the database and lets go of both locks so
    /// the next process can take over at once. Best effort; the OS frees them on exit anyway.
    pub fn release_for_restart(&self) {
        self.stop_background();
        if let Ok(mut repo) = self.repository.lock() {
            repo.close();
        }
        let _ = fs2::FileExt::unlock(&self.owner_lock);
        if let Some(lock) = &self.connect_lock {
            let _ = fs2::FileExt::unlock(lock);
        }
    }
    /// `exit_allowed` now: what the quit and close handlers ask. A CLI switch's renames end
    /// first (milliseconds; seconds at most, while a virus scanner holds the files).
    pub fn may_exit(&self) -> bool {
        crate::commands::runtime::wait_for_switch(std::time::Duration::from_secs(10));
        exit_allowed(Holds {
            window: self.installer_busy.load(Ordering::SeqCst),
            switching: crate::commands::runtime::cli_switching(),
            update: crate::commands::app_updater::update_held(),
            quitting: self.quitting_for_update.load(Ordering::SeqCst),
        })
    }
    pub fn stop_background(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.ai_cancel.cancel();
        self.kill_graph_reads();
        self.stop_plugin_scripts();
        // The process exits without dropping tasks: an analytics export would outlive it, and on
        // Windows a Claude run too.
        self.analytics_cli.stop();
        self.runner.stop();
        #[cfg(target_os = "macos")]
        curl::cleanup(&self.paths.private);
    }
    fn stop_plugin_scripts(&self) {
        if let Some(caller) = self.plugin_caller.get() {
            caller.stop_scripts();
        }
    }
    fn active_plugin_scripts(&self) -> usize {
        self.plugin_caller
            .get()
            .map_or(0, |caller| caller.active_scripts())
    }
    /// Whether a plugin turned Connect feature `id` on (`plugins::features`): the one gate every
    /// part of such a feature asks.
    pub fn feature_active(&self, id: &str) -> bool {
        self.features().contains(id)
    }
    /// The Connect features plugins turn on, for the window's snapshot.
    pub(crate) fn features(&self) -> std::collections::BTreeSet<String> {
        self.plugin_caller
            .get()
            .map(|caller| caller.features())
            .unwrap_or_default()
    }
    /// The plugins changed (installed, removed, turned on or off, agreed to): features are read
    /// again.
    pub(crate) fn plugins_changed(&self) {
        self.recorder.plugins_changed.fetch_add(1, Ordering::SeqCst);
    }
    /// `feature_active("recording")`, read again only after the plugins change: the watcher asks
    /// every second.
    pub(crate) fn recording_on(&self) -> bool {
        let changes = self.recorder.plugins_changed.load(Ordering::SeqCst);
        let lock = || {
            self.recorder
                .active
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        if let Some((seen, on)) = *lock() {
            if seen == changes {
                return on;
            }
        }
        let on = self.feature_active("recording");
        *lock() = Some((changes, on));
        on
    }
    pub(crate) fn set_recorder(&self, recorder: &Arc<crate::recording::Recorder>) {
        if self
            .recorder
            .recorder
            .set(Arc::downgrade(recorder))
            .is_err()
        {
            log::warn!("recording: the recorder was set already");
        }
    }
    /// The meeting recorder, once the app started it.
    pub(crate) fn recorder(&self) -> Option<Arc<crate::recording::Recorder>> {
        self.recorder
            .recorder
            .get()
            .and_then(std::sync::Weak::upgrade)
    }
    /// What the tray shows (`recording::tray`): the feature, the recorder, whether a Teams call is
    /// on, its meeting's title and start, and the Teams meetings coming up.
    pub(crate) fn tray_state(
        &self,
        upcoming: Vec<crate::recording::tray::Upcoming>,
    ) -> crate::recording::tray::TrayState {
        use crate::recording::RecorderState as R;
        let recorder = self.recorder_state();
        let (meeting, since) = match &recorder {
            R::Recording {
                meeting_id, since, ..
            } => (Some(meeting_id.clone()), Some(*since)),
            R::Transcribing { meeting_id, .. } => (Some(meeting_id.clone()), None),
            _ => (None, None),
        };
        let title = meeting
            .and_then(|id| {
                let r = self.repo().ok()?;
                ["meeting", "event"].iter().find_map(|kind| {
                    r.records_of_kind(kind)
                        .ok()?
                        .into_iter()
                        .find(|x| x.id == id)
                        .and_then(|x| x.data["title"].as_str().map(String::from))
                })
            })
            .unwrap_or_else(|| "Teams call".into());
        let on = self.recording_on();
        crate::recording::tray::TrayState {
            on,
            recorder,
            in_call: self.recorder().is_some_and(|r| r.in_call()),
            title,
            since: since.map(hh_mm).unwrap_or_default(),
            upcoming: if on { upcoming } else { Vec::new() },
        }
    }
    /// The next `n` Teams meetings today, from 4 minutes after their start: `(id, "10:00", title)`.
    pub(crate) fn teams_coming_up(
        &self,
        at: i64,
        n: usize,
    ) -> Vec<crate::recording::tray::Upcoming> {
        let Ok(r) = self.repo() else {
            return Vec::new();
        };
        let today_end = chrono::DateTime::from_timestamp(at, 0)
            .unwrap_or_default()
            .with_timezone(&chrono::Local)
            .date_naive()
            .and_hms_opt(23, 59, 59)
            .and_then(|t| t.and_local_timezone(chrono::Local).single())
            .map_or(at + 86_400, |t| t.timestamp());
        let mut out: Vec<(i64, String, String)> = r
            .records_of_kind("event")
            .unwrap_or_default()
            .into_iter()
            .filter(|e| {
                e.data["joinUrl"]
                    .as_str()
                    .is_some_and(|u| u.starts_with("https://teams."))
                    && e.data["cancelled"].as_bool() != Some(true)
            })
            .filter_map(|e| {
                let start = chrono::DateTime::parse_from_rfc3339(e.data["start"].as_str()?)
                    .ok()?
                    .timestamp();
                (start > at - 4 * 60 && start <= today_end).then(|| {
                    (
                        start,
                        e.id.clone(),
                        e.data["title"]
                            .as_str()
                            .unwrap_or("Teams meeting")
                            .to_string(),
                    )
                })
            })
            .collect();
        out.sort();
        out.into_iter()
            .take(n)
            .map(|(start, id, title)| (id, hh_mm(start), title))
            .collect()
    }
    /// What the recorder does, for the snapshot and plugins.
    pub(crate) fn recorder_state(&self) -> crate::recording::RecorderState {
        self.recorder
            .recorder
            .get()
            .and_then(std::sync::Weak::upgrade)
            .map(|r| r.state())
            .unwrap_or_default()
    }
    fn kill_graph_reads(&self) {
        if let Ok(mut children) = self.graph_children.lock() {
            for (_, mut child) in children.drain() {
                let _ = child.start_kill();
            }
        }
    }
    fn cancel_graph_job(&self, jid: &str) {
        if let Ok(mut children) = self.graph_children.lock() {
            let prefix = format!("{jid}:");
            let keys = children
                .keys()
                .filter(|key| key.starts_with(&prefix))
                .cloned()
                .collect::<Vec<_>>();
            for key in keys {
                if let Some(mut child) = children.remove(&key) {
                    let _ = child.start_kill();
                }
            }
        }
    }
    fn app(&self) -> Result<&tauri::AppHandle> {
        self.app
            .as_ref()
            .ok_or_else(|| WorkspaceError::new("io", "This action needs the application window."))
    }
    #[track_caller]
    pub fn repo(&self) -> Result<RepoGuard<'_>> {
        let by = std::panic::Location::caller();
        let asked = Instant::now();
        let repo = self.repository.lock().map_err(|_| poisoned())?;
        let waited = asked.elapsed();
        if waited >= REPO_SLOW {
            log::info!(
                "Repository waited {:.1} s at {}:{}",
                waited.as_secs_f64(),
                by.file(),
                by.line()
            );
        }
        // Read under the lock, so a request never sees the database `quiesce` just closed.
        if self.paused.load(Ordering::SeqCst) {
            return Err(WorkspaceError::new(
                "busy",
                "Connect is changing its data folder and will restart in a moment.",
            ));
        }
        Ok(RepoGuard {
            guard: repo,
            since: Instant::now(),
            by,
        })
    }
    pub fn emit(&self, event: &str) {
        if event == "workspace:changed" {
            self.menu_bar_dirty.store(true, Ordering::SeqCst);
        }
        self.emit_with(event, json!({"changed":true}));
    }
    /// An event with its own payload.
    pub fn emit_with(&self, event: &str, payload: Value) {
        if let Some(app) = &self.app {
            let _ = app.emit(event, payload);
        }
    }
    pub fn start(self: &Arc<Self>) {
        let Some(app) = self.app.clone() else { return };
        geometry::restore(&app, &self.paths.private);
        let click_app = app.clone();
        let _ = app.notification().on_action(move |action| {
            if action.action_id() == "dismiss" {
                return;
            }
            if let Some(notification) = action.notification() {
                let extra = notification.extra();
                if let Some(state) = click_app.try_state::<WorkspaceState>() {
                    if state.core.is_some() {
                        let _ = click_app.emit(
                            "workspace:notification-open",
                            notification_open_payload(extra),
                        );
                    }
                }
            }
            show_main(&click_app);
        });
        self.refresh_org();
        let core = self.clone();
        tauri::async_runtime::spawn(async move {
            let mut last_sync = 0;
            let mut ticks = 0;
            while !core.stop.load(Ordering::Relaxed) {
                // Busy before `hold` is read: `quiesce` waits for the round to end.
                core.loop_busy.store(true, Ordering::SeqCst);
                if !core.hold.load(Ordering::SeqCst) {
                    core.background_round(&mut last_sync, &mut ticks);
                }
                core.loop_busy.store(false, Ordering::SeqCst);
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
        });
    }
    /// One round of the background loop: due schedules, ready jobs, the periodic sync (see
    /// [`sync_interval`]).
    fn background_round(self: &Arc<Self>, last_sync: &mut i64, ticks: &mut u64) {
        let _ = self.materialize_schedules();
        if ticks.is_multiple_of(automations::ROUND_TICKS) {
            if let Err(e) = self.automations_round() {
                eprintln!("automations: schedule round failed: {}", e.message);
            }
            if let Err(e) = meetings::meetings_round_at(self, now()) {
                eprintln!("meetings: transcript round failed: {}", e.message);
            }
            // The change log keeps a day (or 100k revisions) for reads by revision.
            let pruned = self.repo().and_then(|mut r| {
                r.prune_changes(
                    repository::CHANGES_KEEP_REVISIONS,
                    repository::CHANGES_KEEP_SECS,
                    now(),
                )
            });
            if let Err(e) = pruned {
                eprintln!("workspace: the change log was not pruned: {}", e.message);
            }
            // Every sync round leaves a finished job, over a thousand a day, and each read of the
            // job list (the job loop, Today, the window's reads) pays for all of them: keep an hour.
            let pruned = self
                .repo()
                .and_then(|mut r| r.prune_finished_jobs(&["sync"], now() - 3_600));
            if let Err(e) = pruned {
                eprintln!(
                    "workspace: finished sync jobs were not pruned: {}",
                    e.message
                );
            }
        }
        let active_claims: Vec<(String, i64)> = self
            .running_claims
            .lock()
            .map(|set| set.iter().cloned().collect())
            .unwrap_or_default();
        if !active_claims.is_empty() {
            if let Ok(mut repo) = self.repo() {
                for (jid, attempt) in &active_claims {
                    let _ = repo.renew_claim(jid, *attempt, 300);
                }
            }
        }
        for _ in 0..8 {
            let job = {
                let Ok(mut repo) = self.repo() else { break };
                let jobs = repo.jobs().unwrap_or_default();
                if jobs
                    .iter()
                    .filter(|j| j.state == "running" && j.lease_until.unwrap_or(0) > now())
                    .count()
                    >= 8
                {
                    break;
                }
                let allow_sync = !jobs.iter().any(|j| {
                    j.kind == "sync" && j.state == "running" && j.lease_until.unwrap_or(0) > now()
                });
                repo.claim_ready(now(), allow_sync).ok().flatten()
            };
            let Some(job) = job else { break };
            self.spawn_claimed(job);
        }
        let visible = self
            .app
            .as_ref()
            .and_then(|a| a.get_webview_window("main"))
            .and_then(|w| w.is_visible().ok())
            .unwrap_or(false);
        let (settings, active_autopilot) = match self.repo() {
            Ok(r) => (r.settings().ok(), autopilot_active(&r)),
            Err(_) => (None, false),
        };
        if now() - *last_sync > sync_interval_with_autopilot(settings, visible, active_autopilot) {
            *last_sync = now();
            let _ = self.queue_sync();
        }
        self.maybe_read_provider(*ticks);
        if self.menu_bar_dirty.swap(false, Ordering::SeqCst) || ticks.is_multiple_of(30) {
            if let Err(e) = self.recount_menu_bar() {
                eprintln!("menu bar: recount failed: {}", e.message);
            }
        }
        if ticks.is_multiple_of(30) {
            self.announce_meetings(now());
        }
        if ticks.is_multiple_of(meeting_alert::ROUND_TICKS) {
            self.meeting_alerts_round(now());
        }
        if ticks.is_multiple_of(60) {
            if let Err(e) = self.tracked_deadlines_round(now()) {
                eprintln!("automations: deadline round failed: {}", e.message);
            }
        }
        *ticks += 1;
        // Views keep their own clocks; this only nudges an idle window to pick up
        // background changes that did not emit an event of their own.
        if ticks.is_multiple_of(60) {
            self.emit("workspace:changed");
        }
    }
    /// Runs a claimed job in the background, counted until its executor is done so `quiesce`
    /// waits for it.
    fn spawn_claimed(self: &Arc<Self>, job: Job) {
        self.jobs_in_flight.fetch_add(1, Ordering::SeqCst);
        let running = InFlight(self.clone());
        let executor = self.clone();
        tauri::async_runtime::spawn(async move {
            executor.run_claimed_job(job).await;
            drop(running);
        });
    }
    pub(crate) async fn run_claimed_job(self: Arc<Self>, job: Job) {
        let _claim_guard = self.track_active_claim(&job.id, job.attempts);
        let renew_ms = self.claim_renew_ms.load(Ordering::Relaxed).max(50);
        let renew_every = std::time::Duration::from_millis(renew_ms);
        let result = {
            let execute = self.execute_job(&job);
            tokio::pin!(execute);
            let mut pulse =
                tokio::time::interval_at(tokio::time::Instant::now() + renew_every, renew_every);
            loop {
                tokio::select! {
                    result = &mut execute => break result,
                    _ = pulse.tick() => {
                        let keep_running = match self.repo() {
                            Ok(mut repo) => {
                                let current = repo
                                    .jobs_by_id(&[job.id.as_str()])
                                    .ok()
                                    .and_then(|jobs| jobs.into_iter().next());
                                if let Some(current) = current
                                    .filter(|j| j.state == "running" && j.attempts == job.attempts)
                                {
                                    let already_posting = current.payload["dispatchStartedAt"].is_i64();
                                    let policy_ok = repo
                                        .check_policy(
                                            job.workspace_id.as_deref(),
                                            job.connection_id.as_deref(),
                                            &job.policy,
                                        )
                                        .is_ok();
                                    if policy_ok || already_posting {
                                        repo.renew_claim(&job.id, job.attempts, 300).unwrap_or(true)
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                }
                            }
                            // Transient repository contention does not cancel an active job.
                            Err(_) => true,
                        };
                        if !keep_running {
                            break Err(WorkspaceError::new(
                                "cancelled",
                                "Job was cancelled or its access changed.",
                            ));
                        }
                    }
                }
            }
        };
        if let Ok(mut repo) = self.repo() {
            // The stored copy, so progress the executor saved (AI run details) is kept.
            if let Some(mut job) = repo
                .jobs_by_id(&[job.id.as_str()])
                .ok()
                .and_then(|jobs| jobs.into_iter().next())
                .filter(|j| j.state == "running" && j.attempts == job.attempts)
            {
                match result {
                    Ok(message) => {
                        job.state = "succeeded".into();
                        job.result = Some(message);
                        job.error_class = None;
                        job.error_code = None;
                    }
                    Err(e) => {
                        job.state = if e.code == "cancelled" {
                            "cancelled"
                        } else if matches!(
                            e.code.as_str(),
                            "needs_login" | "permission_required" | "ai_unavailable"
                        ) {
                            "blocked"
                        } else {
                            "failed"
                        }
                        .into();
                        job.result = Some(e.message);
                        job.error_class = e.class;
                        job.error_code = Some(e.code);
                    }
                }
                job.lease_until = None;
                let _ = repo.save_job(&job);
            }
        }
        self.emit("workspace:changed");
    }
    pub fn queue_sync(&self) -> Result<()> {
        self.queue_sync_with(false)
    }
    /// `force` (user refresh, sources change, sign-in) bypasses the per-calendar refresh interval.
    pub fn queue_sync_with(&self, force: bool) -> Result<()> {
        let mut r = self.repo()?;
        let s = r.settings()?;
        if let Some(cid) = s.active_connection {
            let c = r.connection(&cid)?;
            if c.status != "connected" {
                return Ok(());
            }
            let current = r.policy(None, Some(&cid))?;
            let jobs = r.jobs()?;
            let pending = |state: &str| {
                jobs.iter().find(|j| {
                    j.kind == "sync"
                        && j.connection_id.as_deref() == Some(&cid)
                        && j.policy == current
                        && j.state == state
                })
            };
            if let Some(queued) = pending("queued") {
                if force && queued.payload["force"] != true {
                    let mut queued = queued.clone();
                    queued.payload["force"] = true.into();
                    r.save_job(&queued)?;
                }
                return Ok(());
            }
            // A running round may already be past its calendars; a forced request queues behind it.
            if pending("running").is_some() && !force {
                return Ok(());
            }
            let key = format!("sync:{cid}:{}", id());
            r.enqueue(&new_job(
                "sync",
                key,
                None,
                Some(cid),
                now(),
                current,
                json!({"force":force}),
            ))?;
        }
        Ok(())
    }
    async fn execute_job(self: &Arc<Self>, job: &Job) -> Result<String> {
        self.repo()?.check_policy(
            job.workspace_id.as_deref(),
            job.connection_id.as_deref(),
            &job.policy,
        )?;
        match job.kind.as_str() {
            "sync" => {
                let cid = job
                    .connection_id
                    .as_deref()
                    .ok_or_else(|| WorkspaceError::new("validation", "Missing connection."))?;
                let mut c = self.repo()?.connection(cid)?;
                c.job_fence = Some((job.id.clone(), job.attempts));
                let started = now();
                self.sync(c, job.payload["force"] == true).await?;
                self.refresh_incidents()?;
                // Plugins hear once per round which sources changed.
                self.after_sync_round(started);
                // New messages may start automations or Reply Twin settling; a failure here must not fail the sync.
                self.read_tracked_mail_texts().await;
                // One round at a time: the second hook reads the claims the first one wrote.
                let _round = self
                    .after_sync_hooks
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if let Err(e) = self.automations_after_sync() {
                    eprintln!("automations: matching new messages failed: {}", e.message);
                }
                if let Err(e) = self.twin_after_sync() {
                    eprintln!("twin: matching new messages failed: {}", e.message);
                }
                Ok("Sources refreshed".into())
            }
            "calendar_window" => {
                let wid = job.workspace_id.as_deref().ok_or_else(|| {
                    WorkspaceError::new("cancelled", "Calendar workspace is unavailable.")
                })?;
                let cid = job
                    .connection_id
                    .as_deref()
                    .ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
                let (calendars, mut c) = {
                    let r = self.repo()?;
                    let w = r.workspace(wid)?;
                    (r.workspace_calendars(&w, cid), r.connection(cid)?)
                };
                c.job_fence = Some((job.id.clone(), job.attempts));
                let start = job.payload["start"].as_i64().unwrap_or(0);
                let end = job.payload["end"].as_i64().unwrap_or(0);
                // One shared or removed calendar must not block the others: keep every window that
                // completed and fail only when none did.
                let mut failed = Vec::new();
                for cal in &calendars {
                    if let Err(error) = self.sync_calendar(&c, cal, Some((start, end))).await {
                        if error.code == "cancelled" {
                            return Err(error);
                        }
                        failed.push(error);
                    }
                }
                match failed.len() {
                    0 => Ok("Calendar window refreshed".into()),
                    n if n == calendars.len() => Err(failed.remove(0)),
                    n => Ok(format!(
                        "Calendar window refreshed; {n} calendar(s) unavailable"
                    )),
                }
            }
            "ai_draft" => self.run_ai_draft(job).await,
            "ai_summarize" => self.run_ai_summary(job).await,
            "reminder" | "notification" => self.deliver_notification(job),
            "automation_run" => self.run_automation(job).await,
            "transcript_check" => self.run_transcript_check(job).await,
            "transcript_download" => self.run_transcript_download(job).await,
            "meeting_notes" => self.run_meeting_notes(job).await,
            twin::JOB_TWIN_REPLY => self.run_twin_reply_job(job).await,
            twin::JOB_TWIN_REDRAFT => self.run_twin_redraft_job(job).await,
            automations::JOB_MEANING_JUDGE => self.run_meaning_judge(job).await,
            _ => Err(WorkspaceError::new("validation", "Unsupported job type.")),
        }
    }
    pub(crate) fn active_workspace(
        &self,
        request: &Request,
        provider: bool,
    ) -> Result<(Workspace, Option<Connection>)> {
        let r = self.repo()?;
        let wid = request
            .workspace_id
            .as_deref()
            .ok_or_else(|| WorkspaceError::new("validation", "Choose a workspace."))?;
        let w = r.workspace(wid)?;
        if w.archived {
            return Err(WorkspaceError::new(
                "archived",
                "Restore this workspace before changing it.",
            ));
        }
        let c = if provider {
            let cid = w.connection_id.as_deref().ok_or_else(|| {
                WorkspaceError::new(
                    "needs_login",
                    "Bind a Microsoft connection to this workspace in Settings.",
                )
            })?;
            let policy = r.policy(Some(wid), Some(cid))?;
            r.check_policy(Some(wid), Some(cid), &policy)?;
            Some(r.connection(cid)?)
        } else {
            None
        };
        Ok((w, c))
    }
    /// The meetings folder as a view shows it: a setting, not account data, so shown whatever
    /// the account may read.
    pub(crate) fn shown_meetings_root(
        &self,
        settings: &meetings::model::MeetingSettings,
    ) -> Option<meetings::model::MeetingsRoot> {
        self.meetings_root(settings)
            .ok()
            .map(|(path, is_default)| meetings::model::MeetingsRoot {
                path: path.to_string_lossy().into_owned(),
                is_default,
            })
    }
    pub async fn request(self: &Arc<Self>, req: Request) -> Result<Value> {
        if req.op == Operation::Snapshot {
            let (mut snapshot, scope) = self.repo()?.snapshot_scoped()?;
            snapshot.meetings_root = self.shown_meetings_root(&snapshot.settings.meetings);
            snapshot.note_templates = meetings::templates::all(&snapshot.records);
            snapshot.features = self.features().into_iter().collect();
            snapshot.recorder = self.recorder_state();
            snapshot.meaning_use = automations::meaning_use(&*self.repo()?, now());
            snapshot.task_provider = self.provider_view();
            return Ok(
                json!({"snapshot":snapshot,"scope":scope,"authPending":self.auth_attempt.lock().await.is_some(),"authError":self.auth_error.lock().await.clone()}),
            );
        }
        if req.op == Operation::ChangesSince {
            return self.changes_since(&req).await;
        }
        // Read-only: no operation id, no revision bump.
        if req.op == Operation::Revision {
            return Ok(json!({"revision": self.repo()?.revision()?}));
        }
        if req.op == Operation::AiStatus {
            return self.ai_status(&req).await;
        }
        if req.op == Operation::AiUsage {
            return self.ai_usage(&req);
        }
        // The CodeMie CLI answers over the analytics store; a fetch runs in the background.
        if matches!(
            req.op,
            Operation::AnalyticsStatus
                | Operation::AnalyticsRefresh
                | Operation::AnalyticsRetry
                | Operation::AnalyticsView
                | Operation::AnalyticsSession
                | Operation::AnalyticsReport
                | Operation::AnalyticsApp
        ) {
            return self.analytics_request(&req).await;
        }
        if req.op == Operation::AutomationRuns {
            return self.automation_runs(&req);
        }
        if req.op == Operation::MeetingRead {
            return self.meeting_read(&req);
        }
        if req.op == Operation::MeetingText {
            return self.meeting_text(&req);
        }
        // Read-only: stores the text it reads beside the message, without a revision bump.
        if req.op == Operation::MessageText {
            return self.message_text(&req).await;
        }
        if req.op == Operation::MeetingSkills {
            return self.meeting_skills();
        }
        // Shows a folder in Finder: nothing stored changes.
        if req.op == Operation::MeetingsReveal {
            return self.meetings_reveal(&req);
        }
        // Read-style: a Test can take a minute and must not queue other edits behind it. It
        // writes only its own `ai_run` record, so there is no operation id or revision fence.
        if req.op == Operation::AiTest {
            return self.ai_test(&req).await;
        }
        if matches!(
            req.op,
            Operation::AutomationDescribe
                | Operation::AutomationPreview
                | Operation::AutomationTest
                | Operation::AutomationHelpWrite
                | Operation::AutomationSave
                | Operation::AutomationToggle
                | Operation::AutomationRunNow
        ) && !self.repo()?.workflows_on()
        {
            return Err(automations::workflows_off());
        }
        // Read-style like Test: "Describe the flow" answers an unsaved draft and writes only its
        // own `ai_run` record.
        if req.op == Operation::AutomationDescribe {
            return self.automation_describe(&req).await;
        }
        // Read-only: reads Teams channels from Microsoft and stores none of it.
        if req.op == Operation::AutomationPreview {
            return self.automation_preview(&req).await;
        }
        // Read-style like Test: runs an unsaved workflow once and writes only its `ai_run` record.
        if req.op == Operation::AutomationTest {
            return self.automation_test(&req).await;
        }
        // Read-style like Test: "Help me write" rewrites one text field and writes only its
        // own `ai_run` record.
        if req.op == Operation::AutomationHelpWrite {
            return self.automation_help_write(&req).await;
        }
        if req.op == Operation::TwinEventInspect {
            return self.twin_event_inspect(&req);
        }
        if req.op == Operation::SkillPackStatus {
            return self.skill_pack_status(&req);
        }
        if req.op == Operation::VoiceLayers {
            return self.voice_layers(&req).await;
        }
        if req.op == Operation::Playbooks {
            return self.plugin_playbooks(&req).await;
        }
        if req.op == Operation::SkillLearnVoice {
            return self.skill_learn_voice(&req).await;
        }
        if req.op == Operation::TwinDigest
            && req.data["refresh"].as_bool() != Some(true)
            && req.data["markSeen"].as_bool() != Some(true)
            && req.operation_id.is_none()
        {
            return self.twin_digest(&req).await;
        }
        if req.op == Operation::GraphCancel {
            *self.auth_attempt.lock().await = None;
            return Ok(json!({"cancelled":true}));
        }
        if req.op == Operation::OpenSource {
            // A link in an automation's result: the address comes from the stored run.
            if req.data["kind"] == "automation_run" {
                let run = required(&req.data, "id", 200)?;
                let n = req.data["link"]
                    .as_i64()
                    .ok_or_else(|| WorkspaceError::new("validation", "Choose a link."))?;
                graph::open_url(&self.automation_run_link(run, n)?)?;
                return Ok(json!({"opened":true}));
            }
            let (w, c) = self.active_workspace(&req, true)?;
            let c = c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
            let kind = required(&req.data, "kind", 30)?;
            let rid = required(&req.data, "id", 2000)?;
            let record = self.repo()?.record(kind, rid, Some(&c.id), None)?;
            if !repository::record_selected(&record, &w) {
                return Err(WorkspaceError::new(
                    "permission_required",
                    "This source is not selected.",
                ));
            }
            let field = if req.data["join"].as_bool() == Some(true) {
                "joinUrl"
            } else {
                "url"
            };
            graph::open_url(required(&record.data, field, 8192)?)?;
            return Ok(json!({"opened":true}));
        }
        // Shows a sample in the meeting popup: nothing stored changes.
        if req.op == Operation::MeetingAlertPreview {
            return self.popup_preview(now());
        }
        if req.op == Operation::Export {
            let snap = self.repo()?.snapshot()?;
            // User-owned content only. Provider bodies, account identity, tokens and AI-derived text are excluded.
            return Ok(
                json!({"version":1,"workspaces":snap.workspaces.iter().map(|w|json!({"id":w.id,"name":w.name,"layout":w.layout})).collect::<Vec<_>>(),"records":snap.records.into_iter().filter(|r|r.connection_id.is_none()&&matches!(r.kind.as_str(),"note"|"commitment"|"draft")).collect::<Vec<_>>()}),
            );
        }
        // Meeting recording (`recording::setup`): the read-style ones answer here; Try it runs
        // its probe before the mutation lock and saves inside it.
        if matches!(
            req.op,
            Operation::RecordingSetupStatus
                | Operation::RecordingModelDownload
                | Operation::RecordingModelRemove
                | Operation::RecordingPermissionRequest
                | Operation::RecordingAct
        ) {
            return crate::recording::setup::request(self, &req, self.feature_active("recording"));
        }
        let recording_on = self.feature_active("recording");
        if matches!(
            req.op,
            Operation::RecordingTest | Operation::RecordingSettingsSave
        ) && !recording_on
        {
            return Err(crate::recording::setup::off());
        }
        let tested = if req.op == Operation::RecordingTest {
            Some(crate::recording::setup::test_now(self, req.operation_id.as_deref()).await?)
        } else {
            None
        };
        // Detection may probe the CLIs for many seconds; it must finish before the
        // mutation lock is taken so it never blocks other writes.
        let detected = if req.op == Operation::AiSettingsSave {
            self.profiles.profiles().await
        } else {
            Vec::new()
        };
        let synchronous = !matches!(
            req.op,
            Operation::GraphConnect
                | Operation::GraphDisconnect
                | Operation::SourcesMore
                | Operation::ActionPrepare
                | Operation::ActionConfirm
                | Operation::JobCancel
                | Operation::TwinApprovalResolve
                | Operation::TwinFollowupSend
                | Operation::TwinDigest
        );
        let _mutation_guard = if synchronous {
            Some(self.mutations.lock().await)
        } else {
            None
        };
        if !self.repo()?.check_request(&req)? {
            return self
                .repo()?
                .operation_result(req.operation_id.as_deref().unwrap_or(""));
        }
        let response = match req.op {
            Operation::WorkspaceCreate => {
                let name = required(&req.data, "name", 80)?;
                let mut r = self.repo()?;
                // New workspaces follow the signed-in account automatically.
                let connection_id = r
                    .settings()?
                    .active_connection
                    .filter(|cid| r.connection(cid).is_ok_and(|c| c.status == "connected"));
                let w = Workspace {
                    id: req.operation_id.clone().unwrap_or_else(id),
                    name: name.into(),
                    color: valid_color(req.data["color"].as_str().unwrap_or("#2297f6"))?,
                    archived: false,
                    is_default: false,
                    connection_id,
                    revision: 0,
                    access_revision: 0,
                    profile_revision: 0,
                    sources: json!({"all":true}),
                    layout: vec![
                        "brief".into(),
                        "calendar".into(),
                        "inbox".into(),
                        "commitments".into(),
                        "focus".into(),
                        "automations".into(),
                    ],
                    widget_widths: json!({}),
                    today: json!({}),
                };
                r.save_workspace(&w)?;
                let mut s = r.settings()?;
                s.active_workspace = w.id.clone();
                r.settings_update(&s)?;
                json!({"id":w.id})
            }
            Operation::WorkspaceUpdate | Operation::LayoutSave => {
                let wid = req
                    .workspace_id
                    .as_deref()
                    .ok_or_else(|| WorkspaceError::new("validation", "Choose a workspace."))?;
                let mut r = self.repo()?;
                let mut w = r.workspace(wid)?;
                if let Some(name) = req.data.get("name") {
                    w.name = required(&json!({"name":name}), "name", 80)?.into();
                }
                if let Some(archived) = req.data["archived"].as_bool() {
                    if w.is_default && archived {
                        return Err(WorkspaceError::new(
                            "validation",
                            "Personal is the default workspace and remains available.",
                        ));
                    }
                    w.archived = archived;
                }
                if let Some(color) = req.data["color"].as_str() {
                    w.color = valid_color(color)?;
                }
                if let Some(layout) = req.data["layout"].as_array() {
                    let values: Vec<_> = layout.iter().filter_map(Value::as_str).collect();
                    if values.len() != layout.len()
                        || values.len() > MAX_WIDGETS
                        || values.iter().any(|v| !valid_widget_id(v))
                    {
                        return Err(WorkspaceError::new("validation", "Invalid Today layout."));
                    }
                    let mut seen = std::collections::HashSet::new();
                    w.layout = values
                        .into_iter()
                        .filter(|s| seen.insert(*s))
                        .map(String::from)
                        .collect();
                }
                if let Some(t) = req.data.get("today") {
                    w.today = today::valid_today(t)?;
                }
                if let Some(widths) = req.data.get("widgetWidths") {
                    let widths = widths.as_object().ok_or_else(|| {
                        WorkspaceError::new("validation", "Invalid widget widths.")
                    })?;
                    if widths.len() > MAX_WIDGET_WIDTHS
                        || widths.iter().any(|(k, v)| {
                            !valid_widget_id(k) || !matches!(v.as_i64(), Some(4 | 6 | 8 | 12))
                        })
                    {
                        return Err(WorkspaceError::new(
                            "validation",
                            "Choose a supported widget width.",
                        ));
                    }
                    w.widget_widths = json!(widths);
                }
                w.revision += 1;
                r.save_workspace(&w)?;
                let mut s = r.settings()?;
                if w.archived && s.active_workspace == w.id {
                    s.active_workspace = "personal".into();
                    r.settings_update(&s)?;
                }
                json!({"saved":true})
            }
            Operation::WorkspaceSelect => {
                let wid = required(&req.data, "id", 100)?;
                let mut r = self.repo()?;
                if r.workspace(wid)?.archived {
                    return Err(WorkspaceError::new(
                        "archived",
                        "Restore the workspace before opening it.",
                    ));
                }
                let mut s = r.settings()?;
                s.active_workspace = wid.into();
                r.settings_update(&s)?;
                json!({"selected":true})
            }
            Operation::RecordingSettingsSave => {
                crate::recording::setup::settings_save(self, recording_on, &req.data)?
            }
            Operation::RecordingTest => crate::recording::setup::save_test(
                self,
                recording_on,
                tested.clone().unwrap_or_default(),
            )?,
            Operation::SettingsUpdate => {
                // A new meetings folder brings the glossary and the tag list along.
                let root = req.data["meetings"]
                    .get("root")
                    .and_then(|_| self.texts_root());
                let workflows = self.repo()?.workflows_on();
                self.update_settings(&req.data)?;
                if self.repo()?.workflows_on() != workflows {
                    self.workflows_switched()?;
                }
                self.provider_settings_saved(&req.data);
                match self.carry_texts(root) {
                    Some(texts) => json!({"saved": true, "texts": texts}),
                    None => json!({"saved":true}),
                }
            }
            Operation::LocalSave | Operation::DraftSave => {
                let (w, _) = self.active_workspace(&req, false)?;
                let kind = if req.op == Operation::DraftSave {
                    "draft"
                } else {
                    required(&req.data, "kind", 30)?
                };
                if !matches!(kind, "note" | "commitment" | "draft" | "rule") {
                    return Err(WorkspaceError::new("validation", "Unsupported local item."));
                }
                if kind == tasks::KIND {
                    self.refuse_provider_id(&req.data)?;
                    // A commitment is a task: the change is merged into it, so its status,
                    // history and meeting fields stay, and its meeting's tasks.json follows.
                    let mut data = req.data.clone();
                    if let Some(fields) = data.as_object_mut() {
                        fields.remove("kind");
                        if fields.get("id").is_none_or(Value::is_null) {
                            let new = req.operation_id.clone().unwrap_or_else(id);
                            fields.insert("id".into(), new.into());
                        }
                    }
                    let _folders = self.meeting_lock();
                    let task = tasks::task_save(&mut *self.repo()?, &w.id, &data, now())?;
                    json!({"id": task.id})
                } else {
                    let text = required(&req.data, "text", 20000)?;
                    let record = Record {
                        id: if req.op == Operation::DraftSave {
                            format!("manual:{}", required(&req.data, "sourceId", 2000)?)
                        } else {
                            req.data["id"]
                                .as_str()
                                .map(String::from)
                                .unwrap_or_else(|| req.operation_id.clone().unwrap_or_else(id))
                        },
                        kind: kind.into(),
                        connection_id: None,
                        workspace_id: Some(w.id),
                        source: "local".into(),
                        revision: id(),
                        updated_at: now(),
                        data: json!({"text":text,"done":req.data["done"].as_bool().unwrap_or(false),"due":req.data["due"],"owner":req.data["owner"],"sourceId":req.data["sourceId"],"sourceRevision":req.data["sourceRevision"],"quote":req.data["quote"],"lane":req.data["lane"],"keyword":req.data["keyword"],"sender":req.data["sender"],"enabled":req.data["enabled"]}),
                    };
                    self.repo()?.put_record(&record)?;
                    json!({"id":record.id})
                }
            }
            Operation::LocalDelete => {
                let (w, _) = self.active_workspace(&req, false)?;
                let kind = required(&req.data, "kind", 30)?;
                if !matches!(kind, "note" | "commitment" | "draft" | "schedule" | "rule") {
                    return Err(WorkspaceError::new("validation", "Invalid local item."));
                }
                let rid = required(&req.data, "id", 200)?;
                if kind == tasks::KIND {
                    self.refuse_provider_id(&req.data)?;
                    // Its meeting's tasks.json follows; one already gone is deleted all the same.
                    let _folders = self.meeting_lock();
                    match tasks::task_delete(&mut *self.repo()?, &w.id, rid) {
                        Err(e) if e.code != "not_found" => return Err(e),
                        _ => {}
                    }
                } else {
                    self.repo()?.delete_local(kind, rid, &w.id)?;
                }
                json!({"deleted":true})
            }
            Operation::GraphConnect => self.graph_connect(connect_capabilities(&req.data)?).await?,
            Operation::GraphDisconnect => {
                *self.auth_attempt.lock().await = None;
                let cid = self.repo()?.settings()?.active_connection.ok_or_else(|| {
                    WorkspaceError::new("needs_login", "No Microsoft connection is active.")
                })?;
                {
                    let mut r = self.repo()?;
                    let mut c = r.connection(&cid)?;
                    c.generation += 1;
                    c.status = "disconnected".into();
                    c.policy_revision += 1;
                    r.save_connection(&c)?;
                    r.purge_connection(&cid, req.data["retainCache"].as_bool().unwrap_or(false))?;
                    let mut s = r.settings()?;
                    s.active_connection = None;
                    r.settings_update(&s)?;
                }
                *self.session.lock().await = graph::Session::default();
                graph::delete_secret(&self.paths.private, &cid)?;
                json!({"disconnected":true})
            }
            Operation::GraphBind => {
                let (mut w, _) = self.active_workspace(&req, false)?;
                let mut r = self.repo()?;
                let cid = r.settings()?.active_connection.ok_or_else(|| {
                    WorkspaceError::new("needs_login", "Connect Microsoft first.")
                })?;
                if w.connection_id.is_some()
                    && w.connection_id.as_deref() != Some(&cid)
                    && req.data["confirmReassignment"].as_bool() != Some(true)
                {
                    return Err(WorkspaceError::new("review_required","Reassignment removes previous account source selections. Confirm to continue."));
                }
                let rebind = w.connection_id.as_deref() != Some(&cid);
                if rebind || repository::sources_empty(&w.sources) {
                    w.sources = json!({"all":true});
                    w.connection_id = Some(cid);
                    w.revision += 1;
                    r.save_workspace(&w)?;
                    drop(r);
                    // Binding bumps the account's source revision, fencing any in-flight round.
                    self.queue_sync()?;
                }
                json!({"bound":true})
            }
            Operation::SourcesSave => {
                let (mut w, c) = self.active_workspace(&req, true)?;
                let c =
                    c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
                let mut r = self.repo()?;
                let sources = req.data["sources"].clone();
                validate_sources(&r, &c, &sources)?;
                w.sources = sources;
                w.revision += 1;
                r.save_workspace(&w)?;
                drop(r);
                self.queue_sync_with(true)?;
                json!({"saved":true})
            }
            Operation::SourcesMore => {
                let (_, c) = self.active_workspace(&req, true)?;
                let c =
                    c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
                if req.data["kind"].as_str() == Some("channels")
                    || req.data["source"].as_str() == Some("channels")
                {
                    let catalog = self.refresh_channel_catalog(&c).await?;
                    json!({"loaded":true,"channels":catalog})
                } else {
                    self.discover_chats(&c, true).await?;
                    json!({"loaded":true})
                }
            }
            Operation::SyncRequest => {
                self.queue_sync_with(true)?;
                json!({"queued":true})
            }
            Operation::CalendarWindow => {
                let (w, c) = self.active_workspace(&req, true)?;
                let c =
                    c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
                let start = req.data["start"].as_i64().unwrap_or(0);
                let end = req.data["end"].as_i64().unwrap_or(0);
                if start <= 0 || end <= start || end - start > 86400 * 124 {
                    return Err(WorkspaceError::new(
                        "validation",
                        "Choose a calendar window of at most 124 days.",
                    ));
                }
                let mut r = self.repo()?;
                let policy = r.policy(Some(&w.id), Some(&c.id))?;
                if let Some(job) = r.jobs()?.into_iter().find(|j| {
                    j.kind == "calendar_window"
                        && j.workspace_id.as_deref() == Some(&w.id)
                        && j.policy == policy
                        && j.payload["start"] == start
                        && j.payload["end"] == end
                        && matches!(j.state.as_str(), "queued" | "running")
                }) {
                    json!({"queued":true,"jobId":job.id})
                } else {
                    let job = new_job(
                        "calendar_window",
                        format!("calendar-window:{}", id()),
                        Some(w.id),
                        Some(c.id),
                        now(),
                        policy,
                        json!({"start":start,"end":end}),
                    );
                    r.enqueue(&job)?;
                    json!({"queued":true,"jobId":job.id})
                }
            }
            Operation::InboxDecision => self.inbox_decision(&req)?,
            Operation::InboxBulkDecision => self.inbox_bulk_decision(&req)?,
            Operation::ActionPrepare => self.prepare_action(&req).await?,
            Operation::ActionConfirm => self.confirm_action(&req).await?,
            Operation::ScheduleSave => self.save_schedule(&req)?,
            Operation::ScheduleDelete => {
                let (w, _) = self.active_workspace(&req, false)?;
                self.repo()?
                    .delete_local("schedule", required(&req.data, "id", 200)?, &w.id)?;
                json!({"deleted":true})
            }
            Operation::JobCancel | Operation::JobRetry => {
                let (w, _) = self.active_workspace(&req, false)?;
                let mut r = self.repo()?;
                let jid = required(&req.data, "id", 200)?;
                let mut job = r
                    .jobs()?
                    .into_iter()
                    .find(|j| {
                        j.id == jid
                            && (j.workspace_id.as_deref() == Some(&w.id) || j.kind == "sync")
                    })
                    .ok_or_else(|| WorkspaceError::new("not_found", "Job is unavailable."))?;
                if req.op == Operation::JobRetry {
                    if matches!(
                        job.kind.as_str(),
                        "notification" | "send" | "reminder" | twin::JOB_TWIN_REPLY
                    ) {
                        return Err(WorkspaceError::new(
                            "review_required",
                            "Check the previous dispatch outcome before creating a new action.",
                        ));
                    }
                    if job.kind == "automation_run" && job.payload["dispatchStartedAt"].is_i64() {
                        return Err(WorkspaceError::new(
                            "review_required",
                            "This run may already have posted. Check the conversation before running it again.",
                        ));
                    }
                    r.check_policy(
                        job.workspace_id.as_deref(),
                        job.connection_id.as_deref(),
                        &job.policy,
                    )?;
                    job.state = "queued".into();
                    job.due_at = now();
                    job.error_class = None;
                    job.error_code = None;
                } else {
                    if !matches!(job.state.as_str(), "queued" | "running" | "blocked")
                        || job.payload["dispatchStartedAt"].is_i64()
                    {
                        return Err(WorkspaceError::new("conflict", "This job already completed or began OS submission. Check Activity for its outcome."));
                    }
                    job.state = "cancelled".into();
                }
                r.save_job(&job)?;
                drop(r);
                if req.op == Operation::JobCancel {
                    self.cancel_graph_job(&job.id);
                    self.cancel_ai_job(&job.id);
                    if job.kind == "transcript_download" {
                        self.note_save_stopped(&job);
                    }
                }
                json!({"saved":true})
            }
            Operation::NotificationPermission => {
                let permission = self
                    .app()?
                    .notification()
                    .request_permission()
                    .map_err(|_| {
                        WorkspaceError::new(
                            "notification",
                            "Cannot request OS notifications. Open system notification settings.",
                        )
                    })?;
                let mut r = self.repo()?;
                let mut s = r.settings()?;
                s.notifications = permission == tauri_plugin_notification::PermissionState::Granted;
                s.notification_permission = if s.notifications {
                    "os_managed"
                } else {
                    "denied"
                }
                .into();
                r.settings_update(&s)?;
                json!({"permission":s.notification_permission})
            }
            Operation::NotificationTest => {
                let (w, _) = self.active_workspace(&req, false)?;
                let mut r = self.repo()?;
                if !r.settings()?.notifications {
                    return Err(WorkspaceError::new(
                        "permission_required",
                        "Enable app notifications first.",
                    ));
                }
                let policy = r.policy(Some(&w.id), None)?;
                r.enqueue(&new_job(
                    "reminder",
                    format!("test:{}", req.operation_id.as_deref().unwrap_or("")),
                    Some(w.id),
                    None,
                    now(),
                    policy,
                    json!({"title":"CodeMie Connect test reminder","expiresAt":now()+120}),
                ))?;
                json!({"queued":true})
            }
            Operation::AiSettingsSave => self.ai_settings_save(&req, &detected)?,
            Operation::AiDraft => self.queue_ai_draft(&req)?,
            Operation::AiSummarize => self.queue_ai_summary(&req)?,
            Operation::AutomationSave
            | Operation::AutomationDelete
            | Operation::CheckSetSave
            | Operation::CheckSetDelete
            | Operation::AutomationToggle
            | Operation::TrackedMove
            | Operation::TrackedFlagClear
            | Operation::AutomationRunNow => self.automation_op(&req)?,
            Operation::MeetingCheck
            | Operation::MeetingDownload
            | Operation::MeetingImport
            | Operation::MeetingSpeakers => self.meeting_op(&req)?,
            Operation::MeetingNotes
            | Operation::MeetingSet
            | Operation::MeetingDoc
            | Operation::MeetingVoiceName
            | Operation::MeetingRecordingRetry
            | Operation::MeetingRecordingDelete => self.notes_op(&req)?,
            Operation::TemplateSave
            | Operation::TemplateDelete
            | Operation::MeetingRuleSave
            | Operation::MeetingRuleDelete
            | Operation::MeetingRuleOrder
            | Operation::MeetingTextSave => self.library_op(&req)?,
            Operation::TaskSave | Operation::TaskDelete => self.task_op(&req)?,
            Operation::ProviderTask => self.provider_task_op(&req)?,
            Operation::CommRuleSave => self.comm_rule_save(&req)?,
            Operation::CommRuleDelete => self.comm_rule_delete(&req)?,
            Operation::AutopilotSet => self.autopilot_set(&req)?,
            Operation::VoiceLayersSet => self.voice_layers_set(&req).await?,
            Operation::TwinApprovalResolve => self.twin_approval_resolve(&req).await?,
            Operation::TwinFollowupSend => self.twin_followup_send(&req).await?,
            Operation::TwinDigest => self.twin_digest(&req).await?,
            Operation::SkillPlaybookSave => self.skill_playbook_save(&req)?,
            Operation::SkillContextSave => self.skill_context_save(&req)?,
            Operation::SkillRefFolderAdd => self.skill_ref_folder_add(&req)?,
            _ => return Err(WorkspaceError::new("validation", "Unsupported operation.")),
        };
        self.repo()?
            .finish_operation(req.operation_id.as_deref().unwrap_or(""), &response)?;
        self.refresh_incidents()?;
        self.meeting_alerts_after_change(now());
        self.emit("workspace:changed");
        Ok(response)
    }
    fn update_settings(&self, data: &Value) -> Result<()> {
        let mut r = self.repo()?;
        let mut s = r.settings()?;
        // First: a refused meeting setting leaves everything else untouched too.
        if let Some(meetings) = data.get("meetings") {
            s.meetings.apply(meetings)?;
        }
        if let Some(menu_bar) = data.get("menuBar") {
            s.menu_bar.apply(menu_bar)?;
        }
        if let Some(hours) = data.get("workingHours") {
            let hours: working_hours::WorkingHours = serde_json::from_value(hours.clone())
                .map_err(|_| {
                    let mut e = WorkspaceError::new("validation", "Use days, start and end.");
                    e.field = Some("workingHours".into());
                    e
                })?;
            working_hours::validate(&hours, "workingHours")?;
            s.working_hours = hours;
        }
        let old_registration = (s.client_id.clone(), s.tenant.clone());
        if let Some(theme) = data["theme"].as_str() {
            if !matches!(theme, "light" | "dark" | "system") {
                return Err(WorkspaceError::new("validation", "Unknown theme."));
            }
            s.theme = theme.into();
        }
        if let Some(zone) = data["timeZone"].as_str() {
            zone.parse::<chrono_tz::Tz>().map_err(|_| {
                WorkspaceError::new("validation", "Use an IANA time zone such as Europe/Kyiv.")
            })?;
            s.time_zone = zone.into();
        }
        if let Some(v) = data["background"].as_bool() {
            s.background = v;
        }
        if let Some(v) = data["launchAtLogin"].as_bool() {
            use tauri_plugin_autostart::ManagerExt;
            let launch = self.app()?.autolaunch();
            (if v { launch.enable() } else { launch.disable() }).map_err(|_| {
                WorkspaceError::new(
                    "io",
                    "Could not change launch-at-login. Check OS login-item settings.",
                )
            })?;
            s.launch_at_login = v;
        }
        if let Some(v) = data["criticalRepeat"].as_bool() {
            s.critical_repeat = v;
        }
        if let Some(days) = data["syncDays"].as_i64() {
            if ![1, 7, 30, 90].contains(&days) {
                return Err(WorkspaceError::new(
                    "validation",
                    "Choose a supported initial mail/chat window.",
                ));
            }
            s.sync_days = days;
            if let Some(cid) = &s.active_connection {
                let mut c = r.connection(cid)?;
                c.source_revision += 1;
                r.save_connection(&c)?;
                // Chat high-water marks were taken for the old window; re-read from the new start.
                r.clear_cursor_prefix(cid, "chat:")?;
            }
        }
        if let Some(min) = data["syncEveryMin"].as_i64() {
            if !SYNC_EVERY_MIN.contains(&min) {
                return Err(WorkspaceError::new(
                    "validation",
                    "Choose a supported sync interval.",
                ));
            }
            s.sync_every_min = min;
        }
        if let Some(v) = data["notifications"].as_bool() {
            if v && !matches!(s.notification_permission.as_str(), "granted" | "os_managed") {
                return Err(WorkspaceError::new(
                    "permission_required",
                    "Enable operating-system notification permission first.",
                ));
            }
            s.notifications = v;
        }
        if let Some(v) = data["notificationPreview"].as_bool() {
            s.notification_preview = v;
        }
        if let Some(v) = data["workflows"].as_bool() {
            s.workflows = v;
        }
        if let Some(v) = data["meetingPopup"].as_bool() {
            s.meeting_popup = v;
        }
        if let Some(min) = data.get("meetingPopupMin") {
            s.meeting_popup_min = min
                .as_i64()
                .filter(|m| meeting_alert::LEAD_MIN.contains(m))
                .ok_or_else(|| {
                    WorkspaceError::new("validation", "Choose when the meeting popup appears.")
                })?;
        }
        for (key, target) in [
            ("quietStart", &mut s.quiet_start),
            ("quietEnd", &mut s.quiet_end),
        ] {
            if let Some(v) = data[key].as_str() {
                chrono::NaiveTime::parse_from_str(v, "%H:%M")
                    .map_err(|_| WorkspaceError::new("validation", "Quiet times use HH:MM."))?;
                *target = v.into();
            }
        }
        if let Some(v) = data.get("mailSignature") {
            s.mail_signature = mail_html::signature_setting(v)?;
        }
        if let Some(v) = data["clientId"].as_str() {
            s.client_id = v.into();
        }
        if let Some(v) = data["tenant"].as_str() {
            s.tenant = v.into();
        }
        graph::validate_registration(&s.client_id, &s.tenant)?;
        if old_registration != (s.client_id.clone(), s.tenant.clone()) {
            for mut c in r.connections()? {
                c.generation += 1;
                c.policy_revision += 1;
                c.status = "needs_login".into();
                c.sync_error = Some(
                    "Microsoft application registration changed. Sign in again in Settings.".into(),
                );
                r.save_connection(&c)?;
            }
        }
        if data.get("focusUntil").is_some() {
            s.focus_until = data["focusUntil"]
                .as_i64()
                .filter(|t| *t > now() && *t < now() + 86400);
        }
        if let Some(values) = data["capabilities"].as_array() {
            let enabled: Vec<String> = values
                .iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect();
            if enabled.len() != values.len()
                || enabled.iter().any(|s| graph::scope_for(s).is_none())
            {
                return Err(WorkspaceError::new(
                    "validation",
                    "Unknown Microsoft capability.",
                ));
            }
            let cid = s
                .active_connection
                .as_deref()
                .ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft first."))?;
            let mut c = r.connection(cid)?;
            c.enabled = enabled;
            c.policy_revision += 1;
            r.save_connection(&c)?;
        }
        r.settings_update(&s)
    }
    fn inbox_decision(&self, req: &Request) -> Result<Value> {
        let (w, c) = self.active_workspace(req, true)?;
        let c = c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
        let rid = required(&req.data, "id", 2000)?;
        let items = {
            let r = self.repo()?;
            let mut items = r.account_workspace_records(&c.id, &w.id)?;
            inbox::project(&r, &w, Some(&c), &mut items)?;
            items
        };
        let source = items
            .iter()
            .find(|r| r.kind == "message" && r.id == rid)
            .cloned()
            .ok_or_else(|| {
                WorkspaceError::new("not_found", "Inbox item is no longer available.")
            })?;
        inbox_source_check(&source, &c, &w)?;
        let action = required(&req.data, "action", 30)?;
        let thread = prompts::conversation_key(&source);
        let existing = self
            .repo()?
            .record("decision", rid, Some(&c.id), Some(&w.id))
            .ok();
        let mut data=existing.map(|r|r.data).unwrap_or_else(||json!({"lane":null,"lifecycle":"open","snoozedUntil":null,"sourceRevision":source.revision}));
        match action {
            "lane" => {
                let lane = required(&req.data, "lane", 30)?;
                if !["critical", "reply", "waiting", "fyi", "low", "decisions"].contains(&lane) {
                    return Err(WorkspaceError::new("validation", "Unknown Inbox lane."));
                }
                if inbox::raises_alerts(&source)
                    && lane != "critical"
                    && req.data["acknowledge"].as_bool() != Some(true)
                {
                    return Err(WorkspaceError::new(
                        "review_required",
                        "Acknowledge this critical incident before moving it.",
                    ));
                }
                data["lane"] = lane.into();
                // When the user last chose where it goes: only that outranks a tracked stage.
                data["laneAt"] = now().into();
                data["waitingSince"] = if lane == "waiting" {
                    now().into()
                } else {
                    Value::Null
                };
            }
            "archive" => {
                data["lifecycle"] = "archived".into();
                data["laneAt"] = now().into();
            }
            "restore" => data["lifecycle"] = "open".into(),
            "snooze" => {
                let until = req.data["until"].as_i64().unwrap_or(0);
                if until < now() || until > now() + 86400 * 31 {
                    return Err(WorkspaceError::new(
                        "validation",
                        "Choose a snooze within the next 31 days.",
                    ));
                }
                data["snoozedUntil"] = until.into();
                if inbox::raises_alerts(&source) {
                    if req.data["confirmGlobal"].as_bool() != Some(true) {
                        return Err(WorkspaceError::new("review_required","Critical snooze pauses this incident across workspaces. Confirm the global pause."));
                    }
                    let iid = required(&source.data, "incidentId", 100)?;
                    let mut repo = self.repo()?;
                    let mut incident = repo.record("incident", iid, Some(&c.id), None)?;
                    incident.data["snoozedUntil"] = until.into();
                    repo.put_record(&incident)?;
                    for mut job in repo.jobs()?.into_iter().filter(|j| {
                        j.state == "queued" && j.payload["incidentId"].as_str() == Some(iid)
                    }) {
                        job.due_at = until;
                        repo.save_job(&job)?;
                    }
                }
            }
            "acknowledge" => data["acknowledgedAt"] = now().into(),
            _ => {
                return Err(WorkspaceError::new(
                    "validation",
                    "Unsupported Inbox decision.",
                ))
            }
        }
        // Done, and its undo, apply to the whole thread: no message of it is left in the Inbox.
        let siblings = match action {
            "archive" | "restore" => {
                let mut done = std::collections::HashSet::from([rid.to_string()]);
                thread_lifecycle(&items, &source, &c, &w, &data["lifecycle"], &mut done)
            }
            _ => Vec::new(),
        };
        let r = Record {
            id: rid.into(),
            kind: "decision".into(),
            connection_id: Some(c.id.clone()),
            workspace_id: Some(w.id),
            source: source.source,
            revision: id(),
            updated_at: now(),
            data,
        };
        let mut writes = vec![r];
        writes.extend(siblings);
        {
            let mut repo = self.repo()?;
            if action == "archive" {
                // Done acknowledges the Critical messages it closes, in the same write.
                let incidents = archive_incidents(&items, &writes);
                repo.put_records_acknowledging(&writes, &c.id, &incidents, now())?;
            } else {
                repo.put_records(&writes)?;
            }
        }
        let tracked_kind = match (action, req.data["lane"].as_str()) {
            ("archive", _) => Some(automations::StageKind::Done),
            ("lane", Some("waiting")) => Some(automations::StageKind::Waiting),
            _ => None,
        };
        if let Some(kind) = tracked_kind {
            self.tracked_inbox_move(&c.id, &thread, kind)?;
        } else if action == "restore" {
            self.tracked_inbox_undo_done(&c.id, &thread)?;
        }
        if action == "acknowledge" || req.data["acknowledge"].as_bool() == Some(true) {
            self.acknowledge_incident(&c.id, source.data["incidentId"].as_str().unwrap_or(rid))?;
        }
        Ok(json!({"saved":true}))
    }
    /// Archives or restores many Inbox messages in one write. Ids that cannot change are
    /// reported in `skipped` with a code rather than failing the whole request.
    fn inbox_bulk_decision(&self, req: &Request) -> Result<Value> {
        let (w, c) = self.active_workspace(req, true)?;
        let c = c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
        let lifecycle = match required(&req.data, "action", 30)? {
            "archive" => "archived",
            "restore" => "open",
            _ => {
                return Err(WorkspaceError::new(
                    "validation",
                    "Unsupported Inbox decision.",
                ))
            }
        };
        let ids = req.data["ids"]
            .as_array()
            .ok_or_else(|| WorkspaceError::new("validation", "Choose Inbox items."))?;
        let mut seen = std::collections::HashSet::new();
        let mut ids_in_order = Vec::new();
        for v in ids {
            let id = v
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 2000)
                .ok_or_else(|| WorkspaceError::new("validation", "Choose Inbox items."))?;
            if seen.insert(id) {
                ids_in_order.push(id);
            }
        }
        if ids_in_order.is_empty() {
            return Ok(json!({"changed":[],"skipped":[]}));
        }
        let mut repo = self.repo()?;
        let mut items = repo.account_workspace_records(&c.id, &w.id)?;
        inbox::project(&repo, &w, Some(&c), &mut items)?;
        let decisions: std::collections::HashMap<&str, &Record> = items
            .iter()
            .filter(|r| r.kind == "decision")
            .map(|r| (r.id.as_str(), r))
            .collect();
        let messages: std::collections::HashMap<&str, &Record> = items
            .iter()
            .filter(|r| r.kind == "message")
            .map(|r| (r.id.as_str(), r))
            .collect();
        let (mut changed, mut skipped, mut writes) = (Vec::new(), Vec::new(), Vec::new());
        // Every id the request has written, so a thread asked for twice is written once.
        let mut done = std::collections::HashSet::new();
        // The conversations it marks done or brings back, for their tracked items.
        let mut threads = std::collections::BTreeSet::new();
        for rid in ids_in_order {
            let Some(source) = messages.get(rid) else {
                skipped.push(json!({"id":rid,"code":"not_found"}));
                continue;
            };
            if let Err(e) = inbox_source_check(source, &c, &w) {
                skipped.push(json!({"id":rid,"code":e.code}));
                continue;
            }
            threads.insert(prompts::conversation_key(source));
            if !done.contains(rid) {
                let mut data = decisions.get(rid).map(|r| r.data.clone()).unwrap_or_else(
                    || json!({"lane":null,"lifecycle":"open","snoozedUntil":null,"sourceRevision":source.revision}),
                );
                if data["lifecycle"] == lifecycle {
                    skipped.push(json!({"id":rid,"code":"unchanged"}));
                } else {
                    data["lifecycle"] = lifecycle.into();
                    if lifecycle == "archived" {
                        data["laneAt"] = now().into();
                    }
                    writes.push(Record {
                        id: rid.into(),
                        kind: "decision".into(),
                        connection_id: Some(c.id.clone()),
                        workspace_id: Some(w.id.clone()),
                        source: source.source.clone(),
                        revision: id(),
                        updated_at: now(),
                        data,
                    });
                    changed.push(rid.to_string());
                }
                done.insert(rid.to_string());
            }
            // The rest of its thread, as Done on one message does.
            for sibling in
                thread_lifecycle(&items, source, &c, &w, &Value::from(lifecycle), &mut done)
            {
                changed.push(sibling.id.clone());
                writes.push(sibling);
            }
        }
        if !writes.is_empty() {
            let incidents = archive_incidents(&items, &writes);
            repo.put_records_acknowledging(&writes, &c.id, &incidents, now())?;
        }
        // The tracked moves take the state lock before the repository.
        drop(repo);
        for thread in &threads {
            if lifecycle == "archived" {
                self.tracked_inbox_move(&c.id, thread, automations::StageKind::Done)?;
            } else {
                self.tracked_inbox_undo_done(&c.id, thread)?;
            }
        }
        Ok(json!({"changed":changed,"skipped":skipped}))
    }
    fn acknowledge_incident(&self, cid: &str, rid: &str) -> Result<()> {
        let mut r = self.repo()?;
        if let Ok(mut incident) = r.record("incident", rid, Some(cid), None) {
            incident.data["acknowledgedAt"] = now().into();
            incident.revision = id();
            r.put_record(&incident)?;
        }
        for mut job in r.jobs()?.into_iter().filter(|j| {
            j.connection_id.as_deref() == Some(cid)
                && j.payload["incidentId"].as_str() == Some(rid)
                && j.state == "queued"
        }) {
            job.state = "cancelled".into();
            job.result = Some("Acknowledged".into());
            r.save_job(&job)?;
        }
        Ok(())
    }
    fn save_schedule(&self, req: &Request) -> Result<Value> {
        let (w, _) = self.active_workspace(req, false)?;
        let kind = required(&req.data, "kind", 30)?;
        if kind == "event_reminder" {
            let (_, c) = self.active_workspace(req, true)?;
            let c = c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
            let event_id = required(&req.data, "eventId", 2000)?;
            let mut r = self.repo()?;
            let event = r.record("event", event_id, Some(&c.id), None)?;
            if !repository::record_selected(&event, &w) || event.data["cancelled"] == true {
                return Err(WorkspaceError::new(
                    "permission_required",
                    "This calendar event is unavailable.",
                ));
            }
            let minutes = req.data["minutes"].as_i64().unwrap_or(10);
            if ![5, 10, 15, 30].contains(&minutes) {
                return Err(WorkspaceError::new(
                    "validation",
                    "Choose an available reminder interval.",
                ));
            }
            let start = graph::timestamp(event.data["start"].as_str().unwrap_or(""));
            if start <= now() {
                return Err(WorkspaceError::new(
                    "validation",
                    "This event has already started.",
                ));
            }
            let policy = r.policy(Some(&w.id), Some(&c.id))?;
            let job = new_job(
                "reminder",
                format!("event:{}:{}:{minutes}", event.id, event.revision),
                Some(w.id),
                Some(c.id),
                start - minutes * 60,
                policy,
                json!({"eventId":event.id,"eventRevision":event.revision,"title":event.data["title"],"expiresAt":start}),
            );
            r.enqueue(&job)?;
            return Ok(json!({"saved":true}));
        }
        // The morning brief is an automation now (DESIGN 6.6); schedules only remind.
        if kind != "reminder" {
            return Err(WorkspaceError::new("validation", "Unsupported schedule."));
        }
        let time = required(&req.data, "time", 5)?;
        let zone = required(&req.data, "timeZone", 100)?;
        let weekdays = req.data["weekdays"].as_bool().unwrap_or(false);
        let next = schedules::next_occurrence(zone, time, weekdays, now())?;
        let record = Record {
            id: req.data["id"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| req.operation_id.clone().unwrap_or_else(id)),
            kind: "schedule".into(),
            connection_id: None,
            workspace_id: Some(w.id),
            source: "local".into(),
            revision: id(),
            updated_at: now(),
            data: json!({"kind":kind,"time":time,"timeZone":zone,"weekdays":weekdays,"enabled":req.data["enabled"].as_bool().unwrap_or(true),"nextAt":next,"label":req.data["label"].as_str().unwrap_or("Workspace reminder")}),
        };
        self.repo()?.put_record(&record)?;
        Ok(json!({"nextAt":next}))
    }
    fn materialize_schedules(&self) -> Result<()> {
        materialize_due_schedules(&mut *self.repo()?)
    }
    fn deliver_notification(&self, job: &Job) -> Result<String> {
        let mut r = self.repo()?;
        r.check_claim(&job.id, job.attempts)?;
        if job_paused(job) {
            return Ok("Skipped: workspaces are hidden".into());
        }
        r.check_policy(
            job.workspace_id.as_deref(),
            job.connection_id.as_deref(),
            &job.policy,
        )?;
        let s = r.settings()?;
        if job.kind == "notification"
            && job.key.starts_with("critical:")
            && job.key.ends_with(":1")
            && !s.critical_repeat
        {
            return Ok("Critical repeat was disabled before submission".into());
        }
        if !s.notifications {
            let message = "Notifications are disabled. The reminder remains in Activity.";
            note_run_notification(&mut r, job, "disabled", message);
            return Err(WorkspaceError::new("permission_required", message));
        }
        if job.payload["expiresAt"].as_i64().is_some_and(|t| t < now()) {
            note_run_notification(&mut r, job, "expired", "It was too late to show it.");
            return Ok("Skipped expired reminder".into());
        }
        if let Some(eid) = job.payload["eventId"].as_str() {
            let event = r.record("event", eid, job.connection_id.as_deref(), None)?;
            if event.revision != job.payload["eventRevision"].as_str().unwrap_or("")
                || event.data["cancelled"] == true
            {
                return Err(WorkspaceError::new(
                    "cancelled",
                    "The calendar event changed. Set a new reminder after review.",
                ));
            }
        }
        // A held reply handled before its notification went out needs none.
        if let Some(aid) = job.payload["approvalId"].as_str() {
            let wid = job.workspace_id.as_deref().unwrap_or("personal");
            let pending = r
                .record(twin::KIND_TWIN_APPROVAL, aid, None, Some(wid))
                .is_ok_and(|a| a.data["status"].as_str().unwrap_or("pending") == "pending");
            if !pending {
                return Ok("Skipped: the held reply was already handled".into());
            }
        }
        if let Some(sid) = job.payload["scheduleId"].as_str() {
            let wid = job.workspace_id.as_deref().unwrap_or("personal");
            let schedule = r.record("schedule", sid, None, Some(wid))?;
            if schedule.data["enabled"].as_bool() != Some(true)
                || schedule.revision != job.payload["scheduleRevision"].as_str().unwrap_or("")
            {
                return Err(WorkspaceError::new("cancelled", "Schedule changed."));
            }
        }
        let critical = job.payload["critical"].as_bool().unwrap_or(false);
        if let Some(rule_id) = job.payload["ruleId"].as_str().filter(|id| *id != "manual") {
            let rule = r.record("rule", rule_id, None, job.workspace_id.as_deref())?;
            if rule.data["enabled"] == false
                || rule.revision != job.payload["ruleRevision"].as_str().unwrap_or("")
            {
                return Err(WorkspaceError::new(
                    "cancelled",
                    "The critical notification rule changed.",
                ));
            }
        }
        if let Some(rid) = job.payload["incidentId"].as_str() {
            if let Some(cid) = job.connection_id.as_deref() {
                let incident = r.record("incident", rid, Some(cid), None)?;
                if let Some(item_id) = job.payload["itemId"].as_str() {
                    let source = r.record("message", item_id, Some(cid), None).map_err(|_| {
                        WorkspaceError::new("cancelled", "Notification source is unavailable.")
                    })?;
                    let wid = job.workspace_id.as_deref().unwrap_or("personal");
                    let workspace = r.workspace(wid)?;
                    let connection = r.connection(cid)?;
                    if !repository::source_available(&source)
                        || !repository::record_selected(&source, &workspace)
                        || !repository::source_permitted(&source, &connection)
                    {
                        return Err(WorkspaceError::new(
                            "cancelled",
                            "Notification source moved or became unavailable.",
                        ));
                    }
                    if incident.data["sourceRevision"].as_str() != Some(source.revision.as_str()) {
                        let mut current = vec![source];
                        if let Ok(decision) = r.record("decision", item_id, Some(cid), Some(wid)) {
                            current.push(decision);
                        }
                        if let Ok(catalog) = r.record("catalog", "chats", Some(cid), None) {
                            current.push(catalog);
                        }
                        inbox::project(&r, &workspace, Some(&connection), &mut current)?;
                        if !current.iter().any(|item| {
                            item.id == item_id
                                && item.data["lane"] == "critical"
                                && item.data["incidentId"].as_str() == Some(rid)
                        }) {
                            return Err(WorkspaceError::new(
                                "cancelled",
                                "The source no longer matches this critical incident.",
                            ));
                        }
                    }
                }
                if incident.data["acknowledgedAt"].as_i64().is_some() {
                    return Ok("Acknowledged before submission".into());
                }
                if let Some(until) = incident.data["snoozedUntil"]
                    .as_i64()
                    .filter(|t| *t > now())
                {
                    r.defer_claim(job, until)?;
                    return Ok("Deferred by global incident snooze".into());
                }
            }
        }
        if !critical && quiet_or_focus(&s, now()) {
            note_run_notification(
                &mut r,
                job,
                "suppressed",
                "Quiet hours or focus were on, so it was not shown.",
            );
            return Ok("Suppressed by app quiet/focus settings; visible in Activity".into());
        }
        let (title, body) = notification_text(&s, &job.payload);
        // Notifications that share a `notificationKey` (an automation's failures) are one OS entry.
        let os_key = job.payload["notificationKey"].as_str().unwrap_or(&job.key);
        let nid = (u32::from_le_bytes(sha256_prefix(os_key)) & 0x7fffffff) as i32;
        let mut submitting = job.clone();
        submitting.payload["dispatchStartedAt"] = now().into();
        r.save_job(&submitting)?;
        // Keep the repository guard through submission so ack/policy writes cannot overtake dispatch.
        let mut builder = self.app()?.notification().builder().id(nid);
        for (key, value) in notification_extras(job) {
            builder = builder.extra(key, value);
        }
        let shown = builder.title(title).body(body).show();
        if shown.is_err() {
            let message = "OS notification submission failed. The reminder remains in Activity.";
            note_run_notification(&mut r, job, "failed", message);
            return Err(WorkspaceError::new("notification", message));
        }
        note_run_notification(
            &mut r,
            job,
            "submitted",
            if cfg!(windows) {
                "Sent to Windows; Do not disturb and notification settings decide whether it shows."
            } else {
                "Sent to macOS; Focus and notification settings decide whether it shows."
            },
        );
        drop(r);
        Ok("OS submission requested; display depends on OS Focus and notification settings".into())
    }
    fn refresh_incidents(&self) -> Result<()> {
        let (revision, changes_from, c, active_workspaces) = {
            let r = self.repo()?;
            let revision = r.revision()?;
            let changes_from = r.changes_from()?;
            let workspaces = r.workspaces()?;
            let Some(c) = r
                .settings()?
                .active_connection
                .and_then(|id| r.connection(&id).ok())
            else {
                return Ok(());
            };
            let active: Vec<Workspace> = workspaces
                .into_iter()
                .filter(|w| {
                    !w.archived && background_active(w) && w.connection_id.as_deref() == Some(&c.id)
                })
                .collect();
            (revision, changes_from, c, active)
        };
        for w in &active_workspaces {
            let fp = json!([
                c.generation,
                c.policy_revision,
                c.source_revision,
                w.access_revision,
                w.sources
            ]);
            let prev_cursor = self
                .incident_cursors
                .lock()
                .ok()
                .and_then(|map| map.get(&(c.id.clone(), w.id.clone())).cloned());
            if let Some((last_rev, last_fp)) = &prev_cursor {
                if *last_rev == revision && *last_fp == fp {
                    continue;
                }
            }

            let work = {
                let r = self.repo()?;
                let incremental_convs: Option<Vec<String>> = match &prev_cursor {
                    Some((last_rev, last_fp))
                        if *last_rev >= changes_from && *last_rev < revision && *last_fp == fp =>
                    {
                        let rows = r.changes_since_rows(*last_rev)?;
                        let rule_changed = rows
                            .iter()
                            .any(|row| row.tbl == "record" && row.kind == "rule");
                        if rule_changed {
                            None
                        } else {
                            let mut convs = std::collections::HashSet::new();
                            let mut need_full = false;
                            for row in rows.iter().filter(|row| row.tbl == "record") {
                                match row.kind.as_str() {
                                    "message" => {
                                        convs.insert(row.conversation.clone().unwrap_or_default());
                                    }
                                    "decision" => {
                                        if let Ok(m) =
                                            r.record("message", &row.id, Some(&c.id), None)
                                        {
                                            convs.insert(
                                                m.data["conversationId"]
                                                    .as_str()
                                                    .unwrap_or("")
                                                    .to_string(),
                                            );
                                        }
                                    }
                                    "incident" => {
                                        if row.deleted {
                                            need_full = true;
                                            break;
                                        }
                                        let found = r
                                            .record("incident", &row.id, Some(&c.id), None)
                                            .ok()
                                            .and_then(|inc| {
                                                inc.data["itemId"].as_str().and_then(|mid| {
                                                    r.record("message", mid, Some(&c.id), None).ok()
                                                })
                                            });
                                        if let Some(m) = found {
                                            convs.insert(
                                                m.data["conversationId"]
                                                    .as_str()
                                                    .unwrap_or("")
                                                    .to_string(),
                                            );
                                        } else {
                                            need_full = true;
                                            break;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            if need_full {
                                None
                            } else {
                                Some(convs.into_iter().collect())
                            }
                        }
                    }
                    _ => None,
                };

                if let Some(convs) = &incremental_convs {
                    if convs.is_empty() {
                        if let Ok(mut map) = self.incident_cursors.lock() {
                            map.insert((c.id.clone(), w.id.clone()), (revision, fp));
                        }
                        continue;
                    }
                }

                let mut records = match incremental_convs {
                    Some(convs) => r.provider_messages_of_conversations(&c.id, &convs)?,
                    None => r.provider_records(&c.id, "message")?,
                };
                records.extend(r.workspace_decisions(&c.id, &w.id)?);
                if let Ok(lanes) = r.record("catalog", repository::CHAT_LANES, Some(&c.id), None) {
                    records.push(lanes);
                } else if let Ok(chats) = r.record("catalog", "chats", Some(&c.id), None) {
                    records.push(chats);
                }
                let inputs =
                    inbox::load_inputs(&r, w, &c, inbox::has_channel_messages_in(&records))?;
                (records, inputs)
            };

            let (mut messages, inputs) = work;
            inbox::project_in_memory(w, &c, &mut messages, None, &inputs);
            messages.sort_by_key(|m| std::cmp::Reverse(m.data["at"].as_i64().unwrap_or(0)));
            let critical = |m: &&Record| {
                m.kind == "message"
                    && repository::record_selected(m, w)
                    && repository::source_permitted(m, &c)
                    && m.data["isMine"] != true
                    && repository::source_available(m)
                    && inbox::raises_alerts(m)
            };
            // Your reply is the thread's newest message: it answers the alert, as Acknowledge
            // does, so its reminders stop and no new episode starts while it stays answered.
            let answered: std::collections::BTreeSet<&str> = messages
                .iter()
                .filter(critical)
                .filter(|m| m.data["threadAnswered"] == true && m.data["acknowledgedAt"].is_null())
                .filter_map(|m| m.data["incidentId"].as_str())
                .collect();
            for incident in answered {
                self.acknowledge_incident(&c.id, incident)?;
            }
            let candidates: Vec<&Record> = messages
                .iter()
                .filter(critical)
                .filter(|m| m.data["threadAnswered"] != true)
                .collect();

            if !candidates.is_empty() {
                let mut r = self.repo()?;
                let critical_repeat = r.settings()?.critical_repeat;
                let policy = r.policy(Some(&w.id), Some(&c.id))?;
                for message in candidates {
                    let incident_id = required(&message.data, "incidentId", 100)?;
                    let previous = r.record("incident", incident_id, Some(&c.id), None).ok();
                    let at = message.data["at"].as_i64().unwrap_or(0);
                    if let Some(previous) = &previous {
                        let ack = previous.data["acknowledgedAt"].as_i64();
                        // Done closed the alert: any newer message is a new episode. Seen or
                        // acknowledged: one within 15 minutes still belongs to it.
                        let guard = if previous.data["acknowledgedBy"] == "done" {
                            0
                        } else {
                            900
                        };
                        if ack.is_none()
                            || !ack.is_some_and(|ack| {
                                at > ack + guard
                                    && at > previous.data["sourceAt"].as_i64().unwrap_or(0)
                            })
                        {
                            continue;
                        }
                    }
                    let episode = id();
                    let incident = Record {
                        id: incident_id.into(),
                        kind: "incident".into(),
                        connection_id: Some(c.id.clone()),
                        workspace_id: None,
                        source: message.source.clone(),
                        revision: episode.clone(),
                        updated_at: now(),
                        data: json!({"title":message.data["title"],"acknowledgedAt":null,"detectedAt":now(),"sourceAt":at,"sourceRevision":message.revision,"itemId":message.id,"snoozedUntil":null}),
                    };
                    let mut occurrences = Vec::new();
                    for (index, delay) in [0, 120].into_iter().enumerate() {
                        if index == 1 && !critical_repeat {
                            continue;
                        }
                        let rule_id = message.data["criticalRule"].as_str().unwrap_or("manual");
                        let rule_revision = r
                            .record("rule", rule_id, None, Some(&w.id))
                            .ok()
                            .map(|r| r.revision);
                        occurrences.push(new_job("notification",format!("critical:{incident_id}:{episode}:{index}"),Some(w.id.clone()),Some(c.id.clone()),now()+delay,policy.clone(),json!({"itemId":message.id,"incidentId":incident_id,"ruleId":rule_id,"ruleRevision":rule_revision,"critical":true,"title":message.data["title"],"expiresAt":now()+7200})));
                    }
                    r.commit_incident(&incident, &occurrences)?;
                }
            }
            if let Ok(mut map) = self.incident_cursors.lock() {
                map.insert((c.id.clone(), w.id.clone()), (revision, fp));
            }
        }
        Ok(())
    }
}
/// Workspaces are hidden until they are redesigned (DESIGN.md section 9). While hidden, their
/// reminders, schedules and critical alerts pause; the data and operations stay intact.
pub(crate) const WORKSPACES_HIDDEN: bool = true;

/// Whether a workspace may run background work (schedules, critical alerts).
fn background_active(w: &Workspace) -> bool {
    workspace_id_active(&w.id)
}

fn workspace_id_active(id: &str) -> bool {
    !WORKSPACES_HIDDEN || id == "personal"
}

/// Queued jobs of a hidden workspace are not delivered.
fn job_paused(job: &Job) -> bool {
    job.workspace_id
        .as_deref()
        .is_some_and(|id| !workspace_id_active(id))
}

fn materialize_due_schedules(r: &mut Repository) -> Result<()> {
    let workspaces = r.workspaces()?;
    // Each workspace is explicitly queried; scheduling is independent of which view is mounted.
    for w in workspaces
        .iter()
        .filter(|w| !w.archived && background_active(w))
    {
        let schedules = r.local_records(&w.id, "schedule")?;
        for mut schedule in schedules {
            if schedule.data["enabled"].as_bool() != Some(true) {
                continue;
            }
            let due = schedule.data["nextAt"].as_i64().unwrap_or(i64::MAX);
            if due > now() {
                continue;
            }
            let kind = schedule.data["kind"].as_str().unwrap_or("reminder");
            let policy = r.policy(Some(&w.id), None)?;
            let payload = json!({"scheduleId":schedule.id,"scheduleRevision":schedule.revision,"title":schedule.data["label"],"expiresAt":due+7200});
            let job = new_job(
                kind,
                format!("{}:{due}", schedule.id),
                Some(w.id.clone()),
                None,
                due,
                policy,
                payload,
            );
            r.enqueue(&job)?;
            schedule.data["nextAt"] = schedules::next_occurrence(
                schedule.data["timeZone"].as_str().unwrap_or("UTC"),
                schedule.data["time"].as_str().unwrap_or("09:00"),
                schedule.data["weekdays"].as_bool().unwrap_or(false),
                now(),
            )?
            .into();
            r.put_record(&schedule)?;
        }
    }
    Ok(())
}

/// Notes on the automation run a notification job belongs to (`payload.runId`) what became of
/// its notification, so a suppressed or failed one is not lost silently. Best effort: the
/// notification's own outcome stands either way.
fn note_run_notification(r: &mut Repository, job: &Job, state: &str, message: &str) {
    let Some(run_id) = job.payload["runId"].as_str() else {
        return;
    };
    let Ok(mut run) = r.record("automation_run", run_id, None, job.workspace_id.as_deref()) else {
        return;
    };
    run.data["notification"] = json!({"state": state, "message": message, "at": now()});
    run.revision = id();
    run.updated_at = now();
    if let Err(e) = r.put_record(&run) {
        log::warn!(
            "automations: cannot note a notification outcome: {}",
            e.code
        );
    }
}

/// What a shown notification carries, so a click opens what it is about: its message, its
/// calendar event, the automation run it reports, the meeting whose notes are ready
/// (`meetingId`) or the page it names (`route`, e.g. Tasks or Meetings).
fn notification_extras(job: &Job) -> Vec<(&'static str, Value)> {
    vec![
        ("workspaceId", json!(job.workspace_id)),
        ("itemId", job.payload["itemId"].clone()),
        ("eventId", job.payload["eventId"].clone()),
        ("runId", job.payload["runId"].clone()),
        ("automationId", job.payload["automationId"].clone()),
        ("meetingId", job.payload["meetingId"].clone()),
        ("route", job.payload["route"].clone()),
        ("approvalId", job.payload["approvalId"].clone()),
    ]
}
/// The `workspace:notification-open` payload for the extras of a clicked notification.
fn notification_open_payload(extra: &std::collections::HashMap<String, Value>) -> Value {
    let get = |key: &str| extra.get(key).cloned().unwrap_or(Value::Null);
    json!({"workspaceId": get("workspaceId"), "itemId": get("itemId"), "eventId": get("eventId"),
        "runId": get("runId"), "automationId": get("automationId"), "meetingId": get("meetingId"),
        "route": get("route"), "approvalId": get("approvalId")})
}

/// A notification's title and body: what the job names (an automation's name and result
/// title) when previews are on, otherwise words that say nothing about the content.
fn notification_text(s: &Settings, payload: &Value) -> (String, String) {
    const GENERIC: &str =
        "A workspace item needs your attention. Open CodeMie Connect to review it.";
    if !s.notification_preview {
        return ("CodeMie Connect".into(), GENERIC.into());
    }
    let title = payload["title"].as_str().unwrap_or("Workspace reminder");
    let body = payload["body"]
        .as_str()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or(GENERIC);
    (title.into(), body.into())
}

/// Whether focus or the quiet hours hold notifications back at `now`.
fn quiet_or_focus(s: &Settings, now: i64) -> bool {
    s.focus_until.is_some_and(|t| t > now)
        || schedules::quiet(&s.time_zone, &s.quiet_start, &s.quiet_end, now)
}
fn new_job(
    kind: &str,
    key: String,
    wid: Option<String>,
    cid: Option<String>,
    due: i64,
    policy: Value,
    payload: Value,
) -> Job {
    Job {
        id: id(),
        workspace_id: wid,
        connection_id: cid,
        kind: kind.into(),
        key,
        state: "queued".into(),
        due_at: due,
        lease_until: None,
        attempts: 0,
        policy,
        payload,
        result: None,
        error_class: None,
        error_code: None,
    }
}
fn sha256_prefix(v: &str) -> [u8; 4] {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(v.as_bytes());
    [hash[0], hash[1], hash[2], hash[3]]
}
/// Today's built-in cards (`WIDGETS` in `ui/workspace/view-today.js`).
pub const WIDGET_IDS: &[&str] = &[
    "brief",
    "focus",
    "calendar",
    "inbox",
    "commitments",
    "automations",
    // "From plugins": plugin items and deliveries (DESIGN 7.2).
    "plugins",
    // "From your meetings": meetings that need the person, transcripts waiting for notes.
    "meetings",
    "notes",
    "timer",
];
/// The most cards a Today layout holds.
pub(in crate::workspace) const MAX_WIDGETS: usize = 16;
/// Remembered card widths, kept also for cards that are hidden.
const MAX_WIDGET_WIDTHS: usize = 64;

/// A built-in card id or a plugin card `plugin:<plugin id>:<widget id>` (DESIGN 7).
pub(super) fn valid_widget_id(v: &str) -> bool {
    if WIDGET_IDS.contains(&v) {
        return true;
    }
    let Some(rest) = v.strip_prefix("plugin:") else {
        return false;
    };
    let Some((plugin, widget)) = rest.split_once(':') else {
        return false;
    };
    // Plugin ids follow the manifest rule `^[a-z][a-z0-9-]{1,40}$`.
    let plugin_ok = (2..=41).contains(&plugin.len())
        && plugin.starts_with(|c: char| c.is_ascii_lowercase())
        && plugin
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    let widget_ok = (1..=64).contains(&widget.len())
        && widget.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && widget
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'));
    plugin_ok && widget_ok
}
fn valid_color(v: &str) -> Result<String> {
    if v.len() == 7 && v.starts_with('#') && v[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(v.into())
    } else {
        Err(WorkspaceError::new(
            "validation",
            "Choose a valid workspace color.",
        ))
    }
}
/// The background sync intervals Settings › Microsoft 365 offers, in minutes.
const SYNC_EVERY_MIN: [i64; 5] = [1, 2, 5, 15, 30];
/// Seconds between background syncs: 25s while Autopilot is armed or has active auto/draft rules,
/// otherwise the setting while the window is open and at least 300s while hidden.
pub fn sync_interval_with_autopilot(
    settings: Option<Settings>,
    visible: bool,
    autopilot_active: bool,
) -> i64 {
    if autopilot_active {
        return 25;
    }
    let every = settings.map_or(1, |s| s.sync_every_min).clamp(1, 30) * 60;
    if visible {
        every
    } else {
        every.max(300)
    }
}
#[cfg(test)]
fn sync_interval(settings: Option<Settings>, visible: bool) -> i64 {
    sync_interval_with_autopilot(settings, visible, false)
}
/// Whether Autopilot fast polling should stay active: `twin_settings` is armed or an enabled
/// `comm_rule` is in `"auto"` or `"draft"` mode on an active workspace.
pub(crate) fn autopilot_active(r: &Repository) -> bool {
    let Ok(workspaces) = r.workspaces() else {
        return false;
    };
    if r.local_records("", twin::KIND_TWIN_SETTINGS)
        .ok()
        .into_iter()
        .flatten()
        .any(|rec| rec.data["armed"] == true)
    {
        return true;
    }
    for w in workspaces
        .into_iter()
        .filter(|w| !w.archived && background_active(w))
    {
        if r.local_records(&w.id, twin::KIND_TWIN_SETTINGS)
            .ok()
            .into_iter()
            .flatten()
            .any(|rec| rec.data["armed"] == true)
        {
            return true;
        }
        if r.local_records(&w.id, twin::KIND_COMM_RULE)
            .ok()
            .into_iter()
            .flatten()
            .any(|rule| {
                rule.data["enabled"] != false
                    && matches!(rule.data["mode"].as_str(), Some("auto" | "draft"))
            })
        {
            return true;
        }
    }
    false
}
/// Read capabilities requested when sign-in names none: everything a workspace shows.
const DEFAULT_CAPABILITIES: &[&str] = &["calendar", "mail", "chats"];
fn connect_capabilities(data: &Value) -> Result<Vec<String>> {
    let caps: Vec<String> = match data.get("capabilities") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(values)) => values
            .iter()
            .map(|v| {
                v.as_str().map(String::from).ok_or_else(|| {
                    WorkspaceError::new("validation", "Choose Microsoft capabilities.")
                })
            })
            .collect::<Result<_>>()?,
        Some(_) => {
            return Err(WorkspaceError::new(
                "validation",
                "Choose Microsoft capabilities.",
            ))
        }
    };
    let caps = if caps.is_empty() {
        DEFAULT_CAPABILITIES.iter().map(|s| s.to_string()).collect()
    } else {
        caps
    };
    if caps.iter().any(|s| graph::scope_for(s).is_none()) {
        return Err(WorkspaceError::new(
            "validation",
            "Unknown Microsoft capability.",
        ));
    }
    Ok(caps)
}
fn validate_sources(r: &Repository, c: &Connection, sources: &Value) -> Result<()> {
    if let Some(all) = sources.get("all") {
        // Automatic form: `{"all":true}` and nothing else. `"all":false` falls through to legacy.
        if *all == true {
            if sources.as_object().is_some_and(|o| o.len() != 1) {
                return Err(WorkspaceError::new("validation", "Select valid sources."));
            }
            if c.status != "connected" {
                return Err(WorkspaceError::new(
                    "needs_login",
                    "Connect Microsoft 365 in Settings.",
                ));
            }
            return Ok(());
        }
        if *all != false {
            return Err(WorkspaceError::new("validation", "Select valid sources."));
        }
    }
    for (key, cap) in [("calendars", "calendar"), ("chats", "chats")] {
        let ids = sources[key]
            .as_array()
            .ok_or_else(|| WorkspaceError::new("validation", "Select valid sources."))?;
        if ids.len() > if key == "chats" { 50 } else { 30 } {
            return Err(WorkspaceError::new(
                "validation",
                "Too many selected sources.",
            ));
        }
        if !ids.is_empty() && !graph::permitted(c, cap) {
            return Err(WorkspaceError::new(
                "permission_required",
                "Enable and authorize this Microsoft capability first.",
            ));
        }
        let catalog = r.record("catalog", key, Some(&c.id), None).ok();
        for id in ids {
            let id = id
                .as_str()
                .ok_or_else(|| WorkspaceError::new("validation", "Invalid source ID."))?;
            if !catalog
                .as_ref()
                .and_then(|r| r.data["values"].as_array())
                .is_some_and(|values| values.iter().any(|v| v["id"].as_str() == Some(id)))
            {
                return Err(WorkspaceError::new(
                    "validation",
                    "Refresh Microsoft source lists before selecting this source.",
                ));
            }
        }
    }
    if sources["mail"].as_bool().unwrap_or(false) && !graph::permitted(c, "mail") {
        return Err(WorkspaceError::new(
            "permission_required",
            "Authorize Mail.Read before selecting Outlook.",
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn workspace_request(
    state: tauri::State<'_, WorkspaceState>,
    call: tauri::ipc::Request<'_>,
    request: Request,
) -> Result<Value> {
    crate::plugins::caller::require_main_frame(&call)?;
    if let Some(core) = &state.core {
        let op = format!("{:?}", request.op);
        let started = std::time::Instant::now();
        let answer = core.request(request).await;
        // What the window waited a second or more for says so in the session log.
        let took = started.elapsed();
        if took >= Duration::from_secs(1) {
            log::info!("Workspace {op} took {:.1} s", took.as_secs_f64());
        }
        answer
    } else {
        Err(WorkspaceError::new(
            "storage_unavailable",
            state.error.clone().unwrap_or_else(|| {
                "Workspace storage is unavailable; existing tools are still accessible.".into()
            }),
        ))
    }
}
/// What holds Connect open, each flag with one writer.
#[derive(Debug, Default, Clone, Copy)]
pub struct Holds {
    /// `Core.installer_busy`: the window runs setup or a CodeMie install
    /// (`workspace_installer_busy`).
    pub window: bool,
    /// The renames that switch Connect's CLI copy to a new version run
    /// (`runtime::cli_switching`); hold Connect open off macOS only (`switch_holds`).
    pub switching: bool,
    /// Connect's own update runs (`app_updater::update_held`) …
    pub update: bool,
    /// … and has put the new app in place (`Core.quitting_for_update`).
    pub quitting: bool,
}

/// Whether Connect may quit or close its window now: no window operation, no update unless it
/// has put the new app in place, which only finishes once Connect quits, and off macOS no CLI
/// switch half-way. The update's own quit never ends the others. A CLI install the schedule
/// runs (npm) holds nothing: a quit leaves its stage, which the next launch removes.
pub fn exit_allowed(h: Holds) -> bool {
    !h.window && !switch_holds(h.switching) && (!h.update || h.quitting)
}

/// Whether a CLI switch's renames hold Connect open and refuse a restart: off macOS, where the
/// switch is two renames and a quit between them leaves no CLI until the next launch puts the
/// old one back. macOS replaces one link at once.
pub fn switch_holds(switching: bool) -> bool {
    !cfg!(target_os = "macos") && switching
}

#[tauri::command]
pub fn workspace_installer_busy(state: tauri::State<'_, WorkspaceState>, busy: bool) {
    if let Some(c) = &state.core {
        c.installer_busy.store(busy, Ordering::Relaxed);
        if !busy {
            c.emit("workspace:installer-settled");
        }
    }
}

/// "10:02" of `at` (Unix seconds) in local time.
fn hh_mm(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .unwrap_or_default()
        .with_timezone(&chrono::Local)
        .format("%H:%M")
        .to_string()
}

pub fn setup_tray(app: &tauri::App) -> std::result::Result<(), Box<dyn std::error::Error>> {
    use crate::recording::tray::TrayState;
    use tauri::tray::TrayIconBuilder;
    // No counts yet and no recorder rows until meeting recording turns on (`recording::tray`);
    // `follow_recording_in_tray` redraws it within a second.
    let off = TrayState {
        on: false,
        recorder: Default::default(),
        in_call: false,
        title: String::new(),
        since: String::new(),
        upcoming: Vec::new(),
    };
    let counts = menu_bar::CountRows {
        settings: Default::default(),
        split: None,
        tasks: menu_bar::Count::Unknown,
    };
    let menu = tray_menu_of(app.handle(), &menu_bar::tray_menu(&counts, &off))?;
    let tray = TrayIconBuilder::with_id(menu_bar::TRAY_ID)
        .tooltip("CodeMie Connect")
        .menu(&menu)
        .on_menu_event(|app, event| tray_menu_event(app, event.id.as_ref()));
    // The menu bar wants a monochrome template that AppKit tints for the light or dark
    // bar, like the system icons; the colour app icon stays for other platforms' trays.
    #[cfg(target_os = "macos")]
    let tray = tray
        .icon(tauri::include_image!("icons/tray-template.png"))
        .icon_as_template(true);
    #[cfg(not(target_os = "macos"))]
    let tray = match app.default_window_icon() {
        Some(icon) => tray.icon(icon.clone()),
        None => tray,
    };
    // Windows opens an app with a click on its tray icon and its menu with a right click.
    #[cfg(windows)]
    let tray = tray
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|tray, event| {
            use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    tray.build(app)?;
    follow_recording_in_tray(app.handle().clone());
    Ok(())
}

/// The tray's menu from `menu_bar::tray_menu`'s rows (`-` a separator).
fn tray_menu_of(
    app: &tauri::AppHandle,
    items: &[crate::recording::tray::Item],
) -> tauri::Result<tauri::menu::Menu<tauri::Wry>> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    let menu = Menu::new(app)?;
    for (id, label, enabled) in items {
        if id == "-" {
            menu.append(&PredefinedMenuItem::separator(app)?)?;
        } else {
            menu.append(&MenuItem::with_id(app, id, label, *enabled, None::<&str>)?)?;
        }
    }
    Ok(menu)
}

pub(crate) fn show_main(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        // On Windows neither of the others brings a minimized window back.
        #[cfg(windows)]
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// A tray item was chosen, on the main thread. Show stays there; everything else runs on its
/// own thread: a recorder action waits for the recorder's turn and Quit for the recording to
/// close, while the recorder's work may wait for the main thread (`recording` module's
/// threading rule).
fn tray_menu_event(app: &tauri::AppHandle, id: &str) {
    if id == "show" {
        show_main(app);
        return;
    }
    // A count row: the window opens its Inbox lane or Tasks filter. The split comes from the
    // `menu_bar` mutex alone.
    if id.starts_with("inbox:") || id.starts_with("tasks:") {
        let split = app
            .try_state::<WorkspaceState>()
            .and_then(|s| s.core.clone())
            .and_then(|core| core.menu_bar.lock().ok().and_then(|s| s.split()));
        if let Some(payload) = menu_bar::tray_open_payload(id, split) {
            show_main(app);
            let _ = app.emit("workspace:notification-open", payload);
        }
        return;
    }
    let (app, item) = (app.clone(), id.to_string());
    let spawned = std::thread::Builder::new()
        .name("tray-action".into())
        .spawn(move || tray_act(&app, &item));
    if let Err(e) = spawned {
        log::warn!("tray: {id} didn't run: {e}");
    }
}

/// What a tray item does, off the main thread ([`tray_menu_event`]).
fn tray_act(app: &tauri::AppHandle, id: &str) {
    let core = app
        .try_state::<WorkspaceState>()
        .and_then(|s| s.core.clone());
    match id {
        "quit" => {
            if let Some(core) = &core {
                if !core.may_exit() {
                    show_main(app);
                    core.emit("workspace:quit-request");
                    return;
                }
                // Quit (saves the recording): the part closes and its files are finished first.
                if let Some(recorder) = core.recorder() {
                    recorder.quit();
                }
                core.stop_background();
            }
            app.exit(0);
        }
        _ => {
            let Some(core) = core else { return };
            let Some(recorder) = core.recorder() else {
                return;
            };
            let Some(data) = tray_action(id) else { return };
            // Stop and Cancel go through with the feature off: a part still recording closes.
            if !core.feature_active("recording") && !crate::recording::setup::stops(&data) {
                return;
            }
            if tray_refuses(&data, recorder.recovery_done()) {
                let e = crate::recording::recovery_busy();
                log::warn!("recording: the tray's {id} failed: {}", e.message);
                return;
            }
            match crate::recording::setup::act(&core, &recorder, &data) {
                // Connect can't tell what is being recorded: the window asks.
                Ok(out) if !out["choose"].is_null() => {
                    show_main(app);
                    core.emit_with("recording:choose", out["choose"].clone());
                }
                Ok(_) => {}
                Err(e) => log::warn!("recording: the tray's {id} failed: {}", e.message),
            }
            core.emit("workspace:changed");
        }
    }
}

/// The tray's recording item `id` as the action `setup::act` takes.
fn tray_action(id: &str) -> Option<Value> {
    Some(match id {
        "rec:stop" => json!({"action": "stop"}),
        "rec:cancel" => json!({"action": "cancel"}),
        "rec:record" => json!({"action": "record"}),
        "rec:record_any" => json!({"action": "record_any"}),
        _ => json!({"action": "join_record", "meetingId": id.strip_prefix("rec:join:")?}),
    })
}

/// Whether the tray refuses `action` now: refused at once, not waited for, while the start's
/// recovery runs. Only what starts a recording waits for it; Stop and Cancel
/// never needed it.
fn tray_refuses(action: &Value, recovery_done: bool) -> bool {
    !recovery_done
        && matches!(
            action["action"].as_str(),
            Some("record" | "record_any" | "join_record")
        )
}

/// Keeps the tray's menu, icon and tooltip in step with the recorder and the counts, once a
/// second, changing them only when what they show changes. The one writer of the tray menu.
fn follow_recording_in_tray(app: tauri::AppHandle) {
    use crate::recording::tray::{tray_icon, tray_tooltip};
    let spawned = std::thread::Builder::new()
        .name("tray-recording".into())
        .spawn(move || {
            let mut shown = None;
            let mut upcoming = (0, Vec::new());
            loop {
                std::thread::sleep(Duration::from_secs(1));
                let Some(core) = app
                    .try_state::<WorkspaceState>()
                    .and_then(|s| s.core.clone())
                else {
                    continue;
                };
                if core.stop.load(Ordering::Relaxed) {
                    return;
                }
                let at = now();
                // The calendar is read every 30 s at most.
                if at - upcoming.0 >= 30 {
                    upcoming = (at, core.teams_coming_up(at, 2));
                }
                let state = core.tray_state(upcoming.1.clone());
                // Read with the repository released, then the `menu_bar` mutex alone.
                let counts = match core.count_rows() {
                    Ok(c) => c,
                    Err(e) => {
                        log::warn!("tray: the counts weren't read: {}", e.message);
                        continue;
                    }
                };
                let next = (state, counts);
                if shown.as_ref() == Some(&next) {
                    continue;
                }
                let (state, counts) = &next;
                let (items, icon, tip) = (
                    menu_bar::tray_menu(counts, state),
                    tray_icon(state),
                    tray_tooltip(state),
                );
                shown = Some(next);
                // The tooltip is the menu bar's: the recorder's state, then its count.
                if let Ok(mut t) = core.recorder.tray_tip.lock() {
                    *t = tip;
                }
                if let Err(e) = core.render_menu_bar() {
                    log::warn!("recording: the tray's tooltip wasn't set: {}", e.message);
                }
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || {
                    let Some(tray) = handle.tray_by_id(menu_bar::TRAY_ID) else {
                        return;
                    };
                    if let Ok(menu) = tray_menu_of(&handle, &items) {
                        let _ = tray.set_menu(Some(menu));
                    }
                    set_tray_icon(&handle, &tray, icon);
                });
            }
        });
    if let Err(e) = spawned {
        log::warn!("recording: the tray doesn't follow the recorder: {e}");
    }
}

/// Plain, or with a green (armed) or red (recording) dot.
fn set_tray_icon(
    app: &tauri::AppHandle,
    tray: &tauri::tray::TrayIcon,
    icon: crate::recording::tray::TrayIcon,
) {
    use crate::recording::tray::{dotted, TrayIcon};
    #[cfg(target_os = "macos")]
    let (base, template) = (tauri::include_image!("icons/tray-template.png"), true);
    #[cfg(not(target_os = "macos"))]
    let (base, template) = match app.default_window_icon() {
        Some(i) => (i.clone(), false),
        None => return,
    };
    let _ = app;
    let rgb = match icon {
        TrayIcon::Plain => {
            let _ = tray.set_icon(Some(base));
            let _ = tray.set_icon_as_template(template);
            return;
        }
        TrayIcon::Armed => [0x34, 0xc7, 0x59],
        TrayIcon::Recording => [0xff, 0x3b, 0x30],
    };
    let (w, h) = (base.width(), base.height());
    let px = dotted(base.rgba(), w, h, rgb, template);
    let _ = tray.set_icon(Some(tauri::image::Image::new_owned(px, w, h)));
    let _ = tray.set_icon_as_template(false);
}

#[cfg(any(test, feature = "test-support"))]
use std::path::Path;

/// The incidents Done closes: the distinct `incidentId` of each message of `items` (projected)
/// in the Critical lane that `writes` archive, siblings included. None for a restore.
fn archive_incidents(items: &[Record], writes: &[Record]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in writes.iter().filter(|w| w.data["lifecycle"] == "archived") {
        let incident = items
            .iter()
            .find(|m| m.kind == "message" && m.id == w.id && m.data["lane"] == "critical")
            .and_then(|m| m.data["incidentId"].as_str());
        if let Some(iid) = incident {
            if !out.iter().any(|o| o == iid) {
                out.push(iid.to_string());
            }
        }
    }
    out
}

/// The `decision` writes that give the other messages of `source`'s thread
/// ([`inbox::thread_key`]) in `items` (projected) the lifecycle `lifecycle` (`archived` or
/// `open`), each keeping the rest of its decision: Done, and its undo, apply to a whole
/// conversation. Left out: messages already written (`done`, which gains the ones returned),
/// not selected and already there.
fn thread_lifecycle(
    items: &[Record],
    source: &Record,
    c: &Connection,
    w: &Workspace,
    lifecycle: &Value,
    done: &mut std::collections::HashSet<String>,
) -> Vec<Record> {
    let thread = inbox::thread_key(source);
    let archive = lifecycle == "archived";
    let siblings: Vec<&Record> = items
        .iter()
        .filter(|m| {
            m.kind == "message"
                && !done.contains(&m.id)
                && inbox::thread_key(m) == thread
                && inbox_source_check(m, c, w).is_ok()
                && (m.data["lifecycle"] == "archived") != archive
        })
        .collect();
    siblings
        .into_iter()
        .map(|m| {
            done.insert(m.id.clone());
            let mut data = items
                .iter()
                .find(|d| d.kind == "decision" && d.id == m.id)
                .map(|d| d.data.clone())
                .unwrap_or_else(|| json!({"lane":null,"lifecycle":"open","snoozedUntil":null,"sourceRevision":m.revision}));
            data["lifecycle"] = lifecycle.clone();
            Record {
                id: m.id.clone(),
                kind: "decision".into(),
                connection_id: Some(c.id.clone()),
                workspace_id: Some(w.id.clone()),
                source: m.source.clone(),
                revision: id(),
                updated_at: now(),
                data,
            }
        })
        .collect()
}

/// Whether an Inbox message's source is permitted for the account and selected in the
/// workspace; `permission_required` when not.
fn inbox_source_check(source: &Record, c: &Connection, w: &Workspace) -> Result<()> {
    if !repository::source_permitted(source, c) || !repository::record_selected(source, w) {
        return Err(WorkspaceError::new(
            "permission_required",
            "This source is not selected.",
        ));
    }
    Ok(())
}

/// The default layout: data and private files in one folder.
#[cfg(any(test, feature = "test-support"))]
fn test_paths(dir: &Path) -> CorePaths {
    CorePaths {
        data: dir.into(),
        private: dir.into(),
    }
}

/// A `Core` with no window, a scripted runner and a fixed profile list, for tests
/// (`crate::testing::core` for the tests outside the crate).
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn test_core(
    dir: &Path,
    runner: Arc<dyn ClaudeRunner>,
    profiles: Vec<crate::ai::profiles::AiProfile>,
) -> Arc<Core> {
    test_core_with_graph(
        dir,
        runner,
        profiles,
        Arc::new(ai_jobs::FakeGraph::default()),
    )
}

/// [`test_core`] whose Microsoft reads for AI runs are answered by `graph`.
#[cfg(any(test, feature = "test-support"))]
fn test_core_with_graph(
    dir: &Path,
    runner: Arc<dyn ClaudeRunner>,
    profiles: Vec<crate::ai::profiles::AiProfile>,
    graph: Arc<dyn ai_jobs::GraphReads>,
) -> Arc<Core> {
    let core = Core::open_with(
        None,
        &test_paths(dir),
        runner,
        ProfileCache::fixed(profiles),
        graph,
        Arc::new(analytics::cli::FakeAnalyticsCli::default()),
    )
    .unwrap();
    // Off for everyone until they turn it on; the tests are about workflows that are on.
    let mut r = core.repo().unwrap();
    let mut s = r.settings().unwrap();
    if !s.workflows {
        s.workflows = true;
        r.settings_update(&s).unwrap();
    }
    drop(r);
    core
}

#[cfg(any(test, feature = "test-support"))]
impl Core {
    /// Outward Microsoft Graph POSTs recorded during tests.
    pub fn sent_graph_posts(&self) -> Vec<ai_jobs::SentGraphPost> {
        self.graph_reads.sent_posts()
    }
}

/// Opens a `Core` on `paths` with no window and a scripted runner, for tests outside this module.
#[cfg(test)]
pub(crate) fn open_for_tests(paths: &CorePaths) -> Result<Arc<Core>> {
    paths::tests::open_test(paths)
}

#[cfg(test)]
pub(crate) fn test_core_slow(
    dir: &Path,
    runner: Arc<dyn ClaudeRunner>,
    profiles: Vec<crate::ai::profiles::AiProfile>,
    delay: std::time::Duration,
) -> Arc<Core> {
    Core::open_with(
        None,
        &test_paths(dir),
        runner,
        ProfileCache::fixed_slow(profiles, delay),
        Arc::new(ai_jobs::FakeGraph::default()),
        Arc::new(analytics::cli::FakeAnalyticsCli::default()),
    )
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::paths::tests::{custom_root, open_test, synthetic_credential};
    use super::*;
    use crate::testing::records;
    use crate::workspace::ai::tests::{mutation, ready};

    #[test]
    fn the_tray_waits_for_recovery_only_to_start_a_recording() {
        let action = |id| tray_action(id).unwrap();
        assert_eq!(
            action("rec:join:m1"),
            json!({"action": "join_record", "meetingId": "m1"})
        );
        assert_eq!(tray_action("show"), None);
        assert_eq!(action("rec:record_any"), json!({"action": "record_any"}));
        for (id, starts) in [
            ("rec:record_any", true),
            ("rec:record", true),
            ("rec:join:m1", true),
            ("rec:stop", false),
            ("rec:cancel", false),
        ] {
            assert_eq!(
                tray_refuses(&action(id), false),
                starts,
                "{id} during recovery"
            );
            assert!(!tray_refuses(&action(id), true), "{id} after recovery");
        }
    }

    #[test]
    fn background_sync_follows_the_setting_and_slows_when_hidden() {
        let every = |min: i64| Settings {
            sync_every_min: min,
            ..Default::default()
        };
        assert_eq!(Settings::default().sync_every_min, 1);
        assert_eq!(sync_interval(None, true), 60);
        assert_eq!(sync_interval(Some(every(1)), true), 60);
        assert_eq!(sync_interval(Some(every(1)), false), 300);
        assert_eq!(sync_interval(Some(every(15)), true), 900);
        assert_eq!(sync_interval(Some(every(15)), false), 900);
        // Settings written before the field existed read as every minute.
        let old: Settings = serde_json::from_str(r#"{"syncDays":7}"#).unwrap();
        assert_eq!(sync_interval(Some(old), true), 60);
    }

    #[test]
    fn watched_autopilot_keeps_fast_25s_poll_when_window_hidden() {
        let every = |min: i64| Settings {
            sync_every_min: min,
            ..Default::default()
        };
        assert_eq!(
            sync_interval_with_autopilot(Some(every(1)), false, true),
            25
        );
        assert_eq!(
            sync_interval_with_autopilot(Some(every(1)), false, false),
            300
        );
        assert_eq!(
            sync_interval_with_autopilot(Some(every(1)), true, false),
            60
        );

        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("db")).unwrap();
        assert!(!autopilot_active(&r));

        r.put_record(&Record {
            id: "settings".into(),
            kind: twin::KIND_TWIN_SETTINGS.into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: "1".into(),
            updated_at: 1,
            data: json!({"armed": true}),
        })
        .unwrap();
        assert!(autopilot_active(&r));

        r.put_record(&Record {
            id: "settings".into(),
            kind: twin::KIND_TWIN_SETTINGS.into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: "2".into(),
            updated_at: 2,
            data: json!({"armed": false}),
        })
        .unwrap();
        assert!(!autopilot_active(&r));

        r.put_record(&Record {
            id: "rule-1".into(),
            kind: twin::KIND_COMM_RULE.into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: "1".into(),
            updated_at: 3,
            data: json!({"enabled": true, "mode": "draft"}),
        })
        .unwrap();
        assert!(autopilot_active(&r));
    }

    #[tokio::test]
    async fn settings_update_takes_a_supported_sync_interval_only() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        );
        let set = |min: i64| {
            mutation(
                &core,
                Operation::SettingsUpdate,
                json!({ "syncEveryMin": min }),
            )
        };
        core.request(set(5)).await.unwrap();
        assert_eq!(core.repo().unwrap().settings().unwrap().sync_every_min, 5);
        assert_eq!(core.request(set(3)).await.unwrap_err().code, "validation");
        assert_eq!(core.repo().unwrap().settings().unwrap().sync_every_min, 5);
    }

    #[tokio::test]
    async fn settings_update_validates_working_hours() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        );
        let set = |v: Value| {
            mutation(
                &core,
                Operation::SettingsUpdate,
                json!({ "workingHours": v }),
            )
        };
        let e = core
            .request(set(json!({"days": [], "start": "09:00", "end": "18:00"})))
            .await
            .unwrap_err();
        assert_eq!(e.code, "validation");
        assert_eq!(e.field.as_deref(), Some("workingHours.days"));
        assert_eq!(
            core.repo().unwrap().settings().unwrap().working_hours,
            working_hours::WorkingHours::default()
        );
        core.request(set(
            json!({"days": [1, 2], "start": "08:30", "end": "17:00"}),
        ))
        .await
        .unwrap();
        let saved = core.repo().unwrap().settings().unwrap().working_hours;
        assert_eq!(saved.days, vec![1, 2]);
        assert_eq!(saved.start, "08:30");
    }

    #[tokio::test]
    async fn settings_update_keeps_a_sanitized_outlook_signature() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        );
        let set = |v: Value| {
            mutation(
                &core,
                Operation::SettingsUpdate,
                json!({ "mailSignature": v }),
            )
        };
        let signature = || core.repo().unwrap().settings().unwrap().mail_signature;
        core.request(set(json!(
            "<p>&nbsp;</p><div onclick=\"x()\">Alex</div><script>x</script>"
        )))
        .await
        .unwrap();
        assert_eq!(signature(), "<div>Alex</div>");
        let e = core
            .request(set(json!("a".repeat(20_001))))
            .await
            .unwrap_err();
        assert_eq!(e.code, "validation");
        assert_eq!(
            signature(),
            "<div>Alex</div>",
            "a refused signature changes nothing"
        );
        core.request(set(json!(""))).await.unwrap();
        assert_eq!(signature(), "");
    }

    #[tokio::test]
    async fn credentials_stay_in_private_root_with_custom_data_root() {
        let dir = tempfile::tempdir().unwrap();
        let default = dir.path().join("workspace");
        let data = custom_root(&default, &dir.path().join("Drive"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&data, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let state = startup(&default, open_test);
        let core = state.core.expect("a ready custom folder opens");
        assert!(state.resolved.custom);
        assert_eq!(core.paths.data, data);
        assert_eq!(core.paths.private, default);
        // The database, its lock and AI staging move; sign-in data, owner.lock and window.json stay.
        assert!(data.join("workspace.sqlite").is_file());
        assert!(data.join("connect.lock").is_file());
        assert!(!default.join("workspace.sqlite").exists());
        assert!(default.join("owner.lock").is_file());
        assert!(!data.join("owner.lock").exists());
        assert_eq!(core.paths.staging(), data.join("ai-staging"));
        assert_eq!(
            geometry::path(&core.paths.private),
            default.join("window.json")
        );
        assert_eq!(
            core.paths.plugin_secrets(),
            default.join("credentials").join("plugins")
        );
        #[cfg(unix)]
        assert_eq!(
            super::paths::tests::mode(&data),
            0o755,
            "a custom root is never chmodded"
        );
        // Sign-in goes to the private folder, and disconnecting removes it from there.
        let cid = id();
        credentials::save(&core.paths.private, &cid, &synthetic_credential()).unwrap();
        let cache = credentials::stored_path(&default, &cid);
        assert!(cache.is_file());
        assert!(!data.join("credentials").exists());
        {
            let mut r = core.repo().unwrap();
            r.save_connection(&connected(&cid)).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(cid.clone());
            r.settings_update(&s).unwrap();
        }
        let req = mutation(&core, Operation::GraphDisconnect, json!({}));
        core.request(req).await.unwrap();
        assert!(
            !cache.exists(),
            "disconnect removes the private session cache"
        );
    }

    #[tokio::test]
    async fn runtime_io_failure_reports_storage_unavailable() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        );
        core.repo().unwrap().fail_writes();
        let req = mutation(
            &core,
            Operation::LocalSave,
            json!({"kind":"commitment","text":"Send the report"}),
        );
        let err = core.request(req).await.unwrap_err();
        assert_eq!(err.code, "storage_unavailable");
        // No panic and no poisoned lock: the snapshot behind the recovery page still reads.
        let snapshot = core
            .request(Request {
                op: Operation::Snapshot,
                workspace_id: None,
                expected_revision: None,
                operation_id: None,
                data: json!({}),
            })
            .await;
        assert!(snapshot.is_ok());
    }

    #[tokio::test]
    async fn revision_answers_what_the_next_write_is_fenced_on_and_moves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let core = quiet_core(dir.path());
        let read = |op| Request {
            op,
            workspace_id: None,
            expected_revision: None,
            operation_id: None,
            data: json!({}),
        };
        let before = core.request(read(Operation::Revision)).await.unwrap();
        let snapshot = core.request(read(Operation::Snapshot)).await.unwrap();
        assert_eq!(before["revision"], snapshot["snapshot"]["revision"]);
        assert_eq!(
            core.request(read(Operation::Revision)).await.unwrap(),
            before
        );
        // A write sent on it lands, and moves it.
        let mut req = mutation(
            &core,
            Operation::LocalSave,
            json!({"kind": "commitment", "text": "Send the report"}),
        );
        req.expected_revision = before["revision"].as_i64();
        core.request(req).await.unwrap();
        let after = core.request(read(Operation::Revision)).await.unwrap();
        assert!(after["revision"].as_i64() > before["revision"].as_i64());
    }

    #[tokio::test]
    async fn layout_accepts_the_meetings_card() {
        let dir = tempfile::tempdir().unwrap();
        let core = quiet_core(dir.path());
        core.request(mutation(
            &core,
            Operation::LayoutSave,
            json!({"layout": ["brief", "meetings"], "widgetWidths": {"meetings": 6}}),
        ))
        .await
        .unwrap();
        let w = core.repo().unwrap().workspace("personal").unwrap();
        assert_eq!(w.layout, vec!["brief".to_string(), "meetings".to_string()]);
        assert_eq!(w.widget_widths["meetings"], 6);
    }

    #[tokio::test]
    async fn layout_accepts_automations_and_plugin_widgets_rejects_unknown() {
        let dir = tempfile::tempdir().unwrap();
        let core = quiet_core(dir.path());
        let save = |data: Value| {
            let core = core.clone();
            async move {
                core.request(mutation(&core, Operation::LayoutSave, data))
                    .await
            }
        };
        // Every built-in card, Automation results and a plugin card (Task 24), with widths.
        save(json!({
            "layout": ["brief", "focus", "calendar", "inbox", "commitments", "automations", "plugin:github:repos"],
            "widgetWidths": {"automations": 6, "plugin:github:repos": 4, "brief": 8},
        }))
        .await
        .unwrap();
        let w = core.repo().unwrap().workspace("personal").unwrap();
        assert_eq!(w.layout.len(), 7);
        assert_eq!(w.layout[5], "automations");
        assert_eq!(w.layout[6], "plugin:github:repos");
        assert_eq!(w.widget_widths["plugin:github:repos"], 4);
        // Sixteen cards are the most a layout holds; repeats collapse.
        let sixteen: Vec<String> = (0..16).map(|n| format!("plugin:plugin-{n}:w")).collect();
        save(json!({"layout": sixteen})).await.unwrap();
        save(json!({"layout": ["automations", "automations"]}))
            .await
            .unwrap();
        assert_eq!(
            core.repo().unwrap().workspace("personal").unwrap().layout,
            vec!["automations".to_string()]
        );

        let seventeen: Vec<String> = (0..17).map(|n| format!("plugin:plugin-{n}:w")).collect();
        for bad in [
            json!(["weather"]),
            json!(["Automations"]),
            json!(["plugin:github"]),
            json!(["plugin::repos"]),
            json!(["plugin:github:"]),
            json!(["plugin:GitHub:repos"]),
            json!(["plugin:1github:repos"]),
            json!(["plugin:github:repos:extra"]),
            json!(["plugin:github:re pos"]),
            json!([42]),
            json!(seventeen),
        ] {
            let err = save(json!({"layout": bad.clone()})).await.unwrap_err();
            assert_eq!(err.message, "Invalid Today layout.", "{bad}");
        }
        for bad in [
            json!({"weather": 6}),
            json!({"automations": 5}),
            json!({"plugin:github": 6}),
            json!({"plugin:github:repos": "wide"}),
        ] {
            let err = save(json!({"widgetWidths": bad.clone()}))
                .await
                .unwrap_err();
            assert_eq!(err.message, "Choose a supported widget width.", "{bad}");
        }
        save(json!({"widgetWidths": {"plugin:github:ci": 12, "automations": 8}}))
            .await
            .unwrap();
    }

    #[tokio::test]
    #[cfg_attr(
        windows,
        ignore = "Windows can't delete a folder whose database Connect holds open, so a drive that goes away can't be acted out"
    )]
    async fn an_ai_run_never_recreates_a_vanished_data_folder() {
        let dir = tempfile::tempdir().unwrap();
        let default = dir.path().join("workspace");
        let drive = dir.path().join("Drive");
        let data = custom_root(&default, &drive);
        let core = startup(&default, open_test).core.unwrap();
        // The drive goes away while Connect runs.
        std::fs::remove_dir_all(&drive).unwrap();
        let err = core
            .request(Request {
                op: Operation::AiTest,
                workspace_id: Some("personal".into()),
                expected_revision: None,
                operation_id: None,
                data: json!({"profileId":"claude"}),
            })
            .await
            .unwrap_err();
        assert_eq!(err.code, "storage_unavailable");
        assert!(
            !data.exists() && !drive.exists(),
            "the data folder came back"
        );
    }

    #[test]
    fn release_for_restart_frees_both_locks() {
        let dir = tempfile::tempdir().unwrap();
        let default = dir.path().join("workspace");
        let data = custom_root(&default, &dir.path().join("Drive"));
        let core = startup(&default, open_test).core.unwrap();
        core.release_for_restart();
        assert!(core.stop.load(Ordering::Relaxed));
        for (lock, kind) in [
            (default.join("owner.lock"), Lock::Owner),
            (data.join("connect.lock"), Lock::DataFolder),
        ] {
            assert!(
                acquire_lock(&lock, kind, std::time::Duration::ZERO).is_ok(),
                "{lock:?}"
            );
        }
        // The database is closed: nothing reads the file any more.
        assert!(core.repo().unwrap().snapshot().is_err());
    }

    fn quiet_core(dir: &Path) -> Arc<Core> {
        test_core(
            dir,
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        )
    }
    fn local_note(id: &str) -> Record {
        Record {
            id: id.into(),
            kind: "note".into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: "1".into(),
            updated_at: 1,
            data: json!({"text": id}),
        }
    }
    const SHORT: std::time::Duration = std::time::Duration::from_millis(200);

    #[test]
    fn quiesce_refuses_while_a_send_is_dispatching() {
        let dir = tempfile::tempdir().unwrap();
        let core = quiet_core(dir.path());
        let mut send = local_note("send-1");
        send.kind = "action".into();
        send.connection_id = Some("c1".into());
        send.data = json!({"state":"dispatching"});
        core.repo().unwrap().put_record(&send).unwrap();
        let err = core.quiesce(SHORT).unwrap_err();
        assert_eq!(err.code, "busy");
        assert!(err.message.contains("being sent"), "{}", err.message);
        // Nothing was held: background work, Microsoft reads and the database carry on.
        assert!(!core.hold.load(Ordering::SeqCst));
        assert!(!core.stopping());
        core.repo().unwrap().put_record(&local_note("n1")).unwrap();
    }

    #[test]
    fn quiesce_refuses_while_a_twin_reply_is_being_sent() {
        let dir = tempfile::tempdir().unwrap();
        let core = quiet_core(dir.path());
        // An approved reply claimed for sending.
        let mut approval = local_note("approval-1");
        approval.kind = "twin_approval".into();
        approval.data = json!({"status":"dispatching"});
        core.repo().unwrap().put_record(&approval).unwrap();
        assert_eq!(core.quiesce(SHORT).unwrap_err().message, sending().message);
        approval.data = json!({"status":"pending"});
        core.repo().unwrap().put_record(&approval).unwrap();
        // A burst under way: refused before Microsoft reads are stopped, and nothing is held.
        let send = core.begin_twin_send().unwrap();
        let err = core.quiesce(SHORT).unwrap_err();
        assert_eq!((err.code, err.message), ("busy".into(), sending().message));
        assert!(!core.is_held());
        assert!(!core.stopping());
        drop(send);
        core.quiesce(SHORT).unwrap();
        // While held, a new send is refused and not counted.
        assert_eq!(core.begin_twin_send().err().unwrap().code, "busy");
        assert_eq!(core.twin_sends.load(Ordering::SeqCst), 0);
        core.resume().unwrap();
        assert!(core.begin_twin_send().is_ok());
    }

    #[test]
    fn quiesce_safety_net_gives_up_on_work_that_never_stops_and_resumes() {
        let dir = tempfile::tempdir().unwrap();
        let core = quiet_core(dir.path());
        // A job that ignores cancellation, a loop round that never ends and an edit that never
        // finishes each keep the database open; past the deadline everything runs again.
        core.jobs_in_flight.fetch_add(1, Ordering::SeqCst);
        let started = std::time::Instant::now();
        let err = core.quiesce(SHORT).unwrap_err();
        assert!(started.elapsed() >= SHORT);
        assert_eq!(err.code, "busy");
        assert!(err.message.contains("background work"), "{}", err.message);
        assert!(
            !core.hold.load(Ordering::SeqCst),
            "background work runs again"
        );
        core.repo().unwrap().put_record(&local_note("n1")).unwrap();
        core.jobs_in_flight.fetch_sub(1, Ordering::SeqCst);

        core.loop_busy.store(true, Ordering::SeqCst);
        assert_eq!(core.quiesce(SHORT).unwrap_err().code, "busy");
        assert!(!core.is_held());
        core.loop_busy.store(false, Ordering::SeqCst);

        let edit = core.mutations.try_lock().unwrap();
        assert_eq!(core.quiesce(SHORT).unwrap_err().code, "busy");
        assert!(!core.is_held());
        drop(edit);

        // Once everything has finished, it goes ahead.
        core.quiesce(SHORT).unwrap();
        core.resume().unwrap();
    }

    #[test]
    fn quiesce_waits_for_plugin_requests_and_refuses_new_ones() {
        let dir = tempfile::tempdir().unwrap();
        let core = quiet_core(dir.path());
        // A request that doesn't finish in time: the change gives up and everything runs again.
        let op = core.begin_plugin_op().unwrap();
        let err = core.quiesce(SHORT).unwrap_err();
        assert_eq!(
            (err.code.as_str(), err.message.as_str()),
            (
                "busy",
                "Plugins are being installed — try again in a moment."
            )
        );
        assert!(!core.is_held());
        // One that finishes: the change waits for it.
        let finishing = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            drop(op);
        });
        core.quiesce(std::time::Duration::from_secs(10)).unwrap();
        finishing.join().unwrap();
        assert_eq!(core.plugin_ops.load(Ordering::SeqCst), 0);
        // While held, new requests are refused and not counted.
        assert_eq!(core.begin_plugin_op().err().unwrap().code, "busy");
        assert_eq!(core.plugin_ops.load(Ordering::SeqCst), 0);
        core.resume().unwrap();
        let op = core.begin_plugin_op().unwrap();
        assert_eq!(core.plugin_ops.load(Ordering::SeqCst), 1);
        drop(op);
    }

    #[test]
    fn quiesce_closes_the_database_until_resume() {
        let dir = tempfile::tempdir().unwrap();
        let core = quiet_core(dir.path());
        core.repo().unwrap().put_record(&local_note("n1")).unwrap();
        core.quiesce(SHORT).unwrap();
        // Held: no new jobs, no Microsoft reads, and every request is told why.
        assert!(core.hold.load(Ordering::SeqCst));
        assert!(core.stopping());
        assert!(!core.stop.load(Ordering::Relaxed), "a hold is not a quit");
        let err = core.repo().err().unwrap();
        assert_eq!(err.code, "busy");
        // The database file is checkpointed and free for a copy.
        let wal = dir.path().join("workspace.sqlite-wal");
        assert!(!wal.exists() || std::fs::metadata(&wal).unwrap().len() == 0);
        assert_eq!(core.quiesce(SHORT).unwrap_err().code, "busy");

        core.resume().unwrap();
        assert!(!core.hold.load(Ordering::SeqCst));
        assert!(!core.stopping());
        let repo = core.repo().unwrap();
        assert_eq!(repo.local_records("personal", "note").unwrap().len(), 1);
        drop(repo);
        core.repo().unwrap().put_record(&local_note("n2")).unwrap();
    }

    #[test]
    fn resume_never_recreates_a_database_that_went_away() {
        let dir = tempfile::tempdir().unwrap();
        let core = quiet_core(dir.path());
        core.quiesce(SHORT).unwrap();
        let database = dir.path().join("workspace.sqlite");
        std::fs::remove_file(&database).unwrap();
        assert_eq!(core.resume().unwrap_err().code, "storage_unavailable");
        assert!(!database.exists(), "no empty workspace appears");
        assert!(core.is_held(), "nothing runs on a missing database");
        assert_eq!(core.repo().err().unwrap().code, "busy");
    }

    fn connected(cid: &str) -> Connection {
        Connection {
            id: cid.into(),
            account_key: cid.into(),
            display_name: "QA".into(),
            user_id: cid.into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec![
                "Calendars.Read".into(),
                "Mail.Read".into(),
                "Chat.Read".into(),
            ],
            enabled: vec!["calendar".into(), "mail".into(), "chats".into()],
            status: "connected".into(),
            ..Default::default()
        }
    }
    #[test]
    fn automatic_sources_validate_only_as_the_sole_key_while_connected() {
        let d = tempfile::tempdir().unwrap();
        let r = Repository::open(&d.path().join("db")).unwrap();
        let c = connected("a");
        assert!(validate_sources(&r, &c, &json!({"all":true})).is_ok());
        assert_eq!(
            validate_sources(&r, &c, &json!({"all":true,"mail":true}))
                .unwrap_err()
                .code,
            "validation"
        );
        assert_eq!(
            validate_sources(&r, &c, &json!({"all":"yes"}))
                .unwrap_err()
                .code,
            "validation"
        );
        let mut signed_out = c.clone();
        signed_out.status = "needs_login".into();
        assert_eq!(
            validate_sources(&r, &signed_out, &json!({"all":true}))
                .unwrap_err()
                .code,
            "needs_login"
        );
        // The legacy explicit form keeps its catalog checks.
        assert!(validate_sources(
            &r,
            &c,
            &json!({"all":false,"calendars":[],"chats":[],"mail":true})
        )
        .is_ok());
        assert!(validate_sources(&r, &c, &json!({"calendars":["unknown"],"chats":[]})).is_err());
    }
    #[test]
    fn hidden_workspaces_schedules_and_incidents_pause() {
        let d = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&d.path().join("db")).unwrap();
        let mut atlas = r.workspace("personal").unwrap();
        atlas.id = "atlas".into();
        atlas.name = "Project Atlas".into();
        atlas.is_default = false;
        r.save_workspace(&atlas).unwrap();
        for wid in ["personal", "atlas"] {
            r.put_record(&Record {
                id: format!("reminder-{wid}"),
                kind: "schedule".into(),
                connection_id: None,
                workspace_id: Some(wid.into()),
                source: "local".into(),
                revision: "1".into(),
                updated_at: 1,
                data: json!({"kind":"reminder","time":"09:00","timeZone":"UTC","weekdays":false,"enabled":true,"nextAt":1,"label":"Stand-up"}),
            })
            .unwrap();
        }
        materialize_due_schedules(&mut r).unwrap();
        let keys: Vec<_> = r
            .jobs()
            .unwrap()
            .into_iter()
            .map(|j| j.workspace_id.unwrap_or_default())
            .collect();
        assert_eq!(keys, vec!["personal".to_string()]);
        // The paused reminder is untouched and its data stays.
        let atlas_reminder = &r.local_records("atlas", "schedule").unwrap()[0];
        assert_eq!(atlas_reminder.data["nextAt"], 1);
        // Critical alerts follow the same rule.
        assert!(background_active(&r.workspace("personal").unwrap()));
        assert!(!background_active(&r.workspace("atlas").unwrap()));
        // Already-queued jobs of a hidden workspace are not delivered either.
        let queued = r.jobs().unwrap().remove(0);
        assert!(!job_paused(&queued));
        let mut atlas_job = queued.clone();
        atlas_job.workspace_id = Some("atlas".into());
        assert!(job_paused(&atlas_job));
    }
    #[test]
    fn notification_text_shows_content_only_with_previews() {
        let mut s = Settings::default();
        let automation = json!({"title": "Morning brief", "body": "3 meetings, 2 replies owed"});
        let generic = "A workspace item needs your attention. Open CodeMie Connect to review it.";
        assert_eq!(
            notification_text(&s, &automation),
            ("CodeMie Connect".to_string(), generic.to_string())
        );
        s.notification_preview = true;
        assert_eq!(
            notification_text(&s, &automation),
            (
                "Morning brief".to_string(),
                "3 meetings, 2 replies owed".to_string()
            )
        );
        // A reminder names only its title.
        assert_eq!(
            notification_text(&s, &json!({"title": "Stand-up"})),
            ("Stand-up".to_string(), generic.to_string())
        );
    }
    #[test]
    fn notifications_carry_their_run_and_a_click_forwards_it() {
        let job = new_job(
            "notification",
            "automation:run-1:notify".into(),
            Some("personal".into()),
            None,
            now(),
            json!({}),
            json!({"title": "Morning brief", "body": "2 replies owed", "automationId": "auto-brief", "runId": "run-1"}),
        );
        let extra: std::collections::HashMap<String, Value> = notification_extras(&job)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        assert_eq!(extra["runId"], "run-1");
        assert_eq!(extra["automationId"], "auto-brief");
        assert_eq!(extra["workspaceId"], "personal");
        assert_eq!(
            notification_open_payload(&extra),
            json!({"workspaceId": "personal", "itemId": null, "eventId": null, "runId": "run-1", "automationId": "auto-brief", "meetingId": null, "route": null, "approvalId": null})
        );
        // A held reply opens its approval.
        let mut held = job.clone();
        held.payload = json!({"title": "Reply held for your approval", "approvalId": "ap-1"});
        let extra: std::collections::HashMap<String, Value> = notification_extras(&held)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        assert_eq!(notification_open_payload(&extra)["approvalId"], "ap-1");
        // A critical alert still opens its message.
        let mut critical = job.clone();
        critical.payload = json!({"itemId": "m-1", "critical": true});
        let extra: std::collections::HashMap<String, Value> = notification_extras(&critical)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        assert_eq!(notification_open_payload(&extra)["itemId"], "m-1");
        assert_eq!(notification_open_payload(&extra)["runId"], Value::Null);
        // Tasks due today open the Tasks page.
        let mut due = job.clone();
        due.payload = json!({"title": "2 tasks due today", "route": "tasks"});
        let extra: std::collections::HashMap<String, Value> = notification_extras(&due)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        assert_eq!(notification_open_payload(&extra)["route"], "tasks");
        // Notes made by themselves open their meeting on the Meetings page.
        let mut notes = job.clone();
        notes.payload = json!({"title": "Notes ready: Weekly sync", "body": "Made with Meeting notes.", "meetingId": "m-1", "route": "meetings"});
        let extra: std::collections::HashMap<String, Value> = notification_extras(&notes)
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect();
        let open = notification_open_payload(&extra);
        assert_eq!(
            (open["meetingId"].as_str(), open["route"].as_str()),
            (Some("m-1"), Some("meetings"))
        );
    }

    #[test]
    fn sign_in_defaults_to_read_capabilities_and_keeps_explicit_writes() {
        let defaults = vec!["calendar", "mail", "chats"];
        assert_eq!(connect_capabilities(&json!({})).unwrap(), defaults);
        assert_eq!(
            connect_capabilities(&json!({"capabilities":null})).unwrap(),
            defaults
        );
        assert_eq!(
            connect_capabilities(&json!({"capabilities":[]})).unwrap(),
            defaults
        );
        assert_eq!(
            connect_capabilities(
                &json!({"capabilities":["calendar","calendar_write","mail_send","chat_send"]})
            )
            .unwrap(),
            vec!["calendar", "calendar_write", "mail_send", "chat_send"]
        );
        assert!(connect_capabilities(&json!({"capabilities":["everything"]})).is_err());
        assert!(connect_capabilities(&json!({"capabilities":[1]})).is_err());
        assert!(connect_capabilities(&json!({"capabilities":"calendar"})).is_err());
    }

    /// A signed-in core with mail messages `m-1`..`m-3`, a critical message `m-crit` (a manual
    /// critical lane) and a channel message `m-chan` the account has no channel permission for.
    fn bulk_core(dir: &Path) -> Arc<Core> {
        let core = test_core(
            dir,
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        );
        crate::testing::signed_in(&core);
        let message = |id: &str, source: &str, at: i64| Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: source.into(),
            revision: "1".into(),
            updated_at: at,
            data: json!({"channel":"mail","title":format!("Subject {id}"),"text":"For your information","from":"Sam Park","fromId":"u-2","isMine":false,"at":at,"conversationId":format!("conv-{id}")}),
        };
        let mut r = core.repo().unwrap();
        for (i, id) in ["m-1", "m-2", "m-3", "m-crit"].iter().enumerate() {
            r.put_record(&message(id, "mail:inbox", 100 + i as i64))
                .unwrap();
        }
        r.put_record(&message("m-chan", "channel:team-1:chan-1", 200))
            .unwrap();
        r.put_record(&Record {
            id: "m-crit".into(),
            kind: "decision".into(),
            connection_id: Some("acct".into()),
            workspace_id: Some("personal".into()),
            source: "mail:inbox".into(),
            revision: "1".into(),
            updated_at: 150,
            data: json!({"lane":"critical","lifecycle":"open","snoozedUntil":null}),
        })
        .unwrap();
        drop(r);
        core
    }

    async fn bulk(core: &Arc<Core>, ids: &[&str], action: &str) -> Result<Value> {
        core.request(mutation(
            core,
            Operation::InboxBulkDecision,
            json!({"ids": ids, "action": action}),
        ))
        .await
    }

    fn lifecycle(core: &Core, id: &str) -> Option<String> {
        core.repo()
            .unwrap()
            .record("decision", id, Some("acct"), Some("personal"))
            .ok()
            .and_then(|r| r.data["lifecycle"].as_str().map(String::from))
    }

    #[tokio::test]
    async fn bulk_archive_writes_decisions_and_reports_changed() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        let reply = bulk(&core, &["m-1", "m-2"], "archive").await.unwrap();
        assert_eq!(reply, json!({"changed":["m-1","m-2"],"skipped":[]}));
        assert_eq!(lifecycle(&core, "m-1").as_deref(), Some("archived"));
        assert_eq!(lifecycle(&core, "m-2").as_deref(), Some("archived"));
        assert_eq!(lifecycle(&core, "m-3"), None);
    }

    #[tokio::test]
    async fn bulk_restore_reopens_changed_ids() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        bulk(&core, &["m-1", "m-2"], "archive").await.unwrap();
        let reply = bulk(&core, &["m-1", "m-2"], "restore").await.unwrap();
        assert_eq!(reply, json!({"changed":["m-1","m-2"],"skipped":[]}));
        assert_eq!(lifecycle(&core, "m-1").as_deref(), Some("open"));
        assert_eq!(lifecycle(&core, "m-2").as_deref(), Some("open"));
    }

    #[tokio::test]
    async fn bulk_skips_unknown_and_unselected_ids() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        let reply = bulk(&core, &["m-1", "gone", "m-chan"], "archive")
            .await
            .unwrap();
        assert_eq!(
            reply,
            json!({"changed":["m-1"],"skipped":[{"id":"gone","code":"not_found"},{"id":"m-chan","code":"permission_required"}]})
        );
        assert_eq!(lifecycle(&core, "m-chan"), None);
    }

    #[tokio::test]
    async fn your_reply_in_a_critical_thread_acknowledges_its_incident_and_stops_the_reminders() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        core.refresh_incidents().unwrap();
        let incidents = || {
            core.repo()
                .unwrap()
                .provider_records("acct", "incident")
                .unwrap()
        };
        let reminders = |state: &str| {
            core.repo()
                .unwrap()
                .jobs()
                .unwrap()
                .into_iter()
                .filter(|j| j.kind == "notification" && j.state == state)
                .count()
        };
        assert_eq!(incidents().len(), 1);
        assert!(incidents()[0].data["acknowledgedAt"].is_null());
        let queued = reminders("queued");
        assert!(queued > 0, "the critical alert is queued");
        // You answer in the thread (from Outlook or Connect): your message is its newest.
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "m-crit-reply".into(),
                kind: "message".into(),
                connection_id: Some("acct".into()),
                workspace_id: None,
                source: "mail:sentitems".into(),
                revision: "1".into(),
                updated_at: 200,
                data: json!({"channel":"mail","title":"RE: Subject m-crit","text":"On it.","from":"Taylor","isMine":true,"at":200,"conversationId":"conv-m-crit"}),
            })
            .unwrap();
        core.refresh_incidents().unwrap();
        let incident = &incidents()[0];
        assert!(incident.data["acknowledgedAt"].is_i64(), "{incident:?}");
        assert_eq!(reminders("queued"), 0, "the reminders stop");
        assert_eq!(reminders("cancelled"), queued);
        // And no new episode starts while the thread stays answered, nor is anything written again.
        let mut late = core
            .repo()
            .unwrap()
            .record("message", "m-crit-reply", Some("acct"), None)
            .unwrap();
        late.data["isRead"] = true.into();
        core.repo().unwrap().put_record(&late).unwrap();
        let revision = core.repo().unwrap().revision().unwrap();
        core.refresh_incidents().unwrap();
        assert_eq!(core.repo().unwrap().revision().unwrap(), revision);
        assert_eq!(incidents().len(), 1);
        assert_eq!(reminders("queued"), 0);
    }

    #[tokio::test]
    async fn bulk_archive_includes_critical() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        let reply = bulk(&core, &["m-crit", "m-1"], "archive").await.unwrap();
        assert_eq!(reply, json!({"changed":["m-crit","m-1"],"skipped":[]}));
        assert_eq!(lifecycle(&core, "m-crit").as_deref(), Some("archived"));
    }

    /// A message `id` alone in conversation `conv-<id>`, put in the Critical lane by hand.
    fn critical_message(core: &Core, id: &str, at: i64, conversation: &str) {
        let mut r = core.repo().unwrap();
        r.put_record(&Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "mail:inbox".into(),
            revision: "1".into(),
            updated_at: at,
            data: json!({"channel":"mail","title":format!("Subject {id}"),"text":"Production is down","from":"Sam Park","fromId":"u-2","isMine":false,"at":at,"conversationId":conversation}),
        })
        .unwrap();
        r.put_record(&Record {
            id: id.into(),
            kind: "decision".into(),
            connection_id: Some("acct".into()),
            workspace_id: Some("personal".into()),
            source: "mail:inbox".into(),
            revision: "1".into(),
            updated_at: at,
            data: json!({"lane":"critical","lifecycle":"open","snoozedUntil":null}),
        })
        .unwrap();
    }
    /// The active workspace's records, projected as the Inbox reads them.
    fn projected(core: &Core) -> Vec<Record> {
        let r = core.repo().unwrap();
        let w = r.workspace("personal").unwrap();
        let c = r.connection("acct").unwrap();
        let mut items = r.account_workspace_records("acct", "personal").unwrap();
        inbox::project(&r, &w, Some(&c), &mut items).unwrap();
        items.retain(|m| m.kind == "message");
        items
    }
    fn incident_of(core: &Core, message: &str) -> Record {
        let iid = projected(core)
            .into_iter()
            .find(|m| m.id == message)
            .unwrap()
            .data["incidentId"]
            .as_str()
            .unwrap()
            .to_string();
        core.repo()
            .unwrap()
            .record("incident", &iid, Some("acct"), None)
            .unwrap()
    }
    /// The notification jobs of `incident` in `state`.
    fn incident_jobs(core: &Core, incident: &str, state: &str) -> usize {
        core.repo()
            .unwrap()
            .jobs()
            .unwrap()
            .into_iter()
            .filter(|j| j.payload["incidentId"].as_str() == Some(incident) && j.state == state)
            .count()
    }

    #[tokio::test]
    async fn bulk_archive_acknowledges_every_critical_incident() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        critical_message(&core, "m-crit-2", 120, "conv-m-crit-2");
        core.refresh_incidents().unwrap();
        let (a, b) = (incident_of(&core, "m-crit"), incident_of(&core, "m-crit-2"));
        assert_ne!(a.id, b.id, "two incidents");
        for i in [&a, &b] {
            assert!(i.data["acknowledgedAt"].is_null());
            assert!(incident_jobs(&core, &i.id, "queued") > 0);
        }
        let reply = bulk(&core, &["m-crit", "m-crit-2"], "archive")
            .await
            .unwrap();
        assert_eq!(reply, json!({"changed":["m-crit","m-crit-2"],"skipped":[]}));
        for message in ["m-crit", "m-crit-2"] {
            let i = incident_of(&core, message);
            assert!(i.data["acknowledgedAt"].is_i64(), "{i:?}");
            assert_eq!(i.data["acknowledgedBy"], "done");
            assert_eq!(incident_jobs(&core, &i.id, "queued"), 0);
            assert!(incident_jobs(&core, &i.id, "cancelled") > 0);
        }
        assert_ne!(
            incident_of(&core, "m-crit").revision,
            a.revision,
            "a new revision"
        );
    }

    #[tokio::test]
    async fn done_on_a_row_acknowledges_the_critical_message_of_its_thread() {
        let dir = tempfile::tempdir().unwrap();
        let core = thread_core(dir.path());
        core.refresh_incidents().unwrap();
        let before = incident_of(&core, "t-crit");
        assert!(before.data["acknowledgedAt"].is_null());
        assert!(incident_jobs(&core, &before.id, "queued") > 0);
        decide(&core, "t-3", "archive").await.unwrap();
        let after = incident_of(&core, "t-crit");
        assert!(after.data["acknowledgedAt"].is_i64(), "{after:?}");
        assert_eq!(after.data["acknowledgedBy"], "done");
        assert_eq!(incident_jobs(&core, &after.id, "queued"), 0);
        // Restore brings the thread back but leaves the incident acknowledged.
        decide(&core, "t-3", "restore").await.unwrap();
        assert_eq!(lifecycle(&core, "t-crit").as_deref(), Some("open"));
        let restored = incident_of(&core, "t-crit");
        assert_eq!(
            restored.data["acknowledgedAt"],
            after.data["acknowledgedAt"]
        );
    }

    #[tokio::test]
    async fn a_critical_message_after_done_starts_a_new_episode_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        core.refresh_incidents().unwrap();
        decide(&core, "m-crit", "archive").await.unwrap();
        let ack = incident_of(&core, "m-crit").data["acknowledgedAt"]
            .as_i64()
            .unwrap();
        core.refresh_incidents().unwrap();
        assert_eq!(inbox::attention_count(&projected(&core), now()).critical, 0);
        // A minute later Sam writes again in the same conversation.
        critical_message(&core, "m-crit-again", ack + 60, "conv-m-crit");
        core.refresh_incidents().unwrap();
        let messages = projected(&core);
        let again = messages.iter().find(|m| m.id == "m-crit-again").unwrap();
        assert_eq!(again.data["lifecycle"], "open");
        assert_eq!(inbox::attention_count(&messages, now()).critical, 1);
        let iid = again.data["incidentId"].as_str().unwrap();
        let queued: Vec<Job> = core
            .repo()
            .unwrap()
            .jobs()
            .unwrap()
            .into_iter()
            .filter(|j| j.payload["incidentId"].as_str() == Some(iid) && j.state == "queued")
            .collect();
        assert!(!queued.is_empty(), "a new alert is queued");
        assert!(queued.iter().all(|j| j.key.starts_with("critical:")));
    }

    #[tokio::test]
    async fn a_done_thread_stays_done_until_a_message_arrives_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let core = thread_core(dir.path());
        decide(&core, "t-3", "archive").await.unwrap();
        critical_message(&core, "other", 400, "conv-other");
        let lifecycle_of = |id: &str| {
            projected(&core)
                .into_iter()
                .find(|m| m.id == id)
                .unwrap()
                .data["lifecycle"]
                .clone()
        };
        assert_eq!(lifecycle_of("t-3"), "archived", "another chat's message");
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "t-4".into(),
                kind: "message".into(),
                connection_id: Some("acct".into()),
                workspace_id: None,
                source: "mail:inbox".into(),
                revision: "1".into(),
                updated_at: 410,
                data: json!({"channel":"mail","title":"Q3 budget","text":"One more thing","from":"Sam Park","fromId":"u-2","isMine":false,"at":410,"conversationId":"conv-t"}),
            })
            .unwrap();
        assert_eq!(lifecycle_of("t-4"), "open", "a new message in the thread");
        assert_eq!(lifecycle_of("t-3"), "archived");
    }

    #[tokio::test]
    async fn bulk_skips_already_archived_as_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        bulk(&core, &["m-1"], "archive").await.unwrap();
        let reply = bulk(&core, &["m-1", "m-2"], "archive").await.unwrap();
        assert_eq!(
            reply,
            json!({"changed":["m-2"],"skipped":[{"id":"m-1","code":"unchanged"}]})
        );
        let reply = bulk(&core, &["m-3"], "restore").await.unwrap();
        assert_eq!(
            reply,
            json!({"changed":[],"skipped":[{"id":"m-3","code":"unchanged"}]})
        );
    }

    /// How far the snapshot revision moves across one bulk request. Every mutation reserves a
    /// revision of its own, so a request that writes nothing still moves it by that baseline.
    async fn bulk_revision_step(core: &Arc<Core>, ids: &[&str], action: &str) -> i64 {
        let before = core.repo().unwrap().revision().unwrap();
        bulk(core, ids, action).await.unwrap();
        core.repo().unwrap().revision().unwrap() - before
    }

    #[tokio::test]
    async fn bulk_empty_ids_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        let reply = bulk(&core, &[], "archive").await.unwrap();
        assert_eq!(reply, json!({"changed":[],"skipped":[]}));
        bulk(&core, &[], "archive").await.unwrap();
        assert!(records(&core, "decision")
            .iter()
            .all(|(id, _)| id == "m-crit"));
        // No write of its own: the same step as a request whose only id is already open.
        assert_eq!(
            bulk_revision_step(&core, &[], "archive").await,
            bulk_revision_step(&core, &["m-3"], "restore").await
        );
    }

    #[tokio::test]
    async fn bulk_dedupes_ids() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        let reply = bulk(&core, &["m-1", "m-1", "m-2", "m-1"], "archive")
            .await
            .unwrap();
        assert_eq!(reply, json!({"changed":["m-1","m-2"],"skipped":[]}));
    }

    #[tokio::test]
    async fn bulk_writes_are_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        // The first request settles the projected incidents; measure after it.
        bulk(&core, &[], "archive").await.unwrap();
        let nothing = bulk_revision_step(&core, &[], "archive").await;
        let one = bulk_revision_step(&core, &["m-1"], "archive").await;
        let three = bulk_revision_step(&core, &["m-1", "m-2", "m-3"], "restore").await;
        let three_again = bulk_revision_step(&core, &["m-1", "m-2", "m-3"], "archive").await;
        assert_eq!(one, nothing + 1, "one write, one revision");
        assert_eq!(three, nothing + 1, "restore of one changed id among three");
        assert_eq!(
            three_again,
            nothing + 1,
            "three decisions, still one revision"
        );
    }

    #[tokio::test]
    async fn bulk_rejects_unknown_action() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        for action in ["lane", "snooze", "acknowledge", "delete"] {
            let err = bulk(&core, &["m-1"], action).await.unwrap_err();
            assert_eq!(err.code, "validation", "{action}");
        }
        assert_eq!(lifecycle(&core, "m-1"), None);
    }

    /// [`bulk_core`] plus a thread `conv-t`: Sam's `t-1`, your reply `t-2`, Sam's `t-3` and a
    /// critical `t-crit`.
    fn thread_core(dir: &Path) -> Arc<Core> {
        let core = bulk_core(dir);
        let mut r = core.repo().unwrap();
        for (id, at, mine) in [
            ("t-1", 300, false),
            ("t-2", 310, true),
            ("t-3", 320, false),
            ("t-crit", 290, false),
        ] {
            r.put_record(&Record {
                id: id.into(),
                kind: "message".into(),
                connection_id: Some("acct".into()),
                workspace_id: None,
                source: "mail:inbox".into(),
                revision: "1".into(),
                updated_at: at,
                data: json!({"channel":"mail","title":"Q3 budget","text":"Numbers attached","from":"Sam Park","fromId":"u-2","isMine":mine,"at":at,"conversationId":"conv-t"}),
            })
            .unwrap();
        }
        r.put_record(&Record {
            id: "t-crit".into(),
            kind: "decision".into(),
            connection_id: Some("acct".into()),
            workspace_id: Some("personal".into()),
            source: "mail:inbox".into(),
            revision: "1".into(),
            updated_at: 150,
            data: json!({"lane":"critical","lifecycle":"open","snoozedUntil":null}),
        })
        .unwrap();
        drop(r);
        core
    }

    async fn decide(core: &Arc<Core>, id: &str, action: &str) -> Result<Value> {
        core.request(mutation(
            core,
            Operation::InboxDecision,
            json!({"id": id, "action": action}),
        ))
        .await
    }

    fn lifecycles(core: &Core, ids: &[&str]) -> Vec<Option<String>> {
        ids.iter().map(|id| lifecycle(core, id)).collect()
    }

    #[tokio::test]
    async fn marking_a_message_done_marks_its_whole_thread_done_and_restore_brings_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let core = thread_core(dir.path());
        let thread = ["t-1", "t-2", "t-3", "t-crit"];
        decide(&core, "t-3", "archive").await.unwrap();
        assert_eq!(
            lifecycles(&core, &thread),
            vec![Some("archived".to_string()); 4]
        );
        assert_eq!(lifecycle(&core, "m-1"), None, "another thread stays");
        // The critical one keeps its lane: only its lifecycle changed.
        let crit = core
            .repo()
            .unwrap()
            .record("decision", "t-crit", Some("acct"), Some("personal"))
            .unwrap();
        assert_eq!(crit.data["lane"], "critical");
        decide(&core, "t-1", "restore").await.unwrap();
        assert_eq!(
            lifecycles(&core, &thread),
            vec![Some("open".to_string()); 4]
        );
        // Another conversation is another thread.
        decide(&core, "m-2", "archive").await.unwrap();
        assert_eq!(lifecycle(&core, "m-2").as_deref(), Some("archived"));
        assert_eq!(
            lifecycles(&core, &["m-1", "m-3", "t-1"]),
            vec![None, None, Some("open".to_string())]
        );
    }

    #[tokio::test]
    async fn inbox_done_on_tracked_sets_first_done_stage() {
        let dir = tempfile::tempdir().unwrap();
        let core = thread_core(dir.path());
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            json!({"id":"auto-t","name":"Budget","enabled":true,
                "trigger":{"kind":"event","event":"mail_from","senders":["@epam.com"]},
                "prompt":"Draft.","ai":{},"deliver":{"today":true},
                "track":{"stages":[
                    {"id":"needs","label":"Needs you","kind":"needs_us"},
                    {"id":"wait","label":"Waiting","kind":"waiting"},
                    {"id":"set","label":"Set","kind":"done"}]}}),
        ))
        .await
        .unwrap();
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "mail:conv-t".into(),
                kind: "tracked_item".into(),
                connection_id: Some("acct".into()),
                workspace_id: Some("personal".into()),
                source: "tracked".into(),
                revision: "1".into(),
                updated_at: 1,
                data: json!({"automationId":"auto-t","conversationKey":"mail:conv-t",
                    "stageId":"needs","stageSince":1,"openedAt":1,"lastMessageAt":1,
                    "lastSourceId":"t-3","title":"Q3 budget","channel":"mail"}),
            })
            .unwrap();
        let item = |core: &Core| {
            core.repo()
                .unwrap()
                .record(
                    "tracked_item",
                    "mail:conv-t",
                    Some("acct"),
                    Some("personal"),
                )
                .unwrap()
                .data
        };
        core.request(mutation(
            &core,
            Operation::InboxDecision,
            json!({"id":"t-3","action":"lane","lane":"waiting"}),
        ))
        .await
        .unwrap();
        assert_eq!(item(&core)["manualStageId"], "wait");
        decide(&core, "t-3", "archive").await.unwrap();
        let data = item(&core);
        assert_eq!(data["manualStageId"], "set");
        assert!(data["doneAt"].is_i64());
        assert_eq!(data["stageId"], "needs", "the stored stage is untouched");
        // Today's decision writes are the same as before.
        assert_eq!(lifecycle(&core, "t-3").as_deref(), Some("archived"));
    }

    /// [`thread_core`] with flow `auto-t` tracking `conv-t` (its item in `needs`, last row `t-3`,
    /// with a recent message so it is shown), the flow showing it as critical when `critical`.
    /// `t-crit` is an ordinary message here: no decision makes it critical.
    async fn tracked_thread_core(dir: &Path, critical: bool) -> Arc<Core> {
        let core = thread_core(dir);
        core.repo()
            .unwrap()
            .delete_record("decision", "t-crit", "acct", "personal")
            .unwrap();
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            json!({"id":"auto-t","name":"Budget","enabled":true,
                "trigger":{"kind":"event","event":"mail_from","senders":["@epam.com"]},
                "prompt":"Draft.","ai":{},"deliver":{"today":true},
                "track":{"critical": critical, "stages":[
                    {"id":"needs","label":"Needs you","kind":"needs_us"},
                    {"id":"wait","label":"Waiting","kind":"waiting"},
                    {"id":"set","label":"Set","kind":"done"}]}}),
        ))
        .await
        .unwrap();
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "mail:conv-t".into(),
                kind: "tracked_item".into(),
                connection_id: Some("acct".into()),
                workspace_id: Some("personal".into()),
                source: "tracked".into(),
                revision: "1".into(),
                updated_at: 1,
                data: json!({"automationId":"auto-t","conversationKey":"mail:conv-t",
                    "stageId":"needs","stageSince":1,"openedAt":1,"lastMessageAt":now(),
                    "lastSourceId":"t-3","title":"Q3 budget","channel":"mail"}),
            })
            .unwrap();
        core
    }

    fn tracked_conv_t(core: &Core) -> Value {
        core.repo()
            .unwrap()
            .record(
                "tracked_item",
                "mail:conv-t",
                Some("acct"),
                Some("personal"),
            )
            .unwrap()
            .data
    }

    #[tokio::test]
    async fn undo_of_inbox_done_reopens_the_tracked_item() {
        let dir = tempfile::tempdir().unwrap();
        let core = tracked_thread_core(dir.path(), false).await;
        decide(&core, "t-3", "archive").await.unwrap();
        assert_eq!(tracked_conv_t(&core)["manualStageId"], "set");
        decide(&core, "t-3", "restore").await.unwrap();
        let data = tracked_conv_t(&core);
        assert!(data.get("manualStageId").is_none(), "{data}");
        assert!(data.get("doneAt").is_none(), "{data}");
        assert_eq!(data["stageId"], "needs");
    }

    #[tokio::test]
    async fn mark_all_done_moves_the_tracked_item_and_undo_reopens_it() {
        let dir = tempfile::tempdir().unwrap();
        let core = tracked_thread_core(dir.path(), false).await;
        bulk(&core, &["t-3"], "archive").await.unwrap();
        let data = tracked_conv_t(&core);
        assert_eq!(data["manualStageId"], "set");
        assert!(data["doneAt"].is_i64());
        bulk(&core, &["t-3"], "restore").await.unwrap();
        let data = tracked_conv_t(&core);
        assert!(data.get("manualStageId").is_none(), "{data}");
        assert!(data.get("doneAt").is_none(), "{data}");
    }

    #[tokio::test]
    async fn a_tracked_critical_row_snoozes_moves_and_raises_no_incident() {
        let dir = tempfile::tempdir().unwrap();
        let core = tracked_thread_core(dir.path(), true).await;
        // conv-t's incident (`m-crit`, critical in another conversation, has its own).
        let iid = graph::canonical_id("incident:acct:manual", "incident", "conv-t");
        let incident = |core: &Core| {
            core.repo()
                .unwrap()
                .record("incident", &iid, Some("acct"), None)
                .is_ok()
        };
        core.refresh_incidents().unwrap();
        assert!(!incident(&core), "display only");
        core.request(mutation(
            &core,
            Operation::InboxDecision,
            json!({"id":"t-3","action":"snooze","until": now() + 3600}),
        ))
        .await
        .unwrap();
        core.request(mutation(
            &core,
            Operation::InboxDecision,
            json!({"id":"t-3","action":"lane","lane":"fyi"}),
        ))
        .await
        .unwrap();
        // A real critical message in the same conversation still opens one.
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "t-crit".into(),
                kind: "decision".into(),
                connection_id: Some("acct".into()),
                workspace_id: Some("personal".into()),
                source: "mail:inbox".into(),
                revision: "2".into(),
                updated_at: 150,
                data: json!({"lane":"critical","lifecycle":"open","snoozedUntil":null}),
            })
            .unwrap();
        core.refresh_incidents().unwrap();
        assert!(incident(&core));
    }

    #[tokio::test]
    async fn mark_all_done_marks_each_rows_thread_done_and_undo_restores_it() {
        let dir = tempfile::tempdir().unwrap();
        let core = thread_core(dir.path());
        let reply = bulk(&core, &["t-3", "t-1", "m-1"], "archive")
            .await
            .unwrap();
        let mut changed: Vec<&str> = reply["changed"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        assert_eq!(changed[0], "t-3", "the asked-for message first");
        changed.sort();
        assert_eq!(changed, vec!["m-1", "t-1", "t-2", "t-3", "t-crit"]);
        assert_eq!(
            reply["skipped"],
            json!([]),
            "a thread's other messages are not skipped ids"
        );
        assert_eq!(
            lifecycle(&core, "t-crit").as_deref(),
            Some("archived"),
            "a critical message is done with its thread"
        );
        let undo = bulk(&core, &["t-3", "t-1", "t-2", "t-crit", "m-1"], "restore")
            .await
            .unwrap();
        assert_eq!(undo["changed"].as_array().unwrap().len(), 5);
        assert_eq!(
            lifecycles(&core, &["t-1", "t-2", "t-3", "t-crit", "m-1"]),
            vec![Some("open".to_string()); 5]
        );
    }

    /// Regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[tokio::test]
    async fn contract_fixtures_match_the_real_inbox_bulk_decision() {
        let dir = tempfile::tempdir().unwrap();
        let core = bulk_core(dir.path());
        let reply = bulk(&core, &["m-1", "m-crit"], "archive").await.unwrap();
        crate::plugins::testkit::contract_fixture("inbox-bulk-decision.json", &reply);
    }
}
