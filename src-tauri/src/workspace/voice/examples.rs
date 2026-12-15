//! Examples of how the user wrote to the person a draft is for: a few of their own sent
//! messages to that person, never the ones already in the thread window.
use super::super::models::Record;
use super::super::plugin_m365::{own_sent, SentChannel, SentFilter};
use super::super::prompts::sanitize_text;
use super::super::repository::Repository;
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

/// Up to four of the user's own messages to `person` from the last 180 days, newest first,
/// each cut to 400 characters, none of them in `window_ids` (record ids). Empty without a
/// person to match.
pub fn examples_for(
    repo: &Repository,
    person: Option<&Person>,
    window_ids: &HashSet<String>,
) -> Vec<Example> {
    let Some(p) = person else {
        return Vec::new();
    };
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
    if address.is_none() && teams_id.is_none() {
        return Vec::new();
    }
    let filter = SentFilter {
        channel: SentChannel::All,
        address,
        teams_id,
        chat_id: None,
    };
    let since = chrono::Utc::now().timestamp() - EXAMPLE_DAYS * 86_400;
    // Enough to still have four once the window's messages are skipped.
    let Ok(found) = own_sent(repo, &filter, since, EXAMPLES_MAX + window_ids.len()) else {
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
    use crate::workspace::plugin_data::tests::{seed, source};
    use crate::workspace::test_core;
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

    fn ann() -> Person {
        Person {
            name: Some("Ann".into()),
            address: Some("ann@example.test".into()),
            teams_id: None,
        }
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
        let got = examples_for(&r, Some(&ann()), &window);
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
        assert!(examples_for(&r, None, &HashSet::new()).is_empty());
        assert!(examples_for(&r, Some(&Person::default()), &HashSet::new()).is_empty());
    }
}
