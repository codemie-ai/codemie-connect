//! Deterministic Inbox projection; human decisions are separate from provider revisions.
use super::{
    models::*,
    repository::{record_selected, Repository, CHAT_LANES},
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

/// Preloaded side-tables for [`project_in_memory`] so callers can project outside the repository lock.
pub struct InboxInputs {
    pub rules: Vec<Record>,
    pub incidents: Vec<Record>,
    pub acted: Vec<Record>,
}

pub fn has_channel_messages_in(records: &[Record]) -> bool {
    records.iter().any(|r| {
        r.kind == "message"
            && (r.source.starts_with("channel:") || r.data["chatKind"] == "team_channel")
    })
}

pub fn load_inputs(
    repo: &Repository,
    w: &Workspace,
    c: &Connection,
    include_channel_acted: bool,
) -> Result<InboxInputs> {
    let rules = repo.local_records(&w.id, "rule")?;
    let incidents = repo.provider_records(&c.id, "incident")?;
    let mut acted = Vec::new();
    if include_channel_acted {
        for kind in ["draft", "twin_approval", "twin_activity"] {
            acted.extend(repo.local_records(&w.id, kind)?);
        }
    }
    Ok(InboxInputs {
        rules,
        incidents,
        acted,
    })
}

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

/// [`project`] when `records` already contains every selected message of the workspace (such as a
/// full snapshot), avoiding a second full-table message read.
pub fn project_all(
    repo: &Repository,
    w: &Workspace,
    c: Option<&Connection>,
    records: &mut [Record],
) -> Result<()> {
    let Some(c) = c else { return Ok(()) };
    let inputs = load_inputs(repo, w, c, has_channel_messages_in(records))?;
    project_in_memory(w, c, records, None, &inputs);
    Ok(())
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
    let inputs = load_inputs(repo, w, c, has_channel_messages_in(records))?;
    project_in_memory(w, c, records, Some(messages), &inputs);
    Ok(())
}

/// Pure in-memory Inbox projection; performs no database reads so callers can release the
/// repository mutex before projecting large message slices.
pub fn project_in_memory(
    w: &Workspace,
    c: &Connection,
    records: &mut [Record],
    messages: Option<&[Record]>,
    inputs: &InboxInputs,
) {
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
    // Each thread's newest message (deleted ones left out): when, and whether it is yours.
    let mut newest: HashMap<String, (i64, bool)> = HashMap::new();
    let scan_source: &[Record] = messages.unwrap_or(records);
    for m in scan_source.iter().filter(|m| {
        m.kind == "message" && record_selected(m, w) && super::repository::source_permitted(m, c)
    }) {
        let key = thread_key(m);
        let at = m.data["at"].as_i64().unwrap_or(0);
        if m.data["deleted"] != true {
            let mine = m.data["isMine"] == true;
            let entry = newest.entry(key.clone()).or_insert((at, mine));
            if at > entry.0 || (at == entry.0 && mine) {
                *entry = (at, mine);
            }
        }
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
            latest_mine
                .entry(key)
                .and_modify(|v| *v = (*v).max(at))
                .or_insert(at);
        }
    }
    let mut one_to_one_ids: HashSet<String> = HashSet::new();
    if let Some(chat_catalog) = records
        .iter()
        .find(|r| r.kind == "catalog" && r.id == "chats")
    {
        if let Some(arr) = chat_catalog.data["values"].as_array() {
            for chat in arr {
                if chat["chatType"] == "oneOnOne" {
                    if let Some(cid) = chat["id"].as_str() {
                        one_to_one_ids.insert(cid.to_string());
                    }
                }
            }
        }
    } else if let Some(lanes_rec) = records
        .iter()
        .find(|r| r.kind == "catalog" && r.id == CHAT_LANES)
    {
        // Stored as `{ "oneOnOne": [...] }` by `Repository::commit_chat_catalog`.
        if let Some(arr) = lanes_rec.data["oneOnOne"].as_array() {
            for v in arr {
                if let Some(cid) = v.as_str() {
                    one_to_one_ids.insert(cid.to_string());
                }
            }
        }
    }
    let has_channel_messages = has_channel_messages_in(records);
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
        for item in &inputs.acted {
            collect_acted(item);
        }
        for m in scan_source.iter().filter(|m| m.kind == "message") {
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
    let compiled_rules: Vec<(&str, String, Option<String>)> = inputs
        .rules
        .iter()
        .filter(|rule| rule.data["enabled"] != false && rule.data["lane"] == "critical")
        .filter_map(|rule| {
            let kw = rule.data["keyword"]
                .as_str()
                .filter(|k| !k.is_empty())?
                .to_lowercase();
            let sender = rule.data["sender"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_lowercase);
            Some((rule.id.as_str(), kw, sender))
        })
        .collect();
    let mut incidents_by_id: HashMap<String, (Value, Option<i64>)> = HashMap::new();
    for inc in &inputs.incidents {
        incidents_by_id.insert(
            inc.id.clone(),
            (
                inc.data["acknowledgedAt"].clone(),
                inc.data["snoozedUntil"].as_i64(),
            ),
        );
    }
    for rec in records.iter().filter(|r| r.kind == "incident") {
        incidents_by_id.entry(rec.id.clone()).or_insert_with(|| {
            (
                rec.data["acknowledgedAt"].clone(),
                rec.data["snoozedUntil"].as_i64(),
            )
        });
    }
    let now_ts = now();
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
        let matched_rule = compiled_rules.iter().find(|(_, kw, rule_sender)| {
            combined.contains(kw.as_str()) && rule_sender.as_ref().is_none_or(|s| s == &sender)
        });
        let matched_rule_id = matched_rule.map(|(rid, _, _)| *rid);
        let conv_id = r.data["conversationId"].as_str().unwrap_or("").to_string();
        let conv_id = conv_id.as_str();
        let thread = thread_key(r);
        let replied = latest_mine
            .get(&thread)
            .is_some_and(|at| *at > r.data["at"].as_i64().unwrap_or(0));
        let chat_id = r.source.strip_prefix("chat:").unwrap_or("");
        let one_to_one = !chat_id.is_empty() && one_to_one_ids.contains(chat_id);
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
            || (!conv_id.is_empty() && latest_mine.contains_key(&thread));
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
            || matched_rule_id.is_some()
            || (!conv_id.is_empty() && waiting.contains_key(&thread));

        // Why the message is in its lane, in the user's words and as specific as Connect knows:
        // the reader shows it beside the lane badge.
        let mut new_response = false;
        let (lane, reason): (&str, String) = if automated {
            ("low", "Sent from an automated address".into())
        } else if decision.is_some_and(|d| d["lane"] == "waiting")
            && latest_inbound.get(&thread).is_some_and(|(at, _)| {
                *at > decision
                    .and_then(|d| d["waitingSince"].as_i64().or(d["decisionAt"].as_i64()))
                    .unwrap_or(i64::MAX)
            })
        {
            new_response = true;
            (
                "waiting",
                "A new reply came while you were waiting on this".into(),
            )
        } else if let Some(lane) = decision.and_then(|d| d["lane"].as_str()) {
            (lane, "You moved it here".into())
        } else if let Some((_, kw, rule_sender)) = matched_rule {
            (
                "critical",
                match rule_sender {
                    Some(from) => format!("Critical rule: \u{201c}{kw}\u{201d} from {from}"),
                    None => format!("Critical rule: \u{201c}{kw}\u{201d} in the subject or text"),
                },
            )
        } else if r.data["isMine"] != true
            && !replied
            && waiting
                .get(&thread)
                .is_some_and(|since| r.data["at"].as_i64().unwrap_or(0) > *since)
        {
            (
                "reply",
                "A new reply in a conversation you were waiting on".into(),
            )
        } else if r.data["isMine"] == true {
            (
                "fyi",
                "You sent it; move it to Waiting to track the answer".into(),
            )
        } else if is_channel {
            if (mentions_me || twin_relevant || participated) && !replied {
                (
                    "reply",
                    if mentions_me {
                        "Mentions you in a channel thread"
                    } else if participated {
                        "A channel thread you posted in"
                    } else {
                        "Your Twin marked this thread as relevant"
                    }
                    .into(),
                )
            } else if channel_relevant {
                (
                    "fyi",
                    if replied {
                        "You already replied"
                    } else {
                        "A channel thread you follow; nothing asked of you"
                    }
                    .into(),
                )
            } else {
                ("low", "Channel talk that doesn't involve you".into())
            }
        } else if direct && actionable && !replied {
            (
                "reply",
                "Sent to you with a question or request; you haven't replied".into(),
            )
        } else {
            (
                "fyi",
                if replied {
                    "You already replied"
                } else {
                    "No question or request for you"
                }
                .into(),
            )
        };
        let rule_id = if decision.and_then(|d| d["lane"].as_str()) == Some("critical") {
            "manual"
        } else {
            matched_rule_id.unwrap_or("manual")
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
        r.data["responseSourceId"] = if new_response {
            latest_inbound
                .get(&thread)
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
        // Your reply is the thread's newest message: it is answered, and leaves the Inbox until
        // someone else writes in it.
        r.data["threadAnswered"] = newest.get(&thread).is_some_and(|(_, mine)| *mine).into();
        r.data["snoozedUntil"] = decision
            .map(|d| d["snoozedUntil"].clone())
            .unwrap_or(Value::Null);
        let stored_inc = incidents_by_id.get(incident.as_str());
        r.data["acknowledgedAt"] = stored_inc
            .map(|(ack, _)| ack.clone())
            .unwrap_or(Value::Null);
        if lane == "critical" {
            if let Some((_, Some(snoozed))) = stored_inc {
                if *snoozed > now_ts {
                    r.data["snoozedUntil"] = (*snoozed).into();
                }
            }
        }
    }
}

/// A message's thread: its conversation (an Outlook conversation, a Teams chat or channel
/// thread), or the message alone when it has none. Done and answered apply to a whole thread.
pub fn thread_key(m: &Record) -> String {
    match m.data["conversationId"].as_str().filter(|c| !c.is_empty()) {
        Some(conversation) => conversation.to_string(),
        None => format!("message:{}", m.id),
    }
}

/// The Inbox "needs you" count, split by lane. A conversation in both counts once, under
/// `critical`; `reply` holds only Needs reply conversations with no unacknowledged critical message.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Attention {
    pub critical: u32,
    pub reply: u32,
}

impl Attention {
    pub fn total(&self) -> u32 {
        self.critical + self.reply
    }
}

/// The Inbox "needs you" count: a port of `attentionSplit` (ui/workspace/selectors.js), kept
/// equal by `ui/test/fixtures/attention-parity.json`. Unacknowledged critical messages plus
/// replies, one per Teams chat, a chat with a critical message counted once, under critical.
/// Your own messages and threads you answered last never count. `messages` must be projected
/// already (`data.lane` and `data.threadAnswered` set).
pub fn attention_count(messages: &[Record], now: i64) -> Attention {
    // JavaScript truthiness, as the window reads these fields.
    fn truthy(v: &Value) -> bool {
        match v {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
            Value::String(s) => !s.is_empty(),
            _ => true,
        }
    }
    let key = |m: &Record| -> String {
        if m.data["channel"] == "chat" {
            let conversation = m.data["conversationId"].as_str().unwrap_or("");
            let id = if conversation.is_empty() {
                m.source.as_str()
            } else {
                conversation
            };
            format!("chat:{id}")
        } else {
            m.id.clone()
        }
    };
    let visible = messages.iter().filter(|m| {
        m.kind == "message"
            && !truthy(&m.data["deleted"])
            && !truthy(&m.data["isMine"])
            && !truthy(&m.data["threadAnswered"])
            && m.data["lifecycle"] != "archived"
            && !m.data["snoozedUntil"]
                .as_f64()
                .is_some_and(|until| until > now as f64)
    });
    let mut critical = HashSet::new();
    let mut reply = HashSet::new();
    for m in visible {
        match m.data["lane"].as_str() {
            Some("critical") if !truthy(&m.data["acknowledgedAt"]) => {
                critical.insert(key(m));
            }
            Some("reply") => {
                reply.insert(key(m));
            }
            _ => {}
        }
    }
    Attention {
        critical: critical.len() as u32,
        reply: reply.difference(&critical).count() as u32,
    }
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

    fn parity_fixture() -> (Vec<Record>, u32) {
        let doc: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../ui/test/fixtures/attention-parity.json"
        )))
        .unwrap();
        let records = serde_json::from_value(doc["records"].clone()).unwrap();
        (records, doc["expected"].as_u64().unwrap() as u32)
    }

    fn split_of(v: &Value) -> Attention {
        Attention {
            critical: v["critical"].as_u64().unwrap() as u32,
            reply: v["reply"].as_u64().unwrap() as u32,
        }
    }

    #[test]
    fn attention_count_matches_the_shared_fixture() {
        let (records, expected) = parity_fixture();
        let doc: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../ui/test/fixtures/attention-parity.json"
        )))
        .unwrap();
        let count = attention_count(&records, now());
        assert_eq!(count, split_of(&doc["split"]));
        assert_eq!(count.total(), expected);
        for case in doc["cases"].as_array().unwrap() {
            let records: Vec<Record> = serde_json::from_value(case["records"].clone()).unwrap();
            assert_eq!(
                attention_count(&records, now()),
                split_of(&case["split"]),
                "{}",
                case["name"]
            );
        }
    }

    #[test]
    fn a_snooze_ending_counts_again() {
        let (records, _) = parity_fixture();
        let mut m = records.into_iter().find(|r| r.id == "reply-mail").unwrap();
        m.data["snoozedUntil"] = 2_000.into();
        let one = std::slice::from_ref(&m);
        assert_eq!(attention_count(one, 1_999).total(), 0);
        assert_eq!(attention_count(one, 2_001).total(), 1);
    }

    #[test]
    fn a_question_in_a_one_to_one_chat_needs_a_reply_when_only_the_compact_catalog_is_loaded() {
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
            enabled: vec!["chats".into()],
            status: "connected".into(),
            ..Default::default()
        };
        repo.save_connection(&c).unwrap();
        let mut s = repo.settings().unwrap();
        s.active_connection = Some(c.id.clone());
        repo.settings_update(&s).unwrap();
        repo.auto_bind(&c.id).unwrap();
        let w = repo.workspace("personal").unwrap();
        let question = Record {
            id: "m-dm".into(),
            kind: "message".into(),
            connection_id: Some(c.id.clone()),
            workspace_id: None,
            source: "chat:chat-1".into(),
            revision: "1".into(),
            updated_at: 100,
            data: json!({
                "channel": "chat",
                "title": "Jordan Lee",
                "text": "Can you check the deploy logs?",
                "from": "Jordan Lee",
                "fromId": "u-2",
                "isMine": false,
                "mentionsMe": false,
                "at": 100,
                "conversationId": "chat-1",
            }),
        };
        // The compact catalog as `Repository::commit_chat_catalog` stores it.
        let lanes = Record {
            id: CHAT_LANES.into(),
            kind: "catalog".into(),
            connection_id: Some(c.id.clone()),
            workspace_id: None,
            source: "catalog".into(),
            revision: "1".into(),
            updated_at: 100,
            data: json!({ "oneOnOne": ["chat-1"] }),
        };
        let mut records = vec![question, lanes];
        let inputs = load_inputs(&repo, &w, &c, has_channel_messages_in(&records)).unwrap();
        project_in_memory(&w, &c, &mut records, None, &inputs);
        assert_eq!(records[0].data["lane"], "reply");
    }

    /// A projection over mail and Teams messages: `(id, conversation, at, mine)`; an empty
    /// conversation is none.
    fn project_threads(messages: &[(&str, &str, i64, bool)]) -> Vec<Record> {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = Repository::open(&dir.path().join("db")).unwrap();
        let c = Connection {
            id: "conn-1".into(),
            email: "alex@example.test".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into(), "Chat.Read".into()],
            enabled: vec!["mail".into(), "chats".into()],
            status: "connected".into(),
            ..Default::default()
        };
        repo.save_connection(&c).unwrap();
        let mut s = repo.settings().unwrap();
        s.active_connection = Some(c.id.clone());
        repo.settings_update(&s).unwrap();
        repo.auto_bind(&c.id).unwrap();
        let w = repo.workspace("personal").unwrap();
        let mut records: Vec<Record> = messages
            .iter()
            .map(|(id, conv, at, mine)| {
                let chat = conv.starts_with("chat:");
                let mut data = json!({
                    "channel": if chat { "chat" } else { "mail" },
                    "title": "Q3 budget", "text": "Can you check the numbers?",
                    "from": if *mine { "Alex Taylor" } else { "Sam Park" },
                    "isMine": mine, "mentionsMe": !mine, "at": at,
                });
                if !conv.is_empty() {
                    data["conversationId"] = (*conv).into();
                }
                Record {
                    id: (*id).into(),
                    kind: "message".into(),
                    connection_id: Some(c.id.clone()),
                    workspace_id: None,
                    source: if chat {
                        conv.to_string()
                    } else {
                        "mail:inbox".into()
                    },
                    revision: "1".into(),
                    updated_at: *at,
                    data,
                }
            })
            .collect();
        let inputs = load_inputs(&repo, &w, &c, false).unwrap();
        project_in_memory(&w, &c, &mut records, None, &inputs);
        records
    }

    #[test]
    fn a_thread_whose_newest_message_is_yours_is_answered_until_someone_writes_again() {
        let records = project_threads(&[
            // Mail: Sam asked, you answered last (from Outlook or Connect).
            ("q", "conv-1", 100, false),
            ("a", "conv-1", 110, true),
            // Teams: you answered, then Sam wrote again.
            ("c1", "chat:c", 100, false),
            ("c2", "chat:c", 110, true),
            ("c3", "chat:c", 120, false),
            // No conversation id: each message is a thread of its own.
            ("solo", "", 90, false),
            ("solo-mine", "", 200, true),
        ]);
        let answered =
            |id: &str| records.iter().find(|r| r.id == id).unwrap().data["threadAnswered"].clone();
        assert_eq!(answered("q"), true);
        assert_eq!(answered("a"), true);
        assert_eq!(answered("c1"), false);
        assert_eq!(answered("c2"), false);
        assert_eq!(answered("c3"), false);
        assert_eq!(
            answered("solo"),
            false,
            "another thread's reply answers nothing"
        );
        assert_eq!(answered("solo-mine"), true);
        let lane = |id: &str| records.iter().find(|r| r.id == id).unwrap().data["lane"].clone();
        assert_eq!(lane("c3"), "reply", "a newer question brings the chat back");
        assert_eq!(
            lane("solo"),
            "reply",
            "another thread's reply is not an answer"
        );
        // Neither an answered thread nor your own message counts as needing you.
        assert_eq!(attention_count(&records, now()).total(), 2, "c3 and solo");
    }
}
