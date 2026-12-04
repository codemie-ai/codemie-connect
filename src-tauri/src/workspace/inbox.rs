//! Deterministic Inbox projection; human decisions are separate from provider revisions.
use super::{
    models::*,
    repository::{record_selected, Repository},
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
pub fn project(
    repo: &Repository,
    w: &Workspace,
    c: Option<&Connection>,
    records: &mut [Record],
) -> Result<()> {
    let Some(c) = c else { return Ok(()) };
    let messages = repo.provider_records(&c.id, "message")?;
    project_with(repo, w, c, records, &messages)
}

/// [`project`] reading the conversations from `messages`: every message of each conversation
/// `records` holds messages of (a delta passes just those conversations' messages).
pub fn project_with(
    repo: &Repository,
    w: &Workspace,
    c: &Connection,
    records: &mut [Record],
    messages: &[Record],
) -> Result<()> {
    let decisions: HashMap<_, _> = records
        .iter()
        .filter(|r| r.kind == "decision")
        .map(|r| {
            let mut data = r.data.clone();
            data["decisionAt"] = r.updated_at.into();
            (r.id.clone(), data)
        })
        .collect();
    let mut latest_mine: HashMap<String, i64> = HashMap::new();
    let mut latest_inbound: HashMap<String, (i64, String)> = HashMap::new();
    let mut waiting: HashMap<String, i64> = HashMap::new();
    for m in messages
        .iter()
        .filter(|m| record_selected(m, w) && super::repository::source_permitted(m, c))
    {
        let key = m.data["conversationId"].as_str().unwrap_or("").to_string();
        let at = m.data["at"].as_i64().unwrap_or(0);
        if let Some(decision) = decisions.get(&m.id).filter(|d| d["lane"] == "waiting") {
            let since = decision["waitingSince"]
                .as_i64()
                .or(decision["decisionAt"].as_i64())
                .unwrap_or(at);
            waiting
                .entry(key.clone())
                .and_modify(|v| *v = (*v).max(since))
                .or_insert(since);
        }
        if m.data["isMine"] != true {
            let value = latest_inbound
                .entry(key.clone())
                .or_insert((at, m.id.clone()));
            if at > value.0 {
                *value = (at, m.id.clone());
            }
        }

        if m.data["isMine"] == true {
            let key = m.data["conversationId"].as_str().unwrap_or("").to_string();
            let at = m.data["at"].as_i64().unwrap_or(0);
            latest_mine
                .entry(key)
                .and_modify(|v| *v = (*v).max(at))
                .or_insert(at);
        }
    }
    let chat_catalog = records
        .iter()
        .find(|r| r.kind == "catalog" && r.id == "chats")
        .map(|r| r.data.clone())
        .unwrap_or(Value::Null);
    let has_channel_messages = records.iter().any(|r| {
        r.kind == "message"
            && (r.source.starts_with("channel:") || r.data["chatKind"] == "team_channel")
    });
    let mut twin_sources: HashSet<String> = HashSet::new();
    let mut twin_convs: HashSet<String> = HashSet::new();
    let mut relevant_channel_convs: HashSet<String> = HashSet::new();
    if has_channel_messages {
        let mut collect_acted = |item: &Record| {
            if matches!(
                item.kind.as_str(),
                "draft" | "twin_approval" | "twin_activity"
            ) {
                if let Some(sid) = item.data["sourceId"].as_str().filter(|s| !s.is_empty()) {
                    twin_sources.insert(sid.to_string());
                }
                if let Some(cid) = item.data["conversationId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    twin_convs.insert(cid.to_string());
                }
                if let Some(dk) = item.data["draftKey"]
                    .as_str()
                    .and_then(|k| k.strip_prefix("chat:"))
                    .filter(|s| !s.is_empty())
                {
                    twin_convs.insert(dk.to_string());
                }
            }
            if item.kind == "message"
                && (item.data["mentionsMe"] == true || item.data["participatedInThread"] == true)
            {
                if let Some(cid) = item.data["conversationId"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                {
                    relevant_channel_convs.insert(cid.to_string());
                }
            }
        };
        for item in records.iter() {
            collect_acted(item);
        }
        for kind in ["draft", "twin_approval", "twin_activity"] {
            for item in repo.local_records(&w.id, kind)? {
                collect_acted(&item);
            }
        }
        for m in messages {
            if m.data["mentionsMe"] == true || m.data["participatedInThread"] == true {
                if let Some(cid) = m.data["conversationId"].as_str().filter(|s| !s.is_empty()) {
                    relevant_channel_convs.insert(cid.to_string());
                }
            }
            if m.data["twinRelevant"] == true
                || m.data["twinHandled"] == true
                || m.data["twinActed"] == true
                || !m.data["twinState"].is_null()
                || !m.data["twinDecision"].is_null()
                || !m.data["twinApprovalId"].is_null()
                || !m.data["twinActivityId"].is_null()
            {
                if let Some(cid) = m.data["conversationId"].as_str().filter(|s| !s.is_empty()) {
                    twin_convs.insert(cid.to_string());
                }
            }
        }
    }
    let rules = repo.local_records(&w.id, "rule")?;
    for r in records.iter_mut().filter(|r| r.kind == "message") {
        let is_channel = r.source.starts_with("channel:") || r.data["chatKind"] == "team_channel";
        if !record_selected(r, w) {
            if is_channel {
                r.data["lane"] = "low".into();
                r.data["reason"] = "Unselected channel".into();
                r.data["lifecycle"] = "filtered".into();
            }
            continue;
        }
        let decision = decisions.get(&r.id);
        let sender = r.data["fromAddress"].as_str().unwrap_or("").to_lowercase();
        // Notifications, alerts, digests and no-reply boxes: the Twin's own list.
        let automated = super::twin::triage::automated_address(&sender);
        let text = r.data["text"].as_str().unwrap_or("");
        let combined = format!("{} {text}", r.data["title"].as_str().unwrap_or("")).to_lowercase();
        let matched_rule = rules.iter().find(|rule| {
            rule.data["enabled"] != false
                && rule.data["lane"] == "critical"
                && rule.data["keyword"]
                    .as_str()
                    .is_some_and(|k| !k.is_empty() && combined.contains(&k.to_lowercase()))
                && rule.data["sender"]
                    .as_str()
                    .is_none_or(|s| s.is_empty() || s.eq_ignore_ascii_case(&sender))
        });
        let conv_id = r.data["conversationId"].as_str().unwrap_or("").to_string();
        let conv_id = conv_id.as_str();
        let replied = latest_mine
            .get(conv_id)
            .is_some_and(|at| *at > r.data["at"].as_i64().unwrap_or(0));
        let chat_id = r.source.strip_prefix("chat:").unwrap_or("");
        let one_to_one = chat_catalog["values"].as_array().is_some_and(|a| {
            a.iter()
                .any(|chat| chat["id"].as_str() == Some(chat_id) && chat["chatType"] == "oneOnOne")
        });
        let mentions_me = r.data["mentionsMe"] == true;
        let direct = mentions_me
            || one_to_one
            || r.data["to"].as_array().is_some_and(|a| {
                a.iter().any(|v| {
                    v["emailAddress"]["address"]
                        .as_str()
                        .is_some_and(|a| a.eq_ignore_ascii_case(&c.email))
                })
            });
        let actionable = combined.split_whitespace().any(|word| word.ends_with('?'))
            || [
                "can you ",
                "could you ",
                "would you ",
                "please review",
                "please confirm",
                "please approve",
                "please send",
                "please provide",
                "please check",
                "let me know",
                "your feedback",
                "your approval",
                "action required",
                "можеш ",
                "підтверд",
                "переглянь",
            ]
            .iter()
            .any(|phrase| combined.contains(phrase));
        let twin_relevant = r.data["twinRelevant"] == true;
        let participated = r.data["participatedInThread"] == true
            || (!conv_id.is_empty() && latest_mine.contains_key(conv_id));
        let twin_acted = r.data["twinHandled"] == true
            || r.data["twinActed"] == true
            || !r.data["twinState"].is_null()
            || !r.data["twinDecision"].is_null()
            || !r.data["twinApprovalId"].is_null()
            || !r.data["twinActivityId"].is_null()
            || twin_sources.contains(&r.id)
            || (!conv_id.is_empty() && twin_convs.contains(conv_id));
        let channel_relevant = mentions_me
            || twin_relevant
            || participated
            || twin_acted
            || (!conv_id.is_empty() && relevant_channel_convs.contains(conv_id))
            || decision.is_some()
            || matched_rule.is_some()
            || (!conv_id.is_empty() && waiting.contains_key(conv_id));

        let (lane, reason) = if automated {
            ("low", "Automated sender exclusion")
        } else if decision.is_some_and(|d| d["lane"] == "waiting")
            && latest_inbound.get(conv_id).is_some_and(|(at, _)| {
                *at > decision
                    .and_then(|d| d["waitingSince"].as_i64().or(d["decisionAt"].as_i64()))
                    .unwrap_or(i64::MAX)
            })
        {
            (
                "waiting",
                "A new response is available; review it before resolving Waiting",
            )
        } else if let Some(lane) = decision.and_then(|d| d["lane"].as_str()) {
            (lane, "Your manual lane override")
        } else if matched_rule.is_some() {
            ("critical", "Your critical keyword and sender rule")
        } else if r.data["isMine"] != true
            && !replied
            && waiting
                .get(conv_id)
                .is_some_and(|since| r.data["at"].as_i64().unwrap_or(0) > *since)
        {
            (
                "reply",
                "A new response in a conversation you marked Waiting",
            )
        } else if r.data["isMine"] == true {
            (
                "fyi",
                "Sent by you; move to Waiting when you choose to follow up",
            )
        } else if is_channel {
            if (mentions_me || twin_relevant || participated) && !replied {
                (
                    "reply",
                    "Watched channel thread mentioning you, matching Twin relevance, or with your participation",
                )
            } else if channel_relevant {
                (
                    "fyi",
                    if replied {
                        "A later reply from you was found"
                    } else {
                        "Handled in watched channel thread"
                    },
                )
            } else {
                ("low", "Filtered channel chatter")
            }
        } else if direct && actionable && !replied {
            (
                "reply",
                "Direct source with a request or question; no later reply found",
            )
        } else {
            (
                "fyi",
                if replied {
                    "A later reply from you was found"
                } else {
                    "Selected source; no direct request rule matched"
                },
            )
        };
        let rule_id = if decision.and_then(|d| d["lane"].as_str()) == Some("critical") {
            "manual"
        } else {
            matched_rule.map(|r| r.id.as_str()).unwrap_or("manual")
        };
        let incident = super::graph::canonical_id(
            &format!("incident:{}:{rule_id}", c.id),
            "incident",
            r.data["conversationId"].as_str().unwrap_or(&r.id),
        );
        r.data["incidentId"] = incident.clone().into();
        r.data["criticalRule"] = rule_id.into();
        r.data["lane"] = lane.into();
        r.data["reason"] = reason.into();
        r.data["responseSourceId"] = if lane == "waiting" && reason.starts_with("A new response") {
            latest_inbound
                .get(conv_id)
                .map(|(_, id)| Value::String(id.clone()))
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        r.data["lifecycle"] = if let Some(d) = decision {
            d["lifecycle"].clone()
        } else if is_channel && !channel_relevant {
            "filtered".into()
        } else {
            "open".into()
        };
        r.data["snoozedUntil"] = decision
            .map(|d| d["snoozedUntil"].clone())
            .unwrap_or(Value::Null);
        r.data["acknowledgedAt"] = records_incident(repo, &c.id, &incident)?;
        if lane == "critical" {
            if let Ok(incident) = repo.record("incident", &incident, Some(&c.id), None) {
                if incident.data["snoozedUntil"]
                    .as_i64()
                    .is_some_and(|t| t > now())
                {
                    r.data["snoozedUntil"] = incident.data["snoozedUntil"].clone();
                }
            }
        }
    }
    Ok(())
}
fn records_incident(repo: &Repository, cid: &str, id: &str) -> Result<Value> {
    Ok(repo
        .record("incident", id, Some(cid), None)
        .ok()
        .map(|r| r.data["acknowledgedAt"].clone())
        .unwrap_or(Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn channel_msg(id: &str, conv: &str, at: i64, extra: Value) -> Record {
        let mut data = json!({
            "channel": "chat",
            "chatKind": "team_channel",
            "teamId": "team-1",
            "channelId": "chan-1",
            "title": "Platform Engineering · #General",
            "text": "Deployment update on cluster B",
            "from": "Jordan Lee",
            "fromId": "u-2",
            "isMine": false,
            "mentionsMe": false,
            "at": at,
            "conversationId": conv,
        });
        if let (Some(base), Some(patch)) = (data.as_object_mut(), extra.as_object()) {
            for (k, v) in patch {
                base.insert(k.clone(), v.clone());
            }
        }
        Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("conn-1".into()),
            workspace_id: None,
            source: "channel:team-1:chan-1".into(),
            revision: "1".into(),
            updated_at: at,
            data,
        }
    }

    #[test]
    fn channel_messages_route_mentions_twin_relevant_and_participated_threads_to_reply_and_filter_chatter(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = Repository::open(&dir.path().join("db")).unwrap();
        let c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            display_name: "Alex Taylor".into(),
            email: "alex@example.test".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["ChannelMessage.Read.All".into()],
            enabled: vec!["channels".into()],
            status: "connected".into(),
            ..Default::default()
        };
        repo.save_connection(&c).unwrap();
        let mut s = repo.settings().unwrap();
        s.active_connection = Some(c.id.clone());
        repo.settings_update(&s).unwrap();
        repo.auto_bind(&c.id).unwrap();
        let w = repo.workspace("personal").unwrap();

        let mention_root = channel_msg(
            "m-mention-root",
            "channel:team-1:chan-1:r1",
            95,
            json!({"text": "Deploy window open"}),
        );
        let mentioned = channel_msg(
            "m-mention",
            "channel:team-1:chan-1:r1",
            100,
            json!({"mentionsMe": true, "text": "@Alex Ready?"}),
        );
        let mention_sibling = channel_msg(
            "m-mention-sibling",
            "channel:team-1:chan-1:r1",
            105,
            json!({"text": "Logs attached for context"}),
        );
        let twin_rel = channel_msg(
            "m-twin",
            "channel:team-1:chan-1:r2",
            110,
            json!({"twinRelevant": true}),
        );
        let my_earlier = channel_msg(
            "m-mine",
            "channel:team-1:chan-1:r3",
            120,
            json!({"isMine": true}),
        );
        let followup_in_my_thread =
            channel_msg("m-followup", "channel:team-1:chan-1:r3", 130, json!({}));
        let twin_handled = channel_msg(
            "m-handled",
            "channel:team-1:chan-1:r4",
            140,
            json!({"twinHandled": true}),
        );
        let part_flag_root = channel_msg(
            "m-part-root",
            "channel:team-1:chan-1:r6",
            142,
            json!({"text": "Thread started earlier"}),
        );
        let part_flag_msg = channel_msg(
            "m-part-flag",
            "channel:team-1:chan-1:r6",
            145,
            json!({"participatedInThread": true}),
        );
        let noisy_chatter = channel_msg(
            "m-noise",
            "channel:team-1:chan-1:r5",
            150,
            json!({"text": "Can someone check staging?"}),
        );

        let mut records = vec![
            mention_root,
            mentioned,
            mention_sibling,
            twin_rel,
            my_earlier,
            followup_in_my_thread,
            twin_handled,
            part_flag_root,
            part_flag_msg,
            noisy_chatter,
        ];
        for r in &records {
            repo.put_record(r).unwrap();
        }

        project(&repo, &w, Some(&c), &mut records).unwrap();

        let by_id = |id: &str| records.iter().find(|r| r.id == id).unwrap();
        assert_eq!(by_id("m-mention-root").data["lane"], "fyi");
        assert_eq!(by_id("m-mention-root").data["lifecycle"], "open");

        assert_eq!(by_id("m-mention").data["lane"], "reply");
        assert_eq!(by_id("m-mention").data["lifecycle"], "open");

        assert_eq!(by_id("m-mention-sibling").data["lane"], "fyi");
        assert_eq!(by_id("m-mention-sibling").data["lifecycle"], "open");

        assert_eq!(by_id("m-twin").data["lane"], "reply");
        assert_eq!(by_id("m-twin").data["lifecycle"], "open");

        assert_eq!(by_id("m-mine").data["lane"], "fyi");
        assert_eq!(by_id("m-mine").data["lifecycle"], "open");

        assert_eq!(by_id("m-followup").data["lane"], "reply");
        assert_eq!(by_id("m-followup").data["lifecycle"], "open");

        assert_eq!(by_id("m-handled").data["lifecycle"], "open");
        assert_ne!(by_id("m-handled").data["lane"], "reply");

        assert_eq!(by_id("m-part-root").data["lane"], "fyi");
        assert_eq!(by_id("m-part-root").data["lifecycle"], "open");
        assert_eq!(by_id("m-part-flag").data["lane"], "reply");
        assert_eq!(by_id("m-part-flag").data["lifecycle"], "open");

        assert_eq!(by_id("m-noise").data["lifecycle"], "filtered");
        assert_ne!(by_id("m-noise").data["lane"], "reply");
    }
}
