//! The task provider's open tasks, held in memory (todoist-tasks-provider-read): read from the
//! active provider plugin's `tasks:list`, checked, mapped to the task body every reader uses,
//! and never written to the repository or kept across a failed read or a restart.
//!
//! The background round calls [`Core::maybe_read_provider`]: [`Core::provider_round`] decides
//! whether a read starts, the ask is spawned, and [`Core::provider_answer`] applies its answer
//! only when it belongs to the latest read started.
use super::mail_html::escape;
use super::models::now;
use super::models::Record;
use super::plugin_data::AskError;
use super::repository::Repository;
use super::task_sync::derive;
use super::task_sync::problems::{classify, Problem};
use super::task_sync::round;
use super::task_sync::store::{self, Column, Entry, Link, Period, Periods, Sent};
use super::tasks::status_of;
use super::Core;
use chrono::Datelike;
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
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
/// The most characters of the provider's token sentence shown, escaped.
const SENTENCE_MAX: usize = 200;
/// A change failing at the plugin this many times is skipped.
const TRIES_MAX: u32 = 5;
/// After start, how long (seconds) a chosen provider not yet registered may take to load before
/// a sync period left open at quit is closed.
const BOOT_GRACE: i64 = 60;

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
    /// Days a done task stays in Done (the archive's `doneDays`): `list` also brings the tasks
    /// completed in them.
    done_days: i64,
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
    /// The ops the registered provider offers.
    ops: Vec<String>,
    /// The registered provider's id and its name, as its manifest gives it.
    name: Option<(String, String)>,
    /// The sync periods left open at quit were settled (continued or closed).
    booted: bool,
    /// The first round since start.
    boot_at: Option<i64>,
    /// How many times each change failed at the plugin (`Problem::Failed`).
    tries: HashMap<String, u32>,
    /// The text of the task whose change was skipped after `TRIES_MAX` failures, until a later
    /// good sync.
    skipped: Option<String>,
    /// The round that skipped it.
    skipped_in: u64,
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
    /// Settles, once after start, the sync periods left open at quit: a provider active now
    /// continues its own and closes the others; with Connect's own list chosen, or once a chosen
    /// provider has not registered within `BOOT_GRACE`, all are closed. They close at the first
    /// round, so nothing made since start falls in them (spec AC9).
    fn boot(&mut self, active: bool, now: i64) -> Option<(i64, Option<String>)> {
        if self.booted {
            return None;
        }
        let at = *self.boot_at.get_or_insert(now);
        let keep = if active {
            self.plugin.clone()
        } else if !self.chosen || now - at >= BOOT_GRACE {
            None
        } else {
            return None;
        };
        self.booted = true;
        Some((at, keep))
    }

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

    /// Settings › Tasks' reason: a failure's kind before the read's state; a failed push after
    /// a good read is `slowed`.
    fn state_name(&self) -> &'static str {
        match (&self.problem, self.state) {
            (Some(Problem::Token(_)), _) => "token",
            (Some(Problem::Offline), _) => "offline",
            (Some(Problem::RateLimited(_)), _) => "slowed",
            (_, ReadState::Pending) => "pending",
            (Some(_), ReadState::Read) => "slowed",
            (None, ReadState::Read) => "read",
            (_, ReadState::Unreadable) => "unreadable",
        }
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

/// The text of the task `e` changes: as the list shows it, else the change's own.
fn task_text(tasks: &[Value], e: &Entry) -> String {
    tasks
        .iter()
        .find(|t| t["id"] == e.task_id.as_str())
        .and_then(|t| t["text"].as_str())
        .or(e.fields.text.as_deref())
        .unwrap_or(&e.task_id)
        .to_string()
}

/// What one round decided under `ProviderList`, written after it is released.
struct Turn {
    start: Option<(u64, String)>,
    activations: Vec<Activation>,
    /// The sync periods left open at quit to close, at this time, except this plugin's.
    close_open: Option<(i64, Option<String>)>,
    changed: bool,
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

/// A completion time (RFC 3339) as seconds, or `None` when it can't be read.
fn done_at(v: &Value) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.timestamp())
}

fn trimmed(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// One provider item as the task body every reader uses; `None` for one with no id or text. A
/// done item (completed recently, `completedAt`) is in Done, `doneAt` its completion in seconds,
/// so the archive takes it as it takes Connect's own.
pub(crate) fn map_item(item: &Value, zone: Tz) -> Option<Value> {
    let done = item["done"] == true;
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
        "status": if done { "done" } else { "todo" },
        "doneAt": done.then(|| done_at(&item["completedAt"])).flatten(),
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

/// The sync rows the shown list is composed from, read before `ProviderList` is taken.
#[derive(Default)]
struct Rows {
    /// The plugin's queued entries, oldest first.
    entries: Vec<Entry>,
    columns: Vec<Column>,
    links: Vec<Link>,
    /// The personal tasks.
    records: Vec<Record>,
    /// The records waiting to be created.
    creates: HashSet<String>,
    /// Every queued entry (held ones too) and every derived create, resend and linked edit.
    pending: usize,
}

fn sync_rows(r: &Repository, plugin: &str) -> super::models::Result<Rows> {
    let links = store::links(r, plugin)?;
    let records = derive::personal_records(r)?;
    let periods = derive::periods_of(r, plugin)?;
    let creates: HashSet<String> = derive::creates(&records, &links, &periods)
        .into_iter()
        .map(|x| x.id)
        .collect();
    let pending = store::all_entries(r)?.len()
        + creates.len()
        + derive::resends(&records, &links).len()
        + derive::linked_edits(&records, &links).len();
    Ok(Rows {
        entries: store::entries(r, plugin)?,
        columns: store::columns(r, plugin)?,
        links,
        records,
        creates,
        pending,
    })
}

/// Lays an entry's fields over a provider task (an empty due clears it); false when it hides
/// the task (complete or remove).
fn overlay(task: &mut Value, e: &Entry) -> bool {
    match e.op.as_str() {
        "remove" => return false,
        // Completed in Connect: in Done at once, as the next read will show it.
        "complete" => {
            if task["status"] != "done" {
                task["status"] = json!("done");
                task["doneAt"] = json!(e.at);
            }
            return true;
        }
        _ => {}
    }
    if let Some(text) = &e.fields.text {
        task["text"] = json!(text);
    }
    if let Some(due) = &e.fields.due {
        task["due"] = if due.is_empty() {
            Value::Null
        } else {
            json!(due)
        };
    }
    true
}

/// Whether a personal record shows beside the provider's tasks: To review, waiting to be
/// created, or sent and not yet in the list. A linked copy is left out.
fn local_shown(rec: &Record, rows: &Rows, keys: &HashSet<&str>) -> bool {
    match rows.links.iter().find(|l| l.record_id == rec.id) {
        None => status_of(&rec.data) == "review" || rows.creates.contains(&rec.id),
        Some(l) if l.state == "sent" => !keys.contains(rec.id.as_str()),
        // A refused create stays Connect's own until a read shows its key.
        Some(l) => l.provider_id.is_none() && !keys.contains(rec.id.as_str()),
    }
}

/// Where a task Connect made came from: its record keeps these, the provider has none of them.
const ORIGIN: [&str; 9] = [
    "meetingId",
    "line",
    "quote",
    "quoteAt",
    "speaker",
    "source",
    "evidence",
    "sourceId",
    "sourceRevision",
];

/// The shown list: the provider's tasks with the answered and queued entries laid over them,
/// their columns applied and, for a task Connect made, where its record says it came from;
/// then the personal records the list does not carry.
fn compose(tasks: &[Value], answered: &[Entry], rows: &Rows) -> Vec<Value> {
    let columns: HashMap<&str, &str> = rows
        .columns
        .iter()
        .map(|c| (c.provider_id.as_str(), c.status.as_str()))
        .collect();
    let records: HashMap<&str, &Record> = rows.records.iter().map(|r| (r.id.as_str(), r)).collect();
    let mut shown: Vec<Value> = tasks
        .iter()
        .filter_map(|t| {
            let id = t["id"].as_str()?;
            let mut t = t.clone();
            for e in answered.iter().chain(&rows.entries) {
                if e.task_id == id && !overlay(&mut t, e) {
                    return None;
                }
            }
            if let Some(status) = columns.get(id).filter(|_| t["status"] != "done") {
                t["status"] = json!(status);
            }
            // The meeting or message it came from stays with it (the key is the record's id).
            if let Some(rec) = t["key"].as_str().and_then(|k| records.get(k)) {
                for field in ORIGIN {
                    let kept = &rec.data[field];
                    if !kept.is_null() && t.get(field).is_none_or(Value::is_null) {
                        t[field] = kept.clone();
                    }
                }
                // So does its owner, chosen in Connect, while the provider names none (read
                // as "You" with no name): someone else's task never turns into mine.
                let unnamed = t["owner"] == "You" && t["ownerName"].is_null();
                if unnamed && rec.data.get("owner").is_some() {
                    t["owner"] = rec.data["owner"].clone();
                    t["ownerName"] = rec.data["ownerName"].clone();
                }
            }
            t["provider"] = json!(true);
            Some(t)
        })
        .collect();
    let keys: HashSet<&str> = tasks.iter().filter_map(|t| t["key"].as_str()).collect();
    shown.extend(
        rows.records
            .iter()
            .filter(|rec| local_shown(rec, rows, &keys))
            .map(|rec| {
                let mut t = rec.data.clone();
                t["id"] = json!(rec.id);
                t["provider"] = json!(false);
                t
            }),
    );
    shown
}

/// The provider's token sentence, escaped, at most `SENTENCE_MAX` characters and never cut
/// inside an escape.
fn sentence(s: &str) -> String {
    let mut out = String::new();
    let mut n = 0;
    for c in s.chars() {
        let piece = escape(c.encode_utf8(&mut [0; 4]));
        let len = piece.chars().count();
        if n + len > SENTENCE_MAX {
            break;
        }
        n += len;
        out.push_str(&piece);
    }
    out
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
        let turn = self.provider_turn(ticks, now)?;
        if let Some((at, keep)) = &turn.close_open {
            self.close_open_periods(*at, keep.as_deref());
        }
        if !turn.activations.is_empty() {
            self.record_activations(&turn.activations, now);
        }
        if turn.changed {
            self.emit("workspace:changed");
        }
        turn.start
    }

    /// The registered provider's name, looked up only when the provider is new.
    fn provider_name(&self, provider: Option<&str>) -> Option<(String, String)> {
        let p = provider?;
        let known = self.provider_list().name.clone();
        if let Some(known) = known.filter(|(id, _)| id == p) {
            return Some(known);
        }
        let name = self.plugin_caller.get().and_then(|c| c.plugin_name(p));
        Some((p.to_string(), name.unwrap_or_else(|| p.to_string())))
    }

    /// The locked part of [`Self::provider_round`]: the read that starts, the provider turning
    /// off and on (in that order), the periods left open at quit to close, and whether the
    /// window's view changed.
    fn provider_turn(&self, ticks: u64, now: i64) -> Option<Turn> {
        let (provider, ops) = self
            .plugin_caller
            .get()
            .and_then(|c| c.task_provider())
            .unzip();
        let ops = ops.unwrap_or_default();
        let name = self.provider_name(provider.as_deref());
        let (settings, waiting) = self
            .repo()
            .and_then(|r| {
                let waiting = match &provider {
                    Some(p) => round::push_waiting(&r, p, &ops)?,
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
            let (booted, boot_at) = (l.booted, l.boot_at);
            let creating = std::mem::take(&mut l.creating);
            *l = ProviderList {
                plugin: provider.clone(),
                seq,
                good_since_start: good,
                not_before,
                creating,
                booted,
                boot_at,
                ..Default::default()
            };
        }
        l.ops = ops;
        l.name = name;
        l.chosen = settings.meetings.task_list == "provider";
        l.personal = settings.active_workspace == "personal";
        l.zone = Some(settings.time_zone.parse().unwrap_or(chrono_tz::UTC));
        l.done_days = settings.meetings.done_days;
        let active = l.plugin.is_some() && l.chosen;
        let close_open = l.boot(active, now);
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
        Some(Turn {
            start,
            activations,
            close_open,
            changed,
        })
    }

    /// Closes at `at` every sync period left open, except `keep`'s.
    fn close_open_periods(&self, at: i64, keep: Option<&str>) {
        let written = self.repo().and_then(|mut r| {
            let puts: Vec<Record> = store::all_periods(&r)?
                .into_iter()
                .filter(|p| Some(p.plugin.as_str()) != keep)
                .filter_map(|mut p| {
                    let open = p.periods.last_mut().filter(|x| x.to.is_none())?;
                    open.to = Some(at.max(open.from));
                    Some(store::periods_row(&p))
                })
                .collect();
            if puts.is_empty() {
                return Ok(());
            }
            r.put_bookkeeping(&puts, &[])
        });
        if written.is_err() {
            log::warn!("tasks: the provider's sync periods could not be saved");
        }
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
        l.refused = Some(task_text(&l.tasks, e));
        l.refused_in = seq;
    }

    /// Whether the provider's list is in use and a new task saved now would never reach it
    /// (the provider does not offer `create`).
    pub(in crate::workspace) fn provider_refuses_create(&self) -> bool {
        let l = self.provider_list();
        l.in_use() && !l.ops.iter().any(|o| o == "create")
    }

    /// Whether the registered provider offers `op`.
    pub(in crate::workspace) fn provider_offers(&self, op: &str) -> bool {
        self.provider_list().ops.iter().any(|o| o == op)
    }

    /// Change `key` (`e`) failed at the plugin once more: true once it has `TRIES_MAX` times,
    /// when it is skipped and its task's text shown until a later good sync.
    pub(in crate::workspace) fn provider_gave_up(&self, seq: u64, key: &str, e: &Entry) -> bool {
        let mut l = self.provider_list();
        let tries = l.tries.entry(key.into()).or_default();
        *tries += 1;
        if *tries < TRIES_MAX {
            return false;
        }
        l.tries.remove(key);
        l.skipped = Some(task_text(&l.tasks, e));
        l.skipped_in = seq;
        drop(l);
        log::warn!("tasks: a change kept failing at the task provider and was skipped");
        true
    }

    /// Change `key` was sent: its failures are forgotten.
    pub(in crate::workspace) fn provider_tried(&self, key: &str) {
        self.provider_list().tries.remove(key);
    }

    /// Applies the answer of read `seq` after a push that went well.
    pub(in crate::workspace) fn provider_answer(
        &self,
        seq: u64,
        answer: Result<Value, AskError>,
        now: i64,
    ) {
        self.provider_round_end(seq, None, answer, now);
    }

    /// Ends round `seq` when it is the latest started: its read's answer, a good one becoming
    /// the list and any failure clearing it, and its push's failure, if any (`pushed`), whose
    /// wait stands after a good read. A failed read's own failure comes first. Tells the window
    /// only when the list or its state changed.
    pub(in crate::workspace) fn provider_round_end(
        &self,
        seq: u64,
        pushed: Option<Problem>,
        answer: Result<Value, AskError>,
        now: i64,
    ) {
        if pushed.is_some() {
            log::warn!("tasks: changes could not be sent to the task provider");
        }
        let mut prune = None;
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
            let before = (l.shown(), l.state_name());
            let zone = l.zone.unwrap_or(chrono_tz::UTC);
            let read = match answer {
                Ok(v) => checked(&v, zone),
                Err(e) => Err(Failed::Asked(classify(&e))),
            };
            let tasks_changed = match read {
                Ok(tasks) => {
                    let changed = tasks != l.tasks;
                    if let Some(p) = l.plugin.clone().filter(|p| !l.held(p)) {
                        let ids: HashSet<String> = tasks
                            .iter()
                            .filter_map(|t| t["id"].as_str().map(String::from))
                            .collect();
                        prune = Some((p, ids));
                    }
                    l.tasks = tasks;
                    l.state = ReadState::Read;
                    l.read_at = Some(now);
                    l.good_since_start = true;
                    l.answered.clear();
                    if l.refused_in != seq {
                        l.refused = None;
                    }
                    if l.skipped_in != seq {
                        l.skipped = None;
                    }
                    match pushed.clone() {
                        Some(p) => l.failed(p, now),
                        None => {
                            l.backoff = 0;
                            l.token_hold = false;
                            l.problem = None;
                        }
                    }
                    changed
                }
                Err(why) => {
                    match (why, pushed.clone()) {
                        (Failed::Oversize, _) => l.not_before = now + OVERSIZE_WAIT,
                        (Failed::Asked(p), _) => l.failed(p, now),
                        (Failed::Other, Some(p)) => l.failed(p, now),
                        (Failed::Other, None) => {}
                    }
                    if matches!(pushed, Some(Problem::Token(_))) {
                        l.token_hold = true;
                    }
                    log::warn!("tasks: the provider's list could not be read");
                    let changed = !l.tasks.is_empty();
                    l.tasks.clear();
                    l.state = ReadState::Unreadable;
                    changed
                }
            };
            tasks_changed || (l.shown(), l.state_name()) != before
        };
        if let Some((plugin, ids)) = prune {
            self.prune_columns(&plugin, &ids);
        }
        if changed {
            self.emit("workspace:changed");
        }
    }

    /// Deletes the plugin's column rows for ids missing from a good read.
    fn prune_columns(&self, plugin: &str, ids: &HashSet<String>) {
        let pruned = self.repo().and_then(|mut r| {
            let gone: Vec<String> = store::columns(&r, plugin)?
                .into_iter()
                .filter(|c| !ids.contains(&c.provider_id))
                .map(|c| format!("c:{plugin}:{}", c.provider_id))
                .collect();
            if gone.is_empty() {
                return Ok(());
            }
            let deletes: Vec<(&str, &str)> =
                gone.iter().map(|id| (store::KIND, id.as_str())).collect();
            r.put_bookkeeping(&[], &deletes)
        });
        if pruned.is_err() {
            log::warn!("tasks: the provider's column choices could not be pruned");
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

    /// What a round asks `list`: the days of completed tasks Done shows.
    pub(crate) fn provider_list_args(&self) -> Value {
        json!({"doneDays": self.provider_list().done_days})
    }

    /// Whether the provider's task `id` is done (completed in the provider, or by Connect and
    /// waiting to be sent): it stays in Done until reopened there.
    pub(crate) fn provider_task_done(&self, id: &str) -> bool {
        self.provider_view()["tasks"].as_array().is_some_and(|ts| {
            ts.iter()
                .any(|t| t["id"] == id && t["provider"] == true && t["status"] == "done")
        })
    }

    /// The provider's tasks as its last read gave them, while chosen and read: what the read's
    /// confirmation matches keys against.
    pub(crate) fn provider_tasks_read(&self) -> Option<Vec<Value>> {
        let l = self.provider_list();
        l.read().then(|| l.tasks.clone())
    }

    /// The personal list as Today and Tasks show it while the provider's list is chosen and read
    /// (whichever workspace is active): its tasks with the queued and answered changes laid over
    /// them, then the personal records it does not carry. None while Connect's own records are
    /// the list. The due-today reminder, the menu-bar Tasks count and the automations read it;
    /// `r` is the caller's repository, taken before `ProviderList` as everywhere.
    pub(crate) fn provider_tasks_shown(&self, r: &Repository) -> Option<Vec<Value>> {
        let plugin = {
            let l = self.provider_list();
            l.plugin.clone().filter(|_| l.read())?
        };
        let rows = sync_rows(r, &plugin).unwrap_or_else(|_| {
            log::warn!("tasks: the sync's queued changes could not be read");
            Rows::default()
        });
        let l = self.provider_list();
        if !l.read() {
            return None;
        }
        // The provider changed meanwhile: its rows are read next time.
        let rows = if l.plugin.as_deref() == Some(plugin.as_str()) {
            rows
        } else {
            Rows::default()
        };
        Some(compose(&l.tasks, &l.answered, &rows))
    }

    /// [`Self::provider_tasks_shown`] as `commitment` records of the personal workspace, for
    /// readers written against records (the automations).
    pub(crate) fn provider_task_records(&self, r: &Repository) -> Option<Vec<Record>> {
        let tasks = self.provider_tasks_shown(r)?;
        Some(
            tasks
                .into_iter()
                .filter_map(|t| {
                    Some(Record {
                        id: t["id"].as_str()?.to_string(),
                        kind: super::tasks::KIND.into(),
                        connection_id: None,
                        workspace_id: Some("personal".into()),
                        source: "local".into(),
                        revision: String::new(),
                        updated_at: t["updatedAt"].as_i64().unwrap_or_default(),
                        data: t,
                    })
                })
                .collect(),
        )
    }

    /// The snapshot's `taskProvider`: null unless a provider is registered and `personal` is
    /// the active workspace. A list with no answer yet shows as `pending`. The shown list, the
    /// sync's state and its pending count are composed from the sync rows, read before
    /// `ProviderList` is taken. No token is in it.
    pub(crate) fn provider_view(&self) -> Value {
        let plugin = {
            let l = self.provider_list();
            l.plugin.clone().filter(|_| l.personal)
        };
        let Some(read_for) = plugin else {
            return Value::Null;
        };
        let rows = self
            .repo()
            .and_then(|r| sync_rows(&r, &read_for))
            .unwrap_or_else(|_| {
                log::warn!("tasks: the sync's queued changes could not be read");
                Rows::default()
            });
        let l = self.provider_list();
        let Some(plugin) = l.plugin.as_deref().filter(|_| l.personal) else {
            return Value::Null;
        };
        // The provider changed meanwhile: its rows are read at the next view.
        let rows = if plugin == read_for {
            rows
        } else {
            Rows::default()
        };
        let tasks = if l.read() {
            compose(&l.tasks, &l.answered, &rows)
        } else {
            Vec::new()
        };
        let pending_ids: Vec<&str> = rows
            .entries
            .iter()
            .filter(|e| e.state == "pending")
            .map(|e| e.id.as_str())
            .collect();
        let name = l
            .name
            .as_ref()
            .filter(|(id, _)| id == plugin)
            .map_or(plugin, |(_, n)| n.as_str());
        let mut view = json!({
            "plugin": plugin,
            "name": name,
            "state": l.state_name(),
            "inUse": l.in_use(),
            "tasks": tasks,
            "pending": rows.pending,
            "pendingIds": pending_ids,
        });
        if let Some(at) = l.read_at {
            view["readAt"] = json!(at);
        }
        if let Some(Problem::Token(s)) = &l.problem {
            view["syncMessage"] = json!(sentence(s));
        }
        if l.problem.is_some() {
            view["retryAt"] = json!(l.not_before);
        }
        if let Some(text) = &l.refused {
            view["refused"] = json!({ "text": text });
        }
        if let Some(text) = &l.skipped {
            view["skipped"] = json!({ "text": text });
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
    #[cfg(test)]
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
        ops: Vec<String>,
        asks: AtomicUsize,
    }

    impl Fake {
        /// A provider that offers `list` only.
        pub(in crate::workspace) fn new(provider: &str) -> Arc<Fake> {
            Self::offering(provider, &["list"])
        }

        pub(in crate::workspace) fn offering(provider: &str, ops: &[&str]) -> Arc<Fake> {
            Arc::new(Fake {
                provider: Mutex::new(Some(provider.into())),
                ops: ops.iter().map(|o| o.to_string()).collect(),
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
            p.map(|p| (p, self.ops.clone()))
        }

        fn plugin_name(&self, plugin: &str) -> Option<String> {
            (plugin == "todo").then(|| "Todo".into())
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
            ops: vec!["list".into()],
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
                "ownerName": null, "status": "todo", "doneAt": null, "meetingId": "m1",
                "url": "https://x", "labels": ["a", "b"], "updatedAt": "2026-12-17T10:00:00Z",
                "providerKind": "task", "providerSource": "todoist", "key": "k"
            })
        );
    }

    #[test]
    fn done_items_are_in_done_with_their_completion() {
        let done = map_item(
            &json!({"id": "1", "text": "t", "done": true, "completedAt": "2026-12-18T07:55:00.277700Z"}),
            MOSCOW,
        )
        .unwrap();
        assert_eq!(done["status"], "done");
        assert_eq!(done["doneAt"], 1_797_580_500);
        let unread = map_item(&json!({"id": "1", "text": "t", "done": true}), MOSCOW).unwrap();
        assert_eq!(
            (unread["status"].as_str(), unread["doneAt"].is_null()),
            (Some("done"), true)
        );
        let open = map_item(&json!({"id": "1", "text": "t", "done": false}), MOSCOW).unwrap();
        assert_eq!(
            (open["status"].as_str(), open["doneAt"].is_null()),
            (Some("todo"), true)
        );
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
        for (failure, state) in [
            (Err(AskError::Error("boom".into())), "unreadable"),
            (Err(AskError::Timeout), "offline"),
            (
                Ok(json!([{"id": "1", "text": "x".repeat(2_001)}])),
                "unreadable",
            ),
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
            assert_eq!(view["state"], state);
            assert_eq!(view["inUse"], false);
            assert_eq!(view["tasks"], json!([]));
            assert_eq!(view["readAt"], T + ticks as i64 - 60, "the last good sync");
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
        assert_eq!(core.provider_view()["state"], "offline", "no answer");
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
        assert_eq!(core.provider_view()["state"], "offline", "no answer");
        let (seq, _) = core.provider_round(60, T + 60).unwrap();
        core.provider_answer(seq, Err(AskError::Error("boom".into())), T + 60);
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
        assert_eq!(view["name"], "Todo", "the plugin's own name");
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

    fn open_period(core: &Core, from: i64) {
        let open = Periods {
            plugin: "todo".into(),
            periods: vec![Period { from, to: None }],
        };
        put(core, &[store::periods_row(&open)]);
    }

    #[tokio::test]
    async fn restart_with_connects_list_closes_the_open_period() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        set_task_list(&core, "connect").await;
        // Connect quit while the provider was on, and starts with its own list chosen.
        open_period(&core, T - 100);
        assert_eq!(core.provider_round(0, T), None);
        let closed = Period {
            from: T - 100,
            to: Some(T),
        };
        assert_eq!(periods_of(&core, "todo"), Some(vec![closed.clone()]));
        set_task_list(&core, "provider").await;
        assert!(core.provider_round(1, T + 10).is_some());
        assert_eq!(
            periods_of(&core, "todo"),
            Some(vec![
                closed,
                Period {
                    from: T + 10,
                    to: None
                }
            ]),
            "records made meanwhile are not in a period"
        );
    }

    #[test]
    fn restart_without_the_provider_closes_the_open_period() {
        let dir = tempfile::tempdir().unwrap();
        let (core, fake) = setup(dir.path());
        set_provider(&fake, None);
        open_period(&core, T - 100);
        assert_eq!(core.provider_round(0, T), None);
        assert_eq!(core.provider_round(59, T + 59), None);
        assert_eq!(
            periods_of(&core, "todo"),
            Some(vec![Period {
                from: T - 100,
                to: None
            }]),
            "the plugin may still be loading"
        );
        assert_eq!(core.provider_round(60, T + 60), None);
        let closed = Period {
            from: T - 100,
            to: Some(T),
        };
        assert_eq!(
            periods_of(&core, "todo"),
            Some(vec![closed.clone()]),
            "closed when Connect started"
        );
        set_provider(&fake, Some("todo"));
        assert!(core.provider_round(61, T + 61).is_some());
        assert_eq!(
            periods_of(&core, "todo"),
            Some(vec![
                closed,
                Period {
                    from: T + 61,
                    to: None
                }
            ])
        );
    }

    #[test]
    fn provider_loading_late_continues_the_open_period() {
        let dir = tempfile::tempdir().unwrap();
        let (core, fake) = setup(dir.path());
        set_provider(&fake, None);
        open_period(&core, T - 100);
        assert_eq!(core.provider_round(0, T), None);
        set_provider(&fake, Some("todo"));
        assert!(core.provider_round(5, T + 5).is_some());
        assert_eq!(
            periods_of(&core, "todo"),
            Some(vec![Period {
                from: T - 100,
                to: None
            }])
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

    // The shown list (spec B4, B5, B9, B11)

    fn queued(id: &str, op: &str, task: &str, text: Option<&str>) -> Entry {
        Entry {
            id: id.into(),
            plugin: "todo".into(),
            op: op.into(),
            task_id: task.into(),
            fields: Fields {
                text: text.map(String::from),
                due: None,
            },
            state: "pending".into(),
            at: T,
        }
    }

    fn put(core: &Core, rows: &[Record]) {
        core.repo().unwrap().put_bookkeeping(rows, &[]).unwrap();
    }

    fn shown(view: &Value, id: &str) -> Option<Value> {
        view["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == id)
            .cloned()
    }

    fn two(p1_due: &str) -> Result<Value, AskError> {
        Ok(json!([
            {"id": "p1", "text": "Theirs", "due": p1_due},
            {"id": "p2", "text": "Other"},
        ]))
    }

    #[test]
    fn overlay_and_columns_compose_the_shown_list() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        read(&core, 0, T, two("2027-01-10"));
        put(
            &core,
            &[
                store::entry_row(&queued("e1", "update", "p1", Some("Mine"))),
                store::column_row(&store::Column {
                    provider_id: "p2".into(),
                    plugin: "todo".into(),
                    status: "doing".into(),
                }),
                store::column_row(&store::Column {
                    provider_id: "gone".into(),
                    plugin: "todo".into(),
                    status: "waiting".into(),
                }),
                store::link_row(&link("todo", "rec9", "Linked")),
            ],
        );
        let (mine, review) = {
            let mut r = core.repo().unwrap();
            let mut linked = commitment("rec9", "Linked", "", "todo");
            linked.data["due"] = Value::Null;
            r.put_record(&linked).unwrap();
            let mut save = |data: Value| {
                let mut data = data;
                data["createdAt"] = (T + 1).into();
                crate::workspace::tasks::task_save(&mut r, "personal", &data, T + 1)
                    .unwrap()
                    .id
            };
            (
                save(json!({"text": "Local todo", "status": "todo"})),
                save(json!({"text": "Suggested", "status": "review"})),
            )
        };
        // The provider changed p1's due; Connect changed its text (AC4).
        read(&core, 60, T + 60, two("2027-01-20"));
        let view = core.provider_view();
        let p1 = shown(&view, "p1").expect("p1 shown");
        assert_eq!(p1["text"], "Mine");
        assert_eq!(p1["due"], "2027-01-20");
        assert_eq!(p1["provider"], true);
        assert_eq!(shown(&view, "p2").unwrap()["status"], "doing");
        let local = shown(&view, &mine).expect("a personal todo waiting to be created");
        assert_eq!(local["provider"], false);
        assert_eq!(local["text"], "Local todo");
        assert_eq!(shown(&view, &review).unwrap()["provider"], false);
        assert_eq!(shown(&view, "rec9"), None, "a linked copy is left out");
        let cols = store::columns(&core.repo().unwrap(), "todo").unwrap();
        assert_eq!(
            cols.len(),
            1,
            "the row of an id missing from a good read is pruned"
        );

        // The column stays after a restart (AC2).
        drop(core);
        let (core, _) = setup(dir.path());
        read(&core, 0, T + 120, two("2027-01-20"));
        let view = core.provider_view();
        assert_eq!(shown(&view, "p2").unwrap()["status"], "doing");

        put(
            &core,
            &[store::entry_row(&queued("e2", "complete", "p2", None))],
        );
        let view = core.provider_view();
        let done = shown(&view, "p2").expect("a pending complete keeps it shown");
        assert_eq!(
            done["status"], "done",
            "in Done at once, its column set aside"
        );
        assert!(done["doneAt"].as_i64().is_some_and(|at| at > 0));
        assert_eq!(view["pendingIds"], json!(["e1", "e2"]));
        assert_eq!(view["pending"], 3, "two entries and one create");
    }

    #[test]
    fn token_state_shows_sentence_without_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        read(&core, 0, T, two("2027-01-10"));
        put(
            &core,
            &[store::entry_row(&queued(
                "e1",
                "update",
                "p1",
                Some("Mine"),
            ))],
        );
        let (seq, _) = core.provider_round(60, T + 60).unwrap();
        core.provider_refused(seq, &queued("e0", "update", "p2", Some("x")));
        let sentence = format!("Todoist <b>rejected</b> the token. {}", "x".repeat(300));
        core.provider_round_end(
            seq,
            Some(Problem::Token(sentence)),
            two("2027-01-10"),
            T + 60,
        );
        let view = core.provider_view();
        let mut keys: Vec<&str> = view
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "inUse",
                "name",
                "pending",
                "pendingIds",
                "plugin",
                "readAt",
                "refused",
                "retryAt",
                "state",
                "syncMessage",
                "tasks",
            ]
        );
        assert_eq!(view["state"], "token");
        let message = view["syncMessage"].as_str().unwrap();
        assert!(message.starts_with("Todoist &lt;b&gt;rejected&lt;/b&gt; the token."));
        assert_eq!(message.chars().count(), 200);
        assert_eq!(view["retryAt"], T + 60 + 30);
        assert_eq!(view["readAt"], T + 60, "the last good sync");
        assert_eq!(view["refused"], json!({"text": "Other"}));
        assert_eq!(view["pendingIds"], json!(["e1"]));
        assert!(
            view["tasks"]
                .as_array()
                .unwrap()
                .iter()
                .all(|t| t.get("token").is_none()),
            "no token in the tasks"
        );

        let (seq, _) = core.provider_round(120, T + 120).unwrap();
        core.provider_round_end(seq, Some(Problem::Offline), two("2027-01-10"), T + 120);
        let view = core.provider_view();
        assert_eq!(view["state"], "offline");
        assert_eq!(view.get("syncMessage"), None);
        let (seq, _) = core.provider_round(240, T + 240).unwrap();
        core.provider_round_end(
            seq,
            Some(Problem::RateLimited(90)),
            two("2027-01-10"),
            T + 240,
        );
        let view = core.provider_view();
        assert_eq!(view["state"], "slowed");
        assert_eq!(view["retryAt"], T + 240 + 90);
    }

    #[test]
    fn refused_shown_until_good_sync() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _) = setup(dir.path());
        read(&core, 0, T, two("2027-01-10"));
        let (seq, _) = core.provider_round(60, T + 60).unwrap();
        core.provider_refused(seq, &queued("e1", "update", "p1", Some("Mine")));
        core.provider_answer(seq, two("2027-01-10"), T + 60);
        assert_eq!(
            core.provider_view()["refused"],
            json!({"text": "Theirs"}),
            "the refusing round's own read keeps it"
        );
        read(&core, 120, T + 120, two("2027-01-10"));
        assert_eq!(core.provider_view().get("refused"), None);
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
