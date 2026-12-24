//! Testing a workflow before it is saved (story `2026-12-23-workflow-clarity`, AC24 and AC25):
//! what would have started it lately, and one run of it on a chosen item whose result goes back
//! to the editor. The run is the real one ([`Core::attempt`]) up to its deliveries, where it stops:
//! nothing is sent, stored, staged or notified. It has no stored job, so the claim every
//! delivery checks can never hold for it.
use super::engine::{me_aliases, personal_account, PERSONAL};
use super::rules::*;
use super::run::RunLog;
use super::tracked;
use crate::workspace::models::*;
use crate::workspace::repository::{record_selected, source_available, source_permitted};
use crate::workspace::{graph, inbox, new_job, prompts, Core};
use serde_json::{json, Value};
use std::collections::HashSet;

/// How far back, and ahead for a meeting about to start, the editor offers something to test on.
const DAYS: i64 = 30;
const AHEAD_SECS: i64 = 7 * 86_400;
const OFFERED: usize = 8;

/// One thing the draft would have started on.
fn item(id: &str, title: &str, from: &str, at: i64, text: &str) -> Value {
    json!({"id": id, "title": prompts::sanitize_line(title, 160), "from": prompts::sanitize_line(from, 120),
        "at": at, "text": prompts::sanitize_line(text, 240)})
}

fn draft(sent: &Value) -> Result<Automation> {
    let mut a: Automation = serde_json::from_value(sent.clone()).map_err(|_| {
        WorkspaceError::new("validation", "The workflow to test could not be read.")
    })?;
    a.normalize();
    if a.name.trim().is_empty() {
        a.name = "Test".into();
    }
    // Judged as it would run once turned on.
    a.enabled = true;
    validate(&a)?;
    Ok(a)
}

impl Core {
    /// `automation_test`: `{automation, list: true}` answers what would have started it,
    /// `{automation, testId, sourceId?}` runs it once, `{stop: testId}` stops that run.
    pub(in crate::workspace) async fn automation_test(&self, req: &Request) -> Result<Value> {
        if let Some(id) = req.data["stop"].as_str() {
            self.cancel_ai_job(&format!("test:{id}"));
            return Ok(json!({}));
        }
        let a = draft(&req.data["automation"])?;
        if req.data["list"] == true {
            return self.test_sources(&a);
        }
        if !a.runs_claude() && a.briefing.is_none() {
            return Err(WorkspaceError::new(
                "validation",
                "This workflow only tracks conversations, so there is no run to test.",
            ));
        }
        let test_id = req.data["testId"].as_str().unwrap_or_default();
        if test_id.is_empty() || test_id.len() > 100 {
            return Err(WorkspaceError::new("validation", "The test has no id."));
        }
        let trigger = match (&a.trigger, req.data["sourceId"].as_str()) {
            (Trigger::Event { event, .. }, Some(source)) => {
                json!({"kind": "event", "event": event, "sourceId": source})
            }
            (Trigger::Event { .. }, None) => {
                return Err(WorkspaceError::new(
                    "validation",
                    "Choose what to test the workflow on.",
                ))
            }
            _ => json!({"kind": "manual"}),
        };
        let id = format!("test:{test_id}");
        let policy = self.repo()?.policy(Some(PERSONAL), None)?;
        let mut job = new_job(
            "automation_run",
            id.clone(),
            Some(PERSONAL.into()),
            None,
            now(),
            policy,
            json!({"automationId": a.id, "trigger": trigger}),
        );
        job.id = id;
        let mut log = RunLog::test(&job, &a);
        self.attempt(&job, &a, &mut log).await?;
        log.tested()
            .ok_or_else(|| WorkspaceError::new("internal", "The test ended without a result."))
    }

    /// The newest items of the last [`DAYS`] days the draft's trigger takes, newest first.
    fn test_sources(&self, a: &Automation) -> Result<Value> {
        let not_checked = if a.meaning.is_some() {
            vec!["meaning"]
        } else {
            vec![]
        };
        let answer = |mut found: Vec<Value>, days: i64| {
            let total = found.len();
            found.truncate(OFFERED);
            json!({"items": found, "total": total, "days": days, "notChecked": not_checked})
        };
        let Trigger::Event {
            event,
            keywords,
            scope,
            ..
        } = &a.trigger
        else {
            return Ok(answer(Vec::new(), DAYS));
        };
        let r = self.repo()?;
        let now = now();
        let since = now - DAYS * 86_400;
        if *event == EventKind::TaskOverdue {
            let settings = r.settings()?;
            let found = self
                .overdue_tasks_at(&r, &settings, now)?
                .into_iter()
                .filter(|t| keywords_match(keywords, &t.text))
                .filter(|t| scope.as_deref() != Some("mine") || t.is_mine)
                .map(|t| item(&t.id, &t.text, "", 0, ""))
                .collect();
            return Ok(answer(found, DAYS));
        }
        let (c, w) = personal_account(&r)?
            .ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft 365 first."))?;
        let mut found: Vec<Value> = match event {
            EventKind::MeetingSoon | EventKind::MeetingEnded => {
                let ended = *event == EventKind::MeetingEnded;
                let events: Vec<Record> = r
                    .provider_records(&c.id, "event")?
                    .into_iter()
                    .filter(|e| record_selected(e, &w) && source_permitted(e, &c))
                    .collect();
                let ids: HashSet<String> = if ended {
                    ended_meetings(&events, since, now)
                        .into_iter()
                        .map(|m| m.id)
                        .collect()
                } else {
                    upcoming_meetings(&events, now, AHEAD_SECS)
                        .into_iter()
                        .map(|m| m.id)
                        .collect()
                };
                let field = if ended { "end" } else { "start" };
                events
                    .iter()
                    .filter(|e| ids.contains(&e.id))
                    .map(|e| {
                        let at = graph::timestamp(e.data[field].as_str().unwrap_or(""));
                        let title = e.data["title"].as_str().unwrap_or("");
                        item(&e.id, title, "", at, "")
                    })
                    .collect()
            }
            EventKind::MeetingTranscriptReady => r
                .provider_records(&c.id, "meeting")?
                .into_iter()
                .filter(|m| {
                    record_selected(m, &w)
                        && m.updated_at >= since
                        && matches!(m.data["state"].as_str(), Some("downloaded" | "ready"))
                })
                .map(|m| {
                    let title = m.data["title"].as_str().unwrap_or("Meeting");
                    item(&m.id, title, "", m.updated_at, "")
                })
                .collect(),
            _ => {
                let mut records = r.account_workspace_records(&c.id, PERSONAL)?;
                inbox::project_all(&r, &w, Some(&c), &mut records)?;
                records.retain(|m| {
                    m.kind == "message"
                        && m.data["at"].as_i64().unwrap_or(0) >= since
                        && record_selected(m, &w)
                        && source_permitted(m, &c)
                        && source_available(m)
                });
                let critical: HashSet<String> = records
                    .iter()
                    .filter(|m| m.data["lane"] == "critical")
                    .map(|m| m.id.clone())
                    .collect();
                let aliases = me_aliases(&r, Some(&c), std::slice::from_ref(a))?;
                let addresses = graph::my_addresses(&c);
                let batch = EventBatch {
                    me_aliases: &aliases,
                    me_addresses: &addresses,
                    ..EventBatch::default()
                };
                let selector = ChannelSelector::from_trigger(&a.trigger);
                records
                    .iter()
                    .map(|m| tracked::with_stored_text(&r, &c.id, MessageIn::from_record(m)))
                    .filter(|m| trigger_fires(a, &selector, &batch, &critical, m))
                    .map(|m| item(&m.id, &m.title, &m.from_name, m.at, &m.text))
                    .collect()
            }
        };
        if matches!(
            event,
            EventKind::MeetingSoon | EventKind::MeetingEnded | EventKind::MeetingTranscriptReady
        ) {
            found.retain(|i| keywords_match(keywords, i["title"].as_str().unwrap_or("")));
        }
        found.sort_by_key(|i| {
            let at = i["at"].as_i64().unwrap_or(0);
            if *event == EventKind::MeetingSoon {
                at
            } else {
                -at
            }
        });
        Ok(answer(found, DAYS))
    }
}

#[cfg(test)]
mod tests {
    use crate::ai::command::RunSpec;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::ai::tests::{mutation, ready};
    use crate::workspace::{models::*, test_core, Core};
    use serde_json::{json, Value};
    use std::sync::Arc;

    const ACCT: &str = "acct";

    fn core(fake: &Arc<FakeRunner>, dir: &std::path::Path) -> Arc<Core> {
        let core = test_core(dir, fake.clone(), ready());
        let mut r = core.repo().unwrap();
        r.save_connection(&Connection {
            id: ACCT.into(),
            account_key: ACCT.into(),
            email: "taylor@example.test".into(),
            user_id: "me-1".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into(), "Calendars.Read".into()],
            enabled: vec!["mail".into(), "calendar".into()],
            status: "connected".into(),
            ..Default::default()
        })
        .unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some(ACCT.into());
        s.ai.default_profile = Some("claude".into());
        s.notifications = true;
        r.settings_update(&s).unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.connection_id = Some(ACCT.into());
        w.sources = json!({"all": true});
        r.save_workspace(&w).unwrap();
        let mail = |id: &str, title: &str, from: &str, ago: i64, mine: bool| Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some(ACCT.into()),
            workspace_id: None,
            source: "mail:inbox".into(),
            revision: "v1".into(),
            updated_at: now() - ago,
            data: json!({"channel": "mail", "conversationId": format!("conv-{id}"), "title": title,
                "from": "Ann Lee", "fromAddress": from, "isMine": mine, "at": now() - ago,
                "text": "Project ACME-1 needs a budget.", "providerId": format!("p-{id}")}),
        };
        for m in [
            mail(
                "m-old",
                "Budget request",
                "ann@corp.test",
                40 * 86_400,
                false,
            ),
            mail("m-1", "Budget request", "ann@corp.test", 7_200, false),
            mail("m-2", "Budget for March", "ann@corp.test", 3_600, false),
            mail("m-3", "Lunch", "ann@corp.test", 60, false),
            mail("m-4", "Budget request", "eve@other.test", 60, false),
            mail("m-5", "Budget request", "ann@corp.test", 30, true),
        ] {
            r.put_record(&m).unwrap();
        }
        drop(r);
        core
    }

    fn flow(change: Value) -> Value {
        let mut a = json!({"id": "", "name": "", "enabled": false,
            "trigger": {"kind": "event", "event": "mail_from", "senders": ["@corp.test"],
                "keywords": ["budget"], "keywordScope": "subject"},
            "read": {"triggerConversation": true}, "prompt": "Check the project code and draft a reply.",
            "deliver": {"today": true, "notify": true, "draftReply": true}});
        for (k, v) in change.as_object().unwrap() {
            a[k] = v.clone();
        }
        a
    }

    async fn ask(core: &Arc<Core>, data: Value) -> Result<Value> {
        core.request(Request {
            operation_id: None,
            ..mutation(core, Operation::AutomationTest, data)
        })
        .await
    }

    /// Everything a real run may leave behind, by kind.
    fn left(core: &Core) -> (usize, usize, usize) {
        let r = core.repo().unwrap();
        let of = |kind: &str| r.local_records("personal", kind).unwrap().len();
        (
            of("automation_run") + of("automation") + of("draft") + of("reply_draft"),
            of("twin_approval") + of("twin_activity"),
            r.jobs().unwrap().len(),
        )
    }

    #[tokio::test]
    async fn the_list_is_what_the_trigger_takes_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![]));
        let core = core(&fake, dir.path());
        let out = ask(&core, json!({"automation": flow(json!({})), "list": true}))
            .await
            .unwrap();
        let ids: Vec<&str> = out["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            ["m-2", "m-1"],
            "not old, not mine, not another sender or subject"
        );
        assert_eq!((&out["total"], &out["days"]), (&json!(2), &json!(30)));
        assert!(fake.calls().is_empty(), "listing asks nothing of Claude");
    }

    #[tokio::test]
    async fn a_test_shows_the_result_and_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![]));
        fake.push_json(json!({"title": "Codes differ",
            "summary_markdown": "The mail says **ACME-1**.", "items": [],
            "draft": "Please use the EPAM project code.", "confidence": 0.95}));
        let core = core(&fake, dir.path());
        let before = left(&core);
        for (deliver, sends) in [
            (
                json!({"today": true, "notify": true, "draftReply": true}),
                "draft",
            ),
            (json!({"writeReplyMode": "ask_approval"}), "ask"),
            (json!({"writeReplyMode": "auto_confident"}), "auto"),
        ] {
            if sends != "draft" {
                fake.push_json(
                    json!({"title": "Codes differ", "summary_markdown": "Text", "items": [],
                    "draft": "Please use the EPAM project code.", "confidence": 0.95}),
                );
            }
            let out = ask(
                &core,
                json!({"automation": flow(json!({"deliver": deliver})), "sourceId": "m-1", "testId": "t1"}),
            )
            .await
            .unwrap();
            assert_eq!(out["output"]["title"], "Codes differ");
            assert_eq!(out["reply"], "Please use the EPAM project code.");
            assert_eq!(out["sends"], sends);
            assert_eq!(
                left(&core),
                before,
                "{sends}: nothing sent, saved or queued"
            );
        }
        let specs: Vec<RunSpec> = fake.calls();
        assert!(
            specs[0].input.to_string().contains("ACME-1"),
            "Claude read the mail"
        );
    }

    #[tokio::test]
    async fn a_scheduled_draft_runs_without_an_item() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![]));
        fake.push_json(json!({"title": "Your day", "summary_markdown": "Quiet.", "items": []}));
        let core = core(&fake, dir.path());
        let before = left(&core);
        let daily = flow(
            json!({"trigger": {"kind": "schedule", "days": [1], "time": "09:00"},
            "read": {"tasksDue": true}, "deliver": {"today": true}}),
        );
        let out = ask(&core, json!({"automation": daily, "testId": "t1"}))
            .await
            .unwrap();
        assert_eq!(out["output"]["title"], "Your day");
        assert_eq!(left(&core), before);
    }

    #[tokio::test]
    async fn a_draft_that_cannot_run_says_why() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![]));
        let core = core(&fake, dir.path());
        let no_item = ask(
            &core,
            json!({"automation": flow(json!({})), "testId": "t1"}),
        )
        .await;
        assert_eq!(no_item.unwrap_err().code, "validation");
        let gone = json!({"automation": flow(json!({})), "sourceId": "nope", "testId": "t1"});
        assert_eq!(ask(&core, gone).await.unwrap_err().code, "not_found");
        let bad = flow(json!({"prompt": ""}));
        let e = ask(&core, json!({"automation": bad, "list": true}))
            .await
            .unwrap_err();
        assert_eq!(e.field.as_deref(), Some("prompt"));
        assert!(fake.calls().is_empty());
    }
}
