//! Deterministic Inbox projection; human decisions are separate from provider revisions.
use super::{
    automations::{
        approval::{unapproved, ApprovalIndex},
        current_stage_flagged, hours_in_effect, list_tracked, tracked_deadline, Automation,
        StageKind, TrackedItem,
    },
    models::*,
    prompts::conversation_key,
    repository::{record_selected, Repository, CHAT_LANES},
    working_hours::{spans, WorkingHours},
};
use chrono_tz::Tz;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

/// Preloaded side-tables for [`project_in_memory`] so callers can project outside the repository lock.
pub struct InboxInputs {
    pub rules: Vec<Record>,
    pub incidents: Vec<Record>,
    pub acted: Vec<Record>,
    /// The connection's and workspace's tracked items by conversation key, each with the flow
    /// that owns it (`None` once the flow is gone).
    pub tracked: HashMap<String, (TrackedItem, Option<Automation>)>,
    /// Tracked conversation keys whose flow's latest run sent an outcome's reply automatically.
    pub auto_sent: HashSet<String>,
    /// Tracked conversation keys whose item is "Set without your approval"
    /// (`approval::unapproved`).
    pub flagged: HashSet<String>,
    /// The workspace's working hours and time zone (Settings), and the projection's clock in unix
    /// seconds: tracked deadlines are read against these.
    pub hours: WorkingHours,
    pub zone: Tz,
    pub now: i64,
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
    let items = list_tracked(repo, &c.id, &w.id);
    // With Workflows off no item has a flow, so none shows as tracked.
    let flows: HashMap<String, Automation> = if items.is_empty() || !repo.workflows_on() {
        HashMap::new()
    } else {
        repo.local_records(&w.id, "automation")?
            .into_iter()
            .filter_map(|rec| {
                let mut a: Automation = serde_json::from_value(rec.data).ok()?;
                a.id = rec.id;
                Some((a.id.clone(), a))
            })
            .collect()
    };
    let (auto_sent, flagged) = if items.is_empty() {
        (HashSet::new(), HashSet::new())
    } else {
        let runs = repo.local_records(&w.id, "automation_run")?;
        let activities = repo.local_records(&w.id, "twin_activity")?;
        let all: Vec<Automation> = flows.values().cloned().collect();
        let index = ApprovalIndex::from_records(&runs, &activities, &all);
        let at = now();
        let flagged = items
            .iter()
            .filter(|i| {
                flows.get(&i.automation_id).is_some_and(|f| {
                    let approved =
                        index.approved_request_sends(&i.automation_id, &i.conversation_key);
                    unapproved(i, f, approved, at)
                })
            })
            .map(|i| i.conversation_key.clone())
            .collect();
        (auto_sent_keys(&runs), flagged)
    };
    let tracked = items
        .into_iter()
        .map(|i| {
            let flow = flows.get(&i.automation_id).cloned();
            (i.conversation_key.clone(), (i, flow))
        })
        .collect();
    let settings = repo.settings()?;
    Ok(InboxInputs {
        rules,
        incidents,
        acted,
        tracked,
        auto_sent,
        flagged,
        zone: settings.time_zone.parse().unwrap_or(chrono_tz::UTC),
        hours: settings.working_hours,
        now: now(),
    })
}

/// The conversation keys whose newest `ok` run (per flow) carries an outcome and delivered its
/// reply (`reply_sent`). Only an automatic outcome send writes that; the outcome's current
/// send mode is not read, so a later switch to "Ask me" keeps the mark.
fn auto_sent_keys(runs: &[Record]) -> HashSet<String> {
    let mut latest: HashMap<(&str, &str), &Record> = HashMap::new();
    for r in runs.iter().filter(|r| r.data["status"] == "ok") {
        let (Some(flow), Some(key)) = (
            r.data["automationId"].as_str(),
            r.data["conversationKey"].as_str(),
        ) else {
            continue;
        };
        let at = |r: &Record| (r.data["startedAt"].as_i64().unwrap_or(0), r.id.clone());
        if latest.get(&(flow, key)).is_none_or(|old| at(r) > at(old)) {
            latest.insert((flow, key), r);
        }
    }
    latest
        .into_iter()
        .filter(|(_, r)| {
            r.data["outcomeId"].is_string()
                && r.data["delivered"]
                    .as_array()
                    .is_some_and(|d| d.iter().any(|x| x == "reply_sent"))
        })
        .map(|((flow, key), _)| format!("{flow}\u{0}{key}"))
        .collect()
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
    let now_ts = inputs.now;
    let tracked: HashMap<&str, _> = inputs
        .tracked
        .iter()
        .map(|(k, (item, flow))| {
            let flagged = inputs.flagged.contains(k);
            let cur = current_stage_flagged(item, flow.as_ref(), now_ts, flagged);
            (k.as_str(), (item, flow, cur, flagged))
        })
        .collect();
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
        // The relevance flows that kept the post, with "Also show in the Inbox" on.
        let kept_reason = kept_by_reason(&r.data["keptBy"]);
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
            } else if let Some(reason) = &kept_reason {
                ("fyi", reason.clone())
            } else {
                ("low", "Channel talk that doesn't involve you".into())
            }
        } else if direct && actionable && !replied {
            (
                "reply",
                "Sent to you with a question or request; you haven't replied".into(),
            )
        } else if let (false, Some(reason)) = (replied, &kept_reason) {
            ("fyi", reason.clone())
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
        // A tracked conversation: only the row of the item's latest message takes the stage's
        // lane, unless the user chose its lane (a lane move or Done) after the item's opening and
        // manual move. Acknowledge and snooze choose no lane. A decision saved before `laneAt`
        // was recorded counts from its last write when it holds a lane or is done.
        let item = tracked.get(conversation_key(r).as_str());
        let stage_lane = item.and_then(|(item, flow, cur, _)| {
            if cur.hidden || r.id != item.last_source_id {
                return None;
            }
            let decided_at = decision.and_then(|d| {
                d["laneAt"].as_i64().or_else(|| {
                    (d["lane"].is_string() || d["lifecycle"] == "archived")
                        .then(|| d["decisionAt"].as_i64())
                        .flatten()
                })
            });
            if decided_at
                .is_some_and(|at| at > item.opened_at && at > item.manual_at.unwrap_or(i64::MIN))
            {
                return None;
            }
            let critical = flow
                .as_ref()
                .and_then(|f| f.track.as_ref())
                .is_some_and(|t| t.critical);
            match cur.kind {
                StageKind::NeedsUs if critical => Some("critical"),
                StageKind::NeedsUs => Some("reply"),
                StageKind::Waiting => Some("waiting"),
                StageKind::Done => Some("low"),
            }
        });
        let (lane, reason) = match (stage_lane, item) {
            (Some(stage), Some((_, flow, cur, _))) => {
                new_response = false;
                let flow = flow.as_ref();
                let label = flow
                    .and_then(|f| f.track.as_ref())
                    .and_then(|t| t.stages.iter().find(|s| s.id == cur.stage_id))
                    .map_or(cur.stage_id.as_str(), |s| s.label.as_str());
                let name = flow.map_or("a workflow", |f| f.name.as_str());
                (stage, format!("Tracked by {name}: {label}"))
            }
            _ => (lane, reason),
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
        r.data["criticalRule"] = match item {
            Some((item, _, _, _)) if stage_lane == Some("critical") => {
                format!("tracked:{}", item.automation_id).into()
            }
            _ => rule_id.into(),
        };
        if let Some((item, flow, cur, flagged)) = item {
            r.data["trackedItemId"] = item.conversation_key.clone().into();
            r.data["trackedFlow"] = item.automation_id.clone().into();
            r.data["trackedStage"] = cur.stage_id.clone().into();
            r.data["trackedKind"] = serde_json::to_value(cur.kind).unwrap_or_default();
            if cur.hidden {
                r.data["trackedHidden"] = true.into();
            }
            if cur.quiet {
                r.data["trackedQuiet"] = true.into();
            }
            if inputs.auto_sent.contains(&format!(
                "{}\u{0}{}",
                item.automation_id, item.conversation_key
            )) {
                r.data["trackedAutoSent"] = true.into();
            }
            if *flagged {
                r.data["trackedFlag"] = "unapproved".into();
            }
            if let Some((start, d)) =
                tracked_deadline(item, flow.as_ref(), &inputs.hours, inputs.zone, inputs.now)
            {
                // `limit_mins` is set: `tracked_deadline` returned a deadline for this flow.
                let track = flow.as_ref().and_then(|f| f.track.as_ref());
                let hours = track.map_or(&inputs.hours, |t| hours_in_effect(t, &inputs.hours));
                let to = d.due_at.max(inputs.now) + 7 * 86_400;
                r.data["trackedDueAt"] = d.due_at.into();
                r.data["trackedClockStart"] = start.into();
                r.data["trackedSpans"] = spans(hours, inputs.zone, start, to)
                    .into_iter()
                    .map(|(s, e)| json!([s, e]))
                    .collect::<Vec<_>>()
                    .into();
            }
        }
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
        } else if is_channel && !channel_relevant && kept_reason.is_none() {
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

/// Whether a projected critical row raises alerts: incidents, reminders and Critical-trigger runs.
/// A tracked-critical row (`criticalRule: "tracked:<flowId>"`) is display only.
pub fn raises_alerts(m: &Record) -> bool {
    m.data["lane"] == "critical"
        && !m.data["criticalRule"]
            .as_str()
            .is_some_and(|r| r.starts_with("tracked:"))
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
/// already (`data.lane` and `data.threadAnswered` set). A tracked row (`trackedItemId`) counts by
/// its stage kind, once per item, under the lane of the item's newest listed row, whatever
/// `isMine`, `threadAnswered` and `acknowledgedAt` say. A `trackedHidden` row (its flow switched
/// off, done over a week, or quiet) hides only the tracking: it counts as an untracked row, by
/// its lane.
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
    let listed = |m: &&Record| {
        m.kind == "message"
            && !truthy(&m.data["deleted"])
            && m.data["lifecycle"] != "archived"
            && !m.data["snoozedUntil"]
                .as_f64()
                .is_some_and(|until| until > now as f64)
    };
    let is_tracked =
        |m: &Record| truthy(&m.data["trackedItemId"]) && !truthy(&m.data["trackedHidden"]);
    let mut tracked: HashMap<&str, &Record> = HashMap::new();
    for m in messages.iter().filter(listed).filter(|m| is_tracked(m)) {
        let Some(item) = m.data["trackedItemId"].as_str() else {
            continue;
        };
        if m.data["trackedKind"] != "needs_us" {
            continue;
        }
        let at = |r: &Record| r.data["at"].as_f64().unwrap_or(0.0);
        let newest = tracked.entry(item).or_insert(m);
        if at(m) > at(newest) {
            *newest = m;
        }
    }
    let visible = messages.iter().filter(listed).filter(|m| {
        !is_tracked(m) && !truthy(&m.data["isMine"]) && !truthy(&m.data["threadAnswered"])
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
    let tracked_critical = tracked
        .values()
        .filter(|m| m.data["lane"] == "critical")
        .count();
    Attention {
        critical: (critical.len() + tracked_critical) as u32,
        reply: (reply.difference(&critical).count() + tracked.len() - tracked_critical) as u32,
    }
}

/// "Kept by <flow>, <flow>": the Inbox reason of a post relevance flows kept (`keptBy`), in the
/// order they kept it; `None` when none did.
fn kept_by_reason(kept_by: &Value) -> Option<String> {
    let names: Vec<&str> = kept_by
        .as_array()?
        .iter()
        .filter_map(|k| k["name"].as_str().or(k["flowId"].as_str()))
        .filter(|n| !n.is_empty())
        .collect();
    (!names.is_empty()).then(|| format!("Kept by {}", names.join(", ")))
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

    // Tracked items (spec 2026-12-17-flow-blocks-tracked-state, Approach 4-5).

    const NOW: i64 = 1_000;

    /// `records` projected for an account that reads channels and chats (all sources).
    fn project_channel(mut records: Vec<Record>) -> Vec<Record> {
        let dir = tempfile::tempdir().unwrap();
        let mut repo = Repository::open(&dir.path().join("db")).unwrap();
        let c = Connection {
            id: "conn-1".into(),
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
        for r in &records {
            repo.put_record(r).unwrap();
        }
        project(&repo, &w, Some(&c), &mut records).unwrap();
        records
    }

    fn kept_by(names: &[(&str, &str)]) -> Value {
        names
            .iter()
            .map(|(id, name)| json!({"flowId": id, "name": name}))
            .collect()
    }

    #[test]
    fn kept_post_lane_fyi_reason_names_every_flow() {
        let mut chat = channel_msg(
            "m-chat",
            "chat:19:llm@thread.v2",
            130,
            json!({"chatKind": "group", "keptBy": kept_by(&[("f1", "LLM digest")])}),
        );
        chat.source = "chat:19:llm@thread.v2".into();
        let rows = project_channel(vec![
            channel_msg(
                "m-kept",
                "channel:team-1:chan-1:r1",
                120,
                json!({"text": "GPT-9 is out", "keptBy": kept_by(&[("f1", "LLM digest"), ("f2", "Releases")])}),
            ),
            chat,
        ]);
        let d = &rows.iter().find(|r| r.id == "m-kept").unwrap().data;
        assert_eq!(d["lane"], "fyi");
        assert_eq!(d["reason"], "Kept by LLM digest, Releases");
        assert_eq!(d["lifecycle"], "open");
        let d = &rows.iter().find(|r| r.id == "m-chat").unwrap().data;
        assert_eq!(d["lane"], "fyi");
        assert_eq!(d["reason"], "Kept by LLM digest");
    }

    #[test]
    fn kept_by_after_channel_rules_before_channel_talk() {
        let kept = kept_by(&[("f1", "LLM digest")]);
        let rows = project_channel(vec![
            channel_msg(
                "m-mention",
                "channel:team-1:chan-1:r1",
                100,
                json!({"mentionsMe": true, "keptBy": kept}),
            ),
            channel_msg(
                "m-twin",
                "channel:team-1:chan-1:r2",
                110,
                json!({"twinRelevant": true, "keptBy": kept}),
            ),
            channel_msg(
                "m-talk",
                "channel:team-1:chan-1:r3",
                120,
                json!({"keptBy": kept}),
            ),
        ]);
        let d = |id: &str| rows.iter().find(|r| r.id == id).unwrap().data.clone();
        assert_eq!(d("m-mention")["lane"], "reply");
        assert_eq!(d("m-mention")["reason"], "Mentions you in a channel thread");
        assert_eq!(d("m-twin")["lane"], "reply");
        assert_eq!(d("m-talk")["lane"], "fyi");
        assert_eq!(d("m-talk")["reason"], "Kept by LLM digest");
        assert_eq!(d("m-talk")["lifecycle"], "open");
    }

    #[test]
    fn unkept_chatter_keeps_today_lane() {
        let rows = project_channel(vec![
            channel_msg("m-noise", "channel:team-1:chan-1:r5", 150, json!({})),
            channel_msg(
                "m-empty",
                "channel:team-1:chan-1:r6",
                160,
                json!({"keptBy": []}),
            ),
        ]);
        for r in &rows {
            assert_eq!(r.data["lane"], "low");
            assert_eq!(r.data["reason"], "Channel talk that doesn't involve you");
            assert_eq!(r.data["lifecycle"], "filtered");
        }
    }

    fn flow_record(enabled: bool, critical: bool) -> Record {
        Record {
            id: "flow-1".into(),
            kind: "automation".into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: "1".into(),
            updated_at: 1,
            data: json!({
                "name": "Budget", "enabled": enabled,
                "track": {
                    "stages": [
                        {"id": "needs", "label": "Needs you", "kind": "needs_us"},
                        {"id": "wait", "label": "Waiting", "kind": "waiting"},
                        {"id": "set", "label": "Set", "kind": "done"}
                    ],
                    "critical": critical
                }
            }),
        }
    }

    fn item_record(conn: &str, key: &str, stage: &str, last: &str, extra: Value) -> Record {
        let mut data = json!({
            "automationId": "flow-1", "conversationKey": key, "stageId": stage,
            "stageSince": 100, "openedAt": 100, "lastMessageAt": 120,
            "lastSourceId": last, "title": "Q3 budget", "channel": "mail",
        });
        for (k, v) in extra.as_object().into_iter().flatten() {
            data[k] = v.clone();
        }
        Record {
            id: key.into(),
            kind: "tracked_item".into(),
            connection_id: Some(conn.into()),
            workspace_id: Some("personal".into()),
            source: "tracked".into(),
            revision: "1".into(),
            updated_at: 1,
            data,
        }
    }

    fn decision(id: &str, lane: &str, at: i64) -> Record {
        Record {
            id: id.into(),
            kind: "decision".into(),
            connection_id: Some("conn-1".into()),
            workspace_id: Some("personal".into()),
            source: "decision".into(),
            revision: "1".into(),
            updated_at: at,
            data: json!({"lane": lane, "lifecycle": "open"}),
        }
    }

    /// Mail rows `(id, conversation, at, mine, text)` projected over `stored` (flows and tracked
    /// items) plus `extra` records (decisions), at `NOW`.
    fn project_tracked(
        stored: &[Record],
        rows: &[(&str, &str, i64, bool, &str)],
        extra: Vec<Record>,
    ) -> Vec<Record> {
        project_tracked_at(stored, rows, extra, NOW)
    }

    /// [`project_tracked`] with the projection's clock injected as `at`.
    fn project_tracked_at(
        stored: &[Record],
        rows: &[(&str, &str, i64, bool, &str)],
        extra: Vec<Record>,
        at: i64,
    ) -> Vec<Record> {
        project_tracked_hours(stored, rows, extra, at, None)
    }

    /// [`project_tracked_at`] with Settings › Working hours set to `hours` when given.
    fn project_tracked_hours(
        stored: &[Record],
        rows: &[(&str, &str, i64, bool, &str)],
        extra: Vec<Record>,
        at: i64,
        hours: Option<WorkingHours>,
    ) -> Vec<Record> {
        let _clock = crate::workspace::models::pin_now(NOW);
        let dir = tempfile::tempdir().unwrap();
        let mut repo = Repository::open(&dir.path().join("db")).unwrap();
        let mut on = repo.settings().unwrap();
        on.workflows = true;
        repo.settings_update(&on).unwrap();
        let c = Connection {
            id: "conn-1".into(),
            email: "alex@example.test".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into()],
            enabled: vec!["mail".into()],
            status: "connected".into(),
            ..Default::default()
        };
        repo.save_connection(&c).unwrap();
        let mut s = repo.settings().unwrap();
        s.active_connection = Some(c.id.clone());
        if let Some(h) = hours {
            s.working_hours = h;
        }
        repo.settings_update(&s).unwrap();
        repo.auto_bind(&c.id).unwrap();
        for r in stored {
            repo.put_record(r).unwrap();
        }
        let w = repo.workspace("personal").unwrap();
        let mut records: Vec<Record> = rows
            .iter()
            .map(|(id, conv, at, mine, text)| Record {
                id: (*id).into(),
                kind: "message".into(),
                connection_id: Some(c.id.clone()),
                workspace_id: None,
                source: "mail:inbox".into(),
                revision: "1".into(),
                updated_at: *at,
                data: json!({
                    "channel": "mail", "title": "Q3 budget", "text": text,
                    "from": if *mine { "Alex Taylor" } else { "Sam Park" },
                    "isMine": mine, "mentionsMe": !mine, "at": at,
                    "conversationId": conv,
                }),
            })
            .collect();
        records.extend(extra);
        let mut inputs = load_inputs(&repo, &w, &c, false).unwrap();
        inputs.now = at;
        project_in_memory(&w, &c, &mut records, None, &inputs);
        records.retain(|r| r.kind == "message");
        records
    }

    fn row<'a>(rows: &'a [Record], id: &str) -> &'a Value {
        &rows.iter().find(|r| r.id == id).unwrap().data
    }

    #[test]
    fn older_rows_keep_lane_last_row_reply() {
        let rows = project_tracked(
            &[
                flow_record(true, false),
                item_record("conn-1", "mail:conv-1", "needs", "c", json!({})),
            ],
            &[
                ("a", "conv-1", 100, false, "Can you set the budget?"),
                ("b", "conv-1", 110, true, "Looking into it"),
                ("c", "conv-1", 120, false, "Thanks"),
            ],
            vec![],
        );
        assert_eq!(
            row(&rows, "c")["lane"],
            "reply",
            "the last row takes the stage"
        );
        assert_eq!(
            row(&rows, "a")["lane"],
            "fyi",
            "an older row keeps today's lane"
        );
        for id in ["a", "b", "c"] {
            let d = row(&rows, id);
            assert_eq!(d["trackedItemId"], "mail:conv-1");
            assert_eq!(d["trackedFlow"], "flow-1");
            assert_eq!(d["trackedStage"], "needs");
            assert_eq!(d["trackedKind"], "needs_us");
            assert!(d.get("trackedHidden").is_none() && d.get("trackedQuiet").is_none());
        }
        assert_eq!(
            attention_count(&rows, NOW).total(),
            1,
            "once per conversation"
        );
    }

    #[test]
    fn done_item_last_row_leaves_the_lanes() {
        let rows = project_tracked(
            &[
                flow_record(true, false),
                item_record("conn-1", "mail:conv-1", "set", "c", json!({})),
            ],
            &[
                ("a", "conv-1", 100, false, "Can you set the budget?"),
                ("c", "conv-1", 120, false, "Can you confirm?"),
            ],
            vec![],
        );
        assert_eq!(row(&rows, "c")["trackedKind"], "done");
        assert_eq!(
            row(&rows, "c")["lane"],
            "low",
            "done: out of the open lanes"
        );
        assert_eq!(
            row(&rows, "a")["lane"],
            "reply",
            "an older row keeps today's lane"
        );
        assert_eq!(attention_count(&rows, NOW).total(), 0, "done never counts");
    }

    #[test]
    fn old_decision_loses_newer_wins() {
        let rows = project_tracked(
            &[
                flow_record(true, false),
                item_record("conn-1", "mail:conv-1", "needs", "old", json!({})),
                item_record(
                    "conn-1",
                    "mail:conv-2",
                    "needs",
                    "new",
                    json!({"manualStageId": "needs", "manualAt": 150}),
                ),
            ],
            &[
                ("old", "conv-1", 120, false, "Thanks"),
                ("new", "conv-2", 120, false, "Thanks"),
            ],
            vec![decision("old", "fyi", 50), decision("new", "fyi", 300)],
        );
        assert_eq!(row(&rows, "old")["lane"], "reply", "older than openedAt");
        assert_eq!(
            row(&rows, "new")["lane"],
            "fyi",
            "newer than openedAt and manualAt"
        );
    }

    #[test]
    fn acknowledge_or_snooze_keeps_the_stage_lane() {
        let mut acked = decision("c", "", 300);
        acked.data = json!({"lane": null, "lifecycle": "open", "acknowledgedAt": 300});
        let mut moved = decision("d", "fyi", 300);
        moved.data["laneAt"] = 300.into();
        let rows = project_tracked(
            &[
                flow_record(true, false),
                item_record("conn-1", "mail:conv-1", "needs", "c", json!({})),
                item_record("conn-1", "mail:conv-2", "needs", "d", json!({})),
            ],
            &[
                ("c", "conv-1", 120, false, "Thanks"),
                ("d", "conv-2", 120, false, "Thanks"),
            ],
            vec![acked, moved],
        );
        assert_eq!(row(&rows, "c")["lane"], "reply", "no lane was chosen");
        assert_eq!(row(&rows, "d")["lane"], "fyi", "a lane move wins");
    }

    #[test]
    fn other_connection_items_ignored() {
        let rows = project_tracked(
            &[
                flow_record(true, false),
                item_record("conn-2", "mail:conv-1", "wait", "c", json!({})),
            ],
            &[("c", "conv-1", 120, false, "Can you set the budget?")],
            vec![],
        );
        let d = row(&rows, "c");
        assert!(d.get("trackedItemId").is_none(), "{d}");
        assert_eq!(d["lane"], "reply", "today's chain");
    }

    #[test]
    fn tracked_critical_no_incident_no_trigger() {
        let rows = project_tracked(
            &[
                flow_record(true, true),
                item_record("conn-1", "mail:conv-1", "needs", "c", json!({})),
            ],
            &[("c", "conv-1", 120, false, "Thanks")],
            vec![],
        );
        let m = rows.iter().find(|r| r.id == "c").unwrap();
        assert_eq!(m.data["lane"], "critical");
        assert_eq!(m.data["criticalRule"], "tracked:flow-1");
        assert!(
            !raises_alerts(m),
            "no incident, reminder or Critical trigger"
        );
        let mut ruled = m.clone();
        ruled.data["criticalRule"] = "manual".into();
        assert!(raises_alerts(&ruled));
    }

    fn run_record(id: &str, key: &str, started: i64, outcome: bool, delivered: Value) -> Record {
        let mut data = json!({
            "automationId": "flow-1", "conversationKey": key, "status": "ok",
            "startedAt": started, "delivered": delivered,
        });
        if outcome {
            data["outcomeId"] = "approve".into();
            data["outcomeReason"] = "Under the limit.".into();
        }
        Record {
            id: id.into(),
            kind: "automation_run".into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: "1".into(),
            updated_at: started,
            data,
        }
    }

    fn auto_sent_of(runs: Vec<Record>) -> bool {
        let mut stored = vec![
            flow_record(true, false),
            item_record("conn-1", "mail:conv-1", "wait", "c", json!({})),
        ];
        stored.extend(runs);
        let rows = project_tracked(&stored, &[("c", "conv-1", 120, false, "Thanks")], vec![]);
        row(&rows, "c")["trackedAutoSent"] == true
    }

    #[test]
    fn tracked_row_marks_auto_sent_from_latest_run() {
        assert!(auto_sent_of(vec![run_record(
            "r1",
            "mail:conv-1",
            200,
            true,
            json!(["reply_sent"])
        )]));
    }

    #[test]
    fn tracked_row_not_marked_when_latest_run_held() {
        let sent = run_record("r1", "mail:conv-1", 200, true, json!(["reply_sent"]));
        let held = run_record("r2", "mail:conv-1", 300, true, json!(["approval_held"]));
        assert!(!auto_sent_of(vec![sent.clone(), held]));
        // A run with no outcome, or with a send but no outcome, never marks the row.
        assert!(!auto_sent_of(vec![run_record(
            "r3",
            "mail:conv-1",
            200,
            false,
            json!(["reply_sent"])
        )]));
        // Another conversation's run does not either.
        assert!(!auto_sent_of(vec![run_record(
            "r4",
            "mail:conv-2",
            200,
            true,
            json!(["reply_sent"])
        )]));
        assert!(!auto_sent_of(vec![]));
    }

    #[test]
    fn tracked_row_keeps_auto_sent_after_outcome_switched_to_ask_me() {
        let mut flow = flow_record(true, false);
        flow.data["outcomes"] =
            json!([{"id": "approve", "name": "Approve", "sendMode": "ask_approval"}]);
        let rows = project_tracked(
            &[
                flow,
                item_record("conn-1", "mail:conv-1", "wait", "c", json!({})),
                run_record("r1", "mail:conv-1", 200, true, json!(["reply_sent"])),
            ],
            &[("c", "conv-1", 120, false, "Thanks")],
            vec![],
        );
        assert_eq!(row(&rows, "c")["trackedAutoSent"], true);
    }

    /// A done row of the Budget flow, whose Approve outcome approves the request, with the
    /// item's `extra` fields and the `runs` stored beside it, projected at `at`.
    fn flag_row(extra: Value, runs: Vec<Record>, at: i64) -> Value {
        let mut flow = flow_record(true, false);
        flow.data["outcomes"] = json!([{"id": "approve", "name": "Approve", "when": "w",
            "replyInstruction": "r", "sendMode": "ask_approval", "approvesRequest": true}]);
        let mut stored = vec![
            flow,
            item_record("conn-1", "mail:conv-1", "set", "c", extra),
        ];
        stored.extend(runs);
        let rows = project_tracked_at(&stored, &[("c", "conv-1", 120, false, "Set.")], vec![], at);
        row(&rows, "c").clone()
    }

    #[test]
    fn tracked_row_flag_set_without_approval() {
        let d = flag_row(json!({"doneAt": 120}), vec![], NOW);
        assert_eq!(d["trackedFlag"], "unapproved");
        // The user's own Done never flags.
        let own = flag_row(json!({"doneAt": 120, "manualStageId": "set"}), vec![], NOW);
        assert!(own.get("trackedFlag").is_none());
        // An approved and sent Approve reply before the done: no flag.
        let mut approved = run_record("r1", "mail:conv-1", 100, true, json!([]));
        approved.data["replySentAt"] = 110.into();
        let ok = flag_row(json!({"doneAt": 120}), vec![approved], NOW);
        assert!(ok.get("trackedFlag").is_none());
        // Cleared: no flag.
        let cleared = flag_row(json!({"doneAt": 120, "flagClearedAt": 500}), vec![], NOW);
        assert!(cleared.get("trackedFlag").is_none());
    }

    #[test]
    fn flagged_done_row_not_hidden_after_a_week() {
        let late = 120 + 8 * 86_400;
        let d = flag_row(json!({"doneAt": 120}), vec![], late);
        assert_eq!(d["trackedFlag"], "unapproved");
        assert!(d.get("trackedHidden").is_none(), "{d}");
        // Once cleared, the week runs from the clear.
        let cleared = flag_row(
            json!({"doneAt": 120, "flagClearedAt": late - 86_400}),
            vec![],
            late,
        );
        assert!(cleared.get("trackedHidden").is_none());
        let old = flag_row(json!({"doneAt": 120, "flagClearedAt": 200}), vec![], late);
        assert_eq!(old["trackedHidden"], true);
    }

    #[test]
    fn hidden_item_row_counts_as_untracked() {
        let rows = project_tracked(
            &[
                flow_record(false, false),
                item_record("conn-1", "mail:conv-1", "wait", "c", json!({})),
            ],
            &[("c", "conv-1", 120, false, "Can you set the budget?")],
            vec![],
        );
        let d = row(&rows, "c");
        assert_eq!(d["trackedHidden"], true);
        assert!(d.get("trackedQuiet").is_none());
        assert_eq!(d["lane"], "reply", "no stage lane: today's chain");
        assert_eq!(
            attention_count(&rows, NOW).total(),
            1,
            "a switched-off flow hides only its tracking: the reply counts as untracked"
        );
    }

    #[test]
    fn tracked_row_shows_stage_badge_only() {
        let kept = Record {
            id: "c".into(),
            kind: "message".into(),
            connection_id: Some("conn-1".into()),
            workspace_id: None,
            source: "mail:inbox".into(),
            revision: "1".into(),
            updated_at: 120,
            data: json!({"channel": "mail", "title": "Q3 budget", "text": "Thanks",
                "from": "Sam Park", "isMine": false, "mentionsMe": true, "at": 120,
                "conversationId": "conv-1", "keptBy": [{"flowId": "f9", "name": "LLM digest"}]}),
        };
        let rows = project_tracked(
            &[
                flow_record(true, false),
                item_record("conn-1", "mail:conv-1", "needs", "c", json!({})),
            ],
            &[("a", "conv-1", 100, false, "Can you set the budget?")],
            vec![kept],
        );
        let d = row(&rows, "c");
        assert_eq!(d["lane"], "reply");
        assert_eq!(d["reason"], "Tracked by Budget: Needs you");
        assert_eq!(d["trackedStage"], "needs");
    }

    #[test]
    fn untracked_rows_unchanged() {
        let messages = [
            ("t", "conv-1", 120, false, "Thanks"),
            ("u1", "conv-2", 100, false, "Can you set the budget?"),
            ("u2", "conv-2", 110, true, "Looking into it"),
        ];
        let plain = project_tracked(&[flow_record(true, true)], &messages, vec![]);
        let tracked = project_tracked(
            &[
                flow_record(true, true),
                item_record("conn-1", "mail:conv-1", "needs", "t", json!({})),
            ],
            &messages,
            vec![],
        );
        for id in ["u1", "u2"] {
            assert_eq!(
                serde_json::to_string(row(&plain, id)).unwrap(),
                serde_json::to_string(row(&tracked, id)).unwrap()
            );
        }
        assert_ne!(row(&plain, "t"), row(&tracked, "t"));
    }

    /// A tracked flow whose Track step has a response limit of `mins` working minutes.
    fn limited_flow(mins: i64) -> Record {
        let mut f = flow_record(true, false);
        f.data["track"]["limitMins"] = mins.into();
        f
    }

    #[test]
    fn limited_row_has_due_clock_spans() {
        // 1970-01-01 is a Thursday: the default hours open at 09:00 UTC (32400).
        let now = 40_000;
        let rows = project_tracked_at(
            &[
                limited_flow(60),
                item_record("conn-1", "mail:conv-1", "needs", "c", json!({})),
            ],
            &[("c", "conv-1", 120, false, "Thanks")],
            vec![],
            now,
        );
        let d = row(&rows, "c");
        assert_eq!(d["trackedClockStart"], 100);
        assert_eq!(d["trackedDueAt"], 32_400 + 3_600);
        let spans = d["trackedSpans"].as_array().unwrap();
        assert_eq!(spans[0], json!([32_400, 32_400 + 9 * 3_600]));
        assert!(spans.len() >= 5, "a week ahead of now: {spans:?}");
        assert!(spans.iter().all(|s| s[0].as_i64() < s[1].as_i64()));
    }

    #[test]
    fn unlimited_row_has_no_new_fields() {
        let rows = project_tracked(
            &[
                flow_record(true, false),
                item_record("conn-1", "mail:conv-1", "needs", "c", json!({})),
            ],
            &[("c", "conv-1", 120, false, "Thanks")],
            vec![],
        );
        let d = row(&rows, "c");
        for k in ["trackedDueAt", "trackedClockStart", "trackedSpans"] {
            assert!(d.get(k).is_none(), "{k}: {d}");
        }
    }

    #[test]
    fn lanes_and_attention_unchanged_when_overdue() {
        let mut critical = limited_flow(60);
        critical.data["track"]["critical"] = true.into();
        let stored = [
            critical,
            item_record("conn-1", "mail:conv-1", "needs", "c", json!({})),
        ];
        let msgs = [("c", "conv-1", 120, false, "Thanks")];
        let early = project_tracked_at(&stored, &msgs, vec![], 1_000);
        let late = project_tracked_at(&stored, &msgs, vec![], 400_000);
        let (e, l) = (row(&early, "c"), row(&late, "c"));
        assert!(l["trackedDueAt"].as_i64().unwrap() < 400_000, "overdue");
        assert_eq!(l["lane"], "critical");
        for k in [
            "lane",
            "reason",
            "criticalRule",
            "trackedStage",
            "trackedKind",
        ] {
            assert_eq!(e[k], l[k], "{k}");
        }
        assert_eq!(
            attention_count(&early, NOW).total(),
            attention_count(&late, NOW).total(),
            "overdue does not change the count"
        );
    }

    /// Thursday-only hours from `start` to `end` (1970-01-01 is a Thursday).
    fn thursday(start: &str, end: &str) -> WorkingHours {
        WorkingHours {
            days: vec![4],
            start: start.into(),
            end: end.into(),
        }
    }

    #[test]
    fn limited_row_follows_flow_override_hours() {
        let mut f = limited_flow(60);
        f.data["track"]["workingHours"] = serde_json::to_value(thursday("12:00", "14:00")).unwrap();
        let rows = project_tracked_at(
            &[
                f,
                item_record("conn-1", "mail:conv-1", "needs", "c", json!({})),
            ],
            &[("c", "conv-1", 120, false, "Thanks")],
            vec![],
            40_000,
        );
        let d = row(&rows, "c");
        assert_eq!(d["trackedDueAt"], 43_200 + 3_600);
        assert_eq!(d["trackedSpans"][0], json!([43_200, 50_400]));
    }

    #[test]
    fn limited_row_follows_settings_hours() {
        let rows = project_tracked_hours(
            &[
                limited_flow(60),
                item_record("conn-1", "mail:conv-1", "needs", "c", json!({})),
            ],
            &[("c", "conv-1", 120, false, "Thanks")],
            vec![],
            40_000,
            Some(thursday("10:00", "12:00")),
        );
        let d = row(&rows, "c");
        assert_eq!(d["trackedDueAt"], 36_000 + 3_600);
        assert_eq!(d["trackedSpans"][0], json!([36_000, 43_200]));
    }
}
