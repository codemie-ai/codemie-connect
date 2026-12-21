//! The sync round (todoist-tasks-provider-sync): pushes the queued entries in order, then reads
//! the provider's list once.
//!
//! [`Core::provider_round`] starts a round under the read's `seq` and `in_flight`; the round
//! ends with [`Core::provider_round_end`] (its read and the push's failure, if any). A push ask
//! is not cut at the read's deadline, so `in_flight` stays set until it resolves and no second
//! round sends the same entry.
use super::derive;
use super::problems::{classify, Problem};
use super::store::{self, entry_row, Entry, KIND};
use crate::workspace::models::{now, Result};
use crate::workspace::plugin_data::{AskError, PluginCaller};
use crate::workspace::repository::Repository;
use crate::workspace::task_provider::DEADLINE;
use crate::workspace::Core;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;

/// The most entries one round sends.
const PUSH_MAX: usize = 50;

/// Whether `plugin` has changes the provider offers (`ops`) waiting to be sent: queued entries,
/// derived creates or linked-copy edits. A round runs for them; the others are held.
pub(crate) fn push_waiting(r: &Repository, plugin: &str, ops: &[String]) -> Result<bool> {
    Ok(store::entries(r, plugin)?
        .iter()
        .any(|e| ops.contains(&e.op))
        || derive::waiting(r, plugin, ops)?)
}

/// Runs round `seq` for `plugin`: the push, then one `list`, read even when the push failed so
/// one failing change does not stop the provider's list from coming in.
pub(crate) async fn run_round(core: Arc<Core>, seq: u64, plugin: String) {
    run_round_at(core, seq, plugin, now).await;
}

pub(super) async fn run_round_at<F>(core: Arc<Core>, seq: u64, plugin: String, clock: F)
where
    F: Fn() -> i64 + Send,
{
    let Some(caller) = core.plugin_caller.get().cloned() else {
        core.provider_answer(seq, Err(AskError::NotLoaded), clock());
        return;
    };
    // The derived creates and linked-copy edits go first, then the stored entries.
    let pushed = match derive::push(&core, caller.as_ref(), seq, &plugin, PUSH_MAX).await {
        Ok(n) => push_entries(&core, caller.as_ref(), seq, &plugin, PUSH_MAX - n).await,
        Err(p) => Err(p),
    };
    let ask = caller.ask_tasks(
        &plugin,
        "list",
        core.provider_list_args(),
        Instant::now() + DEADLINE,
    );
    // The host may run a started call past its deadline: the read ends at it anyway.
    let answer = tokio::time::timeout(DEADLINE, ask)
        .await
        .unwrap_or(Err(AskError::Timeout));
    core.provider_round_end(seq, pushed.err(), answer, clock());
    derive::confirm(&core, &plugin);
}

/// A repository failure while pushing: the round stops and tries again later.
pub(super) fn retry<E>(_: E) -> Problem {
    log::warn!("tasks: the sync's queued changes could not be read or saved");
    Problem::Retry
}

/// What an entry asks: the task id, the changed fields (an empty `due` clears it) and the
/// entry id as `requestId`.
fn ask_args(e: &Entry) -> Value {
    let mut args = json!({"id": e.task_id, "requestId": e.id});
    if let Some(text) = &e.fields.text {
        args["text"] = json!(text);
    }
    if let Some(due) = &e.fields.due {
        args["due"] = json!(due);
    }
    args
}

/// The entry `id` as stored now, written back as `sent` in the same repository hold, so an
/// edit queued meanwhile is in it or goes to a new entry. `None` when it is gone.
fn mark_sent(core: &Core, plugin: &str, id: &str) -> std::result::Result<Option<Entry>, Problem> {
    let mut r = core.repo().map_err(retry)?;
    let Some(mut e) = store::entries(&r, plugin)
        .map_err(retry)?
        .into_iter()
        .find(|e| e.id == id)
    else {
        return Ok(None);
    };
    e.state = "sent".into();
    r.put_bookkeeping(&[entry_row(&e)], &[]).map_err(retry)?;
    Ok(Some(e))
}

/// Deletes the entry by its id, never by writing back a copy taken before an await.
fn delete(core: &Core, plugin: &str, id: &str) -> std::result::Result<(), Problem> {
    let mut r = core.repo().map_err(retry)?;
    r.put_bookkeeping(&[], &[(KIND, &format!("e:{plugin}:{id}"))])
        .map_err(retry)
}

/// Sends up to `limit` entries the provider offers, in order, each marked `sent` first; one whose
/// op it does not offer is held (spec B8). An answered, refused or provider-gone entry is
/// deleted, as is one failing at the plugin for the `TRIES_MAX`th time; any other failure ends
/// the push with the entry kept.
async fn push_entries(
    core: &Core,
    caller: &dyn PluginCaller,
    seq: u64,
    plugin: &str,
    limit: usize,
) -> std::result::Result<(), Problem> {
    if !core.provider_may_push(seq, plugin) {
        return Ok(());
    }
    let ids: Vec<String> = {
        let r = core.repo().map_err(retry)?;
        let queued = store::entries(&r, plugin).map_err(retry)?;
        queued
            .into_iter()
            .filter(|e| core.provider_offers(&e.op))
            .take(limit)
            .map(|e| e.id)
            .collect()
    };
    for id in ids {
        if !core.provider_may_push(seq, plugin) {
            break;
        }
        let Some(entry) = mark_sent(core, plugin, &id)? else {
            continue;
        };
        let ask = caller.ask_tasks(
            plugin,
            &entry.op,
            ask_args(&entry),
            Instant::now() + DEADLINE,
        );
        let key = format!("e:{plugin}:{id}");
        match ask.await.map_err(|e| classify(&e)) {
            Ok(_) => {
                core.provider_pushed(&entry);
                derive::mirror_pushed(core, plugin, &entry);
            }
            // Gone: its task stays hidden until the next good read (spec B4).
            Err(Problem::Gone) => core.provider_pushed(&entry),
            Err(Problem::Refused(_)) => core.provider_refused(seq, &entry),
            Err(Problem::Failed) if core.provider_gave_up(seq, &key, &entry) => {}
            Err(p) => return Err(p),
        }
        core.provider_tried(&key);
        delete(core, plugin, &id)?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests {
    use super::run_round_at;
    use crate::workspace::ai::tests::{mutation, ready};
    use crate::workspace::models::Operation;
    use crate::workspace::plugin_data::{AskError, PluginCaller};
    use crate::workspace::task_provider::tests::items;
    use crate::workspace::task_sync::problems::Problem;
    use crate::workspace::task_sync::store::{self, Entry};
    use crate::workspace::{test_core, Core};
    use futures_util::future::BoxFuture;
    use serde_json::{json, Value};
    use std::collections::{HashMap, VecDeque};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;
    use tokio::sync::oneshot;

    pub(in crate::workspace::task_sync) const S: i64 = 1_800_000_000;
    pub(in crate::workspace::task_sync) const PLUGIN: &str = "todo";

    pub(in crate::workspace::task_sync) type Answer = Result<Value, AskError>;

    enum Reply {
        Now(Answer),
        Late(oneshot::Receiver<Answer>),
    }

    /// A task provider answering each op from its own queue: `list` answers three items and
    /// any other op `{}` once its queue is empty.
    #[derive(Default)]
    pub(in crate::workspace::task_sync) struct Script {
        replies: Mutex<HashMap<String, VecDeque<Reply>>>,
        asks: Mutex<Vec<(String, Value)>>,
        /// The ops it registers, when not all five.
        offered: Mutex<Option<Vec<String>>>,
    }

    impl Script {
        pub(in crate::workspace::task_sync) fn answer(&self, op: &str, a: Answer) {
            let mut r = self.replies.lock().unwrap();
            r.entry(op.into()).or_default().push_back(Reply::Now(a));
        }

        /// The next `op` answers when the sender is used.
        pub(in crate::workspace::task_sync) fn late(&self, op: &str) -> oneshot::Sender<Answer> {
            let (tx, rx) = oneshot::channel();
            let mut r = self.replies.lock().unwrap();
            r.entry(op.into()).or_default().push_back(Reply::Late(rx));
            tx
        }

        pub(in crate::workspace::task_sync) fn asks(&self) -> Vec<(String, Value)> {
            self.asks.lock().unwrap().clone()
        }

        pub(in crate::workspace::task_sync) fn ops(&self) -> Vec<String> {
            self.asks().into_iter().map(|(op, _)| op).collect()
        }

        pub(in crate::workspace::task_sync) fn clear(&self) {
            self.asks.lock().unwrap().clear();
        }

        /// Registers only `ops` from now on.
        pub(in crate::workspace::task_sync) fn offer(&self, ops: &[&str]) {
            *self.offered.lock().unwrap() = Some(ops.iter().map(|o| o.to_string()).collect());
        }
    }

    impl PluginCaller for Script {
        fn call_plugin(
            &self,
            _plugin: &str,
            _command: &str,
            _args: Value,
        ) -> BoxFuture<'static, Result<Value, String>> {
            Box::pin(async { Err("no".to_string()) })
        }

        fn task_provider(&self) -> Option<(String, Vec<String>)> {
            let ops = ["list", "create", "update", "complete", "remove"];
            let offered = self.offered.lock().unwrap().clone();
            Some((
                PLUGIN.into(),
                offered.unwrap_or_else(|| ops.map(String::from).to_vec()),
            ))
        }

        fn ask_tasks(
            &self,
            _plugin: &str,
            op: &str,
            args: Value,
            _deadline: Instant,
        ) -> BoxFuture<'static, Result<Value, AskError>> {
            self.asks.lock().unwrap().push((op.into(), args.clone()));
            let next = self
                .replies
                .lock()
                .unwrap()
                .get_mut(op)
                .and_then(VecDeque::pop_front);
            let fallback = match op {
                "list" => items(3),
                "create" => {
                    json!({"id": format!("p-{}", args["key"].as_str().unwrap_or_default())})
                }
                _ => json!({}),
            };
            match next {
                None => Box::pin(async move { Ok(fallback) }),
                Some(Reply::Now(a)) => Box::pin(async move { a }),
                Some(Reply::Late(rx)) => {
                    Box::pin(async move { rx.await.unwrap_or(Err(AskError::Timeout)) })
                }
            }
        }
    }

    /// Starts a round at `ticks` and runs it to its end with the clock at `now`.
    pub(in crate::workspace::task_sync) async fn round(core: &Arc<Core>, ticks: u64, now: i64) {
        let (seq, plugin) = core.provider_round(ticks, now).expect("a round starts");
        run_round_at(core.clone(), seq, plugin, move || now).await;
    }

    /// A core whose task list is the provider's, read once as `t0`, `t1` and `t2`.
    pub(in crate::workspace::task_sync) async fn setup(
        dir: &std::path::Path,
    ) -> (Arc<Core>, Arc<Script>) {
        let core = test_core(
            dir,
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            ready(),
        );
        let script = Arc::new(Script::default());
        core.set_plugin_caller(script.clone());
        {
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.meetings.task_list = "provider".into();
            r.settings_update(&s).unwrap();
        }
        round(&core, 0, S - 1000).await;
        assert!(core.provider_owns("t2"));
        script.clear();
        (core, script)
    }

    /// Queues a text change on each of the first `n` tasks, oldest first; the entry ids.
    async fn queue(core: &Arc<Core>, n: usize) -> Vec<String> {
        let mut ids = Vec::new();
        for i in 0..n {
            ids.push(edit(core, &format!("t{i}"), &format!("New {i}")).await);
        }
        ids
    }

    pub(in crate::workspace::task_sync) async fn edit(
        core: &Arc<Core>,
        id: &str,
        text: &str,
    ) -> String {
        let req = mutation(
            core,
            Operation::ProviderTask,
            json!({"id": id, "text": text}),
        );
        let a = core.request(req).await.unwrap();
        a["entryId"].as_str().unwrap().to_string()
    }

    fn entries(core: &Core) -> Vec<Entry> {
        store::entries(&core.repo().unwrap(), PLUGIN).unwrap()
    }

    fn entry_ids(core: &Core) -> Vec<String> {
        entries(core).into_iter().map(|e| e.id).collect()
    }

    pub(in crate::workspace::task_sync) fn error(msg: &str) -> Answer {
        Err(AskError::Error(msg.into()))
    }

    /// Waits until the script has seen `n` asks.
    pub(in crate::workspace::task_sync) async fn asked(script: &Script, n: usize) {
        for _ in 0..1000 {
            if script.asks().len() >= n {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        panic!("{n} asks never came: {:?}", script.ops());
    }

    #[tokio::test]
    async fn list_asks_for_the_tasks_done_in_the_archive_days() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        queue(&core, 1).await;
        round(&core, 1, S).await;
        let asks = script.asks();
        let (_, args) = asks.iter().find(|(op, _)| op == "list").expect("a list");
        assert_eq!(
            args,
            &json!({"doneDays": 14}),
            "the archive's default 14 days"
        );
    }

    #[tokio::test]
    async fn retryable_failure_ends_push_and_backs_off() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let ids = queue(&core, 3).await;

        script.answer("update", error("plugin_error: offline: no network"));
        round(&core, 1, S).await;
        assert_eq!(
            script.ops(),
            ["update", "list"],
            "the push ends at the failure, the list is still read"
        );
        assert_eq!(entry_ids(&core), ids, "all three entries kept");
        let sync = core.provider_sync();
        assert_eq!(sync.not_before, S + 30);
        assert_eq!(sync.problem, Some(Problem::Offline));
        assert_eq!(core.provider_round(2, S + 29), None, "backing off");

        script.clear();
        script.answer("update", Err(AskError::Timeout));
        round(&core, 3, S + 30).await;
        assert_eq!(script.ops(), ["update", "list"]);
        assert_eq!(core.provider_sync().not_before, S + 30 + 60, "doubled");
        assert_eq!(entry_ids(&core), ids);

        script.clear();
        round(&core, 4, S + 90).await;
        assert_eq!(script.ops(), ["update", "update", "update", "list"]);
        let asks = script.asks();
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(
                asks[i].1,
                json!({"id": format!("t{i}"), "text": format!("New {i}"), "requestId": id}),
                "sent in order, each with its entry id as requestId"
            );
        }
        assert!(entries(&core).is_empty());
        let sync = core.provider_sync();
        assert_eq!(sync.backoff, 0, "a good round resets the backoff");
        assert_eq!(sync.problem, None);

        script.clear();
        queue(&core, 1).await;
        script.answer("update", error("plugin_error: boom"));
        round(&core, 5, S + 100).await;
        assert_eq!(
            core.provider_sync().not_before,
            S + 130,
            "starts at 30 again"
        );
    }

    #[tokio::test]
    async fn edit_during_push_survives() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let first = queue(&core, 1).await;
        let tx = script.late("update");
        script.answer("list", Err(AskError::Timeout));
        let (seq, plugin) = core.provider_round(1, S).expect("a round starts");
        let task = tokio::spawn(run_round_at(core.clone(), seq, plugin, move || S));
        asked(&script, 1).await;

        let second = edit(&core, "t0", "Later").await;
        assert_ne!(second, first[0], "a sent entry takes no more edits");
        tx.send(Ok(json!({}))).unwrap();
        task.await.unwrap();

        assert_eq!(script.ops(), ["update", "list"]);
        let left = entries(&core);
        assert_eq!(left.len(), 1, "only the answered entry is deleted");
        assert_eq!(left[0].id, second);
        assert_eq!(left[0].fields.text.as_deref(), Some("Later"));
        assert_eq!(left[0].state, "pending");
        let answered: Vec<String> = core
            .provider_sync()
            .answered
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(answered, first, "overlaid until a read is applied");
    }

    #[tokio::test]
    async fn host_not_found_keeps_entry() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let ids = queue(&core, 1).await;
        let mut now = S;
        for (tick, failure) in [
            error("not_found: todo has stopped"),
            error("not_found: nothing provides “tasks:update”"),
            error("not_found: \"todo\" isn't on in Connect"),
            Err(AskError::NotLoaded),
            error("not_found: todo has stopped"),
            Err(AskError::Timeout),
        ]
        .into_iter()
        .enumerate()
        {
            script.clear();
            script.answer("update", failure);
            round(&core, tick as u64 + 1, now).await;
            assert_eq!(script.ops(), ["update", "list"], "case {tick}");
            assert_eq!(entry_ids(&core), ids, "case {tick}: the entry is kept");
            let sync = core.provider_sync();
            assert!(sync.not_before > now, "case {tick}: backs off");
            now = sync.not_before;
        }
    }

    #[tokio::test]
    async fn refused_drops_one_and_sends_rest() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        queue(&core, 3).await;
        script.answer("update", Ok(json!({})));
        script.answer("update", error("plugin_error: refused: no such project"));
        round(&core, 1, S).await;
        assert_eq!(script.ops(), ["update", "update", "update", "list"]);
        assert!(entries(&core).is_empty());
        let sync = core.provider_sync();
        assert_eq!(sync.refused.as_deref(), Some("Task 1"), "the task's text");
        assert_eq!(sync.backoff, 0);

        round(&core, 60, S + 60).await;
        assert_eq!(
            core.provider_sync().refused,
            None,
            "shown until the next good sync"
        );
    }

    #[tokio::test]
    async fn provider_not_found_drops_entry() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        queue(&core, 1).await;
        script.answer("update", error("plugin_error: not_found: no such task"));
        round(&core, 1, S).await;
        assert_eq!(script.ops(), ["update", "list"]);
        assert!(
            entries(&core).is_empty(),
            "a provider-coded not_found drops it"
        );
        assert_eq!(core.provider_sync().refused, None);
    }

    #[tokio::test]
    async fn dropped_complete_stays_hidden_until_a_good_read() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let req = mutation(
            &core,
            Operation::ProviderTask,
            json!({"id": "t0", "status": "done"}),
        );
        let id = core.request(req).await.unwrap()["entryId"]
            .as_str()
            .unwrap()
            .to_string();
        script.answer("complete", error("plugin_error: not_found: gone"));
        script.answer("list", error("plugin_error: offline: no network"));
        round(&core, 1, S).await;
        assert_eq!(script.ops(), ["complete", "list"]);
        assert!(entries(&core).is_empty());
        let answered: Vec<String> = core
            .provider_sync()
            .answered
            .into_iter()
            .map(|e| e.id)
            .collect();
        assert_eq!(answered, [id], "kept hidden until the next good read");
    }

    #[tokio::test]
    async fn failing_change_skipped_after_five_tries() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let ids = queue(&core, 2).await;
        let mut now = S;
        for tick in 1..=4 {
            script.clear();
            script.answer("update", error("plugin_error: boom"));
            round(&core, tick, now).await;
            assert_eq!(
                script.ops(),
                ["update", "list"],
                "try {tick}: the list is still read"
            );
            assert_eq!(entry_ids(&core), ids, "try {tick}: kept");
            now = core.provider_sync().not_before;
        }
        script.clear();
        script.answer("update", error("plugin_error: boom"));
        round(&core, 5, now).await;
        assert_eq!(
            script.ops(),
            ["update", "update", "list"],
            "the fifth failure skips past it"
        );
        assert!(entries(&core).is_empty());
        assert_eq!(core.provider_view()["skipped"], json!({"text": "Task 0"}));
    }

    #[tokio::test]
    async fn op_the_provider_lacks_is_held_as_pending() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let ids = queue(&core, 1).await;
        script.offer(&["list", "create", "complete", "remove"]);
        assert_eq!(
            core.provider_round(1, S),
            None,
            "a held change starts no round"
        );
        round(&core, 60, S + 60).await;
        assert_eq!(script.ops(), ["list"], "never asked");
        assert_eq!(entry_ids(&core), ids, "kept");
        assert_eq!(core.provider_sync().problem, None);
        assert_eq!(core.provider_view()["pending"], 1);
    }

    #[tokio::test]
    async fn settings_save_clears_token_hold() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        queue(&core, 1).await;
        script.answer("update", error("plugin_error: needs_token: Add a token"));
        script.answer("list", error("plugin_error: needs_token: Add a token"));
        round(&core, 1, S).await;
        assert!(core.provider_sync().token_hold);
        let req = mutation(
            &core,
            Operation::SettingsUpdate,
            json!({"meetings": {"taskList": "provider"}}),
        );
        core.request(req).await.unwrap();
        assert!(
            !core.provider_sync().token_hold,
            "a settings save clears it"
        );

        script.clear();
        let now = core.provider_sync().not_before;
        round(&core, 2, now).await;
        assert_eq!(script.ops(), ["update", "list"]);
        assert!(entries(&core).is_empty());
    }

    #[tokio::test]
    async fn no_round_while_push_in_flight() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        queue(&core, 1).await;
        let tx = script.late("update");
        let (seq, plugin) = core.provider_round(1, S).expect("a round starts");
        let task = tokio::spawn(run_round_at(core.clone(), seq, plugin, move || S));
        asked(&script, 1).await;

        for (ticks, now) in [(2, S + 1), (60, S + 11), (120, S + 600)] {
            assert_eq!(
                core.provider_round(ticks, now),
                None,
                "no round while the push awaits, past the 10 s deadline too"
            );
        }
        tx.send(Ok(json!({}))).unwrap();
        task.await.unwrap();
        assert_eq!(script.ops(), ["update", "list"]);
        assert!(
            core.provider_round(121, S + 601).is_some(),
            "the read owed while in flight starts"
        );
    }

    #[tokio::test]
    async fn token_holds_pushes_until_a_good_read() {
        let dir = tempfile::tempdir().unwrap();
        let (core, script) = setup(dir.path()).await;
        let ids = queue(&core, 1).await;
        script.answer("update", error("plugin_error: needs_token: Add a token"));
        round(&core, 1, S).await;
        let sync = core.provider_sync();
        assert!(sync.token_hold);
        assert_eq!(sync.problem, Some(Problem::Token("Add a token".into())));
        assert_eq!(
            core.provider_round(2, S + 31),
            None,
            "held entries start no round"
        );

        script.clear();
        round(&core, 60, S + 60).await;
        assert_eq!(
            script.ops(),
            ["list"],
            "the read still runs, the push waits"
        );
        assert!(!core.provider_sync().token_hold, "a good read clears it");
        assert_eq!(entry_ids(&core), ids);

        script.clear();
        round(&core, 61, S + 61).await;
        assert_eq!(script.ops(), ["update", "list"]);
        assert!(entries(&core).is_empty());
    }
}
