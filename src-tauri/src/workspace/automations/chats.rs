//! The "Teams conversations I choose" Read item: every message of the chats and channels an
//! automation names, for its period, read from Microsoft as the run starts (the Inbox keeps only
//! a conversation's newest messages). A link keeps its address, and files and quoted replies are
//! named, so Claude knows they are there. The newest pictures go to Claude as images, each
//! "[picture N]" where its message shows it; the others stay `[image]`. Nothing read here is
//! stored but the ids and times of the messages given, in the run's `coverage.given`.
use super::coverage::{chat_message_key, Covered};
use super::rules::{ReadSet, MAX_CHAT_DAYS};
use crate::ai::command::RunImage;
use crate::workspace::{graph, models::*, pictures, Core};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// Messages read per conversation, the newest kept: more than a busy chat writes in a week.
pub const MAX_MESSAGES: usize = 300;
/// Microsoft reads per channel: root pages and one replies read per thread.
pub const CHANNEL_CALLS: usize = 40;
/// How long the whole read of the chosen conversations may take.
pub const READ_DEADLINE_SECS: u64 = 120;
/// A chat's messages come in pages of 50.
const CHAT_PAGE: usize = 50;
/// Pictures one run gives Claude: the newest of all the chosen conversations.
pub const MAX_RUN_PICTURES: usize = 8;
/// Where a picture was in a message's text, until the run knows which pictures Claude gets.
const PICTURE_MARK: char = '\u{FFFC}';

/// A conversation whose read stopped early: lines before `read_back_to` were not shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadCut {
    /// The chat id, or `channel:<team>:<channel>`.
    pub conversation: String,
    pub label: String,
    /// When the oldest line shown was written (the read's time when none was).
    pub read_back_to: i64,
    /// `cap` (message limit), `calls` (Microsoft call limit), `deadline` or `budget`.
    pub reason: &'static str,
}

/// One chosen chat or channel as the run read it.
#[derive(Debug, Clone, Default)]
pub struct ConversationRead {
    /// The chat id, or `channel:<team>:<channel>` (the coverage key).
    pub conversation: String,
    /// The chat's title, or `Team · #channel`.
    pub label: String,
    /// From when it was read: the period's start, or a few minutes before the automation's last
    /// run read it ([`super::coverage::CHAT_OVERLAP_SECS`]).
    pub since: i64,
    /// Read only from the automation's last run on.
    pub new_since_last_run: bool,
    /// Its messages of the period, oldest first, without those the last runs gave Claude.
    pub lines: Vec<ChatLine>,
    /// Why older messages of the period were left unread.
    pub cut: Option<ReadCut>,
    /// Why the conversation could not be read (Microsoft's sentence, or Connect's).
    pub error: Option<String>,
    /// The pictures of this conversation Claude gets, labelled as its lines name them.
    pub pictures: Vec<RunImage>,
}

impl ConversationRead {
    /// A Teams channel, not a chat.
    pub fn is_channel(&self) -> bool {
        self.conversation.starts_with("channel:")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLine {
    /// Microsoft's id of the message.
    pub id: String,
    pub at: i64,
    pub from: String,
    pub mine: bool,
    /// What it says; a picture is `[picture N]` when Claude gets it, else `[image]`.
    pub text: String,
    /// The address of each picture in `text`, in order (`None`: one Connect cannot download).
    /// Read by [`Core::read_chosen_conversations`] and then cleared.
    pub pictures: Vec<Option<String>>,
    /// A channel message's thread, keyed like the Inbox: `channel:<team>:<channel>:<root>`.
    pub thread: Option<String>,
    /// A thread's first post written before the period, shown for its replies in the period.
    pub context: bool,
    /// The link preview cards Teams attached (`relevance::link_cards`).
    pub cards: Vec<super::relevance::LinkCard>,
}

/// The first day the run reads: `days` (1 to 7) before `now`.
pub fn period_start(read: &ReadSet, now: i64) -> i64 {
    now - i64::from(read.chats_days.clamp(1, MAX_CHAT_DAYS)) * 86_400
}

/// What one chosen conversation is.
enum Chosen<'a> {
    Chat(&'a str),
    Channel(String, String),
}

impl Core {
    /// Each chat of `read.chats`, then each channel of `read.channels`, in the order chosen,
    /// from the period's start or, for one the automation's last run read (`covered`), from a
    /// few minutes before it, without the messages the last runs gave Claude. A conversation
    /// Microsoft refuses or no longer has, or a channel the account cannot read, is read as its
    /// error; signing out, going offline or throttling stops the run. The whole read stops after
    /// [`READ_DEADLINE_SECS`]: the conversations left are cut.
    pub(super) async fn read_chosen_conversations(
        &self,
        c: &Connection,
        read: &ReadSet,
        now: i64,
        covered: Option<&Covered>,
        cancel: &CancellationToken,
    ) -> Result<Vec<ConversationRead>> {
        if !read.chats.is_empty() && !graph::permitted(c, "chats") {
            return Err(WorkspaceError::new(
                "permission_required",
                "Turn on Teams chats in Settings → Microsoft 365. This automation reads chats you chose.",
            ));
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(READ_DEADLINE_SECS);
        let period = period_start(read, now);
        let catalog = |name: &str| {
            self.repo()
                .and_then(|r| r.record("catalog", name, Some(&c.id), None))
                .map(|r| r.data)
                .unwrap_or(Value::Null)
        };
        let chats = catalog("chats");
        let channels = if read.channels.is_empty() {
            Value::Null
        } else {
            catalog("channels")
        };
        let chosen = read.chats.iter().map(|id| Chosen::Chat(id)).chain(
            read.channels
                .iter()
                .filter_map(|r| graph::parse_channel_ref(r).map(|(t, ch)| Chosen::Channel(t, ch))),
        );
        let mut out = Vec::new();
        for target in chosen {
            let (conversation, label) = match &target {
                Chosen::Chat(id) => {
                    let chat = chats["values"]
                        .as_array()
                        .and_then(|all| all.iter().find(|x| x["id"].as_str() == Some(id)))
                        .cloned()
                        .unwrap_or(Value::Null);
                    (id.to_string(), graph::chat_title(&chat, &c.user_id))
                }
                Chosen::Channel(t, ch) => (
                    format!("channel:{t}:{ch}"),
                    graph::channel_label(&channels, t, ch),
                ),
            };
            let last = covered
                .and_then(|cv| cv.chat_since(&conversation))
                .filter(|t| *t > period);
            let since = last.unwrap_or(period);
            let mut one = ConversationRead {
                conversation,
                label,
                since,
                new_since_last_run: last.is_some(),
                ..ConversationRead::default()
            };
            if let Chosen::Channel(..) = target {
                if c.refused.iter().any(|s| s == "channels") {
                    one.error =
                        Some("Microsoft refused Teams channel access for this account.".into());
                } else if !graph::permitted(c, "channels") {
                    one.error = Some(
                        "Turn on Teams channels in Settings → Microsoft 365 to read this channel."
                            .into(),
                    );
                }
                if one.error.is_some() {
                    out.push(one);
                    continue;
                }
            }
            let fetch = async {
                match &target {
                    Chosen::Chat(id) => self
                        .chat_messages_since(c, id, since, MAX_MESSAGES / CHAT_PAGE)
                        .await
                        .map(|(items, more)| (items, more.then_some("cap"))),
                    Chosen::Channel(t, ch) => {
                        self.channel_messages_since(c, t, ch, since, CHANNEL_CALLS, MAX_MESSAGES)
                            .await
                    }
                }
            };
            let answer = tokio::select! {
                _ = cancel.cancelled() => {
                    return Err(WorkspaceError::new("cancelled", "The run was stopped."));
                }
                answer = tokio::time::timeout_at(deadline, fetch) => answer,
            };
            let stopped = match answer {
                Err(_) => Some("deadline"),
                Ok(Ok((items, stopped))) => {
                    one.lines = conversation_lines(&target, &items, &c.user_id, |key| {
                        covered.is_some_and(|cv| cv.gave(&chat_message_key(&one.conversation, key)))
                    });
                    stopped
                }
                Ok(Err(e))
                    if matches!(
                        e.code.as_str(),
                        "not_found" | "permission_required" | "provider"
                    ) =>
                {
                    one.error = Some(e.message);
                    None
                }
                Ok(Err(e)) => return Err(e),
            };
            one.cut = stopped.map(|reason| ReadCut {
                conversation: one.conversation.clone(),
                label: one.label.clone(),
                read_back_to: one.lines.first().map_or(now, |l| l.at),
                reason,
            });
            out.push(one);
        }
        self.give_pictures(c, &mut out, cancel).await;
        Ok(out)
    }

    /// Reads the newest [`MAX_RUN_PICTURES`] pictures of the conversations `chats`, numbers the ones read in
    /// reading order, and names every picture in its line: `[picture N]` or `[image]`.
    async fn give_pictures(
        &self,
        c: &Connection,
        chats: &mut [ConversationRead],
        cancel: &CancellationToken,
    ) {
        // (when, chat, line, picture in the line, address)
        let mut found: Vec<(i64, usize, usize, usize, String)> = Vec::new();
        for (ci, chat) in chats.iter().enumerate() {
            for (li, line) in chat.lines.iter().enumerate() {
                for (k, url) in line.pictures.iter().enumerate() {
                    if let Some(url) = url {
                        found.push((line.at, ci, li, k, url.clone()));
                    }
                }
            }
        }
        found.sort_by_key(|f| std::cmp::Reverse(f.0));
        found.truncate(MAX_RUN_PICTURES);
        found.sort_by_key(|f| (f.1, f.2, f.3));
        let urls: Vec<String> = found.iter().map(|f| f.4.clone()).collect();
        let read = if urls.is_empty() {
            Vec::new()
        } else {
            self.read_pictures(c, &urls, cancel).await
        };
        let mut labels: HashMap<(usize, usize), Vec<Option<String>>> = HashMap::new();
        let mut n = 0;
        for (f, picture) in found.iter().zip(read) {
            let Some(picture) = picture else { continue };
            n += 1;
            let image = pictures::run_image(n, picture);
            let slots = chats[f.1].lines[f.2].pictures.len();
            labels
                .entry((f.1, f.2))
                .or_insert_with(|| vec![None; slots])[f.3] = Some(image.label.clone());
            chats[f.1].pictures.push(image);
        }
        for (ci, chat) in chats.iter_mut().enumerate() {
            for (li, line) in chat.lines.iter_mut().enumerate() {
                let given = labels.get(&(ci, li)).map_or(&[][..], Vec::as_slice);
                line.text = label_marks(&line.text, given);
                line.pictures.clear();
            }
        }
    }
}

/// `text` with its picture marks named: the k-th as `labels[k]` ("[picture 3]") when Claude
/// gets it, else `[image]`.
fn label_marks(text: &str, labels: &[Option<String>]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut k = 0;
    for ch in text.chars() {
        if ch == PICTURE_MARK {
            out.push_str(
                labels
                    .get(k)
                    .cloned()
                    .flatten()
                    .as_deref()
                    .unwrap_or("[image]"),
            );
            k += 1;
        } else {
            out.push(ch);
        }
    }
    out
}

/// The lines of one conversation's messages, without empty ones and those `given` (by message
/// id) to the last runs; a channel's earlier post stays only while a reply of it does.
fn conversation_lines(
    target: &Chosen<'_>,
    items: &[Value],
    me: &str,
    given: impl Fn(&str) -> bool,
) -> Vec<ChatLine> {
    let lines: Vec<ChatLine> = items
        .iter()
        .map(|m| match target {
            Chosen::Chat(id) => chat_line(m, me, id),
            Chosen::Channel(t, ch) => channel_line(m, me, t, ch),
        })
        .filter(|l| !l.text.is_empty() && (l.context || !given(&l.id)))
        .collect();
    let answered: HashSet<&Option<String>> = lines
        .iter()
        .filter(|l| !l.context)
        .map(|l| &l.thread)
        .collect();
    lines
        .iter()
        .filter(|l| !l.context || answered.contains(&l.thread))
        .cloned()
        .collect()
}

/// One Graph message of chat `chat_id` as a line: who, when and what it says, its pictures
/// marked.
pub fn chat_line(m: &Value, me: &str, chat_id: &str) -> ChatLine {
    let id = m["id"].as_str().unwrap_or("");
    message_line(m, me, &pictures::PictureHome::chat(chat_id, id))
}

/// One Graph message of channel `team`:`channel` as a line, with its thread (`replyToId`, or
/// its own id for a thread's first post) and whether it is an earlier post shown as context.
fn channel_line(m: &Value, me: &str, team: &str, channel: &str) -> ChatLine {
    let id = m["id"].as_str().unwrap_or("");
    let root = m["replyToId"]
        .as_str()
        .filter(|r| !r.is_empty())
        .unwrap_or(id);
    let home = pictures::PictureHome::channel(team, channel, root, id);
    ChatLine {
        thread: Some(format!("channel:{team}:{channel}:{root}")),
        context: m["context"] == Value::Bool(true),
        ..message_line(m, me, &home)
    }
}

fn message_line(m: &Value, me: &str, home: &pictures::PictureHome) -> ChatLine {
    let from = m["from"]["user"]["displayName"]
        .as_str()
        .or_else(|| m["from"]["application"]["displayName"].as_str())
        .unwrap_or("Someone")
        .trim()
        .to_string();
    let (text, pictures) = marked_message_text(m, Some(home));
    ChatLine {
        id: m["id"].as_str().unwrap_or("").to_string(),
        at: graph::timestamp(m["createdDateTime"].as_str().unwrap_or("")),
        from,
        mine: !me.is_empty() && m["from"]["user"]["id"].as_str() == Some(me),
        text,
        pictures,
        thread: None,
        context: false,
        cards: super::relevance::link_cards(m),
    }
}

/// A chat message's text with what plain text loses named: `text (address)` for a link whose
/// text is not its address, `[image]` for an inline picture, an emoji as itself, then each
/// attachment: `[file: name address]`, `[quoting Ann: …]`, `[card]`.
#[cfg(test)]
pub fn message_text(m: &Value) -> String {
    label_marks(&marked_message_text(m, None).0, &[])
}

/// [`message_text`] with each inline picture as a mark, and the addresses of the pictures in
/// order that are the message's at `home` (none without one).
fn marked_message_text(
    m: &Value,
    home: Option<&pictures::PictureHome>,
) -> (String, Vec<Option<String>>) {
    let body = m["body"]["content"].as_str().unwrap_or("");
    let (mut text, pictures) = if m["body"]["contentType"]
        .as_str()
        .is_some_and(|t| t.eq_ignore_ascii_case("text"))
    {
        (body.replace(PICTURE_MARK, ""), Vec::new())
    } else {
        marked_html_text(body, home)
    };
    for a in m["attachments"].as_array().into_iter().flatten() {
        let name = a["name"].as_str().map(str::trim).unwrap_or("");
        let kind = a["contentType"].as_str().unwrap_or("");
        let note = match kind {
            "reference" => {
                let url = a["contentUrl"].as_str().unwrap_or("").trim();
                let name = if name.is_empty() { "a file" } else { name };
                if url.is_empty() {
                    format!("[file: {name}]")
                } else {
                    format!("[file: {name} {url}]")
                }
            }
            "messageReference" => quoted(a),
            k if k.starts_with("application/vnd.microsoft.card") => "[card]".to_string(),
            k if k.starts_with("image/") => format!("[image{}]", named(name)),
            _ if name.is_empty() => "[attachment]".to_string(),
            _ => format!("[attachment: {name}]"),
        };
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&note);
    }
    (text.trim().to_string(), pictures)
}

fn named(name: &str) -> String {
    if name.is_empty() {
        String::new()
    } else {
        format!(": {name}")
    }
}

/// A quoted reply: its sender and the start of what it said.
fn quoted(a: &Value) -> String {
    let inner: Value = a["content"]
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null);
    let who = inner["messageSender"]["user"]["displayName"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("a message");
    let preview: String = inner["messagePreview"]
        .as_str()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let preview: String = if preview.chars().count() > 160 {
        format!("{}…", preview.chars().take(159).collect::<String>())
    } else {
        preview
    };
    if preview.is_empty() {
        format!("[quoting {who}]")
    } else {
        format!("[quoting {who}: {preview}]")
    }
}

/// Teams HTML as text: paragraphs and breaks as new lines, a link's address kept, a picture as
/// `[image]` (an emoji picture as its own character), entities decoded, other tags dropped.
#[cfg(test)]
pub fn html_text(html: &str) -> String {
    label_marks(&marked_html_text(html, None).0, &[])
}

/// The addresses of the pictures Teams HTML of the message at `home` shows, in order (`None`:
/// one Connect cannot download). Emoji are not pictures.
pub(in crate::workspace) fn html_pictures(
    html: &str,
    home: Option<&pictures::PictureHome>,
) -> Vec<Option<String>> {
    marked_html_text(html, home).1
}

/// [`html_text`] with each picture as a mark, and the pictures' addresses in order: only those
/// hosted in the message at `home` (`pictures::hosted_picture_url`).
fn marked_html_text(
    html: &str,
    home: Option<&pictures::PictureHome>,
) -> (String, Vec<Option<String>>) {
    let html = html.replace(PICTURE_MARK, "");
    let mut pictures = Vec::new();
    let mut out = String::new();
    let mut link: Option<(String, usize)> = None;
    let mut rest = html.as_str();
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('>') else {
            rest = "";
            break;
        };
        let tag = &after[..close];
        rest = &after[close + 1..];
        let lower = tag.trim().to_ascii_lowercase();
        let name: String = lower
            .trim_start_matches('/')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric())
            .collect();
        let closing = lower.starts_with('/');
        match (name.as_str(), closing) {
            ("a", false) => link = attr(tag, "href").map(|h| (h, out.len())),
            ("a", true) => {
                if let Some((href, start)) = link.take() {
                    let shown = out[start..].trim().to_string();
                    let address = decode(&href);
                    if shown.is_empty() {
                        out.push_str(&address);
                    } else if shown != address && address.starts_with("http") {
                        out.push_str(&format!(" ({address})"));
                    }
                }
            }
            ("img", _) => {
                let emoji = attr(tag, "itemtype").is_some_and(|t| t.contains("Emoji"));
                match attr(tag, "alt").filter(|a| emoji && !a.trim().is_empty()) {
                    Some(alt) => out.push_str(&decode(&alt)),
                    None => {
                        out.push_str(&format!(" {PICTURE_MARK} "));
                        pictures.push(attr(tag, "src").and_then(|src| {
                            home.and_then(|home| pictures::hosted_picture_url(&src, home))
                        }));
                    }
                }
            }
            ("emoji", false) => {
                if let Some(alt) = attr(tag, "alt") {
                    out.push_str(&decode(&alt));
                }
            }
            ("br", _) => out.push('\n'),
            ("p" | "div" | "li" | "tr" | "blockquote" | "h1" | "h2" | "h3", true) => out.push('\n'),
            ("li", false) => out.push_str("- "),
            _ => {}
        }
    }
    out.push_str(rest);
    let text = decode(&out);
    let text = text
        .lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("\n")
        .split("\n\n\n")
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_string();
    (text, pictures)
}

/// The character a Teams emoji tag stands for: `<emoji alt="😂">`, or an `<img>` whose itemtype
/// is an emoji (the inside of the tag, without `<` and `>`). For text that drops every other tag
/// (`graph::plain_html`), so a message that is only an emoji is not blank.
pub(in crate::workspace) fn emoji_alt(tag: &str) -> Option<String> {
    let lower = tag.trim().to_ascii_lowercase();
    let emoji = lower.starts_with("emoji")
        || (lower.starts_with("img") && attr(tag, "itemtype").is_some_and(|t| t.contains("Emoji")));
    attr(tag, "alt")
        .filter(|a| emoji && !a.trim().is_empty())
        .map(|a| decode(&a))
}

/// The value of `name="…"` (or `'…'`) in a tag.
fn attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut from = 0;
    while let Some(i) = lower[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        let before_ok = at == 0 || lower.as_bytes()[at - 1].is_ascii_whitespace();
        let rest = tag[at + name.len()..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let rest = rest[1..].trim_start();
        let quote = rest.chars().next()?;
        if quote == '"' || quote == '\'' {
            return rest[1..]
                .find(quote)
                .map(|end| rest[1..1 + end].to_string());
        }
        return Some(rest.split_whitespace().next().unwrap_or("").to_string());
    }
    None
}

fn decode(s: &str) -> String {
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn html_keeps_link_addresses_names_pictures_and_breaks_paragraphs() {
        let html = r#"<p>See <a href="https://example.com/doc?a=1&amp;b=2">the doc</a> and <a href="https://example.com/x">https://example.com/x</a></p><p>pic: <img src="https://graph.microsoft.com/v1.0/chats/x/messages/1/hostedContents/aa/$value" alt="image"></p><p>ok <emoji id="1f44d" alt="👍" title="Like"></emoji> &lt;b&gt;</p>"#;
        assert_eq!(
            html_text(html),
            "See the doc (https://example.com/doc?a=1&b=2) and https://example.com/x\npic: [image]\nok 👍 <b>"
        );
        let emoji = r#"<img itemtype="http://schema.skype.com/Emoji" alt="😂" src="x">"#;
        assert_eq!(html_text(emoji), "😂");
        assert_eq!(html_text(r#"<a href="mailto:x@example.com">x</a>"#), "x");
    }

    #[test]
    fn attachments_are_named_after_the_text() {
        let m = json!({
            "body": {"contentType": "html", "content": "<p>Here</p><attachment id=\"a1\"></attachment>"},
            "attachments": [
                {"contentType": "reference", "name": "plan.xlsx", "contentUrl": "https://contoso.sharepoint.com/plan.xlsx"},
                {"contentType": "messageReference", "content": "{\"messagePreview\":\"Can you check   the numbers?\",\"messageSender\":{\"user\":{\"displayName\":\"Ann Lee\"}}}"},
                {"contentType": "application/vnd.microsoft.card.adaptive", "content": "{}"},
                {"contentType": "image/png", "name": "screen.png"},
                {"contentType": "something/else"}
            ]
        });
        assert_eq!(
            message_text(&m),
            "Here\n[file: plan.xlsx https://contoso.sharepoint.com/plan.xlsx]\n[quoting Ann Lee: Can you check the numbers?]\n[card]\n[image: screen.png]\n[attachment]"
        );
        let plain = json!({"body": {"contentType": "text", "content": "a <b> c"}});
        assert_eq!(message_text(&plain), "a <b> c");
    }

    #[test]
    fn a_line_names_the_sender_and_whether_it_is_mine() {
        let m = json!({
            "createdDateTime": "2026-12-04T10:00:00Z",
            "from": {"user": {"id": "me-1", "displayName": "Me Myself"}},
            "body": {"contentType": "html", "content": "hi"}
        });
        let line = chat_line(&m, "me-1", "chat-1");
        assert!(line.mine);
        assert_eq!(
            (line.from.as_str(), line.text.as_str()),
            ("Me Myself", "hi")
        );
        let bot =
            json!({"from": {"application": {"displayName": "Bot"}}, "body": {"content": "x"}});
        assert_eq!(chat_line(&bot, "me-1", "chat-1").from, "Bot");
    }

    #[test]
    fn the_period_is_one_to_seven_days() {
        let mut read = ReadSet::default();
        assert_eq!(period_start(&read, 1_000_000), 1_000_000 - 86_400);
        read.chats_days = 3;
        assert_eq!(period_start(&read, 1_000_000), 1_000_000 - 3 * 86_400);
        read.chats_days = 30;
        assert_eq!(period_start(&read, 1_000_000), 1_000_000 - 7 * 86_400);
    }
}
