//! Approval facts: which run of a flow decided a conversation last, and when its approved
//! reply went out. The one home the briefing, the Inbox and the context read these from.
use super::rules::Automation;
use super::tracked::{self, MoveTo, StageKind, TrackedItem};
use crate::workspace::models::{Record, Result};
use crate::workspace::repository::Repository;
use std::collections::HashMap;

/// What one outcome run says about its approval.
#[derive(Debug, Clone, PartialEq)]
pub struct RunFacts {
    pub run_id: String,
    pub outcome_id: Option<String>,
    pub approval_id: Option<String>,
    /// When the approved reply went out: the run's `replySentAt` stamp, else the `createdAt`
    /// of the `approved_sent` activity of its approval.
    pub reply_sent_at: Option<i64>,
}

type Key = (String, String);

/// `(automationId, conversationKey)` to the newest ok outcome run, and to every approved send
/// of an outcome whose `approvesRequest` is true on the flow, oldest first.
#[derive(Debug, Default)]
pub struct ApprovalIndex {
    latest: HashMap<Key, RunFacts>,
    approved_request: HashMap<Key, Vec<i64>>,
}

/// Whether `r` is an ok run of a flow that chose (or declined) an outcome in a conversation.
fn outcome_run_key(r: &Record) -> Option<Key> {
    if r.data["status"] != "ok" || !r.data["outcomeReason"].is_string() {
        return None;
    }
    Some((
        r.data["automationId"].as_str()?.to_string(),
        r.data["conversationKey"].as_str()?.to_string(),
    ))
}

fn newer(a: &Record, b: &Record) -> bool {
    let at = |r: &Record| (r.data["startedAt"].as_i64().unwrap_or(0), r.id.clone());
    at(a) > at(b)
}

impl ApprovalIndex {
    pub fn from_records(runs: &[Record], activities: &[Record], flows: &[Automation]) -> Self {
        let sent_at: HashMap<&str, i64> = activities
            .iter()
            .filter(|a| a.data["outcome"] == "approved_sent")
            .filter_map(|a| {
                Some((
                    a.data["approvalId"].as_str()?,
                    a.data["createdAt"].as_i64().unwrap_or(a.updated_at),
                ))
            })
            .collect();
        let facts = |r: &Record| RunFacts {
            run_id: r.id.clone(),
            outcome_id: r.data["outcomeId"].as_str().map(str::to_string),
            approval_id: r.data["approvalId"].as_str().map(str::to_string),
            reply_sent_at: r.data["replySentAt"].as_i64().or_else(|| {
                let id = r.data["approvalId"].as_str()?;
                sent_at.get(id).copied()
            }),
        };
        let approves = |flow: &str, outcome: Option<&str>| {
            outcome.is_some_and(|o| {
                flows
                    .iter()
                    .find(|f| f.id == flow)
                    .is_some_and(|f| f.outcomes().iter().any(|x| x.id == o && x.approves_request))
            })
        };

        let mut newest: HashMap<Key, &Record> = HashMap::new();
        let mut index = Self::default();
        for r in runs {
            let Some(key) = outcome_run_key(r) else {
                continue;
            };
            let f = facts(r);
            if let Some(at) = f.reply_sent_at {
                if approves(&key.0, f.outcome_id.as_deref()) {
                    index
                        .approved_request
                        .entry(key.clone())
                        .or_default()
                        .push(at);
                }
            }
            if newest.get(&key).is_none_or(|old| newer(r, old)) {
                newest.insert(key, r);
            }
        }
        index.latest = newest.into_iter().map(|(k, r)| (k, facts(r))).collect();
        for sends in index.approved_request.values_mut() {
            sends.sort_unstable();
        }
        index
    }

    /// One read of the workspace's runs and Twin activities.
    pub fn load(repo: &Repository, conn: &str) -> Result<Self> {
        let runs = repo.local_records(conn, "automation_run")?;
        let activities = repo.local_records(conn, "twin_activity")?;
        let flows: Vec<Automation> = repo
            .local_records(conn, "automation")?
            .into_iter()
            .filter_map(|rec| {
                let mut a: Automation = serde_json::from_value(rec.data).ok()?;
                a.id = rec.id;
                Some(a)
            })
            .collect();
        Ok(Self::from_records(&runs, &activities, &flows))
    }

    // Read by the briefing and the Inbox in later tasks of the plan.
    #[allow(dead_code)]
    pub fn latest(&self, flow: &str, key: &str) -> Option<&RunFacts> {
        self.latest.get(&(flow.to_string(), key.to_string()))
    }

    /// The `moveTo` map of a round (`tracked::apply_messages`): every conversation whose
    /// latest outcome run chose an outcome of its flow with `moveTo` set and had its reply
    /// approved and sent, to that stage and the send time.
    pub fn move_to(&self, flows: &[Automation]) -> MoveTo {
        self.latest
            .iter()
            .filter_map(|((flow, key), f)| {
                let at = f.reply_sent_at?;
                let outcome = f.outcome_id.as_deref()?;
                let stage = flows
                    .iter()
                    .find(|a| &a.id == flow)?
                    .outcomes()
                    .iter()
                    .find(|o| o.id == outcome)?
                    .move_to
                    .clone()?;
                Some((key.clone(), (stage, at)))
            })
            .collect()
    }

    /// Every approved send of an outcome that approves the request, oldest first.
    pub fn approved_request_sends(&self, flow: &str, key: &str) -> &[i64] {
        self.approved_request
            .get(&(flow.to_string(), key.to_string()))
            .map_or(&[], Vec::as_slice)
    }
}

/// "Set without your approval" (spec item 7), derived and never stored: `item` shows a done
/// stage the user did not set by hand (Tracked move, Inbox Done), `flow` has an outcome that
/// approves the request, no such outcome's reply was approved and sent (`approvals`,
/// [`ApprovalIndex::approved_request_sends`]) in the item's current cycle (from when it last
/// started needing us, else from its opening, up to the done), and the user has not cleared
/// the flag since the item became done. An approval of an earlier request in the same
/// conversation does not cover a reopened one.
pub fn unapproved(item: &TrackedItem, flow: &Automation, approvals: &[i64], now: i64) -> bool {
    let cur = tracked::current_stage(item, Some(flow), now);
    let done_at = item.done_at.unwrap_or(item.stage_since);
    let since = item.needs_us_since.unwrap_or(item.opened_at);
    cur.kind == StageKind::Done
        && item.manual_stage_id.as_deref() != Some(cur.stage_id.as_str())
        && flow.outcomes().iter().any(|o| o.approves_request)
        && !approvals.iter().any(|&a| a >= since && a <= done_at)
        && !item.flag_cleared_at.is_some_and(|c| c >= done_at)
}

/// The newest `ok` run of `flow_id` in conversation `key` that carries an outcome reason.
pub fn latest_outcome_run(
    repo: &Repository,
    conn: &str,
    flow_id: &str,
    key: &str,
) -> Result<Option<Record>> {
    Ok(repo
        .local_records(conn, "automation_run")?
        .into_iter()
        .filter(|r| outcome_run_key(r).is_some_and(|(f, k)| f == flow_id && k == key))
        .fold(None::<Record>, |best, r| match best {
            Some(b) if !newer(&r, &b) => Some(b),
            _ => Some(r),
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::models::Record;
    use serde_json::{json, Value};

    fn run(id: &str, started: i64, extra: Value) -> Record {
        let mut data = json!({"automationId": "f1", "status": "ok", "startedAt": started,
            "conversationKey": "k1", "outcomeId": "o1", "outcomeReason": "why"});
        for (k, v) in extra.as_object().unwrap() {
            data[k] = v.clone();
        }
        Record {
            id: id.into(),
            kind: "automation_run".into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "automation".into(),
            revision: id.into(),
            updated_at: started,
            data,
        }
    }

    fn activity(approval: &str, outcome: &str, at: i64) -> Record {
        Record {
            id: format!("act-{approval}-{outcome}"),
            kind: "twin_activity".into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: "r".into(),
            updated_at: at,
            data: json!({"approvalId": approval, "outcome": outcome, "createdAt": at}),
        }
    }

    fn flow(approves: bool) -> Automation {
        let mut a: Automation = serde_json::from_value(json!({
            "name": "Budget",
            "outcomes": [{"id": "o1", "name": "Approve", "when": "w", "replyInstruction": "r",
                "sendMode": "ask_approval", "approvesRequest": approves}]
        }))
        .unwrap();
        a.id = "f1".into();
        a
    }

    #[test]
    fn index_falls_back_to_approved_sent_activity() {
        let runs = [run("r1", 10, json!({"approvalId": "ap1"}))];
        let sent = ApprovalIndex::from_records(&runs, &[activity("ap1", "approved_sent", 50)], &[]);
        assert_eq!(sent.latest("f1", "k1").unwrap().reply_sent_at, Some(50));
        let unknown =
            ApprovalIndex::from_records(&runs, &[activity("ap1", "unknown_outcome", 50)], &[]);
        assert_eq!(unknown.latest("f1", "k1").unwrap().reply_sent_at, None);
        let stamped = [run(
            "r1",
            10,
            json!({"approvalId": "ap1", "replySentAt": 40}),
        )];
        let both =
            ApprovalIndex::from_records(&stamped, &[activity("ap1", "approved_sent", 50)], &[]);
        assert_eq!(both.latest("f1", "k1").unwrap().reply_sent_at, Some(40));
    }

    #[test]
    fn approved_request_sent_at_counts_only_approves_request_outcomes() {
        let runs = [
            run("r1", 10, json!({"replySentAt": 70})),
            run("r2", 20, json!({"replySentAt": 60})),
        ];
        let yes = ApprovalIndex::from_records(&runs, &[], &[flow(true)]);
        assert_eq!(yes.approved_request_sends("f1", "k1"), [60, 70]);
        let no = ApprovalIndex::from_records(&runs, &[], &[flow(false)]);
        assert!(no.approved_request_sends("f1", "k1").is_empty());
        // The newest run is still the latest one.
        assert_eq!(yes.latest("f1", "k1").unwrap().run_id, "r2");
    }

    #[test]
    fn latest_outcome_run_requires_outcome_reason() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = Repository::open(&dir.path().join("w.db")).unwrap();
        let mut no_reason = run("r3", 30, json!({}));
        no_reason
            .data
            .as_object_mut()
            .unwrap()
            .remove("outcomeReason");
        let mut failed = run("r4", 40, json!({"status": "failed"}));
        failed.data["status"] = "failed".into();
        for r in [
            run("r1", 10, json!({})),
            run("r2", 20, json!({})),
            no_reason,
            failed,
        ] {
            repo.put_record(&r).unwrap();
        }
        let got = latest_outcome_run(&repo, "personal", "f1", "k1")
            .unwrap()
            .unwrap();
        assert_eq!(got.id, "r2");
        assert!(latest_outcome_run(&repo, "personal", "f1", "other")
            .unwrap()
            .is_none());
    }

    /// A tracking budget flow (needs, wait, set) whose Approve outcome approves the request
    /// when `approves`.
    fn tracked_flow(approves: bool) -> Automation {
        let mut a = flow(approves);
        a.enabled = true;
        a.track = Some(
            serde_json::from_value(json!({"stages": [
                {"id": "needs", "label": "Needs you", "kind": "needs_us"},
                {"id": "wait", "label": "Waiting", "kind": "waiting"},
                {"id": "set", "label": "Set", "kind": "done"}]}))
            .unwrap(),
        );
        a
    }

    fn open_item(stage: &str) -> TrackedItem {
        TrackedItem {
            automation_id: "f1".into(),
            conversation_key: "k1".into(),
            stage_id: stage.into(),
            stage_since: 100,
            opened_at: 50,
            last_message_at: 100,
            last_source_id: "m1".into(),
            ..TrackedItem::default()
        }
    }

    /// An item the sync moved to "set" at 100.
    fn synced_done() -> TrackedItem {
        TrackedItem {
            done_at: Some(100),
            ..open_item("set")
        }
    }

    #[test]
    fn own_done_never_flags() {
        let f = tracked_flow(true);
        // The Tracked filter's move to the done stage.
        let mut moved = open_item("needs");
        assert!(tracked::set_manual(&mut moved, &f, "set", 200));
        assert!(!unapproved(&moved, &f, &[], 300));
        // Inbox Done: the flow's first done stage.
        let mut inbox_done = open_item("wait");
        assert!(tracked::set_manual_first(
            &mut inbox_done,
            &f,
            tracked::StageKind::Done,
            200
        ));
        assert!(!unapproved(&inbox_done, &f, &[], 300));
        // Even over a stored done stage the sync set.
        let mut both = synced_done();
        assert!(tracked::set_manual(&mut both, &f, "set", 200));
        assert!(!unapproved(&both, &f, &[], 300));
    }

    #[test]
    fn sync_done_without_approval_flags() {
        let f = tracked_flow(true);
        assert!(unapproved(&synced_done(), &f, &[], 300));
        // An approval sent after the done does not count.
        assert!(unapproved(&synced_done(), &f, &[150], 300));
        // Not done, no approves-request outcome, or cleared: no flag.
        assert!(!unapproved(&open_item("wait"), &f, &[], 300));
        assert!(!unapproved(&synced_done(), &tracked_flow(false), &[], 300));
        let cleared = TrackedItem {
            flag_cleared_at: Some(200),
            ..synced_done()
        };
        assert!(!unapproved(&cleared, &f, &[], 300));
    }

    #[test]
    fn approval_before_done_does_not_flag() {
        let f = tracked_flow(true);
        assert!(!unapproved(&synced_done(), &f, &[90], 300));
        assert!(!unapproved(&synced_done(), &f, &[100], 300));
    }

    /// Approved and set, then reopened by a new request in the same conversation and set
    /// again: the first approval does not cover the second done.
    #[test]
    fn approve_set_reopen_set_flags_the_second_done() {
        let f = tracked_flow(true);
        let first = TrackedItem {
            needs_us_since: Some(60),
            ..synced_done()
        };
        assert!(!unapproved(&first, &f, &[90], 300), "approved in its cycle");
        // A new request at 200 reopened it (needs us again); the sync set it at 300.
        let reopened = TrackedItem {
            needs_us_since: Some(200),
            stage_since: 300,
            done_at: Some(300),
            ..first.clone()
        };
        assert!(
            unapproved(&reopened, &f, &[90], 400),
            "the old approval is not this one's"
        );
        assert!(
            !unapproved(&reopened, &f, &[90, 250], 400),
            "a new approval covers it"
        );
    }

    #[test]
    fn flow_edit_making_done_flags() {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = Repository::open(&dir.path().join("w.db")).unwrap();
        let f = tracked_flow(true);
        tracked::save_tracked(&mut repo, "acct", "personal", &open_item("wait")).unwrap();
        assert!(!unapproved(&open_item("wait"), &f, &[], 300));
        // The flow is saved with "wait" turned into a done stage.
        let mut edited = f.clone();
        edited.track.as_mut().unwrap().stages[1].kind = tracked::StageKind::Done;
        tracked::reconcile_for_flow(&mut repo, &edited, f.track.as_ref(), 400).unwrap();
        let item = tracked::list_tracked(&repo, "acct", "personal").remove(0);
        assert_eq!(item.done_at, Some(400), "the done starts at the edit");
        assert!(unapproved(&item, &edited, &[], 500));
        assert!(!unapproved(&item, &edited, &[390], 500));
    }

    /// The shape of an approved outcome run: regenerate with
    /// `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixture`.
    #[test]
    fn contract_fixture_matches_an_approved_outcome_run() {
        let mut r = run(
            "run-1",
            1_795_000_480,
            json!({"approvalId": "approval-1", "replySentAt": 1_795_000_490,
                "automationName": "Budget requests", "outcomeId": "approve",
                "kept": [{"sourceKey": "chat-message:channel:t-1:c-1:m1",
                    "conversation": "channel:t-1:c-1", "reason": "Asks for a budget",
                    "needsAnswer": true, "links": [],
                    "conversationKey": "chat:channel:t-1:c-1:root-9"}]}),
        );
        r.revision = "rev-1".into();
        r.updated_at = 1_795_000_500;
        crate::plugins::testkit::contract_fixture(
            "automation-run-approved.json",
            &serde_json::to_value(&r).unwrap(),
        );
    }
}
