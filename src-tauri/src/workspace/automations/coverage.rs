//! What an automation's last run already covered, so its next run reads only what is new: the
//! chosen chats since that run read them, and the messages, replies owed, Twin activity and done
//! tasks it and the runs just before it did not give Claude. A run that reads only such things
//! and finds nothing new says so without asking Claude. Runs started by a message, meeting or
//! task are about that source and read it in full.
use crate::workspace::{models::*, repository::Repository};

const PERSONAL: &str = "personal";
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// The sections that hold things that happen (as opposed to state, such as the calendar).
pub const STREAM_SECTIONS: [&str; 6] = [
    "chosenChats",
    "needsReply",
    "fyi",
    "overnightMessages",
    "twinActivity",
    "completedTasks",
];

/// The sections read from the Inbox cache, which holds what the account's syncs stored.
const CACHE_SECTIONS: [&str; 3] = ["needsReply", "fyi", "overnightMessages"];

/// The Inbox stores a message some minutes after it was written: a message written this long
/// before the last run's `to` and not given to it is still new.
pub const SYNC_LAG_SECS: i64 = 30 * 60;

/// Microsoft lists a chat message a moment after it was written: a chosen chat the last run read
/// is read again from this long before that run's `to`, and the messages it gave are dropped.
pub const CHAT_OVERLAP_SECS: i64 = 5 * 60;

/// What the automation's last `ok` run read.
#[derive(Debug, Clone, Default)]
pub struct Covered {
    /// Up to when it read (its `coverage.to`; for a run from before coverage, when it started).
    pub to: i64,
    /// When it started: an automation saved after that is new to Claude whatever else is.
    pub started: i64,
    /// The sections it read; `None` for a run from before coverage (taken as all).
    sections: Option<HashSet<String>>,
    /// The chosen conversations it read: chat ids and `channel:<team>:<channel>`.
    chats: HashSet<String>,
    /// What it and the runs before it gave Claude that may still look new, with when each was
    /// written: record ids, and [`chat_message_key`]s of chosen chats' messages.
    given: HashMap<String, i64>,
}

impl Covered {
    /// The newest `ok` run of `automation_id` other than `run_id`, if any.
    pub fn of_last_run(
        repo: &Repository,
        automation_id: &str,
        run_id: &str,
    ) -> Result<Option<Self>> {
        let last = repo
            .local_records(PERSONAL, "automation_run")?
            .into_iter()
            .filter(|r| {
                r.id != run_id
                    && r.data["automationId"].as_str() == Some(automation_id)
                    && r.data["status"] == "ok"
            })
            .max_by_key(|r| (r.data["startedAt"].as_i64().unwrap_or(0), r.id.clone()));
        Ok(last.map(|r| Self::of(&r.data)))
    }

    pub(super) fn of(run: &Value) -> Self {
        let started = run["startedAt"].as_i64().unwrap_or(0);
        let coverage = &run["coverage"];
        let given: HashMap<String, i64> = match coverage["given"].as_object() {
            Some(given) => given
                .iter()
                .filter_map(|(id, at)| Some((id.clone(), at.as_i64()?)))
                .collect(),
            // A run from before `given`: what it gave Claude.
            None => run["sources"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| {
                    Some((s["id"].as_str()?.to_string(), s["at"].as_i64().unwrap_or(0)))
                })
                .collect(),
        };
        if coverage["to"].is_i64() {
            let list = |key: &str| -> HashSet<String> {
                coverage[key]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            };
            return Self {
                to: coverage["to"].as_i64().unwrap_or(0),
                started,
                sections: Some(list("sections")),
                chats: list("chats"),
                given,
            };
        }
        // A run from before coverage: it read everything it reads now, as it started.
        let chats = given
            .keys()
            .filter_map(|id| id.strip_prefix("chat:").map(String::from))
            .collect();
        Self {
            to: started,
            started,
            sections: None,
            chats,
            given,
        }
    }

    /// From when `section` reads only what is new, when the last run read it too.
    pub fn fresh(&self, section: &str) -> Option<Fresh<'_>> {
        self.sections
            .as_ref()
            .is_none_or(|s| s.contains(section))
            .then_some(Fresh {
                since: self.to - SYNC_LAG_SECS,
                covered: self,
            })
    }

    /// From when chosen conversation `chat_id` (a chat id or `channel:<team>:<channel>`) is
    /// read, when the last run read it.
    pub fn chat_since(&self, chat_id: &str) -> Option<i64> {
        self.chats
            .contains(chat_id)
            .then_some(self.to - CHAT_OVERLAP_SECS)
    }

    /// Whether `key` (a record id or a [`chat_message_key`]) was given to Claude.
    pub fn gave(&self, key: &str) -> bool {
        self.given.contains_key(key)
    }
}

/// What is new in one section: written after `since` and not given to the last runs.
#[derive(Debug, Clone, Copy)]
pub struct Fresh<'a> {
    since: i64,
    covered: &'a Covered,
}

impl Fresh<'_> {
    pub fn keeps(&self, record_id: &str, at: i64) -> bool {
        at > self.since && !self.covered.gave(record_id)
    }
}

/// How a chosen conversation's message is named in `coverage.given` (`chat_id` is a chat id or
/// `channel:<team>:<channel>`).
pub fn chat_message_key(chat_id: &str, message_id: &str) -> String {
    format!("chat-message:{chat_id}:{message_id}")
}

/// Up to when a run covers what it read: when it read, except that a run that read the Inbox
/// cache (replies owed, messages) covers no later than the account's last complete sync
/// (`Connection::last_sync`). The cache holds nothing newer, so a message it stores later but
/// that was written earlier (the first round after launch or wake runs before the first sync)
/// is still new to the next run, which reads again from there; the ids already given keep that
/// overlap from repeating. Capping, rather than holding the run until a sync, keeps a run's
/// timing as it is. A partial sync does not move `last_sync`, so runs then read again from the
/// last complete one. An account that never completed a sync is not capped: there is no time
/// to cap by, and its first sync runs as it signs in.
pub fn covered_to(read_at: i64, last_sync: Option<i64>, sections: &[&str]) -> i64 {
    match last_sync {
        Some(synced) if sections.iter().any(|s| CACHE_SECTIONS.contains(s)) => read_at.min(synced),
        _ => read_at,
    }
}

/// The run record's `coverage`: from the last run's `to` (`null` for a first run) to `to`, with
/// the sections and the chats it read, and `given`: what this run gave Claude with what the
/// last run's `given` holds, as long as either could still look new to the next run (written
/// after `to` less [`SYNC_LAG_SECS`]). Every run records it, "Nothing new" ones included, so a
/// run soon after one that gave an item does not give it again.
pub fn record(
    last: Option<&Covered>,
    to: i64,
    sections: &[&str],
    chats: &[String],
    given: impl IntoIterator<Item = (String, i64)>,
) -> Value {
    let floor = to - SYNC_LAG_SECS;
    let mut kept: BTreeMap<String, i64> = BTreeMap::new();
    let carried = last
        .into_iter()
        .flat_map(|l| l.given.iter().map(|(id, at)| (id.clone(), *at)));
    for (id, at) in carried.chain(given) {
        if at > floor {
            kept.insert(id, at);
        }
    }
    json!({"from": last.map(|l| l.to), "to": to, "sections": sections, "chats": chats,
        "given": kept})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_covers_what_it_read_and_an_older_run_covers_everything_it_gave() {
        let run = json!({
            "startedAt": 900,
            "coverage": record(
                None,
                1_000,
                &["overnightMessages"],
                &["19:a".into()],
                [("m1".to_string(), 990), ("chat:19:a".to_string(), 980)],
            ),
        });
        let covered = Covered::of(&run);
        assert_eq!(covered.to, 1_000);
        assert_eq!(covered.started, 900);
        assert_eq!(
            covered.chat_since("19:a"),
            Some(1_000 - CHAT_OVERLAP_SECS),
            "a chat is read again from a few minutes before"
        );
        assert_eq!(
            covered.chat_since("19:b"),
            None,
            "a chat added since is read in full"
        );
        let fresh = covered.fresh("overnightMessages").unwrap();
        assert!(fresh.keeps("m2", 1_000));
        assert!(fresh.keeps("m3", 1_000 - SYNC_LAG_SECS + 1), "stored late");
        assert!(!fresh.keeps("m1", 1_000), "given before");
        assert!(!fresh.keeps("m4", 1_000 - SYNC_LAG_SECS));
        assert!(
            covered.fresh("twinActivity").is_none(),
            "not read last time"
        );

        let legacy = Covered::of(&json!({"startedAt": 900,
            "sources": [{"id": "chat:19:a", "at": 800}, {"id": "m1", "at": 850}]}));
        assert_eq!(legacy.to, 900);
        assert_eq!(legacy.chat_since("19:a"), Some(900 - CHAT_OVERLAP_SECS));
        assert!(legacy.fresh("twinActivity").is_some());
        assert!(legacy.gave("m1"));
    }

    #[test]
    fn fyi_is_a_cached_stream_section() {
        assert!(STREAM_SECTIONS.contains(&"fyi"));
        assert_eq!(covered_to(1_000, Some(400), &["fyi"]), 400);
    }

    #[test]
    fn given_carries_what_can_still_look_new_and_drops_what_cannot() {
        let last = Covered::of(&json!({"startedAt": 0, "coverage": record(
            None,
            10_000,
            &["overnightMessages"],
            &[],
            [("old".to_string(), 10_000 - 500), ("older".to_string(), 1_000)],
        )}));
        assert!(last.gave("old"));
        assert!(
            !last.gave("older"),
            "written before the next run reads from"
        );
        // A "Nothing new" run 15 minutes later still holds what the last run gave.
        let next = record(Some(&last), 10_900, &["overnightMessages"], &[], []);
        assert_eq!(next["from"], 10_000);
        assert_eq!(next["given"], json!({"old": 9_500}));
        // Past the lag it is no longer new anyway, and is dropped.
        let later = Covered::of(&json!({"coverage": next}));
        let much_later = record(Some(&later), 9_500 + SYNC_LAG_SECS, &[], &[], []);
        assert_eq!(much_later["given"], json!({}));
    }

    #[test]
    fn a_run_that_read_the_cache_covers_up_to_its_last_complete_sync() {
        let messages = ["overnightMessages", "twinActivity"];
        assert_eq!(covered_to(5_000, Some(4_000), &messages), 4_000);
        assert_eq!(covered_to(5_000, Some(6_000), &messages), 5_000);
        assert_eq!(covered_to(5_000, None, &messages), 5_000, "never synced");
        assert_eq!(
            covered_to(5_000, Some(4_000), &["chosenChats", "twinActivity"]),
            5_000,
            "read nothing from the cache"
        );
    }
}
