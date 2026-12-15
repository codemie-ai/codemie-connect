//! The deterministic guard after the model (spec §9 "Tasks are never duplicated"): a task found
//! again, in other words or from the other source, is the task already on the board; a task
//! the person deleted is never brought back by the other source.
use super::model::MeetingRecord;
use serde_json::Value;
use std::collections::BTreeSet;

/// Titles at least this similar (shared words over all words) are the same task; so is one
/// whose words all appear in the other's.
pub const SIMILAR: f32 = 0.8;

/// Common words that say nothing about the task, in English, Ukrainian and Russian.
const STOP: &[&str] = &[
    "a", "an", "the", "to", "by", "for", "of", "on", "in", "at", "and", "or", "with", "from", "we",
    "i", "you", "will", "be", "is", "it", "this", "that", "our", "your", "і", "й", "та", "в", "у",
    "на", "до", "з", "із", "по", "за", "для", "що", "це", "я", "ми", "ти", "ви", "и", "во", "с",
    "со", "что", "это", "мы", "ты", "вы", "к", "о", "об",
];

/// A title's words: compatibility forms folded, lower case, no punctuation, without [`STOP`] words.
/// The fold is the part of NFKC task titles meet (full-width letters and digits as typed on CJK
/// keyboards); a crate for full NFKC would bring the Unicode data license with it.
pub fn normalize(title: &str) -> BTreeSet<String> {
    let folded: String = title
        .chars()
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            _ => c,
        })
        .collect::<String>()
        .to_lowercase();
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !STOP.contains(w))
        .map(String::from)
        .collect()
}

/// Whether two titles name the same task: one's words all appear in the other's, or they
/// share at least [`SIMILAR`] of all their words. One swapped word ("login" for "signup") is
/// another task.
pub fn similar(a: &str, b: &str) -> bool {
    let (a, b) = (normalize(a), normalize(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let all = a.union(&b).count();
    a.is_subset(&b) || b.is_subset(&a) || a.intersection(&b).count() as f32 / all as f32 >= SIMILAR
}

fn lower(v: &Value) -> Option<String> {
    v.as_str()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
}

/// Whether a new task is task `old` (a stored task body): similar titles, the same owner or one
/// missing, and the same due date or one missing. `owner` is the new task's owner as resolved
/// to an attendee's address (`None` when the model named nobody, or nobody it could resolve).
pub fn same(title: &str, owner: Option<&str>, due: Option<&str>, old: &Value) -> bool {
    if !similar(title, old["text"].as_str().unwrap_or("")) {
        return false;
    }
    let owner_ok = match (owner.map(|o| o.trim().to_lowercase()), lower(&old["owner"])) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    };
    let due_ok = match (due, old["due"].as_str()) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    };
    owner_ok && due_ok
}

/// Whether the person deleted a task like `title` from this meeting.
pub fn removed(title: &str, record: &MeetingRecord) -> bool {
    record.removed_titles.iter().any(|t| similar(title, t))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TAYLOR: Option<&str> = Some("taylor@example.test");

    #[test]
    fn same_task_across_wording() {
        let old = json!({"text": "Send the deck to Anna by Friday", "owner": "taylor@example.test",
            "ownerName": "Taylor Morgan", "due": null});
        assert!(same("send deck to Anna", TAYLOR, None, &old));
        assert!(same("Send the deck to Anna", None, None, &old));
        assert!(same("Send Anna the deck by Friday", TAYLOR, None, &old));
        assert!(!same("Book the venue", TAYLOR, None, &old));
    }

    #[test]
    fn one_word_swapped_is_a_different_task() {
        let old = json!({"text": "Write tests for the login API"});
        assert!(!same("Write tests for the signup API", None, None, &old));
        assert!(same("Write tests for the login API", None, None, &old));
        let m = MeetingRecord {
            removed_titles: vec!["Write tests for the login API".into()],
            ..Default::default()
        };
        assert!(!removed("Write tests for the signup API", &m));
    }

    #[test]
    fn different_owner_is_a_different_task() {
        let old = json!({"text": "Send the deck to Anna", "owner": "taylor@example.test",
            "ownerName": "Taylor Morgan"});
        assert!(!same(
            "Send the deck to Anna",
            Some("marek.novak@example.test"),
            None,
            &old
        ));
        assert!(same(
            "Send the deck to Anna",
            Some("Taylor@Example.test"),
            None,
            &old
        ));
        let dated = json!({"text": "Send the deck to Anna", "due": "2026-12-12"});
        assert!(!same(
            "Send the deck to Anna",
            None,
            Some("2026-12-19"),
            &dated
        ));
    }

    #[test]
    fn deleted_title_is_not_added_from_the_other_source() {
        let m = MeetingRecord {
            removed_titles: vec!["Send the deck to Anna by Friday".into()],
            ..Default::default()
        };
        assert!(removed("send deck to Anna", &m));
        assert!(removed("ＳＥＮＤ the deck to Anna!", &m));
        assert!(!removed("Prepare the demo", &m));
    }
}
