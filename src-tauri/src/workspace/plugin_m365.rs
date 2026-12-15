//! What a plugin reads of the user's Microsoft 365 mail and Teams chats (`ctx.m365`, Echo 0.10):
//! the messages the active workspace shows (its account's synced Outlook mail and Teams chats),
//! never sent anything. A mail thread's messages are read in full from Microsoft through Connect's
//! own sign-in, as an AI draft reads them, their synced preview standing in when a read fails.
//! Signed out, each read says "Microsoft 365 isn't connected", which plugins match.
use super::ai_jobs::{body_text, mail_body_url};
use super::models::*;
use super::Core;
use serde_json::{json, Value};
use std::collections::BTreeMap;

const SEARCH_LIMIT_MAX: usize = 50;
const CHAT_MESSAGES_MAX: usize = 400;
const THREAD_MAX: usize = 100;
const SENT_TEXT_MAX: usize = 2000;

fn not_connected() -> WorkspaceError {
    WorkspaceError::new(
        "needs_login",
        "Microsoft 365 isn't connected: sign in to Microsoft in Connect's Settings → Microsoft 365",
    )
}

fn iso(at: i64) -> String {
    chrono::DateTime::from_timestamp(at, 0)
        .map(|d| d.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        .unwrap_or_default()
}

/// Which channel of own messages to read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SentChannel {
    Mail,
    Chat,
    #[default]
    All,
}

/// What `plugin_sent` narrows the user's own messages by: a person (mail address, matched
/// against to and cc; Teams id, matched against the members of a one-to-one chat) and a chat.
#[derive(Debug, Clone, Default)]
pub struct SentFilter {
    pub channel: SentChannel,
    /// Lowercase.
    pub address: Option<String>,
    pub teams_id: Option<String>,
    pub chat_id: Option<String>,
}

/// The user's own synced mail and chat messages a view of `scope` sees that match `f` and are
/// not older than `since` (seconds), newest first, at most `limit`: a bounded query, never a
/// scan under the lock.
pub fn own_sent(
    repo: &super::repository::Repository,
    scope: &super::repository::SnapshotScope,
    f: &SentFilter,
    since: i64,
    limit: usize,
) -> Result<Vec<Record>> {
    repo.visible_own_messages(scope, f, since, limit)
}

/// The words of `q`, each found (any case) in `text`.
fn matches(q: &[String], text: &str) -> bool {
    let t = text.to_lowercase();
    q.iter().all(|w| t.contains(w.as_str()))
}

impl Core {
    /// The signed-in account plugins read through, or "isn't connected".
    fn plugin_connection(&self) -> Result<Connection> {
        let r = self.repo()?;
        let id = r.settings()?.active_connection.ok_or_else(not_connected)?;
        let c = r.connection(&id).map_err(|_| not_connected())?;
        if c.status != "connected" {
            return Err(not_connected());
        }
        Ok(c)
    }

    /// The synced messages of `channel` (`mail`, `chat`) the active workspace shows.
    fn plugin_messages(&self, channel: &str) -> Result<Vec<Record>> {
        Ok(self
            .plugin_sources_of(&["message"])?
            .into_iter()
            .filter(|r| r.data["channel"] == channel)
            .collect())
    }

    /// `replyContext.sent(filter)`: the user's own synced mail and chat messages (`isMine`),
    /// newest first. `channel` is `mail`, `chat` (Teams chats and channel posts) or `all`;
    /// `days` (1-180, default 90) and `limit` (1-200, default 100) are clamped; `person`
    /// `{address, teamsId}` and `chatId` narrow it. Reads Connect's own records only, never
    /// Microsoft; `to` holds names (the chat title for chats), never addresses.
    pub(crate) fn plugin_sent(&self, filter: Value) -> Result<Value> {
        self.plugin_connection()?;
        let channel = filter["channel"].as_str().unwrap_or("all");
        if !matches!(channel, "mail" | "chat" | "all") {
            return Err(WorkspaceError::new(
                "invalid",
                "channel must be mail, chat or all",
            ));
        }
        let days = filter["days"].as_i64().unwrap_or(90).clamp(1, 180);
        let limit = filter["limit"].as_i64().unwrap_or(100).clamp(1, 200) as usize;
        let since = chrono::Utc::now().timestamp() - days * 86_400;
        let f = SentFilter {
            channel: match channel {
                "mail" => SentChannel::Mail,
                "chat" => SentChannel::Chat,
                _ => SentChannel::All,
            },
            address: filter["person"]["address"]
                .as_str()
                .map(|a| a.trim().to_lowercase())
                .filter(|a| !a.is_empty()),
            teams_id: filter["person"]["teamsId"]
                .as_str()
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty()),
            chat_id: filter["chatId"]
                .as_str()
                .filter(|c| !c.is_empty())
                .map(str::to_string),
        };
        let repo = self.repo()?;
        let scope = repo.snapshot_scope()?;
        let mine = own_sent(&repo, &scope, &f, since, limit)?;
        drop(repo);
        let messages: Vec<Value> = mine
            .iter()
            .map(|m| {
                let d = &m.data;
                let is_chat = d["channel"] == "chat";
                let to: Vec<String> = if is_chat {
                    vec![super::prompts::sanitize_line(
                        d["title"].as_str().unwrap_or(""),
                        200,
                    )]
                } else {
                    d["to"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|r| r["emailAddress"]["name"].as_str())
                        .map(|n| super::prompts::sanitize_line(n, 200))
                        .filter(|n| !n.is_empty() && !n.contains('@'))
                        .collect()
                };
                json!({
                    "channel": d["channel"],
                    "at": iso(d["at"].as_i64().unwrap_or(0)),
                    "text": super::prompts::sanitize_text(d["text"].as_str().unwrap_or(""), SENT_TEXT_MAX),
                    "subject": if is_chat { Value::Null } else { d["title"].clone() },
                    "to": to,
                    "chatType": if is_chat { d["chatType"].clone() } else { Value::Null },
                })
            })
            .collect();
        Ok(json!({"messages": messages}))
    }

    /// The user's local day of `at`, in the workspace's time zone.
    fn plugin_day(&self, at: i64) -> String {
        let zone: chrono_tz::Tz = self
            .repo()
            .ok()
            .and_then(|r| r.settings().ok())
            .and_then(|s| s.time_zone.parse().ok())
            .unwrap_or(chrono_tz::UTC);
        chrono::DateTime::from_timestamp(at, 0)
            .map(|d| d.with_timezone(&zone).format("%Y-%m-%d").to_string())
            .unwrap_or_default()
    }

    /// `m365.search(q, {kinds, days, limit})`: mail conversations and Teams chats whose messages
    /// hold every word of `q`, newest first, `limit` of each kind.
    pub(crate) fn plugin_m365_search(
        &self,
        q: &str,
        kinds: &[String],
        days: i64,
        limit: usize,
        now: i64,
    ) -> Result<Value> {
        self.plugin_connection()?;
        let words: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
        let limit = limit.clamp(1, SEARCH_LIMIT_MAX);
        let since = now - days.clamp(1, 365) * 86_400;
        let mut results = Vec::new();
        if words.is_empty() {
            return Ok(json!({"query": q, "results": [], "errors": null}));
        }
        for (kind, channel, key) in [
            ("mail", "mail", "conversationId"),
            ("chats", "chat", "chatId"),
        ] {
            if !kinds.iter().any(|k| k == kind) {
                continue;
            }
            // The newest message of each conversation or chat that matches.
            let mut newest: BTreeMap<String, Record> = BTreeMap::new();
            for m in self.plugin_messages(channel)? {
                let at = m.data["at"].as_i64().unwrap_or(0);
                let text = format!(
                    "{} {} {} {}",
                    m.data["title"].as_str().unwrap_or(""),
                    m.data["text"].as_str().unwrap_or(""),
                    m.data["from"].as_str().unwrap_or(""),
                    m.data["fromAddress"].as_str().unwrap_or("")
                );
                if at < since || m.data["deleted"] == true || !matches(&words, &text) {
                    continue;
                }
                let group = m.data[key].as_str().unwrap_or(&m.id).to_string();
                let newer = newest
                    .get(&group)
                    .is_none_or(|n| n.data["at"].as_i64().unwrap_or(0) < at);
                if newer {
                    newest.insert(group, m);
                }
            }
            let mut found: Vec<Record> = newest.into_values().collect();
            found.sort_by_key(|m| std::cmp::Reverse(m.data["at"].as_i64().unwrap_or(0)));
            for m in found.into_iter().take(limit) {
                let from = json!({"name": m.data["from"], "email": m.data["fromAddress"]});
                let preview: String = m.data["text"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(200)
                    .collect();
                results.push(if kind == "mail" {
                    json!({"kind": "mail", "id": m.data["providerId"].as_str().unwrap_or(&m.id),
                           "subject": m.data["title"], "from": from, "at": iso(m.data["at"].as_i64().unwrap_or(0)),
                           "summary": preview, "url": m.data["url"], "conversation_id": m.data["conversationId"]})
                } else {
                    json!({"kind": "chats", "id": m.data["chatId"], "chat": m.data["chatId"], "channel": null,
                           "topic": m.data["title"], "from": from, "at": iso(m.data["at"].as_i64().unwrap_or(0)),
                           "summary": preview, "url": m.data["url"]})
                });
            }
        }
        Ok(json!({"query": q, "results": results, "errors": null}))
    }

    /// `m365.mailThread(message)`: the conversation of a mail (by its Graph id), oldest first,
    /// each message's text read in full from Microsoft (its preview when that fails).
    pub(crate) async fn plugin_mail_thread(&self, message: &str) -> Result<Value> {
        let c = self.plugin_connection()?;
        let mail = self.plugin_messages("mail")?;
        let picked = mail
            .iter()
            .find(|m| m.data["providerId"] == message || m.id == message)
            .ok_or_else(|| {
                WorkspaceError::new(
                    "not_found",
                    "Connect has no such mail: it may be older than what it keeps",
                )
            })?;
        let conversation = picked.data["conversationId"].clone();
        let mut thread: Vec<&Record> = mail
            .iter()
            .filter(|m| {
                !conversation.is_null() && m.data["conversationId"] == conversation
                    || m.id == picked.id
            })
            .collect();
        thread.sort_by_key(|m| m.data["at"].as_i64().unwrap_or(0));
        thread.truncate(THREAD_MAX);
        let mut messages = Vec::new();
        for m in thread {
            let provider = m.data["providerId"].as_str().unwrap_or("");
            let full = if provider.is_empty() {
                None
            } else {
                self.graph_reads
                    .get(self, &c, &mail_body_url(provider))
                    .await
                    .ok()
                    .and_then(|a| body_text(&a))
            };
            let to: Vec<Value> = m.data["to"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| json!({"name": r["emailAddress"]["name"], "email": r["emailAddress"]["address"]}))
                .collect();
            let mut out = json!({
                "id": if provider.is_empty() { m.id.as_str() } else { provider },
                "subject": m.data["title"],
                "from": {"name": m.data["from"], "email": m.data["fromAddress"]},
                "to": to,
                "at": iso(m.data["at"].as_i64().unwrap_or(0)),
                "text": full.clone().unwrap_or_else(|| m.data["text"].as_str().unwrap_or("").to_string()),
                "url": m.data["url"],
                "files": [],
            });
            if m.data["hasAttachments"] == true {
                out["files_error"] = json!("Connect doesn't list a mail's attachments yet");
            }
            if full.is_none() {
                out["partial"] = json!(true);
            }
            messages.push(out);
        }
        Ok(json!({
            "subject": picked.data["title"],
            "picked": picked.data["providerId"].as_str().unwrap_or(&picked.id),
            "messages": messages,
        }))
    }

    /// `m365.chat(chat, {since, until})`: what was written in a Teams chat on those local days
    /// (both in; `until` today and `since` six days before by default), oldest first.
    pub(crate) fn plugin_chat(
        &self,
        chat: &str,
        since: Option<&str>,
        until: Option<&str>,
        now: i64,
    ) -> Result<Value> {
        self.plugin_connection()?;
        let today = self.plugin_day(now);
        let until = until
            .filter(|d| d.len() == 10)
            .map_or(today, str::to_string);
        let since = since
            .filter(|d| d.len() == 10)
            .map(str::to_string)
            .unwrap_or_else(|| self.plugin_day(now - 6 * 86_400));
        let mut msgs: Vec<Record> = self
            .plugin_messages("chat")?
            .into_iter()
            .filter(|m| m.data["chatId"] == chat && m.data["deleted"] != true)
            .filter(|m| {
                let day = self.plugin_day(m.data["at"].as_i64().unwrap_or(0));
                day >= since && day <= until
            })
            .collect();
        msgs.sort_by_key(|m| m.data["at"].as_i64().unwrap_or(0));
        msgs.truncate(CHAT_MESSAGES_MAX);
        let mut members: Vec<String> = Vec::new();
        for m in &msgs {
            if let Some(n) = m.data["from"].as_str().filter(|n| !n.is_empty()) {
                if !members.iter().any(|x| x == n) {
                    members.push(n.to_string());
                }
            }
        }
        let first = msgs.first();
        Ok(json!({
            "id": chat,
            "topic": first.map_or(Value::Null, |m| m.data["title"].clone()),
            "members": members.iter().map(|n| json!({"name": n, "email": null})).collect::<Vec<_>>(),
            "url": first.map_or(Value::Null, |m| m.data["url"].clone()),
            "since": since,
            "until": until,
            "messages": msgs.iter().map(|m| json!({
                "id": m.id, "at": iso(m.data["at"].as_i64().unwrap_or(0)), "from": m.data["from"],
                "text": m.data["text"], "files": [],
            })).collect::<Vec<_>>(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::plugin_data::tests::{seed, source};
    use crate::workspace::test_core;
    use std::sync::Arc;

    fn mine(id: &str, at: i64, mail: bool) -> Record {
        source(
            id,
            "message",
            if mail { "mail:inbox" } else { "chat:19:x" },
            at,
            json!({"channel": if mail { "mail" } else { "chat" }, "text": id, "isMine": true,
                "at": at, "chatId": "19:x", "to": []}),
        )
    }

    #[test]
    fn own_sent_is_bounded_and_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
        seed(&core);
        let now = chrono::Utc::now().timestamp();
        {
            let mut r = core.repo().unwrap();
            for i in 0..50 {
                r.put_record(&mine(&format!("m{i}"), now - 1000 + i * 10, i % 2 == 0))
                    .unwrap();
            }
            let mut other = mine("theirs", now, true);
            other.data["isMine"] = json!(false);
            r.put_record(&other).unwrap();
            r.put_record(&mine("old", now - 100_000, true)).unwrap();
        }
        let r = core.repo().unwrap();
        let scope = r.snapshot_scope().unwrap();
        let got = own_sent(&r, &scope, &SentFilter::default(), now - 5_000, 3).unwrap();
        let ids: Vec<&str> = got.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, vec!["m49", "m48", "m47"]);
        let all = own_sent(&r, &scope, &SentFilter::default(), now - 5_000, 500).unwrap();
        assert_eq!(all.len(), 50, "not-mine and too-old messages are left out");
    }
}
