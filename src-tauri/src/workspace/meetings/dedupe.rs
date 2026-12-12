//! The deterministic guard after the model (spec §9 "Tasks are never duplicated"): a task found
//! again, in other words or from the other source, is the task already on the board; a task
//! the person deleted is never brought back by the other source.
use super::model::MeetingRecord;
use super::notes::NoteTask;
use serde_json::Value;
use std::collections::BTreeSet;

/// Titles at least this similar (shared words over all words) are the same task.
pub const SIMILAR: f32 = 0.6;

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

/// Shared words over all words of the two titles.
fn similarity(a: &str, b: &str) -> f32 {
    let (a, b) = (normalize(a), normalize(b));
    let all = a.union(&b).count();
    if all == 0 {
        return 0.0;
    }
    a.intersection(&b).count() as f32 / all as f32
}

fn lower(v: &Value) -> Option<String> {
    v.as_str()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
}

/// Whether task `new` (from the model) is task `old` (a stored task body): similar titles, the
/// same owner or one missing, and the same due date or one missing.
pub fn same(new: &NoteTask, old: &Value) -> bool {
    let title = old["text"].as_str().unwrap_or("");
    if similarity(&new.title, title) < SIMILAR {
        return false;
    }
    let owner_ok = match new.owner.as_deref().map(|o| o.trim().to_lowercase()) {
        None => true,
        Some(o) => {
            let theirs: Vec<String> = [&old["ownerName"], &old["owner"]]
                .into_iter()
                .filter_map(lower)
                .collect();
            theirs.is_empty() || theirs.contains(&o)
        }
    };
    let due_ok = match (new.due.as_deref(), old["due"].as_str()) {
        (Some(a), Some(b)) => a == b,
        _ => true,
    };
    owner_ok && due_ok
}

/// Whether the person deleted a task like `title` from this meeting.
pub fn removed(title: &str, record: &MeetingRecord) -> bool {
    record
        .removed_titles
        .iter()
        .any(|t| similarity(title, t) >= SIMILAR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn task(title: &str, owner: Option<&str>) -> NoteTask {
        NoteTask {
            title: title.into(),
            owner: owner.map(String::from),
            due: None,
            line: 0,
            confidence: "high".into(),
            same_as: None,
        }
    }

    #[test]
    fn same_task_across_wording() {
        let old = json!({"text": "Send the deck to Anna by Friday", "owner": "taylor@example.test",
            "ownerName": "Taylor Morgan", "due": null});
        assert!(same(
            &task("send deck to Anna", Some("Taylor Morgan")),
            &old
        ));
        assert!(same(&task("Send the deck to Anna", None), &old));
        assert!(!same(&task("Book the venue", Some("Taylor Morgan")), &old));
    }

    #[test]
    fn different_owner_is_a_different_task() {
        let old = json!({"text": "Send the deck to Anna", "owner": "taylor@example.test",
            "ownerName": "Taylor Morgan"});
        assert!(!same(
            &task("Send the deck to Anna", Some("Marek Novak")),
            &old
        ));
        let dated = json!({"text": "Send the deck to Anna", "due": "2026-12-12"});
        let mut later = task("Send the deck to Anna", None);
        later.due = Some("2026-12-19".into());
        assert!(!same(&later, &dated));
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
