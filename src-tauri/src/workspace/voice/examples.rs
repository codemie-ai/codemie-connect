//! Examples of how the user wrote to the person a draft is for: a few of their own sent
//! messages to that person, never the ones already in the thread window.
use super::super::actions::unique_mail_recipients;
use super::super::models::Record;
use super::super::plugin_m365::{own_sent, SentChannel, SentFilter};
use super::super::prompts::sanitize_text;
use super::super::repository::{Repository, SnapshotScope};
use super::super::twin::engine::DispatchSurface;
use serde_json::Value;
use std::collections::HashSet;

pub const EXAMPLES_MAX: usize = 4;
pub const EXAMPLE_CHARS: usize = 400;
const EXAMPLE_DAYS: i64 = 180;

/// Who a draft is for, as the ask names them: a mail address and/or a Teams user id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    pub name: Option<String>,
    pub address: Option<String>,
    pub teams_id: Option<String>,
}

/// A person as examples match them: a lowercase mail address and/or a Teams user id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonKey {
    pub address: Option<String>,
    pub teams_id: Option<String>,
}

/// Who a reply reaches, fixed before the run. Only `OnlyPerson` lets examples in.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Audience {
    /// That one person alone.
    OnlyPerson(PersonKey),
    /// More people than the person: reply-all, a group chat, a channel, a large mail.
    Wider,
    /// Not known (an unknown chat type, a chat missing from the catalog): no examples.
    #[default]
    Unknown,
}

impl PersonKey {
    /// `p` as examples match it; `None` without an address or a Teams id.
    pub fn of(p: &Person) -> Option<Self> {
        let address = p
            .address
            .as_ref()
            .map(|a| a.trim().to_lowercase())
            .filter(|a| !a.is_empty());
        let teams_id = p
            .teams_id
            .as_ref()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty());
        (address.is_some() || teams_id.is_some()).then_some(Self { address, teams_id })
    }

    /// The same person: the same address or the same Teams id.
    fn same(&self, other: &Self) -> bool {
        let eq = |a: &Option<String>, b: &Option<String>| a.is_some() && a == b;
        eq(&self.address, &other.address) || eq(&self.teams_id, &other.teams_id)
    }
}

/// The audience of a reply to `source` on `surface`, written for `sender` (the person the ask
/// names). `chat` is the chats catalog entry of a Teams chat. Mail is that person alone unless
/// it goes reply-all or reached more than 8 addresses (dispatch then answers the sender alone,
/// but the thread is not one person's); a chat only when the catalog says one-to-one; a
/// channel never.
pub(in crate::workspace) fn audience_for_reply(
    surface: &DispatchSurface,
    source: &Record,
    sender: Option<&Person>,
    chat: Option<&Value>,
) -> Audience {
    let one = || {
        sender
            .and_then(PersonKey::of)
            .map_or(Audience::Unknown, Audience::OnlyPerson)
    };
    match surface {
        // A workflow outcome's reply always goes reply-all to the thread.
        DispatchSurface::Channel { .. } | DispatchSurface::MailOutcome { .. } => Audience::Wider,
        DispatchSurface::Mail { reply_all, .. } => {
            if *reply_all || unique_mail_recipients(&source.data) > 8 {
                Audience::Wider
            } else {
                one()
            }
        }
        DispatchSurface::Chat { .. } => match chat.and_then(|c| c["chatType"].as_str()) {
            Some("oneOnOne") => one(),
            Some("group" | "meeting") => Audience::Wider,
            _ => Audience::Unknown,
        },
    }
}

/// The audience of a post to `post_target` (`channel:...` or `chat:...`): a channel is wider;
/// a chat's type is not known from the target, so it is unknown. Neither gets examples.
pub fn audience_for_post(post_target: &str) -> Audience {
    if post_target.starts_with("channel:") {
        Audience::Wider
    } else {
        Audience::Unknown
    }
}

/// One of the user's own messages to the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    pub id: String,
    /// Seconds since the epoch.
    pub at: i64,
    pub text: String,
}

/// Cuts `text` to `limit` characters, back to the last line end when it is cut, with "…".
fn cut(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let head: String = text.chars().take(limit - 1).collect();
    let kept = match head.rfind('\n') {
        Some(i) if i > 0 => &head[..i],
        _ => &head,
    };
    format!("{}…", kept.trim_end())
}

/// Up to four of the user's own messages to `person` from the last 180 days that a view of
/// `scope` (the draft's workspace and account) sees, newest first, each cut to 400
/// characters, none of them in `window_ids` (record ids). Empty without a person to match, and
/// unless `audience` is that same person alone.
pub fn examples_for(
    repo: &Repository,
    scope: &SnapshotScope,
    person: Option<&Person>,
    audience: &Audience,
    window_ids: &HashSet<String>,
) -> Vec<Example> {
    let Some(key) = person.and_then(PersonKey::of) else {
        return Vec::new();
    };
    if !matches!(audience, Audience::OnlyPerson(only) if only.same(&key)) {
        return Vec::new();
    }
    let filter = SentFilter {
        channel: SentChannel::All,
        address: key.address,
        teams_id: key.teams_id,
        chat_id: None,
    };
    let since = chrono::Utc::now().timestamp() - EXAMPLE_DAYS * 86_400;
    // Enough to still have four once the window's messages are skipped.
    let Ok(found) = own_sent(repo, scope, &filter, since, EXAMPLES_MAX + window_ids.len()) else {
        return Vec::new();
    };
    found
        .into_iter()
        .filter(|m| !window_ids.contains(&m.id))
        .filter_map(|m| example_of(&m))
        .take(EXAMPLES_MAX)
        .collect()
}

fn example_of(m: &Record) -> Option<Example> {
    let text = sanitize_text(m.data["text"].as_str().unwrap_or(""), 2000);
    let text = cut(text.trim(), EXAMPLE_CHARS);
    (!text.is_empty()).then(|| Example {
        id: m.id.clone(),
        at: m.data["at"].as_i64().unwrap_or(0),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::plugin_data::tests::{seed, source, ACCT};
    use crate::workspace::test_core;
    use crate::workspace::twin::engine::resolve_dispatch_surface;
    use serde_json::json;
    use std::sync::Arc;

    fn sent(id: &str, at: i64, text: &str, to: &str) -> Record {
        source(
            id,
            "message",
            "mail:inbox",
            at,
            json!({"channel": "mail", "text": text, "isMine": true, "at": at,
                "to": [{"emailAddress": {"name": "Ann", "address": to}}]}),
        )
    }

    fn world(records: Vec<Record>) -> (tempfile::TempDir, Arc<crate::workspace::Core>) {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
        seed(&core);
        {
            let mut r = core.repo().unwrap();
            for rec in records {
                r.put_record(&rec).unwrap();
            }
        }
        (dir, core)
    }

    /// The scope of the personal workspace through the seeded account.
    fn scope(r: &Repository) -> SnapshotScope {
        let w = r.workspace("personal").unwrap();
        let c = r.connection(ACCT).unwrap();
        r.scope_of(&w, &c).unwrap()
    }

    fn ann() -> Person {
        Person {
            name: Some("Ann".into()),
            address: Some("ann@example.test".into()),
            teams_id: None,
        }
    }

    fn only_ann() -> Audience {
        Audience::OnlyPerson(PersonKey {
            address: Some("ann@example.test".into()),
            teams_id: None,
        })
    }

    fn mail_from_ann(id: &str, at: i64, to: Vec<&str>, cc: Vec<&str>) -> Record {
        let list = |xs: Vec<&str>| -> Vec<Value> {
            xs.into_iter()
                .map(|a| json!({"emailAddress": {"address": a}}))
                .collect()
        };
        source(
            id,
            "message",
            "mail:inbox",
            at,
            json!({"channel": "mail", "text": "hi", "isMine": false, "at": at,
                "from": "Ann", "fromAddress": "ann@example.test",
                "to": list(to), "cc": list(cc), "providerId": id}),
        )
    }

    fn chat_from_ann(id: &str, chat: &str, at: i64) -> Record {
        source(
            id,
            "message",
            &format!("chat:{chat}"),
            at,
            json!({"channel": "chat", "chatId": chat, "text": "hi", "isMine": false,
                "at": at, "from": "Ann", "fromId": "ann-t", "providerId": id}),
        )
    }

    /// How many examples a reply to `msg` gets, the audience built as callers build it.
    fn examples_of(
        r: &Repository,
        msg: &Record,
        reply_all: Option<bool>,
        chat: Option<&Value>,
        person: &Person,
    ) -> usize {
        let surface = resolve_dispatch_surface(msg)
            .unwrap()
            .with_reply_all(reply_all);
        let audience = audience_for_reply(&surface, msg, Some(person), chat);
        examples_for(r, &scope(r), Some(person), &audience, &HashSet::new()).len()
    }

    #[test]
    fn examples_only_for_exact_one_person() {
        let now = chrono::Utc::now().timestamp();
        let mut mine_chat = sent("c-sent", now - 5, "chat note", "nobody@example.test");
        mine_chat.source = "chat:19:ann".into();
        mine_chat.data["channel"] = "chat".into();
        mine_chat.data["chatId"] = "19:ann".into();
        let catalog = Record {
            id: "chats".into(),
            kind: "catalog".into(),
            connection_id: Some(ACCT.into()),
            workspace_id: None,
            source: "catalog".into(),
            revision: "v1".into(),
            updated_at: now,
            data: json!({"values": [
                {"id": "19:ann", "chatType": "oneOnOne",
                    "members": [{"userId": "me-1"}, {"userId": "ann-t"}]},
                {"id": "19:team", "chatType": "group",
                    "members": [{"userId": "me-1"}, {"userId": "ann-t"}, {"userId": "bob-t"}]},
                {"id": "19:odd", "chatType": "somethingNew",
                    "members": [{"userId": "me-1"}, {"userId": "ann-t"}]}
            ]}),
        };
        let (_d, core) = world(vec![
            sent("m-sent", now - 10, "mail note", "ann@example.test"),
            mine_chat,
            catalog.clone(),
        ]);
        let r = core.repo().unwrap();
        let entry = |id: &str| {
            catalog.data["values"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == id)
                .cloned()
        };
        let ann_t = Person {
            name: Some("Ann".into()),
            address: None,
            teams_id: Some("ann-t".into()),
        };

        // 1:1 mail (to the user alone) and a 1:1 chat get examples.
        let one = mail_from_ann("in1", now, vec!["taylor@example.test"], vec![]);
        assert_eq!(examples_of(&r, &one, None, None, &ann()), 1, "1:1 mail");
        let dm = chat_from_ann("in2", "19:ann", now);
        let dm_entry = entry("19:ann");
        assert_eq!(
            examples_of(&r, &dm, None, dm_entry.as_ref(), &ann_t),
            1,
            "1:1 chat"
        );

        // Reply-all (chosen or by default) gets none.
        assert_eq!(
            examples_of(&r, &one, Some(true), None, &ann()),
            0,
            "reply-all"
        );
        let cc = mail_from_ann(
            "in3",
            now,
            vec!["taylor@example.test"],
            vec!["bob@example.test"],
        );
        assert_eq!(
            examples_of(&r, &cc, None, None, &ann()),
            0,
            "default reply-all"
        );
        // More than 8 recipients: dispatch answers the sender alone, examples still stay out.
        let many: Vec<String> = (0..9).map(|i| format!("p{i}@example.test")).collect();
        let big = mail_from_ann(
            "in4",
            now,
            many.iter().map(String::as_str).collect(),
            vec![],
        );
        assert!(!resolve_dispatch_surface(&big).unwrap().reply_all());
        assert_eq!(examples_of(&r, &big, None, None, &ann()), 0, "9 recipients");
        // A group chat, an unknown chat type and a chat missing from the catalog get none.
        let group = chat_from_ann("in5", "19:team", now);
        let group_entry = entry("19:team");
        assert_eq!(
            examples_of(&r, &group, None, group_entry.as_ref(), &ann_t),
            0,
            "group"
        );
        let odd = chat_from_ann("in6", "19:odd", now);
        let odd_entry = entry("19:odd");
        assert_eq!(
            examples_of(&r, &odd, None, odd_entry.as_ref(), &ann_t),
            0,
            "odd type"
        );
        assert_eq!(
            examples_of(&r, &dm, None, None, &ann_t),
            0,
            "not in catalog"
        );
        // A channel reply and a channel post get none.
        let mut chan = chat_from_ann("in7", "", now);
        chan.source = "channel:team-1:chan-1".into();
        chan.data = json!({"channel": "chat", "chatType": "channel", "teamId": "team-1",
            "channelId": "chan-1", "text": "hi", "from": "Ann", "fromId": "ann-t", "at": now});
        assert_eq!(
            examples_of(&r, &chan, None, None, &ann_t),
            0,
            "channel reply"
        );
        let post = audience_for_post("channel:team-1:chan-1:1700000000000");
        assert_eq!(post, Audience::Wider);
        assert!(examples_for(&r, &scope(&r), Some(&ann()), &post, &HashSet::new()).is_empty());
        // The audience must be that same person.
        let bob = Audience::OnlyPerson(PersonKey {
            address: Some("bob@example.test".into()),
            teams_id: None,
        });
        assert!(examples_for(&r, &scope(&r), Some(&ann()), &bob, &HashSet::new()).is_empty());
    }

    #[test]
    fn examples_skip_window_and_cap_at_four_of_400() {
        let now = chrono::Utc::now().timestamp();
        let mut recs: Vec<Record> = (0..8)
            .map(|i| {
                sent(
                    &format!("m{i}"),
                    now - 100 + i,
                    "short note",
                    "ann@example.test",
                )
            })
            .collect();
        let long = format!("{}\n{}", "a".repeat(300), "b".repeat(300));
        recs.push(sent("long", now, &long, "ann@example.test"));
        recs.push(sent("elsewhere", now, "to bob", "bob@example.test"));
        recs.push(sent(
            "stale",
            now - 200 * 86_400,
            "too old",
            "ann@example.test",
        ));
        let (_d, core) = world(recs);
        let r = core.repo().unwrap();
        let window: HashSet<String> = ["m7".to_string(), "m6".to_string()].into();
        let got = examples_for(&r, &scope(&r), Some(&ann()), &only_ann(), &window);
        let ids: Vec<&str> = got.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["long", "m5", "m4", "m3"]);
        assert!(got.iter().all(|e| e.text.chars().count() <= 400));
        assert_eq!(got[0].text, format!("{}…", "a".repeat(300)));
    }

    #[test]
    fn no_person_no_examples() {
        let now = chrono::Utc::now().timestamp();
        let (_d, core) = world(vec![sent("a", now, "hi", "ann@example.test")]);
        let r = core.repo().unwrap();
        let s = scope(&r);
        assert!(examples_for(&r, &s, None, &only_ann(), &HashSet::new()).is_empty());
        assert!(examples_for(
            &r,
            &s,
            Some(&Person::default()),
            &only_ann(),
            &HashSet::new()
        )
        .is_empty());
    }

    #[test]
    fn examples_read_the_drafts_workspace_not_the_active_one() {
        let now = chrono::Utc::now().timestamp();
        let (_d, core) = world(vec![sent("a", now, "hi", "ann@example.test")]);
        {
            // Another account is active now: the draft's own account still has its mail.
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = None;
            r.settings_update(&s).unwrap();
        }
        let r = core.repo().unwrap();
        let got = examples_for(&r, &scope(&r), Some(&ann()), &only_ann(), &HashSet::new());
        assert_eq!(got.len(), 1, "{got:?}");
    }
}
