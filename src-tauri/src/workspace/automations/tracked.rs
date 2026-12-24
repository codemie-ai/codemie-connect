//! Tracked items (spec `2026-12-17-flow-blocks-tracked-state`): the Track block a workflow
//! may carry, its validation and where each event moves an item. The classifier, the stored
//! item and the projection arrive in later tasks beside this model.
use super::rules::{
    conversation_or_id, invalid_at, opens_tracked, Automation, ChannelSelector, EventBatch,
    EventKind, MessageIn, Trigger,
};
use super::settled::{said, says_done, text_is_all, Said};
use crate::workspace::models::{Record, Result};
use crate::workspace::repository::{record_selected, source_available, Repository};
use crate::workspace::tasks;
use crate::workspace::twin::triage::is_pure_ack;
use crate::workspace::working_hours::{self, WorkingHours};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};

pub const STAGES_MIN: usize = 2;
pub const STAGES_MAX: usize = 8;
pub const LABEL_MAX: usize = 40;
pub const PHRASES_MAX: usize = 10;
pub const PHRASE_MAX: usize = 100;
pub const OUR_SIDE_MAX: usize = 20;
pub const LIMIT_MIN: i64 = 15;
pub const LIMIT_MAX: i64 = 2400;
/// "Not a client question" marks a flow keeps, the newest, and for how long.
pub const SET_ASIDE_MAX: usize = 200;
const SET_ASIDE_SECS: i64 = 30 * DAY;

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

/// `track.setAside[i]`: a conversation the user marked "Not a client question", whose last
/// message was at `at`. It stays done until a newer one comes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetAside {
    pub conversation: String,
    pub at: i64,
}

/// What a new message in a tracked conversation is, once sorted (`classify`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A short acknowledgement: no stage change and no run.
    Ack,
    Closing,
    Mine,
    /// An @mention of the user with `mentionsAtOnce` on: needs us, whoever wrote it.
    Mention,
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
    /// Working minutes a reply may wait on us (`track.limitMins`, 15 to 2400).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit_mins: Option<i64>,
    /// Hours for this flow's limit; unset follows the workspace hours.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_hours: Option<WorkingHours>,
    /// A mention counts as a reply to us at once (chat and channel flows only).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mentions_at_once: bool,
    /// No "30 min left" and "Overdue" notifications; a passed limit still shows as late.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub alerts_off: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub set_aside: Vec<SetAside>,
}

/// The working hours that apply to `t`'s limit: its own override, else the workspace's.
pub fn hours_in_effect<'a>(t: &'a Track, ws: &'a WorkingHours) -> &'a WorkingHours {
    t.working_hours.as_ref().unwrap_or(ws)
}

impl Track {
    /// The stage `event` moves an item to. Callers hold a validated track (`validate`), which
    /// always has a needs-us and a done stage. Unset: their reply and an acknowledgement go to
    /// the first needs-us stage, my reply to the first waiting stage (the first done stage when
    /// there is none), an our-side reply and a closing phrase to the first done stage. A mention
    /// always goes to the first needs-us stage, whatever `onTheirReply` names. `over` (an
    /// outcome's `moveTo`) replaces `onMyReply` for my reply only, when it names a stage.
    pub fn target(&self, event: Event, over: Option<&str>) -> &Stage {
        use StageKind::*;
        if event == Event::Mine {
            if let Some(s) = over.and_then(|id| self.stages.iter().find(|s| s.id == id)) {
                return s;
            }
        }
        let (set, prefer): (&Option<String>, &[StageKind]) = match event {
            Event::Theirs | Event::Ack => (&self.on_their_reply, &[NeedsUs]),
            Event::Mention => (&None, &[NeedsUs]),
            Event::Mine => (&self.on_my_reply, &[Waiting, Done]),
            Event::OurSide => (&self.on_our_side_reply, &[Done]),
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

    /// The mark that sets `item` aside: one made at or after its latest message.
    pub(super) fn mark_for(&self, item: &TrackedItem) -> Option<&SetAside> {
        self.set_aside
            .iter()
            .find(|m| m.conversation == item.conversation_key && m.at >= item.last_message_at)
    }

    /// Drops the marks of conversations quiet for long, and all but the newest.
    pub(super) fn prune_marks(&mut self, now: i64) {
        self.set_aside.retain(|m| now - m.at <= SET_ASIDE_SECS);
        if self.set_aside.len() > SET_ASIDE_MAX {
            let mut newest: Vec<i64> = self.set_aside.iter().map(|m| m.at).collect();
            newest.sort_unstable_by(|a, b| b.cmp(a));
            let oldest_kept = newest[SET_ASIDE_MAX - 1];
            self.set_aside.retain(|m| m.at >= oldest_kept);
            self.set_aside.truncate(SET_ASIDE_MAX);
        }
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
    /// When the item last started needing us (the response-limit clock). Absent on items
    /// stored before the limit existed: `stage_since` stands in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_us_since: Option<i64>,
    /// When the user cleared "Set without your approval" (`tracked_flag_clear`). The flag itself
    /// is derived (`approval::unapproved`), never stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flag_cleared_at: Option<i64>,
    /// Channel threads: when our side last answered, and when someone else last wrote more than
    /// thanks (unset: when the item opened). Thanks close only what was answered since.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asked_at: Option<i64>,
}

const DAY: i64 = 86_400;
/// A done item stays listed this long after `doneAt`.
pub const DONE_KEEP_SECS: i64 = 7 * DAY;
/// An open item with no message for this long is quiet (hidden).
pub const QUIET_SECS: i64 = 30 * DAY;

/// Where an item stands now: the manual stage when one is set, else the flow's stage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current {
    pub stage_id: String,
    pub kind: StageKind,
    pub hidden: bool,
    pub quiet: bool,
}

const KIND: &str = "tracked_item";

fn item_record(conn: &str, ws: &str, item: &TrackedItem) -> Record {
    Record {
        id: item.conversation_key.clone(),
        kind: KIND.into(),
        connection_id: Some(conn.into()),
        workspace_id: Some(ws.into()),
        source: "tracked".into(),
        revision: crate::workspace::models::id(),
        updated_at: crate::workspace::models::now(),
        data: serde_json::to_value(item).unwrap_or_default(),
    }
}

fn read_item(r: &Record) -> Option<TrackedItem> {
    serde_json::from_value(r.data.clone()).ok()
}

/// The flow that owns the conversation `key`, if any. A read error is an error, not "not
/// tracked", so a caller deciding whether a rule may send can fail closed.
pub fn tracked_owner(repo: &Repository, conn: &str, ws: &str, key: &str) -> Result<Option<String>> {
    match repo.record(KIND, key, Some(conn), Some(ws)) {
        Ok(r) => Ok(read_item(&r).map(|i| i.automation_id)),
        Err(e) if e.code == "not_found" => Ok(None),
        Err(e) => Err(e),
    }
}

/// The current connection's and workspace's items.
pub fn list_tracked(repo: &Repository, conn: &str, ws: &str) -> Vec<TrackedItem> {
    repo.records_of_kind(KIND)
        .unwrap_or_default()
        .iter()
        .filter(|r| {
            r.connection_id.as_deref() == Some(conn) && r.workspace_id.as_deref() == Some(ws)
        })
        .filter_map(read_item)
        .collect()
}

/// Writes `item` (id = its conversation key), replacing the stored one.
pub fn save_tracked(repo: &mut Repository, conn: &str, ws: &str, item: &TrackedItem) -> Result<()> {
    repo.put_record(&item_record(conn, ws, item))
}

/// `save_tracked` for every writer that moves an item (spec "Tasks", Completion): when the
/// item's current stage enters a done stage of `flow` (the stored one was not done), the open
/// task `flow` linked to the conversation (`tasks::linked_task`) is marked done. Leaving done
/// never reopens a task. Callers hold [`Core::meeting_lock`](crate::workspace::Core), then the
/// state lock, then `repo`.
pub fn save_tracked_completing(
    repo: &mut Repository,
    conn: &str,
    ws: &str,
    item: &TrackedItem,
    flow: Option<&Automation>,
) -> Result<()> {
    let now = crate::workspace::models::now();
    let was = repo
        .record(KIND, &item.conversation_key, Some(conn), Some(ws))
        .ok()
        .and_then(|r| read_item(&r))
        .map(|old| current_stage(&old, flow, now).kind);
    save_tracked(repo, conn, ws, item)?;
    let entered =
        was != Some(StageKind::Done) && current_stage(item, flow, now).kind == StageKind::Done;
    let Some(f) = flow.filter(|_| entered) else {
        return Ok(());
    };
    let Some(task) = tasks::linked_task(repo, ws, &item.conversation_key, &f.id)? else {
        return Ok(());
    };
    if matches!(tasks::status_of(&task.data), "done" | "dismissed") {
        return Ok(());
    }
    let name = crate::workspace::prompts::sanitize_line(&f.name, 80);
    let done = json!({"id": task.id, "status": "done",
        "log": format!("Done with the conversation in workflow \"{name}\"")});
    tasks::task_save(repo, ws, &done, now)?;
    Ok(())
}

/// A new item for `key` in `flow`'s first needs-us stage; `None` when the flow has no stages.
fn new_item(flow: &Automation, key: &str, at: i64, source_id: &str) -> Option<TrackedItem> {
    let stages = &flow.track.as_ref()?.stages;
    let stage = stages
        .iter()
        .find(|s| s.kind == StageKind::NeedsUs)
        .or_else(|| stages.first())?;
    Some(TrackedItem {
        automation_id: flow.id.clone(),
        conversation_key: key.into(),
        stage_id: stage.id.clone(),
        stage_since: at,
        needs_us_since: (stage.kind == StageKind::NeedsUs).then_some(at),
        opened_at: at,
        last_message_at: at,
        last_source_id: source_id.into(),
        ..TrackedItem::default()
    })
}

/// Puts an item the user set aside (`track.setAside`) in the first done stage, as a move by hand
/// that the next message ends. One already moved by hand, or done, stays. Whether it moved.
pub(super) fn keep_aside(item: &mut TrackedItem, flow: &Automation) -> bool {
    let Some(track) = &flow.track else {
        return false;
    };
    let Some(mark) = track.mark_for(item) else {
        return false;
    };
    item.manual_stage_id.is_none()
        && shown_kind(item, track) != Some(StageKind::Done)
        && set_manual_first(item, flow, StageKind::Done, mark.at)
}

/// Opens an item for `key` in `flow`'s first needs-us stage, unless a flow owns the
/// conversation already (then `None`, and nothing changes). `title` and `channel` are filled
/// by the first `apply_messages`.
pub fn open_tracked(
    repo: &mut Repository,
    conn: &str,
    ws: &str,
    flow: &Automation,
    key: &str,
    at: i64,
    source_id: &str,
) -> Result<Option<TrackedItem>> {
    if repo.record(KIND, key, Some(conn), Some(ws)).is_ok() {
        return Ok(None);
    }
    let Some(item) = new_item(flow, key, at, source_id) else {
        return Ok(None);
    };
    save_tracked(repo, conn, ws, &item)?;
    Ok(Some(item))
}

/// `open_tracked` for several flows that matched in the same round: the flow whose name sorts
/// first (ignoring case), then by id, takes the conversation.
pub fn open_tracked_among(
    repo: &mut Repository,
    conn: &str,
    ws: &str,
    flows: &[&Automation],
    key: &str,
    at: i64,
    source_id: &str,
) -> Result<Option<TrackedItem>> {
    let mut sorted: Vec<&&Automation> = flows.iter().collect();
    sorted.sort_by_key(|f| (f.name.to_lowercase(), f.id.clone()));
    for f in sorted {
        if let Some(i) = open_tracked(repo, conn, ws, f, key, at, source_id)? {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// Whether channel post `m` opens nothing for `flow`: a thread we started waits for someone
/// else to write in it, and thanks ask for nothing.
fn passes_over(flow: &Automation, m: &MessageIn) -> bool {
    m.is_channel
        && (m.is_mine || flow.track.as_ref().is_some_and(|t| on_our_side(t, m)) || asks_nothing(m))
}

/// Whether `m` only acknowledges, thanks or says it is solved, so it is no event for a run.
pub(super) fn asks_nothing(m: &MessageIn) -> bool {
    acknowledges(m, &own_text(m))
        || m.is_channel && matches!(said(m), Some(Said::Thanks | Said::Solved))
}

/// [`is_pure_ack`], for a channel post only when its text is all it shows.
fn acknowledges(m: &MessageIn, text: &str) -> bool {
    is_pure_ack(text) && (!m.is_channel || text_is_all(m))
}

/// The first of one conversation's messages (in `(at, id)` order) that opens an item, with the
/// `flows` whose trigger takes it.
pub(super) fn opener<'m, 'a>(
    flows: &[&'a Automation],
    batch: &EventBatch<'_>,
    msgs: &'m [MessageIn],
) -> Option<(&'m MessageIn, Vec<&'a Automation>)> {
    msgs.iter().find_map(|m| {
        let matched: Vec<&Automation> = flows
            .iter()
            .copied()
            .filter(|a| opens_tracked(a, batch, m) && !passes_over(a, m))
            .collect();
        (!matched.is_empty()).then_some((m, matched))
    })
}

/// The item `flow` would hold after reading one conversation's messages from its start, as the
/// sync rounds build it. `None` when none of them opens one. No store.
pub(super) fn replay(
    flow: &Automation,
    batch: &EventBatch<'_>,
    msgs: &mut [MessageIn],
    move_to: &MoveTo,
) -> Option<TrackedItem> {
    msgs.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    let (first, _) = opener(&[flow], batch, msgs)?;
    let mut item = new_item(flow, conversation_or_id(first), first.at, &first.id)?;
    item.title = first.title.clone();
    item.channel = first.channel.clone();
    apply_messages(&mut item, flow, msgs, batch.me_aliases, move_to);
    keep_aside(&mut item, flow);
    Some(item)
}

/// Applies a flow that was turned on or changed to the channel threads already stored, those with
/// a post at or after `since`: a thread no flow owns opens, and the flow's own items take the
/// stage and clock the flow gives them now. Left as they are: another flow's items, an item in a
/// stage set by hand, and one whose first post is no longer stored. Queues nothing. Callers hold
/// [`Core::meeting_lock`](crate::workspace::Core), then the state lock.
pub(super) fn replay_stored(
    repo: &mut Repository,
    conn: &str,
    ws: &str,
    flow: &Automation,
    batch: &EventBatch<'_>,
    since: i64,
    move_to: &MoveTo,
) -> Result<()> {
    let Some(track) = &flow.track else {
        return Ok(());
    };
    let channels = ChannelSelector::from_trigger(&flow.trigger);
    let workspace = repo.workspace(ws)?;
    let mut threads: BTreeMap<String, Vec<MessageIn>> = BTreeMap::new();
    for rec in repo.channel_threads_since(conn, since)? {
        let m = MessageIn::from_record(&rec);
        let (team, channel) = m.channel_ref.split_once(':').unwrap_or(("", ""));
        if record_selected(&rec, &workspace)
            && source_available(&rec)
            && channels.covers(team, channel, &m.channel_name, &m.title)
        {
            let key = conversation_or_id(&m).to_string();
            threads.entry(key).or_default().push(m);
        }
    }
    let now = crate::workspace::models::now();
    let stored = list_tracked(repo, conn, ws);
    for (key, mut msgs) in threads {
        let next = replay(flow, batch, &mut msgs, move_to);
        let old = stored.iter().find(|i| i.conversation_key == key);
        let item = match (old, next) {
            (None, Some(new)) if !current_stage(&new, Some(flow), now).hidden => new,
            (Some(old), _) if old.automation_id != flow.id || old.manual_stage_id.is_some() => {
                continue
            }
            (Some(old), _) if !msgs.iter().any(|m| m.at == old.opened_at) => continue,
            (Some(old), Some(new)) if new.last_message_at >= old.last_message_at => TrackedItem {
                manual_at: old.manual_at,
                flag_cleared_at: old.flag_cleared_at,
                ..new
            },
            // Only our side wrote here, or only thanks: nobody waits for an answer.
            (Some(old), None)
                if shown_kind(old, track) == Some(StageKind::NeedsUs)
                    && msgs.iter().all(|m| passes_over(flow, m)) =>
            {
                let stage = track.target(Event::OurSide, None);
                TrackedItem {
                    stage_id: stage.id.clone(),
                    stage_since: old.last_message_at,
                    done_at: (stage.kind == StageKind::Done).then_some(old.last_message_at),
                    ..old.clone()
                }
            }
            _ => continue,
        };
        if old != Some(&item) {
            save_tracked_completing(repo, conn, ws, &item, Some(flow))?;
        }
    }
    Ok(())
}

/// `m` with a mail's own text when it was read (`Core::read_tracked_mail_texts`), else as is:
/// what the stage classifier reads.
pub(super) fn with_stored_text(repo: &Repository, conn: &str, mut m: MessageIn) -> MessageIn {
    if m.channel == "mail" {
        if let Some(text) = repo
            .record("message", &m.id, Some(conn), None)
            .ok()
            .and_then(|rec| crate::workspace::message_text::stored(repo, &rec))
        {
            m.text = crate::workspace::message_text::for_ai(&text);
        }
    }
    m
}

/// A late open (spec Approach 2, "Late opens"): `open_tracked_among` for `source`'s
/// conversation, then the conversation's cached messages newer than `source` go through
/// `apply_messages`, under the caller's locks, so the item opens at its current stage. The
/// owner and no-backfill rules are `open_tracked`'s. Callers hold
/// [`Core::meeting_lock`](crate::workspace::Core), then the state lock.
pub(super) fn open_tracked_replaying(
    repo: &mut Repository,
    conn: &str,
    ws: &str,
    flows: &[&Automation],
    source: &MessageIn,
    aliases: &[String],
    move_to: &MoveTo,
) -> Result<Option<TrackedItem>> {
    let key = if source.conversation.is_empty() {
        source.id.as_str()
    } else {
        source.conversation.as_str()
    };
    let Some(mut item) = open_tracked_among(repo, conn, ws, flows, key, source.at, &source.id)?
    else {
        return Ok(None);
    };
    item.title = source.title.clone();
    item.channel = source.channel.clone();
    let thread = repo
        .record("message", &source.id, Some(conn), None)
        .ok()
        .and_then(|rec| rec.data["conversationId"].as_str().map(str::to_string))
        .filter(|t| !t.is_empty());
    let mut later: Vec<MessageIn> = match thread {
        Some(t) => repo
            .provider_messages_of_conversations(conn, &[t])?
            .iter()
            .filter(|rec| crate::workspace::prompts::conversation_key(rec) == key)
            .map(MessageIn::from_record)
            .filter(|m| (m.at, &m.id) > (source.at, &source.id))
            .map(|m| with_stored_text(repo, conn, m))
            .collect(),
        None => Vec::new(),
    };
    let flow = flows.iter().copied().find(|f| f.id == item.automation_id);
    if let Some(f) = flow {
        apply_messages(&mut item, f, &mut later, aliases, move_to);
    }
    save_tracked_completing(repo, conn, ws, &item, flow)?;
    Ok(Some(item))
}

fn kind_of(track: &Track, stage_id: &str) -> Option<StageKind> {
    track
        .stages
        .iter()
        .find(|s| s.id == stage_id)
        .map(|s| s.kind)
}

/// The kind of the stage the item shows: the manual stage when one is set, else the stored one.
fn shown_kind(item: &TrackedItem, track: &Track) -> Option<StageKind> {
    kind_of(
        track,
        item.manual_stage_id.as_deref().unwrap_or(&item.stage_id),
    )
}

/// Starts the limit clock at `at` when the shown kind went from `was` into needs-us.
fn note_needs_us(item: &mut TrackedItem, track: &Track, was: Option<StageKind>, at: i64) {
    if was != Some(StageKind::NeedsUs) && shown_kind(item, track) == Some(StageKind::NeedsUs) {
        item.needs_us_since = Some(at);
    }
}

/// Conversation key to (`moveTo` stage, `replySentAt`), built once per round from the
/// [`ApprovalIndex`](super::approval::ApprovalIndex) (`ApprovalIndex::move_to`).
pub type MoveTo = std::collections::HashMap<String, (String, i64)>;

/// Applies a round's messages of one conversation to its item, in `(at, id)` order. A message
/// older than the item's latest, or the one it already holds, moves nothing. An
/// acknowledgement only advances the latest message. Returns whether the item changed.
///
/// `move_to` maps a conversation key to an outcome's `moveTo` stage and the approved reply's
/// `replySentAt` (`MoveTo`): the user's first own message at or after that time takes the stage
/// in place of `onMyReply`; an item whose latest message is already that late has had it.
pub fn apply_messages(
    item: &mut TrackedItem,
    flow: &Automation,
    msgs: &mut [MessageIn],
    aliases: &[String],
    move_to: &MoveTo,
) -> bool {
    let Some(track) = &flow.track else {
        return false;
    };
    msgs.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
    let mut pending_move = move_to
        .get(&item.conversation_key)
        .filter(|(_, at)| item.last_message_at < *at);
    let mut changed = false;
    for m in msgs.iter() {
        if m.at < item.last_message_at || m.id == item.last_source_id {
            continue;
        }
        changed = true;
        if item.title.is_empty() {
            item.title = m.title.clone();
        }
        if item.channel.is_empty() {
            item.channel = m.channel.clone();
        }
        let event = classify(item, track, m, &own_text(m), aliases);
        if m.is_channel {
            let ours = m.is_mine || on_our_side(track, m);
            match event {
                Event::Mine | Event::OurSide | Event::Closing if ours => {
                    item.answered_at = Some(m.at)
                }
                Event::Ack | Event::Closing => {}
                _ if said(m) == Some(Said::Trying) => {}
                _ => item.asked_at = Some(m.at),
            }
        }
        if event != Event::Ack {
            let was = shown_kind(item, track);
            let was_done = was == Some(StageKind::Done);
            let over = match pending_move {
                Some((stage, at)) if event == Event::Mine && m.at >= *at => {
                    pending_move = None;
                    Some(stage.as_str())
                }
                _ => None,
            };
            let target = track.target(event, over);
            if kind_of(track, &item.stage_id) != Some(target.kind) {
                item.stage_since = m.at;
            }
            item.stage_id = target.id.clone();
            item.manual_stage_id = None;
            if target.kind != StageKind::Done {
                item.done_at = None;
            } else if !was_done || item.done_at.is_none() {
                item.done_at = Some(m.at);
            }
            note_needs_us(item, track, was, m.at);
        }
        item.last_message_at = m.at;
        item.last_source_id = m.id.clone();
    }
    changed
}

/// When a done item's 7-day retention starts: `doneAt` (`stageSince` on items stored before it),
/// or the clear of its "Set without your approval" flag when that came later.
pub fn done_since(item: &TrackedItem) -> i64 {
    let done = item.done_at.unwrap_or(item.stage_since);
    item.flag_cleared_at.map_or(done, |c| c.max(done))
}

/// The one place that resolves an item's stage: the manual stage when it names a stage of the
/// flow, else the stored one. Hidden when the flow is missing or switched off, when the item
/// has been done for over 7 days (`done_since`), or (`quiet`) when it is open with no message
/// for 30 days. An item that holds the "Set without your approval" flag reads through
/// [`current_stage_flagged`].
pub fn current_stage(item: &TrackedItem, flow: Option<&Automation>, now: i64) -> Current {
    current_stage_flagged(item, flow, now, false)
}

/// [`current_stage`] for an item whose flag is known (`approval::unapproved`): a flagged done
/// item is not hidden for its age.
pub fn current_stage_flagged(
    item: &TrackedItem,
    flow: Option<&Automation>,
    now: i64,
    flagged: bool,
) -> Current {
    let track = flow.and_then(|f| f.track.as_ref());
    let pick = |id: &str| {
        track
            .and_then(|t| kind_of(t, id))
            .map(|k| (id.to_string(), k))
    };
    let (stage_id, kind) = item
        .manual_stage_id
        .as_deref()
        .and_then(pick)
        .or_else(|| pick(&item.stage_id))
        .unwrap_or_else(|| (item.stage_id.clone(), StageKind::Done));
    let done = kind == StageKind::Done;
    let quiet = !done && now - item.last_message_at > QUIET_SECS;
    let done_old = done && !flagged && now - done_since(item) > DONE_KEEP_SECS;
    let off = flow.is_none_or(|f| !f.enabled);
    Current {
        stage_id,
        kind,
        hidden: off || done_old || quiet,
        quiet,
    }
}

/// When the limit clock of `item` started: `needs_us_since` (else `stage_since`) while the item
/// shows a needs-us stage and is not hidden, otherwise `None`.
pub fn clock_start(item: &TrackedItem, flow: Option<&Automation>, now: i64) -> Option<i64> {
    let cur = current_stage(item, flow, now);
    (cur.kind == StageKind::NeedsUs && !cur.hidden)
        .then(|| item.needs_us_since.unwrap_or(item.stage_since))
}

/// The clock start and the deadline of `item` under its flow's limit and the hours in effect.
/// `None` when the flow has no limit, the item is not on the clock, or no deadline fits the horizon.
pub fn tracked_deadline(
    item: &TrackedItem,
    flow: Option<&Automation>,
    ws: &WorkingHours,
    zone: Tz,
    now: i64,
) -> Option<(i64, working_hours::Deadline)> {
    let track = flow?.track.as_ref()?;
    let limit = track.limit_mins?;
    let start = clock_start(item, flow, now)?;
    let d = working_hours::deadline(hours_in_effect(track, ws), zone, start, limit)?;
    Some((start, d))
}

/// Puts `item` by hand in `stage_id` of `flow`: writes only `manual_stage_id`, `manual_at` and
/// `done_at` (set when the stage is a done stage and the item is not done already, cleared
/// otherwise). `false` when the flow has no such stage.
pub fn set_manual(item: &mut TrackedItem, flow: &Automation, stage_id: &str, now: i64) -> bool {
    let Some(track) = &flow.track else {
        return false;
    };
    let Some(kind) = kind_of(track, stage_id) else {
        return false;
    };
    let was = shown_kind(item, track);
    let was_done = was == Some(StageKind::Done);
    item.manual_stage_id = Some(stage_id.to_string());
    item.manual_at = Some(now);
    note_needs_us(item, track, was, now);
    if kind != StageKind::Done {
        item.done_at = None;
    } else if !was_done || item.done_at.is_none() {
        item.done_at = Some(now);
    }
    true
}

/// `set_manual` into the flow's first stage of `kind` (Inbox Done and Waiting on a tracked
/// conversation). `false` when the flow has none.
pub fn set_manual_first(
    item: &mut TrackedItem,
    flow: &Automation,
    kind: StageKind,
    now: i64,
) -> bool {
    let id = flow
        .track
        .as_ref()
        .and_then(|t| t.stages.iter().find(|s| s.kind == kind))
        .map(|s| s.id.clone());
    id.is_some_and(|id| set_manual(item, flow, &id, now))
}

/// Undoes an Inbox Done (`set_manual_first` into a done stage): the manual done stage goes and
/// the item shows its flow's stage again, `manual_at` marking the undo. `false` when the item's
/// manual stage is not a done stage of `flow`.
pub fn undo_manual_done(item: &mut TrackedItem, flow: &Automation, now: i64) -> bool {
    let Some(track) = &flow.track else {
        return false;
    };
    let manual_done = item
        .manual_stage_id
        .as_deref()
        .is_some_and(|id| kind_of(track, id) == Some(StageKind::Done));
    if !manual_done {
        return false;
    }
    item.manual_stage_id = None;
    item.manual_at = Some(now);
    if kind_of(track, &item.stage_id) != Some(StageKind::Done) {
        item.done_at = None;
    }
    true
}

/// After `flow` was saved with its Track block: an item whose stage (or manual stage) the flow
/// no longer has goes back to the stage their reply leads to, rather than reading as done. An
/// item whose stage the edit made a done stage (it was not done under `before`, the saved
/// flow's Track) gets `doneAt` (the edit's time).
pub fn reconcile_for_flow(
    repo: &mut Repository,
    flow: &Automation,
    before: Option<&Track>,
    now: i64,
) -> Result<()> {
    let Some(track) = &flow.track else {
        return Ok(());
    };
    for r in repo.records_of_kind(KIND)? {
        let Some(mut item) = read_item(&r).filter(|i| i.automation_id == flow.id) else {
            continue;
        };
        let (Some(conn), Some(ws)) = (&r.connection_id, &r.workspace_id) else {
            continue;
        };
        let was = shown_kind(&item, track);
        let mut changed = false;
        if kind_of(track, &item.stage_id).is_none() {
            item.stage_id = track.target(Event::Theirs, None).id.clone();
            item.stage_since = now;
            changed = true;
        }
        if item
            .manual_stage_id
            .as_deref()
            .is_some_and(|id| kind_of(track, id).is_none())
        {
            item.manual_stage_id = None;
            changed = true;
        }
        // Newly set aside, or taken back: only what a mark did is undone.
        let marked_before = before.and_then(|t| t.mark_for(&item));
        let marked = track.mark_for(&item);
        let aside = match (marked_before, marked) {
            (None, Some(m)) if shown_kind(&item, track) != Some(StageKind::Done) => {
                set_manual_first(&mut item, flow, StageKind::Done, m.at)
            }
            (Some(m), None) if item.manual_at == Some(m.at) => {
                undo_manual_done(&mut item, flow, now)
            }
            _ => false,
        };
        if aside {
            save_tracked_completing(repo, conn, ws, &item, Some(flow))?;
            continue;
        }
        // A stage the edit turned into a done stage: the item is done from now. One that was
        // done before the edit (a legacy item without `doneAt`) keeps its age.
        let done_before = before.is_some_and(|t| shown_kind(&item, t) == Some(StageKind::Done));
        if !changed && was == Some(StageKind::Done) && !done_before && item.done_at.is_none() {
            item.done_at = Some(now);
            changed = true;
        }
        if !changed {
            continue;
        }
        if shown_kind(&item, track) != Some(StageKind::Done) {
            item.done_at = None;
        }
        note_needs_us(&mut item, track, was, now);
        save_tracked(repo, conn, ws, &item)?;
    }
    Ok(())
}

/// Deletes every item `flow_id` owns (the flow was deleted or lost its Track block).
pub fn delete_for_flow(repo: &mut Repository, flow_id: &str) -> Result<()> {
    let owned: Vec<Record> = repo
        .records_of_kind(KIND)?
        .into_iter()
        .filter(|r| read_item(r).is_some_and(|i| i.automation_id == flow_id))
        .collect();
    for r in owned {
        if let (Some(c), Some(w)) = (&r.connection_id, &r.workspace_id) {
            repo.delete_record(KIND, &r.id, c, w)?;
        }
    }
    Ok(())
}

/// Whether `p` is the sender of `m`. A mail matches on address (case-insensitive), a Teams
/// message on `user_id == from_id` only; a display name never matches.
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

/// Whether the sender of `m` is on the flow's "our side" list.
pub(super) fn on_our_side(track: &Track, m: &MessageIn) -> bool {
    track.our_side.iter().any(|p| person_matches(p, m))
}

/// The message's own text: for mail, the text before the first quoted-history marker
/// (`-----Original Message-----`, a `From:` header line, an `On ... wrote:` line) or signature
/// delimiter (`-- `). Other channels are read whole.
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

/// Sorts a new message of a tracked conversation, in order: in a channel, someone else's "it
/// works" (closing) or thanks (closing once we answered, else an acknowledgement); acknowledgement, but for our own
/// "done" in a channel, which answers; closing phrase
/// (from me or our side unless `anyone_may_close`, and no question); mine; a mention of the user
/// (`mentions_at_once`); our side (not older than the item's latest message); theirs. Pure: no store, no I/O. `text` is the message's own
/// text (`own_text`, or the text read on demand).
pub fn classify(
    item: &TrackedItem,
    track: &Track,
    m: &MessageIn,
    text: &str,
    aliases: &[String],
) -> Event {
    let ours = on_our_side(track, m);
    if m.is_channel && !m.is_mine && !ours {
        let answered = item.answered_at > Some(item.asked_at.unwrap_or(item.opened_at));
        match said(m) {
            Some(Said::Solved) => return Event::Closing,
            Some(Said::Thanks) if answered => return Event::Closing,
            Some(Said::Thanks) => return Event::Ack,
            Some(Said::Trying) | None => {}
        }
    }
    let done = m.is_channel && (m.is_mine || ours) && says_done(text);
    if acknowledges(m, text) && !done {
        return Event::Ack;
    }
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
    if track.mentions_at_once && super::rules::mentions_me(m, aliases) {
        return Event::Mention;
    }
    if ours && m.at >= item.last_message_at {
        return Event::OurSide;
    }
    Event::Theirs
}

/// Whether a trigger may carry a Track block: new mail, chat and channel messages only.
pub(super) fn trackable(a: &Automation) -> bool {
    match &a.trigger {
        Trigger::Event { event, .. } => matches!(
            event,
            EventKind::MailFrom | EventKind::ChatFrom | EventKind::ChannelMessage
        ),
        // A kept post that needs an answer opens an item (`relevance::track_needs_answer`).
        Trigger::Schedule { .. } => a.relevance.is_some(),
        Trigger::Manual => false,
    }
}

/// The Track rules of `validate`; each failure names its field.
pub(super) fn validate(a: &Automation) -> Result<()> {
    let Some(t) = &a.track else {
        return Ok(());
    };
    if !trackable(a) {
        return Err(invalid_at(
            "track",
            "Tracking works only on an email, chat or channel message trigger, or a scheduled flow that keeps only what matters.",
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
    if t.limit_mins
        .is_some_and(|m| !(LIMIT_MIN..=LIMIT_MAX).contains(&m))
    {
        return Err(invalid_at(
            "track.limitMins",
            "Use a limit of 15 to 2400 working minutes.",
        ));
    }
    if let Some(h) = &t.working_hours {
        working_hours::validate(h, "track.workingHours")?;
    }
    if t.set_aside
        .iter()
        .any(|m| !(1..=2000).contains(&m.conversation.trim().chars().count()))
    {
        return Err(invalid_at(
            "track.setAside",
            "A conversation that was set aside could not be read. Open the workflow again.",
        ));
    }
    if t.mentions_at_once
        && matches!(
            a.trigger,
            Trigger::Event {
                event: EventKind::MailFrom,
                ..
            }
        )
    {
        return Err(invalid_at(
            "track.mentionsAtOnce",
            "Mentions apply to chat and channel messages, not email.",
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
        classify(&item(), t, m, &own_text(m), &[])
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

    // ---- response limits ----
    fn limit_flow(event: EventKind, edit: impl FnOnce(&mut Track)) -> Automation {
        let mut a = flow("f", "F");
        a.trigger = serde_json::from_value(json!({"kind": "event", "event": event})).unwrap();
        edit(a.track.as_mut().unwrap());
        a
    }
    fn field_of(a: &Automation) -> Option<String> {
        validate(a).err().and_then(|e| e.field)
    }

    #[test]
    fn schedule_relevance_flow_is_trackable() {
        let mut a = flow("f", "F");
        a.trigger =
            serde_json::from_value(json!({"kind": "schedule", "days": [1], "time": "08:00"}))
                .unwrap();
        // A schedule alone cannot track.
        assert!(!trackable(&a));
        assert_eq!(field_of(&a).as_deref(), Some("track"));
        // With the relevance step it can: each kept post that needs an answer opens an item.
        a.relevance = Some(super::super::rules::Relevance {
            description: "Questions about the release".into(),
            track_needs_answer: true,
            ..Default::default()
        });
        assert!(trackable(&a));
        assert!(validate(&a).is_ok());
        // The message triggers track as before.
        let mut chat = flow("f", "F");
        chat.trigger =
            serde_json::from_value(json!({"kind": "event", "event": "chat_from"})).unwrap();
        assert!(trackable(&chat));
    }

    #[test]
    fn track_limit_bounds() {
        for (mins, ok) in [(14, false), (2401, false), (15, true), (2400, true)] {
            let a = limit_flow(EventKind::ChatFrom, |t| t.limit_mins = Some(mins));
            match ok {
                true => assert!(validate(&a).is_ok(), "{mins}"),
                false => assert_eq!(field_of(&a).as_deref(), Some("track.limitMins"), "{mins}"),
            }
        }
    }

    #[test]
    fn track_override_validated() {
        let a = limit_flow(EventKind::ChatFrom, |t| {
            t.working_hours = Some(WorkingHours {
                days: vec![],
                ..WorkingHours::default()
            })
        });
        assert_eq!(field_of(&a).as_deref(), Some("track.workingHours.days"));
    }

    #[test]
    fn mention_switch_rejected_on_mail() {
        let a = limit_flow(EventKind::MailFrom, |t| t.mentions_at_once = true);
        assert_eq!(field_of(&a).as_deref(), Some("track.mentionsAtOnce"));
        let a = limit_flow(EventKind::ChatFrom, |t| t.mentions_at_once = true);
        assert!(validate(&a).is_ok());
    }

    #[test]
    fn a_mark_names_a_conversation() {
        let mut a = limit_flow(EventKind::ChannelMessage, |_| {});
        a.track.as_mut().unwrap().set_aside = vec![SetAside::default()];
        assert_eq!(field_of(&a).as_deref(), Some("track.setAside"));
    }

    #[test]
    fn old_track_serializes_unchanged() {
        let raw = r#"{"stages":[{"id":"n","label":"Needs","kind":"needs_us"},{"id":"d","label":"Done","kind":"done"}],"onMyReply":"d"}"#;
        let t: Track = serde_json::from_str(raw).unwrap();
        assert_eq!(serde_json::to_string(&t).unwrap(), raw);
    }

    #[test]
    fn override_replaces_workspace_hours() {
        let ws = WorkingHours::default();
        let mut t = Track::default();
        assert_eq!(hours_in_effect(&t, &ws), &ws);
        let own = WorkingHours {
            days: vec![6],
            start: "10:00".into(),
            end: "12:00".into(),
        };
        t.working_hours = Some(own.clone());
        assert_eq!(hours_in_effect(&t, &ws), &own);
    }

    // ---- the item store ----
    use serde_json::json;

    fn flow(id: &str, name: &str) -> Automation {
        Automation {
            id: id.into(),
            name: name.into(),
            enabled: true,
            track: Some(Track {
                stages: vec![
                    Stage {
                        id: "n".into(),
                        label: "Needs".into(),
                        kind: StageKind::NeedsUs,
                    },
                    Stage {
                        id: "w".into(),
                        label: "Waiting".into(),
                        kind: StageKind::Waiting,
                    },
                    Stage {
                        id: "w2".into(),
                        label: "Waiting 2".into(),
                        kind: StageKind::Waiting,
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
                    address: Some("ann@corp.test".into()),
                    user_id: None,
                }],
                ..Track::default()
            }),
            ..Automation::default()
        }
    }
    fn msg(id: &str, from: &str, text: &str, at: i64, mine: bool) -> MessageIn {
        MessageIn {
            id: id.into(),
            is_mine: mine,
            ..mail(from, text, at)
        }
    }
    fn repo() -> (Repository, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("tracked-{}", crate::workspace::models::id()));
        std::fs::create_dir_all(&dir).unwrap();
        (Repository::open(&dir.join("db")).unwrap(), dir)
    }
    fn open(r: &mut Repository, f: &Automation, key: &str, at: i64) -> TrackedItem {
        open_tracked(r, "acct", "personal", f, key, at, "m1")
            .unwrap()
            .unwrap()
    }

    #[test]
    fn second_match_same_conversation_updates_item() {
        let (mut r, dir) = repo();
        let f = flow("f1", "Budget");
        let mut it = open(&mut r, &f, "k1", 100);
        assert_eq!(
            (
                it.stage_id.as_str(),
                it.opened_at,
                it.last_source_id.as_str()
            ),
            ("n", 100, "m1")
        );
        assert!(
            open_tracked(&mut r, "acct", "personal", &f, "k1", 200, "m2")
                .unwrap()
                .is_none()
        );
        let mut ms = vec![msg("m2", "me@y.test", "on it", 200, true)];
        assert!(apply_messages(&mut it, &f, &mut ms, &[], &MoveTo::new()));
        save_tracked(&mut r, "acct", "personal", &it).unwrap();
        let all = list_tracked(&r, "acct", "personal");
        assert_eq!(all.len(), 1);
        assert_eq!(
            (all[0].stage_id.as_str(), all[0].last_source_id.as_str()),
            ("w", "m2")
        );
        assert!(list_tracked(&r, "other", "personal").is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn owned_conversation_ignores_second_flow() {
        let (mut r, dir) = repo();
        open(&mut r, &flow("f1", "Budget"), "k1", 100);
        let other = flow("f2", "Other");
        assert!(
            open_tracked(&mut r, "acct", "personal", &other, "k1", 150, "m9")
                .unwrap()
                .is_none()
        );
        assert_eq!(
            tracked_owner(&r, "acct", "personal", "k1")
                .unwrap()
                .as_deref(),
            Some("f1")
        );
        assert_eq!(tracked_owner(&r, "acct", "personal", "zz").unwrap(), None);
        assert_eq!(tracked_owner(&r, "acct", "elsewhere", "k1").unwrap(), None);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn tracked_owner_read_error_is_an_error_not_untracked() {
        let (r, dir) = repo();
        // Deeply nested JSON passes SQLite's check but fails to decode: a read error.
        let deep = format!("{}{}", "[".repeat(160), "]".repeat(160));
        r.db_for_tests()
            .execute(
                "INSERT INTO records(id,kind,connection_id,workspace_id,source,revision,updated_at,body) VALUES('k1',?1,'acct','personal','tracked','v1',1,?2)",
                rusqlite::params![KIND, deep],
            )
            .unwrap();
        assert!(tracked_owner(&r, "acct", "personal", "k1").is_err());
        assert_eq!(tracked_owner(&r, "acct", "personal", "zz").unwrap(), None);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn same_round_tie_goes_to_name_then_id() {
        let (mut r, dir) = repo();
        let b = flow("f2", "beta");
        let a = flow("f9", "Alpha");
        let it = open_tracked_among(&mut r, "acct", "personal", &[&b, &a], "k1", 100, "m1")
            .unwrap()
            .unwrap();
        assert_eq!(it.automation_id, "f9");
        let x = flow("f3", "same");
        let y = flow("f1", "SAME");
        let it = open_tracked_among(&mut r, "acct", "personal", &[&x, &y], "k2", 100, "m1")
            .unwrap()
            .unwrap();
        assert_eq!(it.automation_id, "f1");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn readded_old_message_no_move() {
        let f = flow("f1", "Budget");
        let mut it = TrackedItem {
            stage_id: "n".into(),
            last_message_at: 100,
            last_source_id: "m1".into(),
            ..TrackedItem::default()
        };
        let before = it.clone();
        let mut ms = vec![
            msg("old", "me@y.test", "earlier", 50, true),
            msg("m1", "me@y.test", "same id", 100, true),
        ];
        assert!(!apply_messages(&mut it, &f, &mut ms, &[], &MoveTo::new()));
        assert_eq!(it, before);
    }

    #[test]
    fn round_applied_twice_no_move() {
        let f = flow("f1", "Budget");
        let mut it = TrackedItem {
            stage_id: "n".into(),
            last_message_at: 100,
            last_source_id: "m1".into(),
            ..TrackedItem::default()
        };
        let round = || {
            vec![
                msg("m3", "x@y.test", "hello again", 300, false),
                msg("m2", "me@y.test", "reply", 200, true),
            ]
        };
        assert!(apply_messages(
            &mut it,
            &f,
            &mut round(),
            &[],
            &MoveTo::new()
        ));
        let after = it.clone();
        assert_eq!(
            (after.stage_id.as_str(), after.last_source_id.as_str()),
            ("n", "m3")
        );
        assert!(!apply_messages(
            &mut it,
            &f,
            &mut round(),
            &[],
            &MoveTo::new()
        ));
        assert_eq!(it, after);
    }

    #[test]
    fn manual_stage_holds_through_ack() {
        let f = flow("f1", "Budget");
        let mut it = TrackedItem {
            stage_id: "n".into(),
            manual_stage_id: Some("d".into()),
            manual_at: Some(150),
            last_message_at: 100,
            last_source_id: "m1".into(),
            ..TrackedItem::default()
        };
        let mut ms = vec![msg("m2", "x@y.test", "thanks!", 200, false)];
        apply_messages(&mut it, &f, &mut ms, &[], &MoveTo::new());
        assert_eq!(it.manual_stage_id.as_deref(), Some("d"));
        assert_eq!(it.last_message_at, 200);
        let mut ms = vec![msg(
            "m3",
            "x@y.test",
            "one more question for you",
            300,
            false,
        )];
        apply_messages(&mut it, &f, &mut ms, &[], &MoveTo::new());
        assert_eq!(it.manual_stage_id, None);
        assert_eq!(it.stage_id, "n");
    }

    #[test]
    fn stage_since_unchanged_within_kind() {
        let f = flow("f1", "Budget");
        let mut it = TrackedItem {
            stage_id: "n".into(),
            stage_since: 100,
            last_message_at: 100,
            last_source_id: "m1".into(),
            ..TrackedItem::default()
        };
        apply_messages(
            &mut it,
            &f,
            &mut [msg("m2", "me@y.test", "reply", 200, true)],
            &[],
            &MoveTo::new(),
        );
        assert_eq!((it.stage_id.as_str(), it.stage_since), ("w", 200));
        // a second waiting stage target is the same kind: since stays
        let mut f2 = f.clone();
        f2.track.as_mut().unwrap().on_my_reply = Some("w2".into());
        apply_messages(
            &mut it,
            &f2,
            &mut [msg("m3", "me@y.test", "again", 300, true)],
            &[],
            &MoveTo::new(),
        );
        assert_eq!((it.stage_id.as_str(), it.stage_since), ("w2", 200));
        // an acknowledgement leaves stage and since alone
        apply_messages(
            &mut it,
            &f,
            &mut [msg("m4", "x@y.test", "ok", 400, false)],
            &[],
            &MoveTo::new(),
        );
        assert_eq!((it.stage_id.as_str(), it.stage_since), ("w2", 200));
        apply_messages(
            &mut it,
            &f,
            &mut [msg("m5", "x@y.test", "but what about this", 500, false)],
            &[],
            &MoveTo::new(),
        );
        assert_eq!((it.stage_id.as_str(), it.stage_since), ("n", 500));
    }

    #[test]
    fn closing_phrase_sets_done_at_and_their_reply_clears_it() {
        let f = flow("f1", "Budget");
        let mut it = TrackedItem {
            stage_id: "n".into(),
            last_message_at: 100,
            last_source_id: "m1".into(),
            ..TrackedItem::default()
        };
        apply_messages(
            &mut it,
            &f,
            &mut [msg("m2", "me@y.test", "budget set, all good", 200, true)],
            &[],
            &MoveTo::new(),
        );
        assert_eq!((it.stage_id.as_str(), it.done_at), ("d", Some(200)));
        apply_messages(
            &mut it,
            &f,
            &mut [msg("m3", "me@y.test", "budget set indeed", 250, true)],
            &[],
            &MoveTo::new(),
        );
        assert_eq!(it.done_at, Some(200));
        apply_messages(
            &mut it,
            &f,
            &mut [msg("m4", "x@y.test", "wait, a new request", 300, false)],
            &[],
            &MoveTo::new(),
        );
        assert_eq!((it.stage_id.as_str(), it.done_at), ("n", None));
    }

    #[test]
    fn hidden_when_flow_off_done_8d_or_quiet_30d() {
        let f = flow("f1", "Budget");
        let now = 100 * DAY;
        let open = TrackedItem {
            stage_id: "n".into(),
            last_message_at: now - DAY,
            ..TrackedItem::default()
        };
        let c = current_stage(&open, Some(&f), now);
        assert_eq!(
            (c.stage_id.as_str(), c.kind, c.hidden, c.quiet),
            ("n", StageKind::NeedsUs, false, false)
        );
        let mut off = f.clone();
        off.enabled = false;
        assert!(current_stage(&open, Some(&off), now).hidden);
        assert!(current_stage(&open, None, now).hidden);
        let quiet = TrackedItem {
            last_message_at: now - 31 * DAY,
            ..open.clone()
        };
        let c = current_stage(&quiet, Some(&f), now);
        assert!((c.hidden, c.quiet) == (true, true));
        let done = |days: i64| TrackedItem {
            stage_id: "d".into(),
            done_at: Some(now - days * DAY),
            last_message_at: now - days * DAY,
            ..TrackedItem::default()
        };
        assert!(!current_stage(&done(6), Some(&f), now).hidden);
        let c = current_stage(&done(8), Some(&f), now);
        assert!(c.hidden && !c.quiet);
        // a manual stage wins over the flow's stage
        let manual = TrackedItem {
            manual_stage_id: Some("w".into()),
            ..open.clone()
        };
        let c = current_stage(&manual, Some(&f), now);
        assert_eq!((c.stage_id.as_str(), c.kind), ("w", StageKind::Waiting));
        // the stored record keeps the spec shape
        let v = serde_json::to_value(&open).unwrap();
        assert_eq!(v["stageId"], json!("n"));
    }

    // ---- the clock start and the deadline reader ----
    const T0: i64 = 1_797_847_200; // Monday 10:00 UTC

    fn needs_us_item(since: i64) -> TrackedItem {
        TrackedItem {
            stage_id: "n".into(),
            stage_since: since,
            needs_us_since: Some(since),
            last_message_at: since,
            last_source_id: "m1".into(),
            ..TrackedItem::default()
        }
    }
    fn limited(f: &mut Automation) {
        f.track.as_mut().unwrap().limit_mins = Some(60);
    }

    #[test]
    fn follow_up_does_not_move_clock() {
        let f = flow("f1", "Budget");
        let mut it = needs_us_item(T0);
        apply_messages(
            &mut it,
            &f,
            &mut [msg("m2", "x@y.test", "any news on this?", T0 + 600, false)],
            &[],
            &MoveTo::new(),
        );
        assert_eq!(it.needs_us_since, Some(T0));
        assert_eq!(clock_start(&it, Some(&f), T0 + 700), Some(T0));
    }

    #[test]
    fn manual_move_into_needs_us_starts_clock_now() {
        let f = flow("f1", "Budget");
        let mut it = TrackedItem {
            stage_id: "w".into(),
            stage_since: T0 - 5000,
            last_message_at: T0 - 5000,
            ..TrackedItem::default()
        };
        assert!(set_manual(&mut it, &f, "n", T0));
        assert_eq!(it.needs_us_since, Some(T0));
        // moving between non-needs-us stages writes nothing
        let mut it2 = TrackedItem {
            stage_id: "w".into(),
            ..TrackedItem::default()
        };
        assert!(set_manual(&mut it2, &f, "d", T0));
        assert_eq!(it2.needs_us_since, None);
    }

    #[test]
    fn manual_done_then_their_message_starts_clock_at_message() {
        let mut f = flow("f1", "Budget");
        limited(&mut f);
        let mut it = needs_us_item(T0);
        assert!(set_manual(&mut it, &f, "d", T0 + 100));
        apply_messages(
            &mut it,
            &f,
            &mut [msg(
                "m2",
                "x@y.test",
                "one more question for you",
                T0 + 300,
                false,
            )],
            &[],
            &MoveTo::new(),
        );
        assert_eq!(it.needs_us_since, Some(T0 + 300));
        let ws = WorkingHours::default();
        let (start, d) = tracked_deadline(&it, Some(&f), &ws, chrono_tz::UTC, T0 + 400).unwrap();
        assert_eq!(start, T0 + 300);
        assert!(d.due_at > T0 + 400);
    }

    #[test]
    fn undo_inbox_done_keeps_clock() {
        let f = flow("f1", "Budget");
        let mut it = needs_us_item(T0);
        assert!(set_manual_first(&mut it, &f, StageKind::Done, T0 + 100));
        assert!(undo_manual_done(&mut it, &f, T0 + 200));
        assert_eq!(it.needs_us_since, Some(T0));
        assert_eq!(clock_start(&it, Some(&f), T0 + 300), Some(T0));
    }

    #[test]
    fn absent_field_falls_back_to_stage_since() {
        let f = flow("f1", "Budget");
        let it = TrackedItem {
            stage_id: "n".into(),
            stage_since: T0,
            last_message_at: T0,
            ..TrackedItem::default()
        };
        assert_eq!(clock_start(&it, Some(&f), T0 + 10), Some(T0));
        // an old stored item neither gains the field nor loses bytes
        let v = serde_json::to_value(&it).unwrap();
        assert!(v.get("needsUsSince").is_none());
        let back: TrackedItem = serde_json::from_value(v).unwrap();
        assert_eq!(back, it);
    }

    #[test]
    fn waiting_or_hidden_has_no_deadline() {
        let mut f = flow("f1", "Budget");
        limited(&mut f);
        let ws = WorkingHours::default();
        let z = chrono_tz::UTC;
        let mut it = needs_us_item(T0);
        assert!(tracked_deadline(&it, Some(&f), &ws, z, T0 + 10).is_some());
        // waiting
        it.stage_id = "w".into();
        assert_eq!(clock_start(&it, Some(&f), T0 + 10), None);
        assert!(tracked_deadline(&it, Some(&f), &ws, z, T0 + 10).is_none());
        // hidden: quiet for over 30 days
        let it = needs_us_item(T0);
        assert!(tracked_deadline(&it, Some(&f), &ws, z, T0 + QUIET_SECS + 10).is_none());
        // flow off, or missing
        let mut off = f.clone();
        off.enabled = false;
        assert!(tracked_deadline(&it, Some(&off), &ws, z, T0 + 10).is_none());
        assert!(tracked_deadline(&it, None, &ws, z, T0 + 10).is_none());
        // no limit on the flow
        let none = flow("f2", "Plain");
        assert!(tracked_deadline(&it, Some(&none), &ws, z, T0 + 10).is_none());
    }

    // ---- mentions count at once ----
    fn mention_track() -> Track {
        Track {
            mentions_at_once: true,
            ..track()
        }
    }
    fn with_mention(mut m: MessageIn) -> MessageIn {
        m.mentions_me = true;
        m
    }

    /// AC22: in a channel our own "Done" answers; "ok" only promises to look, and a client's
    /// "Done" answers nothing.
    #[test]
    fn our_done_in_a_channel_answers() {
        let t = Track {
            our_side: vec![Person {
                name: "Olga".into(),
                user_id: Some("u-ours".into()),
                address: None,
            }],
            ..track()
        };
        let sort = |text: &str, user: &str, is_channel: bool| {
            let m = MessageIn {
                is_channel,
                is_mine: user == "me",
                from_id: Some(user.into()),
                channel: "chat".into(),
                ..mail("", text, 200)
            };
            classify(&item(), &t, &m, &own_text(&m), &[])
        };
        for text in ["Done", "done!", "Yes, done 👍"] {
            assert_eq!(sort(text, "u-ours", true), Event::OurSide, "{text}");
        }
        assert_eq!(sort("ok", "u-ours", true), Event::Ack);
        assert_eq!(
            sort("Done", "u-ours", false),
            Event::Ack,
            "a chat is as before"
        );
        assert_eq!(sort("Done", "me", true), Event::Mine);
        assert_eq!(sort("Done", "u-client", true), Event::Ack);
    }

    #[test]
    fn our_side_mention_needs_us() {
        let ours = with_mention(mail("ann@corp.test", "can you look at this", 200));
        assert_eq!(
            classify(&item(), &mention_track(), &ours, &own_text(&ours), &[]),
            Event::Mention
        );
        // Off: our side is still our side (done).
        assert_eq!(run(&track(), &ours), Event::OurSide);
        // Through the aliases rather than the at-mention flag.
        let by_name = MessageIn {
            mention_text: "Taylor, can you look".into(),
            ..mail("ann@corp.test", "Taylor, can you look", 200)
        };
        assert_eq!(
            classify(
                &item(),
                &mention_track(),
                &by_name,
                &own_text(&by_name),
                &["Taylor".to_string()]
            ),
            Event::Mention
        );
        // The stage it lands in is the first needs-us stage.
        assert_eq!(mention_track().target(Event::Mention, None).id, "n");
    }

    #[test]
    fn ack_with_mention_is_ack() {
        let m = with_mention(mail("x@y.test", "thanks!", 200));
        assert_eq!(
            classify(&item(), &mention_track(), &m, &own_text(&m), &[]),
            Event::Ack
        );
    }

    #[test]
    fn closing_and_mine_win_over_a_mention() {
        let t = mention_track();
        let mine = MessageIn {
            is_mine: true,
            mentions_me: true,
            ..mail("me@y.test", "Looking into it", 200)
        };
        assert_eq!(
            classify(&item(), &t, &mine, &own_text(&mine), &[]),
            Event::Mine
        );
        let closing = MessageIn {
            is_mine: true,
            mentions_me: true,
            ..mail("me@y.test", "the budget set is final", 200)
        };
        assert_eq!(
            classify(&item(), &t, &closing, &own_text(&closing), &[]),
            Event::Closing
        );
    }

    #[test]
    fn mention_already_needs_us_keeps_clock() {
        let mut f = flow("f1", "Budget");
        f.track.as_mut().unwrap().mentions_at_once = true;
        let mut it = needs_us_item(T0);
        it.last_message_at = T0;
        it.last_source_id = "m1".into();
        assert!(apply_messages(
            &mut it,
            &f,
            &mut [with_mention(msg(
                "m2",
                "x@y.test",
                "ping @me",
                T0 + 100,
                false
            ))],
            &[],
            &MoveTo::new()
        ));
        assert_eq!(it.stage_id, "n");
        assert_eq!(it.needs_us_since, Some(T0));
        // From done, an our-side mention restarts the clock at the message.
        let mut done = needs_us_item(T0);
        done.stage_id = "d".into();
        done.needs_us_since = None;
        done.last_message_at = T0;
        done.last_source_id = "m1".into();
        apply_messages(
            &mut done,
            &f,
            &mut [with_mention(msg(
                "m3",
                "ann@corp.test",
                "look",
                T0 + 200,
                false,
            ))],
            &[],
            &MoveTo::new(),
        );
        assert_eq!(
            (done.stage_id.as_str(), done.needs_us_since),
            ("n", Some(T0 + 200))
        );
    }

    #[test]
    fn switch_off_unchanged() {
        let f = flow("f1", "Budget");
        let mut it = needs_us_item(T0);
        it.last_message_at = T0;
        it.last_source_id = "m1".into();
        apply_messages(
            &mut it,
            &f,
            &mut [with_mention(msg(
                "m2",
                "ann@corp.test",
                "look",
                T0 + 100,
                false,
            ))],
            &[],
            &MoveTo::new(),
        );
        assert_eq!(
            it.stage_id, "d",
            "an our-side mention is a reply with the switch off"
        );
        let v = serde_json::to_value(&f.track).unwrap();
        assert!(v.get("mentionsAtOnce").is_none());
    }

    #[test]
    fn target_uses_override_only_for_my_reply() {
        let f = flow("f1", "Budget");
        let t = f.track.as_ref().unwrap();
        assert_eq!(t.target(Event::Mine, None).id, "w");
        assert_eq!(t.target(Event::Mine, Some("w2")).id, "w2");
        // Every other event keeps its own rule; an unknown stage falls back to the rule.
        assert_eq!(t.target(Event::Theirs, Some("w2")).id, "n");
        assert_eq!(t.target(Event::Closing, Some("w2")).id, "d");
        assert_eq!(t.target(Event::OurSide, Some("w2")).id, "d");
        assert_eq!(t.target(Event::Mine, Some("gone")).id, "w");
    }

    #[test]
    fn move_to_applies_to_first_own_message_at_or_after_stamp() {
        let f = flow("f1", "Budget");
        let mut it = TrackedItem {
            conversation_key: "k1".into(),
            ..item()
        };
        let move_to: std::collections::HashMap<String, (String, i64)> =
            [("k1".to_string(), ("w2".to_string(), 300))].into();
        let mut ms = vec![
            msg("m-before", "me@y.test", "on it", 250, true),
            msg("m-reply", "me@y.test", "approved", 300, true),
        ];
        apply_messages(&mut it, &f, &mut ms, &[], &move_to);
        assert_eq!(it.stage_id, "w2");
        // Only the first: a later own message follows `onMyReply` again.
        let mut later = vec![msg("m-later", "me@y.test", "one more thing", 400, true)];
        apply_messages(&mut it, &f, &mut later, &[], &move_to);
        assert_eq!(it.stage_id, "w");
    }

    #[test]
    fn mention_needs_us_whatever_on_their_reply() {
        let t = Track {
            on_their_reply: Some("d".into()),
            ..mention_track()
        };
        assert_eq!(t.target(Event::Theirs, None).id, "d");
        assert_eq!(t.target(Event::Mention, None).id, "n");
    }

    #[test]
    fn reconcile_keeps_legacy_done_without_done_at() {
        let (mut r, dir) = repo();
        let f = flow("f1", "Budget");
        // Stored done before doneAt existed: the save leaves it as it was.
        let legacy = TrackedItem {
            automation_id: "f1".into(),
            conversation_key: "k1".into(),
            stage_id: "d".into(),
            stage_since: T0 - 5000,
            ..TrackedItem::default()
        };
        save_tracked(&mut r, "acct", "personal", &legacy).unwrap();
        reconcile_for_flow(&mut r, &f, f.track.as_ref(), T0).unwrap();
        let all = list_tracked(&r, "acct", "personal");
        assert_eq!(
            all[0].done_at, None,
            "a done from before the edit keeps its age"
        );
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn reconcile_onto_needs_us_restarts_clock() {
        let (mut r, dir) = repo();
        let f = flow("f1", "Budget");
        let it = TrackedItem {
            automation_id: "f1".into(),
            conversation_key: "k1".into(),
            stage_id: "gone".into(),
            ..needs_us_item(T0 - 5000)
        };
        save_tracked(&mut r, "acct", "personal", &it).unwrap();
        reconcile_for_flow(&mut r, &f, f.track.as_ref(), T0).unwrap();
        let all = list_tracked(&r, "acct", "personal");
        assert_eq!(
            (all[0].stage_id.as_str(), all[0].needs_us_since),
            ("n", Some(T0))
        );
        std::fs::remove_dir_all(dir).ok();
    }

    // ---- the linked task on entering done ----

    fn link_task(r: &mut Repository, id: &str, key: &str, flow_id: &str, status: &str) {
        let body = json!({"id": id, "text": "Approve: Q3 budget", "status": status,
            "conversationKey": key, "automationId": flow_id});
        tasks::task_save(r, "personal", &body, 100).unwrap();
    }
    fn task_status(r: &Repository, id: &str) -> String {
        let t = r
            .local_records("personal", tasks::KIND)
            .unwrap()
            .into_iter()
            .find(|t| t.id == id)
            .unwrap();
        tasks::status_of(&t.data).to_string()
    }

    #[test]
    fn stage_change_out_of_done_never_reopens_task() {
        let (mut r, dir) = repo();
        let f = flow("f1", "Budget");
        let mut it = open(&mut r, &f, "k1", 100);
        link_task(&mut r, "t1", "k1", "f1", "todo");
        link_task(&mut r, "other-flow", "k1", "f2", "todo");
        it.stage_id = "d".into();
        save_tracked_completing(&mut r, "acct", "personal", &it, Some(&f)).unwrap();
        assert_eq!(task_status(&r, "t1"), "done");
        assert_eq!(task_status(&r, "other-flow"), "todo", "another flow's task");
        // Reopened by hand while the item stays done: saving it again in done changes nothing.
        tasks::task_save(
            &mut r,
            "personal",
            &json!({"id": "t1", "status": "todo"}),
            200,
        )
        .unwrap();
        it.last_message_at = 300;
        save_tracked_completing(&mut r, "acct", "personal", &it, Some(&f)).unwrap();
        assert_eq!(task_status(&r, "t1"), "todo", "not entering done");
        // Out of done and back to waiting never reopens a done task.
        tasks::task_save(
            &mut r,
            "personal",
            &json!({"id": "t1", "status": "done"}),
            400,
        )
        .unwrap();
        it.stage_id = "n".into();
        save_tracked_completing(&mut r, "acct", "personal", &it, Some(&f)).unwrap();
        it.stage_id = "w".into();
        save_tracked_completing(&mut r, "acct", "personal", &it, Some(&f)).unwrap();
        assert_eq!(task_status(&r, "t1"), "done");
        // A dismissed task stays dismissed when its item enters done.
        let mut other = open(&mut r, &f, "k2", 100);
        link_task(&mut r, "t2", "k2", "f1", "dismissed");
        other.stage_id = "d".into();
        save_tracked_completing(&mut r, "acct", "personal", &other, Some(&f)).unwrap();
        assert_eq!(task_status(&r, "t2"), "dismissed");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn completing_task_by_hand_leaves_stage() {
        let (mut r, dir) = repo();
        let f = flow("f1", "Budget");
        let before = open(&mut r, &f, "k1", 100);
        link_task(&mut r, "t1", "k1", "f1", "todo");
        tasks::task_save(
            &mut r,
            "personal",
            &json!({"id": "t1", "status": "done"}),
            200,
        )
        .unwrap();
        assert_eq!(task_status(&r, "t1"), "done");
        assert_eq!(list_tracked(&r, "acct", "personal"), vec![before]);
        std::fs::remove_dir_all(dir).ok();
    }

    fn cached(id: &str, conv: &str, at: i64, mine: bool, text: &str) -> Record {
        Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "mail:inbox".into(),
            revision: "v1".into(),
            updated_at: at,
            data: json!({"channel": "mail", "conversationId": conv, "title": "Q3 budget",
                "from": if mine { "Me" } else { "Pat" },
                "fromAddress": if mine { "me@y.test" } else { "pat@x.test" },
                "to": [], "isMine": mine, "at": at, "text": text}),
        }
    }

    #[test]
    fn late_open_replays_newer_cached_messages_to_current_stage() {
        let (mut r, dir) = repo();
        for rec in [
            cached("m0", "c1", 50, true, "earlier note"),
            cached("m1", "c1", 100, false, "Please set the budget?"),
            cached("m2", "c1", 200, true, "On it, will check"),
            cached("x9", "c2", 300, false, "Other thread"),
        ] {
            r.put_record(&rec).unwrap();
        }
        let source =
            MessageIn::from_record(&r.record("message", "m1", Some("acct"), None).unwrap());
        let f = flow("f1", "Budget");
        let it = open_tracked_replaying(
            &mut r,
            "acct",
            "personal",
            &[&f],
            &source,
            &[],
            &MoveTo::new(),
        )
        .unwrap()
        .unwrap();
        // My later reply moved the item on: it opens waiting, not needing us.
        assert_eq!(
            (
                it.stage_id.as_str(),
                it.last_source_id.as_str(),
                it.last_message_at
            ),
            ("w", "m2", 200)
        );
        assert_eq!(
            (it.opened_at, it.title.as_str(), it.channel.as_str()),
            (100, "Q3 budget", "mail")
        );
        assert_eq!(it.needs_us_since, Some(100));
        assert_eq!(list_tracked(&r, "acct", "personal"), vec![it.clone()]);
        // Owned already: a second flow opens nothing and nothing changes.
        let other = flow("f2", "Other");
        assert!(open_tracked_replaying(
            &mut r,
            "acct",
            "personal",
            &[&other],
            &source,
            &[],
            &MoveTo::new()
        )
        .unwrap()
        .is_none());
        assert_eq!(list_tracked(&r, "acct", "personal"), vec![it]);
        std::fs::remove_dir_all(dir).ok();
    }
}
