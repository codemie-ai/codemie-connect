//! Tracked items (spec `2026-12-17-flow-blocks-tracked-state`): the Track block a workflow
//! may carry, its validation and where each event moves an item. The classifier, the stored
//! item and the projection arrive in later tasks beside this model.
use super::rules::{invalid_at, Automation, EventKind, MessageIn, Trigger};
use crate::workspace::models::Result;
use crate::workspace::twin::triage::is_pure_ack;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const STAGES_MIN: usize = 2;
pub const STAGES_MAX: usize = 8;
pub const LABEL_MAX: usize = 40;
pub const PHRASES_MAX: usize = 10;
pub const PHRASE_MAX: usize = 100;
pub const OUR_SIDE_MAX: usize = 20;

/// What a stage means to the lanes and the counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageKind {
    NeedsUs,
    Waiting,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stage {
    pub id: String,
    pub label: String,
    pub kind: StageKind,
}

/// One person on the flow's "our side" list. A mail matches on `address`, a Teams message on
/// `user_id` only.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Person {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
}

/// What a new message in a tracked conversation is, once sorted (`classify`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A short acknowledgement: no stage change and no run.
    Ack,
    Closing,
    Mine,
    OurSide,
    Theirs,
}

/// `automation.track`: ordered stages, the stage each event moves an item to, and who is on
/// our side. An unset transition takes the first stage of the natural kind (`target`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Track {
    pub stages: Vec<Stage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_my_reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_their_reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_our_side_reply: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_closing_phrase: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub our_side: Vec<Person>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub closing_phrases: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub anyone_may_close: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub critical: bool,
}

impl Track {
    /// The stage `event` moves an item to. Callers hold a validated track (`validate`), which
    /// always has a needs-us and a done stage. Unset: their reply and an acknowledgement go to
    /// the first needs-us stage, my reply and an our-side reply to the first waiting stage (the
    /// first done stage when there is none), a closing phrase to the first done stage.
    #[allow(dead_code)] // used by the sync pass in a later task
    pub fn target(&self, event: Event) -> &Stage {
        use StageKind::*;
        let (set, prefer): (&Option<String>, &[StageKind]) = match event {
            Event::Theirs | Event::Ack => (&self.on_their_reply, &[NeedsUs]),
            Event::Mine => (&self.on_my_reply, &[Waiting, Done]),
            Event::OurSide => (&self.on_our_side_reply, &[Waiting, Done]),
            Event::Closing => (&self.on_closing_phrase, &[Done]),
        };
        set.as_deref()
            .and_then(|id| self.stages.iter().find(|s| s.id == id))
            .or_else(|| {
                prefer
                    .iter()
                    .find_map(|k| self.stages.iter().find(|s| s.kind == *k))
            })
            .or_else(|| self.stages.first())
            .expect("a validated track has stages")
    }

    pub fn normalize(&mut self) {
        for s in &mut self.stages {
            s.id = s.id.trim().to_string();
            s.label = s.label.trim().to_string();
        }
        for p in &mut self.closing_phrases {
            *p = p.trim().to_string();
        }
    }
}

/// The data of a `tracked_item` record (id = conversation key; the record carries
/// `connection_id` and `workspace_id`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TrackedItem {
    pub automation_id: String,
    pub conversation_key: String,
    pub stage_id: String,
    pub stage_since: i64,
    pub opened_at: i64,
    pub last_message_at: i64,
    pub last_source_id: String,
    pub title: String,
    pub channel: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_stage_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done_at: Option<i64>,
}

/// Whether `p` is the sender of `m`. A mail matches on address (case-insensitive), a Teams
/// message on `user_id == from_id` only; a display name never matches.
#[allow(dead_code)] // used by the sync pass in a later task
pub fn person_matches(p: &Person, m: &MessageIn) -> bool {
    if m.channel == "mail" {
        let from = m.from_address.trim();
        return !from.is_empty()
            && p.address
                .as_deref()
                .is_some_and(|a| a.trim().eq_ignore_ascii_case(from));
    }
    match (p.user_id.as_deref(), m.from_id.as_deref()) {
        (Some(u), Some(f)) => !u.trim().is_empty() && u.trim() == f.trim(),
        _ => false,
    }
}

/// The message's own text: for mail, the text before the first quoted-history marker
/// (`-----Original Message-----`, a `From:` header line, an `On ... wrote:` line) or signature
/// delimiter (`-- `). Other channels are read whole.
#[allow(dead_code)] // used by the sync pass in a later task
pub fn own_text(m: &MessageIn) -> String {
    if m.channel != "mail" {
        return m.text.clone();
    }
    let mut cut = m.text.len();
    let mut start = 0;
    for line in m.text.split_inclusive('\n') {
        let t = line.trim();
        let low = t.to_lowercase();
        let marker = t.contains("-----Original Message-----")
            || low.starts_with("from:")
            || (low.starts_with("on ") && low.ends_with("wrote:"))
            || line.trim_end_matches(['\r', '\n']) == "-- ";
        if marker {
            cut = start;
            break;
        }
        start += line.len();
    }
    m.text[..cut].trim().to_string()
}

/// Sorts a new message of a tracked conversation, in order: acknowledgement; closing phrase
/// (from me or our side unless `anyone_may_close`, and no question); mine; our side (not older
/// than the item's latest message); theirs. Pure: no store, no I/O. `text` is the message's own
/// text (`own_text`, or the text read on demand).
#[allow(dead_code)] // used by the sync pass in a later task
pub fn classify(item: &TrackedItem, track: &Track, m: &MessageIn, text: &str) -> Event {
    if is_pure_ack(text) {
        return Event::Ack;
    }
    let ours = track.our_side.iter().any(|p| person_matches(p, m));
    let lower = text.to_lowercase();
    if (m.is_mine || ours || track.anyone_may_close)
        && !text.contains('?')
        && track.closing_phrases.iter().any(|p| {
            let p = p.trim().to_lowercase();
            !p.is_empty() && lower.contains(&p)
        })
    {
        return Event::Closing;
    }
    if m.is_mine {
        return Event::Mine;
    }
    if ours && m.at >= item.last_message_at {
        return Event::OurSide;
    }
    Event::Theirs
}

/// Whether a trigger may carry a Track block: new mail, chat and channel messages only.
fn trackable(t: &Trigger) -> bool {
    matches!(
        t,
        Trigger::Event {
            event: EventKind::MailFrom | EventKind::ChatFrom | EventKind::ChannelMessage,
            ..
        }
    )
}

/// The Track rules of `validate`; each failure names its field.
pub(super) fn validate(a: &Automation) -> Result<()> {
    let Some(t) = &a.track else {
        return Ok(());
    };
    if !trackable(&a.trigger) {
        return Err(invalid_at(
            "track",
            "Tracking works only on an email, chat or channel message trigger.",
        ));
    }
    let n = t.stages.len();
    if !(STAGES_MIN..=STAGES_MAX).contains(&n) {
        return Err(invalid_at(
            "track.stages",
            "Use 2 to 8 stages for tracking.",
        ));
    }
    if !t.stages.iter().any(|s| s.kind == StageKind::NeedsUs)
        || !t.stages.iter().any(|s| s.kind == StageKind::Done)
    {
        return Err(invalid_at(
            "track.stages",
            "Tracking needs at least one stage that needs you and one that is done.",
        ));
    }
    let mut ids = HashSet::new();
    for s in &t.stages {
        let len = s.label.trim().chars().count();
        if !(1..=LABEL_MAX).contains(&len) {
            return Err(invalid_at(
                "track.stages",
                "Stage names are 1 to 40 characters.",
            ));
        }
        if s.id.trim().is_empty() || !ids.insert(s.id.as_str()) {
            return Err(invalid_at("track.stages", "Each stage needs its own id."));
        }
    }
    for (field, id) in [
        ("track.onMyReply", &t.on_my_reply),
        ("track.onTheirReply", &t.on_their_reply),
        ("track.onOurSideReply", &t.on_our_side_reply),
        ("track.onClosingPhrase", &t.on_closing_phrase),
    ] {
        if id.as_ref().is_some_and(|id| !ids.contains(id.as_str())) {
            return Err(invalid_at(field, "Choose one of the stages."));
        }
    }
    if t.closing_phrases.len() > PHRASES_MAX
        || t.closing_phrases
            .iter()
            .any(|p| !(1..=PHRASE_MAX).contains(&p.trim().chars().count()))
    {
        return Err(invalid_at(
            "track.closingPhrases",
            "Use up to 10 closing phrases of 1 to 100 characters.",
        ));
    }
    if t.our_side.len() > OUR_SIDE_MAX {
        return Err(invalid_at(
            "track.ourSide",
            "Use up to 20 people for our side.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        Track {
            stages: vec![
                Stage {
                    id: "n".into(),
                    label: "Needs".into(),
                    kind: StageKind::NeedsUs,
                },
                Stage {
                    id: "d".into(),
                    label: "Done".into(),
                    kind: StageKind::Done,
                },
            ],
            closing_phrases: vec!["budget set".into()],
            our_side: vec![Person {
                name: "Ann".into(),
                address: Some("Ann@Corp.test".into()),
                user_id: Some("u-ann".into()),
            }],
            ..Track::default()
        }
    }
    fn item() -> TrackedItem {
        TrackedItem {
            last_message_at: 100,
            ..TrackedItem::default()
        }
    }
    fn mail(from: &str, text: &str, at: i64) -> MessageIn {
        MessageIn {
            channel: "mail".into(),
            from_address: from.into(),
            text: text.into(),
            at,
            ..MessageIn::default()
        }
    }
    fn teams(name: &str, id: &str, text: &str, at: i64) -> MessageIn {
        MessageIn {
            channel: "chat".into(),
            from_name: name.into(),
            from_id: Some(id.into()),
            text: text.into(),
            at,
            ..MessageIn::default()
        }
    }
    fn run(t: &Track, m: &MessageIn) -> Event {
        classify(&item(), t, m, &own_text(m))
    }

    #[test]
    fn thanks_is_ack() {
        assert_eq!(run(&track(), &mail("x@y.test", "thanks!", 200)), Event::Ack);
    }

    #[test]
    fn closing_from_their_side_ignored_unless_anyone_may_close() {
        let m = mail(
            "x@y.test",
            "Please note the budget set for Q3 is final",
            200,
        );
        let mut t = track();
        assert_eq!(run(&t, &m), Event::Theirs);
        t.anyone_may_close = true;
        assert_eq!(run(&t, &m), Event::Closing);
        let mine = MessageIn {
            is_mine: true,
            ..mail("me@y.test", "the budget set is final", 200)
        };
        assert_eq!(run(&track(), &mine), Event::Closing);
        let ours = mail("ann@corp.test", "the budget set is final", 200);
        assert_eq!(run(&track(), &ours), Event::Closing);
    }

    #[test]
    fn closing_with_question_mark_ignored() {
        let m = MessageIn {
            is_mine: true,
            ..mail("me@y.test", "Is the budget set for Q3? Please confirm", 200)
        };
        assert_eq!(run(&track(), &m), Event::Mine);
    }

    #[test]
    fn quoted_history_phrase_ignored() {
        for quote in [
            "-----Original Message-----\nbudget set",
            "From: Bob <b@y.test>\nbudget set",
            "On Mon, 5 Jan 2026, Bob wrote:\n> budget set",
            "-- \nbudget set",
        ] {
            let m = MessageIn {
                is_mine: true,
                ..mail(
                    "me@y.test",
                    &format!("Looking into it, will revert.\n\n{quote}"),
                    200,
                )
            };
            assert_eq!(own_text(&m), "Looking into it, will revert.", "{quote}");
            assert_eq!(run(&track(), &m), Event::Mine, "{quote}");
        }
    }

    #[test]
    fn teams_same_name_other_id_is_theirs() {
        let t = track();
        let other = teams("Ann", "u-other", "can you look at this", 200);
        assert_eq!(run(&t, &other), Event::Theirs);
        let ann = teams("Someone", "u-ann", "can you look at this", 200);
        assert_eq!(run(&t, &ann), Event::OurSide);
        let no_id = MessageIn {
            from_id: None,
            ..teams("Ann", "", "hello there", 200)
        };
        assert_eq!(run(&t, &no_id), Event::Theirs);
    }

    #[test]
    fn our_side_mail_matches_address() {
        let m = mail("ANN@corp.test", "I will handle the rest of this", 200);
        assert_eq!(run(&track(), &m), Event::OurSide);
        let other = mail("other@corp.test", "x", 1);
        assert!(!person_matches(&track().our_side[0], &other));
    }

    #[test]
    fn our_side_before_their_latest_is_not_our_side() {
        let m = mail("ann@corp.test", "I will handle the rest of this", 50);
        assert_eq!(run(&track(), &m), Event::Theirs);
    }
}
