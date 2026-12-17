//! The task provider's open tasks, held in memory (todoist-tasks-provider-read): read from the
//! active provider plugin's `tasks:list`, checked, mapped to the task body every reader uses,
//! and never written to the repository or kept across a failed read or a restart.
//!
//! The background round calls [`Core::maybe_read_provider`]: [`Core::provider_round`] decides
//! whether a read starts, the ask is spawned, and [`Core::provider_answer`] applies its answer
//! only when it belongs to the latest read started.
use super::models::now;
use super::plugin_data::AskError;
use super::repository::Repository;
use super::task_sync::problems::{classify, Problem};
use super::task_sync::round;
use super::task_sync::store::{self, Entry, Period, Periods, Sent};
use super::tasks::status_of;
use super::Core;
use chrono::Datelike;
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, MutexGuard};
use std::time::Duration;

/// A read not answered by then failed.
pub(in crate::workspace) const DEADLINE: Duration = Duration::from_secs(10);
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
/// The first wait after a failed round (seconds), doubling each failure up to `BACKOFF_MAX`.
const BACKOFF_MIN: i64 = 30;
const BACKOFF_MAX: i64 = 600;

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
    /// `taskList` was saved as other than `provider` since the last round: that round turns the
    /// provider off and on again even when it never saw it off.
    lapsed: bool,
    /// From the settings, as the last round read them.
    chosen: bool,
    personal: bool,
    zone: Option<Tz>,
    /// The last failure's wait (seconds), 0 after a good round.
    backoff: i64,
    /// A `needs_token:` failure holds pushes until a good read or a settings change.
    token_hold: bool,
    /// Entries the provider answered (their `taskId`, `op` and `fields`), overlaid on the list
    /// until a read is applied.
    answered: Vec<Entry>,
    /// The text of the task whose change the provider refused, until a later good sync.
    refused: Option<String>,
    /// The round that refused it.
    refused_in: u64,
    /// The last failure, until a good read.
    problem: Option<Problem>,
    /// Reads before this `seq` started before the provider last turned on: not applied.
    fresh_from: u64,
    /// The creates out now (`<plugin>:<recordId>`), kept when the provider changes: none is
    /// sent again while it may still run.
    creating: HashSet<String>,
}

/// A provider turning on or off as the task list. [`Core::provider_round`] finds it under
/// `ProviderList` and writes it with [`Core::record_activations`] after releasing the lock:
/// `on` opens a period `{from: now}` and resets the plugin's links to their records; off closes
/// the open period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Activation {
    pub plugin: String,
    pub on: bool,
}

impl ProviderList {
    /// Rows stamped with `plugin` are held (never read, sent or deleted) unless `plugin` is the
    /// registered provider and `taskList` is `provider`.
    fn held(&self, plugin: &str) -> bool {
        !(self.chosen && self.plugin.as_deref() == Some(plugin))
    }

    /// A retryable failure at `now`: the next round waits the `rate_limited` n, or the backoff,
    /// doubling from `BACKOFF_MIN` to `BACKOFF_MAX`. A token problem holds pushes.
    fn failed(&mut self, p: Problem, now: i64) {
        match p {
            Problem::RateLimited(n) => self.not_before = now + n,
            _ => {
                self.backoff = (self.backoff * 2).clamp(BACKOFF_MIN, BACKOFF_MAX);
                self.not_before = now + self.backoff;
            }
        }
        if matches!(p, Problem::Token(_)) {
            self.token_hold = true;
        }
        self.problem = Some(p);
    }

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
    /// The ask failed.
    Asked(Problem),
    /// A wrong-shaped answer.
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
        // A task Connect created carries the local record's id (spec B6).
        "key": trimmed(&item["key"]),
        "providerKind": item["kind"],
        "providerSource": item["source"],
    }))
}

/// The plugin's links, each with `sent` reset to its record's current text, due and status. A
/// link whose record is gone is left as it is.
fn reset_links(r: &Repository, plugin: &str) -> super::models::Result<Vec<super::models::Record>> {
    Ok(store::links(r, plugin)?
        .into_iter()
        .filter_map(|mut link| {
            let rec = r
                .record("commitment", &link.record_id, None, Some("personal"))
                .ok()?;
            link.sent = Sent {
                text: rec.data["text"].as_str().unwrap_or_default().into(),
                due: rec.data["due"].as_str().map(String::from),
                status: status_of(&rec.data).into(),
            };
            Some(store::link_row(&link))
        })
        .collect())
}

impl Core {
    fn provider_list(&self) -> MutexGuard<'_, ProviderList> {
        self.task_provider.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Called each background round: starts a sync round (the push, then a read of the
    /// provider's list with a 10 s deadline) when one is due, spawned, never awaited here.
    pub(crate) fn maybe_read_provider(self: &Arc<Self>, ticks: u64) {
        let Some((seq, plugin)) = self.provider_round(ticks, now()) else {
            return;
        };
        tauri::async_runtime::spawn(round::run_round(self.clone(), seq, plugin));
    }

    /// Takes in the registered provider and the settings, and says which round starts now, if
    /// any: on activation (a list provider registered and `taskList` is `provider`, not so the
    /// round before), every `READ_TICKS` while active and while changes wait to be sent; none
    /// while one is in flight or before the backoff ends. A provider that goes away or changes resets the list; an activation
    /// clears it until its read lands. The activations found are written after `ProviderList`
    /// is released.
    pub(in crate::workspace) fn provider_round(
        &self,
        ticks: u64,
        now: i64,
    ) -> Option<(u64, String)> {
        let (start, activations, changed) = self.provider_turn(ticks, now)?;
        if !activations.is_empty() {
            self.record_activations(&activations, now);
        }
        if changed {
            self.emit("workspace:changed");
        }
        start
    }

    /// The locked part of [`Self::provider_round`]: the read that starts, the provider turning
    /// off and on (in that order), and whether the window's view changed.
    #[allow(clippy::type_complexity)]
    fn provider_turn(
        &self,
        ticks: u64,
        now: i64,
    ) -> Option<(Option<(u64, String)>, Vec<Activation>, bool)> {
        let provider = self
            .plugin_caller
            .get()
            .and_then(|c| c.task_provider())
            .map(|(p, _)| p);
        let (settings, waiting) = self
            .repo()
            .and_then(|r| {
                let waiting = match &provider {
                    Some(p) => round::push_waiting(&r, p)?,
                    None => false,
                };
                Ok((r.settings()?, waiting))
            })
            .ok()?;
        let mut l = self.provider_list();
        let before = l.shown();
        let had_tasks = !l.tasks.is_empty();
        let was = l.plugin.clone().filter(|_| l.active);
        let lapsed = std::mem::take(&mut l.lapsed);
        if l.plugin != provider {
            let (seq, good, not_before) = (l.seq + 1, l.good_since_start, l.not_before);
            let creating = std::mem::take(&mut l.creating);
            *l = ProviderList {
                plugin: provider.clone(),
                seq,
                good_since_start: good,
                not_before,
                creating,
                ..Default::default()
            };
        }
        l.chosen = settings.meetings.task_list == "provider";
        l.personal = settings.active_workspace == "personal";
        l.zone = Some(settings.time_zone.parse().unwrap_or(chrono_tz::UTC));
        let active = l.plugin.is_some() && l.chosen;
        let on = active && (lapsed || was != l.plugin);
        let mut activations = Vec::new();
        if let Some(plugin) = was.filter(|_| !active || on) {
            activations.push(Activation { plugin, on: false });
        }
        if on {
            // The list from before is stale until the activation read lands (CR-015).
            l.tasks.clear();
            l.state = ReadState::Pending;
            l.read_at = None;
            // A read still in flight started before this: its answer is not the list.
            l.fresh_from = l.seq + 1;
            activations.push(Activation {
                plugin: l.plugin.clone().unwrap_or_default(),
                on: true,
            });
        }
        let push = waiting && !l.token_hold && !l.held(l.plugin.as_deref().unwrap_or_default());
        let due = active && (on || l.owed || push || ticks.is_multiple_of(READ_TICKS));
        l.active = active;
        let start = due && !l.in_flight && now >= l.not_before;
        l.owed = due && !start;
        if start {
            l.seq += 1;
            l.in_flight = true;
        }
        let start = start.then(|| (l.seq, l.plugin.clone().unwrap_or_default()));
        let changed = l.shown() != before || (had_tasks && l.tasks.is_empty());
        Some((start, activations, changed))
    }

    /// Writes the activations in one transaction. On: opens a period `{from: now}` and resets
    /// every link of the plugin to its record's current text, due and status, so edits made
    /// while off are not sent; a period still open (Connect quit while on) just goes on, with
    /// no reset. Off: closes the open period. Only the activation's own plugin's rows are read
    /// or written.
    fn record_activations(&self, activations: &[Activation], now: i64) {
        let written = self.repo().and_then(|mut r| {
            let mut all: Vec<Periods> = Vec::new();
            let mut puts = Vec::new();
            for a in activations {
                let i = match all.iter().position(|p| p.plugin == a.plugin) {
                    Some(i) => i,
                    None => {
                        all.push(store::periods(&r, &a.plugin)?.unwrap_or(Periods {
                            plugin: a.plugin.clone(),
                            periods: Vec::new(),
                        }));
                        all.len() - 1
                    }
                };
                let open = all[i].periods.last_mut().filter(|p| p.to.is_none());
                match (a.on, open) {
                    (true, None) => {
                        all[i].periods.push(Period {
                            from: now,
                            to: None,
                        });
                        puts.extend(reset_links(&r, &a.plugin)?);
                    }
                    (false, Some(p)) => p.to = Some(now),
                    _ => {}
                }
            }
            puts.extend(
                all.iter()
                    .filter(|p| !p.periods.is_empty())
                    .map(store::periods_row),
            );
            r.put_bookkeeping(&puts, &[])
        });
        if written.is_err() {
            log::warn!("tasks: the provider's sync periods could not be saved");
        }
    }

    /// A settings save clears a token hold. `taskList` saved as other than `provider` turns
    /// the provider off at the next round, even when it is switched back before that round.
    pub(crate) fn provider_settings_saved(&self, data: &Value) {
        let mut l = self.provider_list();
        l.token_hold = false;
        if data["meetings"]["taskList"]
            .as_str()
            .is_some_and(|l| l != "provider")
        {
            l.lapsed = true;
        }
    }

    /// Whether round `seq` may send `plugin`'s changes now: it is the latest round, the plugin
    /// is not held and no token problem holds pushes.
    pub(in crate::workspace) fn provider_may_push(&self, seq: u64, plugin: &str) -> bool {
        let l = self.provider_list();
        l.seq == seq && l.in_flight && !l.held(plugin) && !l.token_hold
    }

    /// Marks the create of `key` (`<plugin>:<recordId>`) as out; false when it already is.
    pub(in crate::workspace) fn provider_create_start(&self, key: &str) -> bool {
        self.provider_list().creating.insert(key.into())
    }

    /// The create of `key` resolved, or its round was dropped.
    pub(in crate::workspace) fn provider_create_end(&self, key: &str) {
        self.provider_list().creating.remove(key);
    }

    /// An entry the provider answered: overlaid on the list until a read is applied.
    pub(in crate::workspace) fn provider_pushed(&self, e: &Entry) {
        self.provider_list().answered.push(e.clone());
    }

    /// An entry the provider refused: its task's text is shown until a later good sync.
    pub(in crate::workspace) fn provider_refused(&self, seq: u64, e: &Entry) {
        log::warn!("tasks: the task provider refused a change");
        let mut l = self.provider_list();
        let listed = l.tasks.iter().find(|t| t["id"] == e.task_id.as_str());
        let text = listed
            .and_then(|t| t["text"].as_str())
            .or(e.fields.text.as_deref())
            .unwrap_or(&e.task_id)
            .to_string();
        l.refused = Some(text);
        l.refused_in = seq;
    }

    /// The push of round `seq` failed at `now`: the round ends with no read and waits.
    pub(in crate::workspace) fn provider_push_failed(&self, seq: u64, p: Problem, now: i64) {
        {
            let mut l = self.provider_list();
            if seq != l.seq || !l.in_flight {
                return;
            }
            l.in_flight = false;
            l.failed(p, now);
        }
        log::warn!("tasks: changes could not be sent to the task provider");
        self.emit("workspace:changed");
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
            if seq < l.fresh_from {
                // Started before the provider turned on again: the activation read is owed.
                l.owed = true;
                return;
            }
            let before = l.shown();
            let zone = l.zone.unwrap_or(chrono_tz::UTC);
            let read = match answer {
                Ok(v) => checked(&v, zone),
                Err(e) => Err(Failed::Asked(classify(&e))),
            };
            let tasks_changed = match read {
                Ok(tasks) => {
                    let changed = tasks != l.tasks;
                    l.tasks = tasks;
                    l.state = ReadState::Read;
                    l.read_at = Some(now);
                    l.good_since_start = true;
                    l.backoff = 0;
                    l.token_hold = false;
                    l.problem = None;
                    l.answered.clear();
                    if l.refused_in != seq {
                        l.refused = None;
                    }
                    changed
                }
                Err(why) => {
                    match why {
                        Failed::Oversize => l.not_before = now + OVERSIZE_WAIT,
                        Failed::Asked(p) => l.failed(p, now),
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

    /// Whether rows stamped with `plugin` are held: never read, sent or deleted while another
    /// provider or none is registered, or `taskList` is `connect`.
    #[cfg_attr(not(test), allow(dead_code))] // Task 6's derived pushes read it.
    pub(crate) fn provider_held(&self, plugin: &str) -> bool {
        self.provider_list().held(plugin)
    }

    /// The sync's flags, for tests.
    #[cfg(test)]
    pub(crate) fn provider_sync(&self) -> SyncFlags {
        let l = self.provider_list();
        SyncFlags {
            not_before: l.not_before,
            backoff: l.backoff,
            token_hold: l.token_hold,
            refused: l.refused.clone(),
            answered: l.answered.clone(),
            problem: l.problem.clone(),
        }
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

/// The sync's flags as [`Core::provider_sync`] copies them out.
#[cfg(test)]
#[derive(Debug)]
pub(crate) struct SyncFlags {
    pub not_before: i64,
    pub backoff: i64,
    pub token_hold: bool,
    pub refused: Option<String>,
    pub answered: Vec<Entry>,
    pub problem: Option<Problem>,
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
                "providerKind": "task", "providerSource": "todoist", "key": "k"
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
        // The round asks from its spawned task.
        for _ in 0..500 {
            if fake.asks.load(SeqCst) > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        core.maybe_read_provider(60);
        core.maybe_read_provider(120);
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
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

    // On-periods, link reset and identity hold

    use crate::workspace::models::Record;
    use crate::workspace::task_sync::store::{self, Entry, Fields, Link, Period, Periods, Sent};

    fn sent(text: &str) -> Sent {
        Sent {
            text: text.into(),
            due: None,
            status: "todo".into(),
        }
    }

    fn link(plugin: &str, record: &str, text: &str) -> Link {
        Link {
            plugin: plugin.into(),
            record_id: record.into(),
            request_id: "req".into(),
            provider_id: Some("p1".into()),
            state: "confirmed".into(),
            sent: sent(text),
        }
    }

    fn commitment(id: &str, text: &str, due: &str, status: &str) -> Record {
        Record {
            id: id.into(),
            kind: "commitment".into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: String::new(),
            updated_at: 0,
            data: json!({"text": text, "due": due, "status": status}),
        }
    }

    fn periods_of(core: &Core, plugin: &str) -> Option<Vec<Period>> {
        let r = core.repo().unwrap();
        store::periods(&r, plugin).unwrap().map(|p| p.periods)
    }

    #[tokio::test]
    async fn reactivation_clears_stale_list() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        read(&core, 0, T, Ok(items(2)));
        assert_eq!(
            core.provider_view()["tasks"].as_array().map(Vec::len),
            Some(2)
        );
        set_task_list(&core, "connect").await;
        set_task_list(&core, "provider").await;
        assert!(
            core.provider_round(1, T + 1).is_some(),
            "the activation read"
        );
        let view = core.provider_view();
        assert_eq!(view["tasks"], json!([]), "the old list is gone");
        assert_eq!(view["state"], "pending");
        assert_eq!(core.provider_tasks(), None);
        assert!(!core.provider_owns("t0"));
        assert_eq!(
            periods_of(&core, "todo"),
            Some(vec![
                Period {
                    from: T,
                    to: Some(T + 1)
                },
                Period {
                    from: T + 1,
                    to: None
                },
            ])
        );
    }

    #[tokio::test]
    async fn read_in_flight_across_reactivation_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        let (old, _) = core.provider_round(0, T).expect("a read starts");
        set_task_list(&core, "connect").await;
        set_task_list(&core, "provider").await;
        assert_eq!(
            core.provider_round(1, T + 1),
            None,
            "the old read is in flight"
        );
        core.provider_answer(old, Ok(items(2)), T + 2);
        assert_eq!(
            core.provider_view()["state"],
            "pending",
            "a read started before the activation is not its read"
        );
        assert!(
            core.provider_round(2, T + 3).is_some(),
            "the activation read starts once the old one ends"
        );
    }

    #[tokio::test]
    async fn turning_off_closes_the_period() {
        let dir = tempfile::tempdir().unwrap();
        let (core, fake) = setup(dir.path());
        read(&core, 0, T, Ok(items(1)));
        set_task_list(&core, "connect").await;
        assert_eq!(core.provider_round(5, T + 5), None);
        let closed = Period {
            from: T,
            to: Some(T + 5),
        };
        assert_eq!(periods_of(&core, "todo"), Some(vec![closed.clone()]));
        assert!(core.provider_held("todo"));
        set_task_list(&core, "provider").await;
        read(&core, 6, T + 6, Ok(items(1)));
        set_provider(&fake, None);
        assert_eq!(core.provider_round(7, T + 7), None);
        assert_eq!(
            periods_of(&core, "todo"),
            Some(vec![
                closed,
                Period {
                    from: T + 6,
                    to: Some(T + 7)
                }
            ]),
            "the provider going away closes it too"
        );
    }

    #[test]
    fn activation_resets_links_to_the_records() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        {
            let mut r = core.repo().unwrap();
            r.put_record(&commitment(
                "rec1",
                "Edited while off",
                "2027-01-02",
                "doing",
            ))
            .unwrap();
            r.put_bookkeeping(
                &[
                    store::link_row(&link("todo", "rec1", "Old")),
                    store::link_row(&link("todo", "gone", "Kept")),
                ],
                &[],
            )
            .unwrap();
        }
        read(&core, 0, T, Ok(items(1)));
        let r = core.repo().unwrap();
        let mut links = store::links(&r, "todo").unwrap();
        links.sort_by(|a, b| a.record_id.cmp(&b.record_id));
        assert_eq!(
            links[0].sent,
            sent("Kept"),
            "no record, nothing to reset to"
        );
        assert_eq!(
            links[1].sent,
            Sent {
                text: "Edited while off".into(),
                due: Some("2027-01-02".into()),
                status: "doing".into(),
            }
        );
        assert_eq!(links[1].state, "confirmed");
    }

    #[test]
    fn restart_continues_an_open_period() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        let open = Periods {
            plugin: "todo".into(),
            periods: vec![Period {
                from: T - 100,
                to: None,
            }],
        };
        {
            let mut r = core.repo().unwrap();
            r.put_record(&commitment("rec1", "Edited, not yet sent", "", "todo"))
                .unwrap();
            r.put_bookkeeping(
                &[
                    store::periods_row(&open),
                    store::link_row(&link("todo", "rec1", "Old")),
                ],
                &[],
            )
            .unwrap();
        }
        read(&core, 0, T, Ok(items(1)));
        assert_eq!(periods_of(&core, "todo"), Some(open.periods));
        let r = core.repo().unwrap();
        assert_eq!(
            store::links(&r, "todo").unwrap()[0].sent,
            sent("Old"),
            "an edit made before the restart is still sent"
        );
    }

    #[test]
    fn other_identity_rows_held() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        let entry = Entry {
            id: "e1".into(),
            plugin: "other".into(),
            op: "update".into(),
            task_id: "x1".into(),
            fields: Fields {
                text: Some("Theirs".into()),
                due: None,
            },
            state: "pending".into(),
            at: T - 10,
        };
        let theirs = link("other", "rec1", "Old");
        {
            let mut r = core.repo().unwrap();
            r.put_record(&commitment("rec1", "New", "", "todo"))
                .unwrap();
            r.put_bookkeeping(&[store::entry_row(&entry), store::link_row(&theirs)], &[])
                .unwrap();
        }
        read(&core, 0, T, Ok(items(1)));
        read(&core, 60, T + 60, Ok(items(1)));
        assert!(!core.provider_held("todo"));
        assert!(core.provider_held("other"));
        let r = core.repo().unwrap();
        assert_eq!(
            store::entries(&r, "other").unwrap(),
            [entry],
            "stored, unsent"
        );
        assert_eq!(store::links(&r, "other").unwrap(), [theirs], "not reset");
        assert_eq!(store::periods(&r, "other").unwrap(), None);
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
