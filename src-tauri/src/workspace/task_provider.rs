//! The task provider's open tasks, held in memory (todoist-tasks-provider-read): read from the
//! active provider plugin's `tasks:list`, checked, mapped to the task body every reader uses,
//! and never written to the repository or kept across a failed read or a restart.
//!
//! The background round calls [`Core::maybe_read_provider`]: [`Core::provider_round`] decides
//! whether a read starts, the ask is spawned, and [`Core::provider_answer`] applies its answer
//! only when it belongs to the latest read started.
use super::models::now;
use super::plugin_data::AskError;
use super::task_sync::problems::{classify, Problem};
use super::Core;
use chrono::Datelike;
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

/// A read not answered by then failed.
const DEADLINE: Duration = Duration::from_secs(10);
/// The list is read again every this many rounds.
const READ_TICKS: u64 = 60;
/// More items than this is a wrong-shaped answer.
const ITEMS_MAX: usize = 5_000;
/// A `text` or `notes` longer than this (in characters) is a wrong-shaped answer.
const TEXT_MAX: usize = 2_000;
const NOTES_MAX: usize = 20_000;
/// After an answer over `ITEMS_MAX`, the next read waits this long (seconds, one round each).
const OVERSIZE_WAIT: i64 = 900;
/// Due dates before this year are slips, as in `tasks.rs`.
const DUE_YEAR_MIN: i32 = 2000;

/// Where the provider's list stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ReadState {
    /// No answer since the provider became the registered one.
    #[default]
    Pending,
    Read,
    Unreadable,
}

/// The provider's list, as `Core` holds it.
#[derive(Default)]
pub(crate) struct ProviderList {
    /// The registered list-capable provider, as the last round found it.
    plugin: Option<String>,
    state: ReadState,
    /// When the list was last read well.
    read_at: Option<i64>,
    tasks: Vec<Value>,
    /// The latest read started; only its answer is applied.
    seq: u64,
    in_flight: bool,
    /// A good read since Connect started.
    good_since_start: bool,
    /// No read starts before this time (backoff).
    not_before: i64,
    /// Last round: a provider was registered and `taskList` was `provider`.
    active: bool,
    /// A read came due but could not start (in flight or backing off): it starts on the first
    /// round that can.
    owed: bool,
    /// From the settings, as the last round read them.
    chosen: bool,
    personal: bool,
    zone: Option<Tz>,
}

impl ProviderList {
    fn in_use(&self) -> bool {
        self.personal && self.read()
    }

    /// The list is chosen and read, whichever workspace is active.
    fn read(&self) -> bool {
        self.plugin.is_some() && self.chosen && self.state == ReadState::Read
    }

    /// What the window sees of the list, apart from its tasks and time.
    fn shown(&self) -> (Option<String>, ReadState, bool, bool) {
        (
            self.plugin.clone(),
            self.state,
            self.in_use(),
            self.personal,
        )
    }
}

/// Why a read failed.
enum Failed {
    /// More than `ITEMS_MAX` items.
    Oversize,
    /// The provider asked to wait this many seconds.
    RateLimited(i64),
    /// Any other error, timeout or wrong shape.
    Other,
}

fn chars(v: &Value) -> usize {
    v.as_str().map_or(0, |s| s.chars().count())
}

/// The answer's open tasks, mapped, or why it is a failed read.
fn checked(answer: &Value, zone: Tz) -> Result<Vec<Value>, Failed> {
    // A bare array, or `{tasks: [...]}` as Todoist 1.1.0 answers.
    let items = answer
        .as_array()
        .or_else(|| answer.get("tasks").and_then(Value::as_array))
        .ok_or(Failed::Other)?;
    if items.len() > ITEMS_MAX {
        return Err(Failed::Oversize);
    }
    if items
        .iter()
        .any(|i| chars(&i["text"]) > TEXT_MAX || chars(&i["notes"]) > NOTES_MAX)
    {
        return Err(Failed::Other);
    }
    Ok(items.iter().filter_map(|i| map_item(i, zone)).collect())
}

/// A due date as `YYYY-MM-DD`: an all-day date as it is, a time with `Z` or an offset in
/// `zone`, a floating time by its own date. `None` when unparsable or before `DUE_YEAR_MIN`.
fn due_day(due: &str, zone: Tz) -> Option<String> {
    let day = if due.len() == 10 {
        chrono::NaiveDate::parse_from_str(due, "%Y-%m-%d").ok()
    } else if let Ok(t) = chrono::DateTime::parse_from_rfc3339(due) {
        Some(t.with_timezone(&zone).date_naive())
    } else {
        chrono::NaiveDateTime::parse_from_str(due, "%Y-%m-%dT%H:%M:%S%.f")
            .ok()
            .map(|t| t.date())
    };
    day.filter(|d| d.year() >= DUE_YEAR_MIN)
        .map(|d| d.format("%Y-%m-%d").to_string())
}

fn trimmed(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// One provider item as the task body every reader uses; `None` for a done item or one with no
/// id or text.
pub(crate) fn map_item(item: &Value, zone: Tz) -> Option<Value> {
    if item["done"] == true {
        return None;
    }
    let id = trimmed(&item["id"])?;
    let text = item["text"].as_str()?;
    let due = item["due"]
        .as_str()
        .or_else(|| item["due"]["date"].as_str())
        .and_then(|d| due_day(d, zone));
    let name = trimmed(&item["owner"]["name"]);
    let owner = trimmed(&item["owner"]["address"]).or(name).unwrap_or("You");
    let labels: Vec<&str> = item["labels"]
        .as_array()
        .map(|l| l.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    Some(json!({
        "id": id,
        "text": text,
        "notes": item["notes"].as_str(),
        "due": due,
        "owner": owner,
        "ownerName": name,
        "status": "todo",
        "meetingId": item["meetingId"].as_str(),
        "url": item["url"].as_str(),
        "labels": labels,
        "updatedAt": item["updatedAt"],
        "providerKind": item["kind"],
        "providerSource": item["source"],
    }))
}

impl Core {
    fn provider_list(&self) -> MutexGuard<'_, ProviderList> {
        self.task_provider.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Called each background round: starts a read of the provider's list when one is due,
    /// spawned with a 10 s deadline, never awaited here.
    pub(crate) fn maybe_read_provider(self: &Arc<Self>, ticks: u64) {
        let Some((seq, plugin)) = self.provider_round(ticks, now()) else {
            return;
        };
        let ask = match self.plugin_caller.get() {
            Some(caller) => caller.ask_tasks(&plugin, "list", json!({}), Instant::now() + DEADLINE),
            None => Box::pin(async { Err(AskError::NotLoaded) }),
        };
        let core = self.clone();
        tauri::async_runtime::spawn(async move {
            // The host may run a started call past its deadline: the read ends at it anyway.
            let answer = tokio::time::timeout(DEADLINE, ask)
                .await
                .unwrap_or(Err(AskError::Timeout));
            core.provider_answer(seq, answer, now());
        });
    }

    /// Takes in the registered provider and the settings, and says which read starts now, if
    /// any: on activation (a list provider registered and `taskList` is `provider`, not so the
    /// round before) and every `READ_TICKS` while active; none while one is in flight or before
    /// the backoff ends. A provider that goes away or changes resets the list.
    pub(in crate::workspace) fn provider_round(
        &self,
        ticks: u64,
        now: i64,
    ) -> Option<(u64, String)> {
        let provider = self
            .plugin_caller
            .get()
            .and_then(|c| c.task_provider())
            .map(|(p, _)| p);
        let settings = self.repo().and_then(|r| r.settings()).ok()?;
        let (start, changed) = {
            let mut l = self.provider_list();
            let before = l.shown();
            if l.plugin != provider {
                let (seq, good, not_before) = (l.seq + 1, l.good_since_start, l.not_before);
                *l = ProviderList {
                    plugin: provider.clone(),
                    seq,
                    good_since_start: good,
                    not_before,
                    ..Default::default()
                };
            }
            l.chosen = settings.meetings.task_list == "provider";
            l.personal = settings.active_workspace == "personal";
            l.zone = Some(settings.time_zone.parse().unwrap_or(chrono_tz::UTC));
            let active = l.plugin.is_some() && l.chosen;
            let due = active && (!l.active || l.owed || ticks.is_multiple_of(READ_TICKS));
            l.active = active;
            let start = due && !l.in_flight && now >= l.not_before;
            l.owed = due && !start;
            if start {
                l.seq += 1;
                l.in_flight = true;
            }
            let start = start.then(|| (l.seq, l.plugin.clone().unwrap_or_default()));
            (start, l.shown() != before)
        };
        if changed {
            self.emit("workspace:changed");
        }
        start
    }

    /// Applies the answer of read `seq` when it is the latest read started: a good answer
    /// becomes the list, any failure clears it. Tells the window only when the list or its
    /// state changed.
    pub(in crate::workspace) fn provider_answer(
        &self,
        seq: u64,
        answer: Result<Value, AskError>,
        now: i64,
    ) {
        let changed = {
            let mut l = self.provider_list();
            if seq != l.seq || !l.in_flight {
                return;
            }
            l.in_flight = false;
            let before = l.shown();
            let zone = l.zone.unwrap_or(chrono_tz::UTC);
            let read = match answer {
                Ok(v) => checked(&v, zone),
                Err(e) => Err(match classify(&e) {
                    Problem::RateLimited(n) => Failed::RateLimited(n),
                    _ => Failed::Other,
                }),
            };
            let tasks_changed = match read {
                Ok(tasks) => {
                    let changed = tasks != l.tasks;
                    l.tasks = tasks;
                    l.state = ReadState::Read;
                    l.read_at = Some(now);
                    l.good_since_start = true;
                    changed
                }
                Err(why) => {
                    match why {
                        Failed::Oversize => l.not_before = now + OVERSIZE_WAIT,
                        Failed::RateLimited(n) => l.not_before = now + n,
                        Failed::Other => {}
                    }
                    log::warn!("tasks: the provider's list could not be read");
                    let changed = !l.tasks.is_empty();
                    l.tasks.clear();
                    l.state = ReadState::Unreadable;
                    l.read_at = None;
                    changed
                }
            };
            tasks_changed || l.shown() != before
        };
        if changed {
            self.emit("workspace:changed");
        }
    }
}

// Readers of the list: the snapshot, the task operations and the reminder use them as they come.
impl Core {
    /// The provider's open tasks, only while its list is in use (the snapshot's `inUse`).
    #[cfg(test)]
    pub(crate) fn provider_tasks(&self) -> Option<Vec<Value>> {
        let l = self.provider_list();
        l.in_use().then(|| l.tasks.clone())
    }

    /// The provider's open tasks while chosen and read, whichever workspace is active: the
    /// due-today reminder and the menu-bar Tasks count follow the personal list.
    pub(crate) fn provider_tasks_read(&self) -> Option<Vec<Value>> {
        let l = self.provider_list();
        l.read().then(|| l.tasks.clone())
    }

    /// The snapshot's `taskProvider`: null unless a provider is registered and `personal` is
    /// the active workspace. A list with no answer yet shows as `pending`.
    pub(crate) fn provider_view(&self) -> Value {
        let l = self.provider_list();
        let Some(plugin) = l.plugin.as_deref().filter(|_| l.personal) else {
            return Value::Null;
        };
        let mut view = json!({
            "plugin": plugin,
            "name": plugin,
            "state": match l.state {
                ReadState::Pending => "pending",
                ReadState::Read => "read",
                ReadState::Unreadable => "unreadable",
            },
            "inUse": l.in_use(),
            "tasks": l.tasks,
        });
        if let Some(at) = l.read_at.filter(|_| l.state == ReadState::Read) {
            view["readAt"] = json!(at);
        }
        view
    }

    /// No good read since start while a provider is registered and `taskList` is `provider`.
    pub(crate) fn provider_awaiting_first_read(&self) -> bool {
        let l = self.provider_list();
        !l.good_since_start && l.plugin.is_some() && l.chosen
    }

    /// Whether `id` is a task of the provider's list in use.
    pub(crate) fn provider_owns(&self, id: &str) -> bool {
        self.provider_owner(id).is_some()
    }

    /// The provider plugin whose list in use holds `id`, if any.
    pub(crate) fn provider_owner(&self, id: &str) -> Option<String> {
        let l = self.provider_list();
        let owns = l.in_use() && l.tasks.iter().any(|t| t["id"] == id);
        owns.then(|| l.plugin.clone()).flatten()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::workspace::ai::tests::{mutation, ready};
    use crate::workspace::models::Operation;
    use crate::workspace::plugin_data::{AskError, PluginCaller};
    use crate::workspace::{test_core, Core};
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    const T: i64 = 1_800_000_000;
    const MOSCOW: chrono_tz::Tz = chrono_tz::Europe::Moscow;

    /// A plugin host with one task provider (or none) whose `list` never answers by itself.
    pub(in crate::workspace) struct Fake {
        provider: Mutex<Option<String>>,
        asks: AtomicUsize,
    }

    impl Fake {
        pub(in crate::workspace) fn new(provider: &str) -> Arc<Fake> {
            Arc::new(Fake {
                provider: Mutex::new(Some(provider.into())),
                asks: AtomicUsize::new(0),
            })
        }
    }

    impl PluginCaller for Fake {
        fn call_plugin(
            &self,
            _plugin: &str,
            _command: &str,
            _args: Value,
        ) -> futures_util::future::BoxFuture<'static, Result<Value, String>> {
            Box::pin(async { Err("no".to_string()) })
        }

        fn task_provider(&self) -> Option<(String, Vec<String>)> {
            let p = self.provider.lock().unwrap().clone();
            p.map(|p| (p, vec!["list".into()]))
        }

        fn ask_tasks(
            &self,
            _plugin: &str,
            _op: &str,
            _args: Value,
            _deadline: Instant,
        ) -> futures_util::future::BoxFuture<'static, Result<Value, AskError>> {
            self.asks.fetch_add(1, SeqCst);
            Box::pin(futures_util::future::pending())
        }
    }

    fn setup(dir: &std::path::Path) -> (Arc<Core>, Arc<Fake>) {
        let core = test_core(
            dir,
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        );
        let fake = Arc::new(Fake {
            provider: Mutex::new(Some("todo".into())),
            asks: AtomicUsize::new(0),
        });
        core.set_plugin_caller(fake.clone());
        (core, fake)
    }

    fn set_provider(fake: &Fake, p: Option<&str>) {
        *fake.provider.lock().unwrap() = p.map(String::from);
    }

    async fn set_task_list(core: &Arc<Core>, list: &str) {
        let req = mutation(
            core,
            Operation::SettingsUpdate,
            json!({"meetings": {"taskList": list}}),
        );
        core.request(req).await.unwrap();
    }

    pub(in crate::workspace) fn items(n: usize) -> Value {
        Value::Array(
            (0..n)
                .map(|i| json!({"id": format!("t{i}"), "text": format!("Task {i}")}))
                .collect(),
        )
    }

    fn ids(core: &Core) -> Option<Vec<String>> {
        core.provider_tasks().map(|t| {
            t.iter()
                .map(|t| t["id"].as_str().unwrap().to_string())
                .collect()
        })
    }

    /// Starts a read at `ticks` and answers it.
    pub(in crate::workspace) fn read(
        core: &Core,
        ticks: u64,
        now: i64,
        answer: Result<Value, AskError>,
    ) {
        let (seq, _) = core.provider_round(ticks, now).expect("a read starts");
        core.provider_answer(seq, answer, now);
    }

    fn mapped(item: Value) -> Value {
        map_item(&item, MOSCOW).expect("mapped")
    }

    // Answer shape

    #[test]
    fn list_answer_wrapped_in_tasks_is_read() {
        // Todoist 1.1.0's `list` answers `{tasks: [...]}`, not a bare array.
        let answer = json!({"tasks": [{"id": "1", "text": "t", "due": "2026-12-17"}]});
        let tasks = checked(&answer, MOSCOW)
            .ok()
            .expect("a {tasks} answer is a good read");
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0]["text"], "t");
    }

    #[test]
    fn list_answer_bare_array_still_read() {
        let answer = json!([{"id": "1", "text": "t"}]);
        assert_eq!(checked(&answer, MOSCOW).ok().expect("good read").len(), 1);
    }

    #[test]
    fn list_answer_without_tasks_array_fails() {
        assert!(checked(&json!({"tasks": "x"}), MOSCOW).is_err());
        assert!(checked(&json!({}), MOSCOW).is_err());
    }

    // Mapping

    #[test]
    fn due_all_day_kept() {
        let t = mapped(json!({"id": "1", "text": "t", "due": "2026-12-17"}));
        assert_eq!(t["due"], "2026-12-17");
    }

    #[test]
    fn due_floating_time_takes_date() {
        let t = mapped(json!({"id": "1", "text": "t", "due": "2026-12-17T23:30:00"}));
        assert_eq!(t["due"], "2026-12-17", "a floating time is already local");
    }

    #[test]
    fn due_with_z_uses_workspace_zone() {
        let t = mapped(json!({"id": "1", "text": "t", "due": "2026-12-17T23:30:00Z"}));
        assert_eq!(t["due"], "2026-12-18");
    }

    #[test]
    fn due_invalid_or_before_2000_is_null() {
        for due in [
            json!("nope"),
            json!("1999-12-31"),
            json!("2026-02-30"),
            json!("0002-11-20T10:00:00"),
            json!(null),
        ] {
            let t = mapped(json!({"id": "1", "text": "t", "due": due}));
            assert_eq!(t["due"], Value::Null, "{due}");
        }
    }

    #[test]
    fn empty_owner_is_you() {
        for owner in [
            json!(null),
            json!({"name": "", "address": ""}),
            json!({"name": null, "address": null}),
        ] {
            let t = mapped(json!({"id": "1", "text": "t", "owner": owner}));
            assert_eq!(t["owner"], "You", "{owner}");
            assert_eq!(t["ownerName"], Value::Null);
        }
        let t = mapped(json!({"id": "1", "text": "t"}));
        assert_eq!(t["owner"], "You");
    }

    #[test]
    fn owner_object_maps_address_and_name() {
        let t = mapped(
            json!({"id": "1", "text": "t", "owner": {"name": "Ann Lee", "address": "ann@x.com"}}),
        );
        assert_eq!(t["owner"], "ann@x.com");
        assert_eq!(t["ownerName"], "Ann Lee");
        let t =
            mapped(json!({"id": "1", "text": "t", "owner": {"name": "Ann Lee", "address": null}}));
        assert_eq!(t["owner"], "Ann Lee");
        assert_eq!(t["ownerName"], "Ann Lee");
    }

    #[test]
    fn kind_and_source_renamed() {
        let t = mapped(json!({
            "id": "1", "text": "t", "notes": "n", "kind": "task", "source": "todoist",
            "key": "k", "meetingId": "m1", "url": "https://x", "labels": ["a", 3, "b"],
            "updatedAt": "2026-12-17T10:00:00Z"
        }));
        assert_eq!(
            t,
            json!({
                "id": "1", "text": "t", "notes": "n", "due": null, "owner": "You",
                "ownerName": null, "status": "todo", "meetingId": "m1", "url": "https://x",
                "labels": ["a", "b"], "updatedAt": "2026-12-17T10:00:00Z",
                "providerKind": "task", "providerSource": "todoist"
            })
        );
    }

    #[test]
    fn done_items_dropped() {
        assert_eq!(
            map_item(&json!({"id": "1", "text": "t", "done": true}), MOSCOW),
            None
        );
        assert!(map_item(&json!({"id": "1", "text": "t", "done": false}), MOSCOW).is_some());
    }

    // Validation

    #[test]
    fn over_5000_items_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        read(&core, 0, T, Ok(items(5_000)));
        assert_eq!(core.provider_tasks().map(|t| t.len()), Some(5_000));
        read(&core, 60, T + 60, Ok(items(5_001)));
        assert_eq!(core.provider_tasks(), None);
        assert_eq!(core.provider_view()["state"], "unreadable");
    }

    #[test]
    fn long_text_or_notes_is_unreadable() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        let long = |field: &str, n: usize| json!([{"id": "1", "text": "t", field: "x".repeat(n)}]);
        let mut ticks = 0;
        for (answer, good) in [
            (long("text", 2_000), true),
            (long("text", 2_001), false),
            (long("notes", 20_000), true),
            (long("notes", 20_001), false),
            (json!({"tasks": "x"}), false),
        ] {
            read(&core, ticks, T + ticks as i64, Ok(answer));
            assert_eq!(core.provider_tasks().is_some(), good, "at tick {ticks}");
            ticks += 60;
        }
    }

    // Reads

    #[test]
    fn failed_read_clears_list() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        let mut ticks = 0;
        for failure in [
            Err(AskError::Error("boom".into())),
            Err(AskError::Timeout),
            Ok(json!([{"id": "1", "text": "x".repeat(2_001)}])),
        ] {
            read(&core, ticks, T + ticks as i64, Ok(items(2)));
            assert_eq!(ids(&core), Some(vec!["t0".into(), "t1".into()]));
            assert!(core.provider_owns("t0"));
            assert_eq!(core.provider_view()["state"], "read");
            assert_eq!(core.provider_view()["inUse"], true);
            ticks += 60;

            read(&core, ticks, T + ticks as i64, failure);
            assert_eq!(core.provider_tasks(), None, "falls back in the same update");
            assert!(!core.provider_owns("t0"));
            let view = core.provider_view();
            assert_eq!(view["state"], "unreadable");
            assert_eq!(view["inUse"], false);
            assert_eq!(view["tasks"], json!([]));
            assert_eq!(view.get("readAt"), None);
            ticks += 60;
        }
    }

    #[test]
    fn stale_answer_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let (core, fake) = setup(dir.path());
        let (a, _) = core.provider_round(0, T).expect("read A starts");
        set_provider(&fake, None);
        assert_eq!(core.provider_round(1, T + 1), None);
        set_provider(&fake, Some("todo"));
        let (b, _) = core.provider_round(2, T + 2).expect("read B starts");
        core.provider_answer(b, Err(AskError::Timeout), T + 3);
        core.provider_answer(a, Ok(items(2)), T + 4);
        assert_eq!(core.provider_tasks(), None, "the list stays cleared");
        assert_eq!(core.provider_view()["state"], "unreadable");
    }

    #[tokio::test]
    async fn single_flight() {
        let dir = tempfile::tempdir().unwrap();
        let (core, fake) = setup(dir.path());
        core.maybe_read_provider(0);
        core.maybe_read_provider(60);
        core.maybe_read_provider(120);
        assert_eq!(
            fake.asks.load(SeqCst),
            1,
            "no second ask while one is in flight"
        );
        assert_eq!(core.provider_round(180, T), None);
    }

    #[tokio::test]
    async fn reads_on_activation_and_every_60_ticks() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        // Activation from Pending, at tick 1: at once.
        let (seq, _) = core.provider_round(1, T).expect("a read starts");
        assert!(core.provider_awaiting_first_read());
        core.provider_answer(seq, Ok(items(1)), T);
        assert!(!core.provider_awaiting_first_read());
        for ticks in [2, 30, 59] {
            assert_eq!(core.provider_round(ticks, T + ticks as i64), None);
        }
        read(&core, 60, T + 60, Err(AskError::Timeout));
        assert!(
            !core.provider_awaiting_first_read(),
            "a good read since start counts"
        );
        read(&core, 120, T + 120, Ok(items(1)));

        set_task_list(&core, "connect").await;
        assert_eq!(core.provider_round(121, T + 121), None);
        assert_eq!(core.provider_tasks(), None, "Connect's list is in use");
        assert_eq!(core.provider_round(180, T + 180), None, "no reads off");
        assert!(!core.provider_awaiting_first_read());

        set_task_list(&core, "provider").await;
        read(&core, 181, T + 181, Ok(items(2)));
        assert_eq!(core.provider_tasks().map(|t| t.len()), Some(2));
    }

    #[test]
    fn rate_limited_delays_next_read() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        read(
            &core,
            0,
            T,
            Err(AskError::Error("plugin_error: rate_limited:300".into())),
        );
        assert_eq!(core.provider_tasks(), None);
        for ticks in [60, 120, 240] {
            assert_eq!(core.provider_round(ticks, T + ticks as i64), None);
        }
        read(&core, 300, T + 300, Ok(items(1)));
        assert!(core.provider_tasks().is_some());
    }

    #[test]
    fn read_starts_when_an_odd_backoff_ends() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        read(
            &core,
            0,
            T,
            Err(AskError::Error("plugin_error: rate_limited:301".into())),
        );
        assert_eq!(core.provider_round(300, T + 300), None);
        assert!(
            core.provider_round(301, T + 301).is_some(),
            "the read owed at 300 starts when the backoff ends"
        );
    }

    #[tokio::test]
    async fn activation_during_backoff_reads_when_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        read(
            &core,
            0,
            T,
            Err(AskError::Error("plugin_error: rate_limited:100".into())),
        );
        set_task_list(&core, "connect").await;
        assert_eq!(core.provider_round(10, T + 10), None);
        set_task_list(&core, "provider").await;
        assert_eq!(core.provider_round(20, T + 20), None, "still backing off");
        assert_eq!(core.provider_round(60, T + 60), None);
        assert!(
            core.provider_round(100, T + 100).is_some(),
            "the activation read is not lost to the backoff"
        );
    }

    #[test]
    fn pending_until_first_answer() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        let (seq, _) = core.provider_round(0, T).unwrap();
        assert_eq!(core.provider_view()["state"], "pending");
        core.provider_answer(seq, Err(AskError::Timeout), T);
        assert_eq!(core.provider_view()["state"], "unreadable");
    }

    /// Regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[test]
    fn contract_fixtures_match_a_read_task_provider() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        read(
            &core,
            0,
            T,
            Ok(json!([
                {"id": "p1", "text": "Pay the invoice", "notes": "By card", "due": "2027-01-15",
                 "owner": {"name": "Ann Lee", "address": "ann@x.com"}, "meetingId": "mt1",
                 "url": "https://todoist.test/p1", "labels": ["work"], "updatedAt": "2027-01-15T07:00:00Z",
                 "kind": "task", "source": "todoist"},
                {"id": "p2", "text": "Someday idea", "due": null, "owner": null},
            ])),
        );
        let view = core.provider_view();
        assert_eq!(view["plugin"], "todo");
        assert_eq!(view["name"], "todo");
        assert_eq!(view["readAt"], T);
        assert_eq!(view["state"], "read");
        assert_eq!(view["inUse"], true);
        crate::plugins::testkit::contract_fixture("task-provider.json", &view);
    }

    #[test]
    fn oversize_backs_off_900_ticks() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        read(&core, 0, T, Ok(items(5_001)));
        for ticks in [60, 480, 840] {
            assert_eq!(core.provider_round(ticks, T + ticks as i64), None);
        }
        read(&core, 900, T + 900, Ok(items(1)));
        assert!(core.provider_tasks().is_some());
    }

    #[test]
    fn change_emits_once() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        let dirty = || core.menu_bar_dirty.swap(false, SeqCst);
        let (seq, _) = core.provider_round(0, T).unwrap();
        dirty();
        core.provider_answer(seq, Ok(items(2)), T);
        assert!(dirty(), "a new list emits");
        read(&core, 60, T + 60, Ok(items(2)));
        assert!(!dirty(), "an identical read emits nothing");
        read(&core, 120, T + 120, Ok(items(3)));
        assert!(dirty(), "changed tasks emit");
        read(&core, 180, T + 180, Err(AskError::Timeout));
        assert!(dirty(), "a failure emits");
        read(&core, 240, T + 240, Err(AskError::Timeout));
        assert!(!dirty(), "a second failure changes nothing");
    }
}
