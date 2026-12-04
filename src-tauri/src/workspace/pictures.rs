//! Pictures in Teams messages, for Claude to look at. Connect downloads each one from Microsoft
//! with its own sign-in (Claude never gets the token), keeps PNG, JPEG, GIF and WebP pictures up
//! to [`MAX_PICTURE_BYTES`], and gives them to the run as images, each labelled "[picture N]"
//! where its message shows it. Nothing downloaded is stored.
use super::{automations::chats, graph, models::*, prompts::FullTexts, Core};
use crate::ai::command::RunImage;
use serde_json::Value;
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

/// The largest picture given to Claude (Claude takes up to 5 MB once encoded).
pub const MAX_PICTURE_BYTES: usize = 3_500_000;
/// Pictures of one message whose addresses the Inbox keeps.
const MAX_STORED: usize = 4;
/// Pictures a reply in a Teams conversation (a draft, the Twin) reads with it.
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
    /// most [`MAX_REPLY_PICTURES`], numbered in reading order. Each message's labels go before
    /// its text in `texts` ("[picture 1] [picture 2]" and a new line), so its <message> block
    /// names them.
    pub(in crate::workspace) async fn conversation_pictures(
        &self,
        c: &Connection,
        window: &[Record],
        answered: &str,
        texts: &mut FullTexts,
        cancel: &CancellationToken,
    ) -> Vec<RunImage> {
        let mut order: Vec<usize> = (0..window.len()).rev().collect();
        if let Some(i) = window.iter().position(|m| m.id == answered) {
            order.retain(|&j| j != i);
            order.insert(0, i);
        }
        // (message, picture in it, address)
        let mut found: Vec<(usize, usize, String)> = Vec::new();
        for i in order {
            let Some(home) = PictureHome::of(&window[i]) else {
                continue;
            };
            let urls = window[i].data["pictures"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|src| hosted_picture_url(src, &home));
            for (k, url) in urls.enumerate() {
                if found.len() < MAX_REPLY_PICTURES {
                    found.push((i, k, url));
                }
            }
        }
        if found.is_empty() {
            return Vec::new();
        }
        found.sort();
        let urls: Vec<String> = found.iter().map(|f| f.2.clone()).collect();
        let read = self.read_pictures(c, &urls, cancel).await;
        let mut images = Vec::new();
        let mut labels: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for (f, picture) in found.iter().zip(read) {
            let Some(picture) = picture else { continue };
            let image = run_image(images.len() + 1, picture);
            labels.entry(f.0).or_default().push(image.label.clone());
            images.push(image);
        }
        for (i, names) in labels {
            let m = &window[i];
            let text = texts
                .get(&m.id)
                .cloned()
                .unwrap_or_else(|| m.data["text"].as_str().unwrap_or("").to_string());
            texts.insert(
                m.id.clone(),
                format!("{}\n{}", names.join(" "), text.trim()),
            );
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
        assert_eq!(PictureHome::of(&stored("mail:inbox", json!({}))), None);
    }
}
