//! Outward actions require a short-lived, content-bound native review record.
use super::automations::Mention;
use super::{graph, mail_html, models::*, repository, schedules, Core};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

/// What a reply-all destination check reads of the source mail.
const REPLY_ALL_SELECT: &str = "id,subject,from,replyTo,toRecipients,ccRecipients,changeKey";

fn segment(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

/// Extracts the calendar ID from a URL like "/me/calendars/{calendarId}/events", decoded as
/// `segment` encoded it, so it matches the ID the regular sync uses.
fn extract_calendar_id_from_url(url: &str) -> Option<String> {
    let parts: Vec<&str> = url.split('/').collect();
    // Expected format: .../me/calendars/{id}/events
    if parts.len() >= 5
        && parts[parts.len() - 3] == "calendars"
        && parts[parts.len() - 1] == "events"
    {
        // `segment` encodes `&` and `=`, so the segment parses as one key.
        return url::form_urlencoded::parse(parts[parts.len() - 2].as_bytes())
            .next()
            .map(|(id, _)| id.into_owned());
    }
    None
}
pub(in crate::workspace) fn address(s: &str) -> Result<&str> {
    if s.len() > 254
        || s.contains(['\r', '\n', '<', '>', ' '])
        || !s
            .split_once('@')
            .is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.ends_with('.'))
    {
        return Err(WorkspaceError::new(
            "validation",
            "Enter complete recipient email addresses.",
        ));
    }
    Ok(s)
}

pub fn mail_reply_endpoint(provider_id: &str, reply_all: bool) -> String {
    let verb = if reply_all { "replyAll" } else { "reply" };
    graph::endpoint(&format!("/me/messages/{}/{verb}", segment(provider_id)))
}

pub fn channel_reply_endpoint(team_id: &str, channel_id: &str, root_message_id: &str) -> String {
    graph::endpoint(&format!(
        "/teams/{}/channels/{}/messages/{}/replies",
        segment(team_id),
        segment(channel_id),
        segment(root_message_id)
    ))
}

pub(in crate::workspace) fn recipient_email(entry: &Value) -> Option<&str> {
    entry["emailAddress"]["address"]
        .as_str()
        .or_else(|| entry["address"].as_str())
        .or_else(|| entry.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// The unique To and Cc addresses of a mail message, the user's own included.
pub fn unique_mail_recipients(message_data: &Value) -> usize {
    let mut seen = std::collections::HashSet::new();
    for key in ["to", "cc", "toRecipients", "ccRecipients"] {
        if let Some(list) = message_data[key].as_array() {
            for item in list {
                if let Some(addr) = recipient_email(item) {
                    seen.insert(addr.to_ascii_lowercase());
                }
            }
        }
    }
    seen.len()
}

/// Reply all when To and Cc hold 2 to 8 addresses, the user's included (so To: you, Cc: one
/// other is Reply all; To: you alone is a reply), unless `reply_all` says otherwise.
pub fn resolve_mail_reply_all(message_data: &Value, reply_all: Option<bool>) -> bool {
    reply_all.unwrap_or_else(|| (2..=8).contains(&unique_mail_recipients(message_data)))
}

/// What a Teams reply's review is called: the chat's topic, else the chat as the Inbox names
/// it (a one-to-one chat has no topic), so Decisions never lists an untitled "Prepared action".
fn chat_review_title(details: &Value, source: &Record) -> String {
    details["topic"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .or_else(|| {
            source.data["title"]
                .as_str()
                .map(str::trim)
                .filter(|t| !t.is_empty())
        })
        .unwrap_or("Teams chat")
        .to_string()
}

/// The drafts a reply replaced, once it went out: the user's (`manual:<source>`) and Claude's for
/// that conversation (`ai:<draft key>`), each when it says what was sent or was written before the
/// send, so the reply box offers neither the sent words (a second Send would repeat them) nor an
/// answer the person already gave another way. A draft written while it was on its way stays.
fn forget_sent_drafts(
    r: &mut repository::Repository,
    c: &Connection,
    wid: &str,
    action: &Record,
) -> Result<()> {
    let Some(sid) = action.data["sourceId"].as_str() else {
        return Ok(());
    };
    let sent = action.data["review"]["body"].as_str().unwrap_or("").trim();
    if sent.is_empty() {
        return Ok(());
    }
    let sent_at = action.data["dispatchedAt"].as_i64().unwrap_or(0);
    let replaced = |d: &Record| {
        d.updated_at <= sent_at || d.data["text"].as_str().unwrap_or("").trim() == sent
    };
    let manual = format!("manual:{sid}");
    if r.record("draft", &manual, None, Some(wid))
        .is_ok_and(|d| replaced(&d))
    {
        r.delete_local("draft", &manual, wid)?;
    }
    if let Ok(source) = r.record("message", sid, Some(&c.id), None) {
        let ai = format!("ai:{}", super::ai_jobs::draft_key(&source));
        if r.record("draft", &ai, Some(&c.id), Some(wid))
            .is_ok_and(|d| replaced(&d))
        {
            r.delete_record("draft", &ai, &c.id, wid)?;
        }
    }
    Ok(())
}

/// A reply that went out answers its conversation: every message of the source's thread is
/// marked done in the workspace it was sent from, as Done on one of them does.
fn mark_answered_thread_done(
    r: &mut repository::Repository,
    c: &Connection,
    wid: &str,
    action: &Record,
) -> Result<()> {
    if !matches!(
        action.data["kind"].as_str(),
        Some("mail_reply" | "chat_reply" | "channel_reply")
    ) {
        return Ok(());
    }
    let Some(sid) = action.data["sourceId"].as_str() else {
        return Ok(());
    };
    mark_thread_done(r, c, wid, sid)
}

/// Marks every message of the thread of message `sid` done in workspace `wid`, as Done on one
/// of them does: a reply that went out (from the Inbox or Reply Twin) answers its conversation.
pub(in crate::workspace) fn mark_thread_done(
    r: &mut repository::Repository,
    c: &Connection,
    wid: &str,
    sid: &str,
) -> Result<()> {
    let w = r.workspace(wid)?;
    let mut items = r.account_workspace_records(&c.id, wid)?;
    super::inbox::project_all(r, &w, Some(c), &mut items)?;
    let Some(source) = items.iter().find(|m| m.kind == "message" && m.id == sid) else {
        return Ok(());
    };
    let mut done = std::collections::HashSet::new();
    let writes = super::thread_lifecycle(&items, source, c, &w, &"archived".into(), &mut done);
    if !writes.is_empty() {
        r.put_records(&writes)?;
    }
    Ok(())
}

/// What an action whose request may have reached Microsoft says.
const MAYBE_SENT: &str = "The request may have reached Microsoft. Check Outlook or Teams before preparing another action; this action will not retry automatically.";

/// How a confirmed action ended, from its send's result (`Err(_, false)`: refused before the
/// request left): `succeeded` (`accepted` for mail), `rejected` when nothing went out, else
/// `unknown_outcome`, with the sentence Activity shows.
fn send_outcome(
    kind: Option<&str>,
    result: &std::result::Result<Value, (WorkspaceError, bool)>,
) -> (&'static str, String) {
    match result {
        Ok(_) if kind == Some("mail_reply") => (
            "accepted",
            "Sent. Outlook accepted it; that does not confirm delivery.".into(),
        ),
        Ok(_) if kind == Some("event") => ("succeeded", "Created in Outlook.".into()),
        Ok(_) => ("succeeded", "Sent in Teams.".into()),
        // Refused before anything went out, or Microsoft refused it: the person reviews it again.
        Err((e, false)) => ("rejected", e.message.clone()),
        Err((e, true))
            if matches!(
                e.code.as_str(),
                "permission_required" | "needs_login" | "throttled"
            ) =>
        {
            ("rejected", e.message.clone())
        }
        Err(_) => ("unknown_outcome", MAYBE_SENT.into()),
    }
}

/// Who an Outlook reply goes to: the message's `replyTo`, else its sender, exactly as
/// Microsoft returns them for the source message. Never taken from a draft or from Claude.
pub(super) fn reply_recipients(message: &Value) -> Vec<Value> {
    message["replyTo"]
        .as_array()
        .filter(|a| !a.is_empty())
        .cloned()
        .unwrap_or_else(|| vec![message["from"].clone()])
}

fn reply_all_recipients(message: &Value, me_email: &str) -> Vec<Value> {
    reply_all_recipients_for(message, &[me_email.to_string()])
}

/// Who a reply-all to `message` goes to: [`reply_recipients`], then its To and Cc, each address
/// once (compared lower-cased) and every one of `me` (the user's addresses) left out of To and Cc.
pub(in crate::workspace) fn reply_all_recipients_for(message: &Value, me: &[String]) -> Vec<Value> {
    let (to, cc) = reply_all_to_and_cc(message, me);
    to.into_iter().chain(cc).collect()
}

/// Reply all's To (the sender or `replyTo`, then the message's To) and Cc, each address once and
/// every one of `me` (the user's addresses) left out, as Outlook addresses it.
fn reply_all_to_and_cc(message: &Value, me: &[String]) -> (Vec<Value>, Vec<Value>) {
    let is_me = |addr: &str| me.iter().any(|m| addr.eq_ignore_ascii_case(m.trim()));
    let mut seen = std::collections::HashSet::new();
    let mut to = Vec::new();
    for entry in reply_recipients(message) {
        if let Some(addr) = recipient_email(&entry) {
            if seen.insert(addr.to_ascii_lowercase()) {
                to.push(entry);
            }
        } else {
            to.push(entry);
        }
    }
    let mut cc = Vec::new();
    for (key, out) in [("toRecipients", &mut to), ("ccRecipients", &mut cc)] {
        if let Some(list) = message[key].as_array() {
            for entry in list {
                if let Some(addr) = recipient_email(entry) {
                    if !is_me(addr) && seen.insert(addr.to_ascii_lowercase()) {
                        out.push(entry.clone());
                    }
                }
            }
        }
    }
    (to, cc)
}

/// Who a follow-up to the user's own Outlook message goes to: its To and its Cc, each address
/// once and the user's own left out, so Microsoft never addresses the reply to the user.
fn follow_up_recipients(message: &Value, me_email: &str) -> (Vec<Value>, Vec<Value>) {
    let me = me_email.trim();
    let mut seen = std::collections::HashSet::new();
    let mut pick = |key: &str| -> Vec<Value> {
        message[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| {
                recipient_email(entry).is_some_and(|addr| {
                    !addr.eq_ignore_ascii_case(me) && seen.insert(addr.to_ascii_lowercase())
                })
            })
            .cloned()
            .collect()
    };
    let to = pick("toRecipients");
    let cc = pick("ccRecipients");
    (to, cc)
}

impl Core {
    pub(super) async fn prepare_action(&self, req: &Request) -> Result<Value> {
        let (w, c) = self.active_workspace(req, true)?;
        let c = c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft first."))?;
        let policy = self.repo()?.policy(Some(&w.id), Some(&c.id))?;
        let kind = required(&req.data, "kind", 30)?;
        let action_id = req.operation_id.clone().unwrap_or_else(id);
        let mut source_id = None;
        let mut source_revision = None;
        let (cap, url, body, review) = match kind {
            "event" => {
                let cal = required(&req.data, "calendarId", 2000)?;
                if !self.repo()?.calendar_selected(&w, &c.id, cal) {
                    return Err(WorkspaceError::new(
                        "permission_required",
                        "Select this calendar in workspace sources first.",
                    ));
                }
                let cal_url = graph::endpoint(&format!(
                    "/me/calendars/{}?$select=id,name,canEdit",
                    segment(cal)
                ));
                graph::validate_graph_url(&cal_url)?;
                let calendar = self.graph_reads.get(self, &c, &cal_url).await?;
                if calendar["canEdit"] != true {
                    return Err(WorkspaceError::new(
                        "permission_required",
                        "This calendar is read only. Open Outlook to make changes.",
                    ));
                }
                let title = required(&req.data, "title", 250)?;
                let zone = required(&req.data, "timeZone", 100)?;
                let start = schedules::event_time(
                    required(&req.data, "start", 30)?,
                    zone,
                    req.data["startOffset"].as_i64(),
                )?;
                let end = schedules::event_time(
                    required(&req.data, "end", 30)?,
                    zone,
                    req.data["endOffset"].as_i64(),
                )?;
                if graph::timestamp(&end) <= graph::timestamp(&start) {
                    return Err(WorkspaceError::new(
                        "validation",
                        "Event end must be after its start.",
                    ));
                }
                let mut attendees = Vec::new();
                if let Some(values) = req.data["attendees"].as_array() {
                    if values.len() > 50 {
                        return Err(WorkspaceError::new(
                            "validation",
                            "Use at most 50 attendees.",
                        ));
                    }
                    for v in values {
                        let email = address(v.as_str().unwrap_or(""))?;
                        attendees.push(json!({"emailAddress":{"address":email},"type":"required"}));
                    }
                }
                let text = req.data["body"].as_str().unwrap_or("");
                if text.len() > 20000 {
                    return Err(WorkspaceError::new(
                        "validation",
                        "Event description is too long.",
                    ));
                }
                let is_online_meeting = req.data["isOnlineMeeting"].as_bool().unwrap_or(false);
                let mut body = json!({"subject":title,"start":{"dateTime":start.trim_end_matches("+00:00"),"timeZone":"UTC"},"end":{"dateTime":end.trim_end_matches("+00:00"),"timeZone":"UTC"},"body":{"contentType":"text","content":text},"attendees":attendees,"transactionId":action_id});
                if is_online_meeting {
                    body["isOnlineMeeting"] = json!(true);
                    body["onlineMeetingProvider"] = json!("teamsForBusiness");
                }
                let body = body;
                (
                    "calendar_write",
                    graph::endpoint(&format!("/me/calendars/{}/events", segment(cal))),
                    body,
                    json!({"title":title,"start":start,"end":end,"timeZone":zone,"calendar":calendar["name"],"attendees":attendees,"body":text,"invitesAttendees":!attendees.is_empty()}),
                )
            }
            "mail_reply" | "chat_reply" | "channel_reply" => {
                let rid = required(&req.data, "sourceId", 2000)?;
                let source = self.repo()?.record("message", rid, Some(&c.id), None)?;
                if !repository::source_available(&source)
                    || !repository::source_permitted(&source, &c)
                    || !repository::record_selected(&source, &w)
                {
                    return Err(WorkspaceError::new(
                        "permission_required",
                        "This conversation is not selected for this workspace.",
                    ));
                }
                let text = required(&req.data, "body", 20000)?;
                let provider_id = required(&source.data, "providerId", 2000)?;
                source_id = Some(rid.to_string());
                source_revision = Some(source.revision.clone());
                if kind == "mail_reply" && source.data["channel"] != "mail" {
                    return Err(WorkspaceError::new(
                        "validation",
                        "Choose an Outlook message.",
                    ));
                }
                if kind == "mail_reply" && source.data["isMine"] == true {
                    // Your own message is followed up: Reply all, addressed to its To and Cc
                    // without you, whatever Reply to sender or Reply all says.
                    let msg_url = graph::endpoint(&format!(
                        "/me/messages/{}?$select=id,subject,from,replyTo,toRecipients,ccRecipients,changeKey",
                        segment(provider_id)
                    ));
                    graph::validate_graph_url(&msg_url)?;
                    let message = self.graph_reads.get(self, &c, &msg_url).await?;
                    let (to, cc) = follow_up_recipients(&message, &c.email);
                    if to.is_empty() && cc.is_empty() {
                        return Err(WorkspaceError::new(
                            "validation",
                            "This message has no other recipients to follow up with.",
                        ));
                    }
                    let (mut to, cc) = (to, cc);
                    let mut recipients: Vec<Value> = to.iter().chain(&cc).cloned().collect();
                    for r in &recipients {
                        address(r["emailAddress"]["address"].as_str().unwrap_or(""))?;
                    }
                    let composed = self
                        .mail_format(&source.data, &c.email, &recipients)
                        .compose(text);
                    let mentioned = mail_html::not_among(&composed.mentioned, &recipients);
                    to.extend(mentioned.iter().cloned());
                    recipients.extend(mentioned.iter().cloned());
                    (
                        "mail_send",
                        mail_reply_endpoint(provider_id, true),
                        json!({"comment":composed.html,"message":{"toRecipients":to,"ccRecipients":cc}}),
                        json!({"title":message["subject"],"recipients":recipients,"mentioned":mentioned,"replyAll":true,"followUp":true,"body":text,"sourceId":rid,"providerRevision":message["changeKey"]}),
                    )
                } else if kind == "mail_reply" {
                    let reply_all_override = match req.data.get("replyAll") {
                        None | Some(Value::Null) => None,
                        Some(Value::Bool(b)) => Some(*b),
                        Some(_) => {
                            return Err(WorkspaceError::new(
                                "validation",
                                "replyAll must be a boolean.",
                            ))
                        }
                    };
                    let use_reply_all = resolve_mail_reply_all(&source.data, reply_all_override);
                    let select = if use_reply_all {
                        "id,subject,from,replyTo,toRecipients,ccRecipients,changeKey"
                    } else {
                        "id,subject,from,replyTo,changeKey"
                    };
                    let msg_url = graph::endpoint(&format!(
                        "/me/messages/{}?$select={select}",
                        segment(provider_id)
                    ));
                    graph::validate_graph_url(&msg_url)?;
                    let message = self.graph_reads.get(self, &c, &msg_url).await?;
                    let (to, cc) = if use_reply_all {
                        reply_all_to_and_cc(&message, std::slice::from_ref(&c.email))
                    } else {
                        (reply_recipients(&message), Vec::new())
                    };
                    let mut recipients: Vec<Value> = to.iter().chain(&cc).cloned().collect();
                    for to in &recipients {
                        address(to["emailAddress"]["address"].as_str().unwrap_or(""))?;
                    }
                    let composed = self
                        .mail_format(&source.data, &c.email, &recipients)
                        .compose(text);
                    // Someone mentioned who is not on the reply is added to its To; Graph's
                    // `toRecipients` replaces the reply's To, so it lists everyone (Cc kept).
                    let mentioned = mail_html::not_among(&composed.mentioned, &recipients);
                    let body = if mentioned.is_empty() {
                        json!({"comment":composed.html})
                    } else {
                        let to: Vec<Value> = to.iter().chain(&mentioned).cloned().collect();
                        let mut message = json!({"toRecipients":to});
                        if use_reply_all {
                            message["ccRecipients"] = json!(cc);
                        }
                        json!({"comment":composed.html,"message":message})
                    };
                    recipients.extend(mentioned.iter().cloned());
                    (
                        "mail_send",
                        mail_reply_endpoint(provider_id, use_reply_all),
                        body,
                        json!({"title":message["subject"],"recipients":recipients,"mentioned":mentioned,"replyAll":use_reply_all,"body":text,"sourceId":rid,"providerRevision":message["changeKey"]}),
                    )
                } else if kind == "channel_reply" {
                    let is_channel = source.data["channel"] == "chat"
                        && (source.source.starts_with("channel:")
                            || source.data["chatKind"] == "team_channel");
                    if !is_channel {
                        return Err(WorkspaceError::new(
                            "validation",
                            "Choose an existing Teams channel thread.",
                        ));
                    }
                    let (team_id, channel_id) = match (
                        source.data["teamId"].as_str().filter(|s| !s.is_empty()),
                        source.data["channelId"].as_str().filter(|s| !s.is_empty()),
                    ) {
                        (Some(t), Some(ch)) => (t.to_string(), ch.to_string()),
                        _ => source
                            .source
                            .strip_prefix("channel:")
                            .and_then(graph::parse_channel_ref)
                            .ok_or_else(|| {
                                WorkspaceError::new("validation", "Missing Teams channel.")
                            })?,
                    };
                    let root_message_id = source.data["replyToId"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(provider_id);
                    let chan_url = graph::endpoint(&format!(
                        "/teams/{}/channels/{}?$select=id,displayName,membershipType",
                        segment(&team_id),
                        segment(&channel_id)
                    ));
                    graph::validate_graph_url(&chan_url)?;
                    let details = self.graph_reads.get(self, &c, &chan_url).await?;
                    let title = source.data["title"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| details["displayName"].as_str());
                    (
                        "channel_send",
                        channel_reply_endpoint(&team_id, &channel_id, root_message_id),
                        json!({"body":{"contentType":"text","content":text}}),
                        json!({
                            "title": title,
                            "channelName": details["displayName"],
                            "membershipType": details["membershipType"],
                            "body": text,
                            "sourceId": rid,
                            "teamId": team_id,
                            "channelId": channel_id,
                            "rootMessageId": root_message_id
                        }),
                    )
                } else {
                    if source.data["channel"] != "chat" {
                        return Err(WorkspaceError::new(
                            "validation",
                            "Choose an existing Teams chat.",
                        ));
                    }
                    let chat = source
                        .source
                        .strip_prefix("chat:")
                        .ok_or_else(|| WorkspaceError::new("validation", "Missing Teams chat."))?;
                    let chat_url =
                        graph::endpoint(&format!("/chats/{}?$expand=members", segment(chat)));
                    graph::validate_graph_url(&chat_url)?;
                    let details = self.graph_reads.get(self, &c, &chat_url).await?;
                    (
                        "chat_send",
                        graph::endpoint(&format!("/chats/{}/messages", segment(chat))),
                        json!({"body":{"contentType":"text","content":text}}),
                        json!({"title":chat_review_title(&details, &source),"recipients":details["members"],"body":text,"sourceId":rid,"chatId":chat}),
                    )
                }
            }
            _ => {
                return Err(WorkspaceError::new(
                    "validation",
                    "Unsupported outward action.",
                ))
            }
        };
        if !graph::permitted(&c, cap) {
            return Err(WorkspaceError::new(
                "permission_required",
                format!(
                    "Authorize {} in Microsoft settings, then review again.",
                    graph::scope_label(cap).unwrap_or(cap)
                ),
            ));
        }
        let mut r = self.repo()?;
        r.check_policy(Some(&w.id), Some(&c.id), &policy)?;
        let nonce = id();
        let action = Record {
            id: action_id.clone(),
            kind: "action".into(),
            connection_id: Some(c.id.clone()),
            workspace_id: Some(w.id.clone()),
            source: "action".into(),
            revision: id(),
            updated_at: now(),
            data: json!({"kind":kind,"state":"prepared","capability":cap,"url":url,"body":body,"review":review,"account":c.email,"nonce":nonce,"expiresAt":now()+300,"policy":policy,"sourceId":source_id,"sourceRevision":source_revision}),
        };
        r.put_record(&action)?;
        Ok(
            json!({"actionId":action_id,"workspaceId":w.id,"nonce":nonce,"review":review,"account":c.email,"expiresAt":now()+300}),
        )
    }
    pub(super) async fn confirm_action(self: &Arc<Self>, req: &Request) -> Result<Value> {
        let (w, c) = self.active_workspace(req, true)?;
        let c = c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
        let action_id = required(&req.data, "actionId", 100)?;
        let nonce = required(&req.data, "nonce", 100)?;
        let mut action = self
            .repo()?
            .record("action", action_id, Some(&c.id), Some(&w.id))?;
        if action.data["state"] != "prepared" {
            return Err(WorkspaceError::new(
                "conflict",
                "This review has already been used. Check Activity for the outcome.",
            ));
        }
        if action.data["nonce"].as_str() != Some(nonce)
            || action.data["expiresAt"].as_i64().unwrap_or(0) < now()
        {
            return Err(WorkspaceError::new(
                "review_expired",
                "Review expired. Prepare the action again.",
            ));
        }
        let cap = required(&action.data, "capability", 30)?;
        if !graph::permitted(&c, cap) {
            return Err(WorkspaceError::new(
                "permission_required",
                "The required Microsoft permission is no longer enabled.",
            ));
        }
        let policy = action.data["policy"].clone();
        if let Some(rid) = action.data["sourceId"].as_str() {
            let source = self.repo()?.record("message", rid, Some(&c.id), None)?;
            if source.revision != action.data["sourceRevision"].as_str().unwrap_or("")
                || !repository::source_permitted(&source, &c)
                || !repository::record_selected(&source, &w)
            {
                return Err(WorkspaceError::new(
                    "conflict",
                    "The source changed. Review the latest message before sending.",
                ));
            }
        }
        if let Some(rid) = action.data["sourceId"].as_str() {
            let source = self.repo()?.record("message", rid, Some(&c.id), None)?;
            if !repository::source_available(&source) {
                return Err(WorkspaceError::new("cancelled","This item moved or is unavailable in selected sources. Review it in the provider."));
            }
        }
        // Serialize authorization and marking the durable action as consumed. A second click cannot dispatch it.
        {
            let mut r = self.repo()?;
            r.check_policy(Some(&w.id), Some(&c.id), &policy)?;
            let current = r.record("action", action_id, Some(&c.id), Some(&w.id))?;
            if current.data["state"] != "prepared" {
                return Err(WorkspaceError::new(
                    "conflict",
                    "Action is already being processed.",
                ));
            }
            action.data["state"] = "dispatching".into();
            action.data["nonce"] = Value::Null;
            action.data["dispatchedAt"] = now().into();
            r.put_record(&action)?;
        }
        self.emit("workspace:changed");
        // The click returns here: the window closes the review at once and watches the action's
        // record. Checking with Microsoft and sending take a second or more each.
        let core = self.clone();
        let wid = w.id.clone();
        tokio::spawn(async move { core.finish_action(c, wid, action).await });
        Ok(json!({"state":"dispatching","actionId":action_id}))
    }

    /// The background half of a confirmed action: Microsoft is asked again who it goes to (a
    /// cached copy is not enough to validate recipients), then it is sent once. Its record ends
    /// `succeeded` (`accepted` for mail), `rejected` with why when nothing was sent, or
    /// `unknown_outcome` when the send may have reached Microsoft.
    async fn finish_action(self: Arc<Self>, c: Connection, wid: String, mut action: Record) {
        let started = std::time::Instant::now();
        let policy = action.data["policy"].clone();
        let checked = self.check_destination(&c, &action).await;
        let check_took = started.elapsed();
        let result = match checked {
            Err(e) => Err((e, false)),
            Ok(()) => match required(&action.data, "url", 8192) {
                Ok(url) => self
                    .graph_reads
                    .post(
                        &self,
                        &c,
                        url,
                        &action.data["body"],
                        &action.id,
                        &wid,
                        &policy,
                    )
                    .await
                    .map_err(|mut f| {
                        if !f.sent {
                            f.error.message = format!("It was not sent: {}", f.error.message);
                        }
                        (f.error, f.sent)
                    }),
                Err(e) => Err((e, false)),
            },
        };
        log::info!(
            "Send {}: checked with Microsoft in {:.1} s, {} in {:.1} s",
            action.data["kind"].as_str().unwrap_or("action"),
            check_took.as_secs_f64(),
            if matches!(result, Err((_, false))) {
                "not sent"
            } else {
                "sent"
            },
            (started.elapsed() - check_took).as_secs_f64(),
        );
        // No repository: it was closed for a restart or a data-folder change (`quiesce` refuses
        // while this action is `dispatching`, so that is a race lost). The next
        // `Repository::open` ends the action as `unknown_outcome`.
        let Ok(mut r) = self.repo() else { return };
        let (state, message) = send_outcome(action.data["kind"].as_str(), &result);
        // Access changed while it was checked or sent: it still ends, so the window stops
        // waiting and a data-folder change can go ahead, but a late answer's provider data never
        // reaches a revoked or disconnected account. Only a row still `dispatching` is touched.
        if r.check_policy(Some(&wid), Some(&c.id), &policy).is_err() {
            let (state, message) = match state {
                "succeeded" | "accepted" => ("unknown_outcome", MAYBE_SENT.to_string()),
                _ => (state, message),
            };
            if r.end_dispatching_action(&action, state, &message)
                .unwrap_or(false)
            {
                drop(r);
                self.emit("workspace:changed");
            }
            return;
        }
        action.data["state"] = state.into();
        action.data["message"] = message.into();
        if let Ok(response) = &result {
            action.data["providerId"] = response["id"].clone();
        }
        if matches!(
            action.data["state"].as_str(),
            Some("succeeded" | "accepted")
        ) {
            if let Err(e) = forget_sent_drafts(&mut r, &c, &wid, &action) {
                log::warn!("Send {}: its draft was kept: {}", action.id, e.message);
            }
            if let Err(e) = mark_answered_thread_done(&mut r, &c, &wid, &action) {
                log::warn!(
                    "Send {}: its thread was not marked done: {}",
                    action.id,
                    e.message
                );
            }
        }
        action.updated_at = now();
        if r.put_record(&action).is_ok() {
            drop(r);
            self.emit("workspace:changed");

            // For successfully created events, trigger a calendar sync to show the event immediately
            if action.data["kind"] == "event" && action.data["state"] == "succeeded" {
                if let Some(url) = action.data["url"].as_str() {
                    // Extract calendar ID from URL like "/me/calendars/{calendarId}/events"
                    if let Some(cal_id) = extract_calendar_id_from_url(url) {
                        let core = self.clone();
                        let c = c.clone();
                        let action_id = action.id.clone();
                        tokio::spawn(async move {
                            if let Err(e) = core.sync_calendar(&c, &cal_id, None).await {
                                log::warn!(
                                    "Event {}: calendar sync after creation failed: {}",
                                    action_id,
                                    e.message
                                );
                            }
                        });
                    }
                }
            }
        }
    }

    /// Asks Microsoft again who a reply goes to; `conflict` when that changed since the review.
    async fn check_destination(&self, c: &Connection, action: &Record) -> Result<()> {
        if action.data["sourceId"].is_null() {
            return Ok(());
        }
        let review = &action.data["review"];
        if action.data["kind"] == "mail_reply" {
            let rid = required(&action.data, "sourceId", 2000)?;
            let source = self.repo()?.record("message", rid, Some(&c.id), None)?;
            let provider = required(&source.data, "providerId", 2000)?;
            let use_reply_all = review["replyAll"] == true;
            let select = if use_reply_all {
                REPLY_ALL_SELECT
            } else {
                "id,subject,from,replyTo,changeKey"
            };
            let fresh_url = graph::endpoint(&format!(
                "/me/messages/{}?$select={select}",
                segment(provider)
            ));
            graph::validate_graph_url(&fresh_url)?;
            let fresh = self.graph_reads.get(self, c, &fresh_url).await?;
            let mut recipients: Vec<Value> = if review["followUp"] == true {
                let (to, cc) = follow_up_recipients(&fresh, &c.email);
                to.into_iter().chain(cc).collect()
            } else if use_reply_all {
                reply_all_recipients(&fresh, &c.email)
            } else {
                reply_recipients(&fresh)
            };
            // The people the reply mentions were added at the review; one of them on the message
            // now counts twice, so that change is caught too.
            recipients.extend(
                review["mentioned"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .cloned(),
            );
            if fresh["changeKey"] != review["providerRevision"]
                || json!(recipients) != review["recipients"]
            {
                return Err(WorkspaceError::new(
                    "conflict",
                    "The Outlook message or reply destination changed. Review a new reply.",
                ));
            }
        } else if action.data["kind"] == "channel_reply" {
            let team_id = required(review, "teamId", 2000)?;
            let channel_id = required(review, "channelId", 2000)?;
            let fresh_url = graph::endpoint(&format!(
                "/teams/{}/channels/{}?$select=id,displayName,membershipType",
                segment(team_id),
                segment(channel_id)
            ));
            graph::validate_graph_url(&fresh_url)?;
            let fresh = self.graph_reads.get(self, c, &fresh_url).await?;
            if fresh["membershipType"] != review["membershipType"] {
                return Err(WorkspaceError::new(
                    "conflict",
                    "The Teams channel access type changed. Review a new reply.",
                ));
            }
        } else {
            let chat = required(review, "chatId", 2000)?;
            let fresh_url = graph::endpoint(&format!("/chats/{}?$expand=members", segment(chat)));
            graph::validate_graph_url(&fresh_url)?;
            let fresh = self.graph_reads.get(self, c, &fresh_url).await?;
            if fresh["members"] != review["recipients"] {
                return Err(WorkspaceError::new(
                    "conflict",
                    "The Teams participants changed. Review a new reply.",
                ));
            }
        }
        Ok(())
    }

    /// Asks Microsoft again who a workflow outcome's reply-all goes to, as [`check_destination`]
    /// does for a reviewed reply: the trigger mail's reply-all set without the user's addresses,
    /// plus the outcome's `person`, must be `shown` (compared as sets of lower-cased addresses).
    /// Otherwise who it goes to now, and the `conflict` naming who was added and who removed.
    pub(in crate::workspace) async fn check_outcome_recipients(
        &self,
        c: &Connection,
        provider_id: &str,
        person: Option<&Mention>,
        shown: &[String],
    ) -> Result<Option<(Vec<String>, WorkspaceError)>> {
        let fresh_url = graph::endpoint(&format!(
            "/me/messages/{}?$select={REPLY_ALL_SELECT}",
            segment(provider_id)
        ));
        graph::validate_graph_url(&fresh_url)?;
        let fresh = self.graph_reads.get(self, c, &fresh_url).await?;
        let me = graph::my_addresses(c);
        let mut now: BTreeSet<String> = reply_all_recipients_for(&fresh, &me)
            .iter()
            .filter_map(recipient_email)
            .map(str::to_ascii_lowercase)
            .collect();
        if let Some(p) = person.filter(|p| !is_mine(&p.email, &me)) {
            now.insert(p.email.trim().to_ascii_lowercase());
        }
        let shown: BTreeSet<String> = shown
            .iter()
            .map(|a| a.trim().to_ascii_lowercase())
            .collect();
        if now == shown {
            return Ok(None);
        }
        let mut message =
            "The people on this thread changed since the reply was prepared, so nothing was sent."
                .to_string();
        let added: Vec<&str> = now.difference(&shown).map(String::as_str).collect();
        let removed: Vec<&str> = shown.difference(&now).map(String::as_str).collect();
        if !added.is_empty() {
            message.push_str(&format!(" Added: {}.", added.join(", ")));
        }
        if !removed.is_empty() {
            message.push_str(&format!(" Removed: {}.", removed.join(", ")));
        }
        if !now.is_empty() {
            message.push_str(" Check the new list and press Send again.");
        }
        Ok(Some((
            now.into_iter().collect(),
            WorkspaceError::new("conflict", message),
        )))
    }
}

/// Whether `address` is one of the user's own (`me`, lower-cased).
pub(in crate::workspace) fn is_mine(address: &str, me: &[String]) -> bool {
    let address = address.trim();
    me.iter().any(|m| m.eq_ignore_ascii_case(address))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sync after creating an event takes the calendar id the event was created in, as the
    /// regular sync knows it: Outlook ids end in `=`, which the event's address carries as `%3D`.
    #[test]
    fn the_calendar_id_comes_back_from_the_events_address_as_it_was() {
        for id in ["AAMkADk2=", "AQMk+a/b c==", "plain"] {
            let url = graph::endpoint(&format!("/me/calendars/{}/events", segment(id)));
            assert_eq!(
                extract_calendar_id_from_url(&url).as_deref(),
                Some(id),
                "{url}"
            );
        }
        assert_eq!(extract_calendar_id_from_url("/me/events"), None);
    }

    #[test]
    fn mail_reply_uses_reply_all_for_2_to_8_recipients_unless_overridden() {
        assert!(mail_reply_endpoint("msg-1", true).ends_with("/me/messages/msg-1/replyAll"));
        assert!(mail_reply_endpoint("msg-1", false).ends_with("/me/messages/msg-1/reply"));
        assert_eq!(
            channel_reply_endpoint("t1", "c2", "m3"),
            "https://graph.microsoft.com/v1.0/teams/t1/channels/c2/messages/m3/replies"
        );

        let recip = |addr: &str| json!({"emailAddress": {"address": addr}});
        // To: you alone is a reply to the sender, unless Reply all is chosen.
        let msg_only_me = json!({"to": [recip("me@example.test")], "cc": []});
        assert_eq!(unique_mail_recipients(&msg_only_me), 1);
        assert!(!resolve_mail_reply_all(&msg_only_me, None));
        assert!(resolve_mail_reply_all(&msg_only_me, Some(true)));

        // To: you, Cc: one other is two addresses: Reply all, so the Cc is kept.
        let msg_me_and_cc = json!({
            "to": [recip("Me@Example.test")],
            "cc": [recip("peer1@example.test"), recip("me@example.test")]
        });
        assert_eq!(unique_mail_recipients(&msg_me_and_cc), 2);
        assert!(resolve_mail_reply_all(&msg_me_and_cc, None));

        let msg_four = json!({
            "to": [recip("me@example.test"), recip("peer1@example.test")],
            "cc": [recip("peer2@example.test"), recip("peer3@example.test")]
        });
        assert!(resolve_mail_reply_all(&msg_four, None));
        assert!(!resolve_mail_reply_all(&msg_four, Some(false)));

        // You and 7 others is 8: Reply all; you and 8 others is 9: the sender alone.
        let others = |n: usize| -> Vec<Value> {
            (1..=n)
                .map(|i| recip(&format!("person{i}@example.test")))
                .collect()
        };
        let msg_eight = json!({"to": [recip("me@example.test")], "cc": others(7)});
        assert!(resolve_mail_reply_all(&msg_eight, None));
        let msg_nine = json!({"to": [recip("me@example.test")], "cc": others(8)});
        assert!(!resolve_mail_reply_all(&msg_nine, None));
    }

    #[tokio::test]
    async fn prepare_action_supports_channel_reply_and_mail_reply_all() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake_graph.answer(
            &graph::endpoint("/teams/team-1/channels/chan-9?$select=id,displayName,membershipType"),
            json!({"id": "chan-9", "displayName": "General", "membershipType": "standard"}),
        );
        fake_graph.answer(
            &graph::endpoint(
                "/me/messages/prov-mail-3?$select=id,subject,from,replyTo,toRecipients,ccRecipients,changeKey",
            ),
            json!({
                "id": "prov-mail-3",
                "subject": "Architecture sync",
                "from": {"emailAddress": {"name": "Sam", "address": "sam@example.test"}},
                "replyTo": [],
                "toRecipients": [
                    {"emailAddress": {"name": "Alex", "address": "me@example.test"}},
                    {"emailAddress": {"name": "Casey", "address": "casey@example.test"}}
                ],
                "ccRecipients": [
                    {"emailAddress": {"name": "Robin", "address": "robin@example.test"}}
                ],
                "changeKey": "ck-1"
            }),
        );

        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph.clone(),
        );
        let mut c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            display_name: "Alex Taylor".into(),
            email: "me@example.test".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec![
                "Mail.Read".into(),
                "Mail.Send".into(),
                "ChannelMessage.Read.All".into(),
            ],
            enabled: vec!["mail".into(), "mail_send".into(), "channels".into()],
            status: "connected".into(),
            ..Default::default()
        };
        {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
            r.auto_bind(&c.id).unwrap();

            r.put_record(&Record {
                id: "chan-msg-1".into(),
                kind: "message".into(),
                connection_id: Some(c.id.clone()),
                workspace_id: None,
                source: "channel:team-1:chan-9".into(),
                revision: "rev-1".into(),
                updated_at: 100,
                data: json!({
                    "providerId": "reply-77",
                    "channel": "chat",
                    "chatKind": "team_channel",
                    "teamId": "team-1",
                    "channelId": "chan-9",
                    "replyToId": "root-42",
                    "conversationId": "channel:team-1:chan-9:root-42",
                    "text": "Question on deployment"
                }),
            })
            .unwrap();

            r.put_record(&Record {
                id: "mail-msg-3".into(),
                kind: "message".into(),
                connection_id: Some(c.id.clone()),
                workspace_id: None,
                source: "mail:inbox".into(),
                revision: "rev-m3".into(),
                updated_at: 100,
                data: json!({
                    "providerId": "prov-mail-3",
                    "channel": "mail",
                    "isMine": false,
                    "fromAddress": "sam@example.test",
                    "to": [
                        {"emailAddress": {"address": "me@example.test"}},
                        {"emailAddress": {"address": "casey@example.test"}}
                    ],
                    "cc": [
                        {"emailAddress": {"address": "robin@example.test"}}
                    ]
                }),
            })
            .unwrap();
        }

        // Without `channel_send`, `channel_reply` must be rejected with `permission_required`.
        let denied = core
            .request(crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionPrepare,
                json!({
                    "kind": "channel_reply",
                    "sourceId": "chan-msg-1",
                    "body": "Looks good to ship."
                }),
            ))
            .await
            .unwrap_err();
        assert_eq!(denied.code, "permission_required");

        // Grant `channel_send` and verify prepared payload & URL.
        c.scopes.push("ChannelMessage.Send".into());
        c.enabled.push("channel_send".into());
        c.policy_revision += 1;
        core.repo().unwrap().save_connection(&c).unwrap();

        let prepared_chan = core
            .request(crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionPrepare,
                json!({
                    "kind": "channel_reply",
                    "sourceId": "chan-msg-1",
                    "body": "Looks good to ship."
                }),
            ))
            .await
            .unwrap();
        let chan_action = core
            .repo()
            .unwrap()
            .record(
                "action",
                prepared_chan["actionId"].as_str().unwrap(),
                Some(&c.id),
                Some("personal"),
            )
            .unwrap();
        assert_eq!(chan_action.data["capability"], "channel_send");
        assert_eq!(
            chan_action.data["url"],
            "https://graph.microsoft.com/v1.0/teams/team-1/channels/chan-9/messages/root-42/replies"
        );
        assert_eq!(
            chan_action.data["body"],
            json!({"body": {"contentType": "text", "content": "Looks good to ship."}})
        );

        // `mail_reply` with 3 unique To+Cc addresses (yours included) defaults to `/replyAll`.
        let prepared_mail = core
            .request(crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionPrepare,
                json!({
                    "kind": "mail_reply",
                    "sourceId": "mail-msg-3",
                    "body": "Confirmed for Thursday."
                }),
            ))
            .await
            .unwrap();
        let mail_action = core
            .repo()
            .unwrap()
            .record(
                "action",
                prepared_mail["actionId"].as_str().unwrap(),
                Some(&c.id),
                Some("personal"),
            )
            .unwrap();
        assert_eq!(
            mail_action.data["url"],
            "https://graph.microsoft.com/v1.0/me/messages/prov-mail-3/replyAll"
        );
        assert_eq!(mail_action.data["review"]["replyAll"], true);

        // Confirm reads both from Microsoft again, after the click has returned. A channel made
        // private since the review is refused, and the action stays unsent.
        let confirm = |prepared: &Value| {
            crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionConfirm,
                json!({"actionId": prepared["actionId"], "nonce": prepared["nonce"]}),
            )
        };
        fake_graph.answer(
            &graph::endpoint("/teams/team-1/channels/chan-9?$select=id,displayName,membershipType"),
            json!({"id": "chan-9", "displayName": "General", "membershipType": "private"}),
        );
        let answer = core.request(confirm(&prepared_chan)).await.unwrap();
        assert_eq!(answer["state"], "dispatching");
        let drift = settled(&core, &c, &prepared_chan).await;
        assert_eq!(drift.data["state"], "rejected");
        assert_eq!(
            drift.data["message"],
            "The Teams channel access type changed. Review a new reply."
        );

        // A Reply all whose Cc changed since the review (same changeKey) is refused too.
        fake_graph.answer(
            &graph::endpoint(
                "/me/messages/prov-mail-3?$select=id,subject,from,replyTo,toRecipients,ccRecipients,changeKey",
            ),
            json!({
                "id": "prov-mail-3",
                "subject": "Architecture sync",
                "from": {"emailAddress": {"name": "Sam", "address": "sam@example.test"}},
                "replyTo": [],
                "toRecipients": [
                    {"emailAddress": {"name": "Alex", "address": "me@example.test"}},
                    {"emailAddress": {"name": "Casey", "address": "casey@example.test"}}
                ],
                "ccRecipients": [
                    {"emailAddress": {"name": "Robin", "address": "robin@example.test"}},
                    {"emailAddress": {"name": "Jordan", "address": "jordan@partner.example"}}
                ],
                "changeKey": "ck-1"
            }),
        );
        core.request(confirm(&prepared_mail)).await.unwrap();
        let drift = settled(&core, &c, &prepared_mail).await;
        assert_eq!(drift.data["state"], "rejected");
        assert_eq!(
            drift.data["message"],
            "The Outlook message or reply destination changed. Review a new reply."
        );
        // A used review cannot be sent again.
        let again = core.request(confirm(&prepared_chan)).await.unwrap_err();
        assert_eq!(again.code, "conflict");
        for prepared in [&prepared_chan, &prepared_mail] {
            let action = core
                .repo()
                .unwrap()
                .record(
                    "action",
                    prepared["actionId"].as_str().unwrap(),
                    Some(&c.id),
                    Some("personal"),
                )
                .unwrap();
            assert_eq!(action.data["state"], "rejected", "nothing was sent");
        }
        assert!(core.sent_graph_posts().is_empty());

        // Send returns while Microsoft is still asked who it goes to; the reply goes out after.
        let check =
            graph::endpoint("/teams/team-1/channels/chan-9?$select=id,displayName,membershipType");
        fake_graph.answer(
            &check,
            json!({"id": "chan-9", "displayName": "General", "membershipType": "standard"}),
        );
        // The user's draft says what is sent, Claude's older draft other words; a third draft is
        // another message's.
        let source = core
            .repo()
            .unwrap()
            .record("message", "chan-msg-1", Some(&c.id), None)
            .unwrap();
        let ai_id = format!("ai:{}", crate::workspace::ai_jobs::draft_key(&source));
        let draft = |id: &str, cid: Option<&str>, text: &str| Record {
            id: id.into(),
            kind: "draft".into(),
            connection_id: cid.map(String::from),
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: id.into(),
            updated_at: 100,
            data: json!({"text": text, "sourceId": "chan-msg-1"}),
        };
        {
            let mut r = core.repo().unwrap();
            r.put_record(&draft("manual:chan-msg-1", None, "Shipping now. "))
                .unwrap();
            r.put_record(&draft(&ai_id, Some(&c.id), "Not yet, tomorrow."))
                .unwrap();
            r.put_record(&draft("manual:mail-msg-3", None, "Shipping now."))
                .unwrap();
        }
        let fresh = core
            .request(crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionPrepare,
                json!({"kind": "channel_reply", "sourceId": "chan-msg-1", "body": "Shipping now."}),
            ))
            .await
            .unwrap();
        // The review has read the channel; the check after the click waits until released below.
        let check_gate = fake_graph.block(&check);
        let answer = core.request(confirm(&fresh)).await.unwrap();
        // The click has its answer while the check is still blocked (released only below).
        assert_eq!(answer["state"], "dispatching");
        assert_eq!(stored(&core, &c, &fresh).data["state"], "dispatching");
        assert!(
            core.sent_graph_posts().is_empty(),
            "not sent before the check"
        );
        check_gate.add_permits(1);
        let sent = settled(&core, &c, &fresh).await;
        assert_eq!(sent.data["state"], "succeeded");
        assert_eq!(sent.data["message"], "Sent in Teams.");
        assert_eq!(sent.data["providerId"], "twin-post-1");
        let posts = core.sent_graph_posts();
        assert_eq!(posts.len(), 1);
        assert_eq!(
            posts[0].url,
            "https://graph.microsoft.com/v1.0/teams/team-1/channels/chan-9/messages/root-42/replies"
        );
        assert_eq!(posts[0].operation_id, fresh["actionId"].as_str().unwrap());
        let r = core.repo().unwrap();
        assert!(r
            .record("draft", "manual:chan-msg-1", None, Some("personal"))
            .is_err());
        assert!(r
            .record("draft", &ai_id, Some(&c.id), Some("personal"))
            .is_err());
        assert!(
            r.record("draft", "manual:mail-msg-3", None, Some("personal"))
                .is_ok(),
            "another message's draft stays"
        );
        drop(r);

        // Access changes while Microsoft is asked: the send is refused before it leaves, and the
        // action still ends (`rejected`), so the window stops waiting and a data-folder change
        // is not refused for the rest of the session.
        let late = core
            .request(crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionPrepare,
                json!({"kind": "channel_reply", "sourceId": "chan-msg-1", "body": "One more."}),
            ))
            .await
            .unwrap();
        let check_gate = fake_graph.block(&check);
        assert_eq!(
            core.request(confirm(&late)).await.unwrap()["state"],
            "dispatching"
        );
        c.policy_revision += 1;
        core.repo().unwrap().save_connection(&c).unwrap();
        check_gate.add_permits(1);
        let ended = settled(&core, &c, &late).await;
        assert_eq!(ended.data["state"], "rejected");
        assert_eq!(
            ended.data["message"],
            "It was not sent: Access or source selection changed."
        );
        assert!(ended.data["providerId"].is_null());
        assert_eq!(core.sent_graph_posts().len(), 1, "nothing more was posted");
        assert_eq!(core.repo().unwrap().dispatching_actions().unwrap(), 0);
    }

    /// The user's own Outlook message is followed up: always Reply all, addressed to its To and
    /// Cc without the user, never to the user.
    #[tokio::test]
    async fn a_reply_to_your_own_email_follows_up_with_its_recipients_minus_you() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        let read = graph::endpoint(
            "/me/messages/prov-own?$select=id,subject,from,replyTo,toRecipients,ccRecipients,changeKey",
        );
        let only_me = graph::endpoint(
            "/me/messages/prov-solo?$select=id,subject,from,replyTo,toRecipients,ccRecipients,changeKey",
        );
        let me = json!({"emailAddress": {"name": "Alex", "address": "Me@Example.test"}});
        let casey = json!({"emailAddress": {"name": "Casey", "address": "casey@example.test"}});
        let robin = json!({"emailAddress": {"name": "Robin", "address": "robin@example.test"}});
        fake_graph.answer(
            &read,
            json!({"id": "prov-own", "subject": "Architecture sync",
                "from": me, "replyTo": [],
                "toRecipients": [casey, me], "ccRecipients": [robin, me], "changeKey": "ck-1"}),
        );
        fake_graph.answer(
            &only_me,
            json!({"id": "prov-solo", "subject": "Note to self", "from": me, "replyTo": [],
                "toRecipients": [me], "ccRecipients": [], "changeKey": "ck-1"}),
        );
        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph.clone(),
        );
        let c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            display_name: "Alex Taylor".into(),
            email: "me@example.test".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into(), "Mail.Send".into()],
            enabled: vec!["mail".into(), "mail_send".into()],
            status: "connected".into(),
            ..Default::default()
        };
        {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
            r.auto_bind(&c.id).unwrap();
            for (id, provider, to, cc) in [
                ("own-1", "prov-own", json!([casey, me]), json!([robin, me])),
                ("own-2", "prov-solo", json!([me]), json!([])),
            ] {
                r.put_record(&Record {
                    id: id.into(),
                    kind: "message".into(),
                    connection_id: Some(c.id.clone()),
                    workspace_id: None,
                    source: "mail:sent".into(),
                    revision: "rev-1".into(),
                    updated_at: 100,
                    data: json!({"providerId": provider, "channel": "mail", "isMine": true,
                        "fromAddress": "me@example.test", "to": to, "cc": cc}),
                })
                .unwrap();
            }
        }
        let prepare = |source: &str, extra: Value| {
            let mut data = json!({"kind": "mail_reply", "sourceId": source, "body": "Any news?"});
            if let Some(v) = extra.get("replyAll") {
                data["replyAll"] = v.clone();
            }
            crate::workspace::ai::tests::mutation(&core, Operation::ActionPrepare, data)
        };
        // Even with Reply to sender chosen, a follow-up goes to everyone it went to but you.
        let prepared = core
            .request(prepare("own-1", json!({"replyAll": false})))
            .await
            .unwrap();
        let action = stored(&core, &c, &prepared);
        assert_eq!(
            action.data["url"],
            "https://graph.microsoft.com/v1.0/me/messages/prov-own/replyAll"
        );
        assert_eq!(
            action.data["body"],
            json!({"comment": mail_html::compose("Any news?", &[], "").html,
                "message": {"toRecipients": [casey], "ccRecipients": [robin]}})
        );
        assert_eq!(
            action.data["review"]["body"], "Any news?",
            "the review keeps the text"
        );
        assert_eq!(action.data["review"]["recipients"], json!([casey, robin]));
        assert_eq!(action.data["review"]["replyAll"], true);
        assert_eq!(action.data["review"]["followUp"], true);

        // Send checks the recipients again and posts the follow-up as reviewed.
        let answer = core
            .request(crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionConfirm,
                json!({"actionId": prepared["actionId"], "nonce": prepared["nonce"]}),
            ))
            .await
            .unwrap();
        assert_eq!(answer["state"], "dispatching");
        let sent = settled(&core, &c, &prepared).await;
        assert_eq!(sent.data["state"], "accepted", "{}", sent.data["message"]);
        let posts = core.sent_graph_posts();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].body["message"]["toRecipients"], json!([casey]));

        // A message only you were on has nobody to follow up with.
        let e = core.request(prepare("own-2", json!({}))).await.unwrap_err();
        assert_eq!(e.code, "validation");
        assert_eq!(
            e.message,
            "This message has no other recipients to follow up with."
        );
    }

    /// A reply is sent as Outlook HTML with the saved signature; an `@Full Name` of someone on
    /// the message becomes a real mention, and someone not on the reply is added to its To, in
    /// the review too, so Send's check with Microsoft still passes and still sees a real change.
    #[tokio::test]
    async fn a_mail_reply_is_html_with_your_signature_and_real_mentions() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        let to_sender =
            graph::endpoint("/me/messages/prov-in?$select=id,subject,from,replyTo,changeKey");
        let to_all = graph::endpoint(
            "/me/messages/prov-in?$select=id,subject,from,replyTo,toRecipients,ccRecipients,changeKey",
        );
        let me = json!({"emailAddress": {"name": "Alex", "address": "me@example.test"}});
        let sam = json!({"emailAddress": {"name": "Sam Park", "address": "sam@example.test"}});
        let casey =
            json!({"emailAddress": {"name": "Casey Jones", "address": "casey@example.test"}});
        let robin = json!({"emailAddress": {"name": "Robin Lee", "address": "robin@example.test"}});
        // On the copy Connect keeps, no longer on the message.
        let jordan =
            json!({"emailAddress": {"name": "Jordan Wu", "address": "jordan@example.test"}});
        let message = json!({"id": "prov-in", "subject": "Rollout", "from": sam, "replyTo": [],
            "toRecipients": [me, robin], "ccRecipients": [casey], "changeKey": "ck-1"});
        fake_graph.answer(&to_sender, message.clone());
        fake_graph.answer(&to_all, message.clone());
        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph.clone(),
        );
        let c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            display_name: "Alex Taylor".into(),
            email: "me@example.test".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into(), "Mail.Send".into()],
            enabled: vec!["mail".into(), "mail_send".into()],
            status: "connected".into(),
            ..Default::default()
        };
        {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            s.mail_signature = "<div>Alex Taylor</div>".into();
            r.settings_update(&s).unwrap();
            r.auto_bind(&c.id).unwrap();
            r.put_record(&Record {
                id: "in-1".into(),
                kind: "message".into(),
                connection_id: Some(c.id.clone()),
                workspace_id: None,
                source: "mail:inbox".into(),
                revision: "rev-1".into(),
                updated_at: 100,
                data: json!({"providerId": "prov-in", "channel": "mail", "isMine": false,
                    "from": "Sam Park", "fromAddress": "sam@example.test",
                    "to": [me, robin], "cc": [casey, jordan]}),
            })
            .unwrap();
        }
        let prepare = |body: &str, reply_all: bool| {
            crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionPrepare,
                json!({"kind": "mail_reply", "sourceId": "in-1", "body": body, "replyAll": reply_all}),
            )
        };
        let confirm = |prepared: &Value| {
            crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionConfirm,
                json!({"actionId": prepared["actionId"], "nonce": prepared["nonce"]}),
            )
        };
        let text = "Thanks Sam.\n\n@casey jones can you check?\n@Nobody Here too";

        // Reply to sender: Casey is mentioned and added to To, beside Sam.
        let prepared = core.request(prepare(text, false)).await.unwrap();
        let action = stored(&core, &c, &prepared);
        assert_eq!(
            action.data["url"],
            "https://graph.microsoft.com/v1.0/me/messages/prov-in/reply"
        );
        let html = action.data["body"]["comment"].as_str().unwrap().to_string();
        let para = r#"<div style="font-family:Aptos,Calibri,Arial,Helvetica,sans-serif;font-size:12pt;color:rgb(0,0,0)">"#;
        assert!(html.starts_with(&format!("{para}Thanks Sam.</div><div><br></div>{para}<a href=\"mailto:casey@example.test\" id=\"OWAAM")), "{html}");
        assert!(
            html.contains(">@casey jones</a> can you check?<br>@Nobody Here too</div>"),
            "{html}"
        );
        assert!(html.ends_with(
            r#"<div><br></div><div id="connect-signature"><div>Alex Taylor</div></div>"#
        ));
        assert_eq!(
            action.data["body"]["message"],
            json!({"toRecipients": [sam, casey]})
        );
        assert_eq!(action.data["review"]["body"], text);
        assert_eq!(action.data["review"]["recipients"], json!([sam, casey]));
        assert_eq!(action.data["review"]["mentioned"], json!([casey]));
        assert_eq!(prepared["review"]["recipients"], json!([sam, casey]));
        core.request(confirm(&prepared)).await.unwrap();
        let sent = settled(&core, &c, &prepared).await;
        assert_eq!(sent.data["state"], "accepted", "{}", sent.data["message"]);
        let posts = core.sent_graph_posts();
        assert_eq!(posts.len(), 1);
        assert_eq!(posts[0].body["comment"], html);
        assert_eq!(
            posts[0].body["message"]["toRecipients"],
            json!([sam, casey])
        );

        // Reply all: Casey is already on it, so the reply is addressed as Outlook would.
        let prepared = core.request(prepare(text, true)).await.unwrap();
        let action = stored(&core, &c, &prepared);
        assert!(action.data["body"]["comment"]
            .as_str()
            .unwrap()
            .contains("OWAAM"));
        assert!(
            action.data["body"].get("message").is_none(),
            "{}",
            action.data["body"]
        );
        assert_eq!(
            action.data["review"]["recipients"],
            json!([sam, robin, casey])
        );
        assert_eq!(action.data["review"]["mentioned"], json!([]));

        // Mentions of people Reply all already addresses add nobody.
        let prepared = core
            .request(prepare("@Robin Lee and @Sam Park", true))
            .await
            .unwrap();
        assert_eq!(
            stored(&core, &c, &prepared).data["body"].get("message"),
            None
        );
        // Someone known only from the stored copy joins To; Cc stays Cc.
        let prepared = core.request(prepare("@Jordan Wu FYI", true)).await.unwrap();
        let action = stored(&core, &c, &prepared);
        assert_eq!(
            action.data["body"]["message"],
            json!({"toRecipients": [sam, robin, jordan], "ccRecipients": [casey]})
        );
        assert_eq!(
            action.data["review"]["recipients"],
            json!([sam, robin, casey, jordan])
        );

        // A real change since the review is still caught: Sam now asks replies to go elsewhere.
        let prepared = core.request(prepare(text, false)).await.unwrap();
        let mut moved = message.clone();
        moved["replyTo"] =
            json!([{"emailAddress": {"name": "Desk", "address": "desk@example.test"}}]);
        fake_graph.answer(&to_sender, moved);
        core.request(confirm(&prepared)).await.unwrap();
        let drift = settled(&core, &c, &prepared).await;
        assert_eq!(drift.data["state"], "rejected");
        assert_eq!(core.sent_graph_posts().len(), 1, "nothing more was sent");
    }

    /// A reply that went out answers its conversation: Connect marks the whole thread done. One
    /// that was not sent marks nothing.
    #[tokio::test]
    async fn a_reply_that_went_out_marks_its_thread_done_and_one_that_did_not_marks_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        let read = |provider: &str| {
            graph::endpoint(&format!(
                "/me/messages/{provider}?$select=id,subject,from,replyTo,changeKey"
            ))
        };
        let sam = json!({"emailAddress": {"name": "Sam Park", "address": "sam@example.test"}});
        let message = |provider: &str| json!({"id": provider, "subject": "Rollout", "from": sam, "replyTo": [], "changeKey": "ck-1"});
        fake_graph.answer(&read("prov-in"), message("prov-in"));
        fake_graph.answer(&read("prov-moved"), message("prov-moved"));
        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph.clone(),
        );
        let c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            display_name: "Alex Taylor".into(),
            email: "me@example.test".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into(), "Mail.Send".into()],
            enabled: vec!["mail".into(), "mail_send".into()],
            status: "connected".into(),
            ..Default::default()
        };
        {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
            r.auto_bind(&c.id).unwrap();
            for (id, provider, conversation, at) in [
                ("in-0", "prov-old", "conv-r", 90),
                ("in-1", "prov-in", "conv-r", 100),
                ("other", "prov-other", "conv-o", 95),
                ("moved", "prov-moved", "conv-m", 80),
                ("moved-0", "prov-moved-0", "conv-m", 70),
            ] {
                r.put_record(&Record {
                    id: id.into(),
                    kind: "message".into(),
                    connection_id: Some(c.id.clone()),
                    workspace_id: None,
                    source: "mail:inbox".into(),
                    revision: "rev-1".into(),
                    updated_at: at,
                    data: json!({"providerId": provider, "channel": "mail", "isMine": false,
                        "from": "Sam Park", "fromAddress": "sam@example.test", "at": at,
                        "conversationId": conversation, "title": "Rollout", "text": "Can you check?"}),
                })
                .unwrap();
            }
        }
        let lifecycle = |id: &str| {
            core.repo()
                .unwrap()
                .record("decision", id, Some(&c.id), Some("personal"))
                .ok()
                .map(|d| d.data["lifecycle"].clone())
        };
        let send = |source: &str| {
            let core = core.clone();
            let source = source.to_string();
            async move {
                core.request(crate::workspace::ai::tests::mutation(
                    &core,
                    Operation::ActionPrepare,
                    json!({"kind": "mail_reply", "sourceId": source, "body": "Done."}),
                ))
                .await
                .unwrap()
            }
        };
        let confirm = |prepared: &Value| {
            crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionConfirm,
                json!({"actionId": prepared["actionId"], "nonce": prepared["nonce"]}),
            )
        };

        // Refused at Send (the message changed since the review): nothing is marked done.
        let prepared = send("moved").await;
        let mut moved = message("prov-moved");
        moved["changeKey"] = "ck-2".into();
        fake_graph.answer(&read("prov-moved"), moved);
        core.request(confirm(&prepared)).await.unwrap();
        let refused = settled(&core, &c, &prepared).await;
        assert_eq!(refused.data["state"], "rejected");
        assert_eq!((lifecycle("moved"), lifecycle("moved-0")), (None, None));

        // Sent: every message of its conversation is done, and only those.
        let prepared = send("in-1").await;
        core.request(confirm(&prepared)).await.unwrap();
        let sent = settled(&core, &c, &prepared).await;
        assert_eq!(sent.data["state"], "accepted", "{}", sent.data["message"]);
        assert_eq!(lifecycle("in-1"), Some(json!("archived")));
        assert_eq!(lifecycle("in-0"), Some(json!("archived")));
        assert_eq!(lifecycle("other"), None);
    }

    /// Following up your own message, a mention of someone not on it joins its To.
    #[tokio::test]
    async fn a_follow_up_adds_a_mentioned_person_to_its_to() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        let read = graph::endpoint(
            "/me/messages/prov-own?$select=id,subject,from,replyTo,toRecipients,ccRecipients,changeKey",
        );
        let me = json!({"emailAddress": {"name": "Alex", "address": "me@example.test"}});
        let casey = json!({"emailAddress": {"name": "Casey", "address": "casey@example.test"}});
        let jordan =
            json!({"emailAddress": {"name": "Jordan Wu", "address": "jordan@example.test"}});
        fake_graph.answer(
            &read,
            json!({"id": "prov-own", "subject": "Sync", "from": me, "replyTo": [],
                "toRecipients": [casey], "ccRecipients": [], "changeKey": "ck-1"}),
        );
        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph.clone(),
        );
        let c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            email: "me@example.test".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into(), "Mail.Send".into()],
            enabled: vec!["mail".into(), "mail_send".into()],
            status: "connected".into(),
            ..Default::default()
        };
        {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
            r.auto_bind(&c.id).unwrap();
            // Jordan was on an earlier copy the record keeps, not on the message now.
            r.put_record(&Record {
                id: "own-1".into(),
                kind: "message".into(),
                connection_id: Some(c.id.clone()),
                workspace_id: None,
                source: "mail:sent".into(),
                revision: "rev-1".into(),
                updated_at: 100,
                data: json!({"providerId": "prov-own", "channel": "mail", "isMine": true,
                    "from": "Alex", "fromAddress": "me@example.test", "to": [casey], "cc": [jordan]}),
            })
            .unwrap();
        }
        let prepared = core
            .request(crate::workspace::ai::tests::mutation(
                &core,
                Operation::ActionPrepare,
                json!({"kind": "mail_reply", "sourceId": "own-1", "body": "@Jordan Wu any news?"}),
            ))
            .await
            .unwrap();
        let action = stored(&core, &c, &prepared);
        assert_eq!(
            action.data["body"]["message"],
            json!({"toRecipients": [casey, jordan], "ccRecipients": []})
        );
        assert!(action.data["body"]["comment"]
            .as_str()
            .unwrap()
            .contains(r#"<a href="mailto:jordan@example.test" id="OWAAM"#));
        assert_eq!(action.data["review"]["recipients"], json!([casey, jordan]));
        core.request(crate::workspace::ai::tests::mutation(
            &core,
            Operation::ActionConfirm,
            json!({"actionId": prepared["actionId"], "nonce": prepared["nonce"]}),
        ))
        .await
        .unwrap();
        let sent = settled(&core, &c, &prepared).await;
        assert_eq!(sent.data["state"], "accepted", "{}", sent.data["message"]);
    }

    #[tokio::test]
    async fn a_post_refused_before_the_request_leaves_is_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let core = crate::workspace::test_core(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
        );
        let c = Connection {
            id: "conn-1".into(),
            email: "me@example.test".into(),
            generation: 1,
            policy_revision: 1,
            status: "connected".into(),
            ..Default::default()
        };
        {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
            r.auto_bind(&c.id).unwrap();
        }
        // A token in hand, so no refusal below needs the network.
        *core.session.lock().await = graph::Session {
            access: Some("token".into()),
            expires: now() + 3600,
            connection_id: Some(c.id.clone()),
        };
        let policy = core
            .repo()
            .unwrap()
            .policy(Some("personal"), Some(&c.id))
            .unwrap();
        let url = channel_reply_endpoint("t1", "c2", "m3");
        let body = json!({"body": {"content": "Hi"}});
        let post = |c: Connection, policy: Value| {
            let core = core.clone();
            let (url, body) = (url.clone(), body.clone());
            async move {
                core.graph_post(&c, &url, &body, "op-1", "personal", &policy)
                    .await
                    .unwrap_err()
            }
        };
        // The workspace's access changed since the send was decided.
        let changed = post(c.clone(), json!({"workspaceRevision": 0})).await;
        assert_eq!(
            (changed.error.code.as_str(), changed.sent),
            ("cancelled", false)
        );
        // The account changed (signed in again) since.
        let stale = Connection {
            generation: 0,
            ..c.clone()
        };
        let stale = post(stale, policy.clone()).await;
        assert_eq!(
            (stale.error.code.as_str(), stale.sent),
            ("cancelled", false)
        );
        // Microsoft asked for a pause.
        let mut paused = c.clone();
        paused.retry_at = Some(now() + 60);
        core.repo().unwrap().save_connection(&paused).unwrap();
        let throttled = post(c.clone(), policy.clone()).await;
        assert_eq!(
            (throttled.error.code.as_str(), throttled.sent),
            ("throttled", false)
        );
        // Each ends the action `rejected`, never `unknown_outcome`.
        let (state, _) = send_outcome(Some("channel_reply"), &Err((changed.error, false)));
        assert_eq!(state, "rejected");
        let (state, _) = send_outcome(
            Some("channel_reply"),
            &Err((WorkspaceError::new("offline", "Timed out."), true)),
        );
        assert_eq!(state, "unknown_outcome", "after the request left");
    }

    /// The action as stored now.
    fn stored(core: &Arc<Core>, c: &Connection, prepared: &Value) -> Record {
        core.repo()
            .unwrap()
            .record(
                "action",
                prepared["actionId"].as_str().unwrap(),
                Some(&c.id),
                Some("personal"),
            )
            .unwrap()
    }

    /// The action once its background send has ended (no longer `dispatching`).
    async fn settled(core: &Arc<Core>, c: &Connection, prepared: &Value) -> Record {
        let id = prepared["actionId"].as_str().unwrap();
        for _ in 0..400 {
            let action = stored(core, c, prepared);
            if action.data["state"] != "dispatching" {
                return action;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("the send of {id} never ended");
    }
}
