//! The `PluginManager` (DESIGN 7.2): it starts after `Core`, loads every enabled plugin's host
//! half into the `PluginHost` with Connect's `Services`, and reloads when the registry changes
//! (install, update, enable, disable, remove, reset). It gives `Core` its event sink, keeps
//! Today's plugin records to the plugins that are on, and on its tick asks the plugins' widget
//! and work-row providers (on load, after `refresh`, after `changed()`), refreshes what
//! `ctx.profiles()` answers, and starts again plugins stopped for a fault.
use super::host::{ErrorCode, Grants, HostError, Limits, PluginHost};
use super::manifest::WidgetDef;
use super::registry::{Installed, PluginPaths, Registry};
use super::services::checks::{CheckAnswer, CheckDef};
use super::services::events::HostEvents;
use super::services::signin::{self, GhCli};
use super::services::today::{validate_widget_data, widget_record, work_record};
use super::services::{http, lock, FolderPicker, Granted, Outside, Services};
use crate::workspace::plugin_data::{AskError, ReplySourceInfo};
use crate::workspace::reply_context::validate::{validate_playbooks, PlaybookItem};
use crate::workspace::Core;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WidgetAsk {
    pub key: String,
    pub plugin: String,
    pub widget: String,
    #[serde(default)]
    pub size: Option<String>,
    #[serde(default)]
    pub height: Option<u8>,
    #[serde(default)]
    pub params: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WidgetAnswer {
    pub key: String,
    pub plugin: String,
    pub plugin_name: String,
    pub widget: String,
    pub kind: String,
    pub label: String,
    pub size: String,
    pub height: u8,
    pub data: Option<Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unscoped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A check's input, for the UI (DESIGN item 2): never the pattern a plugin gave it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OfferedCheckInput {
    pub name: String,
    pub description: String,
}

/// A fact-checking role offered to a workflow's "Checks" step (DESIGN item 2).
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OfferedCheck {
    pub plugin: String,
    pub id: String,
    pub label: String,
    pub input: OfferedCheckInput,
}

/// How often the manager looks after its plugins.
const TICK: Duration = Duration::from_secs(2);
/// A provider answers within this (PLUGIN-ENGINE.md §4.1).
const PROVIDER_ANSWER: Duration = Duration::from_secs(5);
/// A provider asked again after `changed()` no sooner than this.
const CHANGED_AFTER: Duration = Duration::from_secs(10);
/// Work rows are asked again this often; a widget after its `refresh` (60 s at least).
const WORK_REFRESH: Duration = Duration::from_secs(60);
/// `ctx.profiles()` is detected again this often.
const PROFILES_REFRESH: Duration = Duration::from_secs(60);
/// The longest a call for a plugin not loaded yet waits for the reloads asked for to finish.
const LOAD_WAIT: Duration = Duration::from_secs(30);
/// A check answers within this, counted from when it is reached: the wait for the plugin's
/// check guard and the answer both count (spec Design 5).
const CHECK_BUDGET: Duration = Duration::from_secs(30);
/// A check's plugin isn't loaded (off, removed, or Connect's plugins stopped).
const NOT_AVAILABLE: &str = "the plugin is not available";
/// A check didn't answer within `CHECK_BUDGET`.
fn no_answer_in_time() -> CheckAnswer {
    CheckAnswer::error(format!(
        "the plugin didn't answer within {} s",
        CHECK_BUDGET.as_secs()
    ))
}
/// What the window hears when a reload finished: it reads the installed list again.
const RELOADED_EVENT: &str = "plugins:reloaded";

/// Weak bridge allowing `Core` (e.g. `notes_job`) to invoke a plugin command asynchronously after
/// workspace locks are dropped, without creating an `Arc` cycle.
struct ManagerCaller(std::sync::Weak<PluginManager>);

impl crate::workspace::plugin_data::PluginCaller for ManagerCaller {
    fn call_plugin(
        &self,
        plugin: &str,
        command: &str,
        args: Value,
    ) -> BoxFuture<'static, Result<Value, String>> {
        let Some(manager) = self.0.upgrade() else {
            return Box::pin(async { Err("not_found: plugin manager stopped".into()) });
        };
        let plugin = plugin.to_string();
        let command = command.to_string();
        Box::pin(async move {
            manager
                .call(&plugin, &command, args)
                .await
                .map_err(|e| format!("{}: {}", e.code.as_str(), e.message))
        })
    }

    fn ask_check(
        &self,
        plugin: &str,
        id: &str,
        value: &str,
        cancel: CancellationToken,
    ) -> BoxFuture<'static, Option<CheckAnswer>> {
        let deadline = Instant::now() + CHECK_BUDGET;
        let Some(manager) = self.0.upgrade() else {
            return Box::pin(async { Some(CheckAnswer::error(NOT_AVAILABLE)) });
        };
        let (plugin, id, value) = (plugin.to_string(), id.to_string(), value.to_string());
        Box::pin(async move {
            manager
                .ask_check(&plugin, &id, &value, deadline, cancel)
                .await
        })
    }

    fn check_defs(&self, plugin: &str, id: &str) -> Option<CheckDef> {
        self.0.upgrade()?.check_def(plugin, id).ok()
    }

    fn stop_scripts(&self) {
        if let Some(manager) = self.0.upgrade() {
            manager.services.scripts.kill_all();
        }
    }

    fn active_scripts(&self) -> usize {
        self.0
            .upgrade()
            .map_or(0, |manager| manager.services.scripts.in_flight())
    }

    fn ask_reply_source(
        &self,
        plugin: &str,
        source_id: &str,
        ask: Value,
        deadline: Instant,
    ) -> BoxFuture<'static, Result<Value, AskError>> {
        let Some(manager) = self.0.upgrade() else {
            return Box::pin(async { Err(AskError::NotLoaded) });
        };
        let (plugin, source_id) = (plugin.to_string(), source_id.to_string());
        Box::pin(async move {
            manager
                .ask_reply_source(&plugin, &source_id, ask, deadline)
                .await
        })
    }

    fn reply_sources(&self) -> Vec<ReplySourceInfo> {
        self.0
            .upgrade()
            .map(|manager| manager.reply_sources())
            .unwrap_or_default()
    }

    fn task_provider(&self) -> Option<(String, Vec<String>)> {
        self.0.upgrade()?.services.task_provider()
    }

    fn plugin_name(&self, plugin: &str) -> Option<String> {
        let manager = self.0.upgrade()?;
        let reg = Registry::load(&manager.paths).ok()?;
        let p = reg.installed.get(plugin)?;
        super::install::installed_manifest(&manager.paths, plugin, p).map(|m| m.name)
    }

    fn ask_tasks(
        &self,
        plugin: &str,
        op: &str,
        args: Value,
        deadline: Instant,
    ) -> BoxFuture<'static, Result<Value, AskError>> {
        let Some(manager) = self.0.upgrade() else {
            return Box::pin(async { Err(AskError::NotLoaded) });
        };
        let (plugin, op) = (plugin.to_string(), op.to_string());
        Box::pin(async move { manager.ask_tasks(&plugin, &op, args, deadline).await })
    }

    fn list_playbooks(
        &self,
        plugin: &str,
        deadline: Instant,
    ) -> BoxFuture<'static, Result<Vec<PlaybookItem>, AskError>> {
        let Some(manager) = self.0.upgrade() else {
            return Box::pin(async { Err(AskError::NotLoaded) });
        };
        let plugin = plugin.to_string();
        Box::pin(async move { manager.list_playbooks(&plugin, deadline).await })
    }

    fn features(&self) -> BTreeSet<String> {
        self.0
            .upgrade()
            .map(|manager| manager.features())
            .unwrap_or_default()
    }
}

/// A host error as a reply-context ask's.
fn ask_error(e: HostError) -> AskError {
    match e.code {
        ErrorCode::Timeout => AskError::Timeout,
        _ => AskError::Error(e.to_string()),
    }
}

/// What a loaded plugin was loaded from: a change to any of it reloads the plugin.
#[derive(Debug, Clone, PartialEq)]
struct LoadedFrom {
    version: String,
    hash: String,
    agreed: Vec<String>,
    withdrawn: Vec<String>,
}

impl LoadedFrom {
    fn of(p: &Installed) -> LoadedFrom {
        LoadedFrom {
            version: p.version.clone(),
            hash: p.hash.clone(),
            agreed: p.agreed.clone(),
            withdrawn: p.withdrawn.clone(),
        }
    }
}

pub struct PluginManager {
    paths: PluginPaths,
    core: Arc<Core>,
    services: Arc<Services>,
    host: Arc<PluginHost>,
    loaded: Mutex<HashMap<String, LoadedFrom>>,
    /// Why a plugin that is on didn't load.
    problems: Mutex<BTreeMap<String, String>>,
    /// When each provider (`(plugin, target)`) was last asked.
    asked: Mutex<HashMap<(String, String), Instant>>,
    profiles_at: Arc<Mutex<Option<Instant>>>,
    profiles_refreshing: Arc<std::sync::atomic::AtomicBool>,
    /// One reload at a time.
    reloading: tokio::sync::Mutex<()>,
    /// Reloads asked for that haven't finished, counted from the moment they are asked for (before
    /// their task starts): a call for a plugin not loaded yet waits for them.
    reloads: tokio::sync::watch::Sender<usize>,
    /// One check call per plugin at a time: held until the plugin really answers (or stops), not
    /// until its caller stops waiting.
    check_guards: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl PluginManager {
    pub fn new(core: Arc<Core>, outside: Outside, limits: Limits) -> Arc<PluginManager> {
        let paths = PluginPaths::new(&core.paths.data, &core.paths.private);
        let services = Services::new(paths.clone(), Some(core.clone()), outside);
        let host = Arc::new(PluginHost::with_limits(services.clone(), limits));
        services.set_host(&host);
        core.set_event_sink(Arc::new(HostEvents(Arc::downgrade(&host))));
        let manager = Arc::new(PluginManager {
            paths,
            core: core.clone(),
            services,
            host,
            loaded: Mutex::default(),
            problems: Mutex::default(),
            asked: Mutex::default(),
            profiles_at: Arc::new(Mutex::default()),
            profiles_refreshing: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            reloading: tokio::sync::Mutex::new(()),
            reloads: tokio::sync::watch::Sender::new(0),
            check_guards: Mutex::default(),
        });
        core.set_plugin_caller(Arc::new(ManagerCaller(Arc::downgrade(&manager))));
        manager
    }

    /// The app's manager: native folder picker, the GitHub CLI and the network; plugins load in
    /// the background, and the tick runs while the app does.
    pub fn start(app: &tauri::AppHandle, core: &Arc<Core>) -> Arc<PluginManager> {
        let outside = Outside {
            picker: Arc::new(NativePicker(app.clone())),
            signin: Arc::new(GhCli),
            http: http::Client::new(),
        };
        let manager = PluginManager::new(core.clone(), outside, Limits::default());
        let running = manager.clone();
        // Asked for now, so frames the window makes at start wait for it.
        let first = manager.ask_reload();
        tauri::async_runtime::spawn(async move {
            first.await;
            while !running.core.stop.load(std::sync::atomic::Ordering::Relaxed) {
                tokio::time::sleep(TICK).await;
                running.tick().await;
            }
        });
        manager
    }

    /// The registry changed: loads what is now on, unloads what is off, reloads what changed.
    pub fn on_registry_change(self: &Arc<Self>) {
        tauri::async_runtime::spawn(self.ask_reload());
    }

    /// A reload to run, counted as under way from now until it has run (or was dropped), so a
    /// frame's first call waits for it. The window is told when it finished.
    fn ask_reload(self: &Arc<Self>) -> impl std::future::Future<Output = ()> + Send + 'static {
        self.reloads.send_modify(|n| *n += 1);
        let asked = ReloadAsked(self.clone());
        async move {
            asked.0.reload().await;
            drop(asked);
        }
    }

    /// Brings the loaded plugins in line with the registry.
    pub async fn reload(&self) {
        let _one = self.reloading.lock().await;
        self.refresh_profiles_nonblocking();
        let reg = match Registry::load(&self.paths) {
            Ok(reg) => reg,
            Err(e) => {
                log::warn!("plugins: not loaded: {}", e.message);
                return;
            }
        };
        let want: BTreeMap<String, Installed> = reg
            .installed
            .into_iter()
            .filter(|(id, p)| super::valid_id(id) && p.enabled)
            .collect();
        let loaded: Vec<(String, LoadedFrom)> = lock(&self.loaded)
            .iter()
            .map(|(id, from)| (id.clone(), from.clone()))
            .collect();
        for (id, from) in loaded {
            if want.get(&id).is_none_or(|p| LoadedFrom::of(p) != from) {
                self.unload(&id).await;
            }
        }
        let keep: Vec<String> = want.keys().cloned().collect();
        if let Err(e) = self.core.plugin_keep_only(&keep) {
            log::warn!(
                "plugins: Today's items of plugins that are off stay: {}",
                e.message
            );
        }
        lock(&self.problems).retain(|id, _| want.contains_key(id));
        for (id, p) in &want {
            if lock(&self.loaded).contains_key(id) {
                if let Ok(granted) = Granted::of(&self.paths, id, p) {
                    self.services.register(granted);
                }
            } else {
                self.load(id, p).await;
            }
        }
        // The picker asks every plugin for its playbooks again.
        self.core.forget_plugin_playbooks();
    }

    async fn load(&self, id: &str, p: &Installed) {
        let granted = match Granted::of(&self.paths, id, p) {
            Ok(g) => g,
            Err(why) => return self.problem(id, why),
        };
        let main = granted.main.as_ref().map(|m| granted.dir.join(m));
        let grants = Grants::from_uses(&granted.uses);
        self.services.register(granted);
        if let Some(main) = main {
            if let Err(e) = self.host.load(id, &main, grants).await {
                self.services.forget(id);
                let _ = self.core.plugin_delete(None, &format!("{id}:"), true);
                return self.problem(id, e.to_string());
            }
        }
        lock(&self.problems).remove(id);
        lock(&self.loaded).insert(id.to_string(), LoadedFrom::of(p));
        log::info!("[plugin:{id}] loaded {}", p.version);
    }

    /// Closes script admission and stops running scripts of plugin `id` before its files or data
    /// are replaced or deleted, returning a pause token owned by this retirement operation.
    pub fn pause_plugin_scripts(&self, id: &str) -> u64 {
        self.services.scripts.pause_and_drain(id)
    }

    /// Releases a retirement operation's pause token on plugin `id`.
    pub fn resume_plugin_scripts(&self, id: &str, token: u64) {
        self.services.scripts.resume_plugin(id, token);
    }

    async fn unload(&self, id: &str) {
        self.services.scripts.kill_plugin(id);
        self.host.unload(id).await;
        self.services.forget(id);
        lock(&self.loaded).remove(id);
        lock(&self.asked).retain(|(p, _), _| p != id);
        lock(&self.check_guards).remove(id);
        if let Err(e) = self.core.plugin_delete(None, &format!("{id}:"), true) {
            log::warn!("[plugin:{id}] its Today items stay: {}", e.message);
        }
        log::info!("[plugin:{id}] unloaded");
    }

    fn problem(&self, id: &str, why: String) {
        log::warn!("[plugin:{id}] didn't load: {why}");
        lock(&self.problems).insert(id.to_string(), why);
    }

    /// Why each plugin that is on didn't load.
    pub fn problems(&self) -> BTreeMap<String, String> {
        lock(&self.problems).clone()
    }

    /// Reloads asked for that haven't finished: 0 once the manager has settled.
    pub fn reloads_pending(&self) -> usize {
        *self.reloads.borrow()
    }

    /// The installed plugins as `(id, version, on)`, or why the list can't be read.
    pub fn installed(&self) -> Result<Vec<(String, String, bool)>, String> {
        Registry::load(&self.paths)
            .map(|reg| {
                reg.installed
                    .into_iter()
                    .map(|(id, p)| (id, p.version, p.enabled))
                    .collect()
            })
            .map_err(|e| e.message)
    }

    /// The Connect features plugins turn on: those of plugins installed, on and agreed to
    /// (`features::active`).
    pub fn features(&self) -> BTreeSet<String> {
        super::features::active(&self.paths, env!("CARGO_PKG_VERSION"))
    }

    /// The ids of the loaded plugins.
    pub fn loaded(&self) -> Vec<String> {
        let mut ids: Vec<String> = lock(&self.loaded).keys().cloned().collect();
        ids.sort();
        ids
    }

    /// Runs a plugin's command for the window (its client half, a widget's or an Inbox item's
    /// button).
    pub async fn call(&self, id: &str, command: &str, args: Value) -> Result<Value, HostError> {
        self.call_with_files(id, command, args, &[]).await
    }

    /// `call`, with the files the user handed the plugin (`ctx.call(cmd, args, {files})`): ids of
    /// its own handles, each checked again here.
    pub async fn call_with_files(
        &self,
        id: &str,
        command: &str,
        args: Value,
        files: &[String],
    ) -> Result<Value, HostError> {
        let handed = {
            let handles = lock(&self.services.files);
            files
                .iter()
                .map(|f| handles.handle_of(id, f))
                .collect::<Result<Vec<_>, _>>()?
        };
        if !lock(&self.loaded).contains_key(id) {
            // A frame made on install, update, turning on or at start can call before the reload
            // that loads its host half is done (it detects Claude first): it waits for it.
            let mut reloads = self.reloads.subscribe();
            let _ = tokio::time::timeout(LOAD_WAIT, reloads.wait_for(|n| *n == 0)).await;
        }
        if !lock(&self.loaded).contains_key(id) {
            return Err(HostError::new(
                ErrorCode::NotFound,
                format!("“{id}” isn't on in Connect"),
            ));
        }
        if handed.is_empty() {
            self.host.call(id, command, args).await
        } else {
            self.host.call_with_files(id, command, args, handed).await
        }
    }

    /// Asks one reply-context source of `plugin` by `deadline` (`PluginCaller::ask_reply_source`).
    /// Never waits for a reload: a plugin not loaded, or any reload pending, is `NotLoaded` at
    /// once. `ask.text` goes only while the installed record, read now, grants it.
    pub(crate) async fn ask_reply_source(
        &self,
        plugin: &str,
        source_id: &str,
        mut ask: Value,
        deadline: Instant,
    ) -> Result<Value, AskError> {
        let text = self.reply_ready(plugin).await?;
        if !text {
            if let Some(o) = ask.as_object_mut() {
                o.remove("text");
            }
        }
        let provider = format!("replyContext.source:{source_id}");
        self.host
            .ask_by(plugin, &provider, ask, deadline)
            .await
            .map_err(ask_error)
    }

    /// Asks `plugin`'s task provider for `tasks:{op}` by `deadline` (`PluginCaller::ask_tasks`).
    /// Never waits for a reload: a plugin not loaded, or any reload pending, is `NotLoaded`.
    pub(crate) async fn ask_tasks(
        &self,
        plugin: &str,
        op: &str,
        args: Value,
        deadline: Instant,
    ) -> Result<Value, AskError> {
        if self.reloads_pending() > 0 || !lock(&self.loaded).contains_key(plugin) {
            return Err(AskError::NotLoaded);
        }
        self.host
            .ask_by(plugin, &format!("tasks:{op}"), args, deadline)
            .await
            .map_err(|e| match e.code {
                // The host's own `not_found` (stopped, or nothing provides the op) is not the
                // plugin's `not_found:`; it reads as a plugin not loaded.
                ErrorCode::NotFound => AskError::NotLoaded,
                _ => ask_error(e),
            })
    }

    /// The plugin's `playbooks()` listing by `deadline`, validated; nothing is cached here
    /// (`Core` caches the picker's listing and forgets it on every reload).
    pub(crate) async fn list_playbooks(
        &self,
        plugin: &str,
        deadline: Instant,
    ) -> Result<Vec<PlaybookItem>, AskError> {
        self.reply_ready(plugin).await?;
        if !self.services.reply_has_playbooks(plugin) {
            return Ok(Vec::new());
        }
        self.host
            .ask_by(plugin, "replyContext.playbooks", json!({}), deadline)
            .await
            .map(validate_playbooks)
            .map_err(ask_error)
    }

    /// The reply-context sources the loaded plugins registered, each with its plugin's install
    /// identity (`<installed_at>@<version>`) read from the registry now. An unreadable registry
    /// lists nothing, so every source entry reads off.
    fn reply_sources(&self) -> Vec<ReplySourceInfo> {
        let reg = match Registry::load(&self.paths) {
            Ok(reg) => reg,
            Err(e) => {
                log::warn!("plugins: no reply sources listed: {}", e.message);
                return Vec::new();
            }
        };
        let mut out = Vec::new();
        for plugin in self.services.reply_plugins() {
            let Some(p) = reg.installed.get(&plugin) else {
                continue;
            };
            let install = format!("{}@{}", p.installed_at, p.version);
            for s in self.services.reply_sources(&plugin) {
                out.push(ReplySourceInfo {
                    plugin: plugin.clone(),
                    source: s.id,
                    name: s.name,
                    private: Some(s.private),
                    install: install.clone(),
                });
            }
        }
        out
    }

    /// Whether `plugin` may be asked for reply context now, without waiting, and whether its
    /// current installed record grants `replyContext.text`.
    async fn reply_ready(&self, plugin: &str) -> Result<bool, AskError> {
        if self.reloads_pending() > 0 || !lock(&self.loaded).contains_key(plugin) {
            return Err(AskError::NotLoaded);
        }
        // Read on every ask (the grant is never cached), off the async thread.
        let paths = self.paths.clone();
        let plugin = plugin.to_string();
        tokio::task::spawn_blocking(move || {
            let reg = Registry::load(&paths).map_err(|e| AskError::Error(e.message))?;
            let p = reg
                .installed
                .get(&plugin)
                .filter(|p| p.enabled)
                .ok_or(AskError::NotLoaded)?;
            let granted = Granted::of(&paths, &plugin, p).map_err(AskError::Error)?;
            Ok(granted.flag("replyContext", "text"))
        })
        .await
        .map_err(|e| AskError::Error(e.to_string()))?
    }

    /// The user pressed Choose folder for a marketplace on this computer: the folder they chose.
    /// Connect's services for the plugins, for what the window asks for a plugin's page.
    pub fn services(&self) -> &Arc<Services> {
        &self.services
    }

    pub async fn pick_market_folder(&self) -> Option<PathBuf> {
        self.services
            .pick_folder("Choose a plugin marketplace folder")
            .await
    }

    /// The user pressed Sign in (or Sign out) on a plugin's settings.
    pub async fn sign_in(&self, id: &str, host: &str, on: bool) -> Result<Value, HostError> {
        let p = self.services.granted(id)?;
        if on {
            signin::allow(&self.services, &p, host).await
        } else {
            signin::revoke(&self.services, &p, host)
        }
    }

    /// Checks offered to a workflow's "Checks" step (DESIGN item 2): each loaded, granted
    /// plugin's checks whose id its sheet named (`uses.checks.ids`) and that it actually
    /// provided, in the same loaded/granted order as `ask_widgets` below. By plugin then id.
    pub fn list_checks(&self) -> Vec<OfferedCheck> {
        let mut out = Vec::new();
        for plugin in self.loaded() {
            let Ok(p) = self.services.granted(&plugin) else {
                continue;
            };
            let ids = p.words("checks", "ids");
            if ids.is_empty() {
                continue;
            }
            for def in self.services.checks_of(&plugin) {
                if !ids.iter().any(|i| i == &def.id) {
                    continue;
                }
                out.push(OfferedCheck {
                    plugin: plugin.clone(),
                    id: def.id,
                    label: def.label,
                    input: OfferedCheckInput {
                        name: def.input.name,
                        description: def.input.description,
                    },
                });
            }
        }
        out.sort_by(|a, b| (&a.plugin, &a.id).cmp(&(&b.plugin, &b.id)));
        out
    }

    /// The check `id` of plugin `plugin` a workflow may call, or why not, in order: the plugin is
    /// loaded, it is approved for checks (`uses.checks`), its sheet named `id`, and it provided
    /// it. Never waits for a reload.
    pub fn check_def(&self, plugin: &str, id: &str) -> Result<CheckDef, &'static str> {
        if !lock(&self.loaded).contains_key(plugin) {
            return Err(NOT_AVAILABLE);
        }
        let p = self.services.granted(plugin).map_err(|_| NOT_AVAILABLE)?;
        if !p.uses.contains_key("checks") {
            return Err("the plugin is not approved for checks");
        }
        if !p.words("checks", "ids").iter().any(|i| i == id) {
            return Err("the plugin was not approved for this check");
        }
        self.services
            .check(plugin, id)
            .ok_or("this check is not offered by the plugin")
    }

    /// Asks plugin `plugin`'s check `id` about `value` by `deadline` (spec Design 5): the only
    /// way workspace code calls a check. One call per plugin at a time: the guard is held by a
    /// task of its own until the plugin answers or stops, so a call its caller gave up on still
    /// keeps the next one waiting while its script runs. `deadline` covers the wait for the
    /// guard and the answer. Every failure is an `Error` answer with its reason; `None` only when
    /// `cancel` fired.
    pub async fn ask_check(
        &self,
        plugin: &str,
        id: &str,
        value: &str,
        deadline: Instant,
        cancel: CancellationToken,
    ) -> Option<CheckAnswer> {
        if let Err(why) = self.check_def(plugin, id) {
            return Some(CheckAnswer::error(why));
        }
        let deadline = tokio::time::Instant::from_std(deadline);
        let guard = lock(&self.check_guards)
            .entry(plugin.to_string())
            .or_default()
            .clone();
        let held = tokio::select! {
            biased;
            _ = cancel.cancelled() => return None,
            held = tokio::time::timeout_at(deadline, guard.lock_owned()) => match held {
                Ok(held) => held,
                Err(_) => return Some(no_answer_in_time()),
            },
        };
        let (tell, answer) = tokio::sync::oneshot::channel();
        let host = self.host.clone();
        let (plugin, target) = (plugin.to_string(), format!("check:{id}"));
        let value = Value::String(value.to_string());
        // Not tied to this caller: dropped only once the plugin answered or stopped.
        tokio::spawn(async move {
            let answered = host.ask(&plugin, &target, value).await;
            drop(held);
            let _ = tell.send(answered);
        });
        tokio::select! {
            biased;
            _ = cancel.cancelled() => None,
            answered = tokio::time::timeout_at(deadline, answer) => Some(match answered {
                Err(_) => no_answer_in_time(),
                Ok(Err(_)) => CheckAnswer::error(NOT_AVAILABLE),
                Ok(Ok(Ok(answer))) => CheckAnswer::of_plugin(&answer),
                Ok(Ok(Err(e))) => {
                    let why = crate::workspace::prompts::sanitize_line(&e.message, 200);
                    CheckAnswer::error(if why.is_empty() {
                        "the plugin failed without a reason".to_string()
                    } else {
                        why
                    })
                }
            }),
        }
    }

    /// Evaluates a batch of dashboard or parameterized widgets on demand without writing Today's
    /// SQLite records. Cross-plugin items whose plugin is off or uninstalled are omitted cleanly.
    pub async fn ask_widgets(&self, asks: Vec<WidgetAsk>) -> Result<Vec<WidgetAnswer>, HostError> {
        if asks.len() > 24 {
            return Err(HostError::new(
                ErrorCode::Limit,
                "at most 24 widgets may be asked at once",
            ));
        }
        if self.reloads_pending() > 0 {
            let mut reloads = self.reloads.subscribe();
            let _ = tokio::time::timeout(LOAD_WAIT, reloads.wait_for(|n| *n == 0)).await;
        }

        struct Prepared {
            ask: WidgetAsk,
            p: Arc<Granted>,
            def: WidgetDef,
            size: String,
            height: u8,
            call_args: Value,
            provided: bool,
        }

        let provided_map = lock(self.services.today()).widgets.clone();
        let mut prepared = Vec::with_capacity(asks.len());
        for ask in asks {
            if !lock(&self.loaded).contains_key(&ask.plugin) {
                continue;
            }
            let Ok(p) = self.services.granted(&ask.plugin) else {
                continue;
            };
            let Some(def) = p.widgets.iter().find(|w| w.id == ask.widget).cloned() else {
                continue;
            };
            let (size, height, call_args) =
                build_widget_call_args(&def, ask.size.as_deref(), ask.height, &ask.params)?;
            let provided = provided_map
                .get(&ask.plugin)
                .is_some_and(|ws| ws.contains(&ask.widget));
            prepared.push(Prepared {
                ask,
                p,
                def,
                size,
                height,
                call_args,
                provided,
            });
        }

        let pushed_records = self
            .core
            .plugin_records("plugin_widget")
            .unwrap_or_default();

        let futures = prepared.into_iter().map(|item| {
            let host = self.host.clone();
            let pushed = pushed_records
                .iter()
                .find(|r| r.id == format!("{}:{}", item.ask.plugin, item.ask.widget))
                .and_then(|r| r.data.get("data").cloned());
            async move {
                if item.def.kind == "page" {
                    let has_pushed = pushed.is_some();
                    return WidgetAnswer {
                        key: item.ask.key,
                        plugin: item.ask.plugin,
                        plugin_name: item.p.name.clone(),
                        widget: item.ask.widget,
                        kind: item.def.kind,
                        label: item.def.label,
                        size: item.size,
                        height: item.height,
                        data: Some(pushed.unwrap_or_else(|| json!({}))),
                        unscoped: has_pushed,
                        error: None,
                    };
                }
                if !item.provided {
                    return WidgetAnswer {
                        key: item.ask.key,
                        plugin: item.ask.plugin,
                        plugin_name: item.p.name.clone(),
                        widget: item.ask.widget,
                        kind: item.def.kind,
                        label: item.def.label,
                        size: item.size,
                        height: item.height,
                        data: pushed,
                        unscoped: true,
                        error: None,
                    };
                }
                let target = format!("widget:{}", item.ask.widget);
                let asked = tokio::time::timeout(
                    PROVIDER_ANSWER,
                    host.ask(&item.ask.plugin, &target, item.call_args),
                )
                .await;
                let (data, error) = match asked {
                    Ok(Ok(Value::Null)) => (None, None),
                    Ok(Ok(val)) => match validate_widget_data(&item.def, &val) {
                        Ok(()) => (Some(val), None),
                        Err(e) => (None, Some(e.message)),
                    },
                    Ok(Err(e)) => (None, Some(e.message)),
                    Err(_) => (
                        None,
                        Some(format!(
                            "it didn't answer within {} s",
                            PROVIDER_ANSWER.as_secs()
                        )),
                    ),
                };
                WidgetAnswer {
                    key: item.ask.key,
                    plugin: item.ask.plugin,
                    plugin_name: item.p.name.clone(),
                    widget: item.ask.widget,
                    kind: item.def.kind,
                    label: item.def.label,
                    size: item.size,
                    height: item.height,
                    data,
                    unscoped: false,
                    error,
                }
            }
        });

        Ok(futures_util::future::join_all(futures).await)
    }

    /// One look after the plugins: faulted ones started again, providers asked when due, the
    /// profiles refreshed.
    pub async fn tick(&self) {
        self.host.revive_due();
        self.refresh_profiles(false);
        for (plugin, target) in self.due() {
            self.ask(&plugin, &target).await;
        }
    }

    fn refresh_profiles(&self, now: bool) {
        let due = now || lock(&self.profiles_at).is_none_or(|at| at.elapsed() >= PROFILES_REFRESH);
        if due {
            self.refresh_profiles_nonblocking();
        }
    }

    /// Updates `ctx.profiles()` synchronously when `ProfileCache` has immediate profiles (warm
    /// cache or test-pinned profiles), and otherwise seeds `default` on cold start and spawns the
    /// CLI probe in the background with zero timer wait.
    fn refresh_profiles_nonblocking(&self) {
        use std::sync::atomic::Ordering;
        if let Some(immediate) = self.core.plugin_profiles_immediate() {
            *lock(&self.profiles_at) = Some(Instant::now());
            self.services.set_profiles(immediate);
            return;
        }
        if lock(&self.profiles_at).is_none() {
            self.services.set_profiles(self.core.plugin_profiles_seed());
        }
        if self
            .profiles_refreshing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        struct Reset(Arc<std::sync::atomic::AtomicBool>);
        impl Drop for Reset {
            fn drop(&mut self) {
                self.0.store(false, std::sync::atomic::Ordering::Release);
            }
        }
        let guard = Reset(self.profiles_refreshing.clone());
        let core = self.core.clone();
        let services = self.services.clone();
        let profiles_at = self.profiles_at.clone();
        tauri::async_runtime::spawn(async move {
            let _guard = guard;
            let detected = core.plugin_profiles().await;
            *lock(&profiles_at) = Some(Instant::now());
            services.set_profiles(detected);
        });
    }

    /// The providers to ask now: never asked, said `changed()` (10 s apart at most), or past
    /// their refresh.
    fn due(&self) -> Vec<(String, String)> {
        let (targets, changed) = {
            let today = lock(self.services.today());
            (today.targets(), today.changed.clone())
        };
        let asked = lock(&self.asked);
        targets
            .into_iter()
            .filter(|t| match asked.get(t) {
                None => true,
                Some(at) => {
                    (changed.contains(t) && at.elapsed() >= CHANGED_AFTER)
                        || at.elapsed() >= self.refresh_of(t)
                }
            })
            .collect()
    }

    fn refresh_of(&self, (plugin, target): &(String, String)) -> Duration {
        let Some(widget) = target.strip_prefix("widget:") else {
            return WORK_REFRESH;
        };
        let secs = self
            .services
            .granted(plugin)
            .ok()
            .and_then(|g| g.widgets.iter().find(|w| w.id == widget)?.refresh)
            .unwrap_or(60)
            .max(60);
        Duration::from_secs(secs)
    }

    /// Asks one provider and keeps its answer for Today. A slow or failing one keeps its last
    /// answer, marked not updated.
    async fn ask(&self, plugin: &str, target: &str) {
        let key = (plugin.to_string(), target.to_string());
        lock(&self.asked).insert(key.clone(), Instant::now());
        lock(self.services.today()).changed.remove(&key);
        let Ok(p) = self.services.granted(plugin) else {
            return;
        };
        let (provider, args) = match target.strip_prefix("widget:") {
            Some(widget) => (target.to_string(), widget_args(&p, widget)),
            None => ("work".to_string(), json!({"scope": "me"})),
        };
        let asked = tokio::time::timeout(PROVIDER_ANSWER, self.host.ask(plugin, &provider, args));
        let answer = match asked.await {
            Ok(answer) => answer,
            Err(_) => Err(HostError::new(
                ErrorCode::Timeout,
                format!("it didn't answer within {} s", PROVIDER_ANSWER.as_secs()),
            )),
        };
        let id = match target.strip_prefix("widget:") {
            Some(widget) => format!("{plugin}:{widget}"),
            None => format!("{plugin}:work"),
        };
        if target.starts_with("widget:") && matches!(&answer, Ok(Value::Null)) {
            return;
        }
        if self.services.granted(plugin).is_err() {
            return;
        }
        let record = answer.and_then(|data| match target.strip_prefix("widget:") {
            Some(widget) => widget_record(&p, widget, &data),
            None => work_record(&p, &data),
        });
        let saved = match record {
            Ok(record) => self.core.plugin_put(&record),
            Err(e) => {
                log::warn!("[plugin:{plugin}] {target}: {e}");
                self.mark_stale(&id, &e.to_string())
            }
        };
        if let Err(e) = saved {
            log::warn!("[plugin:{plugin}] {target} wasn't kept: {}", e.message);
        }
    }

    fn mark_stale(&self, id: &str, why: &str) -> crate::workspace::models::Result<()> {
        let records = self.core.plugin_records("plugin_widget")?;
        if let Some(mut last) = records.into_iter().find(|r| r.id == id) {
            last.data["stale"] = json!(true);
            last.data["error"] = json!(why);
            self.core.plugin_put(&last)?;
        }
        Ok(())
    }
}

/// A reload asked for and not finished: dropped (run, or its task gone), it is no longer counted,
/// and the window reads the installed list again (what loaded, what didn't and why).
struct ReloadAsked(Arc<PluginManager>);

impl Drop for ReloadAsked {
    fn drop(&mut self) {
        self.0.reloads.send_modify(|n| *n = n.saturating_sub(1));
        self.0.core.plugins_changed();
        self.0.core.emit(RELOADED_EVENT);
    }
}

fn build_widget_call_args(
    def: &WidgetDef,
    size_override: Option<&str>,
    height_override: Option<u8>,
    param_overrides: &Map<String, Value>,
) -> Result<(String, u8, Value), HostError> {
    let size = match size_override {
        Some(sz) => {
            if !matches!(sz, "S" | "M" | "L")
                || (def.kind == "table" && sz == "S")
                || (!def.sizes.is_empty() && !def.sizes.iter().any(|s| s == sz))
            {
                return Err(HostError::new(
                    ErrorCode::PluginError,
                    format!("widget “{}” doesn't take size “{sz}”", def.id),
                ));
            }
            sz.to_string()
        }
        None => def.sizes.first().cloned().unwrap_or_else(|| "M".into()),
    };
    let height = match height_override {
        Some(1) | None => 1,
        Some(2) if def.heights.contains(&2) => 2,
        Some(h) => {
            return Err(HostError::new(
                ErrorCode::PluginError,
                format!("widget “{}” doesn't take height {h}", def.id),
            ));
        }
    };
    let mult = height as usize;
    let (base_items, base_bars) = match size.as_str() {
        "S" => (3, 4),
        "L" => (10, 12),
        _ => (5, 6),
    };
    let mut params: Map<String, Value> = def
        .params
        .iter()
        .filter(|p| !matches!(p.kind.as_str(), "thread" | "client"))
        .filter_map(|p| Some((p.key.clone(), p.default.clone()?)))
        .collect();
    for (k, v) in param_overrides {
        if v.is_null() {
            continue;
        }
        let Some(pdef) = def.params.iter().find(|p| &p.key == k) else {
            return Err(HostError::new(
                ErrorCode::PluginError,
                format!("widget “{}” declares no param “{k}”", def.id),
            ));
        };
        if !super::manifest::param_value_ok(pdef, v) {
            return Err(HostError::new(
                ErrorCode::PluginError,
                format!("widget “{}” param “{k}” doesn't take that value", def.id),
            ));
        }
        params.insert(k.clone(), v.clone());
    }
    let args = json!({
        "size": size,
        "height": height,
        "fits": {
            "rows": 8 * mult,
            "items": base_items * mult,
            "bars": base_bars * mult,
        },
        "params": params,
    });
    Ok((size, height, args))
}

/// What a widget's provider is asked with: its first size, one row high, what that size draws
/// (`fits`), and its settings' defaults (`thread` and `client` settings stay unset: Connect has
/// neither).
fn widget_args(p: &Granted, widget: &str) -> Value {
    let Some(def) = p.widgets.iter().find(|w| w.id == widget) else {
        return json!({});
    };
    build_widget_call_args(def, None, None, &Map::new())
        .map(|(_, _, args)| args)
        .unwrap_or_else(|_| json!({}))
}

/// The address boxes Connect's window has open for plugins (`http.askAddress`), by ask.
type Asks =
    std::sync::Mutex<std::collections::HashMap<u64, tokio::sync::oneshot::Sender<Option<String>>>>;
fn asks() -> &'static Asks {
    static ASKS: std::sync::OnceLock<Asks> = std::sync::OnceLock::new();
    ASKS.get_or_init(Default::default)
}
/// An address box goes unanswered this long at most.
const ASK_WAIT: Duration = Duration::from_secs(600);

/// What the user typed in the window's address box `ask` (`None`: cancelled). Whether a box was
/// waiting for it.
pub fn answer_address(ask: u64, url: Option<String>) -> bool {
    let waiting = lock(asks()).remove(&ask);
    waiting.is_some_and(|tx| tx.send(url).is_ok())
}

/// The folder picker over the main window (the data-folder picker's way, DESIGN 8).
struct NativePicker(tauri::AppHandle);

impl FolderPicker for NativePicker {
    #[cfg(any(target_os = "macos", windows))]
    fn pick(&self, title: String) -> BoxFuture<'static, Option<PathBuf>> {
        use tauri::Manager;
        let app = self.0.clone();
        Box::pin(async move {
            let window = app.get_webview_window("main")?;
            let (tx, rx) = tokio::sync::oneshot::channel();
            app.run_on_main_thread(move || {
                // The user may make a new folder in it (a new vault), as in Echo.
                let picking = rfd::AsyncFileDialog::new()
                    .set_parent(&window)
                    .set_title(&title)
                    .set_can_create_directories(true)
                    .pick_folder();
                tauri::async_runtime::spawn(async move {
                    let _ = tx.send(picking.await);
                });
            })
            .ok()?;
            rx.await
                .ok()
                .flatten()
                .map(|folder| folder.path().to_path_buf())
        })
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    fn pick(&self, _title: String) -> BoxFuture<'static, Option<PathBuf>> {
        Box::pin(async { None })
    }

    /// Connect's own box in the main window (`plugins:ask-address`), answered by
    /// `plugins_request address_answer`.
    fn ask_address(&self, name: String) -> BoxFuture<'static, Option<String>> {
        use tauri::Emitter;
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let app = self.0.clone();
        Box::pin(async move {
            let ask = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (tx, rx) = tokio::sync::oneshot::channel();
            lock(asks()).insert(ask, tx);
            if app
                .emit_to(
                    "main",
                    "plugins:ask-address",
                    json!({"ask": ask, "plugin": name}),
                )
                .is_err()
            {
                lock(asks()).remove(&ask);
                return None;
            }
            let answer = tokio::time::timeout(ASK_WAIT, rx).await;
            lock(asks()).remove(&ask);
            answer.ok().and_then(Result::ok).flatten()
        })
    }

    #[cfg(any(target_os = "macos", windows))]
    fn pick_files(
        &self,
        title: String,
        multiple: bool,
        exts: Vec<String>,
    ) -> BoxFuture<'static, Vec<PathBuf>> {
        use tauri::Manager;
        let app = self.0.clone();
        Box::pin(async move {
            let Some(window) = app.get_webview_window("main") else {
                return Vec::new();
            };
            let (tx, rx) = tokio::sync::oneshot::channel();
            let shown = app.run_on_main_thread(move || {
                let mut dialog = rfd::AsyncFileDialog::new()
                    .set_parent(&window)
                    .set_title(&title);
                if !exts.is_empty() {
                    dialog = dialog.add_filter("Files", &exts);
                }
                tauri::async_runtime::spawn(async move {
                    let picked = if multiple {
                        dialog.pick_files().await.unwrap_or_default()
                    } else {
                        dialog.pick_file().await.into_iter().collect()
                    };
                    let _ = tx.send(picked);
                });
            });
            if shown.is_err() {
                return Vec::new();
            }
            rx.await
                .unwrap_or_default()
                .into_iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::plugins::registry::Source;
    use crate::plugins::services::testing::{FakeGh, Picked};
    use crate::workspace::test_core;

    pub struct Setup {
        _dir: tempfile::TempDir,
        pub core: Arc<Core>,
        pub manager: Arc<PluginManager>,
    }

    impl Setup {
        pub fn new(
            runner: Arc<FakeRunner>,
            profiles: Vec<crate::ai::profiles::AiProfile>,
        ) -> Setup {
            let dir = tempfile::tempdir().unwrap();
            let core = test_core(dir.path(), runner, profiles);
            Self::with_dir(dir, core)
        }

        /// A plugin manager over a core a test built itself (its workspace caller is this
        /// manager).
        pub fn over(core: Arc<Core>) -> Setup {
            Self::with_dir(tempfile::tempdir().unwrap(), core)
        }

        fn with_dir(dir: tempfile::TempDir, core: Arc<Core>) -> Setup {
            let outside = Outside {
                picker: Arc::new(Picked::default()),
                signin: Arc::new(FakeGh::default()),
                http: http::Client::new(),
            };
            let manager = PluginManager::new(core.clone(), outside, Limits::default());
            Setup {
                _dir: dir,
                core,
                manager,
            }
        }

        /// Installs `id` at `version` with this manifest and main.js, agreeing to all of its
        /// `uses`, and turned on or off.
        pub fn install(&self, id: &str, version: &str, manifest: Value, main: &str, enabled: bool) {
            let paths = &self.manager.paths;
            let dir = paths.installed().join(id).join(version);
            std::fs::create_dir_all(&dir).unwrap();
            let mut m = manifest;
            m["id"] = json!(id);
            m["version"] = json!(version);
            m["main"] = json!("main.js");
            if m.get("name").is_none() {
                m["name"] = json!(format!("{id} plugin"));
            }
            std::fs::write(dir.join("echo-plugin.json"), m.to_string()).unwrap();
            std::fs::write(dir.join("main.js"), main).unwrap();
            let mut agreed: Vec<String> = m["uses"]
                .as_object()
                .map(|u| u.keys().cloned().collect())
                .unwrap_or_default();
            // Installed as Settings does: the whole sheet agreed, the tasks role's line too.
            if m["provides"]
                .as_array()
                .is_some_and(|p| p.iter().any(|r| r == "tasks"))
            {
                agreed.push(crate::plugins::capabilities::TASKS_KEY.into());
            }
            Registry::update(paths, |r| {
                r.installed.insert(
                    id.to_string(),
                    Installed {
                        version: version.into(),
                        market: "acme".into(),
                        source: Source::Local {
                            path: "/tmp/acme".into(),
                        }
                        .text(),
                        commit: None,
                        hash: format!("{id}-{version}"),
                        enabled,
                        agreed,
                        agreed_text: Default::default(),
                        withdrawn: Vec::new(),
                        namespace: None,
                        installed_at: crate::plugins::registry::now(),
                    },
                );
                Ok(())
            })
            .unwrap();
        }

        pub fn set_enabled(&self, id: &str, on: bool) {
            Registry::update(&self.manager.paths, |r| {
                r.installed.get_mut(id).unwrap().enabled = on;
                Ok(())
            })
            .unwrap();
        }
    }

    const PING: &str = r#"
        export function apply(ctx) {
          ctx.command('ping', () => 'pong v1')
          ctx.inbox.set('hello', { title: 'Hello from v1' })
        }
    "#;

    /// A plugin installed before Connect judged it at load is judged again: one needing a
    /// feature Connect lacks gets the install sentence and nothing registered.
    #[tokio::test]
    async fn a_plugin_needing_a_feature_connect_lacks_is_not_run() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "needy",
            "1.0.0",
            json!({"requires": ["sessions"]}),
            PING,
            true,
        );
        s.manager.reload().await;
        assert!(s.manager.loaded().is_empty());
        assert_eq!(
            s.manager.problems()["needy"],
            "It needs sessions, which Connect doesn't have."
        );
        assert!(s.manager.services().granted("needy").is_err());
    }

    /// A task provider loads, and its operations make it Connect's task provider (AC1).
    #[tokio::test]
    async fn a_task_provider_plugin_loads_and_is_the_provider() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "todo",
            "1.0.0",
            json!({"requires": ["tasks_provider"], "provides": ["tasks"]}),
            "export function apply(ctx) { ctx.tasks.provide({ list() { return [] }, status() { return {} } }) }",
            true,
        );
        s.manager.reload().await;
        assert_eq!(s.manager.loaded(), ["todo"]);
        assert!(
            s.manager.problems().is_empty(),
            "{:?}",
            s.manager.problems()
        );
        assert_eq!(
            s.manager.services().task_provider(),
            Some(("todo".into(), vec!["status".into(), "list".into()]))
        );
    }

    /// The caller finds the task provider and asks its `list`; an unloaded plugin is `NotLoaded`;
    /// a provider with no `list` isn't offered.
    #[tokio::test]
    async fn ask_tasks_reaches_the_list_provider() {
        use crate::workspace::plugin_data::PluginCaller;
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "todo",
            "1.0.0",
            json!({"requires": ["tasks_provider"], "provides": ["tasks"]}),
            "export function apply(ctx) { ctx.tasks.provide({ list() { return [1] } }) }",
            true,
        );
        s.manager.reload().await;
        let c = caller(&s);
        assert_eq!(
            c.task_provider(),
            Some(("todo".into(), vec!["list".into()]))
        );
        assert_eq!(
            c.ask_tasks("todo", "list", json!({}), soon(10_000)).await,
            Ok(json!([1]))
        );
        assert_eq!(
            c.ask_tasks("nope", "list", json!({}), soon(10_000)).await,
            Err(AskError::NotLoaded)
        );
        s.manager.reloads.send_modify(|n| *n += 1);
        assert_eq!(
            c.ask_tasks("todo", "list", json!({}), soon(10_000)).await,
            Err(AskError::NotLoaded)
        );
        s.manager.reloads.send_modify(|n| *n -= 1);

        s.install(
            "nolist",
            "1.0.0",
            json!({"requires": ["tasks_provider"], "provides": ["tasks"]}),
            "export function apply(ctx) { ctx.tasks.provide({ status() { return {} } }) }",
            true,
        );
        s.set_enabled("todo", false);
        s.manager.reload().await;
        assert_eq!(c.task_provider(), None);
    }

    /// A host `not_found` (nothing provides the op) is `NotLoaded`, not an error string.
    #[tokio::test]
    async fn ask_tasks_host_not_found_is_not_loaded() {
        use crate::workspace::plugin_data::PluginCaller;
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "todo",
            "1.0.0",
            json!({"requires": ["tasks_provider"], "provides": ["tasks"]}),
            "export function apply(ctx) { ctx.tasks.provide({ list() { return [1] } }) }",
            true,
        );
        s.manager.reload().await;
        let c = caller(&s);
        assert_eq!(
            c.ask_tasks("todo", "update", json!({}), soon(10_000)).await,
            Err(AskError::NotLoaded)
        );
    }

    #[tokio::test]
    async fn manager_loads_enabled_and_reloads_on_change() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install("hello", "1.0.0", json!({}), PING, true);
        s.install("idle", "1.0.0", json!({}), PING, false);
        s.install(
            "broken",
            "1.0.0",
            json!({}),
            "export function nope() {}",
            true,
        );
        s.manager.reload().await;
        assert_eq!(s.manager.loaded(), ["hello"]);
        assert!(
            s.manager.problems()["broken"].contains("apply"),
            "{:?}",
            s.manager.problems()
        );
        assert_eq!(
            s.manager.call("hello", "ping", Value::Null).await,
            Ok(json!("pong v1"))
        );
        assert_eq!(
            s.manager
                .call("idle", "ping", Value::Null)
                .await
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );
        let items = |core: &Core| -> Vec<String> {
            core.plugin_records("plugin_item")
                .unwrap()
                .into_iter()
                .map(|r| r.id)
                .collect()
        };
        assert_eq!(items(&s.core), ["hello:inbox:hello"]);

        // Turned on and off.
        s.set_enabled("idle", true);
        s.set_enabled("hello", false);
        s.manager.reload().await;
        assert_eq!(s.manager.loaded(), ["idle"]);
        assert_eq!(
            s.manager
                .call("hello", "ping", Value::Null)
                .await
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );
        // Its Today items went with it.
        assert_eq!(items(&s.core), ["idle:inbox:hello"]);

        // An update is loaded in its place.
        let v2 = PING.replace("pong v1", "pong v2");
        s.install("idle", "1.1.0", json!({}), &v2, true);
        s.manager.reload().await;
        assert_eq!(
            s.manager.call("idle", "ping", Value::Null).await,
            Ok(json!("pong v2"))
        );
        // Removed: unloaded, and nothing of it stays on Today.
        Registry::update(&s.manager.paths, |r| {
            r.installed.remove("idle");
            Ok(())
        })
        .unwrap();
        s.manager.reload().await;
        assert!(s.manager.loaded().is_empty());
        assert!(items(&s.core).is_empty());
    }

    #[tokio::test]
    async fn a_call_made_before_a_reload_loads_its_plugin_waits_for_it() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install("hello", "1.0.0", json!({}), PING, true);
        s.install("idle", "1.0.0", json!({}), PING, false);
        // Installed, updated or turned on: the reload is asked for and the window makes the
        // frame, whose first `ctx.call` can arrive before the reload has even started.
        let reload = s.manager.ask_reload();
        let (answer, ()) = tokio::join!(s.manager.call("hello", "ping", Value::Null), reload);
        assert_eq!(answer, Ok(json!("pong v1")));
        // A plugin the reload doesn't load is still refused, once the reload is done.
        let reload = s.manager.ask_reload();
        let (refused, ()) = tokio::join!(s.manager.call("idle", "ping", Value::Null), reload);
        assert_eq!(refused.unwrap_err().code, ErrorCode::NotFound);
        // With no reload under way, a plugin that isn't loaded is refused at once.
        let at_once = tokio::time::timeout(
            Duration::from_millis(200),
            s.manager.call("idle", "ping", Value::Null),
        )
        .await
        .expect("refused without waiting");
        assert_eq!(at_once.unwrap_err().code, ErrorCode::NotFound);
    }

    /// A synthetic plugin that uses most of `ctx` (store, settings, inbox, a widget, Claude,
    /// delivery, Markdown, Connect's data, the network and folders), loaded by the manager from
    /// an installed package into the real host, with the real services over a real `Core`.
    const E2E: &str = r#"
        export async function apply(ctx) {
          ctx.store.write('state.json', JSON.stringify({ started: true }))
          ctx.inbox.set('welcome', { title: 'Try the e2e plugin', why: 'It is new',
            actions: [{ label: 'Run', command: 'run', primary: true }] })
          ctx.widgets.provide('status', () => ({ state: 'ok', title: ctx.settings.get('label') }))
          ctx.command('run', async () => {
            const out = await ctx.claude.run({ prompt: 'Say hi to Ann', title: 'Hi', tools: 'read' })
            await ctx.deliver.send('today', { title: 'Hi', markdown: out.answer, about: 'e2e' })
            const refused = async (f) => { try { await f(); return 'allowed' } catch (e) { return e.code } }
            return {
              answer: out.answer, model: out.model, actions: out.actions,
              html: ctx.markdown(out.answer + ' <b>x</b>'),
              state: JSON.parse(ctx.store.read('state.json')),
              people: ctx.echo.read('people').map((p) => p.name),
              threads: ctx.echo.read('threads'),
              host: ctx.host,
              profiles: ctx.profiles(),
              fetch: await refused(() => ctx.http.fetch('https://evil.example.com/')),
              folder: await refused(() => ctx.fs.read('/etc', 'hosts')),
              sources: await refused(() => ctx.echo.read('sources')),
              missing: [typeof ctx.sessions, typeof ctx.threads.setStage, ctx.terminal],
              hasThreads: typeof ctx.threads,
            }
          })
        }
    "#;

    #[tokio::test]
    async fn a_synthetic_plugin_uses_connects_services_through_the_real_host() {
        use crate::plugins::services::claude::tests::{answered, claude_profile};
        use crate::workspace::plugin_data::tests::{seed, source};
        let runner = Arc::new(FakeRunner::new(vec![Ok(answered("**Hi** Ann"))]));
        let s = Setup::new(runner.clone(), vec![claude_profile()]);
        seed(&s.core);
        s.core
            .repo()
            .unwrap()
            .put_record(&source(
                "m1",
                "message",
                "mail:inbox",
                1_795_000_000,
                json!({"channel": "mail", "title": "Hello", "from": "Ann Lee",
                       "fromAddress": "ann@example.test", "isMine": false, "at": 1_795_000_000}),
            ))
            .unwrap();
        s.install(
            "e2e",
            "1.0.0",
            json!({
                "uses": {"claude": {}, "deliver": {"to": ["today"]},
                         "echo": {"read": ["people", "threads"]},
                         "network": {"hosts": ["api.example.com"]}},
                "settings": [{"key": "label", "label": "Label", "type": "string", "default": "All good"}],
                "widgets": [{"id": "status", "label": "Status", "kind": "status"}]
            }),
            E2E,
            true,
        );
        s.manager.reload().await;
        assert_eq!(s.manager.loaded(), ["e2e"], "{:?}", s.manager.problems());

        let out = s.manager.call("e2e", "run", Value::Null).await.unwrap();
        assert_eq!(out["answer"], "**Hi** Ann");
        assert_eq!(out["model"], "claude-sonnet-4");
        assert_eq!(out["actions"], json!([]));
        assert_eq!(
            out["html"],
            "<p><strong>Hi</strong> Ann &lt;b&gt;x&lt;/b&gt;</p>"
        );
        assert_eq!(out["state"], json!({"started": true}));
        assert_eq!(out["people"], json!(["Ann Lee"]));
        assert_eq!(out["threads"], json!([]));
        assert_eq!(out["host"]["name"], "CodeMie Connect");
        assert_eq!(out["host"]["engine"], "1.0");
        assert_eq!(out["profiles"]["default"], "claude");
        assert_eq!(out["profiles"]["profiles"][0]["id"], "claude");
        assert_eq!(out["fetch"], "permission");
        assert_eq!(out["folder"], "permission");
        assert_eq!(out["sources"], "permission");
        assert_eq!(out["missing"], json!(["undefined", "undefined", false]));
        assert_eq!(out["hasThreads"], json!("object"));
        // The run was tool-free and recorded as the plugin's.
        assert_eq!(runner.calls()[0].purpose, "plugin");
        let runs = s.core.repo().unwrap().records_of_kind("ai_run").unwrap();
        assert_eq!(runs[0].data["plugin"], "e2e");
        assert_eq!(runs[0].data["tools"], "read");

        // Today shows its Inbox item, its delivery and (once asked) its widget.
        s.manager.tick().await;
        let snapshot = s.core.repo().unwrap().snapshot().unwrap();
        let ours: Vec<(String, String)> = snapshot
            .records
            .iter()
            .filter(|r| r.kind.starts_with("plugin_"))
            .map(|r| {
                (
                    r.kind.clone(),
                    r.data["type"].as_str().unwrap_or("").to_string(),
                )
            })
            .collect();
        for want in [
            ("plugin_item", "inbox"),
            ("plugin_item", "delivery"),
            ("plugin_widget", "widget"),
        ] {
            assert!(
                ours.contains(&(want.0.into(), want.1.into())),
                "{want:?} in {ours:?}"
            );
        }
        let widget = snapshot
            .records
            .iter()
            .find(|r| r.id == "e2e:status")
            .unwrap();
        assert_eq!(
            widget.data["data"],
            json!({"state": "ok", "title": "All good"})
        );

        // Its store is its own folder in the data root.
        let store = s.manager.paths.data_of("e2e").join("store/state.json");
        assert!(store.is_file());
    }

    #[tokio::test]
    async fn providers_are_asked_and_their_answers_kept_for_today() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "gh",
            "1.0.0",
            json!({
                "uses": {"work": {}},
                "widgets": [{"id": "ci", "label": "CI", "kind": "status", "sizes": ["S", "M"],
                             "params": [{"key": "thread", "label": "T", "type": "thread"},
                                        {"key": "prs", "label": "PRs", "type": "bool", "default": true}]}]
            }),
            r#"
            let asked = []
            let state = 'ok'
            export function apply(ctx) {
              ctx.widgets.provide('ci', (args) => { asked.push(args); return { state, title: `CI ${state}` } })
              ctx.work.provide(({ scope }) => [{ id: 'pr-1', title: `Review (${scope})`, kind: 'review' }])
              ctx.command('fail', () => { state = 'bad'; ctx.widgets.changed('ci') })
              ctx.command('asked', () => asked)
            }
            "#,
            true,
        );
        s.manager.reload().await;
        s.manager.tick().await;
        let widget = |core: &Core, id: &str| {
            core.plugin_records("plugin_widget")
                .unwrap()
                .into_iter()
                .find(|r| r.id == id)
        };
        let ci = widget(&s.core, "gh:ci").expect("the widget's answer is kept");
        assert_eq!(ci.data["data"], json!({"state": "ok", "title": "CI ok"}));
        let work = widget(&s.core, "gh:work").expect("the work rows are kept");
        assert_eq!(work.data["rows"][0]["title"], "Review (me)");
        let asked = s.manager.call("gh", "asked", Value::Null).await.unwrap();
        assert_eq!(
            asked[0],
            json!({"size": "S", "height": 1, "fits": {"rows": 8, "items": 3, "bars": 4}, "params": {"prs": true}})
        );
        // Not asked again before its refresh; `changed()` asks again once 10 s have passed.
        s.manager.call("gh", "fail", Value::Null).await.unwrap();
        s.manager.tick().await;
        assert_eq!(
            widget(&s.core, "gh:ci").unwrap().data["data"]["state"],
            "ok"
        );
        let key = ("gh".to_string(), "widget:ci".to_string());
        lock(&s.manager.asked).insert(key, Instant::now() - CHANGED_AFTER);
        s.manager.tick().await;
        assert_eq!(
            widget(&s.core, "gh:ci").unwrap().data["data"]["state"],
            "bad"
        );
    }

    #[tokio::test]
    async fn reload_seeds_default_profile_without_blocking_on_slow_cli_probe_and_blames_echo_0_10_7_surfaces(
    ) {
        use crate::plugins::services::claude::tests::claude_profile;
        use crate::workspace::plugin_data::tests::seed;
        use crate::workspace::test_core_slow;

        let dir = tempfile::tempdir().unwrap();
        let core = test_core_slow(
            dir.path(),
            Arc::new(FakeRunner::new(vec![])),
            vec![claude_profile()],
            Duration::from_millis(600),
        );
        seed(&core);
        let outside = Outside {
            picker: Arc::new(Picked::default()),
            signin: Arc::new(FakeGh::default()),
            http: http::Client::new(),
        };
        let manager = PluginManager::new(core.clone(), outside, Limits::default());
        let s = Setup {
            _dir: dir,
            core,
            manager,
        };
        s.install(
            "hello",
            "1.0.0",
            json!({}),
            "export function apply(ctx) { ctx.command('profiles', () => ctx.profiles()) }",
            true,
        );
        s.install(
            "echo107",
            "1.0.0",
            json!({}),
            "export function apply(ctx) { ctx.expose('offer', () => 1) }",
            true,
        );

        let started = Instant::now();
        s.manager.reload().await;
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(250),
            "reload blocked on slow CLI profile probe for {elapsed:?}"
        );
        assert_eq!(s.manager.loaded(), ["hello"]);
        let seeded = s
            .manager
            .call("hello", "profiles", Value::Null)
            .await
            .unwrap();
        assert_eq!(seeded["default"], "claude");
        assert!(
            s.manager.problems()["echo107"]
                .starts_with("unsupported: CodeMie Connect doesn't have ctx.expose"),
            "{:?}",
            s.manager.problems()
        );

        // Once the background probe finishes, the full probed profile list is in place.
        tokio::time::sleep(Duration::from_millis(650)).await;
        let refreshed = s
            .manager
            .call("hello", "profiles", Value::Null)
            .await
            .unwrap();
        assert_eq!(refreshed["profiles"][0]["id"], "claude");
    }

    #[test]
    fn refresh_profiles_updates_synchronously_without_spawning_when_profiles_are_immediate() {
        use crate::plugins::services::claude::tests::claude_profile;
        use crate::workspace::plugin_data::tests::seed;

        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![claude_profile()]);
        seed(&s.core);
        // Runs outside any async runtime: proves the immediate fast-path neither spawns a task nor
        // touches a Tokio timer.
        s.manager.refresh_profiles(true);
        let now = s.manager.services.profiles_now();
        assert_eq!(now["default"], "claude");
        assert_eq!(now["profiles"][0]["id"], "claude");
        assert!(lock(&s.manager.profiles_at).is_some());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unloading_a_plugin_kills_its_runs() {
        use crate::plugins::install;

        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let pkg = s.manager.paths.installed().join("reader/1.0.0");
        let script = pkg.join("agent/skills/reader/scripts/hold.sh");
        std::fs::create_dir_all(script.parent().unwrap()).unwrap();
        std::fs::write(
            &script,
            "#!/bin/sh\nsleep 30 &\necho $! > \"$ECHO_PLUGIN_CACHE/pid\"\nwait\n",
        )
        .unwrap();
        s.install(
            "reader",
            "1.0.0",
            json!({
                "uses": {
                    "scripts": [{"skill": "reader", "script": "scripts/hold.sh", "timeout": 30}]
                }
            }),
            "export function apply(ctx) { ctx.command('hold', () => ctx.scripts.run('reader', 'scripts/hold.sh', [])) }",
            true,
        );
        s.manager.reload().await;

        let pid_file = s.manager.paths.data_of("reader").join("store/cache/pid");
        let m_call = s.manager.clone();
        let waiting = tokio::spawn(async move { m_call.call("reader", "hold", Value::Null).await });

        let start_deadline = Instant::now() + Duration::from_secs(3);
        let pid: i32 = loop {
            if let Some(p) = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|t| t.trim().parse().ok())
            {
                break p;
            }
            assert!(Instant::now() < start_deadline, "script did not start");
            tokio::time::sleep(Duration::from_millis(15)).await;
        };

        install::set_enabled(&s.manager.paths, "reader", false).unwrap();
        s.manager.reload().await;

        let res = tokio::time::timeout(Duration::from_secs(2), waiting)
            .await
            .expect("waiting call should settle")
            .unwrap();
        assert!(res.is_err(), "expected waiting call to reject, got {res:?}");

        let kill_deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(
                Instant::now() < kill_deadline,
                "script child pid {pid} still alive after plugin unload"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn update_kills_the_old_versions_run() {
        use crate::plugins::install::{self, sheet_hash, Agreement, Outcome};
        use crate::plugins::market;
        use crate::plugins::testkit;

        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let market_dir = s._dir.path().join("market");
        let plugin_src = market_dir.join("plugins/reader");
        let write_version = |ver: &str, tag: &str| {
            let mut m = testkit::manifest("reader", ver);
            m["uses"] = json!({
                "scripts": [{"skill": "reader", "script": "scripts/hold.sh", "timeout": 30}]
            });
            testkit::write_plugin(&plugin_src, m);
            std::fs::write(
                plugin_src.join("main.js"),
                format!(
                    "export function apply(ctx) {{ ctx.command('hold', () => ctx.scripts.run('reader', 'scripts/hold.sh', [])); ctx.command('ver', () => '{tag}') }}"
                ),
            )
            .unwrap();
            let script = plugin_src.join("agent/skills/reader/scripts/hold.sh");
            std::fs::create_dir_all(script.parent().unwrap()).unwrap();
            std::fs::write(
                &script,
                "#!/bin/sh\nsleep 30 &\necho $! > \"$ECHO_PLUGIN_CACHE/pid\"\nwait\n",
            )
            .unwrap();
        };
        write_version("1.0.0", "v1");
        testkit::write_catalog(&market_dir, "local", &[("reader", "./plugins/reader")]);
        let m = market::add(
            &s.manager.paths,
            &testkit::NoGit,
            market_dir.to_str().unwrap(),
        )
        .unwrap();
        let offer = install::offer(&s.manager.paths, &m, "reader").unwrap();
        let keys: Vec<String> = offer.sheet.iter().map(|l| l.key.clone()).collect();
        let hash = sheet_hash(&offer.sheet);
        install::install(
            &s.manager.paths,
            &m.name,
            "reader",
            Agreement {
                keys: &keys,
                sheet_hash: &hash,
            },
        )
        .unwrap();
        s.manager.reload().await;

        let pid_file = s.manager.paths.data_of("reader").join("store/cache/pid");
        let m_call = s.manager.clone();
        let waiting = tokio::spawn(async move { m_call.call("reader", "hold", Value::Null).await });

        let start_deadline = Instant::now() + Duration::from_secs(3);
        let pid: i32 = loop {
            if let Some(p) = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|t| t.trim().parse().ok())
            {
                break p;
            }
            assert!(Instant::now() < start_deadline, "script did not start");
            tokio::time::sleep(Duration::from_millis(15)).await;
        };

        write_version("1.1.0", "v2");
        assert!(matches!(
            install::update(&s.manager.paths, "reader", None).unwrap(),
            Outcome::Installed(_)
        ));
        s.manager.reload().await;

        let res = tokio::time::timeout(Duration::from_secs(2), waiting)
            .await
            .expect("waiting call should settle")
            .unwrap();
        assert!(res.is_err(), "expected old run call to reject, got {res:?}");

        let kill_deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(
                Instant::now() < kill_deadline,
                "old version script pid {pid} still alive after update"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert_eq!(
            s.manager.call("reader", "ver", Value::Null).await.unwrap(),
            json!("v2")
        );
    }

    #[tokio::test]
    async fn a_null_answer_means_no_data_yet() {
        crate::plugins::host::tests::capture_logs();
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "nullw",
            "1.0.0",
            json!({
                "widgets": [{"id": "brief", "label": "Brief", "kind": "card"}]
            }),
            r#"
            let empty = true
            export function apply(ctx) {
              ctx.widgets.provide('brief', () => (empty ? null : { title: 'x' }))
              ctx.command('publish', () => { empty = false; ctx.widgets.changed('brief') })
              ctx.command('quiet', () => { empty = true; ctx.widgets.changed('brief') })
              ctx.command('explicit_clear', () => { ctx.widgets.clear('brief') })
            }
            "#,
            true,
        );
        s.manager.reload().await;
        s.manager.tick().await;
        let find = || {
            s.core
                .plugin_records("plugin_widget")
                .unwrap()
                .into_iter()
                .find(|r| r.id == "nullw:brief")
        };
        // Before any data arrives, returning null keeps Today empty without logging a warning.
        assert!(find().is_none());

        // Once data is saved, a later null refresh keeps the last reading instead of erasing it.
        s.manager
            .call("nullw", "publish", Value::Null)
            .await
            .unwrap();
        lock(&s.manager.asked).insert(
            ("nullw".to_string(), "widget:brief".to_string()),
            Instant::now() - CHANGED_AFTER,
        );
        s.manager.tick().await;
        assert_eq!(find().unwrap().data["data"], json!({"title": "x"}));

        s.manager.call("nullw", "quiet", Value::Null).await.unwrap();
        lock(&s.manager.asked).insert(
            ("nullw".to_string(), "widget:brief".to_string()),
            Instant::now() - CHANGED_AFTER,
        );
        s.manager.tick().await;
        assert_eq!(
            find().unwrap().data["data"],
            json!({"title": "x"}),
            "a null refresh must keep the last saved result on Today"
        );

        // Explicit ctx.widgets.clear still removes the record.
        s.manager
            .call("nullw", "explicit_clear", Value::Null)
            .await
            .unwrap();
        assert!(find().is_none(), "expected explicit clear to delete record");
        let logs = crate::plugins::host::tests::logged("[plugin:nullw]");
        assert!(
            !logs.iter().any(|l| l.contains("data is an object")),
            "unexpected warning logs: {logs:?}"
        );
    }

    #[tokio::test]
    async fn ask_widgets_validates_size_height_and_declared_params() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "boardp",
            "1.0.0",
            json!({
                "widgets": [{
                    "id": "attention",
                    "label": "Needs attention",
                    "kind": "table",
                    "sizes": ["M", "L"],
                    "heights": [1, 2],
                    "params": [
                        {"key": "thread", "label": "Project", "type": "thread"},
                        {"key": "urgency", "label": "Urgency", "type": "choice", "options": ["all", "critical"], "default": "all"},
                        {"key": "only_mine", "label": "Only mine", "type": "bool", "default": false}
                    ]
                }]
            }),
            r#"
            export function apply(ctx) {
              ctx.widgets.provide('attention', (req) => ({
                columns: [{ key: 'info', label: 'Info' }],
                rows: [{
                  id: 'r1',
                  cells: {
                    info: `${req.size}:${req.height}:${req.fits.rows}:${req.fits.items}:${req.fits.bars}:${req.params.thread || 'ALL'}:${req.params.urgency}:${req.params.only_mine}`,
                  },
                }],
              }))
            }
            "#,
            true,
        );
        s.manager.reload().await;

        let mut p = Map::new();
        p.insert("thread".into(), json!("watch-acme-prj-one"));
        p.insert("only_mine".into(), json!(true));
        let out = s
            .manager
            .ask_widgets(vec![WidgetAsk {
                key: "item-0".into(),
                plugin: "boardp".into(),
                widget: "attention".into(),
                size: Some("L".into()),
                height: Some(2),
                params: p,
            }])
            .await
            .unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].size, "L");
        assert_eq!(out[0].height, 2);
        assert_eq!(out[0].error, None);
        assert_eq!(
            out[0].data.as_ref().unwrap()["rows"][0]["cells"]["info"],
            json!("L:2:16:20:24:watch-acme-prj-one:all:true")
        );

        // Invalid choice option is rejected.
        let mut bad_choice = Map::new();
        bad_choice.insert("urgency".into(), json!("extreme"));
        assert!(s
            .manager
            .ask_widgets(vec![WidgetAsk {
                key: "item-0".into(),
                plugin: "boardp".into(),
                widget: "attention".into(),
                size: Some("M".into()),
                height: Some(1),
                params: bad_choice,
            }])
            .await
            .is_err());

        // Undeclared param key is rejected.
        let mut undeclared = Map::new();
        undeclared.insert("injected".into(), json!("x"));
        assert!(s
            .manager
            .ask_widgets(vec![WidgetAsk {
                key: "item-0".into(),
                plugin: "boardp".into(),
                widget: "attention".into(),
                size: None,
                height: None,
                params: undeclared,
            }])
            .await
            .is_err());

        // Disallowed size "S" on a table is rejected.
        assert!(s
            .manager
            .ask_widgets(vec![WidgetAsk {
                key: "item-0".into(),
                plugin: "boardp".into(),
                widget: "attention".into(),
                size: Some("S".into()),
                height: Some(1),
                params: Map::new(),
            }])
            .await
            .is_err());
    }

    #[tokio::test]
    async fn ask_widgets_skips_missing_or_disabled_cross_plugin_items() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "hostp",
            "1.0.0",
            json!({
                "widgets": [{"id": "summary", "label": "Summary", "kind": "card"}]
            }),
            r#"
            export function apply(ctx) {
              ctx.widgets.provide('summary', () => ({ title: 'Ready' }))
            }
            "#,
            true,
        );
        s.install(
            "offp",
            "1.0.0",
            json!({
                "widgets": [{"id": "timeoff", "label": "Time off", "kind": "list"}]
            }),
            r#"
            export function apply(ctx) {
              ctx.widgets.provide('timeoff', () => ({ items: [{ title: 'Away' }] }))
            }
            "#,
            false,
        );
        s.manager.reload().await;

        let out = s
            .manager
            .ask_widgets(vec![
                WidgetAsk {
                    key: "0".into(),
                    plugin: "hostp".into(),
                    widget: "summary".into(),
                    size: None,
                    height: None,
                    params: Map::new(),
                },
                WidgetAsk {
                    key: "1".into(),
                    plugin: "offp".into(),
                    widget: "timeoff".into(),
                    size: None,
                    height: None,
                    params: Map::new(),
                },
                WidgetAsk {
                    key: "2".into(),
                    plugin: "not-installed".into(),
                    widget: "timeoff".into(),
                    size: None,
                    height: None,
                    params: Map::new(),
                },
            ])
            .await
            .unwrap();

        assert_eq!(out.len(), 1);
        assert_eq!(out[0].key, "0");
        assert_eq!(out[0].plugin, "hostp");
        assert_eq!(out[0].data, Some(json!({"title": "Ready"})));
    }

    #[tokio::test]
    async fn list_checks_skips_off_and_unapproved_plugins() {
        use crate::plugins::testkit;

        // The provide call is wrapped in try/catch so a refused plugin still loads: `apply`
        // throwing would otherwise count as a load failure, not an unapproved check.
        let main = r#"
            export function apply(ctx) {
              try {
                ctx.checks.provide('project_exists', {
                  label: 'Project exists',
                  input: { name: 'code', description: 'The CodeMie project code' },
                  run: () => ({ result: 'yes' }),
                })
              } catch (e) {}
            }
        "#;
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "approved",
            "1.0.0",
            json!({"uses": {"checks": {"ids": ["project_exists"]}}}),
            main,
            true,
        );
        s.install(
            "off",
            "1.0.0",
            json!({"uses": {"checks": {"ids": ["project_exists"]}}}),
            main,
            false,
        );
        // Loaded, but its sheet never named "checks": the provide call is refused.
        s.install("unapproved", "1.0.0", json!({}), main, true);
        s.manager.reload().await;

        let checks = s.manager.list_checks();
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].plugin, "approved");
        assert_eq!(checks[0].id, "project_exists");
        assert_eq!(checks[0].label, "Project exists");
        assert_eq!(checks[0].input.name, "code");
        assert_eq!(checks[0].input.description, "The CodeMie project code");

        testkit::contract_fixture(
            "plugins-list-checks.json",
            &json!({"checks": serde_json::to_value(&checks).unwrap()}),
        );
    }

    /// Installs `id` as this check plugin, with its `uses`, `main.js` and check script.
    pub(crate) fn install_check(s: &Setup, id: &str, uses: Value, main: &str, enabled: bool) {
        let check = crate::plugins::testkit::CheckPlugin::new("project_exists");
        s.install(id, "1.0.0", json!({ "uses": uses }), main, enabled);
        check.write_script(&s.manager.paths.installed().join(id).join("1.0.0"));
    }

    fn ask(
        s: &Setup,
        plugin: &str,
        value: &str,
    ) -> impl std::future::Future<Output = Option<CheckAnswer>> {
        let (m, plugin, value) = (s.manager.clone(), plugin.to_string(), value.to_string());
        async move {
            m.ask_check(
                &plugin,
                "project_exists",
                &value,
                Instant::now() + CHECK_BUDGET,
                CancellationToken::new(),
            )
            .await
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ask_check_errors_for_not_loaded_not_granted_not_agreed_not_provided() {
        use crate::plugins::services::checks::CheckResultKind;
        use crate::plugins::testkit::CheckPlugin;
        use crate::workspace::plugin_data::PluginCaller;

        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let check = CheckPlugin::new("project_exists");
        install_check(&s, "ready", check.uses(), &check.main_js(), true);
        install_check(&s, "off", check.uses(), &check.main_js(), false);
        let mut no_checks = check.uses();
        no_checks.as_object_mut().unwrap().remove("checks");
        install_check(&s, "unapproved", no_checks, &check.main_js(), true);
        let other_id = CheckPlugin::new("other_check").uses();
        install_check(&s, "other", other_id, &check.main_js(), true);
        install_check(
            &s,
            "silent",
            check.uses(),
            "export function apply(ctx) {}",
            true,
        );
        s.manager.reload().await;
        assert_eq!(
            s.manager.loaded(),
            ["other", "ready", "silent", "unapproved"]
        );

        // A reload under way doesn't hold a check back (no `LOAD_WAIT`).
        let pending = s.manager.ask_reload();
        let caller = ManagerCaller(Arc::downgrade(&s.manager));
        let mut notes = Vec::new();
        for plugin in ["off", "unapproved", "other", "silent"] {
            let started = Instant::now();
            let answer = ask(&s, plugin, "yes").await.unwrap();
            assert!(started.elapsed() < Duration::from_secs(1), "{plugin}");
            assert_eq!(
                answer.result,
                CheckResultKind::Error,
                "{plugin}: {answer:?}"
            );
            assert!(
                caller.check_defs(plugin, "project_exists").is_none(),
                "{plugin}"
            );
            notes.push(answer.note);
        }
        assert!(notes[0].contains("not available"), "{notes:?}");
        let mut distinct = notes.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), 4, "{notes:?}");
        drop(pending);

        let def = caller.check_defs("ready", "project_exists").unwrap();
        assert_eq!(
            (def.plugin.as_str(), def.id.as_str()),
            ("ready", "project_exists")
        );
        // Through workspace's caller, which counts its 30 s from here.
        assert_eq!(
            caller
                .ask_check("ready", "project_exists", "yes", CancellationToken::new())
                .await,
            Some(CheckAnswer {
                result: CheckResultKind::Yes,
                note: "found it".into()
            })
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ask_check_validates_answer_shape() {
        use crate::plugins::services::checks::CheckResultKind;
        use crate::plugins::testkit::CheckPlugin;

        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let check = CheckPlugin::new("project_exists");
        install_check(&s, "ready", check.uses(), &check.main_js(), true);
        s.manager.reload().await;

        let maybe = ask(&s, "ready", "maybe").await.unwrap();
        assert_eq!(maybe.result, CheckResultKind::Error, "{maybe:?}");
        assert!(maybe.note.contains("unexpected shape"), "{maybe:?}");

        let long = ask(&s, "ready", "long").await.unwrap();
        assert_eq!(long.result, CheckResultKind::Yes, "{long:?}");
        assert_eq!(long.note.chars().count(), 200);

        let no = ask(&s, "ready", "no").await.unwrap();
        assert_eq!(no.result, CheckResultKind::No, "{no:?}");
        let error = ask(&s, "ready", "anything").await.unwrap();
        assert_eq!(error.result, CheckResultKind::Error, "{error:?}");
        assert_eq!(error.note, "cannot tell");
    }

    /// Spec Design 10, AC5: a mail value with shell syntax, quotes, spaces and `--flags` goes
    /// through `ask_check` to the test plugin's script, which forwards it to its second program;
    /// that program sees `--` and then the value as one operand, and nothing in it runs.
    #[cfg(unix)]
    #[tokio::test]
    async fn ask_check_forwards_the_value_as_one_operand() {
        use crate::plugins::testkit::CheckPlugin;

        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let check = CheckPlugin::new("project_exists");
        install_check(&s, "ready", check.uses(), &check.main_js(), true);
        s.manager.reload().await;
        let argv_log = s
            .manager
            .paths
            .data_of("ready")
            .join("store/cache/argv.log");

        let marker_dir = tempfile::tempdir().unwrap();
        let marker = format!("$(touch {}/pwn); x", marker_dir.path().display());
        for value in [
            "--config=/x",
            "yes \"quoted\" 'single' a  b",
            marker.as_str(),
            "-n",
            "`id` && echo hi | cat > /tmp/x",
        ] {
            let _ = std::fs::remove_file(&argv_log);
            ask(&s, "ready", value).await.unwrap();
            let logged = std::fs::read_to_string(&argv_log).unwrap();
            let lines: Vec<&str> = logged.lines().collect();
            assert_eq!(lines, ["--", value], "value {value:?}");
        }
        assert!(
            !marker_dir.path().join("pwn").exists(),
            "the shell-injection value must never run as a command"
        );
    }

    /// The `.ps1` value path (spec Design 1, 5, AC5): through `ask_check`, the test plugin's
    /// `.ps1` check reads the value from `CONNECT_CHECK_VALUE`, with no argv at all.
    #[cfg(windows)]
    #[tokio::test]
    async fn ask_check_ps1_reads_the_value_from_connect_check_value() {
        use crate::plugins::services::checks::CheckResultKind;
        use crate::plugins::testkit::CheckPlugin;

        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let check = CheckPlugin::new("project_exists").ps1();
        install_check(&s, "ready", check.uses(), &check.main_js(), true);
        s.manager.reload().await;
        let argv_log = s
            .manager
            .paths
            .data_of("ready")
            .join("store/cache/argv.log");

        let value = "yes \"quoted\" $(whoami) --flag; a b";
        let answer = ask(&s, "ready", value).await.unwrap();
        assert_eq!(answer.result, CheckResultKind::Yes, "{answer:?}");
        let logged = std::fs::read_to_string(&argv_log).unwrap();
        let lines: Vec<&str> = logged.lines().collect();
        assert_eq!(lines, ["argc=0".to_string(), format!("val={value}")]);
    }

    /// Takes about 40 s: the first call's script keeps running past its caller's 30 s.
    #[cfg(unix)]
    #[tokio::test]
    async fn abandoned_script_holds_the_plugin_guard() {
        use crate::plugins::services::checks::CheckResultKind;
        use crate::plugins::testkit::CheckPlugin;

        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let check = CheckPlugin::new("project_exists").timeout(45);
        install_check(&s, "slowpoke", check.uses(), &check.main_js(), true);
        s.manager.reload().await;

        let started = Instant::now();
        let first = ask(&s, "slowpoke", "slow").await.unwrap();
        let took = started.elapsed();
        assert_eq!(first.result, CheckResultKind::Error, "{first:?}");
        assert!(
            first.note.contains("didn't answer within 30 s"),
            "{first:?}"
        );
        assert!(
            took >= Duration::from_secs(30) && took < Duration::from_secs(32),
            "{took:?}"
        );

        // The script still runs: the next call waits for the guard inside its own 30 s instead
        // of meeting "already running".
        tokio::time::sleep(Duration::from_secs(1)).await;
        let second_at = Instant::now();
        let second = ask(&s, "slowpoke", "yes").await.unwrap();
        assert_eq!(
            second,
            CheckAnswer {
                result: CheckResultKind::Yes,
                note: "found it".into()
            }
        );
        assert!(
            second_at.elapsed() >= Duration::from_secs(6),
            "answered before the abandoned script ended: {:?}",
            second_at.elapsed()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ask_check_returns_none_on_cancel() {
        use crate::plugins::testkit::CheckPlugin;

        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let check = CheckPlugin::new("project_exists");
        install_check(&s, "ready", check.uses(), &check.main_js(), true);
        s.manager.reload().await;

        // Another call holds the plugin's guard.
        let guard = lock(&s.manager.check_guards)
            .entry("ready".into())
            .or_default()
            .clone();
        let held = guard.lock_owned().await;

        let cancel = CancellationToken::new();
        let (m, c) = (s.manager.clone(), cancel.clone());
        let asking = tokio::spawn(async move {
            m.ask_check(
                "ready",
                "project_exists",
                "yes",
                Instant::now() + CHECK_BUDGET,
                c,
            )
            .await
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        cancel.cancel();
        let got = tokio::time::timeout(Duration::from_secs(1), asking)
            .await
            .expect("a cancelled check returns promptly")
            .unwrap();
        assert_eq!(got, None);
        drop(held);
    }

    #[test]
    fn scorecard_table_allows_up_to_twelve_extra_heat_columns() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
        let env = super::super::services::testing::Env::with(
            Some(core),
            super::super::services::http::Client::new(),
        );
        let p = env.plugin_with(
            "scorecard",
            json!({}),
            json!([]),
            json!([{"id": "matrix", "label": "Matrix", "kind": "table"}]),
            &[],
        );

        let mut cols = vec![
            json!({"key": "project", "label": "Project"}),
            json!({"key": "owner", "label": "Owner"}),
            json!({"key": "status", "label": "Status", "kind": "pill"}),
            json!({"key": "total", "label": "Total", "kind": "number"}),
        ];
        for w in 1..=12 {
            cols.push(json!({"key": format!("w{w}"), "label": format!("W{w}"), "kind": "heat", "group": "Weeks"}));
        }
        assert_eq!(cols.len(), 16);
        let ok = widget_record(
            &p,
            "matrix",
            &json!({"columns": cols, "rows": [{"id": "r1", "cells": {"project": "Alpha", "w1": 5}}]}),
        );
        assert!(
            ok.is_ok(),
            "expected 4 non-heat + 12 heat columns to pass, got {ok:?}"
        );

        let mut too_many_heat = cols;
        too_many_heat.push(json!({"key": "w13", "label": "W13", "kind": "heat"}));
        assert!(
            widget_record(&p, "matrix", &json!({"columns": too_many_heat, "rows": []})).is_err()
        );
    }

    /// A reply-context plugin: `contribute` answers `ask.text` (or `none`), `slow` spins for
    /// 800 ms in the plugin's thread, and `ran` counts the asks that started.
    const REPLY: &str = r#"
        export function apply(ctx) {
          let ran = 0, done = 0
          let list = []
          const spin = (ms) => { const end = Date.now() + ms; while (Date.now() < end) {} }
          ctx.replyContext.provide({
            sources: [{ id: 'style', name: 'Style' }, { id: 'slow', name: 'Slow' }],
            contribute: (ask, id) => {
              ran++
              if (id === 'slow') spin(800)
              done++
              return ask.text === undefined ? 'none' : ask.text
            },
            playbooks: () => list,
          })
          ctx.command('busy', () => { spin(800); return 'busy' })
          ctx.command('ran', () => ran)
          ctx.command('done', () => done)
          ctx.command('list', (l) => { list = l; return l.length })
        }
    "#;

    fn reply_manifest() -> Value {
        json!({"uses": {"replyContext": {"text": true}}})
    }

    fn caller(s: &Setup) -> ManagerCaller {
        ManagerCaller(Arc::downgrade(&s.manager))
    }

    fn soon(ms: u64) -> Instant {
        Instant::now() + Duration::from_millis(ms)
    }

    use crate::workspace::plugin_data::PluginCaller;

    #[test]
    fn plugin_name_is_the_manifests() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let mut m = reply_manifest();
        m["name"] = json!("Styler");
        s.install("styler", "1.0.0", m, REPLY, true);
        let c = caller(&s);
        assert_eq!(c.plugin_name("styler").as_deref(), Some("Styler"));
        assert_eq!(c.plugin_name("nope"), None);
    }

    #[tokio::test]
    async fn not_loaded_or_reload_pending_answers_at_once() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install("styler", "1.0.0", reply_manifest(), REPLY, true);
        s.install("idle", "1.0.0", reply_manifest(), REPLY, false);
        s.manager.reload().await;
        let c = caller(&s);
        let started = Instant::now();
        let off = c
            .ask_reply_source("idle", "style", json!({}), soon(5000))
            .await;
        assert_eq!(off, Err(AskError::NotLoaded));
        assert_eq!(
            c.list_playbooks("idle", soon(5000)).await,
            Err(AskError::NotLoaded)
        );
        // A reload asked for and not run yet: refused at once, never waiting for it.
        let pending = s.manager.ask_reload();
        let during = c
            .ask_reply_source("styler", "style", json!({}), soon(5000))
            .await;
        assert_eq!(during, Err(AskError::NotLoaded));
        // Well under the 5 s deadlines it would otherwise wait out; room for a busy CI machine.
        assert!(started.elapsed() < Duration::from_millis(2_500));
        drop(pending);
        assert_eq!(
            c.ask_reply_source("styler", "style", json!({}), soon(5000))
                .await,
            Ok(json!("none"))
        );
    }

    #[tokio::test]
    async fn expired_queued_call_never_starts() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install("styler", "1.0.0", reply_manifest(), REPLY, true);
        s.manager.reload().await;
        let c = caller(&s);
        // Already past its deadline: refused without asking.
        let past = c
            .ask_reply_source("styler", "style", json!({}), Instant::now())
            .await;
        assert_eq!(past, Err(AskError::Timeout));
        // Queued behind an 800 ms turn: claimed at its 200 ms deadline, so it never runs.
        let manager = s.manager.clone();
        let busy = tokio::spawn(async move { manager.call("styler", "busy", Value::Null).await });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let started = Instant::now();
        let queued = c
            .ask_reply_source("styler", "style", json!({}), soon(200))
            .await;
        assert_eq!(queued, Err(AskError::Timeout));
        assert!(started.elapsed() < Duration::from_millis(600));
        assert_eq!(busy.await.unwrap(), Ok(json!("busy")));
        assert_eq!(
            s.manager.call("styler", "ran", Value::Null).await,
            Ok(json!(0))
        );
    }

    #[tokio::test]
    async fn started_call_is_left_to_the_host_limit() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install("styler", "1.0.0", reply_manifest(), REPLY, true);
        s.manager.reload().await;
        let c = caller(&s);
        let started = Instant::now();
        let late = c
            .ask_reply_source("styler", "slow", json!({}), soon(200))
            .await;
        assert_eq!(late, Err(AskError::Timeout));
        assert!(started.elapsed() < Duration::from_millis(600));
        // The call goes on and finishes; the plugin is not stopped (its state is kept).
        assert_eq!(
            s.manager.call("styler", "done", Value::Null).await,
            Ok(json!(1))
        );
        assert_eq!(
            c.ask_reply_source("styler", "style", json!({"text": "hi"}), soon(5000))
                .await,
            Ok(json!("hi"))
        );
    }

    #[tokio::test]
    async fn text_is_stripped_right_after_the_grant_is_withdrawn() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install("styler", "1.0.0", reply_manifest(), REPLY, true);
        s.manager.reload().await;
        let c = caller(&s);
        let ask = json!({"text": "hello there", "to": "a"});
        assert_eq!(
            c.ask_reply_source("styler", "style", ask.clone(), soon(5000))
                .await,
            Ok(json!("hello there"))
        );
        // Withdrawn, and no reload has run: the current record decides, not the loaded grant.
        crate::plugins::install::set_grant(
            &s.manager.paths,
            "styler",
            "replyContext.text",
            false,
            None,
        )
        .unwrap();
        assert_eq!(
            c.ask_reply_source("styler", "style", ask, soon(5000)).await,
            Ok(json!("none"))
        );
    }

    /// The registry file is swapped for a named pipe, so reading it blocks until a writer
    /// shows up. On a one-thread runtime a read made on the async thread holds every other task.
    #[cfg(unix)]
    #[tokio::test(flavor = "current_thread")]
    async fn reply_ready_does_not_block_the_runtime() {
        use std::io::Write;
        use std::sync::atomic::{AtomicBool, Ordering};
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install("styler", "1.0.0", reply_manifest(), REPLY, true);
        s.manager.reload().await;
        let c = caller(&s);
        let file = s.manager.paths.registry();
        let json = std::fs::read(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(std::process::Command::new("mkfifo")
            .arg(&file)
            .status()
            .unwrap()
            .success());
        let released = Arc::new(AtomicBool::new(false));
        let flag = released.clone();
        let path = file.clone();
        // Serves the first reader exactly one copy. Once that reader has the pipe open, the
        // real file goes back in place, so any later reader gets a plain file, not the pipe.
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            flag.store(true, Ordering::SeqCst);
            let mut pipe = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            let staged = path.with_extension("staged");
            std::fs::write(&staged, &json).unwrap();
            std::fs::rename(&staged, &path).unwrap();
            let _ = pipe.write_all(&json);
        });
        let seen = released.clone();
        let other = tokio::spawn(async move { !seen.load(Ordering::SeqCst) });
        let ask = c.ask_reply_source("styler", "style", json!({"text": "hi"}), soon(5000));
        let (answer, ran_while_reading) = tokio::join!(ask, other);
        if !writer.is_finished() {
            let _ = std::fs::File::open(&file); // frees a writer still waiting for a reader
        }
        writer.join().unwrap();
        assert_eq!(answer, Ok(json!("hi")));
        assert!(
            ran_while_reading.unwrap(),
            "another task could not run while the registry was being read"
        );
    }

    #[tokio::test]
    async fn reply_sources_lists_the_loaded_sources_with_their_install() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "bare",
            "1.0.0",
            reply_manifest(),
            r#"export function apply(ctx) {
                 ctx.replyContext.provide({ contribute: () => 'x' })
               }"#,
            true,
        );
        s.manager.reload().await;
        let listed = caller(&s).reply_sources();
        assert_eq!(listed.len(), 1);
        let one = &listed[0];
        assert_eq!((one.plugin.as_str(), one.source.as_str()), ("bare", "bare"));
        assert_eq!(one.private, Some(false));
        let installed_at = Registry::load(&s.manager.paths).unwrap().installed["bare"]
            .installed_at
            .clone();
        assert_eq!(one.install, format!("{installed_at}@1.0.0"));
    }

    #[tokio::test]
    async fn list_playbooks_validates_and_never_caches() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install("styler", "1.0.0", reply_manifest(), REPLY, true);
        s.install(
            "bare",
            "1.0.0",
            reply_manifest(),
            r#"export function apply(ctx) {
                 ctx.replyContext.provide({ contribute: () => 'x' })
               }"#,
            true,
        );
        s.manager.reload().await;
        let c = caller(&s);
        assert_eq!(c.list_playbooks("bare", soon(5000)).await, Ok(vec![]));
        let mut sixty: Vec<Value> = (0..60)
            .map(|i| json!({"slug": format!("p{i}"), "name": format!("Playbook {i}")}))
            .collect();
        sixty[3] = json!({"slug": "broken"});
        s.manager
            .call("styler", "list", json!(sixty))
            .await
            .unwrap();
        let first = c.list_playbooks("styler", soon(5000)).await.unwrap();
        assert_eq!(first.len(), 50);
        assert!(first.iter().all(|p| p.slug != "broken"));
        s.manager
            .call(
                "styler",
                "list",
                json!([{"slug": "new", "name": "New one"}]),
            )
            .await
            .unwrap();
        let second = c.list_playbooks("styler", soon(5000)).await.unwrap();
        assert_eq!(
            second.iter().map(|p| p.slug.as_str()).collect::<Vec<_>>(),
            ["new"]
        );
    }
}
