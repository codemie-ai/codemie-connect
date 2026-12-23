use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub type Result<T> = std::result::Result<T, WorkspaceError>;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after: Option<i64>,
    /// The Claude error class (DESIGN 6.2) when Claude could not do the work, so a Claude
    /// sign-in problem is never mistaken for a Microsoft one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    /// The form field a validation sentence is about (`name`, `days`, `senders`, ...), so an
    /// editor can show it there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

impl WorkspaceError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            retry_after: None,
            class: None,
            field: None,
        }
    }
}
impl WorkspaceError {
    /// The data folder can't be read or written (disk gone, read-only, permission): the UI
    /// shows the recovery page.
    pub fn storage_unavailable() -> Self {
        Self::new(
            "storage_unavailable",
            "Connect lost access to its data folder.",
        )
    }
}
impl From<rusqlite::Error> for WorkspaceError {
    fn from(e: rusqlite::Error) -> Self {
        use rusqlite::ErrorCode::*;
        match e.sqlite_error_code() {
            // The folder or its disk went away, turned read-only or refuses access.
            Some(SystemIoFailure | CannotOpen | ReadOnly | PermissionDenied) => {
                Self::storage_unavailable()
            }
            Some(DiskFull) => Self::new(
                "storage_unavailable",
                "The disk that holds Connect's data folder is full.",
            ),
            _ => Self::new("storage", "Workspace storage could not complete the operation. Your existing tools are still available."),
        }
    }
}
impl From<std::io::Error> for WorkspaceError {
    fn from(_: std::io::Error) -> Self {
        Self::new(
            "io",
            "The local operation failed. Check disk access and try again.",
        )
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Request {
    pub op: Operation,
    pub workspace_id: Option<String>,
    pub expected_revision: Option<i64>,
    pub operation_id: Option<String>,
    #[serde(default = "empty_object")]
    pub data: Value,
}
fn empty_object() -> Value {
    json!({})
}

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Snapshot,
    /// Read-only: the revision a fenced write is checked against, without the snapshot. The
    /// window's queue sends a rebase-safe write behind another on it.
    Revision,
    /// Read-only: what changed after the revision the window holds (changes.rs), or a reset.
    ChangesSince,
    WorkspaceCreate,
    WorkspaceUpdate,
    WorkspaceSelect,
    SettingsUpdate,
    LocalSave,
    LocalDelete,
    LayoutSave,
    GraphConnect,
    GraphCancel,
    GraphDisconnect,
    GraphBind,
    SourcesSave,
    SourcesMore,
    SyncRequest,
    CalendarWindow,
    InboxDecision,
    /// Inbox › Mark all as done: archive or restore many messages in one write.
    InboxBulkDecision,
    DraftSave,
    ActionPrepare,
    ActionConfirm,
    ScheduleSave,
    ScheduleDelete,
    JobCancel,
    JobRetry,
    NotificationPermission,
    NotificationTest,
    /// Settings › Notifications › Preview: a sample meeting in the meeting popup.
    MeetingAlertPreview,
    OpenSource,
    Export,
    AiStatus,
    AiSettingsSave,
    AiTest,
    AiUsage,
    AiDraft,
    AiSummarize,
    AutomationSave,
    AutomationDelete,
    /// Saves a check set of the library (`{id?, name, checks, reuseByName?}`).
    CheckSetSave,
    CheckSetDelete,
    AutomationToggle,
    /// Inbox and Today: moves a tracked item by hand (a stage of its flow, or done).
    TrackedMove,
    /// Inbox and Today: clears a tracked item's "Set without your approval" flag (`{itemId}`).
    TrackedFlagClear,
    AutomationRunNow,
    AutomationRuns,
    /// Read-style: "Describe the flow" builds an unsaved draft with a tool-free Claude run.
    AutomationDescribe,
    /// Read-only: the conversations a channel workflow would show now, saved or not (preview.rs).
    AutomationPreview,
    AutomationTest,
    /// Read-style: "Help me write" rewrites one editor text field with a tool-free Claude run.
    AutomationHelpWrite,
    MeetingCheck,
    MeetingDownload,
    MeetingImport,
    MeetingSpeakers,
    MeetingsReveal,
    MeetingRead,
    MeetingNotes,
    MeetingSet,
    MeetingVoiceName,
    MeetingRecordingRetry,
    MeetingRecordingDelete,
    MeetingDoc,
    MeetingText,
    /// Read-only: the full text of an Outlook message, read once and stored (message_text.rs).
    MessageText,
    MeetingTextSave,
    MeetingSkills,
    TemplateSave,
    TemplateDelete,
    MeetingRuleSave,
    MeetingRuleDelete,
    MeetingRuleOrder,
    TaskSave,
    TaskDelete,
    /// A change to a task of the task provider's list, queued to be sent (`task_sync::op`).
    ProviderTask,
    AnalyticsStatus,
    AnalyticsRefresh,
    AnalyticsRetry,
    AnalyticsView,
    AnalyticsSession,
    AnalyticsReport,
    AnalyticsApp,
    CommRuleSave,
    CommRuleDelete,
    AutopilotSet,
    TwinApprovalResolve,
    TwinEventInspect,
    TwinFollowupSend,
    TwinDigest,
    SkillPackStatus,
    SkillPlaybookSave,
    SkillContextSave,
    SkillRefFolderAdd,
    SkillLearnVoice,
    /// Read-only: the voice layer list (`voice::layers`).
    VoiceLayers,
    VoiceLayersSet,
    /// Read-only: the plugin playbooks the picker offers (`voice::playbooks`).
    Playbooks,
    /// Read-only: Set up recording's and Settings › Recording's state (`recording::setup`).
    RecordingSetupStatus,
    RecordingModelDownload,
    RecordingModelRemove,
    RecordingPermissionRequest,
    /// The top bar's and tray's Record, Join & record, Stop, Cancel and Mute.
    RecordingAct,
    /// The 10-second Try it: saves `liveCapable`.
    RecordingTest,
    RecordingSettingsSave,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Workspace {
    pub id: String,
    pub name: String,
    pub color: String,
    pub archived: bool,
    pub is_default: bool,
    pub connection_id: Option<String>,
    pub revision: i64,
    #[serde(default)]
    pub access_revision: i64,
    #[serde(default)]
    pub profile_revision: i64,
    pub sources: Value,
    pub layout: Vec<String>,
    #[serde(default = "empty_object")]
    pub widget_widths: Value,
    #[serde(default = "empty_object")]
    pub today: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connection {
    pub id: String,
    pub account_key: String,
    pub display_name: String,
    pub email: String,
    pub user_id: String,
    pub generation: i64,
    pub policy_revision: i64,
    #[serde(default)]
    pub source_revision: i64,
    pub scopes: Vec<String>,
    pub enabled: Vec<String>,
    pub status: String,
    pub last_sync: Option<i64>,
    pub sync_error: Option<String>,
    #[serde(default)]
    pub retry_at: Option<i64>,
    /// Microsoft profile fields (`/me`), refreshed at sign-in and at most daily during sync.
    #[serde(default)]
    pub given_name: Option<String>,
    #[serde(default)]
    pub job_title: Option<String>,
    #[serde(default)]
    pub department: Option<String>,
    #[serde(default)]
    pub office_location: Option<String>,
    /// Raw `proxyAddresses` entries from the profile (`smtp:`/`SMTP:`-prefixed aliases, `X500:`
    /// entries among them); `my_addresses` turns these into the lower-cased address list. `None`:
    /// the stored profile was read before Connect asked for them.
    #[serde(default)]
    pub proxy_addresses: Option<Vec<String>>,
    /// `data:image/jpeg;base64,...` (or png) of the 120x120 profile photo; None when absent or over 256 KB.
    #[serde(default)]
    pub photo: Option<String>,
    #[serde(default)]
    pub profile_at: Option<i64>,
    /// Capabilities Microsoft refused for this account, as `["channels"]` once the tenant said no
    /// to Teams channel access. Set by the channel listing or a sign-in without channel consent,
    /// cleared by the next successful listing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<String>,
    #[serde(skip)]
    pub job_fence: Option<(String, i64)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    pub time_zone: String,
    pub background: bool,
    pub launch_at_login: bool,
    pub critical_repeat: bool,
    pub sync_days: i64,
    /// Minutes between background syncs while the window is open (Settings › Microsoft 365).
    pub sync_every_min: i64,
    pub notifications: bool,
    pub notification_preview: bool,
    /// The meeting popup (`meeting_alert`): a window with Join over other apps as a calendar
    /// meeting starts. Off by default: Teams shows its own reminder; its own window, so OS
    /// notification settings don't apply.
    pub meeting_popup: bool,
    /// How many minutes before the start the popup appears (`meeting_alert::LEAD_MIN`).
    pub meeting_popup_min: i64,
    pub quiet_start: String,
    pub quiet_end: String,
    pub client_id: String,
    pub tenant: String,
    pub active_workspace: String,
    pub active_connection: Option<String>,
    pub notification_permission: String,
    pub focus_until: Option<i64>,
    pub ai: AiSettings,
    /// Settings › Meetings.
    pub meetings: super::meetings::model::MeetingSettings,
    /// Settings › General › Menu bar.
    pub menu_bar: super::menu_bar::MenuBarSettings,
    /// Settings › Microsoft 365 › Outlook signature: sanitized HTML added to replies sent from
    /// Connect (`mail_html`), as Graph adds none; empty adds nothing.
    pub mail_signature: String,
    /// Settings › General › Working hours: when response limits count. Left out while it is the
    /// default (Mon–Fri 09:00–18:00), so older settings serialize as before; the window falls
    /// back to the default when it is missing.
    #[serde(skip_serializing_if = "super::working_hours::WorkingHours::is_default")]
    pub working_hours: super::working_hours::WorkingHours,
    /// Settings › General › Workflows: off until the user turns it on. Off, saved workflows are
    /// kept but none starts, tracks or sends (`Repository::workflows_on`).
    pub workflows: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            time_zone: "UTC".into(),
            background: false,
            launch_at_login: false,
            critical_repeat: true,
            sync_days: 30,
            sync_every_min: 1,
            notifications: false,
            notification_preview: false,
            meeting_popup: false,
            meeting_popup_min: 0,
            quiet_start: "22:00".into(),
            quiet_end: "08:00".into(),
            client_id: "3d7688c6-f449-4d04-8b0d-57d94818e922".into(),
            tenant: "common".into(),
            active_workspace: "personal".into(),
            active_connection: None,
            notification_permission: "not_requested".into(),
            focus_until: None,
            ai: AiSettings::default(),
            meetings: Default::default(),
            menu_bar: Default::default(),
            mail_signature: String::new(),
            working_hours: Default::default(),
            workflows: false,
        }
    }
}

/// What a Claude run is for; each purpose can be routed to its own profile and model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    MailDraft,
    ChatDraft,
    Summary,
    Automation,
    Plugin,
    /// Notes and summaries from meeting transcripts.
    Meeting,
}
/// An empty route uses the default profile.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Route {
    pub profile: Option<String>,
    pub model: Option<String>,
}

/// `settings.ai`. `default_profile` stays `None` until the user chooses one, so no
/// provider receives message text without an explicit choice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AiSettings {
    pub default_profile: Option<String>,
    pub routes: std::collections::BTreeMap<Purpose, Route>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub id: String,
    pub kind: String,
    pub connection_id: Option<String>,
    pub workspace_id: Option<String>,
    pub source: String,
    pub revision: String,
    pub updated_at: i64,
    pub data: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: String,
    pub workspace_id: Option<String>,
    pub connection_id: Option<String>,
    pub kind: String,
    pub key: String,
    pub state: String,
    pub due_at: i64,
    pub lease_until: Option<i64>,
    pub attempts: i64,
    pub policy: Value,
    pub payload: Value,
    pub result: Option<String>,
    /// The Claude error class of the last failure of an AI job (`needs_login`, `needs_choice`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_class: Option<String>,
    /// The machine-readable code of the last failure (`conflict`, `needs_login`, ...).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub revision: i64,
    pub workspaces: Vec<Workspace>,
    pub settings: Settings,
    pub connection: Option<Connection>,
    pub records: Vec<Record>,
    pub jobs: Vec<Job>,
    pub available: bool,
    /// The resolved meetings folder (Settings › Meetings). Filled by `Core` for the window's
    /// snapshot; `None` elsewhere, and when Connect can't find the home folder.
    pub meetings_root: Option<super::meetings::model::MeetingsRoot>,
    /// Every note template: the built-ins (with the person's changes) and the person's own and
    /// skills. Filled by `Core` for the window's snapshot; empty elsewhere.
    pub note_templates: Vec<super::meetings::templates::Template>,
    /// The active account's `meetings-watch` cursor (`watchedAt`, `waiting`, `gaps`): what the
    /// Meetings page's catch-up line shows. Filled by `Core` for the window's snapshot.
    pub meetings_watch: Option<super::meetings::watch::Watch>,
    /// The Connect features plugins turn on (`plugins::features`), ids only. Filled by `Core` for
    /// the window's snapshot; empty elsewhere.
    pub features: Vec<String>,
    /// What the meeting recorder does (`crate::recording`); `{"state": "idle"}` while recording is
    /// off. Filled by `Core` for the window's snapshot.
    pub recorder: crate::recording::RecorderState,
    /// This hour's meaning judgments (Settings › Automations), left out when there are none.
    /// Filled by `Core` for the window's snapshot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meaning_use: Option<MeaningUse>,
    /// The task provider's open tasks (`Core::provider_view`), or null. Filled by `Core` for the
    /// window's snapshot; never part of `records`.
    pub task_provider: Value,
}

/// How many (flow, message) meaning judgments this clock hour made, of the fixed cap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeaningUse {
    pub used: usize,
    pub cap: usize,
}

pub fn required<'a>(data: &'a Value, key: &str, max: usize) -> Result<&'a str> {
    let v = data[key].as_str().unwrap_or("").trim();
    if v.is_empty() || v.chars().count() > max || v.contains('\0') {
        return Err(WorkspaceError::new(
            "validation",
            format!("Enter a valid {key} (up to {max} characters)."),
        ));
    }
    Ok(v)
}
pub fn now() -> i64 {
    #[cfg(test)]
    if let Some(at) = PINNED_NOW.with(|p| p.get()) {
        return at;
    }
    chrono::Utc::now().timestamp()
}

#[cfg(test)]
thread_local! {
    /// Test clock: `Some(t)` makes [`now`] answer `t` on this thread. Set it with [`pin_now`].
    static PINNED_NOW: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// Stops [`now`] at `at` on this thread until the guard drops. A `#[tokio::test]` runs the jobs
/// it drives on its own thread, so they see the pinned time; `spawn_blocking` work does not.
#[cfg(test)]
#[must_use]
pub(crate) fn pin_now(at: i64) -> PinnedNow {
    PINNED_NOW.with(|p| p.set(Some(at)));
    PinnedNow
}

#[cfg(test)]
pub(crate) struct PinnedNow;

#[cfg(test)]
impl Drop for PinnedNow {
    fn drop(&mut self) {
        PINNED_NOW.with(|p| p.set(None));
    }
}
pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
