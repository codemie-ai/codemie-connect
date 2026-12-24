//! Match by meaning (spec `2026-12-21-flow-blocks-relevance` Design 2): a message that passed a
//! flow's other filters waits in the flow's pending set (reason `meaning`) until the
//! `meaning_judge` job has judged it in a batch with the cheapest model. Each judgment is kept
//! as one `meaning_result` record keyed (flow, meaning version, source), so a message is
//! judged once per flow and meaning version; the next sync round releases or drops it.

use super::engine::{load_automations, load_state, save_state, STATE_LOCK};
use super::rules::{
    trigger_fires, Automation, ChannelSelector, EventBatch, Meaning, MeaningHour, MeaningRetry,
    MessageIn, Pending, PendingReason, State,
};
use crate::ai::command::RunSpec;
use crate::ai::stream::{AiError, ErrorClass, RunOutcome};
use crate::workspace::models::*;
use crate::workspace::twin::triage::{judge_batch, MEANING_BATCH_MAX_ITEMS};
use crate::workspace::{new_job, repository::Repository, Core};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::Duration;

const PERSONAL: &str = "personal";
/// The background job that judges the waiting meaning matches after a sync round.
pub const JOB_MEANING_JUDGE: &str = "meaning_judge";
/// The one record a meaning match keeps: one judgment, keyed (flow, meaning version, source).
pub const KIND: &str = "meaning_result";
/// Judgments (one flow and one message each) made in one clock hour, across every flow.
pub const HOURLY_CAP: usize = 100;
/// How long one batch may take.
pub const BATCH_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a flow waits after its 1st, 2nd and 3rd (and later) failed batch in a row.
const BACKOFF_SECS: [i64; 3] = [60, 300, 900];

/// The meaning version: a stable hash of the description and its examples, so any other edit
/// of the flow keeps it, and a waiting entry or a cached judgment of another version is stale.
pub fn version(m: &Meaning) -> String {
    let mut h = Sha256::new();
    h.update(m.description.as_bytes());
    for e in &m.examples {
        h.update([0x1f]);
        h.update(e.as_bytes());
    }
    format!("{:x}", h.finalize())[..16].to_string()
}

/// The flow's current meaning version; `None` when it does not match by meaning.
pub fn current_version(a: &Automation) -> Option<String> {
    a.meaning.as_ref().map(version)
}

/// Puts each new message that passes a meaning flow's other filters into that flow's pending
/// set (reason `Meaning`), instead of letting it run or open a tracked item. A message a
/// judgment released for the flow, and one already pending for it, are left alone.
pub fn enter_waiting(flows: &[Automation], batch: &EventBatch<'_>, state: &mut State, now: i64) {
    let empty = HashSet::new();
    let critical = batch.critical_ids.unwrap_or(&empty);
    for a in flows.iter().filter(|a| a.enabled) {
        let Some(v) = current_version(a) else {
            continue;
        };
        let selector = ChannelSelector::from_trigger(&a.trigger);
        for m in batch.new_messages {
            if batch.released_for(&a.id, &m.id)
                || state.pending_of(&a.id, &m.id).is_some()
                || !batch.offers(&a.id, &m.id)
                || !trigger_fires(a, &selector, batch, critical, m)
            {
                continue;
            }
            state
                .pending
                .entry(a.id.clone())
                .or_default()
                .push(Pending {
                    source_id: m.id.clone(),
                    reason: PendingReason::Meaning,
                    since: now,
                    version: Some(v.clone()),
                    conversation: m.conversation.clone(),
                });
        }
    }
}

/// One call of the judge: messages of one flow, judged against one meaning version.
#[derive(Debug, Clone, PartialEq)]
pub struct Batch {
    pub flow: String,
    pub version: String,
    pub sources: Vec<String>,
}

/// How many items a flow's next batch takes: 20, halved from the second failure in a row on.
fn batch_size(retry: Option<&MeaningRetry>) -> usize {
    match retry.map_or(0, |r| r.failures) {
        0 | 1 => MEANING_BATCH_MAX_ITEMS,
        n => (MEANING_BATCH_MAX_ITEMS >> (n - 1).min(8)).max(1),
    }
}

/// Whether a flow's backoff after a failed batch is over at `now`.
fn retry_due(retry: Option<&MeaningRetry>, now: i64) -> bool {
    retry.is_none_or(|r| {
        let i = (r.failures.max(1) as usize - 1).min(BACKOFF_SECS.len() - 1);
        now - r.at >= BACKOFF_SECS[i]
    })
}

/// The batches to judge now: the waiting `Meaning` entries of enabled flows at their current
/// version that are not judged yet (`judged(flow, version, source)`), oldest first, at most
/// `remaining` judgments in all, each flow's in batches of its size and only once its backoff
/// is over.
pub fn plan(
    state: &State,
    flows: &[Automation],
    judged: &dyn Fn(&str, &str, &str) -> bool,
    remaining: usize,
    now: i64,
) -> Vec<Batch> {
    let mut left = remaining;
    let mut out = Vec::new();
    for (flow, entries) in &state.pending {
        let Some(v) = flows
            .iter()
            .find(|a| &a.id == flow && a.enabled)
            .and_then(current_version)
        else {
            continue;
        };
        let retry = state.meaning_retry.get(flow);
        if !retry_due(retry, now) {
            continue;
        }
        let mut waiting: Vec<&Pending> = entries
            .iter()
            .filter(|p| p.reason == PendingReason::Meaning && p.version.as_ref() == Some(&v))
            .filter(|p| !judged(flow, &v, &p.source_id))
            .collect();
        waiting.sort_by(|a, b| (a.since, &a.source_id).cmp(&(b.since, &b.source_id)));
        for chunk in waiting.chunks(batch_size(retry)) {
            if left == 0 {
                return out;
            }
            let take = chunk.len().min(left);
            left -= take;
            out.push(Batch {
                flow: flow.clone(),
                version: v.clone(),
                sources: chunk[..take].iter().map(|p| p.source_id.clone()).collect(),
            });
        }
    }
    out
}

/// A batch of flow `flow` failed at `now`: nothing is cached or counted; the next one waits.
pub fn note_failure(state: &mut State, flow: &str, now: i64) {
    let r = state
        .meaning_retry
        .entry(flow.into())
        .or_insert(MeaningRetry {
            failures: 0,
            at: now,
        });
    r.failures += 1;
    r.at = now;
}

/// A batch of flow `flow` was judged: its backoff ends.
pub fn note_success(state: &mut State, flow: &str) {
    state.meaning_retry.remove(flow);
}

/// The start of the clock hour `now` is in.
pub fn hour_start(now: i64) -> i64 {
    now - now.rem_euclid(3600)
}

/// The record id of one judgment.
pub fn result_id(flow: &str, version: &str, source: &str) -> String {
    format!("{flow}:{version}:{source}")
}

/// `(flow, version, source)` of a judgment's record id. A flow id and a source id may both hold
/// `:`, so the flow ends at the first `:` followed by a 16-hex version and another `:`.
fn parse_id(id: &str) -> Option<(&str, &str, &str)> {
    let b = id.as_bytes();
    id.match_indices(':').find_map(|(i, _)| {
        let v = id.get(i + 1..i + 17)?;
        (v.bytes().all(|c| c.is_ascii_hexdigit()) && b.get(i + 17) == Some(&b':'))
            .then(|| (&id[..i], v, &id[i + 18..]))
    })
}

/// What a judgment record holds.
pub fn result_data(relevant: bool, reason: &str, at: i64) -> Value {
    json!({"relevant": relevant, "reason": reason, "at": at})
}

fn results(r: &Repository, conn: &str) -> Result<Vec<Record>> {
    Ok(r.records_of_kind(KIND)?
        .into_iter()
        .filter(|rec| rec.connection_id.as_deref() == Some(conn))
        .collect())
}

/// How many judgments account `conn` made in the clock hour of `now`: the hour's count in
/// `state` ([`note_judged`]), which pruning a judgment does not lower, or the hour's records when
/// more (a State saved before the count). A failed batch writes none, so it is not counted.
pub fn hour_use(r: &Repository, state: &State, conn: &str, now: i64) -> usize {
    let from = hour_start(now);
    let records = results(r, conn).map_or(0, |rs| {
        rs.iter()
            .filter(|rec| rec.data["at"].as_i64().is_some_and(|at| at >= from))
            .count()
    });
    let counted = state
        .meaning_hour
        .filter(|h| h.hour == from)
        .map_or(0, |h| h.used);
    records.max(counted)
}

/// `n` judgments were made at `now`: this hour's count grows (a new hour starts it again).
pub fn note_judged(state: &mut State, n: usize, now: i64) {
    let hour = hour_start(now);
    let used = state
        .meaning_hour
        .filter(|h| h.hour == hour)
        .map_or(0, |h| h.used);
    state.meaning_hour = Some(MeaningHour {
        hour,
        used: used + n,
    });
}

/// This hour's judgments for Settings, `None` when there are none (or no account).
pub fn shown_use(r: &Repository, now: i64) -> Option<MeaningUse> {
    let conn = r.settings().ok()?.active_connection?;
    let state = load_state(r, &r.jobs().ok()?);
    let used = hour_use(r, &state, &conn, now);
    (used > 0).then_some(MeaningUse {
        used,
        cap: HOURLY_CAP,
    })
}

/// The cached judgments of account `conn` at each flow's current meaning version, as
/// `(flow, source) -> relevant`: what a sync round releases or drops.
pub fn judgments(r: &Repository, conn: &str) -> Result<HashMap<(String, String), bool>> {
    let versions: HashMap<String, String> = load_automations(r)?
        .into_iter()
        .filter_map(|(_, a)| current_version(&a).map(|v| (a.id, v)))
        .collect();
    let mut out = HashMap::new();
    for rec in results(r, conn)? {
        let Some((flow, v, source)) = parse_id(&rec.id) else {
            continue;
        };
        if versions.get(flow).is_some_and(|cur| cur == v) {
            if let Some(yes) = rec.data["relevant"].as_bool() {
                out.insert((flow.to_string(), source.to_string()), yes);
            }
        }
    }
    Ok(out)
}

/// Drops the judgments whose message left the cache (`cached`), without a revision bump.
pub fn prune_results(r: &mut Repository, conn: &str, cached: &HashSet<String>) -> Result<()> {
    for rec in results(r, conn)? {
        if parse_id(&rec.id).is_none_or(|(_, _, source)| !cached.contains(source)) {
            r.delete_record_unversioned(KIND, &rec.id, conn, PERSONAL)?;
        }
    }
    Ok(())
}

/// After a sync round (under the state lock): queues one judge job when something waits that
/// may be judged now and no judge job is queued or running.
pub fn queue_if_due(r: &mut Repository, state: &State, conn: &str) -> Result<()> {
    if !state
        .pending
        .values()
        .flatten()
        .any(|p| p.reason == PendingReason::Meaning)
    {
        return Ok(());
    }
    let jobs = r.jobs()?;
    if jobs
        .iter()
        .any(|j| j.kind == JOB_MEANING_JUDGE && matches!(j.state.as_str(), "queued" | "running"))
    {
        return Ok(());
    }
    let flows: Vec<Automation> = load_automations(r)?.into_iter().map(|(_, a)| a).collect();
    let cached: HashSet<String> = results(r, conn)?.into_iter().map(|rec| rec.id).collect();
    let remaining = HOURLY_CAP.saturating_sub(hour_use(r, state, conn, now()));
    let due = plan(
        state,
        &flows,
        &|f, v, s| cached.contains(&result_id(f, v, s)),
        remaining,
        now(),
    );
    if due.is_empty() {
        return Ok(());
    }
    r.prune_finished_jobs(&[JOB_MEANING_JUDGE], now() - 3600)?;
    let policy = r.policy(Some(PERSONAL), None)?;
    r.enqueue(&new_job(
        JOB_MEANING_JUDGE,
        format!("{JOB_MEANING_JUDGE}:{}", crate::workspace::id()),
        Some(PERSONAL.into()),
        None,
        now(),
        policy,
        json!({"title": "Match by meaning"}),
    ))
}

/// The text the judge reads for message `source`: its subject and its stored full text, or
/// its preview (the judge cuts each item to 2,000 characters).
fn item_text(r: &Repository, conn: &str, source: &str) -> Option<String> {
    let rec = r.record("message", source, Some(conn), None).ok()?;
    let m = MessageIn::from_record(&rec);
    let text = crate::workspace::message_text::stored(r, &rec)
        .map(|t| crate::workspace::message_text::for_ai(&t))
        .unwrap_or(m.text);
    Some(format!("{}\n{}", m.title, text))
}

impl Core {
    /// The `meaning_judge` job: judges the waiting meaning matches the plan allows now, one
    /// tool-free batch per flow and size, and keeps each verdict as a `meaning_result`. A failed
    /// batch caches and counts nothing and notes the flow's backoff; the next sync round
    /// releases the matches and drops the rest.
    pub(in crate::workspace) async fn run_meaning_judge(&self, job: &Job) -> Result<String> {
        let (conn, flows, batches, texts) = {
            let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let r = self.repo()?;
            let Some(conn) = r
                .settings()?
                .active_connection
                .filter(|id| r.connection(id).is_ok_and(|c| c.status == "connected"))
            else {
                return Ok("Nothing to judge".into());
            };
            let state = load_state(&r, &r.jobs()?);
            let flows: Vec<Automation> =
                load_automations(&r)?.into_iter().map(|(_, a)| a).collect();
            let cached: HashSet<String> =
                results(&r, &conn)?.into_iter().map(|rec| rec.id).collect();
            let remaining = HOURLY_CAP.saturating_sub(hour_use(&r, &state, &conn, now()));
            let batches = plan(
                &state,
                &flows,
                &|f, v, s| cached.contains(&result_id(f, v, s)),
                remaining,
                now(),
            );
            let texts: HashMap<String, String> = batches
                .iter()
                .flat_map(|b| &b.sources)
                .filter_map(|s| Some((s.clone(), item_text(&r, &conn, s)?)))
                .collect();
            (conn, flows, batches, texts)
        };
        if batches.is_empty() {
            return Ok("Nothing to judge".into());
        }
        let (profile, model) = self.route(Purpose::Automation).await?;
        let started = self.start_run(job, &profile, &model)?;
        let staging = self.paths.ensure_staging()?;
        let ledger = |spec: &RunSpec, res: &std::result::Result<RunOutcome, AiError>, el| {
            self.record_ai_run(spec, res, el, Some(&job.id));
        };
        let mut judged = 0usize;
        let mut failed: BTreeSet<String> = BTreeSet::new();
        let mut done: BTreeSet<String> = BTreeSet::new();
        for b in &batches {
            // After a failure, the flow's other batches wait for its retry.
            if failed.contains(&b.flow) {
                continue;
            }
            let Some(m) = flows
                .iter()
                .find(|a| a.id == b.flow)
                .and_then(|a| a.meaning.as_ref())
            else {
                continue;
            };
            // Rust numbers the items; the answer must hold exactly these ids.
            let items: Vec<(String, String)> = b
                .sources
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    (
                        (i + 1).to_string(),
                        texts.get(s).cloned().unwrap_or_default(),
                    )
                })
                .collect();
            let res = judge_batch(
                &*self.runner,
                &profile,
                "automation",
                staging.clone(),
                started.cancel.clone(),
                &m.description,
                &m.examples,
                &items,
                BATCH_TIMEOUT,
                &ledger,
            )
            .await;
            match res {
                Ok(verdicts) => {
                    let at = now();
                    let mut r = self.repo()?;
                    for v in verdicts {
                        let Some(source) =
                            v.id.parse::<usize>()
                                .ok()
                                .and_then(|i| b.sources.get(i.wrapping_sub(1)))
                        else {
                            continue;
                        };
                        r.put_record_unversioned(&Record {
                            id: result_id(&b.flow, &b.version, source),
                            kind: KIND.into(),
                            connection_id: Some(conn.clone()),
                            workspace_id: Some(PERSONAL.into()),
                            source: "meaning".into(),
                            revision: crate::workspace::id(),
                            updated_at: at,
                            data: result_data(v.relevant, &v.reason, at),
                        })?;
                        judged += 1;
                    }
                    done.insert(b.flow.clone());
                }
                Err(e) if e.class == ErrorClass::Cancelled => return Err(e.into()),
                Err(_) => {
                    failed.insert(b.flow.clone());
                }
            }
        }
        {
            let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let mut r = self.repo()?;
            let mut state = load_state(&r, &r.jobs()?);
            for f in &failed {
                note_failure(&mut state, f, now());
            }
            for f in done.difference(&failed) {
                note_success(&mut state, f);
            }
            if judged > 0 {
                note_judged(&mut state, judged, now());
            }
            save_state(&mut r, &state)?;
        }
        if judged == 0 && !failed.is_empty() {
            return Err(WorkspaceError::new(
                "failed",
                "The meaning check did not answer; it is tried again in a few minutes.",
            ));
        }
        Ok(format!("Judged {judged} messages"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::ai::stream::{AiError, ErrorClass};
    use crate::workspace::ai::tests::{mutation, ready};
    use crate::workspace::automations::rules::{
        validate, Automation, EventBatch, EventKind, KeywordScope, Meaning, MessageIn,
        RecipientFilter, State, Trigger,
    };
    use crate::workspace::test_core;
    use serde_json::{json, Value};
    use std::sync::Arc;

    fn flow(id: &str, event: EventKind) -> Automation {
        Automation {
            id: id.into(),
            name: "Budget asks".into(),
            enabled: true,
            prompt: "Draft a reply.".into(),
            trigger: Trigger::Event {
                event,
                senders: vec!["@epam.com".into()],
                channels: Vec::new(),
                channel_patterns: Vec::new(),
                keywords: vec!["budget".into()],
                unanswered_mins: None,
                before_mins: None,
                scope: None,
                mention_or_name: false,
                recipient_filter: RecipientFilter::default(),
                keyword_scope: KeywordScope::default(),
                patterns: Vec::new(),
            },
            meaning: Some(Meaning {
                description: "Someone asks me to approve a budget".into(),
                examples: vec!["Please approve the Q3 budget".into()],
            }),
            ..Automation::default()
        }
    }
    fn mail_in(id: &str, from: &str, title: &str) -> MessageIn {
        MessageIn {
            id: id.into(),
            channel: "mail".into(),
            from_address: from.into(),
            title: title.into(),
            text: "See attached.".into(),
            conversation: format!("c-{id}"),
            ..MessageIn::default()
        }
    }
    fn wait_n(state: &mut State, a: &Automation, n: usize, since: i64) -> Vec<String> {
        let ids: Vec<String> = (0..n).map(|i| format!("{}-m{i:02}", a.id)).collect();
        for (i, s) in ids.iter().enumerate() {
            state
                .pending
                .entry(a.id.clone())
                .or_default()
                .push(Pending {
                    source_id: s.clone(),
                    reason: PendingReason::Meaning,
                    since: since + i as i64,
                    version: current_version(a),
                    conversation: String::new(),
                });
        }
        ids
    }
    fn none(_: &str, _: &str, _: &str) -> bool {
        false
    }

    #[test]
    fn meaning_only_on_mail_chat_channel_triggers() {
        for event in [
            EventKind::MailFrom,
            EventKind::ChatFrom,
            EventKind::ChannelMessage,
        ] {
            let mut a = flow("f", event);
            if let Trigger::Event {
                channels, senders, ..
            } = &mut a.trigger
            {
                match event {
                    EventKind::ChatFrom => *senders = vec!["Ann Lee".into()],
                    EventKind::ChannelMessage => senders.clear(),
                    _ => {}
                }
                if event == EventKind::ChannelMessage {
                    channels.push("team:chan".into());
                }
            }
            validate(&a).unwrap_or_else(|e| panic!("{event:?}: {}", e.message));
        }
        for event in [
            EventKind::Critical,
            EventKind::MessageFlagged,
            EventKind::MeetingEnded,
            EventKind::TaskOverdue,
        ] {
            let mut a = flow("f", event);
            if let Trigger::Event { senders, .. } = &mut a.trigger {
                senders.clear();
            }
            let e = validate(&a).unwrap_err();
            assert_eq!(e.field.as_deref(), Some("meaning"), "{event:?}");
        }
        let mut sched = flow("f", EventKind::MailFrom);
        sched.trigger = Trigger::Schedule {
            days: vec![1],
            time: "08:00".into(),
            every_mins: None,
            window_end: None,
        };
        assert_eq!(
            validate(&sched).unwrap_err().field.as_deref(),
            Some("meaning")
        );
        // An unanswered wait reads messages that never wait for a judgment: refused, not ignored.
        let mut wait = flow("f", EventKind::MailFrom);
        if let Trigger::Event {
            unanswered_mins, ..
        } = &mut wait.trigger
        {
            *unanswered_mins = Some(60);
        }
        assert_eq!(
            validate(&wait).unwrap_err().field.as_deref(),
            Some("meaning")
        );
    }

    #[test]
    fn meaning_description_1_500_examples_max_5() {
        let with = |d: &str, n: usize| {
            let mut a = flow("f", EventKind::MailFrom);
            a.meaning = Some(Meaning {
                description: d.into(),
                examples: (0..n).map(|i| format!("example {i}")).collect(),
            });
            a
        };
        validate(&with("x", 0)).unwrap();
        validate(&with(&"x".repeat(500), 5)).unwrap();
        for d in ["", "   ", &"x".repeat(501)] {
            assert_eq!(
                validate(&with(d, 1)).unwrap_err().field.as_deref(),
                Some("meaning.description")
            );
        }
        assert_eq!(
            validate(&with("x", 6)).unwrap_err().field.as_deref(),
            Some("meaning.examples")
        );
        let mut blank = with("x", 1);
        blank.meaning.as_mut().unwrap().examples = vec![" ".into()];
        assert_eq!(
            validate(&blank).unwrap_err().field.as_deref(),
            Some("meaning.examples")
        );
        // Off by default: a flow without it saves and serializes without the key.
        let mut off = flow("f", EventKind::MailFrom);
        off.meaning = None;
        validate(&off).unwrap();
        assert!(serde_json::to_value(&off).unwrap().get("meaning").is_none());
    }

    #[test]
    fn meaning_version_is_description_plus_examples() {
        let a = flow("f", EventKind::MailFrom);
        let v = current_version(&a).unwrap();
        assert_eq!(v, current_version(&a.clone()).unwrap(), "stable");
        // Any other edit keeps the version.
        let mut renamed = a.clone();
        renamed.name = "Renamed".into();
        renamed.prompt = "Another prompt".into();
        if let Trigger::Event { keywords, .. } = &mut renamed.trigger {
            keywords.push("invoice".into());
        }
        assert_eq!(current_version(&renamed).unwrap(), v);
        let mut described = a.clone();
        described.meaning.as_mut().unwrap().description.push('!');
        assert_ne!(current_version(&described).unwrap(), v);
        let mut example = a.clone();
        example
            .meaning
            .as_mut()
            .unwrap()
            .examples
            .push("Another".into());
        assert_ne!(current_version(&example).unwrap(), v);
        // Moving text between the description and an example is another version.
        let x = Meaning {
            description: "ab".into(),
            examples: vec!["c".into()],
        };
        let y = Meaning {
            description: "a".into(),
            examples: vec!["bc".into()],
        };
        assert_ne!(version(&x), version(&y));
        let mut off = a.clone();
        off.meaning = None;
        assert_eq!(current_version(&off), None);
    }

    #[test]
    fn message_passing_filters_enters_pending_meaning_not_run() {
        let a = flow("f", EventKind::MailFrom);
        let msgs = vec![
            mail_in("yes", "pat@epam.com", "Q3 budget"),
            mail_in("no-keyword", "pat@epam.com", "Lunch"),
            mail_in("no-sender", "x@other.org", "Q3 budget"),
        ];
        let mut state = State::default();
        let pre = EventBatch {
            new_messages: &msgs,
            ..EventBatch::default()
        };
        enter_waiting(std::slice::from_ref(&a), &pre, &mut state, 100);
        let entries = &state.pending["f"];
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source_id, "yes");
        assert_eq!(entries[0].reason, PendingReason::Meaning);
        assert_eq!(entries[0].version, current_version(&a));
        assert_eq!(entries[0].conversation, "c-yes");
        // A second offer of the same message adds nothing.
        enter_waiting(std::slice::from_ref(&a), &pre, &mut state, 200);
        assert_eq!(state.pending["f"].len(), 1);
        // Waiting, it neither runs nor opens a tracked item.
        let waiting = state.waiting();
        let batch = EventBatch {
            new_messages: &msgs,
            waiting: Some(&waiting),
            ..EventBatch::default()
        };
        let runs = super::super::rules::match_event_batch(
            std::slice::from_ref(&a),
            &batch,
            &mut state,
            100,
        );
        assert!(runs.is_empty());
        // Fail closed: even outside the waiting set, a meaning flow runs only for a message
        // a judgment released for it.
        let mut fresh = State::default();
        let unjudged = EventBatch {
            new_messages: &msgs,
            ..EventBatch::default()
        };
        assert!(super::super::rules::match_event_batch(
            std::slice::from_ref(&a),
            &unjudged,
            &mut fresh,
            100
        )
        .is_empty());
        let released: std::collections::HashMap<String, std::collections::HashSet<String>> =
            [("yes".to_string(), ["f".to_string()].into())].into();
        let judged = EventBatch {
            new_messages: &msgs,
            released: Some(&released),
            ..EventBatch::default()
        };
        // A released message does not wait again, and it runs.
        let mut after = State::default();
        enter_waiting(std::slice::from_ref(&a), &judged, &mut after, 300);
        assert!(after.pending.is_empty());
        let runs = super::super::rules::match_event_batch(
            std::slice::from_ref(&a),
            &judged,
            &mut after,
            300,
        );
        assert_eq!(runs, vec![("f".to_string(), "yes".to_string())]);
    }

    #[test]
    fn batch_bounded_20_items() {
        let a = flow("f", EventKind::MailFrom);
        let mut state = State::default();
        let ids = wait_n(&mut state, &a, 25, 10);
        let plan = plan(&state, std::slice::from_ref(&a), &none, HOURLY_CAP, 1_000);
        assert_eq!(
            plan.iter().map(|b| b.sources.len()).collect::<Vec<_>>(),
            [20, 5]
        );
        // Oldest first, one flow and version per batch.
        assert_eq!(plan[0].sources[0], ids[0]);
        assert!(plan
            .iter()
            .all(|b| b.flow == "f" && Some(&b.version) == current_version(&a).as_ref()));
        // A cached judgment is not planned again.
        let cached = |f: &str, v: &str, s: &str| {
            f == "f" && Some(v.to_string()) == current_version(&a) && s == ids[0]
        };
        let plan = plan_of(&state, &a, &cached, HOURLY_CAP, 1_000);
        assert_eq!(plan.iter().map(|b| b.sources.len()).sum::<usize>(), 24);
        assert!(!plan.iter().flat_map(|b| &b.sources).any(|s| s == &ids[0]));
    }
    fn plan_of(
        state: &State,
        a: &Automation,
        cached: &dyn Fn(&str, &str, &str) -> bool,
        remaining: usize,
        now: i64,
    ) -> Vec<Batch> {
        plan(state, std::slice::from_ref(a), cached, remaining, now)
    }

    #[test]
    fn cap_100_flow_message_pairs_per_hour_rest_wait() {
        let a = flow("a", EventKind::MailFrom);
        let b = flow("b", EventKind::MailFrom);
        let mut state = State::default();
        wait_n(&mut state, &a, 70, 10);
        wait_n(&mut state, &b, 70, 10);
        let flows = [a.clone(), b.clone()];
        let all = plan(&state, &flows, &none, HOURLY_CAP, 1_000);
        assert_eq!(all.iter().map(|b| b.sources.len()).sum::<usize>(), 100);
        assert!(all.iter().all(|b| b.sources.len() <= 20));
        // 97 used this hour: three pairs left; none at the cap.
        let left = plan(&state, &flows, &none, HOURLY_CAP - 97, 1_000);
        assert_eq!(left.iter().map(|b| b.sources.len()).sum::<usize>(), 3);
        assert!(plan(&state, &flows, &none, 0, 1_000).is_empty());
        // The use is counted per hour.
        assert_eq!(hour_start(7_200 + 59), 7_200);
        assert_eq!(hour_start(7_199), 3_600);
    }

    #[test]
    fn failed_batch_not_counted_not_cached_retried_1_5_15_min_then_split() {
        let a = flow("f", EventKind::MailFrom);
        let mut state = State::default();
        wait_n(&mut state, &a, 25, 10);
        let sizes = |state: &State, now: i64| {
            plan_of(state, &a, &none, HOURLY_CAP, now)
                .iter()
                .map(|b| b.sources.len())
                .collect::<Vec<_>>()
        };
        let t = 1_000;
        note_failure(&mut state, "f", t);
        assert!(sizes(&state, t + 59).is_empty(), "waits a minute");
        assert_eq!(sizes(&state, t + 60), [20, 5], "first retry: whole batch");
        note_failure(&mut state, "f", t + 60);
        assert!(sizes(&state, t + 60 + 299).is_empty(), "waits five minutes");
        assert_eq!(
            sizes(&state, t + 60 + 300)[0],
            10,
            "second failure: split in half"
        );
        note_failure(&mut state, "f", t + 360);
        assert!(sizes(&state, t + 360 + 899).is_empty(), "waits 15 minutes");
        assert_eq!(sizes(&state, t + 360 + 900)[0], 5);
        note_failure(&mut state, "f", t + 1_260);
        assert!(sizes(&state, t + 1_260 + 899).is_empty(), "stays at 15");
        // Another flow is not held up by this one's failures.
        let other = flow("g", EventKind::MailFrom);
        wait_n(&mut state, &other, 1, 10);
        assert_eq!(
            plan(
                &state,
                &[a.clone(), other.clone()],
                &none,
                HOURLY_CAP,
                t + 1_300
            )
            .len(),
            1
        );
        note_success(&mut state, "f");
        assert_eq!(sizes(&state, t + 1_300), [20, 5]);
        // The retry bookkeeping is not written for a State that never failed.
        let fresh = serde_json::to_value(State::default()).unwrap();
        assert!(fresh.get("meaningRetry").is_none());
    }

    // ---- Through the job queue and the sync round ----

    fn seed(core: &Core) {
        let mut r = core.repo().unwrap();
        let c = Connection {
            id: "acct".into(),
            account_key: "acct".into(),
            display_name: "Taylor Reed".into(),
            email: "taylor@example.test".into(),
            user_id: "me-1".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into()],
            enabled: vec!["mail".into()],
            status: "connected".into(),
            ..Default::default()
        };
        r.save_connection(&c).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some("acct".into());
        s.ai.default_profile = Some("claude".into());
        r.settings_update(&s).unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.connection_id = Some("acct".into());
        w.sources = json!({"all": true});
        r.save_workspace(&w).unwrap();
    }
    fn meaning_flow() -> Value {
        json!({"id":"auto-meaning","name":"Budget asks","enabled":true,
            "trigger":{"kind":"event","event":"mail_from","senders":["@epam.com"],"keywords":["budget"]},
            "meaning":{"description":"Someone asks me to approve a budget","examples":["Please approve the Q3 budget"]},
            "read":{"triggerConversation":true},
            "prompt":"Draft a short reply.",
            "ai":{},"deliver":{"today":true,"draftReply":true},"catchUp":false})
    }
    fn mail(id: &str) -> Record {
        Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "mail:inbox".into(),
            revision: "v1".into(),
            updated_at: now(),
            data: json!({"channel":"mail","conversationId":format!("c-{id}"),"title":"Q3 budget",
                "from":"Pat","fromAddress":"pat@epam.com","to":[],"isMine":false,"at":now(),
                "text":"Please approve the Q3 budget."}),
        }
    }
    fn jobs(core: &Core, kind: &str) -> Vec<Job> {
        core.repo()
            .unwrap()
            .jobs()
            .unwrap()
            .into_iter()
            .filter(|j| j.kind == kind)
            .collect()
    }
    fn verdicts(ids: &[(&str, bool)]) -> Value {
        json!({"verdicts": ids.iter().map(|(id, yes)| json!({"id": id, "relevant": yes, "reason": "matches"})).collect::<Vec<_>>()})
    }
    async fn run_judge(core: &Arc<Core>) -> Job {
        // Runs the judge now: a queued workflow run is put off, it is not under test here.
        {
            let mut r = core.repo().unwrap();
            for mut j in r.jobs().unwrap() {
                if j.kind == "automation_run" && j.state == "queued" {
                    j.due_at = now() + 86_400;
                    r.save_job(&j).unwrap();
                }
            }
        }
        let claimed = core
            .repo()
            .unwrap()
            .claim(now())
            .unwrap()
            .expect("a due job");
        assert_eq!(claimed.kind, JOB_MEANING_JUDGE);
        let id = claimed.id.clone();
        core.clone().run_claimed_job(claimed).await;
        jobs(core, JOB_MEANING_JUDGE)
            .into_iter()
            .find(|j| j.id == id)
            .unwrap()
    }
    async fn meaning_core(dir: &std::path::Path, fake: Arc<FakeRunner>) -> Arc<Core> {
        let core = test_core(dir, fake, ready());
        seed(&core);
        core.request(mutation(&core, Operation::AutomationSave, meaning_flow()))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        core
    }
    fn version_of_saved(core: &Core) -> String {
        let a = super::super::engine::stored(&core.repo().unwrap(), "auto-meaning").unwrap();
        current_version(&a).unwrap()
    }

    #[tokio::test]
    async fn judged_once_per_flow_version_source_cached() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![]));
        let core = meaning_core(dir.path(), fake.clone()).await;
        core.repo().unwrap().put_record(&mail("b1")).unwrap();
        core.automations_after_sync().unwrap();
        // Waiting: no run, one judge job.
        assert!(jobs(&core, "automation_run").is_empty());
        assert_eq!(jobs(&core, JOB_MEANING_JUDGE).len(), 1);
        // A round while it waits queues no second judge job.
        core.automations_after_sync().unwrap();
        assert_eq!(jobs(&core, JOB_MEANING_JUDGE).len(), 1);

        fake.push_json(verdicts(&[("1", true)]));
        let done = run_judge(&core).await;
        assert_eq!(done.state, "succeeded", "{:?}", done.result);
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].timeout, BATCH_TIMEOUT);
        assert!(calls[0].input["prompt"]
            .as_str()
            .unwrap()
            .contains("approve a budget"));
        let v = version_of_saved(&core);
        let rec = core
            .repo()
            .unwrap()
            .record(
                KIND,
                &result_id("auto-meaning", &v, "b1"),
                Some("acct"),
                Some(PERSONAL),
            )
            .unwrap();
        assert_eq!(rec.data["relevant"], true);
        assert_eq!(rec.data["reason"], "matches");
        assert!(rec.data["at"].as_i64().unwrap() > 0);
        // The judgment is on the AI-run ledger.
        assert_eq!(
            core.repo()
                .unwrap()
                .records_of_kind("ai_run")
                .unwrap()
                .len(),
            1
        );

        // The next round releases it: the run starts.
        core.automations_after_sync().unwrap();
        let runs = jobs(&core, "automation_run");
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].payload["trigger"]["sourceId"], "b1");
        // Judged once: later rounds neither judge nor run it again.
        core.automations_after_sync().unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(jobs(&core, JOB_MEANING_JUDGE).len(), 1);
        assert_eq!(jobs(&core, "automation_run").len(), 1);
        assert_eq!(fake.calls().len(), 1);

        // A judged "no" drops the message without a run, and is cached too.
        core.repo().unwrap().put_record(&mail("b2")).unwrap();
        core.automations_after_sync().unwrap();
        fake.push_json(verdicts(&[("1", false)]));
        assert_eq!(run_judge(&core).await.state, "succeeded");
        core.automations_after_sync().unwrap();
        assert_eq!(jobs(&core, "automation_run").len(), 1);
        assert!(core
            .repo()
            .unwrap()
            .record(
                KIND,
                &result_id("auto-meaning", &v, "b2"),
                Some("acct"),
                Some(PERSONAL)
            )
            .is_ok_and(|r| r.data["relevant"] == false));

        // The result goes with its message.
        core.repo()
            .unwrap()
            .delete_record("message", "b1", "acct", "")
            .unwrap();
        core.automations_after_sync().unwrap();
        assert!(core
            .repo()
            .unwrap()
            .record(
                KIND,
                &result_id("auto-meaning", &v, "b1"),
                Some("acct"),
                Some(PERSONAL)
            )
            .is_err());
    }

    #[tokio::test]
    async fn failed_judge_job_caches_nothing_and_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![Err(AiError::new(
            ErrorClass::InvalidOutput,
        ))]));
        let core = meaning_core(dir.path(), fake.clone()).await;
        core.repo().unwrap().put_record(&mail("b1")).unwrap();
        core.automations_after_sync().unwrap();
        run_judge(&core).await;
        assert!(core
            .repo()
            .unwrap()
            .records_of_kind(KIND)
            .unwrap()
            .is_empty());
        let state = super::super::engine::stored_state_for_tests(&core);
        assert_eq!(hour_use(&core.repo().unwrap(), &state, "acct", now()), 0);
        // Still waiting, with its retry noted; no job before the backoff ends.
        let state = super::super::engine::stored_state_for_tests(&core);
        assert_eq!(state.pending["auto-meaning"].len(), 1);
        assert_eq!(state.meaning_retry["auto-meaning"].failures, 1);
        core.automations_after_sync().unwrap();
        assert!(jobs(&core, JOB_MEANING_JUDGE)
            .iter()
            .all(|j| j.state != "queued"));
        assert!(jobs(&core, "automation_run").is_empty());
    }

    #[tokio::test]
    async fn settings_snapshot_reports_hour_use() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![]));
        let core = meaning_core(dir.path(), fake.clone()).await;
        let snapshot = |core: &Arc<Core>| {
            let core = core.clone();
            async move {
                core.request(mutation(&core, Operation::Snapshot, json!({})))
                    .await
                    .unwrap()["snapshot"]
                    .clone()
            }
        };
        // Nothing judged this hour: the key is left out (the window reads it as 0).
        assert!(snapshot(&core).await.get("meaningUse").is_none());
        core.repo().unwrap().put_record(&mail("b1")).unwrap();
        core.repo().unwrap().put_record(&mail("b2")).unwrap();
        core.automations_after_sync().unwrap();
        fake.push_json(verdicts(&[("1", true), ("2", false)]));
        run_judge(&core).await;
        let shown = snapshot(&core).await;
        assert_eq!(shown["meaningUse"], json!({"used": 2, "cap": 100}));
        crate::plugins::testkit::contract_fixture(
            "settings-meaning-use.json",
            &json!({"snapshot": {"meaningUse": shown["meaningUse"]}}),
        );
    }

    #[test]
    fn result_ids_round_trip_flow_ids_with_colons() {
        let v = "0123456789abcdef";
        // An old id keeps its shape and parses as before.
        assert_eq!(result_id("auto", v, "m:1"), "auto:0123456789abcdef:m:1");
        assert_eq!(
            parse_id(&result_id("auto", v, "m:1")),
            Some(("auto", v, "m:1"))
        );
        assert_eq!(
            parse_id(&result_id("a:b", v, "src:1")),
            Some(("a:b", v, "src:1"))
        );
        assert_eq!(
            parse_id(&result_id("a:b:c", v, "s")),
            Some(("a:b:c", v, "s"))
        );
        assert_eq!(parse_id("no-version:here"), None);
    }

    #[tokio::test]
    async fn pruned_judgments_still_count_this_hour() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![]));
        let core = meaning_core(dir.path(), fake.clone()).await;
        core.repo().unwrap().put_record(&mail("b1")).unwrap();
        core.repo().unwrap().put_record(&mail("b2")).unwrap();
        core.automations_after_sync().unwrap();
        fake.push_json(verdicts(&[("1", true), ("2", false)]));
        run_judge(&core).await;
        let used = |core: &Core| {
            let state = super::super::engine::stored_state_for_tests(core);
            hour_use(&core.repo().unwrap(), &state, "acct", now())
        };
        assert_eq!(used(&core), 2);
        // Both messages leave the cache: their judgments go, this hour's use stays.
        for id in ["b1", "b2"] {
            core.repo()
                .unwrap()
                .delete_record("message", id, "acct", "")
                .unwrap();
        }
        core.automations_after_sync().unwrap();
        assert!(core
            .repo()
            .unwrap()
            .records_of_kind(KIND)
            .unwrap()
            .is_empty());
        assert_eq!(used(&core), 2);
        // The next hour starts at zero.
        let state = super::super::engine::stored_state_for_tests(&core);
        assert_eq!(
            hour_use(&core.repo().unwrap(), &state, "acct", now() + 3600),
            0
        );
    }

    /// Regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[test]
    fn contract_fixtures_automation_meaning() {
        let a = flow("auto-meaning", EventKind::MailFrom);
        validate(&a).unwrap();
        crate::plugins::testkit::contract_fixture(
            "automation-meaning.json",
            &json!({"automation": {"data": serde_json::to_value(&a).unwrap()},
                "result": result_data(true, "Asks to approve the Q3 budget.", 1_795_000_000)}),
        );
    }
}
