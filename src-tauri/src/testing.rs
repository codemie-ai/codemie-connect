//! Test doubles shared by the crate's unit tests and the tests in `tests/` (the plugin conformance
//! tests, `tests/echo_plugins.rs`), which can't see `#[cfg(test)]` items: a scripted Claude, a
//! `Core` over a temp folder, a ready Claude Code profile, and stand-ins for what plugins reach
//! outside Connect (the folder picker, the GitHub CLI). Built only for tests and with the
//! `test-support` feature, which only the crate's own dev-dependency turns on.
use crate::ai::command::{build_command, RunSpec};
use crate::ai::profiles::{AccountInfo, AiProfile, ModelChoice, ProfileKind, ProfileState};
use crate::ai::stream::{AiError, RunOutcome, Usage};
use crate::plugins::services::codemie::{Web, Wire};
use crate::plugins::services::signin::SignInSource;
use crate::plugins::services::FolderPicker;
use crate::workspace::models::Connection;
use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub use crate::ai::fake::{FakeRunner, Gate};
pub use crate::plugins::services::http::{Client as HttpClient, Recorded};
pub use crate::workspace::analytics::cli::{FakeAnalyticsCli, FakeCall};
pub use crate::workspace::models::{Operation, Record, Request};
pub use crate::workspace::Core;

/// A ready Claude Code profile on the user's own subscription.
pub fn claude_profile() -> AiProfile {
    AiProfile {
        id: "claude".into(),
        kind: ProfileKind::Native,
        label: "Claude Code · your subscription".into(),
        state: ProfileState::Ready,
        version: None,
        account: Some(AccountInfo::default()),
        models: ["", "haiku", "sonnet"]
            .iter()
            .map(|m| ModelChoice {
                id: m.to_string(),
                label: m.to_string(),
            })
            .collect(),
        default_model: None,
        message: None,
    }
}

/// A Claude answer for [`FakeRunner`] to play back.
pub fn answered(text: &str) -> RunOutcome {
    RunOutcome {
        structured: None,
        text: text.into(),
        usage: Usage {
            input_tokens: 120,
            output_tokens: 30,
            cache_read_tokens: 5,
            cache_creation_tokens: 0,
        },
        cost_usd: Some(0.012),
        duration_ms: 900,
        model: Some("claude-sonnet-4".into()),
    }
}

/// [`answered`], as the runner's script takes it.
pub fn answer(text: &str) -> Result<RunOutcome, AiError> {
    Ok(answered(text))
}

/// A `Core` over `dir` (data and private files together) with no window, Claude played back by
/// `runner`, and `profiles` as the detected AI profiles.
pub fn core(dir: &Path, runner: Arc<FakeRunner>, profiles: Vec<AiProfile>) -> Arc<Core> {
    crate::workspace::test_core(dir, runner, profiles)
}

/// The user chose `profile` as the AI profile Connect writes with (Settings → Claude).
pub fn choose_profile(core: &Core, profile: &str) {
    let mut r = core.repo().unwrap();
    let mut settings = r.settings().unwrap();
    settings.ai.default_profile = Some(profile.into());
    r.settings_update(&settings).unwrap();
}

/// What Connect keeps of `kind` (`plugin_item`, `plugin_widget`, `ai_run`, …): each record's id
/// and data.
pub fn records(core: &Core, kind: &str) -> Vec<(String, Value)> {
    core.repo()
        .and_then(|r| r.records_of_kind(kind))
        .unwrap()
        .into_iter()
        .map(|r| (r.id, r.data))
        .collect()
}

/// The arguments the Claude Code CLI would get for a run, on the [`claude_profile`].
pub fn command_args(spec: &RunSpec) -> Vec<String> {
    build_command(
        spec,
        &claude_profile(),
        Path::new("/bin/claude"),
        Path::new("/tmp/stage"),
    )
    .args
}

/// Answers the folder picker with whatever the test put in it (then nothing: the user cancelled).
#[derive(Default)]
pub struct Picked(
    pub Mutex<Option<PathBuf>>,
    pub Mutex<Vec<PathBuf>>,
    /// What the user types in the address box next.
    pub Mutex<Option<String>>,
    /// Where the user saves next: a file, or a folder that gets one with the name Connect offers.
    pub Mutex<Option<PathBuf>>,
    /// The names Connect offered for saved files.
    pub Mutex<Vec<String>>,
    /// The titles of all of them.
    pub Mutex<Vec<String>>,
    /// The next folder picker stays open until this is told.
    pub Mutex<Option<Arc<tokio::sync::Notify>>>,
);

impl Picked {
    /// The folder the user picks next.
    pub fn next(&self, folder: &Path) {
        *self.0.lock().unwrap() = Some(folder.to_path_buf());
    }

    /// The files the user picks next.
    pub fn next_files(&self, files: &[&Path]) {
        *self.1.lock().unwrap() = files.iter().map(|f| f.to_path_buf()).collect();
    }

    /// Where the user saves next.
    pub fn next_save(&self, to: &Path) {
        *self.3.lock().unwrap() = Some(to.to_path_buf());
    }

    /// The names Connect offered for saved files, in order.
    pub fn offered(&self) -> Vec<String> {
        self.4.lock().unwrap().clone()
    }

    /// The titles of all that were opened, in order.
    pub fn titles(&self) -> Vec<String> {
        self.5.lock().unwrap().clone()
    }

    /// Keeps the next folder picker open until it is told to go.
    pub fn hold(&self) -> Arc<tokio::sync::Notify> {
        let go = Arc::new(tokio::sync::Notify::new());
        *self.6.lock().unwrap() = Some(go.clone());
        go
    }
}

impl FolderPicker for Picked {
    fn pick(&self, title: String) -> BoxFuture<'static, Option<PathBuf>> {
        self.5.lock().unwrap().push(title);
        let picked = self.0.lock().unwrap().take();
        let held = self.6.lock().unwrap().take();
        Box::pin(async move {
            if let Some(go) = held {
                go.notified().await;
            }
            picked
        })
    }

    fn pick_files(
        &self,
        title: String,
        _multiple: bool,
        _exts: Vec<String>,
    ) -> BoxFuture<'static, Vec<PathBuf>> {
        self.5.lock().unwrap().push(title);
        let picked = std::mem::take(&mut *self.1.lock().unwrap());
        Box::pin(async move { picked })
    }

    fn ask_address(&self, _name: String) -> BoxFuture<'static, Option<String>> {
        let typed = self.2.lock().unwrap().take();
        Box::pin(async move { typed })
    }

    fn save_as(&self, title: String, name: String) -> BoxFuture<'static, Option<PathBuf>> {
        self.5.lock().unwrap().push(title);
        let to = self.3.lock().unwrap().take();
        let to = to.map(|to| if to.is_dir() { to.join(&name) } else { to });
        self.4.lock().unwrap().push(name);
        Box::pin(async move { to })
    }
}

/// A made-up GitHub CLI: its token, and how often it was read.
#[derive(Default)]
pub struct FakeGh {
    pub token: Mutex<Option<String>>,
    pub reads: AtomicUsize,
}

impl FakeGh {
    /// How often the CLI's token was read.
    pub fn read_count(&self) -> usize {
        self.reads.load(Ordering::SeqCst)
    }
}

impl SignInSource for FakeGh {
    fn gh_token(&self, _host: &str) -> BoxFuture<'static, Result<Option<String>, String>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        let token = self.token.lock().unwrap().clone();
        Box::pin(async move { Ok(token) })
    }
    fn installed(&self, program: &str) -> bool {
        program == "gh"
    }
}

/// A browser that only writes down what the CodeMie sign-in asked it to open, and which folders
/// the file manager was to show.
#[derive(Default)]
pub struct Opened {
    shown: Mutex<Vec<String>>,
    pub sites: Arc<Sites>,
}

/// Other sites, as CodeMie's icons reach them: names that lead where the test says, and one port of
/// this computer that plays them all.
#[derive(Default)]
pub struct Sites {
    names: Mutex<HashMap<String, VecDeque<Vec<IpAddr>>>>,
    asked: Mutex<Vec<String>>,
    port: Arc<AtomicU16>,
}

impl Sites {
    /// The port that plays the sites from now on.
    pub fn play(&self, port: u16) {
        self.port.store(port, Ordering::SeqCst);
    }

    /// Where `name` leads. Said again, it is for the lookup after that; the last one stays.
    pub fn lead(&self, name: &str, to: &[&str]) {
        let to = to.iter().map(|ip| ip.parse().unwrap()).collect();
        let mut names = self.names.lock().unwrap();
        names.entry(name.into()).or_default().push_back(to);
    }

    /// The names that were looked up, in order.
    pub fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }

    fn look_up(&self, name: String) -> std::io::Result<Vec<IpAddr>> {
        let mut names = self.names.lock().unwrap();
        let found = names.get_mut(&name).and_then(|all| match all.len() {
            0 | 1 => all.front().cloned(),
            _ => all.pop_front(),
        });
        self.asked.lock().unwrap().push(name);
        found.ok_or_else(|| std::io::ErrorKind::NotFound.into())
    }

    fn web(self: &Arc<Self>) -> Web {
        let sites = self.clone();
        Web {
            names: Arc::new(move |name| Box::pin(std::future::ready(sites.look_up(name)))),
            played_by: Some(self.port.clone()),
        }
    }
}

impl Opened {
    /// CodeMie's stand-ins: this browser and these sites, `home` as the user's folder, no preset
    /// address.
    pub fn wire(self: &Arc<Self>, home: &Path) -> Wire {
        let (opened, shown) = (self.clone(), self.clone());
        Wire {
            home: home.to_path_buf(),
            open_browser: Arc::new(move |url| {
                opened.shown.lock().unwrap().push(url.to_string());
                Ok(())
            }),
            preset: || None,
            reveal: Arc::new(move |folder| {
                shown
                    .shown
                    .lock()
                    .unwrap()
                    .push(folder.display().to_string());
                Ok(())
            }),
            web: self.sites.web(),
        }
    }

    /// The addresses, in order.
    pub fn all(&self) -> Vec<String> {
        self.shown.lock().unwrap().clone()
    }

    /// The port the last sign-in told the server to come back to.
    pub fn port(&self) -> u16 {
        let last = self.all().pop().expect("a sign-in opened the browser");
        last.rsplit('/').next().unwrap().parse().unwrap()
    }
}

/// The Microsoft account the meeting helpers sign in.
const ACCOUNT: &str = "acct";

/// A signed-in Microsoft account bound to the personal workspace, every source shown (the AI
/// profile the user chose is kept).
pub fn signed_in(core: &Core) {
    let mut r = core.repo().unwrap();
    r.save_connection(&Connection {
        id: ACCOUNT.into(),
        account_key: ACCOUNT.into(),
        display_name: "Taylor Reed".into(),
        email: "taylor@example.test".into(),
        user_id: "me-1".into(),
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
    })
    .unwrap();
    let mut s = r.settings().unwrap();
    s.active_connection = Some(ACCOUNT.into());
    r.settings_update(&s).unwrap();
    let mut w = r.workspace("personal").unwrap();
    w.connection_id = Some(ACCOUNT.into());
    w.sources = json!({"all": true});
    r.save_workspace(&w).unwrap();
}

/// A Teams meeting `id` the account synced (from `start` to `end`, RFC 3339), its transcript and
/// main notes (`notes`, Markdown) saved by Connect in `folder`: what Meetings shows, and plugins
/// read as Echo's call `call:<folder's name>`.
pub fn saved_meeting(
    core: &Core,
    id: &str,
    title: &str,
    (start, end): (&str, &str),
    folder: &Path,
    notes: &str,
) {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(
        folder.join("transcript.md"),
        "**Ann Lee:** We ship in May.\n",
    )
    .unwrap();
    std::fs::write(folder.join("notes.md"), notes).unwrap();
    let record = |kind: &str, data: Value| Record {
        id: id.into(),
        kind: kind.into(),
        connection_id: Some(ACCOUNT.into()),
        workspace_id: None,
        source: "calendar:cal-1".into(),
        revision: "v1".into(),
        updated_at: 1_795_000_000,
        data,
    };
    let mut r = core.repo().unwrap();
    r.put_record(&record(
        "event",
        json!({
            "title": title, "start": start, "end": end,
            "organizer": {"name": "Ann Lee", "address": "ann@example.test"},
            "attendees": [{"name": "Taylor Reed", "address": "taylor@example.test"}],
        }),
    ))
    .unwrap();
    r.put_record(&record("meeting", json!({
        "title": title, "start": start, "end": end, "folder": folder.display().to_string(),
        "state": "ready", "main": "meeting-notes",
        "docs": [{"id": "meeting-notes", "file": "notes.md", "name": "Meeting notes", "version": 1}],
    })))
    .unwrap();
}

/// Connect wrote meeting `id`'s main notes (`rewritten`: over earlier ones): plugins hear
/// `minutes_written`, as after a notes run.
pub fn minutes_written(core: &Core, id: &str, rewritten: bool) {
    core.tell_minutes_written(id, rewritten);
}

/// Claims and runs every due job on `core`, one at a time, as the background loop does.
pub async fn run_jobs(core: &Arc<Core>) {
    loop {
        let now = crate::workspace::models::now();
        let job = {
            let mut r = core.repo().unwrap();
            r.claim_ready(now, true).unwrap()
        };
        let Some(job) = job else { break };
        core.clone().run_claimed_job(job).await;
    }
}
