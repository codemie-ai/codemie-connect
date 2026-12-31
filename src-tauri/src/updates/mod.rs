//! Version checks for Connect and the CodeMie CLI, owned by Rust so a hidden window changes
//! nothing (spec §6.2). A wall-clock schedule checks 30 s after launch, then every 6 h, sooner
//! after a failure; the state lives in `<default folder>/updates.json`. The window reads it
//! (`updates_status`), asks for a check (`updates_check`), defers an item (`updates_defer`) and
//! hears `updates:changed`. Connect's own CLI copy moves to the newest CLI from here, never the
//! person's own.
pub mod state;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use futures_util::future::BoxFuture;
use tauri::{AppHandle, Emitter};

use crate::commands::app_updater::{is_newer_version, manifest_text, read_manifest};
use crate::error::{CmdResult, InstallerError};
use crate::workspace::models::{Result, Settings, WorkspaceError};
use crate::workspace::schedules;
use state::{next_check_at, should_notify, Deferral, UpdatesFile, UpdatesView};

/// What the window hears after every change, with an `UpdatesView`.
pub const CHANGED: &str = "updates:changed";
const FILE_NAME: &str = "updates.json";
/// The schedule looks at the wall clock at least this often (seconds).
const TICK: i64 = 60;
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Whether something runs that the CLI copy must not move under: a CodeMie operation in the
/// window (setup, an install) or Connect's own update.
pub type Busy = Arc<dyn Fn() -> bool + Send + Sync>;
/// Installs this version of Connect's own CLI copy; answers the version that runs then.
pub type Install = Arc<dyn Fn(String) -> BoxFuture<'static, CmdResult<String>> + Send + Sync>;
/// Tells the person about `(key, version)`; answers whether anyone was told.
pub type Notify = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;
/// The client for the checks, or why there is none.
pub type Http = std::result::Result<reqwest::Client, String>;
/// The Team ID that signed the running app, `None` for an unsigned build (`codesign`, so slow).
pub type Team = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// What the service needs from the app; tests set every field.
pub struct UpdateDeps {
    pub busy: Busy,
    pub install: Install,
    pub notify: Notify,
    /// Connect's release manifest.
    pub manifest_url: String,
    /// The CLI's latest version on npm.
    pub registry_url: String,
    pub http: Http,
    /// `AppState.existing_cli_detected`: the person's own CLI, which Connect never installs over.
    pub own_cli: bool,
    /// The gateway's minimum supported CLI version (`config/cli-floor.json`, read once per
    /// launch). A runtime below it cannot make a single API call, so the schedule heals it even
    /// when the person has an own CLI; `own` still suppresses routine version-chasing for a
    /// working setup. Empty or unparseable leaves the floor branch inert.
    pub min_cli: String,
    /// Prints the version of the CLI on PATH (`codemie --version`).
    pub version_cmd: String,
    /// Read once per launch: whether this copy can install a release of itself.
    pub team: Team,
}

/// The client for the checks: 10 s to connect, 30 s for the whole answer. One that can't be built
/// is an error every check reports, never a client without those limits.
pub fn http_client() -> Http {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| {
            log::error!("update checks have no HTTP client: {e}");
            format!("Connect couldn't set up its network client ({e}).")
        })
}

/// Unix seconds.
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The update service, managed by Tauri. Cheap to clone.
#[derive(Clone)]
pub struct Updates(Arc<Inner>);

struct Inner {
    /// `None` only in unit tests, which have no window to tell.
    app: Option<AppHandle>,
    path: PathBuf,
    started_at: i64,
    deps: UpdateDeps,
    /// `deps.team`'s answer, once read.
    team: std::sync::OnceLock<Option<String>>,
    /// The schedule installs Connect's CLI copy; `install_if_due` is its one writer.
    cli_installing: AtomicBool,
    state: Mutex<State>,
    /// How many rounds have ended; a caller waits for the one that covers its request.
    ended: tokio::sync::watch::Sender<u64>,
    /// What `updates:changed` carried; tests have no window to hear it.
    #[cfg(test)]
    events: Mutex<Vec<UpdatesView>>,
}

#[derive(Default)]
struct State {
    file: UpdatesFile,
    checking: bool,
    /// A round runs: a check and the CLI install it found, or only an install a busy CodeMie
    /// held back.
    running: bool,
    /// Asked for while a round ran: one more after it, which checks when any asker wanted that.
    again: Option<bool>,
    /// Rounds started so far.
    started: u64,
    /// The version Connect's own CLI copy moves to once nothing CodeMie runs; at most once per
    /// check, or at every tick while it is installed and only its switch waits (Windows).
    install: Option<String>,
    /// The version whose switch waits, while `file.cli.waiting` says why.
    waiting: Option<String>,
}

impl Updates {
    /// Opens the state in `default_root` and, outside the smoke runs, starts the schedule.
    pub fn start(app: &AppHandle, default_root: &Path, deps: UpdateDeps) -> Self {
        let updates = Self::open(Some(app.clone()), default_root, deps, now(), APP_VERSION);
        // `codesign` reads the team off the async runtime, long before the window asks.
        let team = updates.clone();
        tauri::async_runtime::spawn_blocking(move || {
            team.team();
        });
        let smoke = crate::commands::status_smoke::running().is_some()
            || crate::commands::smoke::run().is_some();
        if !smoke {
            let schedule = updates.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    let wait = schedule.tick(now());
                    tokio::time::sleep(Duration::from_secs(wait)).await;
                }
            });
        }
        updates
    }

    fn open(
        app: Option<AppHandle>,
        default_root: &Path,
        deps: UpdateDeps,
        started_at: i64,
        app_version: &str,
    ) -> Self {
        let path = default_root.join(FILE_NAME);
        let mut file = state::for_launch(state::load(&path), started_at);
        file.app.current = Some(app_version.into());
        file.cli.own = deps.own_cli;
        Self(Arc::new(Inner {
            app,
            path,
            started_at,
            deps,
            team: std::sync::OnceLock::new(),
            cli_installing: AtomicBool::new(false),
            state: Mutex::new(State {
                file,
                ..State::default()
            }),
            ended: tokio::sync::watch::Sender::new(0),
            #[cfg(test)]
            events: Mutex::default(),
        }))
    }

    /// The state as the window shows it.
    pub fn view(&self) -> UpdatesView {
        let installable = self.installable();
        let s = self.0.state.lock().unwrap();
        let next = next_check_at(&s.file, self.0.started_at);
        UpdatesView::of(&s.file, s.checking, next, installable)
    }

    /// The Team ID that signed this copy of Connect, `None` when unsigned; read once per launch
    /// (`start` reads it early, so the window doesn't wait for `codesign`).
    pub fn team(&self) -> Option<String> {
        self.0.team.get_or_init(|| (self.0.deps.team)()).clone()
    }

    /// This copy can install a release of itself: signed by a team, on macOS.
    pub fn installable(&self) -> bool {
        crate::commands::app_updater::installable(self.team().as_deref())
    }

    /// Set while the schedule installs Connect's CLI copy. Only read outside this module: Connect's
    /// own update refuses and its restart waits while it is, and off macOS quitting waits too.
    pub fn cli_installing(&self) -> &AtomicBool {
        &self.0.cli_installing
    }

    /// Checks when `force`d or due and answers the state once that check, and the CLI install it
    /// started, ended. Asked for while a check runs, it is the one round after it.
    pub async fn check(&self, force: bool) -> UpdatesView {
        let round = {
            let mut s = self.0.state.lock().unwrap();
            let due = now() >= next_check_at(&s.file, self.0.started_at);
            (force || due).then(|| self.request(&mut s, true))
        };
        if let Some(round) = round {
            self.ended(round).await;
        }
        self.view()
    }

    /// "Later" (`until`) or "Skip this version" (`skip`) for an update item; neither brings it
    /// back.
    pub fn defer(
        &self,
        key: &str,
        until: Option<i64>,
        skip: Option<String>,
    ) -> Result<UpdatesView> {
        let skip_ok = skip.as_ref().is_none_or(|v| !v.is_empty() && v.len() <= 64);
        if !is_update_key(key) || !skip_ok {
            return Err(WorkspaceError::new(
                "validation",
                "Connect doesn't know that update.",
            ));
        }
        {
            let mut s = self.0.state.lock().unwrap();
            if until.is_none() && skip.is_none() {
                s.file.deferred.remove(key);
            } else {
                s.file.deferred.insert(key.into(), Deferral { until, skip });
            }
            self.save(&s.file);
        }
        self.emit();
        Ok(self.view())
    }

    /// Starts what is due, a check or the CLI install a busy CodeMie held back, and answers how
    /// many seconds to sleep: until the next check, a minute at most, so a Mac that slept past
    /// it wakes to one overdue check.
    fn tick(&self, now: i64) -> u64 {
        let busy = (self.0.deps.busy)();
        let mut s = self.0.state.lock().unwrap();
        if s.running {
            return TICK as u64;
        }
        let next = next_check_at(&s.file, self.0.started_at);
        let due = now >= next;
        if due || (s.install.is_some() && !busy) {
            self.request(&mut s, due);
        }
        (next - now).clamp(1, TICK) as u64
    }

    /// Starts a round, or asks for one more after the running one; answers the round that covers
    /// this request.
    fn request(&self, s: &mut State, check: bool) -> u64 {
        if s.running {
            s.again = Some(s.again.unwrap_or(false) || check);
            return s.started + 1;
        }
        s.running = true;
        s.started += 1;
        let rounds = self.clone();
        tauri::async_runtime::spawn(async move { rounds.rounds(check).await });
        s.started
    }

    async fn rounds(self, mut check: bool) {
        let mut stopped = Stopped(Some(self.clone()));
        loop {
            if check {
                self.check_now().await;
            }
            self.install_if_due().await;
            let next = {
                let mut s = self.0.state.lock().unwrap();
                self.0.ended.send_replace(s.started);
                let next = s.again.take();
                match next {
                    Some(_) => s.started += 1,
                    None => s.running = false,
                }
                next
            };
            match next {
                Some(next_checks) => check = next_checks,
                None => break,
            }
        }
        stopped.0 = None;
    }

    /// A round panicked: ends it and the one asked for after it as failed, so the schedule goes
    /// on and whoever waits gets an answer.
    fn stopped(&self) {
        let error = "Connect's update check stopped unexpectedly. It tries again later.";
        self.0.state.clear_poison();
        {
            let mut s = self
                .0
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            s.running = false;
            s.checking = false;
            s.install = None;
            if s.again.take().is_some() {
                s.started += 1;
            }
            self.0.ended.send_replace(s.started);
            let f = &mut s.file;
            f.attempted_at = Some(now());
            f.failures += 1;
            f.last_error = Some(error.into());
            f.app.error = Some(error.into());
            f.cli.error = Some(error.into());
            self.save(&s.file);
        }
        self.emit();
    }

    async fn ended(&self, round: u64) {
        let mut ended = self.0.ended.subscribe();
        let _ = ended.wait_for(|n| *n >= round).await;
    }

    /// One check: Connect's release manifest, the CLI's latest version on npm and the version of
    /// the CLI on PATH, side by side. Saved, then sent to the window.
    async fn check_now(&self) {
        self.0.state.lock().unwrap().checking = true;
        self.emit();
        let d = &self.0.deps;
        let (app, cli, cli_current) = tokio::join!(
            app_latest(&d.http, &d.manifest_url),
            registry_latest(&d.http, &d.registry_url),
            cli_version(&d.version_cmd),
        );
        let answers = state::Answers {
            app,
            cli,
            cli_current,
        };
        let news = {
            let mut s = self.0.state.lock().unwrap();
            state::record(&mut s.file, now(), &answers);
            let f = &s.file;
            // Connect's own copy moves to the newest CLI when this check read both versions; the
            // person's own is only reported. A runtime below the gateway floor is the exception:
            // it cannot make a single API call, so it is healed regardless of `own`.
            let install = match (&answers.cli, &answers.cli_current) {
                (Ok(latest), Some(current))
                    if below_floor(current, &d.min_cli) && is_newer_cli(current, latest) =>
                {
                    Some(latest.clone())
                }
                (Ok(latest), Some(current)) if !f.cli.own && is_newer_cli(current, latest) => {
                    Some(latest.clone())
                }
                // A switch that waits needs no check: its CLI is installed and checked already,
                // so a check that couldn't read the versions (offline, npm blocked) keeps it.
                _ => s.waiting.clone(),
            };
            let news = news(f, answers.app.is_ok(), answers.cli.is_ok());
            s.install = install;
            s.checking = false;
            self.save(&s.file);
            news
        };
        let told: Vec<_> = news
            .into_iter()
            .filter(|(key, version)| (self.0.deps.notify)(key, version))
            .collect();
        if !told.is_empty() {
            let mut s = self.0.state.lock().unwrap();
            for (key, version) in told {
                s.file.notified.insert(key.into(), version);
            }
            self.save(&s.file);
        }
        self.emit();
    }

    /// Moves Connect's own CLI copy to the version the last check found, unless something CodeMie
    /// runs or Connect updates itself: then a later tick tries again. `cli_installing` is held
    /// from before `busy` is read until the install ends, so Connect's own update, which takes
    /// its flag before it reads this one, never starts beside it.
    async fn install_if_due(&self) {
        if self.0.state.lock().unwrap().install.is_none() {
            return;
        }
        let _installing = Holding::new(&self.0.cli_installing);
        if (self.0.deps.busy)() {
            return;
        }
        let Some(version) = self.0.state.lock().unwrap().install.take() else {
            return;
        };
        match (self.0.deps.install)(version).await {
            Ok(runs) => self.record_cli(runs),
            Err(InstallerError::SwitchPending { version, message }) => {
                self.switch_waits(version, message)
            }
            // Logged where it ran (`runtime::install_cli_version`); the next check finds the
            // version again.
            Err(_) => {}
        }
    }

    /// Windows: Connect's CLI copy has `version` installed and checked beside the one that runs,
    /// which a process still uses. Every tick while CodeMie is free tries the switch again, with
    /// no new install, and the window hears why the old one still runs (`cli.waiting`; no failed
    /// check, so `cli.error` stays the checks' own).
    pub fn switch_waits(&self, version: String, why: String) {
        {
            let mut s = self.0.state.lock().unwrap();
            // A check meanwhile may have found a newer one: that one goes in instead.
            s.install.get_or_insert(version.clone());
            s.waiting = Some(version);
            if s.file.cli.waiting.as_ref() == Some(&why) {
                return;
            }
            s.file.cli.waiting = Some(why);
            self.save(&s.file);
        }
        self.emit();
    }

    /// Connect's own CLI copy runs `version` now: after the schedule's install, or one Connect
    /// ran outside it (the first download, the "too old" Update). Saved and sent, with no check.
    pub fn record_cli(&self, version: String) {
        {
            let mut guard = self.0.state.lock().unwrap();
            let s = &mut *guard;
            let cli = &mut s.file.cli;
            if cli.current.as_ref().is_some_and(|from| *from != version) {
                cli.updated_from = cli.current.clone();
                cli.updated_at = Some(now());
            }
            // An install a check found for this version or an older one is done.
            if s.install
                .as_deref()
                .is_some_and(|pending| !is_newer_cli(&version, pending))
            {
                s.install = None;
            }
            // So is a switch that waited for it.
            if s.waiting
                .as_deref()
                .is_some_and(|waited| !is_newer_cli(&version, waited))
            {
                s.waiting = None;
                cli.waiting = None;
            }
            cli.current = Some(version);
            self.save(&s.file);
        }
        self.emit();
    }

    fn save(&self, f: &UpdatesFile) {
        if let Err(e) = state::save(&self.0.path, f) {
            log::warn!("couldn't save {}: {e}", self.0.path.display());
        }
    }

    fn emit(&self) {
        let view = self.view();
        #[cfg(test)]
        self.0.events.lock().unwrap().push(view.clone());
        if let Some(app) = &self.0.app {
            let _ = app.emit(CHANGED, view);
        }
    }

    #[cfg(test)]
    fn events(&self) -> Vec<UpdatesView> {
        self.0.events.lock().unwrap().clone()
    }

    /// Waits until no round runs.
    #[cfg(test)]
    async fn settled(&self) {
        let round = self.0.state.lock().unwrap().started;
        self.ended(round).await;
    }
}

/// Holds a flag until dropped, a panic included.
/// Holds `flag` up while it lives, also through a panic.
pub(crate) struct Holding<'a>(&'a AtomicBool);

impl<'a> Holding<'a> {
    pub(crate) fn new(flag: &'a AtomicBool) -> Self {
        flag.store(true, Ordering::SeqCst);
        Self(flag)
    }
}

impl Drop for Holding<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Clears the rounds when one panics (dropped with the task), unless they ended on their own.
struct Stopped(Option<Updates>);

impl Drop for Stopped {
    fn drop(&mut self) {
        if let Some(updates) = self.0.take() {
            updates.stopped();
        }
    }
}

/// The new versions to tell the person about, from the sources that answered this check: a newer
/// Connect, and a newer CLI when it is their own (Connect updates its own copy itself).
fn news(f: &UpdatesFile, app_answered: bool, cli_answered: bool) -> Vec<(&'static str, String)> {
    let app = match (&f.app.current, &f.app.latest) {
        (Some(current), Some(latest)) if app_answered && is_newer_version(current, latest) => {
            Some(("update:app", latest.clone()))
        }
        _ => None,
    };
    let cli = match (&f.cli.current, &f.cli.latest) {
        (Some(current), Some(latest))
            if cli_answered && f.cli.own && is_newer_cli(current, latest) =>
        {
            Some(("update:cli", latest.clone()))
        }
        _ => None,
    };
    [app, cli]
        .into_iter()
        .flatten()
        .filter(|(key, version)| should_notify(f, key, version))
        .collect()
}

/// One OS notification about a new version: the Inbox item's title, and where a click goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: &'static str,
    /// The `route` extra: `workspace:notification-open` opens Inbox → Decisions with it.
    pub route: &'static str,
}

/// The notification for `(key, version)`, `None` for a key nobody is notified about.
fn notice(key: &str, version: &str) -> Option<Notice> {
    let title = match key {
        "update:app" => format!("CodeMie Connect {version} is available"),
        "update:cli" => format!("CodeMie CLI {version} is available"),
        _ => return None,
    };
    Some(Notice {
        title,
        body: "Open Inbox → Decisions to update when it suits you.",
        route: "decisions",
    })
}

/// Whether an update notice may show at `at`: notifications on, no focus session and outside quiet
/// hours, as for every other non-critical notification (the workspace's notification jobs).
pub fn notices_allowed(s: &Settings, at: i64) -> bool {
    s.notifications
        && s.focus_until.is_none_or(|t| t <= at)
        && !schedules::quiet(&s.time_zone, &s.quiet_start, &s.quiet_end, at)
}

/// The app's `Notify`: while `enabled` (`notices_allowed` now) it `show`s one notification per new
/// version and answers whether it was shown. Otherwise nobody is told, so the version is not
/// recorded and a later check tells it.
pub fn notifier(
    enabled: impl Fn() -> bool + Send + Sync + 'static,
    show: impl Fn(&Notice) -> bool + Send + Sync + 'static,
) -> Notify {
    Arc::new(move |key: &str, version: &str| {
        enabled() && notice(key, version).is_some_and(|n| show(&n))
    })
}

/// `latest` is a newer CLI than `current` in semver order, where a prerelease comes before its
/// release (`0.18.0-beta.1` < `0.18.0`). Anything that isn't a version is never newer.
fn is_newer_cli(current: &str, latest: &str) -> bool {
    let parse = |v: &str| semver::Version::parse(v.strip_prefix('v').unwrap_or(v));
    matches!((parse(current), parse(latest)), (Ok(current), Ok(latest)) if latest > current)
}

/// Whether `current` is below the gateway's minimum supported CLI version. Unparseable inputs —
/// on either side — are "not below": a guess never strands a working runtime, and an inert floor
/// leaves the schedule exactly as it was before this feature.
fn below_floor(current: &str, floor: &str) -> bool {
    let parse = |v: &str| semver::Version::parse(v.strip_prefix('v').unwrap_or(v));
    matches!((parse(current), parse(floor)), (Ok(current), Ok(floor)) if current < floor)
}

/// The gateway's minimum supported CLI version, from the repo's single shared source
/// (`config/cli-floor.json`), read once per launch. `None` when the file is missing or malformed:
/// the floor branch stays inert rather than guessing a version.
pub fn min_cli_from_config() -> Option<&'static str> {
    static MIN: OnceLock<Option<String>> = OnceLock::new();
    MIN.get_or_init(|| {
        serde_json::from_str::<serde_json::Value>(include_str!("../../../config/cli-floor.json"))
            .ok()
            .and_then(|v| v["minimumCliVersion"].as_str().map(String::from))
    })
    .as_deref()
}

/// The keys update items go by.
fn is_update_key(key: &str) -> bool {
    matches!(
        key,
        "update:app" | "update:cli" | "update:cli-done" | "update:agents"
    ) || key.strip_prefix("agent-old:").is_some_and(|command| {
        !command.is_empty()
            && command.len() <= 64
            && command
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    })
}

/// Where a check reads, and the one sentence the window shows when it couldn't: in general, or
/// when it took too long.
struct Source {
    failed: &'static str,
    late: &'static str,
}

const RELEASES: Source = Source {
    failed: "Couldn't reach the CodeMie Connect release page.",
    late: "Couldn't reach the CodeMie Connect release page in time.",
};
const NPM: Source = Source {
    failed: "Couldn't reach npm to check the CodeMie CLI.",
    late: "Couldn't reach npm in time to check the CodeMie CLI.",
};

impl Source {
    /// The sentence for the window; what went wrong (an address in it) goes to the session log
    /// only.
    fn unreached(&self, timed_out: bool, why: &dyn std::fmt::Display) -> String {
        let sentence = if timed_out { self.late } else { self.failed };
        log_line(&format!("{sentence} {why}"));
        sentence.to_string()
    }
}

/// Lines of the session log the tests wrote instead (`log_line`).
#[cfg(test)]
static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// A line a release build keeps: the session log (`logger::write_line`). Tests, whose failures
/// are made up, keep it in `LOGGED`.
fn log_line(line: &str) {
    #[cfg(test)]
    LOGGED.lock().unwrap().push(line.to_string());
    #[cfg(not(test))]
    crate::commands::logger::write_line(line, "stderr");
}

/// Connect's newest release, this platform's installer and the release notes, from the manifest
/// on GitHub; `None` when that release has no installer for this platform; an error is
/// `RELEASES`' sentence.
async fn app_latest(
    http: &Http,
    url: &str,
) -> std::result::Result<Option<(String, String, Option<String>)>, String> {
    let http = http.as_ref().map_err(|e| RELEASES.unreached(false, e))?;
    let text = manifest_text(http, url)
        .await
        .map_err(|e| RELEASES.unreached(e.is_timeout(), &e))?;
    read_manifest(&text).map_err(|e| RELEASES.unreached(false, &e))
}

/// The CLI's latest version on npm; an error is `NPM`'s sentence.
async fn registry_latest(http: &Http, url: &str) -> std::result::Result<String, String> {
    let http = http.as_ref().map_err(|e| NPM.unreached(false, e))?;
    let answer: serde_json::Value = http
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| NPM.unreached(e.is_timeout(), &e))?
        .json()
        .await
        .map_err(|e| NPM.unreached(e.is_timeout(), &e))?;
    answer["version"]
        .as_str()
        .filter(|v| semver::Version::parse(v).is_ok())
        .map(str::to_string)
        .ok_or_else(|| NPM.unreached(false, &"its answer named no version."))
}

/// The version of the CLI on PATH, through the time-limited runner; `None` when it doesn't answer.
async fn cli_version(cmd: &str) -> Option<String> {
    let r = crate::commands::runner::capture(cmd, None).await;
    (r.code == 0).then(|| printed_version(&r.stdout)).flatten()
}

/// The last line `codemie --version` printed (a first run prints migration notes above it), when
/// it is a version.
fn printed_version(stdout: &str) -> Option<String> {
    let line = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    let version = line.strip_prefix('v').unwrap_or(line);
    semver::Version::parse(version)
        .is_ok()
        .then(|| version.to_string())
}

/// The update state at once, as last saved.
#[tauri::command]
pub async fn updates_status(
    call: tauri::ipc::Request<'_>,
    updates: tauri::State<'_, Updates>,
) -> Result<UpdatesView> {
    crate::plugins::caller::require_main_frame(&call)?;
    Ok(updates.view())
}

/// Checks now when `force`d (Check now) or due, and answers once the check ended.
#[tauri::command]
pub async fn updates_check(
    call: tauri::ipc::Request<'_>,
    updates: tauri::State<'_, Updates>,
    force: bool,
) -> Result<UpdatesView> {
    crate::plugins::caller::require_main_frame(&call)?;
    Ok(updates.check(force).await)
}

/// "Later" or "Skip this version" for an update item.
#[tauri::command]
pub async fn updates_defer(
    call: tauri::ipc::Request<'_>,
    updates: tauri::State<'_, Updates>,
    key: String,
    until: Option<i64>,
    skip_version: Option<String>,
) -> Result<UpdatesView> {
    crate::plugins::caller::require_main_frame(&call)?;
    updates.defer(&key, until, skip_version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const MANIFEST: &str = r#"{"version":"3.1.0","notes":"Faster CodeMie settings.","platforms":{"darwin-aarch64":{"url":"https://example.test/CodeMie-Connect-3.1.0-aarch64.dmg"},"windows-x86_64":{"url":"https://example.test/CodeMie-Connect-3.1.0-x64-setup.exe"}}}"#;
    const REGISTRY: &str = r#"{"name":"@codemieai/code","version":"0.17.6"}"#;
    const OFFLINE: &str = "http://127.0.0.1:1";

    /// Answers `/manifest.json` with the release manifest and anything else with the npm
    /// registry's answer, each after `delay`, on a local port. Counts the requests.
    async fn serve(delay: Duration) -> (String, Arc<AtomicUsize>) {
        serve_manifest(delay, MANIFEST).await
    }

    /// `serve` with `manifest` as the release manifest.
    async fn serve_manifest(delay: Duration, manifest: &'static str) -> (String, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let counted = counted.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let wants_manifest = buf[..n].starts_with(b"GET /manifest.json");
                    counted.fetch_add(1, SeqCst);
                    tokio::time::sleep(delay).await;
                    let body = if wants_manifest { manifest } else { REGISTRY };
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.write_all(body.as_bytes()).await;
                });
            }
        });
        (base, hits)
    }

    /// What the service asked of the app: installs, notifications, and whether CodeMie is busy.
    #[derive(Default)]
    struct Fake {
        busy: AtomicBool,
        installs: Mutex<Vec<String>>,
        told: Mutex<Vec<(String, String)>>,
    }

    impl Fake {
        fn installs(&self) -> Vec<String> {
            self.installs.lock().unwrap().clone()
        }
        fn told(&self) -> Vec<(String, String)> {
            self.told.lock().unwrap().clone()
        }
    }

    /// Every dependency set: the CLI on PATH prints 0.17.5.
    fn deps(base: &str, own_cli: bool, fake: &Arc<Fake>) -> UpdateDeps {
        let (busy, install, notify) = (fake.clone(), fake.clone(), fake.clone());
        UpdateDeps {
            busy: Arc::new(move || busy.busy.load(SeqCst)),
            install: Arc::new(
                move |version: String| -> BoxFuture<'static, CmdResult<String>> {
                    let install = install.clone();
                    Box::pin(async move {
                        install.installs.lock().unwrap().push(version.clone());
                        Ok(version)
                    })
                },
            ),
            notify: Arc::new(move |key: &str, version: &str| {
                notify
                    .told
                    .lock()
                    .unwrap()
                    .push((key.into(), version.into()));
                true
            }),
            manifest_url: format!("{base}/manifest.json"),
            registry_url: format!("{base}/@codemieai/code/latest"),
            http: Ok(reqwest::Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap()),
            own_cli,
            min_cli: String::new(),
            version_cmd: "echo 0.17.5".into(),
            team: Arc::new(|| Some("ABCDE12345".into())),
        }
    }

    /// `deps` with a gateway floor set: the CLI on PATH still prints 0.17.5.
    fn deps_with_floor(base: &str, own_cli: bool, fake: &Arc<Fake>, min_cli: &str) -> UpdateDeps {
        let mut deps = deps(base, own_cli, fake);
        deps.min_cli = min_cli.to_string();
        deps
    }

    fn open(dir: &Path, deps: UpdateDeps) -> Updates {
        Updates::open(None, dir, deps, now(), "3.0.0")
    }

    #[tokio::test]
    async fn force_check_ignores_the_schedule() {
        let dir = tempfile::tempdir().unwrap();
        let (base, hits) = serve(Duration::ZERO).await;
        let updates = open(dir.path(), deps(&base, true, &Arc::default()));
        // Just launched: the first check is 30 s away, so an unforced one waits for it.
        let view = updates.check(false).await;
        assert_eq!(view.attempted_at, None);
        assert_eq!(hits.load(SeqCst), 0);

        let view = updates.check(true).await;
        assert_eq!(hits.load(SeqCst), 2, "the manifest and the npm registry");
        assert!(!view.checking);
        assert_eq!(view.failures, 0);
        assert_eq!(view.last_error, None);
        let at = view.checked_at.expect("checked");
        assert_eq!(view.attempted_at, Some(at));
        assert_eq!(view.next_check_at, at + 6 * 3600);
        assert_eq!(view.app.current.as_deref(), Some("3.0.0"));
        assert_eq!(view.app.latest.as_deref(), Some("3.1.0"));
        assert!(view.app.url.as_deref().is_some_and(|u| u.contains("3.1.0")));
        assert_eq!(view.app.notes.as_deref(), Some("Faster CodeMie settings."));
        assert_eq!(view.cli.current.as_deref(), Some("0.17.5"));
        assert_eq!(view.cli.latest.as_deref(), Some("0.17.6"));
        assert!(view.installable);
        // Saved in the default folder, so the next launch starts from it.
        let saved = state::load(&dir.path().join("updates.json"));
        assert_eq!(saved.checked_at, Some(at));
        assert_eq!(saved.cli.latest.as_deref(), Some("0.17.6"));
        // The window heard the check start and end.
        let heard: Vec<bool> = updates.events().iter().map(|v| v.checking).collect();
        assert_eq!(heard, [true, false]);
    }

    #[tokio::test]
    async fn a_below_floor_runtime_heals_even_when_the_person_has_an_own_cli() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(Fake::default());
        // The CLI on PATH prints 0.17.5, the floor is 0.17.6, npm's newest is 0.17.6: below the
        // floor the runtime cannot make a single API call, so it is healed despite `own`.
        let (base, _hits) = serve(Duration::ZERO).await;
        let updates = open(dir.path(), deps_with_floor(&base, true, &fake, "0.17.6"));

        updates.check(true).await;

        assert_eq!(fake.installs(), vec!["0.17.6".to_string()]);
    }

    #[tokio::test]
    async fn a_working_runtime_with_an_own_cli_is_still_only_reported() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(Fake::default());
        // The CLI on PATH prints 0.17.5, at the floor; npm's newest is 0.17.6. A working setup
        // with an own CLI keeps today's notify-only behaviour — no churn.
        let (base, _hits) = serve(Duration::ZERO).await;
        let updates = open(dir.path(), deps_with_floor(&base, true, &fake, "0.17.5"));

        updates.check(true).await;

        assert!(fake.installs().is_empty(), "a working setup is not churned");
        assert!(
            fake.told().iter().any(|(key, _)| key == "update:cli"),
            "the newer CLI is still reported"
        );
    }

    #[test]
    fn below_floor_only_heals_a_strictly_older_parseable_version() {
        assert!(below_floor("0.16.8", "0.17.2"));
        assert!(!below_floor("0.17.2", "0.17.2"), "the floor is inclusive");
        assert!(!below_floor("0.17.7", "0.17.2"));
        assert!(
            !below_floor("not-a-version", "0.17.2"),
            "a guess never strands"
        );
        assert!(!below_floor("0.16.8", ""), "an inert floor changes nothing");
        assert!(!below_floor("0.16.8", "not-a-version"));
    }

    #[tokio::test]
    async fn offline_check_backs_off_and_says_when() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(Fake::default());
        let updates = open(dir.path(), deps(OFFLINE, false, &fake));
        let view = updates.check(true).await;
        assert_eq!(view.failures, 1);
        // One plain sentence per source, naming it; what reqwest said (the address in it) stays
        // in the log.
        assert_eq!(
            view.app.error.as_deref(),
            Some("Couldn't reach the CodeMie Connect release page.")
        );
        assert_eq!(
            view.cli.error.as_deref(),
            Some("Couldn't reach npm to check the CodeMie CLI.")
        );
        assert_eq!(
            view.last_error.as_deref(),
            Some("Couldn't reach the CodeMie Connect release page. Couldn't reach npm to check the CodeMie CLI.")
        );
        // The session log, which a release build keeps, has each sentence with its reason.
        for (sentence, url) in [
            (
                "Couldn't reach the CodeMie Connect release page. ",
                "/manifest.json",
            ),
            (
                "Couldn't reach npm to check the CodeMie CLI. ",
                "/@codemieai/code/latest",
            ),
        ] {
            let reason = format!("{OFFLINE}{url}");
            assert!(
                LOGGED
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|l| l.starts_with(sentence) && l.contains(&reason)),
                "{sentence}{reason}"
            );
        }
        assert_eq!(view.checked_at, None);
        let attempted = view.attempted_at.expect("attempted");
        assert_eq!(view.next_check_at, attempted + 900);
        // Nothing learned, so nothing installed and nobody told.
        assert!(fake.installs().is_empty());
        assert!(fake.told().is_empty());

        let view = updates.check(true).await;
        assert_eq!(view.failures, 2);
        assert_eq!(view.next_check_at, view.attempted_at.unwrap() + 3600);
    }

    #[tokio::test]
    async fn managed_update_installs_latest_after_a_check() {
        let dir = tempfile::tempdir().unwrap();
        let (base, _) = serve(Duration::ZERO).await;
        let fake = Arc::new(Fake::default());
        let updates = open(dir.path(), deps(&base, false, &fake));
        let view = updates.check(true).await;
        assert_eq!(fake.installs(), ["0.17.6"]);
        assert_eq!(view.cli.current.as_deref(), Some("0.17.6"));
        assert_eq!(view.cli.updated_from.as_deref(), Some("0.17.5"));
        assert!(view
            .cli
            .updated_at
            .is_some_and(|t| t >= view.checked_at.unwrap()));
        let heard = updates.events().last().unwrap().clone();
        assert_eq!(heard.cli.current.as_deref(), Some("0.17.6"));
        // Connect's own copy is no news to the person; a new Connect is.
        assert_eq!(
            fake.told(),
            [("update:app".to_string(), "3.1.0".to_string())]
        );
        // The next round installs nothing more.
        updates.tick(now() + 60);
        updates.settled().await;
        assert_eq!(fake.installs().len(), 1);
    }

    #[tokio::test]
    async fn managed_update_waits_while_busy() {
        let dir = tempfile::tempdir().unwrap();
        let (base, hits) = serve(Duration::ZERO).await;
        let fake = Arc::new(Fake::default());
        fake.busy.store(true, SeqCst);
        let updates = open(dir.path(), deps(&base, false, &fake));
        let view = updates.check(true).await;
        assert!(fake.installs().is_empty(), "setup or an install runs");
        assert_eq!(view.cli.current.as_deref(), Some("0.17.5"));
        let checked = hits.load(SeqCst);

        updates.tick(now() + 60);
        updates.settled().await;
        assert!(fake.installs().is_empty(), "still busy");

        fake.busy.store(false, SeqCst);
        updates.tick(now() + 120);
        updates.settled().await;
        assert_eq!(fake.installs(), ["0.17.6"]);
        assert_eq!(updates.view().cli.current.as_deref(), Some("0.17.6"));
        assert_eq!(hits.load(SeqCst), checked, "the install didn't check again");

        updates.tick(now() + 180);
        updates.settled().await;
        assert_eq!(fake.installs().len(), 1, "once per check");
    }

    /// Windows: the new CLI is installed and checked, but the one in use can't be replaced. The
    /// next ticks only retry the switch, with no check and no failure counted, and the window
    /// hears why until it lands.
    #[tokio::test]
    async fn a_switch_that_waits_is_retried_at_each_tick_without_a_new_check() {
        let dir = tempfile::tempdir().unwrap();
        let (base, hits) = serve(Duration::ZERO).await;
        let fake = Arc::new(Fake::default());
        let mut d = deps(&base, false, &fake);
        let in_use = Arc::new(AtomicBool::new(true));
        let (busy, installs) = (in_use.clone(), fake.clone());
        d.install = Arc::new(
            move |version: String| -> BoxFuture<'static, CmdResult<String>> {
                installs.installs.lock().unwrap().push(version.clone());
                let waits = busy.load(SeqCst);
                Box::pin(async move {
                    if waits {
                        Err(InstallerError::SwitchPending {
                            message: format!(
                                "CodeMie CLI {version} is ready, but the current one is in use."
                            ),
                            version,
                        })
                    } else {
                        Ok(version)
                    }
                })
            },
        );
        let updates = open(dir.path(), d);
        let view = updates.check(true).await;
        let why = "CodeMie CLI 0.17.6 is ready, but the current one is in use.";
        assert_eq!(view.cli.waiting.as_deref(), Some(why));
        assert_eq!(view.cli.error, None, "not a failed check");
        assert_eq!((view.failures, view.last_error.as_deref()), (0, None));
        assert_eq!(view.cli.current.as_deref(), Some("0.17.5"));
        let heard = updates.events().len();

        // Still in use: the next tick tries again, and the window hears nothing new.
        updates.tick(now() + 60);
        updates.settled().await;
        assert_eq!(fake.installs(), ["0.17.6", "0.17.6"]);
        assert_eq!(updates.events().len(), heard);
        // A check meanwhile says the same, with no error.
        let view = updates.check(true).await;
        assert_eq!(view.cli.waiting.as_deref(), Some(why));
        assert_eq!(view.cli.error, None);
        assert_eq!(fake.installs().len(), 3);
        let checked = hits.load(SeqCst);

        // Free: the switch lands, the error goes, and no check ran meanwhile.
        in_use.store(false, SeqCst);
        updates.tick(now() + 120);
        updates.settled().await;
        let view = updates.view();
        assert_eq!(view.cli.current.as_deref(), Some("0.17.6"));
        assert_eq!(view.cli.updated_from.as_deref(), Some("0.17.5"));
        assert_eq!((view.cli.waiting, view.cli.error), (None, None));
        assert_eq!(hits.load(SeqCst), checked);
        updates.tick(now() + 180);
        updates.settled().await;
        assert_eq!(fake.installs().len(), 4, "nothing left to switch");
    }

    /// The "too old" Update in the window found the switch waiting: the schedule takes it over.
    #[tokio::test]
    async fn a_switch_the_window_left_waiting_is_retried_by_the_schedule() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(Fake::default());
        let updates = open(dir.path(), deps(OFFLINE, false, &fake));
        updates.switch_waits("0.17.6".into(), "in use".into());
        let cli = updates.view().cli;
        assert_eq!((cli.waiting.as_deref(), cli.error), (Some("in use"), None));
        // The next run of Connect learns it again; it never reads it back.
        let next = open(dir.path(), deps(OFFLINE, false, &Arc::default()));
        assert_eq!(next.view().cli.waiting, None);
        updates.tick(now() + 1);
        updates.settled().await;
        assert_eq!(fake.installs(), ["0.17.6"]);
        let cli = updates.view().cli;
        assert_eq!(
            (cli.current.as_deref(), cli.waiting),
            (Some("0.17.6"), None)
        );
    }

    /// A check that can't read the versions (offline) leaves a waiting switch in place: its CLI
    /// is installed and checked, so the switch goes on with no network.
    #[tokio::test]
    async fn a_failed_check_keeps_a_switch_that_waits() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(Fake::default());
        fake.busy.store(true, SeqCst);
        let updates = open(dir.path(), deps(OFFLINE, false, &fake));
        updates.switch_waits("0.17.6".into(), "in use".into());
        let view = updates.check(true).await;
        assert_eq!(view.failures, 1);
        assert!(fake.installs().is_empty(), "busy");
        // Not due for another check, yet the next free tick still switches.
        fake.busy.store(false, SeqCst);
        updates.tick(now() + 60);
        updates.settled().await;
        assert_eq!(fake.installs(), ["0.17.6"]);
        let cli = updates.view().cli;
        assert_eq!(
            (cli.current.as_deref(), cli.waiting),
            (Some("0.17.6"), None)
        );
    }

    #[tokio::test]
    async fn own_cli_is_never_installed_by_the_schedule() {
        let dir = tempfile::tempdir().unwrap();
        let (base, _) = serve(Duration::ZERO).await;
        let fake = Arc::new(Fake::default());
        let updates = open(dir.path(), deps(&base, true, &fake));
        let view = updates.check(true).await;
        assert!(view.cli.own);
        assert_eq!(view.cli.current.as_deref(), Some("0.17.5"));
        assert_eq!(view.cli.latest.as_deref(), Some("0.17.6"));
        updates.tick(now() + 60);
        updates.settled().await;
        assert!(fake.installs().is_empty());
        assert_eq!(updates.view().cli.updated_from, None);
    }

    #[tokio::test]
    async fn checks_asked_for_during_a_check_run_once_after_it() {
        let dir = tempfile::tempdir().unwrap();
        let (base, hits) = serve(Duration::from_millis(300)).await;
        let updates = open(dir.path(), deps(&base, true, &Arc::default()));
        let (first, second, third) = tokio::join!(
            updates.check(true),
            updates.check(true),
            updates.check(true)
        );
        assert_eq!(hits.load(SeqCst), 4, "two checks of two requests each");
        // The two asked for during the first check waited for the one after it.
        assert!(second.attempted_at >= first.attempted_at);
        assert_eq!(second.attempted_at, third.attempted_at);
        assert!(!third.checking);
    }

    #[tokio::test]
    async fn new_versions_are_told_once_and_only_when_someone_was_told() {
        let dir = tempfile::tempdir().unwrap();
        let (base, _) = serve(Duration::ZERO).await;
        let fake = Arc::new(Fake::default());
        let updates = open(dir.path(), deps(&base, true, &fake));
        updates.check(true).await;
        let both = [
            ("update:app".to_string(), "3.1.0".to_string()),
            ("update:cli".to_string(), "0.17.6".to_string()),
        ];
        assert_eq!(fake.told(), both);
        updates.check(true).await;
        assert_eq!(fake.told(), both, "once per version");

        // A notifier that told nobody (notifications off) leaves it for a later check.
        let dir = tempfile::tempdir().unwrap();
        let mut quiet = deps(&base, true, &Arc::default());
        quiet.notify = Arc::new(|_: &str, _: &str| false);
        let updates = open(dir.path(), quiet);
        updates.check(true).await;
        assert!(state::load(&dir.path().join("updates.json"))
            .notified
            .is_empty());
    }

    #[tokio::test]
    async fn notifies_once_per_version() {
        let (base, _) = serve(Duration::ZERO).await;
        let on = Arc::new(AtomicBool::new(true));
        let shown: Arc<Mutex<Vec<Notice>>> = Arc::default();
        // The app's notifier with Settings → Notifications and the OS call injected.
        let with_notifier = |own_cli: bool| {
            let mut d = deps(&base, own_cli, &Arc::default());
            let (on, shown) = (on.clone(), shown.clone());
            d.notify = notifier(
                move || on.load(SeqCst),
                move |n: &Notice| {
                    shown.lock().unwrap().push(n.clone());
                    true
                },
            );
            d
        };
        let notice = |title: &str| Notice {
            title: title.into(),
            body: "Open Inbox → Decisions to update when it suits you.",
            route: "decisions",
        };

        let dir = tempfile::tempdir().unwrap();
        let updates = open(dir.path(), with_notifier(true));
        updates.check(true).await;
        updates.check(true).await;
        assert_eq!(
            *shown.lock().unwrap(),
            [
                notice("CodeMie Connect 3.1.0 is available"),
                notice("CodeMie CLI 0.17.6 is available"),
            ],
            "one notification per version"
        );
        let saved = state::load(&dir.path().join("updates.json"));
        assert_eq!(
            saved.notified.get("update:app").map(String::as_str),
            Some("3.1.0")
        );
        assert_eq!(
            saved.notified.get("update:cli").map(String::as_str),
            Some("0.17.6")
        );

        // Connect's own CLI copy is updated, not announced.
        shown.lock().unwrap().clear();
        let dir = tempfile::tempdir().unwrap();
        open(dir.path(), with_notifier(false)).check(true).await;
        assert_eq!(
            *shown.lock().unwrap(),
            [notice("CodeMie Connect 3.1.0 is available")]
        );

        // Notifications off: nobody is told and nothing is recorded, so turning them on tells later.
        shown.lock().unwrap().clear();
        on.store(false, SeqCst);
        let dir = tempfile::tempdir().unwrap();
        let updates = open(dir.path(), with_notifier(true));
        updates.check(true).await;
        assert!(shown.lock().unwrap().is_empty());
        assert!(state::load(&dir.path().join("updates.json"))
            .notified
            .is_empty());
        on.store(true, SeqCst);
        updates.check(true).await;
        assert_eq!(shown.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn quiet_hours_and_focus_hold_the_notice_until_they_end() {
        use crate::workspace::models::Settings;
        let (base, _) = serve(Duration::ZERO).await;
        let at = now();
        let hhmm = |t: i64| {
            chrono::DateTime::from_timestamp(t, 0)
                .unwrap()
                .format("%H:%M")
                .to_string()
        };
        // Quiet hours around now; then a focus session with quiet hours later; then neither.
        let quiet = Settings {
            notifications: true,
            time_zone: "UTC".into(),
            quiet_start: hhmm(at - 3600),
            quiet_end: hhmm(at + 3600),
            focus_until: None,
            ..Default::default()
        };
        let focused = Settings {
            quiet_start: hhmm(at + 3 * 3600),
            quiet_end: hhmm(at + 4 * 3600),
            focus_until: Some(at + 600),
            ..quiet.clone()
        };
        let free = Settings {
            focus_until: None,
            ..focused.clone()
        };
        assert!(!notices_allowed(&quiet, at), "quiet hours");
        assert!(!notices_allowed(&focused, at), "focus");
        assert!(notices_allowed(&free, at));
        let off = Settings {
            notifications: false,
            ..free.clone()
        };
        assert!(!notices_allowed(&off, at), "notifications off");

        for held in [quiet, focused] {
            let settings = Arc::new(Mutex::new(held));
            let shown: Arc<Mutex<Vec<Notice>>> = Arc::default();
            let mut d = deps(&base, true, &Arc::default());
            let (read, seen) = (settings.clone(), shown.clone());
            d.notify = notifier(
                move || notices_allowed(&read.lock().unwrap(), now()),
                move |n: &Notice| {
                    seen.lock().unwrap().push(n.clone());
                    true
                },
            );
            let dir = tempfile::tempdir().unwrap();
            let updates = open(dir.path(), d);
            updates.check(true).await;
            assert!(shown.lock().unwrap().is_empty(), "shown while held");
            assert!(state::load(&dir.path().join("updates.json"))
                .notified
                .is_empty());
            // Once it ends, the next check tells both.
            *settings.lock().unwrap() = free.clone();
            updates.check(true).await;
            assert_eq!(shown.lock().unwrap().len(), 2);
        }
    }

    #[tokio::test]
    async fn manifest_down_npm_up_still_moves_the_cli() {
        let dir = tempfile::tempdir().unwrap();
        let (base, _) = serve(Duration::ZERO).await;
        let fake = Arc::new(Fake::default());
        let mut d = deps(&base, false, &fake);
        d.manifest_url = format!("{OFFLINE}/manifest.json");
        let updates = open(dir.path(), d);
        let view = updates.check(true).await;
        assert_eq!(view.cli.latest.as_deref(), Some("0.17.6"));
        assert!(view.cli.checked_at.is_some());
        assert_eq!(view.cli.error, None);
        assert_eq!(
            view.app.error.as_deref(),
            Some("Couldn't reach the CodeMie Connect release page.")
        );
        assert_eq!((view.failures, view.checked_at), (1, None));
        assert_eq!(fake.installs(), ["0.17.6"], "npm answered");
    }

    /// The manifest lists no installer for this platform (made before the Windows installer was
    /// built): no update here, which is a check that worked, not "couldn't reach".
    #[tokio::test]
    async fn a_release_without_this_platform_is_no_update_not_a_failure() {
        const ELSEWHERE: &str =
            r#"{"version":"3.1.0","platforms":{"linux-x86_64":{"url":"https://example.test/x"}}}"#;
        let dir = tempfile::tempdir().unwrap();
        let (base, _) = serve_manifest(Duration::ZERO, ELSEWHERE).await;
        let fake = Arc::new(Fake::default());
        let updates = open(dir.path(), deps(&base, true, &fake));
        let view = updates.check(true).await;
        assert_eq!((view.failures, view.last_error.as_deref()), (0, None));
        assert_eq!(view.app.error, None);
        assert_eq!((view.app.latest, view.app.url), (None, None));
        let at = view.checked_at.expect("the check worked");
        assert_eq!(view.app.checked_at, Some(at));
        assert_eq!(view.next_check_at, at + 6 * 3600, "no backoff");
        assert!(
            !fake.told().iter().any(|(key, _)| key == "update:app"),
            "nobody hears of a release they can't install"
        );
        assert_eq!(view.cli.latest.as_deref(), Some("0.17.6"), "npm still read");
    }

    #[tokio::test]
    async fn a_source_that_answers_too_late_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let (base, _) = serve(Duration::from_secs(2)).await;
        let mut d = deps(&base, true, &Arc::default());
        d.http = Ok(reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(200))
            .build()
            .unwrap());
        let view = open(dir.path(), d).check(true).await;
        assert_eq!(
            view.app.error.as_deref(),
            Some("Couldn't reach the CodeMie Connect release page in time.")
        );
        assert_eq!(
            view.cli.error.as_deref(),
            Some("Couldn't reach npm in time to check the CodeMie CLI.")
        );
    }

    #[test]
    fn a_check_time_from_a_clock_that_ran_ahead_doesnt_stop_the_schedule() {
        let dir = tempfile::tempdir().unwrap();
        let launch = 1_800_000_000;
        let ahead = launch + 365 * 24 * 3600;
        // An earlier run checked while the Mac's clock was a year ahead.
        let saved = UpdatesFile {
            app: state::AppVersions {
                latest: Some("3.1.0".into()),
                checked_at: Some(ahead),
                ..Default::default()
            },
            cli: state::CliVersions {
                latest: Some("0.17.6".into()),
                checked_at: Some(ahead),
                ..Default::default()
            },
            checked_at: Some(ahead),
            attempted_at: Some(ahead),
            failures: 2,
            last_error: Some("Couldn't reach npm to check the CodeMie CLI.".into()),
            ..Default::default()
        };
        state::save(&dir.path().join("updates.json"), &saved).unwrap();
        let updates = Updates::open(
            None,
            dir.path(),
            deps(OFFLINE, false, &Arc::default()),
            launch,
            "3.0.0",
        );
        let view = updates.view();
        assert_eq!(view.next_check_at, launch + 30, "30 s after launch");
        assert_eq!((view.attempted_at, view.checked_at), (None, None));
        assert_eq!((view.app.checked_at, view.cli.checked_at), (None, None));
        assert_eq!((view.failures, view.last_error), (0, None));
        // What was learned stays.
        assert_eq!(view.app.latest.as_deref(), Some("3.1.0"));
        assert_eq!(view.cli.latest.as_deref(), Some("0.17.6"));
    }

    #[tokio::test]
    async fn the_cli_install_holds_its_own_flag_and_waits_for_connects_update() {
        let dir = tempfile::tempdir().unwrap();
        let (base, _) = serve(Duration::ZERO).await;
        let fake = Arc::new(Fake::default());
        let mut d = deps(&base, false, &fake);
        // `busy` as the app wires it: the window's CodeMie operation, or Connect's own update.
        let (window, update) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(true)),
        );
        let (w, u) = (window.clone(), update.clone());
        d.busy = Arc::new(move || w.load(SeqCst) || u.load(SeqCst));
        // What the schedule's own flag said while its install ran.
        let me: Arc<Mutex<Option<Updates>>> = Arc::default();
        let during: Arc<Mutex<Vec<bool>>> = Arc::default();
        let (handle, seen) = (me.clone(), during.clone());
        d.install = Arc::new(
            move |version: String| -> BoxFuture<'static, CmdResult<String>> {
                let flag = handle
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|u| u.cli_installing().load(SeqCst));
                seen.lock().unwrap().extend(flag);
                Box::pin(async move { Ok(version) })
            },
        );
        let updates = open(dir.path(), d);
        *me.lock().unwrap() = Some(updates.clone());

        updates.check(true).await;
        assert!(
            during.lock().unwrap().is_empty(),
            "not under Connect's update"
        );
        assert!(!updates.cli_installing().load(SeqCst), "let go unused");

        update.store(false, SeqCst);
        updates.tick(now() + 60);
        updates.settled().await;
        assert_eq!(*during.lock().unwrap(), [true], "held while it installs");
        assert!(!updates.cli_installing().load(SeqCst), "let go after it");
        assert_eq!(updates.view().cli.current.as_deref(), Some("0.17.6"));
        me.lock().unwrap().take();
    }

    #[tokio::test]
    async fn a_failed_round_tells_nothing() {
        let dir = tempfile::tempdir().unwrap();
        // An earlier check found both, and nobody was told then.
        let saved = UpdatesFile {
            app: state::AppVersions {
                latest: Some("3.1.0".into()),
                ..Default::default()
            },
            cli: state::CliVersions {
                current: Some("0.17.5".into()),
                latest: Some("0.17.6".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        state::save(&dir.path().join("updates.json"), &saved).unwrap();
        let fake = Arc::new(Fake::default());
        let updates = open(dir.path(), deps(OFFLINE, true, &fake));
        let view = updates.check(true).await;
        assert_eq!(view.failures, 1);
        assert!(fake.told().is_empty(), "nothing this check learned");
    }

    #[tokio::test]
    async fn an_install_connect_ran_elsewhere_is_recorded_without_a_check() {
        let dir = tempfile::tempdir().unwrap();
        let (base, hits) = serve(Duration::ZERO).await;
        let fake = Arc::new(Fake::default());
        fake.busy.store(true, SeqCst);
        let updates = open(dir.path(), deps(&base, false, &fake));
        // A check found 0.17.6 while setup ran, so its install waits.
        updates.check(true).await;
        let checked = hits.load(SeqCst);
        // The "too old" Update installs it first.
        updates.record_cli("0.17.6".into());
        let view = updates.view();
        assert_eq!(view.cli.current.as_deref(), Some("0.17.6"));
        assert_eq!(view.cli.updated_from.as_deref(), Some("0.17.5"));
        assert!(view.cli.updated_at.is_some());
        let heard = updates.events().last().unwrap().clone();
        assert_eq!(heard.cli.current.as_deref(), Some("0.17.6"));
        let saved = state::load(&dir.path().join("updates.json"));
        assert_eq!(saved.cli.current.as_deref(), Some("0.17.6"));
        assert_eq!(hits.load(SeqCst), checked, "no check");
        // The install the check found is done: nothing runs once CodeMie is free.
        fake.busy.store(false, SeqCst);
        updates.tick(now() + 60);
        updates.settled().await;
        assert!(fake.installs().is_empty());

        // A first download, with nothing known yet: only the version.
        let dir = tempfile::tempdir().unwrap();
        let updates = open(dir.path(), deps(OFFLINE, false, &Arc::default()));
        updates.record_cli("0.17.5".into());
        let cli = updates.view().cli;
        assert_eq!(cli.current.as_deref(), Some("0.17.5"));
        assert_eq!((cli.updated_from, cli.updated_at), (None, None));
    }

    #[tokio::test]
    async fn a_panicking_round_ends_and_the_schedule_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let (base, hits) = serve(Duration::ZERO).await;
        let mut d = deps(&base, false, &Arc::default());
        d.install = Arc::new(|_: String| -> BoxFuture<'static, CmdResult<String>> {
            Box::pin(async { panic!("the install blew up") })
        });
        let updates = open(dir.path(), d);
        let answer = |updates: Updates| async move {
            tokio::time::timeout(Duration::from_secs(10), updates.check(true))
                .await
                .expect("the waiter got an answer")
        };
        let view = answer(updates.clone()).await;
        let error = view.last_error.clone().unwrap_or_default();
        assert!(error.contains("stopped unexpectedly"), "{error}");
        assert!(view.app.error.is_some() && view.cli.error.is_some());
        assert!(!view.checking);
        // The schedule isn't stuck: the next check runs.
        let view = answer(updates.clone()).await;
        assert_eq!(hits.load(SeqCst), 4);
        assert!(!view.checking);
    }

    #[test]
    fn installable_follows_the_signing_team_read_once() {
        let dir = tempfile::tempdir().unwrap();
        let reads = Arc::new(AtomicUsize::new(0));
        let counted = reads.clone();
        let mut d = deps(OFFLINE, false, &Arc::default());
        d.team = Arc::new(move || {
            counted.fetch_add(1, SeqCst);
            None
        });
        let updates = open(dir.path(), d);
        // An unsigned copy (a dev build) can't install a release of itself on macOS.
        assert_eq!(updates.view().installable, !cfg!(target_os = "macos"));
        assert_eq!(updates.team(), None);
        updates.view();
        assert_eq!(reads.load(SeqCst), 1, "codesign runs once per launch");

        let dir = tempfile::tempdir().unwrap();
        let updates = open(dir.path(), deps(OFFLINE, false, &Arc::default()));
        assert!(updates.view().installable);
        assert_eq!(updates.team().as_deref(), Some("ABCDE12345"));
    }

    #[test]
    fn cli_versions_order_prereleases_before_their_release() {
        assert!(is_newer_cli("0.18.0-beta.1", "0.18.0"));
        assert!(!is_newer_cli("0.18.0", "0.18.0-beta.1"));
        assert!(is_newer_cli("0.17.6", "0.18.0-beta.1"));
        assert!(!is_newer_cli("0.18.0-beta.1", "0.17.9"));
        assert!(is_newer_cli("0.17.9", "0.17.10"));
        assert!(!is_newer_cli("0.17.6", "0.17.6"));
        assert!(!is_newer_cli("0.17.6", "latest"));
        // What the numeric compare got wrong: it reads 0.18.0-beta.1 as 0.18.1.
        assert!(is_newer_version("0.18.0", "0.18.0-beta.1"));
    }

    #[test]
    fn defer_keeps_later_and_skip_and_refuses_other_keys() {
        let dir = tempfile::tempdir().unwrap();
        let updates = open(dir.path(), deps(OFFLINE, false, &Arc::default()));
        let view = updates
            .defer("update:app", Some(1_800_086_400), None)
            .unwrap();
        assert_eq!(
            view.deferred["update:app"],
            Deferral {
                until: Some(1_800_086_400),
                skip: None
            }
        );
        let view = updates
            .defer("update:cli", None, Some("0.17.6".into()))
            .unwrap();
        assert_eq!(view.deferred["update:cli"].skip.as_deref(), Some("0.17.6"));
        assert!(updates.defer("agent-old:claude", Some(1), None).is_ok());
        for bad in ["evil", "agent-old:", "agent-old:a b", "update:app "] {
            assert_eq!(
                updates.defer(bad, Some(1), None).unwrap_err().code,
                "validation",
                "{bad}"
            );
        }
        // Neither: the item is back.
        let view = updates.defer("update:app", None, None).unwrap();
        assert!(!view.deferred.contains_key("update:app"));
        let saved: UpdatesFile = state::load(&dir.path().join("updates.json"));
        assert_eq!(saved.deferred.len(), 2);
        assert_eq!(updates.events().len(), 4, "the window heard every change");
    }

    #[test]
    fn the_version_is_the_last_line_the_cli_printed() {
        assert_eq!(printed_version("0.17.5\n").as_deref(), Some("0.17.5"));
        assert_eq!(
            printed_version("\nRunning 2 migration(s)...\n\n0.17.6\n").as_deref(),
            Some("0.17.6")
        );
        assert_eq!(
            printed_version("v0.18.0-beta.1").as_deref(),
            Some("0.18.0-beta.1")
        );
        assert_eq!(printed_version("command not found: codemie\n"), None);
        assert_eq!(printed_version(""), None);
    }

    #[test]
    fn contract_fixtures_updates_status() {
        let dir = tempfile::tempdir().unwrap();
        let checked = 1_800_000_000;
        let file = UpdatesFile {
            app: state::AppVersions {
                current: Some("3.0.0".into()),
                latest: Some("3.1.0".into()),
                url: Some("https://github.com/codemie-ai/codemie-connect/releases/download/v3.1.0/CodeMie-Connect-3.1.0-aarch64.dmg".into()),
                notes: None,
                checked_at: Some(checked),
                error: None,
            },
            cli: state::CliVersions {
                current: Some("0.17.6".into()),
                latest: Some("0.17.6".into()),
                own: false,
                updated_from: Some("0.17.5".into()),
                updated_at: Some(checked + 40),
                checked_at: Some(checked),
                error: None,
                waiting: None,
            },
            checked_at: Some(checked),
            attempted_at: Some(checked),
            failures: 0,
            last_error: None,
            notified: [("update:app".to_string(), "3.1.0".to_string())].into(),
            deferred: [(
                "update:app".to_string(),
                Deferral {
                    until: Some(checked + 86_400),
                    skip: None,
                },
            )]
            .into(),
        };
        // Launched 1000 s before that check: the state as this run of Connect has it.
        let updates = Updates::open(
            None,
            dir.path(),
            deps(OFFLINE, false, &Arc::default()),
            checked - 1000,
            "3.0.0",
        );
        updates.0.state.lock().unwrap().file = file;
        let value = serde_json::to_value(updates.view()).unwrap();
        assert!(value.get("notified").is_none(), "the window never sees it");
        crate::plugins::testkit::contract_fixture("updates-status.json", &value);
    }
}
