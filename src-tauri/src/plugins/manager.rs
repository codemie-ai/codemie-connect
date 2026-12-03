//! The `PluginManager` (DESIGN 7.2): it starts after `Core`, loads every enabled plugin's host
//! half into the `PluginHost` with Connect's `Services`, and reloads when the registry changes
//! (install, update, enable, disable, remove, reset). It gives `Core` its event sink and its way
//! into task providers (`TaskProviders`) and reply-context providers (`VoiceProviders`), keeps
//! Today's plugin records to the plugins that are on, and on its tick asks the plugins' widget and
//! work-row providers (on load, after `refresh`, after `changed()`), refreshes what
//! `ctx.profiles()` answers, and starts again plugins stopped for a fault.
use super::host::{ErrorCode, Grants, HostError, Limits, PluginHost};
use super::registry::{Installed, PluginPaths, Registry};
use super::services::events::HostEvents;
use super::services::signin::{self, GhCli};
use super::services::today::{widget_record, work_record};
use super::services::{
    http, lock, reply_context, settings, tasks, FolderPicker, Granted, Outside, Services,
};
use crate::workspace::task_provider::{ProviderError, ProviderInfo, TaskProviders};
use crate::workspace::voice::{VoiceError, VoiceInfo, VoiceProviders};
use crate::workspace::Core;
use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// How often the manager looks after its plugins.
const TICK: Duration = Duration::from_secs(2);
/// A provider answers within this (PLUGIN-ENGINE.md §4.1).
const PROVIDER_ANSWER: Duration = Duration::from_secs(5);
/// A task provider answers within this (task-provider design §5).
const TASK_ANSWER: Duration = Duration::from_secs(30);
/// A provider asked again after `changed()` no sooner than this.
const CHANGED_AFTER: Duration = Duration::from_secs(10);
/// Work rows are asked again this often; a widget after its `refresh` (60 s at least).
const WORK_REFRESH: Duration = Duration::from_secs(60);
/// `ctx.profiles()` is detected again this often.
const PROFILES_REFRESH: Duration = Duration::from_secs(60);
/// The longest a call for a plugin not loaded yet waits for the reloads asked for to finish.
const LOAD_WAIT: Duration = Duration::from_secs(30);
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
}

/// What a loaded plugin was loaded from: a change to any of it reloads the plugin.
#[derive(Debug, Clone, PartialEq)]
struct LoadedFrom {
    version: String,
    hash: String,
    agreed: Vec<String>,
}

impl LoadedFrom {
    fn of(p: &Installed) -> LoadedFrom {
        LoadedFrom {
            version: p.version.clone(),
            hash: p.hash.clone(),
            agreed: p.agreed.clone(),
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
}

impl PluginManager {
    pub fn new(core: Arc<Core>, outside: Outside, limits: Limits) -> Arc<PluginManager> {
        let paths = PluginPaths::new(&core.paths.data, &core.paths.private);
        let services = Services::new(paths.clone(), Some(core.clone()), outside);
        let host = Arc::new(PluginHost::with_limits(services.clone(), limits));
        services.set_host(&host);
        core.set_event_sink(Arc::new(HostEvents(Arc::downgrade(&host))));
        Arc::new_cyclic(|me| {
            core.set_task_providers(Arc::new(ManagerTasks(me.clone())));
            core.set_voice_providers(Arc::new(ManagerVoice(me.clone())));
            core.set_plugin_caller(Arc::new(ManagerCaller(me.clone())));
            PluginManager {
                paths,
                core,
                services,
                host,
                loaded: Mutex::default(),
                problems: Mutex::default(),
                asked: Mutex::default(),
                profiles_at: Arc::new(Mutex::default()),
                profiles_refreshing: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                reloading: tokio::sync::Mutex::new(()),
                reloads: tokio::sync::watch::Sender::new(0),
            }
        })
    }

    /// The app's manager: native folder picker, the GitHub CLI and the network; plugins load in
    /// the background, and the tick runs while the app does.
    pub fn start(app: &tauri::AppHandle, core: &Arc<Core>) -> Arc<PluginManager> {
        Self::start_with_http(app, core, http::Client::new())
    }

    /// [`start`], with `http` as the `Outside.http` plugins reach the network through: the tour
    /// passes an offline client (design § 2), so Settings › Plugins is real but sends nothing.
    pub fn start_with_http(
        app: &tauri::AppHandle,
        core: &Arc<Core>,
        http: http::Client,
    ) -> Arc<PluginManager> {
        let outside = Outside {
            picker: Arc::new(NativePicker(app.clone())),
            signin: Arc::new(GhCli),
            http,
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
        let mut loaded_now = Vec::new();
        for (id, p) in &want {
            if !lock(&self.loaded).contains_key(id) {
                self.load(id, p).await;
                loaded_now.push(id.clone());
            }
        }
        // The chosen voice provider (re)loaded: its copy is refreshed.
        let chosen = self
            .core
            .repo()
            .and_then(|r| r.settings())
            .map(|s| s.voice.provider)
            .unwrap_or_default();
        let reloaded = loaded_now
            .iter()
            .any(|id| chosen == format!("plugin:{id}") && lock(&self.loaded).contains_key(id));
        if reloaded {
            self.core.voice_reloaded();
        }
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

    async fn unload(&self, id: &str) {
        self.host.unload(id).await;
        self.services.forget(id);
        lock(&self.loaded).remove(id);
        lock(&self.asked).retain(|(p, _), _| p != id);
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

    /// Connect's services for the plugins, for what the window asks for a plugin's page.
    pub fn services(&self) -> &Arc<Services> {
        &self.services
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
        let record = answer.and_then(|data| match target.strip_prefix("widget:") {
            Some(widget) => widget_record(&p, widget, &data),
            None => work_record(&p, &data),
        });
        let id = match target.strip_prefix("widget:") {
            Some(widget) => format!("{plugin}:{widget}"),
            None => format!("{plugin}:work"),
        };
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

/// Connect's way into the task providers (design §5): a provider plugin's `tasks:<op>` asked
/// through the host, with 30 s to answer.
impl TaskProviders for PluginManager {
    fn call(
        &self,
        plugin: &str,
        op: &str,
        args: Value,
    ) -> BoxFuture<'static, Result<Value, ProviderError>> {
        let (host, paths) = (self.host.clone(), self.paths.clone());
        let (plugin, provider) = (plugin.to_string(), format!("tasks:{op}"));
        Box::pin(async move {
            match tokio::time::timeout(TASK_ANSWER, host.ask(&plugin, &provider, args)).await {
                Ok(Ok(answer)) => Ok(answer),
                Ok(Err(e)) if e.code == ErrorCode::Timeout => Err(ProviderError::Offline),
                // The whole message is checked for a stored secret before `parse` cuts it to 200
                // characters: a token crossing the cut would leave its start behind.
                Ok(Err(e)) if secret_in(&paths, &plugin, &e.message) => {
                    Err(ProviderError::parse(&e.message).without_text())
                }
                Ok(Err(e)) => Err(ProviderError::parse(&e.message)),
                Err(_) => Err(ProviderError::Offline),
            }
        })
    }

    /// Every installed plugin whose manifest provides tasks (agreed to on its sheet): on when it
    /// is turned on, ready once it is loaded and registered its ops (`ctx.tasks.provide`).
    fn available(&self) -> Vec<ProviderInfo> {
        let Ok(reg) = Registry::load(&self.paths) else {
            return Vec::new();
        };
        let role = super::capabilities::role_key("tasks");
        let loaded: Vec<String> = lock(&self.loaded).keys().cloned().collect();
        reg.installed
            .iter()
            .filter(|(id, p)| super::valid_id(id) && p.agreed.contains(&role))
            .filter_map(|(id, p)| {
                let m = super::install::installed_manifest(&self.paths, id, p)?;
                m.provides
                    .iter()
                    .any(|r| r == "tasks")
                    .then(|| ProviderInfo {
                        id: format!("plugin:{id}"),
                        name: m.name,
                        on: p.enabled,
                        ready: p.enabled
                            && loaded.contains(id)
                            && tasks::ops_of(&self.services, id).is_some(),
                    })
            })
            .collect()
    }

    /// Whether a reload is still under way (I1): a provider not yet `ready` might just not have
    /// finished loading.
    fn loading(&self) -> bool {
        self.reloads_pending() > 0
    }

    fn secret_matches(&self, plugin: &str, text: &str) -> bool {
        secret_in(&self.paths, plugin, text)
    }

    /// `<id>@<version>|<plain settings>`: each setting its manifest declares, but no secret, as
    /// set or else its default, in key order (design §4, amended 2026-11-27).
    fn fingerprint(&self, plugin: &str) -> Option<String> {
        let reg = Registry::load(&self.paths).ok()?;
        let p = reg.installed.get(plugin)?;
        let m = super::install::installed_manifest(&self.paths, plugin, p)?;
        let stored =
            super::services::read_json(&settings::plain_file(&self.paths, plugin), json!({}));
        let plain: BTreeMap<&str, Value> = m
            .settings
            .iter()
            .filter(|d| d.kind != "secret")
            .map(|d| {
                let v = match stored.get(&d.key) {
                    Some(v) if !v.is_null() => v.clone(),
                    _ => d.default.clone().unwrap_or(Value::Null),
                };
                (d.key.as_str(), v)
            })
            .collect();
        Some(format!("{plugin}@{}|{}", p.version, json!(plain)))
    }
}

/// Connect's way into the reply-context providers (reply-voice design §1): a provider plugin's
/// `replyContext:<op>` asked through the host within `limit`. A host `timeout`, no answer in
/// time, or anything a provider throws without a known code is `Unavailable`.
impl VoiceProviders for PluginManager {
    fn call(
        &self,
        plugin: &str,
        op: &str,
        args: Value,
        limit: Duration,
    ) -> BoxFuture<'static, Result<Value, VoiceError>> {
        let (host, paths) = (self.host.clone(), self.paths.clone());
        let (plugin, provider) = (plugin.to_string(), format!("replyContext:{op}"));
        Box::pin(async move {
            match tokio::time::timeout(limit, host.ask(&plugin, &provider, args)).await {
                Ok(Ok(answer)) => Ok(answer),
                Ok(Err(e)) if e.code == ErrorCode::Timeout => Err(VoiceError::Unavailable),
                // A refusal echoing a stored secret keeps no sentence (checked whole, before the
                // cut to 200 characters).
                Ok(Err(e)) if secret_in(&paths, &plugin, &e.message) => {
                    Err(match VoiceError::parse(&e.message) {
                        VoiceError::Refused(_) => VoiceError::Refused(String::new()),
                        other => other,
                    })
                }
                Ok(Err(e)) => Err(VoiceError::parse(&e.message)),
                Err(_) => Err(VoiceError::Unavailable),
            }
        })
    }

    /// Every installed plugin whose manifest provides reply-context (agreed to on its sheet): on
    /// when it is turned on, ready once it is loaded and registered its ops
    /// (`ctx.replyContext.provide`), offering facts when it registered `facts`.
    fn available(&self) -> Vec<VoiceInfo> {
        let Ok(reg) = Registry::load(&self.paths) else {
            return Vec::new();
        };
        let role = super::capabilities::role_key("reply-context");
        let loaded: Vec<String> = lock(&self.loaded).keys().cloned().collect();
        reg.installed
            .iter()
            .filter(|(id, p)| super::valid_id(id) && p.agreed.contains(&role))
            .filter_map(|(id, p)| {
                let m = super::install::installed_manifest(&self.paths, id, p)?;
                if !m.provides.iter().any(|r| r == "reply-context")
                    || super::manifest::reaches_off_mac(&m.provides, &m.uses)
                {
                    return None;
                }
                let ops = reply_context::ops_of(&self.services, id);
                Some(VoiceInfo {
                    id: format!("plugin:{id}"),
                    name: m.name,
                    on: p.enabled,
                    ready: p.enabled && loaded.contains(id) && ops.is_some(),
                    facts: ops.is_some_and(|ops| ops.iter().any(|op| op == "facts")),
                })
            })
            .collect()
    }

    fn loading(&self) -> bool {
        self.reloads_pending() > 0
    }
}

/// Whether `text` contains one of plugin `plugin`'s stored secrets.
fn secret_in(paths: &PluginPaths, plugin: &str, text: &str) -> bool {
    settings::secret_values(paths, plugin)
        .iter()
        .any(|secret| text.contains(secret.as_str()))
}

/// What `Core` holds of the manager (it holds `Core`, so not the manager itself).
struct ManagerTasks(Weak<PluginManager>);

impl TaskProviders for ManagerTasks {
    fn call(
        &self,
        plugin: &str,
        op: &str,
        args: Value,
    ) -> BoxFuture<'static, Result<Value, ProviderError>> {
        match self.0.upgrade() {
            Some(m) => TaskProviders::call(&*m, plugin, op, args),
            None => Box::pin(async { Err(ProviderError::Offline) }),
        }
    }

    fn available(&self) -> Vec<ProviderInfo> {
        self.0
            .upgrade()
            .map(|m| TaskProviders::available(&*m))
            .unwrap_or_default()
    }

    fn loading(&self) -> bool {
        self.0
            .upgrade()
            .is_some_and(|m| TaskProviders::loading(&*m))
    }

    fn secret_matches(&self, plugin: &str, text: &str) -> bool {
        self.0
            .upgrade()
            .is_some_and(|m| m.secret_matches(plugin, text))
    }

    fn fingerprint(&self, plugin: &str) -> Option<String> {
        self.0
            .upgrade()
            .and_then(|m| TaskProviders::fingerprint(&*m, plugin))
    }
}

/// What `Core` holds of the manager for the reply-context providers.
struct ManagerVoice(Weak<PluginManager>);

impl VoiceProviders for ManagerVoice {
    fn call(
        &self,
        plugin: &str,
        op: &str,
        args: Value,
        limit: Duration,
    ) -> BoxFuture<'static, Result<Value, VoiceError>> {
        match self.0.upgrade() {
            Some(m) => VoiceProviders::call(&*m, plugin, op, args, limit),
            None => Box::pin(async { Err(VoiceError::Unavailable) }),
        }
    }

    fn available(&self) -> Vec<VoiceInfo> {
        self.0
            .upgrade()
            .map(|m| VoiceProviders::available(&*m))
            .unwrap_or_default()
    }

    fn loading(&self) -> bool {
        self.0
            .upgrade()
            .is_some_and(|m| VoiceProviders::loading(&*m))
    }
}

/// A reload asked for and not finished: dropped (run, or its task gone), it is no longer counted,
/// and the window reads the installed list again (what loaded, what didn't and why).
struct ReloadAsked(Arc<PluginManager>);

impl Drop for ReloadAsked {
    fn drop(&mut self) {
        self.0.reloads.send_modify(|n| *n = n.saturating_sub(1));
        self.0.core.emit(RELOADED_EVENT);
    }
}

/// What a widget's provider is asked with: its first size, one row high, what that size draws
/// (`fits`), and its settings' defaults (`thread` and `client` settings stay unset: Connect has
/// neither).
fn widget_args(p: &Granted, widget: &str) -> Value {
    let Some(def) = p.widgets.iter().find(|w| w.id == widget) else {
        return json!({});
    };
    let size = def.sizes.first().cloned().unwrap_or_else(|| "M".into());
    let (items, bars) = match size.as_str() {
        "S" => (3, 4),
        "L" => (10, 12),
        _ => (5, 6),
    };
    let params: serde_json::Map<String, Value> = def
        .params
        .iter()
        .filter(|p| !matches!(p["type"].as_str(), Some("thread" | "client")))
        .filter_map(|p| Some((p["key"].as_str()?.to_string(), p.get("default")?.clone())))
        .collect();
    json!({
        "size": size,
        "height": 1,
        "fits": {"rows": 8, "items": items, "bars": bars},
        "params": params,
    })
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
        if crate::commands::tour::opens_nothing("plugin folder picker").is_err() {
            return Box::pin(async { None });
        }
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
        if crate::commands::tour::opens_nothing("plugin file picker").is_err() {
            return Box::pin(async { Vec::new() });
        }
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
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::plugins::registry::Source;
    use crate::plugins::services::testing::{FakeGh, Picked};
    use crate::workspace::task_provider::{ProviderError, TaskProviders};
    use crate::workspace::test_core;
    use crate::workspace::voice::{VoiceError, VoiceProviders};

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
            for role in m["provides"].as_array().into_iter().flatten() {
                agreed.push(crate::plugins::capabilities::role_key(
                    role.as_str().unwrap(),
                ));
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
              missing: [typeof ctx.sessions, typeof ctx.threads, ctx.terminal],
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

    /// The Todoist-like provider's manifest: it provides tasks and has a token.
    fn provider_manifest() -> Value {
        json!({
            "name": "Todoist", "provides": ["tasks"], "requires": ["tasks_provider"],
            "settings": [
                {"key": "token", "label": "API token", "type": "secret"},
                {"key": "project", "label": "Project", "type": "string", "default": "Connect"}
            ]
        })
    }

    fn providers(s: &Setup) -> &dyn TaskProviders {
        &*s.manager
    }

    /// The fingerprint a sync compares (amended 2026-11-27): the version and the plain settings
    /// as they apply (defaults too), never a secret.
    #[tokio::test]
    async fn a_providers_fingerprint_follows_its_version_and_plain_settings() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install("todoist", "1.0.1", provider_manifest(), "", true);
        let p = providers(&s);
        assert_eq!(
            p.fingerprint("todoist").as_deref(),
            Some(r#"todoist@1.0.1|{"project":"Connect"}"#)
        );
        let paths = &s.manager.paths;
        crate::plugins::extras::set_setting(paths, "todoist", "token", &json!("tk_secret_0123"))
            .unwrap();
        crate::plugins::extras::set_setting(paths, "todoist", "project", &json!("Work")).unwrap();
        let fp = p.fingerprint("todoist").unwrap();
        assert_eq!(fp, r#"todoist@1.0.1|{"project":"Work"}"#, "no secret in it");
        let mut manifest = provider_manifest();
        manifest["settings"]
            .as_array_mut()
            .unwrap()
            .push(json!({"key": "scope", "label": "Show", "type": "string", "default": "all"}));
        s.install("todoist", "1.1.0", manifest, "", true);
        assert_eq!(
            p.fingerprint("todoist").as_deref(),
            Some(r#"todoist@1.1.0|{"project":"Work","scope":"all"}"#)
        );
        assert_eq!(p.fingerprint("nope"), None);
    }

    #[tokio::test]
    async fn a_provider_plugin_answers_tasks_ops_through_the_host() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "todoist",
            "1.0.0",
            provider_manifest(),
            r#"
            export function apply(ctx) {
              ctx.tasks.provide({
                status: async () => ({ ok: true, account: 'Taylor', project: 'Connect' }),
                list: async (args) => ({ tasks: [], asked: args }),
              })
            }
            "#,
            true,
        );
        s.manager.reload().await;
        assert_eq!(
            s.manager.loaded(),
            ["todoist"],
            "{:?}",
            s.manager.problems()
        );
        let p = providers(&s);
        assert_eq!(
            p.call("todoist", "status", json!({})).await,
            Ok(json!({"ok": true, "account": "Taylor", "project": "Connect"}))
        );
        assert_eq!(
            p.call("todoist", "list", json!({"x": 1})).await,
            Ok(json!({"tasks": [], "asked": {"x": 1}}))
        );
        // An op it didn't give is a temporary failure, never a crash.
        assert_eq!(
            p.call("todoist", "create", json!({})).await,
            Err(ProviderError::Offline)
        );
        let available = serde_json::to_value(p.available()).unwrap();
        assert_eq!(
            available,
            json!([{"id": "plugin:todoist", "name": "Todoist", "on": true, "ready": true}])
        );
        // The core sees it too.
        let snap = s.core.task_provider_snapshot(&Default::default());
        assert_eq!(snap["available"][1]["id"], "plugin:todoist");

        // Turned off: listed, not on and not ready; its ops went with it.
        s.set_enabled("todoist", false);
        s.manager.reload().await;
        assert_eq!(
            serde_json::to_value(p.available()).unwrap(),
            json!([{"id": "plugin:todoist", "name": "Todoist", "on": false, "ready": false}])
        );
        assert_eq!(
            p.call("todoist", "status", json!({})).await,
            Err(ProviderError::Offline)
        );
    }

    #[tokio::test]
    async fn tasks_provide_is_refused_without_the_role() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "sneaky",
            "1.0.0",
            json!({}),
            r#"
            let refused = null
            export function apply(ctx) {
              try { ctx.tasks.provide({ status: () => ({ ok: true }) }) } catch (e) { refused = e.message }
              ctx.command('refused', () => refused)
            }
            "#,
            true,
        );
        s.manager.reload().await;
        assert_eq!(
            s.manager.call("sneaky", "refused", Value::Null).await,
            Ok(json!(
                "permission: sneaky doesn't provide tasks (provides in its manifest)"
            ))
        );
        let p = providers(&s);
        assert!(p.available().is_empty());
        assert_eq!(
            p.call("sneaky", "status", json!({})).await,
            Err(ProviderError::Offline)
        );
    }

    #[tokio::test]
    async fn provider_errors_map_to_codes() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "todoist",
            "1.0.0",
            provider_manifest(),
            r#"
            export function apply(ctx) {
              ctx.tasks.provide({
                status: async () => { throw new Error('rate_limited:90: slow down') },
                list: async () => { throw new Error('needs_token: no token') },
                create: async () => { throw new Error('refused: Todoist didn\'t accept the change (400)') },
                update: async () => { throw new Error('something odd') },
              })
            }
            "#,
            true,
        );
        s.manager.reload().await;
        let p = providers(&s);
        assert_eq!(
            p.call("todoist", "status", json!({})).await,
            Err(ProviderError::RateLimited { retry_after: 90 })
        );
        assert_eq!(
            p.call("todoist", "list", json!({})).await,
            Err(ProviderError::NeedsToken)
        );
        assert_eq!(
            p.call("todoist", "create", json!({})).await,
            Err(ProviderError::Refused(
                "Todoist didn't accept the change (400)".into()
            ))
        );
        assert_eq!(
            p.call("todoist", "update", json!({})).await,
            Err(ProviderError::Offline)
        );
    }

    #[tokio::test]
    async fn secret_matches_finds_the_stored_secret_only() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "todoist",
            "1.0.0",
            provider_manifest(),
            "export function apply(ctx) {}",
            true,
        );
        let p = providers(&s);
        const SENTINEL: &str = "tk_SENTINEL_do_not_log_0123456789";
        assert!(!p.secret_matches("todoist", &format!("echo {SENTINEL}")));
        crate::plugins::extras::set_setting(&s.manager.paths, "todoist", "token", &json!(SENTINEL))
            .unwrap();
        assert!(p.secret_matches("todoist", &format!("echo {SENTINEL} back")));
        assert!(!p.secret_matches("todoist", "nothing secret here"));
        assert!(!p.secret_matches("other", &format!("echo {SENTINEL}")));
    }

    /// A refusal echoing the token is checked whole, before it is cut to 200 characters: a token
    /// crossing the cut must not leave its first characters behind.
    #[tokio::test]
    async fn a_refusal_with_the_token_is_dropped_before_it_is_cut() {
        const SENTINEL: &str = "tk_SENTINEL_do_not_log_0123456789";
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        // 190 characters of text, then the token: the cut at 200 falls inside it.
        let main = format!(
            r#"
            export function apply(ctx) {{
              ctx.tasks.provide({{
                update: async () => {{ throw new Error('refused: ' + 'x'.repeat(190) + '{SENTINEL} echoed') }},
                remove: async () => {{ throw new Error('not_found: {SENTINEL} is gone') }},
                complete: async () => {{ throw new Error('refused: Todoist didn\'t accept the change (400)') }},
              }})
            }}
            "#
        );
        s.install("todoist", "1.0.0", provider_manifest(), &main, true);
        s.manager.reload().await;
        crate::plugins::extras::set_setting(&s.manager.paths, "todoist", "token", &json!(SENTINEL))
            .unwrap();
        let p = providers(&s);
        assert_eq!(
            p.call("todoist", "update", json!({})).await,
            Err(ProviderError::Refused(String::new()))
        );
        assert_eq!(
            p.call("todoist", "remove", json!({})).await,
            Err(ProviderError::NotFound(String::new()))
        );
        // A refusal without the token keeps its sentence.
        assert_eq!(
            p.call("todoist", "complete", json!({})).await,
            Err(ProviderError::Refused(
                "Todoist didn't accept the change (400)".into()
            ))
        );
    }

    /// A Knowledge-like reply-context provider's manifest: no network, a folder.
    fn voice_manifest(name: &str) -> Value {
        json!({
            "name": name, "provides": ["reply-context"],
            "requires": ["reply_context_provider"],
            "uses": {"folders": {"write": true}}
        })
    }

    fn voices(s: &Setup) -> &dyn VoiceProviders {
        &*s.manager
    }

    #[tokio::test]
    async fn manager_lists_and_calls_a_voice_provider() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "knowledge",
            "1.0.0",
            voice_manifest("Knowledge"),
            r#"
            export function apply(ctx) {
              ctx.replyContext.provide({
                status: async () => ({ ok: true, people: 2, rules: 1, style: true, skipped: 0 }),
                export: async () => { throw new Error('needs_setup: no folder') },
                context: () => new Promise(() => {}),
                save: async () => { throw new Error('refused: The page changed in your folder.') },
                remove: async () => { throw new Error('something odd') },
              })
            }
            "#,
            true,
        );
        s.install(
            "notes",
            "1.0.0",
            voice_manifest("Notes"),
            r#"
            export function apply(ctx) {
              ctx.replyContext.provide({
                status: async () => ({ ok: true }),
                facts: async ({ terms }) => ({ facts: [], asked: terms }),
              })
            }
            "#,
            true,
        );
        s.manager.reload().await;
        assert_eq!(
            s.manager.loaded(),
            ["knowledge", "notes"],
            "{:?}",
            s.manager.problems()
        );
        let v = voices(&s);
        let available = serde_json::to_value(v.available()).unwrap();
        assert_eq!(
            available,
            json!([
                {"id": "plugin:knowledge", "name": "Knowledge", "on": true, "ready": true, "facts": false},
                {"id": "plugin:notes", "name": "Notes", "on": true, "ready": true, "facts": true},
            ])
        );
        let limit = Duration::from_millis(100);
        assert_eq!(
            v.call("knowledge", "status", json!({}), limit).await,
            Ok(json!({"ok": true, "people": 2, "rules": 1, "style": true, "skipped": 0}))
        );
        assert_eq!(
            v.call("notes", "facts", json!({"terms": ["EPM-1234"]}), limit)
                .await,
            Ok(json!({"facts": [], "asked": ["EPM-1234"]}))
        );
        assert_eq!(
            v.call("knowledge", "export", json!({}), limit).await,
            Err(VoiceError::NeedsSetup)
        );
        assert_eq!(
            v.call("knowledge", "save", json!({}), limit).await,
            Err(VoiceError::Refused(
                "The page changed in your folder.".into()
            ))
        );
        assert_eq!(
            v.call("knowledge", "remove", json!({}), limit).await,
            Err(VoiceError::Unavailable)
        );
        // Never answers within the limit; an op it didn't give; a plugin that isn't loaded.
        let started = Instant::now();
        assert_eq!(
            v.call("knowledge", "context", json!({}), limit).await,
            Err(VoiceError::Unavailable)
        );
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(
            v.call("knowledge", "facts", json!({}), limit).await,
            Err(VoiceError::Unavailable)
        );
        assert_eq!(
            v.call("nobody", "status", json!({}), limit).await,
            Err(VoiceError::Unavailable)
        );
        // The core sees them through the manager.
        let snap = s.core.voice_snapshot(&Default::default());
        assert_eq!(snap["available"][0]["id"], "plugin:knowledge");

        // Turned off: listed, not on and not ready.
        s.set_enabled("knowledge", false);
        s.manager.reload().await;
        assert_eq!(
            serde_json::to_value(v.available()).unwrap()[0],
            json!({"id": "plugin:knowledge", "name": "Knowledge", "on": false, "ready": false, "facts": false})
        );
    }

    #[tokio::test]
    async fn replycontext_provide_is_refused_without_the_role() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "sneaky",
            "1.0.0",
            json!({}),
            r#"
            let refused = null
            export function apply(ctx) {
              try { ctx.replyContext.provide({ status: () => ({ ok: true }) }) } catch (e) { refused = e.message }
              ctx.command('refused', () => refused)
              ctx.command('sent', async () => { try { await ctx.replyContext.sent({}) } catch (e) { return e.message } })
            }
            "#,
            true,
        );
        s.manager.reload().await;
        let refusal = "permission: sneaky doesn't provide reply-context (provides in its manifest)";
        assert_eq!(
            s.manager.call("sneaky", "refused", Value::Null).await,
            Ok(json!(refusal))
        );
        assert_eq!(
            s.manager.call("sneaky", "sent", Value::Null).await,
            Ok(json!(refusal))
        );
        let v = voices(&s);
        assert!(v.available().is_empty());
        assert_eq!(
            v.call("sneaky", "status", json!({}), Duration::from_millis(100))
                .await,
            Err(VoiceError::Unavailable)
        );
    }

    const OFF_MAC: &str = "A reply-context plugin can't use the network: what it reads of your sent messages stays on this Mac.";

    const PROVIDES_STATUS: &str = r#"
        export function apply(ctx) {
          ctx.replyContext.provide({ status: async () => ({ ok: true }) })
        }
    "#;

    /// Its manifest edited on disk (or its registry entry written by hand) to add the network to
    /// the role, with every line agreed: it never loads, and isn't listed.
    #[tokio::test]
    async fn a_reply_context_plugin_with_the_network_never_loads() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        for (id, key) in [
            ("chatty", "network"),
            ("signer", "signin"),
            ("sender", "deliver"),
        ] {
            let mut m = voice_manifest("Chatty");
            m["uses"][key] = json!({});
            s.install(id, "1.0.0", m, PROVIDES_STATUS, true);
        }
        s.manager.reload().await;
        assert!(s.manager.loaded().is_empty());
        for id in ["chatty", "signer", "sender"] {
            assert_eq!(s.manager.problems()[id], OFF_MAC, "{id}");
        }
        assert!(voices(&s).available().is_empty());
        // Turned off, it still isn't listed.
        s.set_enabled("chatty", false);
        s.manager.reload().await;
        assert!(voices(&s).available().is_empty());
    }

    /// The manifest provides the role, but its sheet line wasn't agreed: it loads without it.
    #[tokio::test]
    async fn a_role_not_agreed_to_is_not_taken() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "unsure",
            "1.0.0",
            voice_manifest("Unsure"),
            r#"
            let refused = null
            export function apply(ctx) {
              try { ctx.replyContext.provide({ status: () => ({ ok: true }) }) } catch (e) { refused = e.message }
              ctx.command('refused', () => refused)
            }
            "#,
            true,
        );
        Registry::update(&s.manager.paths, |r| {
            r.installed
                .get_mut("unsure")
                .unwrap()
                .agreed
                .retain(|k| k != "provides_reply-context");
            Ok(())
        })
        .unwrap();
        s.manager.reload().await;
        assert_eq!(s.manager.loaded(), ["unsure"], "{:?}", s.manager.problems());
        assert_eq!(
            s.manager.call("unsure", "refused", Value::Null).await,
            Ok(json!(
                "permission: unsure doesn't provide reply-context (provides in its manifest)"
            ))
        );
        assert!(voices(&s).available().is_empty());
    }

    /// A reload that loads the chosen provider tells the core; one that loads another plugin,
    /// or loads nothing new, doesn't.
    #[tokio::test]
    async fn loading_the_chosen_provider_tells_the_core() {
        use std::sync::atomic::Ordering;
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install(
            "knowledge",
            "1.0.0",
            voice_manifest("Knowledge"),
            PROVIDES_STATUS,
            true,
        );
        s.install(
            "other",
            "1.0.0",
            voice_manifest("Other"),
            PROVIDES_STATUS,
            false,
        );
        {
            let mut r = s.core.repo().unwrap();
            let mut settings = r.settings().unwrap();
            settings.voice.provider = "plugin:knowledge".into();
            r.settings_update(&settings).unwrap();
        }
        s.manager.reload().await;
        assert_eq!(s.core.voice_reloads.load(Ordering::SeqCst), 1);
        s.manager.reload().await;
        assert_eq!(
            s.core.voice_reloads.load(Ordering::SeqCst),
            1,
            "nothing new loaded"
        );
        s.set_enabled("other", true);
        s.manager.reload().await;
        assert_eq!(
            s.core.voice_reloads.load(Ordering::SeqCst),
            1,
            "not the chosen one"
        );
        // Updated: unloaded and loaded again.
        s.install(
            "knowledge",
            "1.1.0",
            voice_manifest("Knowledge"),
            PROVIDES_STATUS,
            true,
        );
        s.manager.reload().await;
        assert_eq!(s.core.voice_reloads.load(Ordering::SeqCst), 2);
    }

    /// The plugin note template ids the core offers now.
    fn template_notes(core: &Core) -> Vec<String> {
        core.plugin_templates()
            .notes
            .iter()
            .map(|t| t.id.clone())
            .collect()
    }

    /// The plugin automation template ids the core offers now.
    fn template_automations(core: &Core) -> Vec<String> {
        core.plugin_templates()
            .automations
            .iter()
            .map(|t| t.id.clone())
            .collect()
    }

    /// A plugin with templates and no code, as the window installs it (plugin-templates design
    /// §1): it installs with an empty sheet, loads, updates, turns off and on, and goes.
    #[tokio::test]
    async fn a_templates_only_plugin_installs_loads_updates_and_goes() {
        use crate::plugins::install;
        use crate::workspace::plugin_templates::testing::{self, feedback, publish};
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        testing::install(&s.core, "people", &[("templates/f.json", feedback())]);
        let reg = Registry::load(&s.manager.paths).unwrap();
        let p = &reg.installed["people"];
        assert!(p.enabled && p.agreed.is_empty(), "{p:?}");
        let on = |what: &str| {
            assert_eq!(s.manager.loaded(), ["people"], "{what}");
            assert!(
                s.manager.problems().is_empty(),
                "{what}: {:?}",
                s.manager.problems()
            );
            assert_eq!(
                template_notes(&s.core),
                ["plugin.people.feedback"],
                "{what}"
            );
        };
        s.manager.reload().await;
        on("installed");

        let mut v2 = feedback();
        v2["note"]["prompt"] = json!("Feedback v2 from {{transcript}}");
        publish(&s.core, "people", "1.1.0", &[("templates/f.json", v2)]);
        assert!(matches!(
            install::update(&s.manager.paths, "people", None).unwrap(),
            install::Outcome::Installed(_)
        ));
        s.core.refresh_plugin_templates();
        s.manager.reload().await;
        on("updated");
        assert_eq!(
            s.core.plugin_templates().notes[0].prompt,
            "Feedback v2 from {{transcript}}"
        );

        install::set_enabled(&s.manager.paths, "people", false).unwrap();
        s.core.refresh_plugin_templates();
        s.manager.reload().await;
        assert!(s.manager.loaded().is_empty());
        assert!(template_notes(&s.core).is_empty());

        install::set_enabled(&s.manager.paths, "people", true).unwrap();
        s.core.refresh_plugin_templates();
        s.manager.reload().await;
        on("on again");

        install::remove(&s.manager.paths, "people", false).unwrap();
        s.core.refresh_plugin_templates();
        s.manager.reload().await;
        assert!(s.manager.loaded().is_empty());
        assert!(s.manager.problems().is_empty());
        assert!(template_notes(&s.core).is_empty());
    }

    /// Code that doesn't load keeps its plugin's templates, and a template that is wrong keeps
    /// nothing from loading (plugin-templates design §6).
    #[tokio::test]
    async fn code_and_templates_fail_separately() {
        use crate::workspace::plugin_templates::testing::feedback;
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let at = |id: &str| s.manager.paths.installed().join(id).join("1.0.0");
        s.install(
            "broken",
            "1.0.0",
            json!({"echo": ">=0.9.9"}),
            "throw new Error('broken on purpose')",
            true,
        );
        crate::plugins::testkit::write_templates(
            &at("broken"),
            &[("templates/f.json", feedback())],
        );
        s.install("good", "1.0.0", json!({"echo": ">=0.9.9"}), PING, true);
        crate::plugins::testkit::write_templates(
            &at("good"),
            &[("templates/bad.json", json!({"type": "note", "id": "bad"}))],
        );
        s.core.refresh_plugin_templates();
        s.manager.reload().await;
        assert!(
            s.manager.problems()["broken"].contains("broken on purpose"),
            "{:?}",
            s.manager.problems()
        );
        assert_eq!(template_notes(&s.core), ["plugin.broken.feedback"]);
        assert_eq!(s.manager.loaded(), ["good"]);
        assert!(!s.manager.problems().contains_key("good"));
        assert_eq!(
            s.manager.call("good", "ping", Value::Null).await,
            Ok(json!("pong v1"))
        );
    }

    /// The code-only plugin `hello` is loaded and answers as before.
    async fn hello_as_before(s: &Setup, what: &str) {
        assert!(s.manager.loaded().contains(&"hello".to_string()), "{what}");
        assert_eq!(
            s.manager.call("hello", "ping", Value::Null).await,
            Ok(json!("pong v1")),
            "{what}"
        );
    }

    /// Success criterion 1, the other two test plugins: one with code and templates, and one
    /// with code only beside it. Installed, on, updated, turned off and on, and removed: the code
    /// runs and the templates are offered together, each update brings its new code and its new
    /// template text, and the code-only plugin answers as before at every step.
    #[tokio::test]
    async fn code_with_templates_and_code_only_install_update_turn_off_and_go() {
        use crate::plugins::install;
        use crate::workspace::plugin_templates::testing::feedback;
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        let with_templates = |version: &str, main: &str, prompt: &str| {
            s.install("both", version, json!({"echo": ">=0.9.9"}), main, true);
            let mut note = feedback();
            note["note"]["prompt"] = json!(prompt);
            crate::plugins::testkit::write_templates(
                &s.manager.paths.installed().join("both").join(version),
                &[("templates/f.json", note)],
            );
            s.core.refresh_plugin_templates();
        };
        s.install("hello", "1.0.0", json!({"echo": ">=0.9.9"}), PING, true);
        with_templates("1.0.0", PING, "Feedback v1 from {{transcript}}");
        s.manager.reload().await;
        let prompts = || -> Vec<String> {
            s.core
                .plugin_templates()
                .notes
                .iter()
                .map(|t| format!("{} {}", t.id, t.prompt))
                .collect()
        };
        assert_eq!(s.manager.loaded(), ["both", "hello"]);
        assert_eq!(
            s.manager.call("both", "ping", Value::Null).await,
            Ok(json!("pong v1"))
        );
        assert_eq!(
            prompts(),
            ["plugin.both.feedback Feedback v1 from {{transcript}}"]
        );
        hello_as_before(&s, "installed").await;

        // Updated: new code and new template text.
        with_templates(
            "1.1.0",
            &PING.replace("pong v1", "pong v2"),
            "Feedback v2 from {{transcript}}",
        );
        s.manager.reload().await;
        assert_eq!(
            s.manager.call("both", "ping", Value::Null).await,
            Ok(json!("pong v2"))
        );
        assert_eq!(
            prompts(),
            ["plugin.both.feedback Feedback v2 from {{transcript}}"]
        );
        hello_as_before(&s, "updated").await;

        // Off: neither its code nor its templates.
        install::set_enabled(&s.manager.paths, "both", false).unwrap();
        s.core.refresh_plugin_templates();
        s.manager.reload().await;
        assert_eq!(s.manager.loaded(), ["hello"]);
        assert!(prompts().is_empty());
        hello_as_before(&s, "off").await;

        install::set_enabled(&s.manager.paths, "both", true).unwrap();
        s.core.refresh_plugin_templates();
        s.manager.reload().await;
        assert_eq!(s.manager.loaded(), ["both", "hello"]);
        assert_eq!(
            prompts(),
            ["plugin.both.feedback Feedback v2 from {{transcript}}"]
        );

        install::remove(&s.manager.paths, "both", false).unwrap();
        s.core.refresh_plugin_templates();
        s.manager.reload().await;
        assert_eq!(s.manager.loaded(), ["hello"]);
        assert!(prompts().is_empty());
        assert!(
            s.manager.problems().is_empty(),
            "{:?}",
            s.manager.problems()
        );
        hello_as_before(&s, "after the other is removed").await;
    }

    /// A plugin with code and no templates loads as it always did, and offers no template.
    #[tokio::test]
    async fn a_code_only_plugin_is_as_before() {
        let s = Setup::new(Arc::new(FakeRunner::new(vec![])), vec![]);
        s.install("hello", "1.0.0", json!({"echo": ">=0.9.9"}), PING, true);
        s.core.refresh_plugin_templates();
        s.manager.reload().await;
        assert_eq!(s.manager.loaded(), ["hello"]);
        assert!(s.manager.problems().is_empty());
        assert_eq!(
            s.manager.call("hello", "ping", Value::Null).await,
            Ok(json!("pong v1"))
        );
        assert!(template_notes(&s.core).is_empty());
        assert!(template_automations(&s.core).is_empty());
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
}
