//! Pictures in Teams and Outlook messages, for Claude to look at. Connect downloads each one from
//! Microsoft with its own sign-in (Claude never gets the token), keeps PNG, JPEG, GIF and WebP
//! pictures up to [`MAX_PICTURE_BYTES`], and gives them to the run as images, each labelled
//! "[picture N]" where its message shows it. Nothing downloaded is stored.
use super::{automations::chats, graph, models::*, prompts::FullTexts, Core};
use crate::ai::command::RunImage;
use serde_json::Value;
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

/// The largest picture given to Claude (Claude takes up to 5 MB once encoded).
pub const MAX_PICTURE_BYTES: usize = 3_500_000;
/// Pictures of one message whose addresses the Inbox keeps.
const MAX_STORED: usize = 4;
/// Pictures a reply in a conversation (a draft, the Twin, or an automation) reads with it.
pub const MAX_REPLY_PICTURES: usize = 4;

/// The Teams message a picture must belong to: its Microsoft Graph path after `/v1.0`, as
/// segments (`chats/{chat}/messages/{message}`, or
/// `teams/{team}/channels/{channel}/messages/{root}` and `…/replies/{reply}` for a reply).
#[derive(Debug, Clone, PartialEq)]
pub struct PictureHome(Vec<String>);

impl PictureHome {
    pub fn chat(chat_id: &str, message_id: &str) -> Self {
        Self(
            ["chats", chat_id, "messages", message_id]
                .map(String::from)
                .to_vec(),
        )
    }
    /// A channel thread's root (`message_id` is `root_id`, or `root_id` is empty) or a reply.
    pub fn channel(team_id: &str, channel_id: &str, root_id: &str, message_id: &str) -> Self {
        let mut path = ["teams", team_id, "channels", channel_id, "messages"]
            .map(String::from)
            .to_vec();
        if root_id.is_empty() || root_id == message_id {
            path.push(message_id.into());
        } else {
            path.extend([root_id.into(), "replies".into(), message_id.into()]);
        }
        Self(path)
    }
    /// Where a stored Teams message lives (`None` for any other record).
    pub fn of(m: &Record) -> Option<Self> {
        let text = |key: &str| m.data[key].as_str().filter(|s| !s.is_empty());
        let message = text("providerId")?;
        if let Some(scope) = m.source.strip_prefix("channel:") {
            let (team, channel) = scope.split_once(':')?;
            Some(Self::channel(
                text("teamId").unwrap_or(team),
                text("channelId").unwrap_or(channel),
                text("replyToId").unwrap_or(""),
                message,
            ))
        } else {
            let chat = text("chatId").or_else(|| m.source.strip_prefix("chat:"))?;
            Some(Self::chat(chat, message))
        }
    }
}

/// The address of a picture Teams hosts in the message at `home`, when `src` is one:
/// `https://graph.microsoft.com/v1.0/{home}/hostedContents/{id}/$value`, with no query or
/// fragment. Anything else (another message's picture, another resource) is not downloaded.
pub fn hosted_picture_url(src: &str, home: &PictureHome) -> Option<String> {
    let src = src.trim().replace("&amp;", "&");
    let url = graph::validate_graph_url(&src).ok()?;
    if url.query().is_some() || url.fragment().is_some() {
        return None;
    }
    let path = url
        .path_segments()?
        .map(unescape)
        .collect::<Option<Vec<String>>>()?;
    let n = home.0.len();
    let fits = path.len() == n + 4
        && path[0] == "v1.0"
        && path[1..=n] == home.0[..]
        && path[n + 1] == "hostedContents"
        && !path[n + 2].is_empty()
        && path[n + 3] == "$value";
    fits.then_some(src)
}

/// The Graph list endpoint for inline attachments on an Outlook message (`provider_id`), selecting
/// metadata only (never `contentBytes`). Note that Exchange Online leaves `hasAttachments` false
/// when a message carries only inline `cid:` images.
pub fn mail_inline_attachments_url(provider_id: &str) -> Option<String> {
    let provider_id = provider_id.trim();
    if provider_id.is_empty() || provider_id == "." || provider_id == ".." {
        return None;
    }
    let id: String = url::form_urlencoded::byte_serialize(provider_id.as_bytes()).collect();
    Some(graph::endpoint(&format!(
        "/me/messages/{id}/attachments?$select=id,name,contentType,size,isInline,contentId"
    )))
}

/// The address of an inline attachment's raw bytes on Outlook message `provider_id`:
/// `https://graph.microsoft.com/v1.0/me/messages/{provider_id}/attachments/{id}/$value`, with no
/// query or fragment. Anything else (another message's attachment, another resource) is refused.
pub fn mail_picture_url(src: &str, provider_id: &str) -> Option<String> {
    let provider_id = provider_id.trim();
    if provider_id.is_empty() || provider_id == "." || provider_id == ".." {
        return None;
    }
    let src = src.trim().replace("&amp;", "&");
    let url = graph::validate_graph_url(&src).ok()?;
    if url.query().is_some() || url.fragment().is_some() {
        return None;
    }
    let path = url
        .path_segments()?
        .map(unescape)
        .collect::<Option<Vec<String>>>()?;
    let fits = path.len() == 7
        && path[0] == "v1.0"
        && path[1] == "me"
        && path[2] == "messages"
        && path[3] == provider_id
        && path[4] == "attachments"
        && !path[5].is_empty()
        && path[5] != "."
        && path[5] != ".."
        && path[6] == "$value";
    fits.then_some(src)
}

/// Builds and validates the `/$value` endpoint for `attachment_id` on Outlook message `provider_id`.
pub fn mail_attachment_value_url(provider_id: &str, attachment_id: &str) -> Option<String> {
    let provider_id = provider_id.trim();
    let attachment_id = attachment_id.trim();
    if provider_id.is_empty() || attachment_id.is_empty() {
        return None;
    }
    let msg: String = url::form_urlencoded::byte_serialize(provider_id.as_bytes()).collect();
    let att: String = url::form_urlencoded::byte_serialize(attachment_id.as_bytes()).collect();
    let candidate = graph::endpoint(&format!("/me/messages/{msg}/attachments/{att}/$value"));
    mail_picture_url(&candidate, provider_id)
}

/// Normalizes a MIME `Content-ID` or `cid:` value (stripping `cid:`, `<...>`, and surrounding
/// whitespace); `None` when empty or containing control/bracket characters.
pub fn normalize_cid(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let rest = if has_cid_prefix(trimmed) {
        &trimmed[4..]
    } else {
        trimmed
    };
    let rest = rest
        .trim()
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .trim_matches(|c| c == '<' || c == '>')
        .trim()
        .to_string();
    let decoded = unescape(&rest).unwrap_or(rest);
    let clean = decoded.trim_matches(|c| c == '<' || c == '>').trim();
    if clean.is_empty()
        || clean
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '[' | ']' | '<' | '>'))
    {
        return None;
    }
    Some(clean.to_string())
}

/// `text` starts with `cid:` in any case. `get` rather than slicing: mail text may hold a letter
/// beyond ASCII there, and a slice inside one panics.
fn has_cid_prefix(text: &str) -> bool {
    text.get(..4)
        .is_some_and(|s| s.eq_ignore_ascii_case("cid:"))
}

/// Finds the closing `>` of an HTML tag, ignoring `>` inside single- or double-quoted attributes.
fn find_tag_close(after: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, b) in after.bytes().enumerate() {
        match (quote, b) {
            (Some(q), c) if c == q => quote = None,
            (None, b'"' | b'\'') => quote = Some(b),
            (None, b'>') => return Some(idx),
            _ => {}
        }
    }
    None
}

/// Extracts an attribute's value from the inside of an HTML tag (`img src="cid:..."`).
fn html_tag_attr(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let mut offset = 0usize;
    while let Some(rel) = lower[offset..].find(name) {
        let idx = offset + rel;
        let before_ok = idx == 0
            || tag[..idx]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_ascii_whitespace() || matches!(c, '/' | '"' | '\''));
        let after = &tag[idx + name.len()..];
        let after_trim = after.trim_start();
        if before_ok && after_trim.starts_with('=') {
            let val = after_trim[1..].trim_start();
            if let Some(quote) = val.chars().next().filter(|&q| q == '"' || q == '\'') {
                let inner = &val[quote.len_utf8()..];
                if let Some(end) = inner.find(quote) {
                    return Some(inner[..end].to_string());
                }
            } else {
                let end = val
                    .find(|c: char| c.is_ascii_whitespace() || c == '/')
                    .unwrap_or(val.len());
                if end > 0 {
                    return Some(val[..end].to_string());
                }
            }
        }
        offset = idx + name.len();
    }
    None
}

/// Replaces `<img ... src="cid:..." ...>` tags in HTML mail bodies with `[cid:...]` placeholders
/// before HTML tags are stripped (`graph::plain_html`), so inline images keep their position in text.
pub fn mark_cid_html(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = find_tag_close(after) else {
            out.push('<');
            out.push_str(after);
            return out;
        };
        let tag = &after[..close];
        rest = &after[close + 1..];
        let trimmed = tag.trim_start();
        let is_img = trimmed
            .get(..3)
            .is_some_and(|s| s.eq_ignore_ascii_case("img"))
            && trimmed[3..]
                .chars()
                .next()
                .is_none_or(|c| c.is_ascii_whitespace() || c == '/');
        let is_emoji = html_tag_attr(tag, "itemtype").is_some_and(|t| t.contains("Emoji"));
        if is_img && !is_emoji {
            if let Some(src) = html_tag_attr(tag, "src") {
                if has_cid_prefix(src.trim_start()) {
                    if let Some(cid) = normalize_cid(&src) {
                        if !out.is_empty() && !out.ends_with(char::is_whitespace) {
                            out.push(' ');
                        }
                        out.push_str(&format!("[cid:{cid}]"));
                        if rest
                            .chars()
                            .next()
                            .is_some_and(|c| !c.is_whitespace() && c != '<')
                        {
                            out.push(' ');
                        }
                        continue;
                    }
                }
            }
        }
        out.push('<');
        out.push_str(tag);
        out.push('>');
    }
    out.push_str(rest);
    out
}

/// Finds `[cid:...]` spans `(start_byte, end_byte_exclusive, normalized_cid)` in `text`.
fn cid_spans(text: &str) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 5 < bytes.len() {
        if bytes[i] == b'[' && has_cid_prefix(&text[i + 1..]) {
            if let Some(rel_end) = text[i + 5..].find(']') {
                let end = i + 5 + rel_end + 1;
                let raw = &text[i + 1..end - 1];
                if let Some(cid) = normalize_cid(raw) {
                    out.push((i, end, cid));
                    i = end;
                    continue;
                }
            }
        }
        let step = text[i..].chars().next().map_or(1, char::len_utf8);
        i += step;
    }
    out
}

fn contains_cid_mark(text: &str) -> bool {
    !cid_spans(text).is_empty()
}

/// Replaces the first `[cid:...]` matching `target_cid` (exact or case-insensitive) with
/// `replacement`; returns `true` when replaced.
fn replace_first_cid(text: &mut String, target_cid: &str, replacement: &str) -> bool {
    let spans = cid_spans(text);
    if let Some((start, end, _)) =
        spans
            .iter()
            .find(|(_, _, cid)| cid == target_cid)
            .or_else(|| {
                spans
                    .iter()
                    .find(|(_, _, cid)| cid.eq_ignore_ascii_case(target_cid))
            })
    {
        text.replace_range(*start..*end, replacement);
        return true;
    }
    false
}

/// Replaces every remaining `[cid:...]` placeholder in `text` with `[image]`.
fn replace_remaining_cids_with_image(text: &str) -> String {
    let spans = cid_spans(text);
    if spans.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0usize;
    for (start, end, _) in spans {
        out.push_str(&text[last..start]);
        out.push_str("[image]");
        last = end;
    }
    out.push_str(&text[last..]);
    out
}

/// Allowed MIME declaration on an attachment metadata item before reading `/$value` (actual magic
/// bytes are still verified by [`media_type`]).
fn allowed_inline_content_type(ct: &str) -> bool {
    let ct = ct.trim().to_ascii_lowercase();
    ct.is_empty() || ct == "application/octet-stream" || ct.starts_with("image/")
}

/// Extracts inline picture `(url, Option<cid>)` candidates from `/me/messages/{id}/attachments`,
/// ordered by their first `[cid:...]` appearance in `message_text` (then attachment list order).
fn mail_inline_candidates(
    page: &Value,
    provider_id: &str,
    message_text: &str,
) -> Vec<(String, Option<String>)> {
    let spans = cid_spans(message_text);
    let mut raw: Vec<(usize, usize, String, Option<String>)> = Vec::new();
    for (idx, att) in page["value"].as_array().into_iter().flatten().enumerate() {
        let odata = att["@odata.type"].as_str().unwrap_or("");
        if odata.eq_ignore_ascii_case("#microsoft.graph.itemAttachment")
            || odata.eq_ignore_ascii_case("#microsoft.graph.referenceAttachment")
        {
            continue;
        }
        let cid = att["contentId"].as_str().and_then(normalize_cid);
        let is_inline = att["isInline"] == true || cid.is_some();
        if !is_inline {
            continue;
        }
        if att["size"]
            .as_u64()
            .is_some_and(|sz| sz as usize > MAX_PICTURE_BYTES)
        {
            continue;
        }
        if !allowed_inline_content_type(att["contentType"].as_str().unwrap_or("")) {
            continue;
        }
        let Some(att_id) = att["id"].as_str().filter(|s| !s.trim().is_empty()) else {
            continue;
        };
        let Some(url) = mail_attachment_value_url(provider_id, att_id) else {
            continue;
        };
        let text_pos = cid
            .as_deref()
            .and_then(|target| {
                spans
                    .iter()
                    .find(|(_, _, c)| c == target || c.eq_ignore_ascii_case(target))
                    .map(|(start, _, _)| *start)
            })
            .unwrap_or(usize::MAX);
        raw.push((text_pos, idx, url, cid));
    }
    raw.sort_by_key(|(pos, idx, _, _)| (*pos, *idx));
    raw.into_iter().map(|(_, _, url, cid)| (url, cid)).collect()
}

/// A path segment with its `%XX` escapes decoded; `None` when one is malformed.
fn unescape(segment: &str) -> Option<String> {
    let mut out = Vec::with_capacity(segment.len());
    let mut rest = segment.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        if b == b'%' {
            let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &tail[2..];
        } else {
            out.push(b);
            rest = tail;
        }
    }
    String::from_utf8(out).ok()
}

/// The addresses of the pictures a Teams message at `home` shows that Connect can download (at
/// most [`MAX_STORED`]), kept on the stored message as `pictures`.
pub fn stored_pictures(m: &Value, home: &PictureHome) -> Vec<String> {
    let html = m["body"]["content"].as_str().unwrap_or("");
    if m["body"]["contentType"]
        .as_str()
        .is_some_and(|t| t.eq_ignore_ascii_case("text"))
    {
        return Vec::new();
    }
    chats::html_pictures(html, Some(home))
        .into_iter()
        .flatten()
        .take(MAX_STORED)
        .collect()
}

/// The media type of a picture, from its first bytes: PNG, JPEG, GIF or WebP; `None` for
/// anything else.
pub fn media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

impl Core {
    /// Each of `urls` read from Microsoft, in order, with its media type: `None` for a picture that could not be read, is not a PNG, JPEG, GIF or WebP, or is over
    /// [`MAX_PICTURE_BYTES`]. A missing picture never fails the run; signing out, going offline,
    /// throttling or a stop leaves the rest unread.
    pub(in crate::workspace) async fn read_pictures(
        &self,
        c: &Connection,
        urls: &[String],
        cancel: &CancellationToken,
    ) -> Vec<Option<(&'static str, Vec<u8>)>> {
        let mut out = Vec::with_capacity(urls.len());
        let mut stopped = false;
        for url in urls {
            if stopped || cancel.is_cancelled() {
                out.push(None);
                continue;
            }
            let read = tokio::select! {
                _ = cancel.cancelled() => {
                    out.push(None);
                    continue;
                }
                read = self.graph_reads.get_bytes(self, c, url) => read,
            };
            match read {
                Ok(bytes) if bytes.len() <= MAX_PICTURE_BYTES => {
                    out.push(media_type(&bytes).map(|kind| (kind, bytes)));
                }
                Ok(_) => out.push(None),
                Err(e) => {
                    stopped = !matches!(e.code.as_str(), "not_found" | "provider");
                    log::info!("workspace: a picture was left out ({})", e.code);
                    out.push(None);
                }
            }
        }
        out
    }
}

impl Core {
    /// The newest pictures of the conversation a reply reads (the answered message's first), at
    /// most [`MAX_REPLY_PICTURES`], numbered in reading order from `1`. Inline mail `[cid:...]`
    /// placeholders are replaced in place by `[picture N]` (or `[image]` when unread); pictures
    /// without a placeholder go before the message's text in `texts`.
    pub(in crate::workspace) async fn conversation_pictures(
        &self,
        c: &Connection,
        window: &[Record],
        answered: &str,
        texts: &mut FullTexts,
        cancel: &CancellationToken,
    ) -> Vec<RunImage> {
        self.conversation_pictures_from(c, window, answered, texts, cancel, 1)
            .await
    }

    /// [`Self::conversation_pictures`] starting labels at `start_index` (so an automation run that
    /// also carries chosen-chat pictures never reuses a `[picture N]` label).
    pub(in crate::workspace) async fn conversation_pictures_from(
        &self,
        c: &Connection,
        window: &[Record],
        answered: &str,
        texts: &mut FullTexts,
        cancel: &CancellationToken,
        start_index: usize,
    ) -> Vec<RunImage> {
        let mut order: Vec<usize> = (0..window.len()).rev().collect();
        if let Some(i) = window.iter().position(|m| m.id == answered) {
            order.retain(|&j| j != i);
            order.insert(0, i);
        }
        // (message, picture in it, address, optional mail contentId)
        let mut found: Vec<(usize, usize, String, Option<String>)> = Vec::new();
        for i in order {
            if found.len() >= MAX_REPLY_PICTURES {
                break;
            }
            if let Some(home) = PictureHome::of(&window[i]) {
                let urls = window[i].data["pictures"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter_map(|src| hosted_picture_url(src, &home));
                for (k, url) in urls.enumerate() {
                    if found.len() < MAX_REPLY_PICTURES {
                        found.push((i, k, url, None));
                    }
                }
            } else if window[i].data["channel"] == "mail" && !cancel.is_cancelled() {
                let Some(provider_id) = window[i].data["providerId"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                else {
                    continue;
                };
                let current_text = texts
                    .get(&window[i].id)
                    .map(String::as_str)
                    .unwrap_or_else(|| window[i].data["text"].as_str().unwrap_or(""));
                let should_inspect = window[i].id == answered
                    || contains_cid_mark(current_text)
                    || current_text.trim().is_empty()
                    || window[i].data["hasAttachments"] == true;
                if !should_inspect {
                    continue;
                }
                let Some(list_url) = mail_inline_attachments_url(provider_id) else {
                    continue;
                };
                let listed = tokio::select! {
                    _ = cancel.cancelled() => continue,
                    res = self.graph_reads.get(self, c, &list_url) => res,
                };
                if let Ok(page) = listed {
                    for (k, (url, cid)) in mail_inline_candidates(&page, provider_id, current_text)
                        .into_iter()
                        .enumerate()
                    {
                        if found.len() < MAX_REPLY_PICTURES {
                            found.push((i, k, url, cid));
                        }
                    }
                }
            }
        }

        found.sort_by_key(|a| (a.0, a.1));
        let mut images = Vec::new();
        let mut placements: BTreeMap<usize, Vec<(Option<String>, String)>> = BTreeMap::new();
        if !found.is_empty() {
            let urls: Vec<String> = found.iter().map(|f| f.2.clone()).collect();
            let read = self.read_pictures(c, &urls, cancel).await;
            let base = start_index.max(1);
            for (f, picture) in found.iter().zip(read) {
                let Some(picture) = picture else { continue };
                let image = run_image(base + images.len(), picture);
                placements
                    .entry(f.0)
                    .or_default()
                    .push((f.3.clone(), image.label.clone()));
                images.push(image);
            }
        }

        for (i, m) in window.iter().enumerate() {
            let assigned = placements.remove(&i).unwrap_or_default();
            let existing = texts
                .get(&m.id)
                .cloned()
                .unwrap_or_else(|| m.data["text"].as_str().unwrap_or("").to_string());
            let has_leftover_cid = m.data["channel"] == "mail" && contains_cid_mark(&existing);
            if assigned.is_empty() && !has_leftover_cid {
                continue;
            }
            let mut text = existing;
            let mut prepended = Vec::new();
            for (cid_opt, label) in assigned {
                let replaced = cid_opt
                    .as_deref()
                    .is_some_and(|cid| replace_first_cid(&mut text, cid, &label));
                if !replaced {
                    prepended.push(label);
                }
            }
            if m.data["channel"] == "mail" {
                text = replace_remaining_cids_with_image(&text);
            }
            let final_text = if prepended.is_empty() {
                text
            } else if text.trim().is_empty() {
                prepended.join(" ")
            } else {
                format!("{}\n{}", prepended.join(" "), text.trim())
            };
            texts.insert(m.id.clone(), final_text);
        }
        images
    }
}

/// The pictures whose label the run's `input` shows: the oldest messages of a long
/// conversation or chat can be left out of it, and their pictures with them.
pub fn shown_in(images: Vec<RunImage>, input: &Value) -> Vec<RunImage> {
    let text = input.to_string();
    images
        .into_iter()
        .filter(|image| text.contains(&image.label))
        .collect()
}

/// A read picture as a run's image, labelled "[picture N]".
pub fn run_image(n: usize, (media_type, data): (&'static str, Vec<u8>)) -> RunImage {
    RunImage {
        label: format!("[picture {n}]"),
        media_type: media_type.into(),
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) const PNG: &[u8] = b"\x89PNG\r\n\x1a\n0000";

    #[test]
    fn only_pictures_teams_hosts_are_kept_and_only_known_kinds_are_read() {
        let home = PictureHome::chat("19:a", "1");
        let url = "https://graph.microsoft.com/v1.0/chats/19:a/messages/1/hostedContents/aa/$value";
        assert_eq!(hosted_picture_url(url, &home).as_deref(), Some(url));
        assert_eq!(
            hosted_picture_url("https://evil.example/hostedContents/x", &home),
            None
        );
        assert_eq!(
            hosted_picture_url("https://graph.microsoft.com/v1.0/me/photo/$value", &home),
            None
        );
        let m = json!({"body": {"contentType": "html", "content": format!(
            r#"<p>see <img src="{url}" alt="image"> and <img itemtype="http://schema.skype.com/Emoji" alt="😂" src="x"> <img src="https://example.com/a.png"></p>"#
        )}});
        assert_eq!(stored_pictures(&m, &home), vec![url.to_string()]);
        // Another message's picture is not this one's.
        assert!(stored_pictures(&m, &PictureHome::chat("19:a", "2")).is_empty());
        let plain = json!({"body": {"contentType": "text", "content": url}});
        assert!(stored_pictures(&plain, &home).is_empty());

        assert_eq!(media_type(PNG), Some("image/png"));
        assert_eq!(media_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(media_type(b"GIF89a.."), Some("image/gif"));
        assert_eq!(media_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(media_type(b"<svg></svg>"), None);
        assert_eq!(media_type(b"%PDF-1.7"), None);
    }

    #[test]
    fn a_picture_address_must_be_its_own_messages_hosted_content() {
        const G: &str = "https://graph.microsoft.com/v1.0";
        let chat = PictureHome::chat("19:abc@thread.v2", "1700");
        let ok = |src: &str, home: &PictureHome| hosted_picture_url(src, home).is_some();
        // A chat message's, raw or escaped.
        assert!(ok(
            &format!("{G}/chats/19:abc@thread.v2/messages/1700/hostedContents/aWQ=/$value"),
            &chat
        ));
        assert!(ok(
            &format!("{G}/chats/19%3Aabc%40thread.v2/messages/1700/hostedContents/x/$value"),
            &chat
        ));
        // A channel thread's root and a reply in it.
        let root = PictureHome::channel("team-1", "19:ops@thread.tacv2", "", "100");
        assert_eq!(
            root,
            PictureHome::channel("team-1", "19:ops@thread.tacv2", "100", "100")
        );
        let reply = PictureHome::channel("team-1", "19:ops@thread.tacv2", "100", "105");
        let channel = format!("{G}/teams/team-1/channels/19:ops@thread.tacv2/messages");
        assert!(ok(
            &format!("{channel}/100/hostedContents/h1/$value"),
            &root
        ));
        assert!(ok(
            &format!("{channel}/100/replies/105/hostedContents/h1/$value"),
            &reply
        ));
        assert!(!ok(
            &format!("{channel}/100/hostedContents/h1/$value"),
            &reply
        ));
        assert!(!ok(
            &format!("{channel}/105/hostedContents/h1/$value"),
            &reply
        ));

        for refused in [
            // Another resource, with the words in its query.
            format!("{G}/me/photo/$value?x=/hostedContents/"),
            // Another chat's picture, or another message's.
            format!("{G}/chats/19:other@thread.v2/messages/1700/hostedContents/x/$value"),
            format!("{G}/chats/19:abc@thread.v2/messages/1699/hostedContents/x/$value"),
            // A query, a fragment, or an empty query.
            format!("{G}/chats/19:abc@thread.v2/messages/1700/hostedContents/x/$value?a=1"),
            format!("{G}/chats/19:abc@thread.v2/messages/1700/hostedContents/x/$value#top"),
            format!("{G}/chats/19:abc@thread.v2/messages/1700/hostedContents/x/$value?"),
            // A way out of the message.
            format!("{G}/chats/19:abc@thread.v2/messages/1700/hostedContents/../../1699/hostedContents/x/$value"),
            format!("{G}/chats/19:abc@thread.v2/messages/1700/hostedContents/%2e%2e/x/$value"),
            // Not the picture's bytes, or no picture named.
            format!("{G}/chats/19:abc@thread.v2/messages/1700/hostedContents/x"),
            format!("{G}/chats/19:abc@thread.v2/messages/1700/hostedContents//$value"),
            format!("{G}/chats/19:abc@thread.v2/messages/1700/hostedContents/x/$value/more"),
            // Another host, or a broken escape.
            "https://graph.microsoft.com.evil.example/v1.0/chats/19:abc@thread.v2/messages/1700/hostedContents/x/$value".into(),
            format!("{G}/chats/19%3abc%4/messages/1700/hostedContents/x/$value"),
        ] {
            assert!(!ok(&refused, &chat), "{refused}");
        }

        // A stored message knows where it lives.
        let stored = |source: &str, data: Value| Record {
            id: "m".into(),
            kind: "message".into(),
            connection_id: Some("c".into()),
            workspace_id: None,
            source: source.into(),
            revision: "1".into(),
            updated_at: 1,
            data,
        };
        assert_eq!(
            PictureHome::of(&stored(
                "chat:19:abc@thread.v2",
                json!({"providerId": "1700", "chatId": "19:abc@thread.v2"})
            )),
            Some(chat)
        );
        assert_eq!(
            PictureHome::of(&stored(
                "channel:team-1:19:ops@thread.tacv2",
                json!({"providerId": "105", "teamId": "team-1", "channelId": "19:ops@thread.tacv2", "replyToId": "100"})
            )),
            Some(reply)
        );
        assert_eq!(
            PictureHome::of(&stored("mail:inbox", json!({"providerId": "msg-1"}))),
            None
        );
    }

    #[test]
    fn mail_inline_picture_urls_and_cid_markers_are_strictly_scoped_to_their_message() {
        const G: &str = "https://graph.microsoft.com/v1.0";
        let ok = |src: &str, msg: &str| mail_picture_url(src, msg).is_some();
        assert_eq!(
            mail_inline_attachments_url("AAMk=1/2").as_deref(),
            Some("https://graph.microsoft.com/v1.0/me/messages/AAMk%3D1%2F2/attachments?$select=id,name,contentType,size,isInline,contentId")
        );
        let built = mail_attachment_value_url("AAMk=1/2", "att=9").unwrap();
        assert!(ok(&built, "AAMk=1/2"));
        assert!(!ok(&built, "AAMk=other"));

        for refused in [
            format!("{G}/me/messages/m1/attachments/a1/$value?x=1"),
            format!("{G}/me/messages/m1/attachments/a1/$value#frag"),
            format!("{G}/me/messages/m2/attachments/a1/$value"),
            format!("{G}/me/messages/m1/attachments/../../m2/attachments/a1/$value"),
            format!("{G}/me/messages/m1/attachments/%2e%2e/a1/$value"),
            format!("{G}/me/messages/m1/attachments/a1"),
            format!("{G}/me/photo/$value"),
            "https://evil.example/v1.0/me/messages/m1/attachments/a1/$value".into(),
        ] {
            assert!(!ok(&refused, "m1"), "{refused}");
        }

        let html = r#"<p>Before <img alt="shot" src="cid:image001.png@01DB3C9A.111"> and <img src='CID:<chart@ex>'/> and <img src="https://evil.example/p.png"> after</p>"#;
        let marked = graph::plain_html(&mark_cid_html(html));
        assert!(
            marked.contains("[cid:image001.png@01DB3C9A.111]"),
            "{marked}"
        );
        assert!(marked.contains("[cid:chart@ex]"), "{marked}");
        assert!(!marked.contains("evil.example"), "{marked}");

        let page = json!({
            "value": [
                {
                    "@odata.type": "#microsoft.graph.fileAttachment",
                    "id": "second-in-text",
                    "contentType": "image/png",
                    "size": 1024,
                    "isInline": true,
                    "contentId": "<chart@ex>"
                },
                {
                    "@odata.type": "#microsoft.graph.fileAttachment",
                    "id": "first-in-text",
                    "contentType": "image/jpeg",
                    "size": 2048,
                    "isInline": true,
                    "contentId": "image001.png@01DB3C9A.111"
                },
                {
                    "@odata.type": "#microsoft.graph.fileAttachment",
                    "id": "regular-pdf",
                    "contentType": "application/pdf",
                    "size": 500,
                    "isInline": false
                },
                {
                    "@odata.type": "#microsoft.graph.fileAttachment",
                    "id": "too-large",
                    "contentType": "image/png",
                    "size": MAX_PICTURE_BYTES + 1,
                    "isInline": true,
                    "contentId": "huge@ex"
                }
            ]
        });
        let candidates = mail_inline_candidates(&page, "m1", &marked);
        assert_eq!(candidates.len(), 2);
        assert_eq!(
            candidates[0].1.as_deref(),
            Some("image001.png@01DB3C9A.111")
        );
        assert_eq!(candidates[1].1.as_deref(), Some("chart@ex"));
    }

    /// Release builds abort on a panic, so slicing mail text inside a letter would quit Connect
    /// whenever a draft, Reply Twin or an automation read such a thread.
    #[test]
    fn letters_beyond_ascii_next_to_brackets_and_tags_are_read_without_a_panic() {
        for text in [
            "Notes [café] here",
            "See [PR Огляд] for details",
            "[日本語] text",
            "[x👍",
        ] {
            assert!(!contains_cid_mark(text), "{text}");
            assert_eq!(replace_remaining_cids_with_image(text), text);
        }
        let text = "Привіт [cid:image001.png@01] café [cid:日本@ex]";
        assert_eq!(
            replace_remaining_cids_with_image(text),
            "Привіт [image] café [image]"
        );

        assert_eq!(
            mark_cid_html(r#"<p>Привіт <img src="日本.png"> café</p>"#),
            r#"<p>Привіт <img src="日本.png"> café</p>"#
        );
        assert_eq!(mark_cid_html("<p é>x"), "<p é>x");
        assert_eq!(
            mark_cid_html(r#"<p>a<img src="cid:日本@ex">b</p>"#),
            "<p>a [cid:日本@ex] b</p>"
        );

        assert_eq!(normalize_cid("日本").as_deref(), Some("日本"));
        assert_eq!(normalize_cid("cid:<日本@ex>").as_deref(), Some("日本@ex"));
    }
}
