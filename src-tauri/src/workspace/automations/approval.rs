//! Approval facts: which run of a flow decided a conversation last, and when its approved
//! reply went out. The one home the briefing, the Inbox and the context read these from.
use super::rules::Automation;
use super::tracked::MoveTo;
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

/// `(automationId, conversationKey)` to the newest ok outcome run, and to the earliest
/// approved send of an outcome whose `approvesRequest` is true on the flow.
#[derive(Debug, Default)]
pub struct ApprovalIndex {
    latest: HashMap<Key, RunFacts>,
    approved_request: HashMap<Key, i64>,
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
                    let slot = index.approved_request.entry(key.clone()).or_insert(at);
                    *slot = (*slot).min(at);
                }
            }
            if newest.get(&key).is_none_or(|old| newer(r, old)) {
                newest.insert(key, r);
            }
        }
        index.latest = newest.into_iter().map(|(k, r)| (k, facts(r))).collect();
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

    /// The earliest approved send of an outcome that approves the request.
    // Read by the flag in a later task of the plan.
    #[allow(dead_code)]
    pub fn approved_request_sent_at(&self, flow: &str, key: &str) -> Option<i64> {
        self.approved_request
            .get(&(flow.to_string(), key.to_string()))
            .copied()
    }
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
        assert_eq!(yes.approved_request_sent_at("f1", "k1"), Some(60));
        let no = ApprovalIndex::from_records(&runs, &[], &[flow(false)]);
        assert_eq!(no.approved_request_sent_at("f1", "k1"), None);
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

    /// The shape of an approved outcome run: regenerate with
    /// `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixture`.
    #[test]
    fn contract_fixture_matches_an_approved_outcome_run() {
        let mut r = run(
            "run-1",
            1_795_000_480,
            json!({"approvalId": "approval-1", "replySentAt": 1_795_000_490,
                "automationName": "Budget requests", "outcomeId": "approve"}),
        );
        r.revision = "rev-1".into();
        r.updated_at = 1_795_000_500;
        crate::plugins::testkit::contract_fixture(
            "automation-run-approved.json",
            &serde_json::to_value(&r).unwrap(),
        );
    }
}
