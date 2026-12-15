//! Set up recording and Settings › Recording (spec §9, §10, §12): what the window asks native
//! through `workspace_request`.
//!
//! - `recording_setup_status`: this computer (system, whether it can record), the permissions
//!   with their fixes, the speech models and a download's progress, and whether it is
//!   live-capable.
//! - `recording_model_download {id}`: a download in the background (one per model), resumed from
//!   its `.part` and SHA-256-checked by `speech::models`; the status reports its progress.
//! - `recording_model_remove {id}`: also after the plugin is removed (the feature is off then).
//! - `recording_permission_request {id}`: the system's prompt, or its settings page.
//! - `recording_test`: the probe of `live` on its built-in clip; saves `liveCapable`.
//! - `recording_settings_save {…}`: `settings.meetings.recording`, field by field.
//! - `recording_act {action, meetingId?, on?}`: the top bar's and the tray's Record, Join &
//!   record, Stop, Cancel and Mute.
//!
//! Everything but the status and a model's removal is refused while the feature is off. Answers
//! carry text and numbers only: no audio and no audio paths.
use super::permissions::{self, Permission};
use super::speech::models::{self, State};
use super::{RecorderState, RecordingSettings};
use crate::workspace::models::{Request, Result, WorkspaceError};
use crate::workspace::Core;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// What setup asks of this computer. Tests use [`fake::FakeSystem`], which never shows a prompt.
pub trait System: Send + Sync {
    /// Teams' audio can be recorded here (macOS 14.2+, Windows).
    fn supported(&self) -> bool;
    fn report(&self) -> Vec<Permission>;
    fn request(&self, id: &str) -> std::result::Result<(), String>;
}

#[cfg_attr(test, allow(dead_code))]
struct RealSystem;

impl System for RealSystem {
    fn supported(&self) -> bool {
        permissions::taps_supported()
    }
    fn report(&self) -> Vec<Permission> {
        permissions::report()
    }
    fn request(&self, id: &str) -> std::result::Result<(), String> {
        permissions::request(id)
    }
}

/// The system setup talks to: the real one, or in tests the fake.
pub(crate) fn system() -> &'static dyn System {
    #[cfg(test)]
    {
        &fake::SYSTEM
    }
    #[cfg(not(test))]
    {
        &RealSystem
    }
}

pub const PLATFORM: &str = if cfg!(target_os = "macos") {
    "macos"
} else if cfg!(windows) {
    "windows"
} else {
    "other"
};

/// A model's download in the background.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    pub done: u64,
    pub total: u64,
    pub running: bool,
    pub error: Option<String>,
}

static DOWNLOADS: Mutex<BTreeMap<&'static str, Download>> = Mutex::new(BTreeMap::new());

fn downloads() -> std::sync::MutexGuard<'static, BTreeMap<&'static str, Download>> {
    DOWNLOADS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn off() -> WorkspaceError {
    WorkspaceError::new(
        "recording_off",
        "Meeting recording is off. Install Meeting Recorder in Settings › Plugins to turn it on.",
    )
}

/// The speech models' folder in Connect's data folder.
fn models_dir(core: &Core) -> PathBuf {
    models::models_dir(&core.paths.data)
}

/// The read-style operations (no revision fence): the status, a download, a removal, a
/// permission request and the recorder's actions. `on`: the feature is active.
pub fn request(core: &std::sync::Arc<Core>, req: &Request, on: bool) -> Result<Value> {
    use crate::workspace::models::Operation as Op;
    let id = req.data["id"].as_str().unwrap_or_default();
    match req.op {
        Op::RecordingSetupStatus => {
            let settings = core.repo()?.settings()?.meetings.recording;
            Ok(status(system(), &models_dir(core), &settings))
        }
        Op::RecordingModelRemove => remove(core, id),
        // Stop and Cancel go through with the feature off: a part still recording closes.
        Op::RecordingAct if on || stops(&req.data) => {
            let recorder = core.recorder().ok_or_else(|| {
                WorkspaceError::new("recording_off", "Meeting recording isn't ready yet.")
            })?;
            if req.data["action"] == "join_record" {
                if let Some(id) = req.data["meetingId"].as_str() {
                    joinable(core, req, id)?;
                }
            }
            act(core, &recorder, &req.data)
        }
        _ if !on => Err(off()),
        Op::RecordingModelDownload => download(core, id),
        Op::RecordingPermissionRequest => request_permission(system(), id),
        _ => Err(WorkspaceError::new(
            "validation",
            "Not a recording operation.",
        )),
    }
}

/// `recording_setup_status`.
pub fn status(sys: &dyn System, dir: &Path, settings: &RecordingSettings) -> Value {
    let supported = sys.supported();
    let note = match (supported, PLATFORM) {
        (true, _) => None,
        (false, "macos") => Some("Recording needs macOS 14.2 or later."),
        (false, "windows") => Some("Recording needs Windows 10 version 2004 or later."),
        _ => Some("Recording needs macOS or Windows."),
    };
    let running = downloads().clone();
    let models: Vec<Value> = models::status(dir)
        .into_iter()
        .filter_map(|(id, state)| {
            let m = models::find(id)?;
            let have = match state {
                State::Ready => m.bytes,
                State::Partial { bytes } => bytes,
                State::Missing => 0,
            };
            Some(json!({
                "id": id,
                "credit": m.credit,
                "license": m.license,
                "bytes": m.bytes,
                "have": have,
                "state": state,
                "download": running.get(id),
            }))
        })
        .collect();
    json!({
        "platform": PLATFORM,
        "supported": supported,
        "note": note,
        "permissions": sys.report(),
        "models": models,
        "liveCapable": settings.live_capable,
    })
}

/// How a download fetches: the real one, or in tests a fake that reports halfway then done.
#[cfg(not(test))]
async fn fetch(dir: PathBuf, id: &'static str) -> Result<()> {
    models::download(&dir, id, move |done, total| {
        let mut d = downloads();
        let e = d.entry(id).or_default();
        e.done = done;
        e.total = total;
    })
    .await
    .map(|_| ())
}

#[cfg(test)]
async fn fetch(_dir: PathBuf, id: &'static str) -> Result<()> {
    let total = models::find(id).map_or(0, |m| m.bytes);
    downloads().entry(id).or_default().done = total / 2;
    if fake::SYSTEM
        .fail_download
        .load(std::sync::atomic::Ordering::SeqCst)
    {
        return Err(WorkspaceError::new(
            "download_failed",
            "The download stopped.",
        ));
    }
    downloads().entry(id).or_default().done = total;
    Ok(())
}

/// `recording_model_download {id}`: starts the download unless it runs; answers at once.
pub fn download(core: &std::sync::Arc<Core>, id: &str) -> Result<Value> {
    let m = models::find(id)
        .ok_or_else(|| WorkspaceError::new("validation", "Choose a speech model."))?;
    {
        let mut d = downloads();
        let e = d.entry(m.id).or_default();
        if e.running {
            return Ok(json!({"started": false}));
        }
        *e = Download {
            done: 0,
            total: m.bytes,
            running: true,
            error: None,
        };
    }
    let dir = models_dir(core);
    let id = m.id;
    let core = std::sync::Arc::downgrade(core);
    tauri::async_runtime::spawn(async move {
        let result = fetch(dir, id).await;
        {
            let mut d = downloads();
            let e = d.entry(id).or_default();
            e.running = false;
            e.error = result.err().map(|e| e.message);
        }
        if let Some(core) = core.upgrade() {
            core.emit("workspace:changed");
        }
    });
    Ok(json!({"started": true}))
}

/// `recording_model_remove {id}`: refused while it downloads.
pub fn remove(core: &Core, id: &str) -> Result<Value> {
    let m = models::find(id)
        .ok_or_else(|| WorkspaceError::new("validation", "Choose a speech model."))?;
    if downloads().get(m.id).is_some_and(|d| d.running) {
        return Err(WorkspaceError::new(
            "validation",
            "The model is downloading. Wait for it, then remove it.",
        ));
    }
    models::remove(&models_dir(core), m.id)?;
    downloads().remove(m.id);
    Ok(json!({"removed": true}))
}

/// `recording_permission_request {id}`: asks, then answers the permissions as they are now.
pub fn request_permission(sys: &dyn System, id: &str) -> Result<Value> {
    if !permissions::IDS.contains(&id) {
        return Err(WorkspaceError::new("validation", "Choose a permission."));
    }
    sys.request(id)
        .map_err(|e| WorkspaceError::new("permission_failed", e))?;
    Ok(json!({"permissions": sys.report()}))
}

/// The Try it's measure: `(text, rtf, liveCapable, liveMic)` of the probe on its built-in clip.
pub fn probe(engine: &mut dyn super::speech::Engine) -> Result<Measured> {
    let rtf = super::live::probe(engine)?;
    // The recorder's own rule ([`super::live::LivePolicy::decide`]), so Try it and the live pass agree.
    let capable = super::live::APPLE_SILICON || engine.gpu() || rtf <= super::live::CAPABLE_RTF;
    let mic = engine.gpu() || rtf <= super::live::MIC_RTF;
    Ok((String::new(), rtf, capable, mic))
}

/// The last Try it's measurement by operation id: a retry of the same write after a sync moved
/// the revision saves it without measuring again.
static LAST_TEST: Mutex<Option<(String, Measured)>> = Mutex::new(None);

/// Try it's answer: the text heard, the real-time factor, whether it keeps up live and whether
/// live decodes the mic too.
type Measured = (String, f32, bool, bool);

/// `recording_test`, before the mutation lock: loads the speech model and runs the probe off the
/// async runtime (a few seconds). `operation_id`: the write's id, whose retry reuses the result.
pub async fn test_now(core: &Core, operation_id: Option<&str>) -> Result<Measured> {
    if let Some(id) = operation_id {
        if let Some((_, out)) = lock_last_test().as_ref().filter(|(op, _)| op == id) {
            return Ok(out.clone());
        }
    }
    // The speed test would compete with a call's own transcription.
    if matches!(
        core.recorder().map(|r| r.state()),
        Some(RecorderState::Recording { .. })
    ) {
        return Err(WorkspaceError::new(
            "recording_busy",
            "Try it runs when no call is being recorded.",
        ));
    }
    let dir = models_dir(core);
    let out = tauri::async_runtime::spawn_blocking(move || {
        #[cfg(test)]
        {
            let _ = dir;
            let mut engine = super::speech::fake::FakeEngine::default();
            probe(&mut engine)
        }
        #[cfg(not(test))]
        {
            let mut t = super::speech::Transcriber::nemo(&dir);
            probe(t.engine()?)
        }
    })
    .await
    .map_err(|e| WorkspaceError::new("speech_failed", format!("The test stopped: {e}")))??;
    if let Some(id) = operation_id {
        *lock_last_test() = Some((id.to_string(), out.clone()));
    }
    Ok(out)
}

fn lock_last_test() -> std::sync::MutexGuard<'static, Option<(String, Measured)>> {
    LAST_TEST.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The recording settings with `data`'s fields laid over them; unknown fields and values are
/// refused with the field's name.
pub fn apply(current: &RecordingSettings, data: &Value) -> Result<RecordingSettings> {
    let fields = data.as_object().ok_or_else(|| {
        WorkspaceError::new("validation", "Send the recording settings as an object.")
    })?;
    let mut next = serde_json::to_value(current).unwrap_or_default();
    for (key, v) in fields {
        // What the probe found is the probe's to write.
        if next.get(key).is_none() || key == "liveCapable" || key == "liveMic" {
            return Err(field(key, "This isn't a recording setting."));
        }
        let ok = match key.as_str() {
            "calendar" => matches!(v.as_str(), Some("ask" | "always" | "manual")),
            "otherCalls" => matches!(v.as_str(), Some("ask" | "manual")),
            "live" => matches!(v.as_str(), Some("adaptive" | "during" | "after")),
            "both" => matches!(v.as_str(), Some("combined" | "teamsFirst" | "ask")),
            "waitTeamsMin" => matches!(v.as_i64(), Some(0 | 5 | 15 | 30)),
            _ => v.is_boolean(),
        };
        if !ok {
            return Err(field(key, "Choose one of the listed values."));
        }
        next[key] = v.clone();
    }
    serde_json::from_value(next).map_err(|_| field("recording", "Choose one of the listed values."))
}

fn field(key: &str, message: &str) -> WorkspaceError {
    let mut e = WorkspaceError::new("validation", message);
    e.field = Some(format!("meetings.recording.{key}"));
    e
}

/// `recording_settings_save {…}`: a mutation (operation id and revision, like the other
/// settings).
pub fn settings_save(core: &Core, on: bool, data: &Value) -> Result<Value> {
    if !on {
        return Err(off());
    }
    let mut r = core.repo()?;
    let mut s = r.settings()?;
    s.meetings.recording = apply(&s.meetings.recording, data)?;
    r.settings_update(&s)?;
    Ok(json!({"saved": true}))
}

/// `recording_test`'s write, inside the mutation: saves `liveCapable` and `liveMic` and answers
/// `{text, rtf, liveCapable}`.
pub fn save_test(core: &Core, on: bool, (text, rtf, capable, mic): Measured) -> Result<Value> {
    if !on {
        return Err(off());
    }
    let mut r = core.repo()?;
    let mut s = r.settings()?;
    s.meetings.recording.live_capable = Some(capable);
    s.meetings.recording.live_mic = Some(mic);
    r.settings_update(&s)?;
    Ok(
        json!({"text": text, "rtf": (f64::from(rtf) * 1000.0).round() / 1000.0, "liveCapable": capable}),
    )
}

/// `recording_act {action, meetingId?, asNew?, on?}` on `recorder`: `{recorder}`, with `choose`
/// when Record (`record`, `record_any`) couldn't tell what is being recorded and started nothing;
/// the person's pick comes back as `meetingId` or `asNew`.
pub fn act(core: &Core, recorder: &super::Recorder, data: &Value) -> Result<Value> {
    let meeting = data["meetingId"].as_str().map(String::from);
    let action = data["action"].as_str().unwrap_or_default();
    match action {
        "record" | "record_any" => {
            let into = match (meeting, data["asNew"].as_bool() == Some(true)) {
                (Some(id), _) => super::RecordInto::Meeting(id),
                (None, true) => super::RecordInto::NewCall,
                (None, false) => super::RecordInto::Pick,
            };
            // Connect can't tell what this is: nothing started, the person picks.
            if let Some(choose) = recorder.record_pick(action == "record_any", into)? {
                return Ok(json!({"recorder": recorder.state(), "choose": choose}));
            }
        }
        "join_record" => {
            let id =
                meeting.ok_or_else(|| WorkspaceError::new("validation", "Choose a meeting."))?;
            join_then_arm(
                || recorder.check_ready(),
                join_url(core, &id),
                crate::workspace::graph::open_url,
                || recorder.join_record(id.clone()),
            )?;
        }
        "stop" => recorder.stop(),
        "cancel" => recorder.cancel(),
        "mute" => recorder.set_manual_mute(data["on"].as_bool().unwrap_or(false)),
        _ => return Err(WorkspaceError::new("validation", "Choose what to do.")),
    }
    Ok(json!({"recorder": recorder.state()}))
}

/// Whether recorder action `data` only ends something (Stop, Cancel): allowed with the feature
/// off.
pub fn stops(data: &Value) -> bool {
    matches!(data["action"].as_str(), Some("stop" | "cancel"))
}

/// Join & record's order, as the meeting popup's: the recorder must be able to arm, then Teams
/// opens, then the recording arms. Teams that doesn't open arms nothing.
fn join_then_arm(
    ready: impl FnOnce() -> Result<()>,
    url: Option<String>,
    open: impl FnOnce(&str) -> Result<()>,
    arm: impl FnOnce() -> Result<()>,
) -> Result<()> {
    ready()?;
    if let Some(url) = url {
        open(&url)?;
    }
    arm()
}

/// The window's Join & record joins only a calendar meeting the request's workspace shows, as
/// Join does (`open_source`): from the workspace's connection and a selected calendar.
fn joinable(core: &Core, req: &Request, id: &str) -> Result<()> {
    let (w, c) = core.active_workspace(req, true)?;
    let c = c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
    let event = core.repo()?.record("event", id, Some(&c.id), None)?;
    if !crate::workspace::repository::record_selected(&event, &w) {
        return Err(WorkspaceError::new(
            "permission_required",
            "This source is not selected.",
        ));
    }
    Ok(())
}

/// The Teams link of calendar meeting `id`, when it has one.
fn join_url(core: &Core, id: &str) -> Option<String> {
    let r = core.repo().ok()?;
    let rec = r
        .records_of_kind("event")
        .ok()?
        .into_iter()
        .find(|x| x.id == id)?;
    rec.data["joinUrl"]
        .as_str()
        .filter(|u| {
            u.starts_with("https://teams.microsoft.com/")
                || u.starts_with("https://teams.live.com/")
        })
        .map(String::from)
}

#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::sync::atomic::AtomicBool;

    /// Answers like a Mac where the mic is allowed, Teams' audio unconfirmed and Accessibility
    /// off; records each request and never shows a prompt.
    pub struct FakeSystem {
        pub requests: Mutex<Vec<String>>,
        pub fail_download: AtomicBool,
    }

    pub static SYSTEM: FakeSystem = FakeSystem {
        requests: Mutex::new(Vec::new()),
        fail_download: AtomicBool::new(false),
    };

    impl System for FakeSystem {
        fn supported(&self) -> bool {
            true
        }
        fn report(&self) -> Vec<Permission> {
            vec![
                Permission {
                    id: "microphone",
                    state: "granted",
                    fix: None,
                },
                Permission {
                    id: "system_audio",
                    state: "unknown",
                    fix: Some("Connect checks it when you set up recording.".into()),
                },
                Permission {
                    id: "accessibility",
                    state: "denied",
                    fix: Some("Turn on CodeMie Connect in System Settings › Privacy & Security › Accessibility.".into()),
                },
            ]
        }
        fn request(&self, id: &str) -> std::result::Result<(), String> {
            self.requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(id.into());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::models::Operation;
    use crate::workspace::test_core;
    use std::sync::Arc;

    fn mutation(core: &Core, op: Operation, data: Value) -> Request {
        let mut r = request(op, data);
        r.operation_id = Some(uuid::Uuid::new_v4().to_string());
        r.expected_revision = Some(core.repo().unwrap().revision().unwrap());
        r
    }

    fn ready() -> Vec<crate::ai::profiles::AiProfile> {
        Vec::new()
    }

    fn request(op: Operation, data: Value) -> Request {
        Request {
            op,
            workspace_id: Some("personal".into()),
            expected_revision: None,
            operation_id: None,
            data,
        }
    }

    #[test]
    fn status_reports_permissions_models_and_live_capable_without_asking() {
        let dir = tempfile::tempdir().unwrap();
        let asked = fake::SYSTEM.requests.lock().unwrap().len();
        let s = status(&fake::SYSTEM, dir.path(), &RecordingSettings::default());
        assert_eq!(s["supported"], true);
        assert_eq!(s["liveCapable"], Value::Null, "not probed yet");
        let perms: Vec<_> = s["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].clone())
            .collect();
        assert_eq!(
            perms,
            [
                json!("microphone"),
                json!("system_audio"),
                json!("accessibility")
            ]
        );
        // System Audio Recording isn't presented as granted until sound is heard.
        assert_eq!(s["permissions"][1]["state"], "unknown");
        assert_eq!(s["models"][0]["id"], models::PARAKEET);
        assert_eq!(s["models"][0]["state"]["state"], "missing");
        assert!(s.to_string().find(".wav").is_none(), "no audio paths");
        assert_eq!(
            fake::SYSTEM.requests.lock().unwrap().len(),
            asked,
            "status asks nothing"
        );
        // A download stopped part way resumes: its bytes show.
        let m = models::find(models::SORTFORMER).unwrap();
        std::fs::write(dir.path().join(format!("{}.part", m.file)), vec![0u8; 1000]).unwrap();
        let s = status(&fake::SYSTEM, dir.path(), &RecordingSettings::default());
        assert_eq!(s["models"][1]["have"], 1000);
        // Other tests' downloads run beside this one: the fixture shows none.
        let mut fixture = status(
            &fake::SYSTEM,
            tempfile::tempdir().unwrap().path(),
            &RecordingSettings::default(),
        );
        for m in fixture["models"].as_array_mut().unwrap() {
            m["download"] = Value::Null;
        }
        fixture["platform"] = json!("macos");
        crate::plugins::testkit::contract_fixture("recording-setup-status.json", &fixture);
    }

    #[test]
    fn permission_request_goes_to_the_system_and_answers_the_report() {
        let out = request_permission(&fake::SYSTEM, "accessibility").unwrap();
        assert_eq!(out["permissions"].as_array().unwrap().len(), 3);
        assert!(fake::SYSTEM
            .requests
            .lock()
            .unwrap()
            .contains(&"accessibility".to_string()));
        assert_eq!(
            request_permission(&fake::SYSTEM, "camera")
                .unwrap_err()
                .code,
            "validation"
        );
    }

    #[test]
    fn settings_apply_checks_each_field() {
        let s = apply(
            &RecordingSettings::default(),
            &json!({"calendar": "always", "waitTeamsMin": 30, "readNames": false}),
        )
        .unwrap();
        assert_eq!(s.calendar, super::super::settings::When::Always);
        assert_eq!(s.wait_teams_min, 30);
        assert!(!s.read_names);
        let e = apply(&s, &json!({"otherCalls": "always"})).unwrap_err();
        assert_eq!(e.field.as_deref(), Some("meetings.recording.otherCalls"));
        assert!(apply(&s, &json!({"waitTeamsMin": 7})).is_err());
        assert!(
            apply(&s, &json!({"liveCapable": true})).is_err(),
            "set by the test only"
        );
        assert!(apply(&s, &json!({"teleport": true})).is_err());
        assert!(
            apply(&s, &json!({"languages": ["en", "uk"]})).is_err(),
            "no language setting yet"
        );
    }

    /// The `recording` feature, on while its flag is.
    struct Feature(Arc<std::sync::atomic::AtomicBool>);

    impl crate::workspace::plugin_data::PluginCaller for Feature {
        fn call_plugin(
            &self,
            _plugin: &str,
            _command: &str,
            _args: Value,
        ) -> futures_util::future::BoxFuture<'static, std::result::Result<Value, String>> {
            Box::pin(async { Err("not_found".into()) })
        }

        fn features(&self) -> std::collections::BTreeSet<String> {
            if self.0.load(std::sync::atomic::Ordering::SeqCst) {
                ["recording".to_string()].into()
            } else {
                Default::default()
            }
        }
    }

    /// B-I1: with the feature off, Stop and Cancel still reach the recorder (a part that was
    /// recording as it turned off); nothing else does.
    #[tokio::test]
    async fn stop_and_cancel_go_through_while_off() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
        core.set_plugin_caller(Arc::new(Feature(on.clone())));
        let recorder = super::super::Recorder::new(core.clone());
        core.set_recorder(&recorder);
        let act = |action: &str| request(Operation::RecordingAct, json!({"action": action}));
        recorder.call_started(chrono::Utc::now().timestamp());
        core.request(act("record")).await.unwrap();
        assert!(recorder.recording());
        on.store(false, std::sync::atomic::Ordering::SeqCst);
        core.plugins_changed();
        for action in ["record", "mute"] {
            let e = core.request(act(action)).await.unwrap_err();
            assert_eq!(e.code, "recording_off", "{action}");
        }
        assert!(recorder.recording());
        let out = core.request(act("stop")).await.unwrap();
        assert!(!recorder.recording());
        assert_eq!(out["recorder"]["state"], "idle");
        core.request(act("cancel")).await.unwrap();
    }

    #[tokio::test]
    async fn ops_save_settings_and_live_capable_through_mutations_and_refuse_while_off() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        // Off: refused, and no download starts.
        for op in [
            Operation::RecordingTest,
            Operation::RecordingSettingsSave,
            Operation::RecordingModelDownload,
            Operation::RecordingPermissionRequest,
            Operation::RecordingAct,
        ] {
            let e = core
                .request(mutation(&core, op, json!({"id": models::PARAKEET})))
                .await
                .unwrap_err();
            assert_eq!(e.code, "recording_off");
        }
        // The status and a model's removal work while off (the plugin was removed).
        let s = core
            .request(request(Operation::RecordingSetupStatus, json!({})))
            .await
            .unwrap();
        assert_eq!(s["platform"], PLATFORM);
        core.request(request(
            Operation::RecordingModelRemove,
            json!({"id": models::SORTFORMER}),
        ))
        .await
        .unwrap();
        // On (the gate as Core asks it): the settings save and the test saves live-capable.
        let saved = settings_save(&core, true, &json!({"keepAudio": true})).unwrap();
        assert_eq!(saved["saved"], true);
        let settings = core.repo().unwrap().settings().unwrap().meetings.recording;
        assert!(settings.keep_audio);
        let measured = test_now(&core, None).await.unwrap();
        let out = save_test(&core, true, measured).unwrap();
        assert_eq!(out["liveCapable"], true);
        assert!(out["rtf"].as_f64().unwrap() <= f64::from(super::super::live::CAPABLE_RTF));
        let saved = core.repo().unwrap().settings().unwrap().meetings.recording;
        assert_eq!(saved.live_capable, Some(true));
        assert_eq!(saved.live_mic, Some(true), "fast enough for the mic too");
    }

    /// Try it answers the recorder's own rule for the mic: live on a GPU, or at most `MIC_RTF`.
    #[test]
    fn try_it_says_whether_live_decodes_the_mic_too() {
        use super::super::speech::fake::FakeEngine;
        let mic = |mut engine: FakeEngine| probe(&mut engine).unwrap().3;
        assert!(mic(FakeEngine {
            gpu: true,
            rtf: 0.1,
            ..FakeEngine::default()
        }));
        assert!(mic(FakeEngine::default()));
        assert!(!mic(FakeEngine {
            rtf: 0.1,
            ..FakeEngine::default()
        }));
    }

    /// The window can't set what the probe measures.
    #[test]
    fn the_window_cannot_save_what_the_probe_found() {
        let probed = RecordingSettings {
            live_capable: Some(true),
            live_mic: Some(true),
            ..RecordingSettings::default()
        };
        for key in ["liveCapable", "liveMic"] {
            let e = apply(&probed, &json!({ key: false })).unwrap_err();
            assert_eq!(
                e.field.as_deref(),
                Some(&*format!("meetings.recording.{key}"))
            );
        }
    }

    /// Turns meeting recording on, as Meeting Recorder does.
    struct RecordingOn;
    impl crate::workspace::plugin_data::PluginCaller for RecordingOn {
        fn call_plugin(
            &self,
            _: &str,
            _: &str,
            _: Value,
        ) -> futures_util::future::BoxFuture<'static, std::result::Result<Value, String>> {
            Box::pin(async { Err("no plugins here".to_string()) })
        }
        fn features(&self) -> std::collections::BTreeSet<String> {
            ["recording".to_string()].into()
        }
    }

    #[tokio::test]
    async fn a_sync_during_try_it_still_saves_the_result() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        core.set_plugin_caller(Arc::new(RecordingOn));
        let sent = core.repo().unwrap().revision().unwrap();
        let op = uuid::Uuid::new_v4().to_string();
        let try_it = |revision: i64| Request {
            expected_revision: Some(revision),
            operation_id: Some(op.clone()),
            ..request(Operation::RecordingTest, json!({}))
        };
        // A sync writes while the probe runs: the revision moves past the one Try it was sent on.
        core.request(mutation(
            &core,
            Operation::RecordingSettingsSave,
            json!({"keepAudio": true}),
        ))
        .await
        .unwrap();
        assert_eq!(
            core.request(try_it(sent)).await.unwrap_err().code,
            "stale_view"
        );
        // The window sends the same write again on the new revision: saved, not measured again.
        let now = core.repo().unwrap().revision().unwrap();
        let out = core.request(try_it(now)).await.unwrap();
        assert_eq!(out["liveCapable"], true);
        let saved = core.repo().unwrap().settings().unwrap().meetings.recording;
        assert_eq!(saved.live_capable, Some(true));
        assert!(saved.keep_audio, "the sync's own write stays");
        assert!(lock_last_test().as_ref().is_some_and(|(id, _)| *id == op));
    }

    /// `recording_act {action: "record_any"}` (Record now): with no call on, a part records at
    /// once into a new meeting titled "Call · HH:MM".
    #[tokio::test]
    async fn act_record_any_starts_a_part() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        core.set_plugin_caller(Arc::new(RecordingOn));
        let recorder = super::super::Recorder::new(core.clone());
        core.set_recorder(&recorder);
        let out = core
            .request(request(
                Operation::RecordingAct,
                json!({"action": "record_any"}),
            ))
            .await
            .unwrap();
        assert_eq!(out["recorder"]["state"], "recording");
        assert!(recorder.recording());
        let id = out["recorder"]["meetingId"].as_str().unwrap().to_string();
        assert!(id.starts_with("call:"), "{id}");
        let title = core
            .repo()
            .unwrap()
            .record("meeting", &id, None, Some("personal"))
            .unwrap()
            .data["title"]
            .clone();
        assert!(title.as_str().unwrap().starts_with("Call · "), "{title}");
        recorder.stop();
    }

    /// The window's Join & record of a meeting this workspace doesn't show is refused, as Join
    /// refuses it: nothing opens and nothing arms.
    #[tokio::test]
    async fn act_join_record_of_a_meeting_not_in_the_workspace_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        core.set_plugin_caller(Arc::new(RecordingOn));
        let recorder = super::super::Recorder::new(core.clone());
        core.set_recorder(&recorder);
        let refused = core
            .request(request(
                Operation::RecordingAct,
                json!({"action": "join_record", "meetingId": "elsewhere"}),
            ))
            .await;
        assert!(refused.is_err());
        assert!(matches!(recorder.state(), RecorderState::Idle { .. }));
    }

    #[test]
    fn join_and_record_opens_teams_only_when_it_can_arm_and_arms_only_when_teams_opened() {
        let opened = std::cell::Cell::new(false);
        let armed = std::cell::Cell::new(false);
        let busy = || Err(WorkspaceError::new("recording_busy", "Recording already."));
        let url = || Some("https://teams.microsoft.com/l/meetup-join/x".to_string());
        // The recorder can't arm: Teams stays closed.
        let e = join_then_arm(
            busy,
            url(),
            |_| {
                opened.set(true);
                Ok(())
            },
            || {
                armed.set(true);
                Ok(())
            },
        );
        assert_eq!(e.unwrap_err().code, "recording_busy");
        assert!(!opened.get() && !armed.get());
        // Teams doesn't open: nothing arms.
        let e = join_then_arm(
            || Ok(()),
            url(),
            |_| Err(WorkspaceError::new("open_failed", "No browser.")),
            || {
                armed.set(true);
                Ok(())
            },
        );
        assert_eq!(e.unwrap_err().code, "open_failed");
        assert!(!armed.get());
        // Both: Teams opens, then the recording arms.
        join_then_arm(
            || Ok(()),
            url(),
            |_| {
                opened.set(true);
                Ok(())
            },
            || {
                armed.set(opened.get());
                Ok(())
            },
        )
        .unwrap();
        assert!(armed.get());
    }

    #[tokio::test]
    async fn model_download_runs_in_the_background_and_reports_progress() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        assert_eq!(download(&core, models::PARAKEET).unwrap()["started"], true);
        for _ in 0..100 {
            if !downloads().get(models::PARAKEET).is_some_and(|d| d.running) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        let s = status(&fake::SYSTEM, dir.path(), &RecordingSettings::default());
        let d = &s["models"][0]["download"];
        assert_eq!(d["running"], false);
        assert_eq!(d["done"], d["total"]);
        assert_eq!(d["error"], Value::Null);
        assert_eq!(download(&core, "nope").unwrap_err().code, "validation");
    }
}
