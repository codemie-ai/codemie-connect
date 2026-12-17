//! Tracked items (spec `2026-12-17-flow-blocks-tracked-state`): the Track block a workflow
//! may carry, its validation and where each event moves an item. The classifier, the stored
//! item and the projection arrive in later tasks beside this model.
use super::rules::{invalid_at, Automation, EventKind, Trigger};
use crate::workspace::models::Result;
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

/// What a new message in a tracked conversation is, once sorted (the classifier is Task 2).
#[allow(dead_code)] // the classifier and the sync pass use it from the next tasks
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
