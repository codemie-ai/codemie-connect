//! The provider-task operation (`provider_task`): the window's changes to a provider task, queued
//! as entries or column rows and never sent from here.
use super::store::{self, column_row, entry_row, Column, Entry, Fields, KIND};
use crate::workspace::models::{id as new_id, now, required, Request, Result, WorkspaceError};
use crate::workspace::{tasks, Core};
use serde_json::{json, Value};

const PERSONAL: &str = "personal";

/// The fields `provider_task` accepts.
const ACCEPTED: [&str; 6] = ["id", "status", "text", "due", "remove", "withdraw"];
/// The longest provider id or entry id kept.
const ID_MAX: usize = 200;
/// The longest title sent, in characters (the read's own limit).
const TEXT_MAX: usize = 2_000;

fn invalid(message: &str) -> WorkspaceError {
    WorkspaceError::new("validation", message)
}

/// `due`: a `YYYY-MM-DD` day, or null to clear it (kept as an empty string).
fn due(v: &Value) -> Result<String> {
    match v {
        Value::Null => Ok(String::new()),
        Value::String(s) if chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok() => {
            Ok(s.clone())
        }
        _ => Err(invalid("Enter the due date as YYYY-MM-DD.")),
    }
}

impl Core {
    /// `provider_task {id, status?|text?|due?|remove?|withdraw?:entryId}`: refuses an id not in
    /// the provider's list in use, then writes the column row and the entry in one write. A
    /// text or due change joins the task's pending `update`; `done` and `dismissed` queue a
    /// `complete`, `remove` a `remove`; `withdraw` drops a still-pending entry. Answers
    /// `{entryId?}`.
    pub(in crate::workspace) fn provider_task_op(&self, req: &Request) -> Result<Value> {
        let data = req
            .data
            .as_object()
            .ok_or_else(|| invalid("Choose a task."))?;
        if data.keys().any(|k| !ACCEPTED.contains(&k.as_str())) {
            return Err(invalid(
                "A provider task takes only status, text, due, remove or withdraw.",
            ));
        }
        let id = required(&req.data, "id", ID_MAX)?;
        // The list lock is released here, before the repository is taken.
        let plugin = self
            .provider_owner(id)
            .ok_or_else(|| invalid("This task is not in your task provider's list."))?;
        let has = |k: &str| data.contains_key(k);
        // A done task stays in Done until it is reopened in the provider (read before the
        // repository is taken: the view takes it too).
        let reopens = matches!(
            data.get("status").and_then(Value::as_str),
            Some("todo" | "doing" | "waiting")
        ) || has("text")
            || has("due");
        if reopens && self.provider_task_done(id) {
            return Err(invalid(
                "This task is done in your task provider. Reopen it there to move or edit it.",
            ));
        }
        // Same order as the other task writers: the meeting folders' lock, then the repository
        // (a move of a task Connect made is kept on its record too).
        let _folders = self.meeting_lock();
        let mut r = self.repo()?;
        let queued = store::entries(&r, &plugin)?;

        if has("withdraw") {
            if data.len() != 2 {
                return Err(invalid("Withdraw one change at a time."));
            }
            let entry = required(&req.data, "withdraw", ID_MAX)?;
            queued
                .iter()
                .find(|e| e.id == entry && e.task_id == id && e.state == "pending")
                .ok_or_else(|| invalid("This change was already sent."))?;
            r.put_bookkeeping(&[], &[(KIND, &format!("e:{plugin}:{entry}"))])?;
            return Ok(json!({}));
        }

        let status = match data.get("status") {
            None => None,
            Some(v) => match v.as_str() {
                Some(s @ ("todo" | "doing" | "waiting" | "done" | "dismissed")) => Some(s),
                Some("review") => {
                    return Err(invalid("A provider task cannot be moved to To review."))
                }
                _ => return Err(invalid("Choose a valid status.")),
            },
        };
        let remove = match data.get("remove") {
            None => false,
            Some(Value::Bool(true)) => true,
            Some(_) => return Err(invalid("remove must be true.")),
        };
        let fields = Fields {
            text: has("text")
                .then(|| required(&req.data, "text", TEXT_MAX).map(String::from))
                .transpose()?,
            due: data.get("due").map(due).transpose()?,
        };
        let edit = fields != Fields::default();
        let closing = match status {
            Some("done" | "dismissed") => Some("complete"),
            _ if remove => Some("remove"),
            _ => None,
        };
        if closing.is_some() && (edit || data.len() != 2) {
            return Err(invalid("Send a completion or a removal on its own."));
        }
        let column = status.filter(|s| matches!(*s, "todo" | "doing" | "waiting"));
        if closing.is_none() && column.is_none() && !edit {
            return Err(invalid("Choose a change."));
        }

        // A change the provider cannot make would show here and never reach it.
        if let Some(op) = closing
            .or(edit.then_some("update"))
            .filter(|op| !self.provider_offers(op))
        {
            return Err(invalid(match op {
                "complete" => {
                    "Your task provider doesn't let Connect complete tasks. Complete it there."
                }
                "remove" => "Your task provider doesn't let Connect delete tasks. Delete it there.",
                _ => "Your task provider doesn't let Connect edit tasks. Edit it there.",
            }));
        }

        let mut puts = Vec::new();
        if let Some(status) = column {
            puts.push(column_row(&Column {
                provider_id: id.into(),
                plugin: plugin.clone(),
                status: status.into(),
            }));
        }
        let pending = |op: &str| {
            queued
                .iter()
                .find(|e| e.task_id == id && e.op == op && e.state == "pending")
                .cloned()
        };
        // Entries go out in `at` order: a new one never sorts before one already queued.
        let at = queued.iter().map(|e| e.at + 1).fold(now(), i64::max);
        let fresh = |op: &str, fields: Fields| Entry {
            id: new_id(),
            plugin: plugin.clone(),
            op: op.into(),
            task_id: id.into(),
            fields,
            state: "pending".into(),
            at,
        };
        let entry = match closing {
            Some(op) => Some(pending(op).unwrap_or_else(|| fresh(op, Fields::default()))),
            None if edit => Some(match pending("update") {
                Some(mut e) => {
                    e.fields.text = fields.text.or(e.fields.text);
                    e.fields.due = fields.due.or(e.fields.due);
                    e
                }
                None => fresh("update", fields),
            }),
            None => None,
        };
        if let Some(e) = &entry {
            puts.push(entry_row(e));
        }
        // A task Connect made keeps the move on its record, so Connect's own list, chosen again
        // or read by an older Connect, shows it where it was put; its link's `sent` moves with
        // it, so nothing is sent for it.
        if let Some(status) = column {
            let link = store::links(&r, &plugin)?
                .into_iter()
                .find(|l| l.provider_id.as_deref() == Some(id));
            let kept = link.filter(|l| {
                r.record(tasks::KIND, &l.record_id, None, Some(PERSONAL))
                    .is_ok()
            });
            if let Some(mut link) = kept {
                let change = json!({"id": link.record_id, "status": status});
                let saved = tasks::task_save(&mut r, PERSONAL, &change, now())?;
                link.sent.status = tasks::status_of(&saved.data).into();
                puts.push(store::link_row(&link));
            }
        }
        r.put_bookkeeping(&puts, &[])?;
        Ok(match entry {
            Some(e) => json!({"entryId": e.id}),
            None => json!({}),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::store::{self, Entry, Fields};
    use crate::workspace::ai::tests::{mutation, ready};
    use crate::workspace::models::{Operation, Result};
    use crate::workspace::plugin_data::AskError;
    use crate::workspace::task_provider::tests::{items, read, Fake};
    use crate::workspace::{test_core, Core};
    use serde_json::{json, Value};
    use std::sync::Arc;

    const T: i64 = 1_800_000_000;
    const PLUGIN: &str = "todo";

    /// A core whose task list is the provider's, read once as `t0` and `t1`.
    fn setup(dir: &std::path::Path) -> Arc<Core> {
        let core = test_core(
            dir,
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        );
        core.set_plugin_caller(Fake::offering(
            PLUGIN,
            &["list", "create", "update", "complete", "remove"],
        ));
        {
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.meetings.task_list = "provider".into();
            r.settings_update(&s).unwrap();
        }
        read(&core, 0, T, Ok(items(2)));
        core
    }

    async fn op(core: &Arc<Core>, data: Value) -> Result<Value> {
        let req = mutation(core, Operation::ProviderTask, data);
        core.request(req).await
    }

    fn entries(core: &Core) -> Vec<Entry> {
        store::entries(&core.repo().unwrap(), PLUGIN).unwrap()
    }

    fn columns(core: &Core) -> Vec<store::Column> {
        store::columns(&core.repo().unwrap(), PLUGIN).unwrap()
    }

    #[tokio::test]
    async fn provider_task_refuses_unknown_id_and_queues_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let core = setup(dir.path());
        assert!(op(&core, json!({"id": "zz", "status": "done"}))
            .await
            .is_err());
        assert!(entries(&core).is_empty());

        assert!(op(&core, json!({"id": "t0", "owner": "x"})).await.is_err());
        assert!(op(&core, json!({"id": "t0", "status": "review"}))
            .await
            .is_err());
        assert!(entries(&core).is_empty());

        let a = op(&core, json!({"id": "t0", "text": "a"})).await.unwrap();
        let b = op(&core, json!({"id": "t0", "due": "2027-01-01"}))
            .await
            .unwrap();
        assert_eq!(a["entryId"], b["entryId"], "coalesced into one entry");
        let queued = entries(&core);
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].id, a["entryId"].as_str().unwrap());
        assert_eq!(queued[0].op, "update");
        assert_eq!(queued[0].task_id, "t0");
        assert_eq!(queued[0].state, "pending");
        assert_eq!(
            queued[0].fields,
            Fields {
                text: Some("a".into()),
                due: Some("2027-01-01".into()),
            }
        );

        let moved = op(&core, json!({"id": "t1", "status": "doing"}))
            .await
            .unwrap();
        assert_eq!(moved.get("entryId"), None);
        assert_eq!(entries(&core).len(), 1, "a column move queues no entry");
        let cols = columns(&core);
        assert_eq!(cols.len(), 1);
        assert_eq!(
            (cols[0].provider_id.as_str(), cols[0].status.as_str()),
            ("t1", "doing")
        );

        let done = op(&core, json!({"id": "t1", "status": "done"}))
            .await
            .unwrap();
        let gone = op(&core, json!({"id": "t0", "remove": true}))
            .await
            .unwrap();
        let ops: Vec<(String, String)> = entries(&core)
            .into_iter()
            .map(|e| (e.op, e.task_id))
            .collect();
        assert_eq!(
            ops,
            [
                ("update".into(), "t0".into()),
                ("complete".into(), "t1".into()),
                ("remove".into(), "t0".into()),
            ],
            "queued in order"
        );
        assert!(done["entryId"].is_string() && gone["entryId"].is_string());

        read(&core, 60, T + 60, Err(AskError::Timeout));
        assert!(op(&core, json!({"id": "t0"})).await.is_err());
        assert!(op(&core, json!({"id": "t0", "text": "b"})).await.is_err());
        assert_eq!(entries(&core).len(), 3, "an unreadable list queues nothing");
    }

    #[tokio::test]
    async fn withdraw_only_while_pending() {
        let dir = tempfile::tempdir().unwrap();
        let core = setup(dir.path());
        let a = op(&core, json!({"id": "t0", "text": "a"})).await.unwrap();
        let entry_id = a["entryId"].as_str().unwrap().to_string();
        op(&core, json!({"id": "t0", "withdraw": entry_id}))
            .await
            .unwrap();
        assert!(entries(&core).is_empty());
        assert!(
            op(&core, json!({"id": "t0", "withdraw": entry_id}))
                .await
                .is_err(),
            "a withdrawn entry is gone"
        );

        let b = op(&core, json!({"id": "t0", "text": "b"})).await.unwrap();
        let mut sent = entries(&core).remove(0);
        sent.state = "sent".into();
        core.repo()
            .unwrap()
            .put_bookkeeping(&[store::entry_row(&sent)], &[])
            .unwrap();
        assert!(op(&core, json!({"id": "t0", "withdraw": b["entryId"]}))
            .await
            .is_err());
        assert_eq!(entries(&core), [sent.clone()], "a sent entry stays");

        let c = op(&core, json!({"id": "t0", "text": "c"})).await.unwrap();
        assert_ne!(
            c["entryId"], b["entryId"],
            "a sent entry is never rewritten"
        );
        assert_eq!(entries(&core)[0], sent);
    }

    #[tokio::test]
    async fn a_done_task_stays_in_done_until_reopened_in_the_provider() {
        let dir = tempfile::tempdir().unwrap();
        let core = setup(dir.path());
        op(&core, json!({"id": "t0", "status": "done"}))
            .await
            .unwrap();
        for change in [
            json!({"id": "t0", "status": "todo"}),
            json!({"id": "t0", "status": "doing"}),
            json!({"id": "t0", "text": "edited"}),
            json!({"id": "t0", "due": "2027-01-01"}),
        ] {
            let e = op(&core, change.clone()).await.unwrap_err();
            assert!(
                e.message.contains("Reopen it there"),
                "{change}: {}",
                e.message
            );
        }
        assert_eq!(entries(&core).len(), 1, "only the completion is queued");
        // Removing it is still allowed.
        op(&core, json!({"id": "t0", "remove": true}))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_change_the_provider_cannot_make_is_refused_and_not_shown() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        );
        core.set_plugin_caller(Fake::new(PLUGIN));
        {
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.meetings.task_list = "provider".into();
            r.settings_update(&s).unwrap();
        }
        read(&core, 0, T, Ok(items(2)));
        for change in [
            json!({"id": "t0", "status": "done"}),
            json!({"id": "t0", "remove": true}),
            json!({"id": "t0", "text": "edited"}),
        ] {
            let e = op(&core, change.clone()).await.unwrap_err();
            assert!(
                e.message.contains("doesn't let Connect"),
                "{change}: {}",
                e.message
            );
        }
        assert!(entries(&core).is_empty());
        assert!(!core.provider_task_done("t0"));
        // A move between open columns is Connect's own and still allowed.
        op(&core, json!({"id": "t0", "status": "doing"}))
            .await
            .unwrap();
    }
}
