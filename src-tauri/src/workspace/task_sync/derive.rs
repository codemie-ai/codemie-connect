//! Derived pushes (todoist-tasks-provider-sync, spec B6 and B7): the personal records to create
//! at the provider, and the edits of linked local copies, found from the records at push time.
//!
//! A create stores its link `{requestId, state: sent}` before the ask, so a resend after a crash
//! carries the same `requestId` and key; the answer's id completes the link, and a read showing
//! an item with `key == recordId` confirms it. A refused create is kept `confirmed` with no
//! provider id: it is never sent again. Columns, owners, notes and labels are never sent.
use super::problems::{classify, Problem};
use super::round::retry;
use super::store::{self, Column, Entry, Fields, Link, Period, Sent};
use crate::workspace::models::{self, Record, Result};
use crate::workspace::plugin_data::PluginCaller;
use crate::workspace::repository::Repository;
use crate::workspace::task_provider::DEADLINE;
use crate::workspace::tasks::{self, status_of};
use crate::workspace::Core;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Instant;

const PERSONAL: &str = "personal";
/// The statuses a record is created from; To review and Dismissed never are.
const CREATED: [&str; 4] = ["todo", "doing", "waiting", "done"];
/// The most characters of a provider id kept.
const PROVIDER_ID_MAX: usize = 200;

type Pushed = std::result::Result<(), Problem>;

/// Done or dismissed: completed at the provider.
fn closed(status: &str) -> bool {
    matches!(status, "done" | "dismissed")
}

fn personal(r: &Record) -> bool {
    r.kind == tasks::KIND && r.workspace_id.as_deref() == Some(PERSONAL)
}

/// The record's text, due and status as a link stores them.
fn values(r: &Record) -> Sent {
    Sent {
        text: r.data["text"].as_str().unwrap_or_default().into(),
        due: r.data["due"].as_str().map(String::from),
        status: status_of(&r.data).into(),
    }
}

fn in_periods(at: i64, periods: &[Period]) -> bool {
    periods
        .iter()
        .any(|p| p.from <= at && p.to.is_none_or(|to| at <= to))
}

/// The personal records to create at the provider, oldest first: a commitment in To do, In
/// progress, Waiting or Done, with no link for this plugin, created or accepted from To review
/// in one of its periods.
pub(crate) fn creates(records: &[Record], links: &[Link], periods: &[Period]) -> Vec<Record> {
    let mut found: Vec<Record> = records
        .iter()
        .filter(|r| personal(r) && CREATED.contains(&status_of(&r.data)))
        .filter(|r| !links.iter().any(|l| l.record_id == r.id))
        .filter(|r| {
            ["createdAt", "acceptedAt"]
                .iter()
                .any(|k| r.data[k].as_i64().is_some_and(|at| in_periods(at, periods)))
        })
        .cloned()
        .collect();
    found.sort_by(|a, b| {
        let at = |r: &Record| r.data["createdAt"].as_i64().unwrap_or_default();
        at(a).cmp(&at(b)).then_with(|| a.id.cmp(&b.id))
    });
    found
}

/// The text and due that changed since `sent`; an empty due clears it.
fn patch(sent: &Sent, now: &Sent) -> Fields {
    Fields {
        text: (sent.text != now.text).then(|| now.text.clone()),
        due: (sent.due != now.due).then(|| now.due.clone().unwrap_or_default()),
    }
}

/// What a linked copy's change asks: `update` for its text or due, `complete` when it came
/// into Done or Dismissed. A move between columns asks nothing.
fn ops(sent: &Sent, now: &Sent) -> Vec<&'static str> {
    let p = patch(sent, now);
    let mut ops = Vec::new();
    if p.text.is_some() || p.due.is_some() {
        ops.push("update");
    }
    if closed(&now.status) && !closed(&sent.status) {
        ops.push("complete");
    }
    ops
}

/// The confirmed links whose record changed since it was last sent, with the op each needs.
pub(crate) fn linked_edits(records: &[Record], links: &[Link]) -> Vec<(Link, &'static str)> {
    let by_id: HashMap<&str, &Record> = records
        .iter()
        .filter(|r| personal(r))
        .map(|r| (r.id.as_str(), r))
        .collect();
    links
        .iter()
        .filter(|l| l.state == "confirmed" && l.provider_id.is_some())
        .filter_map(|l| Some((l, by_id.get(l.record_id.as_str())?)))
        .flat_map(|(l, r)| {
            ops(&l.sent, &values(r))
                .into_iter()
                .map(move |op| (l.clone(), op))
        })
        .collect()
}

/// Links whose create was sent and never answered (a crash or a failed ask): resent with the
/// same `requestId` while their record is there.
pub(crate) fn resends(records: &[Record], links: &[Link]) -> Vec<Link> {
    links
        .iter()
        .filter(|l| l.state == "sent" && l.provider_id.is_none())
        .filter(|l| records.iter().any(|r| personal(r) && r.id == l.record_id))
        .cloned()
        .collect()
}

pub(crate) fn personal_records(r: &Repository) -> Result<Vec<Record>> {
    Ok(r.records_of_kind(tasks::KIND)?
        .into_iter()
        .filter(personal)
        .collect())
}

pub(crate) fn periods_of(r: &Repository, plugin: &str) -> Result<Vec<Period>> {
    Ok(store::periods(r, plugin)?
        .map(|p| p.periods)
        .unwrap_or_default())
}

/// Whether a create, a resend or a linked-copy edit the provider offers (`ops`) waits for
/// `plugin`.
pub(crate) fn waiting(r: &Repository, plugin: &str, ops: &[String]) -> Result<bool> {
    let links = store::links(r, plugin)?;
    let periods = periods_of(r, plugin)?;
    if links.is_empty() && periods.is_empty() {
        return Ok(false);
    }
    let offers = |op: &str| ops.iter().any(|o| o == op);
    let records = personal_records(r)?;
    Ok(linked_edits(&records, &links)
        .iter()
        .any(|(_, op)| offers(op))
        || (offers("create")
            && (!resends(&records, &links).is_empty()
                || !creates(&records, &links, &periods).is_empty())))
}

/// Sends the linked-copy edits, then the resends and creates, at most `limit` items, while round
/// `seq` may push. An op the provider does not offer is held (spec B8). How many it took; a
/// retryable failure ends it.
pub(crate) async fn push(
    core: &Core,
    caller: &dyn PluginCaller,
    seq: u64,
    plugin: &str,
    limit: usize,
) -> std::result::Result<usize, Problem> {
    if !core.provider_may_push(seq, plugin) {
        return Ok(0);
    }
    let (edits, made) = {
        let r = core.repo().map_err(retry)?;
        let links = store::links(&r, plugin).map_err(retry)?;
        let periods = periods_of(&r, plugin).map_err(retry)?;
        let records = personal_records(&r).map_err(retry)?;
        let edits: Vec<(String, &str)> = linked_edits(&records, &links)
            .into_iter()
            .filter(|(_, op)| core.provider_offers(op))
            .map(|(l, op)| (l.record_id, op))
            .collect();
        let mut made: Vec<String> = Vec::new();
        if core.provider_offers("create") {
            made.extend(resends(&records, &links).into_iter().map(|l| l.record_id));
            made.extend(
                creates(&records, &links, &periods)
                    .into_iter()
                    .map(|r| r.id),
            );
        }
        (edits, made)
    };
    let mut used = 0;
    for (id, op) in edits {
        if used >= limit || !core.provider_may_push(seq, plugin) {
            return Ok(used);
        }
        used += 1;
        send_edit(core, caller, seq, plugin, &id, op).await?;
    }
    for id in made {
        if used >= limit || !core.provider_may_push(seq, plugin) {
            return Ok(used);
        }
        used += 1;
        send_create(core, caller, seq, plugin, &id).await?;
    }
    Ok(used)
}

/// The personal record `id` as stored now.
fn record(r: &Repository, id: &str) -> Result<Option<Record>> {
    Ok(r.records_with_id(tasks::KIND, id)?
        .into_iter()
        .find(personal))
}

/// Changes the link of `record_id` as stored now, never a copy taken before an await.
fn update_link(core: &Core, plugin: &str, record_id: &str, f: impl FnOnce(&mut Link)) -> Pushed {
    let mut r = core.repo().map_err(retry)?;
    let link = store::links(&r, plugin)
        .map_err(retry)?
        .into_iter()
        .find(|l| l.record_id == record_id);
    if let Some(mut link) = link {
        f(&mut link);
        r.put_bookkeeping(&[store::link_row(&link)], &[])
            .map_err(retry)?;
    }
    Ok(())
}

/// The column row that keeps a record's In progress or Waiting on its provider task `pid`
/// once the provider's copy is shown in its place (the provider has To do only).
fn column_of(plugin: &str, pid: &str, rec: &Record) -> Option<Record> {
    let status = status_of(&rec.data);
    matches!(status, "doing" | "waiting").then(|| {
        store::column_row(&Column {
            provider_id: pid.into(),
            plugin: plugin.into(),
            status: status.into(),
        })
    })
}

/// Links `record_id` to its new provider task `pid`, keeping the record's column with it.
fn link_created(core: &Core, plugin: &str, record_id: &str, pid: &str) -> Pushed {
    let mut r = core.repo().map_err(retry)?;
    let link = store::links(&r, plugin)
        .map_err(retry)?
        .into_iter()
        .find(|l| l.record_id == record_id);
    let Some(mut link) = link else {
        return Ok(());
    };
    link.provider_id = Some(pid.into());
    let mut puts = vec![store::link_row(&link)];
    if let Some(rec) = record(&r, record_id).map_err(retry)? {
        puts.extend(column_of(plugin, pid, &rec));
    }
    r.put_bookkeeping(&puts, &[]).map_err(retry)
}

fn ask(caller: &dyn PluginCaller, plugin: &str, op: &str, args: Value) -> AskFuture {
    caller.ask_tasks(plugin, op, args, Instant::now() + DEADLINE)
}

type AskFuture = futures_util::future::BoxFuture<
    'static,
    std::result::Result<Value, crate::workspace::plugin_data::AskError>,
>;

/// A derived change to `text` as an entry, for the Settings lines about it.
fn as_entry(plugin: &str, op: &str, task_id: &str, text: &str) -> Entry {
    Entry {
        id: String::new(),
        plugin: plugin.into(),
        op: op.into(),
        task_id: task_id.into(),
        fields: Fields {
            text: Some(text.into()),
            due: None,
        },
        state: "sent".into(),
        at: 0,
    }
}

/// Shows the provider's refusal of a derived change to `text`.
fn refused(core: &Core, seq: u64, plugin: &str, op: &str, task_id: &str, text: &str) {
    core.provider_refused(seq, &as_entry(plugin, op, task_id, text));
}

/// Another plugin failure of the derived change `key`: true once it is skipped.
fn gave_up(core: &Core, seq: u64, key: &str, e: Entry) -> bool {
    core.provider_gave_up(seq, key, &e)
}

/// Sends one linked-copy change of record `id` with its values now. Answered, refused or gone,
/// the link's last-sent values take them, so it is not sent again.
async fn send_edit(
    core: &Core,
    caller: &dyn PluginCaller,
    seq: u64,
    plugin: &str,
    id: &str,
    op: &str,
) -> Pushed {
    let (pid, now, args) = {
        let r = core.repo().map_err(retry)?;
        let Some(rec) = record(&r, id).map_err(retry)? else {
            return Ok(());
        };
        let link = store::links(&r, plugin)
            .map_err(retry)?
            .into_iter()
            .find(|l| l.record_id == id && l.state == "confirmed");
        let Some((link, pid)) = link.and_then(|l| l.provider_id.clone().map(|p| (l, p))) else {
            return Ok(());
        };
        let now = values(&rec);
        if !ops(&link.sent, &now).contains(&op) {
            return Ok(());
        }
        let mut args = json!({"id": pid, "requestId": models::id()});
        if op == "update" {
            let p = patch(&link.sent, &now);
            if let Some(text) = p.text {
                args["text"] = text.into();
            }
            if let Some(due) = p.due {
                args["due"] = due.into();
            }
        }
        (pid, now, args)
    };
    let key = format!("u:{plugin}:{id}:{op}");
    match ask(caller, plugin, op, args)
        .await
        .map_err(|e| classify(&e))
    {
        Ok(_) | Err(Problem::Gone) => {}
        Err(Problem::Refused(_)) => refused(core, seq, plugin, op, &pid, &now.text),
        Err(Problem::Failed) if gave_up(core, seq, &key, as_entry(plugin, op, &pid, &now.text)) => {
        }
        Err(p) => return Err(p),
    }
    core.provider_tried(&key);
    update_link(core, plugin, id, |l| {
        if op == "update" {
            l.sent.text = now.text;
            l.sent.due = now.due;
        } else {
            l.sent.status = now.status;
        }
    })
}

/// Marks a create as out for as long as it lives; a second one for the same record is not sent.
struct Creating<'a> {
    core: &'a Core,
    key: String,
}

impl<'a> Creating<'a> {
    fn start(core: &'a Core, plugin: &str, id: &str) -> Option<Self> {
        let key = format!("{plugin}:{id}");
        core.provider_create_start(&key)
            .then_some(Creating { core, key })
    }
}

impl Drop for Creating<'_> {
    fn drop(&mut self) {
        self.core.provider_create_end(&self.key);
    }
}

/// The provider's id in a create's answer, at most `PROVIDER_ID_MAX` characters.
fn provider_id(answer: &Value) -> Option<String> {
    let id = match &answer["id"] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!id.is_empty()).then(|| id.chars().take(PROVIDER_ID_MAX).collect())
}

/// Creates record `id` with its values now: the link is stored `sent` first (or the unanswered
/// one reused, with its `requestId`), then `create` is asked, then `complete` for a Done record.
async fn send_create(
    core: &Core,
    caller: &dyn PluginCaller,
    seq: u64,
    plugin: &str,
    id: &str,
) -> Pushed {
    let Some(_out) = Creating::start(core, plugin, id) else {
        return Ok(());
    };
    let (status, link) = {
        let mut r = core.repo().map_err(retry)?;
        let Some(rec) = record(&r, id).map_err(retry)? else {
            return Ok(());
        };
        let links = store::links(&r, plugin).map_err(retry)?;
        let mut link = match links.into_iter().find(|l| l.record_id == id) {
            Some(l) if l.state == "sent" && l.provider_id.is_none() => l,
            Some(_) => return Ok(()),
            None => {
                let periods = periods_of(&r, plugin).map_err(retry)?;
                if creates(std::slice::from_ref(&rec), &[], &periods).is_empty() {
                    return Ok(());
                }
                Link {
                    plugin: plugin.into(),
                    record_id: id.into(),
                    request_id: models::id(),
                    provider_id: None,
                    state: "sent".into(),
                    sent: values(&rec),
                }
            }
        };
        let now = values(&rec);
        // A Done record is created open, then completed.
        link.sent = Sent {
            status: if closed(&now.status) {
                "todo".into()
            } else {
                now.status.clone()
            },
            ..now.clone()
        };
        r.put_bookkeeping(&[store::link_row(&link)], &[])
            .map_err(retry)?;
        (now.status, link)
    };
    let mut args = json!({"text": link.sent.text, "key": id, "requestId": link.request_id});
    if let Some(due) = &link.sent.due {
        args["due"] = due.clone().into();
    }
    let key = format!("c:{plugin}:{id}");
    let confirmed = |l: &mut Link| l.state = "confirmed".into();
    let pid = match ask(caller, plugin, "create", args)
        .await
        .map_err(|e| classify(&e))
    {
        Ok(answer) => provider_id(&answer),
        Err(Problem::Gone | Problem::Refused(_)) => {
            refused(core, seq, plugin, "create", id, &link.sent.text);
            return update_link(core, plugin, id, confirmed);
        }
        Err(Problem::Failed)
            if gave_up(
                core,
                seq,
                &key,
                as_entry(plugin, "create", id, &link.sent.text),
            ) =>
        {
            return update_link(core, plugin, id, confirmed);
        }
        Err(p) => return Err(p),
    };
    core.provider_tried(&key);
    // Answered with no id: not asked again; a read showing its key gives it the id.
    let Some(pid) = pid else {
        return update_link(core, plugin, id, confirmed);
    };
    link_created(core, plugin, id, &pid)?;
    if !closed(&status) || !core.provider_offers("complete") {
        return Ok(());
    }
    let key = format!("u:{plugin}:{id}:complete");
    let args = json!({"id": pid, "requestId": models::id()});
    match ask(caller, plugin, "complete", args)
        .await
        .map_err(|e| classify(&e))
    {
        Ok(_) | Err(Problem::Gone) => {}
        Err(Problem::Refused(_)) => refused(core, seq, plugin, "complete", &pid, &link.sent.text),
        Err(Problem::Failed)
            if gave_up(
                core,
                seq,
                &key,
                as_entry(plugin, "complete", &pid, &link.sent.text),
            ) => {}
        Err(p) => return Err(p),
    }
    core.provider_tried(&key);
    update_link(core, plugin, id, |l| l.sent.status = status)
}

/// A change the provider took (`e`, an entry of the provider's list) for a task Connect made:
/// written into its record too, so Connect's own list, chosen again or read by an older
/// Connect, shows the task as the provider has it. The link's `sent` moves with it, so the
/// change is never sent back; a removal deletes the record. A task with no link is left alone.
pub(crate) fn mirror_pushed(core: &Core, plugin: &str, e: &Entry) {
    // Same order as the other task writers: the meeting folders' lock, then the repository.
    let _folders = core.meeting_lock();
    let written = core.repo().and_then(|mut r| {
        let link = store::links(&r, plugin)?
            .into_iter()
            .find(|l| l.provider_id.as_deref() == Some(e.task_id.as_str()));
        let Some(mut link) = link else {
            return Ok(());
        };
        let Some(rec) = record(&r, &link.record_id)? else {
            return Ok(());
        };
        let mut change = json!({"id": rec.id});
        match e.op.as_str() {
            "remove" => {
                tasks::task_delete(&mut r, PERSONAL, &rec.id)?;
                return Ok(());
            }
            "complete" if closed(status_of(&rec.data)) => return Ok(()),
            "complete" => change["status"] = "done".into(),
            "update" => {
                if let Some(text) = &e.fields.text {
                    change["text"] = text.clone().into();
                }
                if let Some(due) = &e.fields.due {
                    change["due"] = if due.is_empty() {
                        Value::Null
                    } else {
                        due.clone().into()
                    };
                }
            }
            _ => return Ok(()),
        }
        let saved = tasks::task_save(&mut r, PERSONAL, &change, models::now())?;
        link.sent = values(&saved);
        r.put_bookkeeping(&[store::link_row(&link)], &[])
    });
    if written.is_err() {
        log::warn!("tasks: a change the task provider took could not be kept on Connect's copy");
    }
}

/// After a read: every `sent` link, or link with no provider id, whose record's key is in the
/// provider's list is confirmed, taking the item's id when the create's answer was lost.
pub(crate) fn confirm(core: &Core, plugin: &str) {
    let Some(tasks) = core.provider_tasks_read() else {
        return;
    };
    let keys: HashMap<&str, &str> = tasks
        .iter()
        .filter_map(|t| Some((t["key"].as_str()?, t["id"].as_str()?)))
        .collect();
    if keys.is_empty() {
        return;
    }
    let written = core.repo().and_then(|mut r| {
        let puts: Vec<Record> = store::links(&r, plugin)?
            .into_iter()
            .filter(|l| l.state == "sent" || l.provider_id.is_none())
            .filter_map(|mut l| {
                let pid = keys.get(l.record_id.as_str())?;
                l.state = "confirmed".into();
                let mut rows = Vec::new();
                if l.provider_id.is_none() {
                    let pid: String = pid.chars().take(PROVIDER_ID_MAX).collect();
                    // The id recovered from the read: the record's column goes with it.
                    if let Ok(Some(rec)) = record(&r, &l.record_id) {
                        rows.extend(column_of(plugin, &pid, &rec));
                    }
                    l.provider_id = Some(pid);
                }
                rows.push(store::link_row(&l));
                Some(rows)
            })
            .flatten()
            .collect();
        if puts.is_empty() {
            return Ok(());
        }
        r.put_bookkeeping(&puts, &[])
    });
    if written.is_err() {
        log::warn!("tasks: the sent tasks' links could not be saved");
    }
}

#[cfg(test)]
mod tests {
    use super::{creates, linked_edits};
    use crate::workspace::models::Record;
    use crate::workspace::task_sync::round::run_round_at;
    use crate::workspace::task_sync::round::tests::{
        asked, error, round, setup, Script, PLUGIN, S,
    };
    use crate::workspace::task_sync::store::{self, Link, Period, Sent};
    use crate::workspace::{tasks, test_core, Core};
    use serde_json::{json, Value};
    use std::sync::Arc;

    fn rec(id: &str, ws: &str, status: &str, created: i64) -> Record {
        Record {
            id: id.into(),
            kind: tasks::KIND.into(),
            connection_id: None,
            workspace_id: Some(ws.into()),
            source: "local".into(),
            revision: String::new(),
            updated_at: 0,
            data: json!({"text": id, "status": status, "createdAt": created}),
        }
    }

    fn link(record: &str, state: &str, sent_text: &str) -> Link {
        Link {
            plugin: PLUGIN.into(),
            record_id: record.into(),
            request_id: format!("q-{record}"),
            provider_id: Some(format!("p-{record}")),
            state: state.into(),
            sent: Sent {
                text: sent_text.into(),
                due: None,
                status: "todo".into(),
            },
        }
    }

    /// Saves a task in `ws` created at `created`; its id.
    fn add(core: &Core, ws: &str, data: Value, created: i64) -> String {
        let mut data = data;
        data["createdAt"] = created.into();
        let mut r = core.repo().unwrap();
        tasks::task_save(&mut r, ws, &data, created).unwrap().id
    }

    fn change(core: &Core, id: &str, data: Value) {
        let mut data = data;
        data["id"] = id.into();
        let mut r = core.repo().unwrap();
        tasks::task_save(&mut r, "personal", &data, S).unwrap();
    }

    fn links(core: &Core) -> Vec<Link> {
        store::links(&core.repo().unwrap(), PLUGIN).unwrap()
    }

    fn the_link(core: &Core) -> Link {
        let all = links(core);
        assert_eq!(all.len(), 1, "{all:?}");
        all.into_iter().next().unwrap()
    }

    fn new_core(dir: &std::path::Path) -> (Arc<Core>, Arc<Script>) {
        let core = test_core(
            dir,
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
        );
        let script = Arc::new(Script::default());
        core.set_plugin_caller(script.clone());
        (core, script)
    }

    #[test]
    fn creates_follow_the_predicate() {
        let periods = [
            Period {
                from: 10,
                to: Some(20),
            },
            Period { from: 30, to: None },
        ];
        let records = [
            rec("in", "personal", "todo", 15),
            rec("doing", "personal", "doing", 31),
            rec("waiting", "personal", "waiting", 40),
            rec("done", "personal", "done", 40),
            rec("review", "personal", "review", 40),
            rec("dismissed", "personal", "dismissed", 40),
            rec("work", "work", "todo", 40),
            rec("before", "personal", "todo", 5),
            rec("between", "personal", "todo", 25),
            rec("linked", "personal", "todo", 40),
        ];
        let made: Vec<String> = creates(&records, &[link("linked", "sent", "x")], &periods)
            .into_iter()
            .map(|r| r.id)
            .collect();
        assert_eq!(
            made,
            ["in", "doing", "done", "waiting"],
            "oldest first, then by id"
        );
    }

    #[test]
    fn linked_edits_only_for_confirmed_differences() {
        let mut done = rec("done", "personal", "done", 40);
        done.data["text"] = "done".into();
        let mut moved = rec("moved", "personal", "doing", 40);
        moved.data["text"] = "moved".into();
        let records = [
            rec("same", "personal", "todo", 40),
            rec("edited", "personal", "todo", 40),
            rec("unconfirmed", "personal", "todo", 40),
            done,
            moved,
        ];
        let links = [
            link("same", "confirmed", "same"),
            link("edited", "confirmed", "old"),
            link("unconfirmed", "sent", "old"),
            link("done", "confirmed", "done"),
            link("moved", "confirmed", "moved"),
        ];
        let found: Vec<(String, &str)> = linked_edits(&records, &links)
            .into_iter()
            .map(|(l, op)| (l.record_id, op))
            .collect();
        assert_eq!(
            found,
            [
                ("edited".to_string(), "update"),
                ("done".to_string(), "complete")
            ],
            "a column move is never sent"
        );
    }

    #[tokio::test]
    async fn create_sent_once_across_replay() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let id = add(&core, "personal", json!({"text": "Buy milk"}), S - 500);

        let tx = script.late("create");
        let (seq, plugin) = core.provider_round(1, S).expect("a create starts a round");
        let task = tokio::spawn(run_round_at(core.clone(), seq, plugin, move || S));
        asked(&script, 1).await;
        let sent = the_link(&core);
        assert_eq!(sent.state, "sent");
        assert_eq!(sent.provider_id, None);
        assert_eq!(
            script.asks()[0],
            (
                "create".to_string(),
                json!({"text": "Buy milk", "key": id, "requestId": sent.request_id})
            )
        );
        for (ticks, now) in [(2, S + 1), (60, S + 11), (120, S + 600)] {
            assert_eq!(
                core.provider_round(ticks, now),
                None,
                "the create is in flight"
            );
        }
        tx.send(Ok(json!({"id": "p1"}))).unwrap();
        task.await.unwrap();
        assert_eq!(script.ops(), ["create", "list"]);
        assert_eq!(the_link(&core).provider_id.as_deref(), Some("p1"));

        script.clear();
        round(&core, 180, S + 700).await;
        assert_eq!(script.ops(), ["list"], "no second create");

        // A restart after the create was sent but before its answer was stored.
        let mut lost = the_link(&core);
        lost.provider_id = None;
        core.repo()
            .unwrap()
            .put_bookkeeping(&[store::link_row(&lost)], &[])
            .unwrap();
        drop(core);
        let (core, script) = new_core(dir.path());
        round(&core, 0, S + 800).await;
        let creates: Vec<Value> = script
            .asks()
            .into_iter()
            .filter(|(op, _)| op == "create")
            .map(|(_, a)| a)
            .collect();
        assert_eq!(
            creates,
            [json!({"text": "Buy milk", "key": id, "requestId": sent.request_id})],
            "the resend carries the same requestId and key"
        );
    }

    #[tokio::test]
    async fn restart_replays_same_request_id() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let id = add(&core, "personal", json!({"text": "Call Ann"}), S - 500);
        let _tx = script.late("create");
        let (seq, plugin) = core.provider_round(1, S).expect("a round starts");
        let task = tokio::spawn(run_round_at(core.clone(), seq, plugin, move || S));
        asked(&script, 1).await;
        let first = script.asks()[0].1.clone();
        // Connect quits while the create is out.
        task.abort();
        let _ = task.await;
        drop(core);

        let (core, script) = new_core(dir.path());
        round(&core, 0, S + 100).await;
        assert_eq!(script.ops(), ["create", "list"], "exactly one create");
        assert_eq!(script.asks()[0].1, first, "same requestId and key");
        assert_eq!(first["key"], json!(id));
        let link = the_link(&core);
        assert_eq!(link.request_id, first["requestId"].as_str().unwrap());
        assert_eq!(link.provider_id, Some(format!("p-{id}")));

        script.clear();
        round(&core, 60, S + 200).await;
        assert_eq!(script.ops(), ["list"]);
    }

    #[tokio::test]
    async fn review_and_other_workspace_never_sent() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        add(
            &core,
            "personal",
            json!({"text": "Maybe", "status": "review"}),
            S - 500,
        );
        add(&core, "work", json!({"text": "Work task"}), S - 500);
        assert_eq!(core.provider_round(1, S), None, "nothing waits to be sent");
        round(&core, 60, S + 60).await;
        assert_eq!(script.ops(), ["list"]);
        assert!(links(&core).is_empty());
    }

    #[tokio::test]
    async fn created_outside_period_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        add(&core, "personal", json!({"text": "Older"}), S - 2000);
        assert_eq!(core.provider_round(1, S), None);
        round(&core, 60, S + 60).await;
        assert_eq!(script.ops(), ["list"]);
        assert!(links(&core).is_empty());
    }

    #[tokio::test]
    async fn create_carries_values_at_push_time() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let a = add(&core, "personal", json!({"text": "First"}), S - 500);
        let b = add(&core, "personal", json!({"text": "Draft"}), S - 400);
        let tx = script.late("create");
        let (seq, plugin) = core.provider_round(1, S).expect("a round starts");
        let task = tokio::spawn(run_round_at(core.clone(), seq, plugin, move || S));
        asked(&script, 1).await;
        // Edited after it became eligible, before its create is sent.
        change(&core, &b, json!({"text": "Final", "due": "2027-01-05"}));
        tx.send(Ok(json!({"id": "pa"}))).unwrap();
        task.await.unwrap();
        let asks = script.asks();
        assert_eq!(script.ops(), ["create", "create", "list"]);
        assert_eq!(asks[0].1["key"], json!(a));
        assert_eq!(asks[1].1["key"], json!(b));
        assert_eq!(asks[1].1["text"], "Final");
        assert_eq!(asks[1].1["due"], "2027-01-05");
        let sent = links(&core)
            .into_iter()
            .find(|l| l.record_id == b)
            .unwrap()
            .sent;
        assert_eq!(sent.text, "Final");
    }

    #[tokio::test]
    async fn linked_copy_edit_sent_after_outage() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let id = add(&core, "personal", json!({"text": "Buy milk"}), S - 500);
        round(&core, 1, S).await;
        assert_eq!(script.ops(), ["create", "list"]);
        let pid = format!("p-{id}");
        script.answer(
            "list",
            Ok(json!([{"id": pid, "text": "Buy milk", "key": id}])),
        );
        round(&core, 60, S + 60).await;
        assert_eq!(the_link(&core).state, "confirmed", "a read shows its key");

        // The list is unreadable, Connect's list shows, the local copy is edited.
        script.clear();
        script.answer("list", error("plugin_error: offline: no network"));
        round(&core, 120, S + 120).await;
        change(&core, &id, json!({"text": "Buy oat milk"}));
        script.answer("update", error("plugin_error: offline: no network"));
        script.answer("list", error("plugin_error: offline: no network"));
        let now = core.provider_sync().not_before;
        round(&core, 121, now).await;
        assert_eq!(script.ops(), ["list", "update", "list"]);
        let ask = &script.asks()[1].1;
        assert_eq!(ask["id"], json!(pid));
        assert_eq!(ask["text"], "Buy oat milk");
        assert!(ask.get("due").is_none(), "only the changed field");
        assert_eq!(the_link(&core).sent.text, "Buy milk", "not sent yet");

        script.clear();
        let now = core.provider_sync().not_before;
        round(&core, 122, now).await;
        assert_eq!(script.ops(), ["update", "list"]);
        assert_eq!(the_link(&core).sent.text, "Buy oat milk");
        assert_eq!(
            core.provider_round(123, now + 1),
            None,
            "nothing waits any more"
        );
    }

    #[tokio::test]
    async fn done_record_created_then_completed() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let id = add(
            &core,
            "personal",
            json!({"text": "Paid", "status": "done"}),
            S - 500,
        );
        round(&core, 1, S).await;
        assert_eq!(script.ops(), ["create", "complete", "list"]);
        let asks = script.asks();
        assert_eq!(asks[0].1["key"], json!(id));
        assert_eq!(asks[1].1["id"], json!(format!("p-{id}")));
        assert_eq!(the_link(&core).sent.status, "done");

        script.clear();
        round(&core, 60, S + 60).await;
        assert_eq!(script.ops(), ["list"]);
    }

    fn record_of(core: &Core, id: &str) -> Option<Record> {
        super::record(&core.repo().unwrap(), id).unwrap()
    }

    #[tokio::test]
    async fn a_change_the_provider_took_is_kept_on_connects_copy() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let id = add(&core, "personal", json!({"text": "Buy milk"}), S - 500);
        let pid = format!("p-{id}");
        let listed = json!([{"id": pid, "text": "Buy milk", "key": id}]);
        script.answer("list", Ok(listed.clone()));
        round(&core, 1, S).await;
        assert_eq!(the_link(&core).state, "confirmed");

        let task = |data: Value| {
            let req = crate::workspace::ai::tests::mutation(
                &core,
                crate::workspace::models::Operation::ProviderTask,
                data,
            );
            core.request(req)
        };
        task(json!({"id": pid, "text": "Buy oat milk", "due": "2027-01-05"}))
            .await
            .unwrap();
        script.answer("list", Ok(listed.clone()));
        round(&core, 60, S + 60).await;
        let rec = record_of(&core, &id).unwrap();
        assert_eq!(rec.data["text"], "Buy oat milk");
        assert_eq!(rec.data["due"], "2027-01-05");
        assert_eq!(the_link(&core).sent.text, "Buy oat milk");

        task(json!({"id": pid, "status": "done"})).await.unwrap();
        script.clear();
        script.answer("list", Ok(listed.clone()));
        round(&core, 120, S + 120).await;
        assert!(script.ops().contains(&"complete".to_string()));
        assert_eq!(record_of(&core, &id).unwrap().data["status"], "done");
        assert_eq!(the_link(&core).sent.status, "done");
        // Nothing is sent back for the copy's change.
        script.clear();
        script.answer("list", Ok(listed.clone()));
        round(&core, 180, S + 180).await;
        assert_eq!(script.ops(), ["list"]);

        task(json!({"id": pid, "remove": true})).await.unwrap();
        script.answer("list", Ok(json!([])));
        round(&core, 240, S + 240).await;
        assert!(record_of(&core, &id).is_none(), "removed in Connect: gone");
    }

    #[tokio::test]
    async fn a_synced_task_keeps_its_owner_and_its_moves() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let mine = add(&core, "personal", json!({"text": "Mine"}), S - 600);
        let theirs = add(
            &core,
            "personal",
            json!({"text": "Theirs", "owner": "sam@example.test", "ownerName": "Sam Stone"}),
            S - 500,
        );
        let nobody = add(
            &core,
            "personal",
            json!({"text": "Nobody", "owner": null}),
            S - 400,
        );
        let listed = json!([
            {"id": format!("p-{mine}"), "text": "Mine", "key": mine},
            {"id": format!("p-{theirs}"), "text": "Theirs", "key": theirs},
            {"id": format!("p-{nobody}"), "text": "Nobody", "key": nobody},
            {"id": "p-other", "text": "Other", "owner": {"name": "Ann", "address": "ann@example.test"}},
        ]);
        script.answer("list", Ok(listed.clone()));
        round(&core, 1, S).await;
        let owner = |id: &str| shown(&core, id).unwrap()["owner"].clone();
        assert_eq!(owner(&format!("p-{theirs}")), "sam@example.test");
        assert_eq!(
            shown(&core, &format!("p-{theirs}")).unwrap()["ownerName"],
            "Sam Stone"
        );
        assert_eq!(owner(&format!("p-{nobody}")), Value::Null);
        assert_eq!(owner(&format!("p-{mine}")), "You");
        assert_eq!(
            owner("p-other"),
            "ann@example.test",
            "the provider's own owner stays"
        );

        // A move between open columns is kept on Connect's record and sends nothing.
        let req = crate::workspace::ai::tests::mutation(
            &core,
            crate::workspace::models::Operation::ProviderTask,
            json!({"id": format!("p-{theirs}"), "status": "waiting"}),
        );
        core.request(req).await.unwrap();
        assert_eq!(record_of(&core, &theirs).unwrap().data["status"], "waiting");
        script.clear();
        script.answer("list", Ok(listed));
        round(&core, 60, S + 60).await;
        assert_eq!(script.ops(), ["list"]);
    }

    #[tokio::test]
    async fn a_new_task_is_refused_while_the_provider_cannot_take_it() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        script.offer(&["list"]);
        // The next round's turn takes in what it offers now.
        let _ = core.provider_round(1, S);
        let save = |data: Value| {
            let req = crate::workspace::ai::tests::mutation(
                &core,
                crate::workspace::models::Operation::TaskSave,
                data,
            );
            core.request(req)
        };
        let e = save(json!({"text": "Nowhere to go"})).await.unwrap_err();
        assert!(e.message.contains("Add it there"), "{}", e.message);
        let e = save(json!({"id": "ask-1", "text": "From the Inbox"}))
            .await
            .unwrap_err();
        assert!(e.message.contains("Add it there"), "{}", e.message);
    }

    #[tokio::test]
    async fn a_new_task_keeps_its_column_once_the_provider_shows_it() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let id = add(
            &core,
            "personal",
            json!({"text": "Hear back", "status": "waiting", "meetingId": "m1", "quote": "I'll chase them"}),
            S - 500,
        );
        let pid = format!("p-{id}");
        // The read after the create shows it, with no column of the provider's own.
        script.answer(
            "list",
            Ok(json!([{"id": pid, "text": "Hear back", "key": id}])),
        );
        round(&core, 1, S).await;
        assert_eq!(script.ops(), ["create", "list"]);
        assert_eq!(shown(&core, &id), None, "the local copy is hidden");
        let task = shown(&core, &pid).unwrap();
        assert_eq!(task["status"], "waiting");
        // Where it came from stays with it: the meeting still lists it.
        assert_eq!(task["meetingId"], "m1");
        assert_eq!(task["quote"], "I'll chase them");
    }

    #[tokio::test]
    async fn a_recovered_id_keeps_the_records_column() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let id = add(
            &core,
            "personal",
            json!({"text": "Draft plan", "status": "doing"}),
            S - 500,
        );
        script.answer("create", Ok(json!({})));
        round(&core, 1, S).await;
        assert_eq!(the_link(&core).provider_id, None, "answered with no id");
        script.answer(
            "list",
            Ok(json!([{"id": "pz", "text": "Draft plan", "key": id}])),
        );
        round(&core, 60, S + 60).await;
        assert_eq!(the_link(&core).provider_id.as_deref(), Some("pz"));
        assert_eq!(shown(&core, "pz").unwrap()["status"], "doing");
    }

    fn shown(core: &Core, id: &str) -> Option<Value> {
        core.provider_view()["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["id"] == json!(id))
            .cloned()
    }

    #[tokio::test]
    async fn suggestion_accepted_while_on_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        // Found in the notes before the provider turned on, accepted while it is on.
        let id = add(
            &core,
            "personal",
            json!({"text": "From the notes", "status": "review"}),
            S - 5000,
        );
        change(
            &core,
            &id,
            json!({"status": "todo", "log": "Accepted from review"}),
        );
        round(&core, 1, S + 1).await;
        assert_eq!(script.ops(), ["create", "list"]);
        assert_eq!(script.asks()[0].1["key"], json!(id));
    }

    #[tokio::test]
    async fn refused_create_stays_connects_own() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let id = add(&core, "personal", json!({"text": "Buy milk"}), S - 500);
        script.answer("create", error("plugin_error: refused: no"));
        round(&core, 1, S).await;
        assert_eq!(script.ops(), ["create", "list"]);
        let link = the_link(&core);
        assert_eq!(link.state, "confirmed");
        assert_eq!(link.provider_id, None);
        assert_eq!(core.provider_sync().refused.as_deref(), Some("Buy milk"));
        assert_eq!(shown(&core, &id).expect("shown")["provider"], false);

        script.clear();
        assert_eq!(core.provider_round(2, S + 1), None, "never sent again");
        round(&core, 60, S + 60).await;
        assert_eq!(script.ops(), ["list"]);
    }

    #[tokio::test]
    async fn refused_linked_edit_not_sent_again() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let id = add(&core, "personal", json!({"text": "Buy milk"}), S - 500);
        let pid = format!("p-{id}");
        script.answer(
            "list",
            Ok(json!([{"id": pid, "text": "Buy milk", "key": id}])),
        );
        round(&core, 1, S).await;
        assert_eq!(the_link(&core).state, "confirmed");
        change(&core, &id, json!({"text": "Buy oat milk"}));

        script.clear();
        script.answer("update", error("plugin_error: refused: no"));
        round(&core, 2, S + 1).await;
        assert_eq!(script.ops(), ["update", "list"]);
        assert_eq!(the_link(&core).sent.text, "Buy oat milk");
        assert_eq!(core.provider_sync().refused.as_deref(), Some("Buy milk"));
        assert_eq!(core.provider_round(3, S + 2), None, "nothing waits");
    }

    #[tokio::test]
    async fn create_answered_without_id_not_resent() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let id = add(&core, "personal", json!({"text": "Buy milk"}), S - 500);
        script.answer("create", Ok(json!({})));
        round(&core, 1, S).await;
        assert_eq!(script.ops(), ["create", "list"]);
        assert_eq!(the_link(&core).state, "confirmed");
        assert_eq!(core.provider_round(2, S + 1), None, "not asked again");

        // A later read showing its key gives it the provider's id.
        script.answer(
            "list",
            Ok(json!([{"id": "p9", "text": "Buy milk", "key": id}])),
        );
        round(&core, 60, S + 60).await;
        assert_eq!(the_link(&core).provider_id.as_deref(), Some("p9"));
    }

    #[tokio::test]
    async fn create_held_when_the_provider_lacks_it() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        add(&core, "personal", json!({"text": "Buy milk"}), S - 500);
        script.offer(&["list", "update", "complete", "remove"]);
        assert_eq!(
            core.provider_round(1, S),
            None,
            "a held create starts no round"
        );
        round(&core, 60, S + 60).await;
        assert_eq!(script.ops(), ["list"]);
        assert!(links(&core).is_empty());
        assert_eq!(core.provider_view()["pending"], 1);
    }
}
