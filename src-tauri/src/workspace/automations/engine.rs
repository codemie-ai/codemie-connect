//! Engine glue: persistence, the job queue and the operations. The decisions are in `rules`.
use super::rules::*;
use super::run::SETTLE_SECS;
use super::tracked::{self, hours_in_effect, tracked_deadline, StageKind, TrackedItem};
use crate::workspace::models::*;
use crate::workspace::{
    graph, inbox, new_job, prompts, quiet_or_focus,
    repository::{record_selected, source_available, source_permitted, Repository},
    twin::{
        digest::bump_send_revision,
        engine::{build_me_aliases, load_autopilot_settings},
    },
    working_hours::sendable,
    workspace_id_active, Core, MAX_WIDGETS,
};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

pub(super) const PERSONAL: &str = "personal";
const STATE_ID: &str = "state";
const MAX_AUTOMATIONS: usize = 50;
/// How often the background loop looks at schedules and ended meetings, in loop ticks (1 s).
pub const ROUND_TICKS: u64 = 15;

/// When this launch of Connect began; schedule times before it were missed while it was closed.
static STARTED_AT: OnceLock<i64> = OnceLock::new();
/// One writer of the `automation_state` record at a time (the loop and the sync job).
pub(super) static STATE_LOCK: Mutex<()> = Mutex::new(());

/// Every workflow, each switched off while Workflows are (`Repository::workflows_on`).
pub(super) fn load_automations(r: &Repository) -> Result<Vec<(Record, Automation)>> {
    let on = r.workflows_on();
    Ok(r.local_records(PERSONAL, "automation")?
        .into_iter()
        .filter_map(|rec| {
            let mut a: Automation = serde_json::from_value(rec.data.clone()).ok()?;
            a.id = rec.id.clone();
            a.enabled &= on;
            Some((rec, a))
        })
        .collect())
}

/// The tracking pass of a sync round (spec Approach 6.1): every new message of a tracked
/// conversation moves its item, in `(at, id)` order, whether or not it passes the trigger's
/// filters; a conversation no flow owns is opened by the first message a tracking flow's
/// trigger takes (ties: name, then id). Outside the cooldown, the hourly cap and Claude.
/// A mail is classified on its own text when it was read (`Core::read_tracked_mail_texts`), else
/// on its preview. Returns the conversations a tracking flow starts no run for: tracked ones whose
/// new messages were all acknowledgements (spec Approach 3), and those that opened nothing.
fn track_round(
    r: &mut Repository,
    conn: &str,
    flows: &[Automation],
    batch: &EventBatch<'_>,
) -> Result<HashSet<String>> {
    let mut acks = HashSet::new();
    // One read of the runs per round: no conversation loads its own (spec, AR-1).
    let move_to = super::approval::ApprovalIndex::load(r, PERSONAL)?.move_to(flows);
    let mut items: std::collections::HashMap<String, TrackedItem> =
        tracked::list_tracked(r, conn, PERSONAL)
            .into_iter()
            .map(|i| (i.conversation_key.clone(), i))
            .collect();
    let openers: Vec<&Automation> = flows
        .iter()
        .filter(|a| a.enabled && a.track.is_some())
        .collect();
    let mut by_conversation: std::collections::BTreeMap<String, Vec<MessageIn>> =
        std::collections::BTreeMap::new();
    for m in batch.new_messages {
        let key = if m.conversation.is_empty() {
            m.id.clone()
        } else {
            m.conversation.clone()
        };
        let m = tracked::with_stored_text(r, conn, m.clone());
        by_conversation.entry(key).or_default().push(m);
    }
    for (key, mut msgs) in by_conversation {
        msgs.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        let (mut item, opened) = match items.remove(&key) {
            Some(i) => {
                // A released message already moved this item when it was new.
                msgs.retain(|m| !batch.is_released(&m.id));
                if msgs.is_empty() {
                    continue;
                }
                let fresh: Vec<&MessageIn> = msgs
                    .iter()
                    .filter(|m| m.at >= i.last_message_at && m.id != i.last_source_id)
                    .collect();
                if !fresh.is_empty() && fresh.iter().all(|m| tracked::asks_nothing(m)) {
                    acks.insert(key.clone());
                }
                (i, false)
            }
            None => {
                let Some((m, matched)) = tracked::opener(&openers, batch, &msgs) else {
                    // Nothing here needs us (our own thread, say), so no run either.
                    acks.insert(key);
                    continue;
                };
                // A judgment released the message after later ones arrived: the late open
                // replays them, so the item opens at its current stage (and is saved).
                if batch.is_released(&m.id) {
                    let Some(i) = tracked::open_tracked_replaying(
                        r,
                        conn,
                        PERSONAL,
                        &matched,
                        m,
                        batch.me_aliases,
                        &move_to,
                    )?
                    else {
                        continue;
                    };
                    (i, false)
                } else {
                    let Some(mut i) = tracked::open_tracked_among(
                        r, conn, PERSONAL, &matched, &key, m.at, &m.id,
                    )?
                    else {
                        continue;
                    };
                    i.title = m.title.clone();
                    i.channel = m.channel.clone();
                    (i, true)
                }
            }
        };
        // A deleted owner's items go with it (`automation_op`); until then nothing moves them.
        let Some(flow) = flows.iter().find(|f| f.id == item.automation_id) else {
            continue;
        };
        let moved = tracked::apply_messages(&mut item, flow, &mut msgs, batch.me_aliases, &move_to);
        if tracked::keep_aside(&mut item, flow) || moved || opened {
            tracked::save_tracked_completing(r, conn, PERSONAL, &item, Some(flow))?;
        }
    }
    Ok(acks)
}

/// The conversations whose tracked item is not in a needs-us stage now: a tracking flow starts
/// no run for them (`EventBatch::skip_conversations`).
fn tracked_skip(r: &Repository, conn: &str, now: i64) -> Result<HashSet<String>> {
    let items = tracked::list_tracked(r, conn, PERSONAL);
    if items.is_empty() {
        return Ok(HashSet::new());
    }
    let flows = load_automations(r)?;
    Ok(items
        .into_iter()
        .filter(|i| {
            let flow = flows
                .iter()
                .map(|(_, a)| a)
                .find(|a| a.id == i.automation_id);
            tracked::current_stage(i, flow, now).kind != StageKind::NeedsUs
        })
        .map(|i| i.conversation_key)
        .collect())
}

/// Deletes the items done for longer than [`tracked::DONE_KEEP_SECS`] (from
/// [`tracked::done_since`]); every sync round. An item that holds the "Set without your
/// approval" flag stays until the user clears it.
fn delete_old_done(r: &mut Repository, conn: &str, now: i64) -> Result<()> {
    let items = tracked::list_tracked(r, conn, PERSONAL);
    if items.is_empty() {
        return Ok(());
    }
    let flows = load_automations(r)?;
    let mut index = None;
    for i in items {
        let flow = flows
            .iter()
            .map(|(_, a)| a)
            .find(|a| a.id == i.automation_id);
        let done = tracked::current_stage(&i, flow, now).kind == StageKind::Done;
        if !done || now - tracked::done_since(&i) <= tracked::DONE_KEEP_SECS {
            continue;
        }
        if let Some(f) = flow {
            // Read once, and only when an old done item is there to check.
            if index.is_none() {
                index = Some(super::approval::ApprovalIndex::load(r, PERSONAL)?);
            }
            let approved = index.as_ref().map_or(&[][..], |x| {
                x.approved_request_sends(&i.automation_id, &i.conversation_key)
            });
            if super::approval::unapproved(&i, f, approved, now) {
                continue;
            }
        }
        r.delete_record("tracked_item", &i.conversation_key, conn, PERSONAL)?;
    }
    Ok(())
}

pub(super) fn load_state(r: &Repository, jobs: &[Job]) -> State {
    let mut state = r
        .record("automation_state", STATE_ID, None, Some(PERSONAL))
        .ok()
        .and_then(|rec| serde_json::from_value::<State>(rec.data).ok())
        .unwrap_or_default();
    state.in_progress = jobs
        .iter()
        .filter(|j| j.kind == "automation_run" && matches!(j.state.as_str(), "queued" | "running"))
        .filter_map(|j| j.payload["automationId"].as_str().map(String::from))
        .collect();
    state
}

/// The flow's current meaning version, which a `Meaning` pending entry must carry.
fn current_meaning_version(a: &Automation) -> Option<String> {
    super::meaning::current_version(a)
}

/// The stored automation state, for tests outside this module.
#[cfg(test)]
pub(super) fn stored_state_for_tests(core: &Core) -> State {
    let r = core.repo().unwrap();
    let jobs = r.jobs().unwrap();
    load_state(&r, &jobs)
}

/// Writes the state without a revision bump: it is bookkeeping, not something a view shows.
pub(super) fn save_state(r: &mut Repository, state: &State) -> Result<()> {
    r.put_record_unversioned(&Record {
        id: STATE_ID.into(),
        kind: "automation_state".into(),
        connection_id: None,
        workspace_id: Some(PERSONAL.into()),
        source: "local".into(),
        revision: id(),
        updated_at: now(),
        data: serde_json::to_value(state)
            .map_err(|_| WorkspaceError::new("storage", "Automation state could not be saved."))?,
    })
}

fn event_name(a: &Automation) -> Value {
    match &a.trigger {
        Trigger::Event { event, .. } => serde_json::to_value(event).unwrap_or(Value::Null),
        Trigger::Schedule { .. } | Trigger::Manual => Value::Null,
    }
}

/// Queues one run. The execution key makes a second enqueue of the same run a no-op.
///
/// An event run of a workflow with an `auto_confident` outcome is due `SETTLE_SECS` after the
/// trigger arrived (`arrived`, [`arrived_at`]), so a follow-up can land first (Stage 6 then holds
/// the send), and never before now; any other run is due now. Nothing waits in the run.
fn enqueue_run(
    r: &mut Repository,
    a: &Automation,
    key: String,
    trigger: Value,
    arrived: Option<i64>,
) -> Result<String> {
    let policy = r.policy(Some(PERSONAL), None)?;
    let may_send_alone = a.outcomes.iter().any(|o| o.send_mode == "auto_confident");
    let due = match arrived {
        Some(t) if may_send_alone => (t + i64::from(SETTLE_SECS)).max(now()),
        _ => now(),
    };
    let job = new_job(
        "automation_run",
        key,
        Some(PERSONAL.into()),
        None,
        due,
        policy,
        json!({"automationId": a.id, "title": a.name, "trigger": trigger}),
    );
    r.enqueue(&job)?;
    Ok(job.id)
}

/// When the trigger `source` arrived: its message's `at`, or `fallback` (the round's clock) when
/// it is no message of `conn` or says no time.
fn arrived_at(r: &Repository, conn: Option<&str>, source: &str, fallback: i64) -> i64 {
    r.record("message", source, conn, None)
        .ok()
        .and_then(|m| m.data["at"].as_i64())
        .filter(|t| *t > 0)
        .unwrap_or(fallback)
}

/// The user's names for `mentionOrName` triggers and the Track step's `mentionsAtOnce`, as the
/// Twin matches them: Autopilot's name aliases with the account's first and display name. Empty
/// when no automation asks for them.
pub(super) fn me_aliases(
    r: &Repository,
    account: Option<&Connection>,
    automations: &[Automation],
) -> Result<Vec<String>> {
    let wanted = automations.iter().any(|a| {
        matches!(
            a.trigger,
            Trigger::Event {
                mention_or_name: true,
                ..
            }
        ) || a.track.as_ref().is_some_and(|t| t.mentions_at_once)
    });
    match account {
        Some(c) if wanted => Ok(build_me_aliases(c, &load_autopilot_settings(r, PERSONAL)?)),
        _ => Ok(Vec::new()),
    }
}

/// The connected account of the personal workspace, with that workspace.
pub(super) fn personal_account(r: &Repository) -> Result<Option<(Connection, Workspace)>> {
    let Some(c) = r
        .settings()?
        .active_connection
        .and_then(|id| r.connection(&id).ok())
        .filter(|c| c.status == "connected")
    else {
        return Ok(None);
    };
    let w = r.workspace(PERSONAL)?;
    Ok((!w.archived && w.connection_id.as_deref() == Some(&c.id)).then_some((c, w)))
}

/// After `a` was saved over `old` (`None`: it is new): when it tracks channels, is on, and was
/// turned on or changed what it watches or how it tracks, the posts already stored go through it
/// (`tracked::replay_stored`). A flow that matches by meaning waits for Claude's judgment instead.
fn track_stored_posts(r: &mut Repository, a: &Automation, old: Option<&Automation>) -> Result<()> {
    let channels = matches!(
        a.trigger,
        Trigger::Event {
            event: EventKind::ChannelMessage,
            ..
        }
    );
    let same = old.is_some_and(|o| {
        o.enabled && o.trigger == a.trigger && o.track == a.track && o.meaning.is_none()
    });
    if !a.enabled || !channels || a.track.is_none() || a.meaning.is_some() || same {
        return Ok(());
    }
    let Some((c, _)) = personal_account(r)?.filter(|(c, _)| graph::permitted(c, "channels")) else {
        return Ok(());
    };
    let flows = std::slice::from_ref(a);
    let aliases = me_aliases(r, Some(&c), flows)?;
    let batch = EventBatch {
        me_aliases: &aliases,
        ..EventBatch::default()
    };
    let move_to = super::approval::ApprovalIndex::load(r, PERSONAL)?.move_to(flows);
    let since = graph::teams_window_start(r.settings()?.sync_days, now());
    tracked::replay_stored(r, &c.id, PERSONAL, a, &batch, since, &move_to)
}

/// What an operation answers while Workflows are switched off.
pub(in crate::workspace) fn workflows_off() -> WorkspaceError {
    WorkspaceError::new("workflows_off", WORKFLOWS_OFF)
}
pub(super) const WORKFLOWS_OFF: &str = "Workflows are off. Turn them on in Settings › General.";

fn invalid_form() -> WorkspaceError {
    invalid(
        "Some automation fields are missing or have the wrong type. Check the form and try again.",
    )
}

/// Whether `a` has a pattern filter on the message body.
fn reads_body(a: &Automation) -> bool {
    matches!(&a.trigger, Trigger::Event { patterns, .. } if super::patterns::reads_body(patterns))
}

impl Core {
    /// After Workflows were switched on or off in Settings. Off stops the sends under way; on
    /// takes the channel posts stored meanwhile through each workflow that tracks them, as
    /// turning that workflow on does.
    pub(in crate::workspace) fn workflows_switched(&self) -> Result<()> {
        let _folders = self.meeting_lock();
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = self.repo()?;
        bump_send_revision(&mut r, PERSONAL)?;
        for (_, a) in load_automations(&r)? {
            track_stored_posts(&mut r, &a, None)?;
        }
        Ok(())
    }

    /// The background loop's look at schedules and ended meetings.
    pub(in crate::workspace) fn automations_round(&self) -> Result<()> {
        let now = now();
        let started = *STARTED_AT.get_or_init(|| now);
        self.automations_round_at(now, started)
    }

    fn automations_round_at(&self, now: i64, started: i64) -> Result<()> {
        if !workspace_id_active(PERSONAL) {
            return Ok(());
        }
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = self.repo()?;
        let automations: Vec<_> = load_automations(&r)?
            .into_iter()
            .filter(|(_, a)| a.enabled)
            .collect();
        let jobs = r.jobs()?;
        let mut state = load_state(&r, &jobs);
        let before = serde_json::to_value(&state).unwrap_or(Value::Null);
        state.prune_seen_transcripts(now);
        if automations.is_empty() {
            state.prune_fired_sources(&HashSet::new(), now);
            if state.last_meeting_check.is_some() {
                state.last_meeting_check = Some(now);
            }
        } else {
            let settings = r.settings()?;
            let zone = settings.time_zone.clone();
            for (rec, a) in automations
                .iter()
                .filter(|(_, a)| matches!(a.trigger, Trigger::Schedule { .. }))
            {
                let last = state
                    .last_slot
                    .get(&a.id)
                    .copied()
                    .unwrap_or(0)
                    .max(rec.updated_at);
                // One rule for fixed times and intervals (see `due`).
                let kind = match due(a, last, now, &zone, started) {
                    Due::No => continue,
                    Due::Now => "schedule",
                    Due::CatchUp => "catch_up",
                };
                let Some(slot) = latest_slot(a, last, now, &zone) else {
                    continue;
                };
                // Handled either way, so a held-back or catch-up slot is never retried later.
                state.last_slot.insert(a.id.clone(), slot);
                if let Some(reason) = state.refusal(&a.id, false, now) {
                    state.skip(&a.id, &format!("schedule:{slot}"), reason, now);
                    continue;
                }
                enqueue_run(
                    &mut r,
                    a,
                    format!("automation:{}:{slot}", a.id),
                    json!({"kind": kind, "scheduledAt": slot}),
                    None,
                )?;
                state.started(&a.id, now);
            }

            let wants_ended = automations.iter().any(|(_, a)| {
                matches!(
                    a.trigger,
                    Trigger::Event {
                        event: EventKind::MeetingEnded,
                        ..
                    }
                )
            });
            let max_soon_mins = automations
                .iter()
                .filter_map(|(_, a)| match &a.trigger {
                    Trigger::Event {
                        event: EventKind::MeetingSoon,
                        before_mins,
                        ..
                    } => Some(before_mins.unwrap_or(15)),
                    _ => None,
                })
                .max();
            let wants_transcript = automations.iter().any(|(_, a)| {
                matches!(
                    a.trigger,
                    Trigger::Event {
                        event: EventKind::MeetingTranscriptReady,
                        ..
                    }
                )
            });
            let wants_overdue = automations.iter().any(|(_, a)| {
                matches!(
                    a.trigger,
                    Trigger::Event {
                        event: EventKind::TaskOverdue,
                        ..
                    }
                )
            });
            let max_look_back = automations
                .iter()
                .filter_map(|(_, a)| match &a.trigger {
                    Trigger::Event {
                        unanswered_mins: Some(mins),
                        ..
                    } => Some(unanswered_look_back(*mins)),
                    _ => None,
                })
                .max();

            if wants_ended
                || max_soon_mins.is_some()
                || wants_transcript
                || wants_overdue
                || max_look_back.is_some()
                || state.has_held_back()
            {
                let since = state
                    .last_meeting_check
                    .unwrap_or(now)
                    .max(now - CATCH_UP_SECS);
                let ended = if wants_ended {
                    self.ended_meetings_since(&r, since, now)?
                } else {
                    Vec::new()
                };
                let upcoming = if let Some(lead_mins) = max_soon_mins {
                    self.upcoming_meetings_at(&r, now, i64::from(lead_mins) * 60)?
                } else {
                    Vec::new()
                };
                let ready_transcripts = if wants_transcript {
                    let earliest_rule_at = automations
                        .iter()
                        .filter(|(_, a)| {
                            matches!(
                                a.trigger,
                                Trigger::Event {
                                    event: EventKind::MeetingTranscriptReady,
                                    ..
                                }
                            )
                        })
                        .map(|(rec, _)| rec.updated_at)
                        .min()
                        .unwrap_or(now);
                    self.newly_ready_transcripts(&r, &mut state, earliest_rule_at, now)?
                } else {
                    Vec::new()
                };
                let overdue_tasks = if wants_overdue {
                    self.overdue_tasks_at(&r, &settings, now)?
                } else {
                    Vec::new()
                };
                let (unanswered_messages, critical_ids) = if let Some(look_back) = max_look_back {
                    self.unanswered_messages_at(&r, now, look_back)?
                } else {
                    (Vec::new(), HashSet::new())
                };
                let list: Vec<Automation> = automations.iter().map(|(_, a)| a.clone()).collect();
                let account = settings
                    .active_connection
                    .as_deref()
                    .and_then(|id| r.connection(id).ok())
                    .filter(|c| c.status == "connected");
                let aliases = me_aliases(&r, account.as_ref(), &list)?;
                let me_addresses = account
                    .as_ref()
                    .map(graph::my_addresses)
                    .unwrap_or_default();
                let skip = match account.as_ref() {
                    Some(c) => tracked_skip(&r, &c.id, now)?,
                    None => HashSet::new(),
                };
                let batch = EventBatch {
                    skip_conversations: Some(&skip),
                    unanswered_messages: &unanswered_messages,
                    critical_ids: Some(&critical_ids),
                    upcoming_events: &upcoming,
                    ended_meetings: &ended,
                    ready_transcripts: &ready_transcripts,
                    overdue_tasks: &overdue_tasks,
                    me_aliases: &aliases,
                    me_addresses: &me_addresses,
                    ..EventBatch::default()
                };
                for (aid, source) in match_event_batch(&list, &batch, &mut state, now) {
                    if let Some(a) = list.iter().find(|a| a.id == aid) {
                        let arrived =
                            arrived_at(&r, account.as_ref().map(|c| c.id.as_str()), &source, now);
                        enqueue_run(
                            &mut r,
                            a,
                            state.run_key(&aid, &source),
                            json!({"kind": "event", "event": event_name(a), "sourceId": source}),
                            Some(arrived),
                        )?;
                    }
                }
            }
            state.last_meeting_check = Some(now);
        }
        if serde_json::to_value(&state).unwrap_or(Value::Null) != before {
            save_state(&mut r, &state)?;
        }
        Ok(())
    }

    /// A run of workflow `id` could not read mail `source` in full: `true` when it is offered
    /// once more on the next round, `false` when that was its one more try (see
    /// [`State::offer_unread_again`]).
    pub(super) fn offer_unread_again(
        &self,
        id: &str,
        source: &str,
        conversation: &str,
    ) -> Result<bool> {
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = self.repo()?;
        let mut state = load_state(&r, &[]);
        let again = state.offer_unread_again(id, source, conversation, now());
        if again {
            save_state(&mut r, &state)?;
        }
        Ok(again)
    }

    fn ended_meetings_since(&self, r: &Repository, since: i64, now: i64) -> Result<Vec<MeetingIn>> {
        let Some(c) = r
            .settings()?
            .active_connection
            .and_then(|id| r.connection(&id).ok())
            .filter(|c| c.status == "connected")
        else {
            return Ok(Vec::new());
        };
        let w = r.workspace(PERSONAL)?;
        let events: Vec<Record> = r
            .provider_records(&c.id, "event")?
            .into_iter()
            .filter(|e| record_selected(e, &w) && source_permitted(e, &c))
            .collect();
        Ok(ended_meetings(&events, since, now))
    }

    fn upcoming_meetings_at(
        &self,
        r: &Repository,
        now: i64,
        max_lead_secs: i64,
    ) -> Result<Vec<UpcomingMeetingIn>> {
        let Some(c) = r
            .settings()?
            .active_connection
            .and_then(|id| r.connection(&id).ok())
            .filter(|c| c.status == "connected")
        else {
            return Ok(Vec::new());
        };
        let w = r.workspace(PERSONAL)?;
        let events: Vec<Record> = r
            .provider_records(&c.id, "event")?
            .into_iter()
            .filter(|e| record_selected(e, &w) && source_permitted(e, &c))
            .collect();
        Ok(upcoming_meetings(&events, now, max_lead_secs))
    }

    fn newly_ready_transcripts(
        &self,
        r: &Repository,
        state: &mut State,
        earliest_rule_at: i64,
        now: i64,
    ) -> Result<Vec<MeetingIn>> {
        let Some(c) = r
            .settings()?
            .active_connection
            .and_then(|id| r.connection(&id).ok())
            .filter(|c| c.status == "connected")
        else {
            return Ok(Vec::new());
        };
        let w = r.workspace(PERSONAL)?;
        let meetings: Vec<Record> = r
            .provider_records(&c.id, "meeting")?
            .into_iter()
            .filter(|m| {
                record_selected(m, &w)
                    && matches!(m.data["state"].as_str(), Some("downloaded" | "ready"))
            })
            .collect();
        state.prune_seen_transcripts(now);
        let mut out = Vec::new();
        let first = !state.transcripts_initialized;
        state.transcripts_initialized = true;
        // A transcript is offered from the round that first sees it ready until
        // TRANSCRIPT_OFFER_SECS later; `fired_source_at` keeps each automation to one run of it.
        state
            .transcripts_ready_at
            .retain(|_, at| now - *at < TRANSCRIPT_OFFER_SECS);
        for m in &meetings {
            if !state.seen_transcript_at.contains_key(&m.id) {
                state.seen_transcript_at.insert(m.id.clone(), now);
                if (first && m.updated_at < earliest_rule_at)
                    || (m.updated_at > 0 && now - m.updated_at > CATCH_UP_SECS)
                {
                    continue;
                }
                state.transcripts_ready_at.insert(m.id.clone(), now);
            } else if !state.transcripts_ready_at.contains_key(&m.id) {
                continue;
            }
            let title = m.data["title"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(String::from)
                .or_else(|| {
                    r.record("event", &m.id, Some(&c.id), None)
                        .ok()
                        .and_then(|ev| ev.data["title"].as_str().map(String::from))
                })
                .unwrap_or_default();
            out.push(MeetingIn {
                id: m.id.clone(),
                title,
            });
        }
        Ok(out)
    }

    pub(super) fn overdue_tasks_at(
        &self,
        r: &Repository,
        settings: &Settings,
        now: i64,
    ) -> Result<Vec<TaskIn>> {
        let tz: chrono_tz::Tz = settings.time_zone.parse().unwrap_or(chrono_tz::UTC);
        let today = chrono::DateTime::from_timestamp(now, 0)
            .map(|dt| dt.with_timezone(&tz).format("%Y-%m-%d").to_string())
            .unwrap_or_default();
        if today.is_empty() {
            return Ok(Vec::new());
        }
        let me = settings
            .active_connection
            .as_deref()
            .and_then(|id| r.connection(id).ok())
            .map(|c| self.me_alias(&c, &settings.meetings))
            .unwrap_or_default();
        // The list as Today shows it: the provider's while its list is in use.
        let list = match self.provider_task_records(r) {
            Some(shown) => shown,
            None => r.local_records(PERSONAL, crate::workspace::tasks::KIND)?,
        };
        Ok(list
            .into_iter()
            .filter(|t| crate::workspace::tasks::is_open(&t.data))
            .filter_map(|t| {
                let due = t.data["due"].as_str()?.trim();
                (due.len() == 10
                    && chrono::NaiveDate::parse_from_str(due, "%Y-%m-%d").is_ok()
                    && due < today.as_str())
                .then(|| TaskIn {
                    id: t.id,
                    text: t.data["text"].as_str().unwrap_or("").to_string(),
                    is_mine: crate::workspace::tasks::is_mine(&t.data, &me),
                })
            })
            .collect())
    }

    /// Messages no one answered, up to `look_back` seconds old (the longest wait's look-back).
    fn unanswered_messages_at(
        &self,
        r: &Repository,
        now: i64,
        look_back: i64,
    ) -> Result<(Vec<MessageIn>, HashSet<String>)> {
        let Some(c) = r
            .settings()?
            .active_connection
            .and_then(|id| r.connection(&id).ok())
            .filter(|c| c.status == "connected")
        else {
            return Ok((Vec::new(), HashSet::new()));
        };
        let w = r.workspace(PERSONAL)?;
        if w.archived || w.connection_id.as_deref() != Some(&c.id) {
            return Ok((Vec::new(), HashSet::new()));
        }
        let mut records = r.account_workspace_records(&c.id, PERSONAL)?;
        inbox::project_all(r, &w, Some(&c), &mut records)?;
        let critical: HashSet<String> = records
            .iter()
            .filter(|m| m.kind == "message" && inbox::raises_alerts(m))
            .map(|m| m.id.clone())
            .collect();
        // Latest user reply timestamp per conversation so answered threads never fire unanswered triggers.
        let mut latest_mine_by_conv: std::collections::HashMap<String, i64> =
            std::collections::HashMap::new();
        for m in records
            .iter()
            .filter(|m| m.kind == "message" && m.data["isMine"] == true)
        {
            let conv = crate::workspace::prompts::conversation_key(m);
            let at = m.data["at"].as_i64().unwrap_or(0);
            let entry = latest_mine_by_conv.entry(conv).or_insert(0);
            if at > *entry {
                *entry = at;
            }
        }
        let unanswered = records
            .iter()
            .filter(|m| {
                m.kind == "message"
                    && m.data["isMine"] != true
                    && m.data["lifecycle"] != "archived"
                    && record_selected(m, &w)
                    && source_permitted(m, &c)
                    && source_available(m)
            })
            .filter(|m| {
                let at = m.data["at"].as_i64().unwrap_or(0);
                if at <= 0 || now - at > look_back {
                    return false;
                }
                let conv = crate::workspace::prompts::conversation_key(m);
                latest_mine_by_conv
                    .get(&conv)
                    .is_none_or(|&mine_at| mine_at < at)
            })
            .map(MessageIn::from_record)
            .collect();
        Ok((unanswered, critical))
    }

    /// After a sync round committed: the messages first seen in it (or newly flagged) may start
    /// event automations. The first round after install only records what is already there.
    /// The meaning matches judged so far (`meaning_result`) release or drop what waits.
    pub(in crate::workspace) fn automations_after_sync(&self) -> Result<()> {
        let judged = {
            let r = self.repo()?;
            match r.settings()?.active_connection {
                Some(conn) => super::meaning::judgments(&r, &conn)?,
                None => Default::default(),
            }
        };
        self.automations_after_sync_with(&|flow, source| {
            judged.get(&(flow.to_string(), source.to_string())).copied()
        })
    }

    /// [`Self::automations_after_sync`] with the meaning judgments: `judged(flow_id, source_id)`
    /// releases a waiting message (`Some(true)`) into this round, drops it (`Some(false)`) or
    /// keeps it waiting (`None`). A round with no new message runs for what was released.
    pub(in crate::workspace) fn automations_after_sync_with(
        &self,
        judged: &dyn Fn(&str, &str) -> Option<bool>,
    ) -> Result<()> {
        // The claims are this round's only: what an earlier round queued is not the rule's concern.
        self.workflow_claims
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        if !workspace_id_active(PERSONAL) {
            return Ok(());
        }
        // A tracked item entering done completes its task (`tracked::save_tracked_completing`).
        let _folders = self.meeting_lock();
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = self.repo()?;
        let Some((c, w)) = personal_account(&r)? else {
            return Ok(());
        };
        let jobs = r.jobs()?;
        let mut state = load_state(&r, &jobs);
        let before = serde_json::to_value(&state).unwrap_or(Value::Null);
        state.follow_account(&c.id);
        // "Seen" is every message in the cache, not what this view shows, so a message that leaves
        // the view (source change, outage) and returns is never new again. Ids are dropped only
        // when the record leaves the cache.
        let cached_flags = r.provider_message_flags(&c.id)?;
        let cached: HashSet<String> = cached_flags.iter().map(|(id, _)| id.clone()).collect();
        let known: HashSet<String> = state.seen_messages.iter().cloned().collect();
        let added: Vec<String> = cached.difference(&known).cloned().collect();
        state.seen_messages.retain(|id| cached.contains(id));
        state.seen_messages.extend(added.iter().cloned());

        let flagged_cached: HashSet<String> = cached_flags
            .into_iter()
            .filter(|(_, flagged)| *flagged)
            .map(|(id, _)| id)
            .collect();
        let known_flagged: HashSet<String> = state.seen_flagged.iter().cloned().collect();
        let added_flagged: Vec<String> =
            flagged_cached.difference(&known_flagged).cloned().collect();
        state.seen_flagged.retain(|id| flagged_cached.contains(id));
        state.seen_flagged.extend(added_flagged.iter().cloned());

        let first_round = !state.initialized;
        state.initialized = true;
        // A meaning judgment goes with its message.
        super::meaning::prune_results(&mut r, &c.id, &cached)?;
        // A pending entry goes with its message, its flow (deleted or switched off) and its
        // meaning version; a judged one leaves the set, released into this round or dropped.
        let mut flows: Option<Vec<Automation>> = None;
        let mut pruned: Vec<(String, String)> = Vec::new();
        if !state.pending.is_empty() {
            let all: Vec<Automation> = load_automations(&r)?.into_iter().map(|(_, a)| a).collect();
            pruned = state.prune_pending(&all, &current_meaning_version, &cached);
            flows = Some(all);
        }
        // Mail an outcome workflow held for its meaning (claimed from the Communication Rule)
        // and now judged not relevant, or dropped because the workflow was switched off or
        // changed its meaning.
        let outcome_flow = |id: &str| {
            flows
                .iter()
                .flatten()
                .any(|a| a.id == id && a.has_outcomes())
        };
        let judged_no: Vec<String> = state
            .pending
            .iter()
            .filter(|(flow, _)| outcome_flow(flow))
            .flat_map(|(flow, entries)| {
                entries
                    .iter()
                    .filter(|p| {
                        p.reason == PendingReason::Meaning
                            && judged(flow, &p.source_id) == Some(false)
                    })
                    .map(|p| p.source_id.clone())
            })
            .chain(
                pruned
                    .iter()
                    .filter(|(flow, _)| outcome_flow(flow))
                    .map(|(_, source)| source.clone()),
            )
            .collect();
        let mut released: std::collections::HashMap<String, HashSet<String>> =
            std::collections::HashMap::new();
        for (flow, source) in state.settle_judged(judged) {
            released.entry(source).or_default().insert(flow);
        }
        // Unless another outcome workflow still holds it or runs it, the rule may handle it now.
        let mut rule_again: Vec<String> = judged_no
            .into_iter()
            .filter(|id| {
                !released.contains_key(id)
                    && !state.pending.iter().any(|(flow, entries)| {
                        outcome_flow(flow) && entries.iter().any(|p| &p.source_id == id)
                    })
            })
            .collect();
        rule_again.sort();
        rule_again.dedup();
        if !rule_again.is_empty() {
            crate::workspace::twin::engine::offer_again(&mut r, &rule_again)?;
        }
        // A message flagged in this round re-enters too: `added_flagged` runs flagged-mail flows
        // only, never the flow the judgment released it for.
        let released_ids: Vec<String> = released
            .keys()
            .filter(|id| !added.contains(id))
            .cloned()
            .collect();
        if !first_round
            && (!added.is_empty() || !added_flagged.is_empty() || !released_ids.is_empty())
        {
            let flows: Vec<Automation> = match flows {
                Some(flows) => flows,
                None => load_automations(&r)?.into_iter().map(|(_, a)| a).collect(),
            };
            let automations: Vec<Automation> =
                flows.iter().filter(|a| a.enabled).cloned().collect();
            if !automations.is_empty() {
                let mut wanted_ids: Vec<String> = added.to_vec();
                for fid in added_flagged.iter().chain(&released_ids) {
                    if !wanted_ids.contains(fid) {
                        wanted_ids.push(fid.clone());
                    }
                }
                let mut candidate_records: Vec<Record> = r
                    .provider_records_by_ids(&c.id, "message", &wanted_ids)?
                    .into_iter()
                    .filter(|m| {
                        record_selected(m, &w) && source_permitted(m, &c) && source_available(m)
                    })
                    .collect();

                if !candidate_records.is_empty() {
                    // A released message re-enters as new, for the flows it was released for.
                    let added_set: HashSet<&str> = added
                        .iter()
                        .chain(&released_ids)
                        .map(String::as_str)
                        .collect();
                    let flagged_set: HashSet<&str> =
                        added_flagged.iter().map(String::as_str).collect();

                    // Project only the conversations of newly arrived messages so `lane == "critical"`
                    // matches the Inbox projection without scanning the entire message table.
                    if candidate_records
                        .iter()
                        .any(|m| added_set.contains(m.id.as_str()))
                    {
                        let convs: Vec<String> = candidate_records
                            .iter()
                            .filter(|m| added_set.contains(m.id.as_str()))
                            .map(|m| m.data["conversationId"].as_str().unwrap_or("").to_string())
                            .collect::<HashSet<_>>()
                            .into_iter()
                            .collect();
                        let conv_messages = r.provider_messages_of_conversations(&c.id, &convs)?;
                        let mut proj_records = candidate_records.clone();
                        proj_records.extend(r.workspace_decisions(&c.id, PERSONAL)?);
                        if let Ok(lanes) = r.record(
                            "catalog",
                            crate::workspace::repository::CHAT_LANES,
                            Some(&c.id),
                            None,
                        ) {
                            proj_records.push(lanes);
                        } else if let Ok(chats) = r.record("catalog", "chats", Some(&c.id), None) {
                            proj_records.push(chats);
                        }
                        inbox::project_with(&r, &w, &c, &mut proj_records, &conv_messages)?;
                        candidate_records = proj_records
                            .into_iter()
                            .filter(|rec| rec.kind == "message")
                            .collect();
                    }

                    let new: Vec<&Record> = candidate_records
                        .iter()
                        .filter(|m| added_set.contains(m.id.as_str()))
                        .collect();
                    let newly_flagged: Vec<&Record> = candidate_records
                        .iter()
                        .filter(|m| flagged_set.contains(m.id.as_str()))
                        .collect();
                    if !new.is_empty() || !newly_flagged.is_empty() {
                        // A body pattern reads the mail's own text when it was read
                        // (`read_tracked_mail_texts`), not the preview.
                        let full_text = automations.iter().any(reads_body);
                        let input = |m: &&Record| {
                            let m = MessageIn::from_record(m);
                            if full_text {
                                tracked::with_stored_text(&r, &c.id, m)
                            } else {
                                m
                            }
                        };
                        let inputs: Vec<MessageIn> = new.iter().map(input).collect();
                        let flagged_inputs: Vec<MessageIn> =
                            newly_flagged.iter().map(input).collect();
                        let critical: HashSet<String> = new
                            .iter()
                            .filter(|m| m.data["lane"] == "critical")
                            .map(|m| m.id.clone())
                            .collect();
                        let aliases = me_aliases(&r, Some(&c), &automations)?;
                        let me_addresses = graph::my_addresses(&c);
                        // A message that passes a meaning flow's other filters waits for its
                        // judgment instead of running.
                        super::meaning::enter_waiting(
                            &automations,
                            &EventBatch {
                                new_messages: &inputs,
                                critical_ids: Some(&critical),
                                me_aliases: &aliases,
                                me_addresses: &me_addresses,
                                released: Some(&released),
                                ..EventBatch::default()
                            },
                            &mut state,
                            now(),
                        );
                        let waiting = state.waiting();
                        let reentered: std::collections::HashMap<String, HashSet<String>> =
                            released
                                .iter()
                                .filter(|(id, _)| released_ids.contains(id))
                                .map(|(id, f)| (id.clone(), f.clone()))
                                .collect();
                        let mut batch = EventBatch {
                            new_messages: &inputs,
                            newly_flagged: &flagged_inputs,
                            critical_ids: Some(&critical),
                            me_aliases: &aliases,
                            me_addresses: &me_addresses,
                            waiting: Some(&waiting),
                            released: Some(&reentered),
                            ..EventBatch::default()
                        };
                        // Items move first; then only conversations still needing us may run.
                        let acks = track_round(&mut r, &c.id, &flows, &batch)?;
                        let mut skip = tracked_skip(&r, &c.id, now())?;
                        skip.extend(acks);
                        batch.skip_conversations = Some(&skip);
                        for (aid, source) in
                            match_event_batch(&automations, &batch, &mut state, now())
                        {
                            if let Some(a) = automations.iter().find(|a| a.id == aid) {
                                let arrived = arrived_at(&r, Some(&c.id), &source, now());
                                enqueue_run(
                                    &mut r,
                                    a,
                                    state.run_key(&aid, &source),
                                    json!({"kind": "event", "event": event_name(a), "sourceId": source}),
                                    Some(arrived),
                                )?;
                                // Only a queued run of a workflow with outcomes takes the mail
                                // from the Communication Rule (a held-back match never gets here).
                                if a.has_outcomes() {
                                    self.workflow_claims
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner())
                                        .insert(
                                            source.clone(),
                                            (a.id.clone(), a.name.clone(), false),
                                        );
                                }
                            }
                        }
                        // A pending match (held back or waiting for its meaning) is claimed too,
                        // so the rule leaves it for the workflow's later round (requester
                        // decision on CR-004).
                        let mut claims = self
                            .workflow_claims
                            .lock()
                            .unwrap_or_else(|e| e.into_inner());
                        for a in automations.iter().filter(|a| a.has_outcomes()) {
                            for p in state.pending.get(&a.id).into_iter().flatten() {
                                claims
                                    .entry(p.source_id.clone())
                                    .or_insert_with(|| (a.id.clone(), a.name.clone(), true));
                            }
                        }
                    }
                }
            }
        }
        delete_old_done(&mut r, &c.id, now())?;
        if serde_json::to_value(&state).unwrap_or(Value::Null) != before {
            save_state(&mut r, &state)?;
        }
        super::meaning::queue_if_due(&mut r, &state, &c.id)?;
        Ok(())
    }

    /// Inbox Done or Waiting on a message of a tracked conversation: the item moves by hand to
    /// the first stage of that kind (`tracked::set_manual_first`). Nothing when no flow tracks it.
    pub(in crate::workspace) fn tracked_inbox_move(
        &self,
        conn: &str,
        key: &str,
        kind: StageKind,
    ) -> Result<()> {
        let _folders = self.meeting_lock();
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = self.repo()?;
        let Some(mut item) = tracked::list_tracked(&r, conn, PERSONAL)
            .into_iter()
            .find(|i| i.conversation_key == key)
        else {
            return Ok(());
        };
        let Ok(flow) = stored(&r, &item.automation_id) else {
            return Ok(());
        };
        if tracked::set_manual_first(&mut item, &flow, kind, now()) {
            tracked::save_tracked_completing(&mut r, conn, PERSONAL, &item, Some(&flow))?;
        }
        Ok(())
    }

    /// Undo of an Inbox Done on a tracked conversation: the manual done stage it set goes
    /// (`tracked::undo_manual_done`). Nothing when no flow tracks it.
    pub(in crate::workspace) fn tracked_inbox_undo_done(
        &self,
        conn: &str,
        key: &str,
    ) -> Result<()> {
        let _folders = self.meeting_lock();
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut r = self.repo()?;
        let Some(mut item) = tracked::list_tracked(&r, conn, PERSONAL)
            .into_iter()
            .find(|i| i.conversation_key == key)
        else {
            return Ok(());
        };
        let Ok(flow) = stored(&r, &item.automation_id) else {
            return Ok(());
        };
        if tracked::undo_manual_done(&mut item, &flow, now()) {
            tracked::save_tracked_completing(&mut r, conn, PERSONAL, &item, Some(&flow))?;
        }
        Ok(())
    }

    /// Before a sync round's automations (`automations_after_sync`): reads the own text
    /// (`message_text`) of each new mail in a tracked conversation, outside the round's locks,
    /// so the tracking pass classifies what the sender wrote and not the 255-character preview.
    /// A mail that cannot be read is classified on its preview.
    pub(in crate::workspace) async fn read_tracked_mail_texts(&self) {
        let wanted = match self.new_tracked_mail() {
            Ok(Some(wanted)) => wanted,
            Ok(None) => return,
            Err(e) => {
                log::warn!("automations: tracked mail not listed ({})", e.code);
                return;
            }
        };
        let (c, mails) = wanted;
        for m in &mails {
            if let Err(e) = self.message_full_text(&c, m).await {
                log::warn!("automations: tracked mail text unavailable ({})", e.code);
            }
        }
    }

    /// The account and the mail of tracked conversations that the next round will see as new.
    /// None while Workflows are off, and only mail the workspace includes, like the round itself.
    fn new_tracked_mail(&self) -> Result<Option<(Connection, Vec<Record>)>> {
        if !workspace_id_active(PERSONAL) {
            return Ok(None);
        }
        let r = self.repo()?;
        if !r.workflows_on() {
            return Ok(None);
        }
        let Some((c, w)) = personal_account(&r)? else {
            return Ok(None);
        };
        let keys: HashSet<String> = tracked::list_tracked(&r, &c.id, PERSONAL)
            .into_iter()
            .map(|i| i.conversation_key)
            .collect();
        // A flow with a body pattern matches every new mail on its own text.
        let body = load_automations(&r)?
            .iter()
            .any(|(_, a)| a.enabled && reads_body(a));
        if keys.is_empty() && !body {
            return Ok(None);
        }
        let state = load_state(&r, &r.jobs()?);
        if !state.initialized || state.connection_id.as_deref() != Some(c.id.as_str()) {
            return Ok(None);
        }
        let seen: HashSet<&String> = state.seen_messages.iter().collect();
        let added: Vec<String> = r
            .provider_message_flags(&c.id)?
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| !seen.contains(id))
            .collect();
        if added.is_empty() {
            return Ok(None);
        }
        let mails: Vec<Record> = r
            .provider_records_by_ids(&c.id, "message", &added)?
            .into_iter()
            .filter(|m| {
                m.data["channel"] == "mail"
                    && source_available(m)
                    && record_selected(m, &w)
                    && source_permitted(m, &c)
                    && (body || keys.contains(&crate::workspace::prompts::conversation_key(m)))
            })
            .collect();
        Ok((!mails.is_empty()).then_some((c, mails)))
    }

    /// `automation_save`, `automation_delete`, `automation_toggle` `automation_run_now`,
    /// `tracked_move` and `tracked_flag_clear`.
    pub(in crate::workspace) fn automation_op(&self, req: &Request) -> Result<Value> {
        // Same order as the background rounds (meeting lock for what may complete a task: a
        // tracked move, or a save that moves items; then the state lock, then the repository).
        let _folders = matches!(
            req.op,
            Operation::TrackedMove | Operation::AutomationSave | Operation::AutomationToggle
        )
        .then(|| self.meeting_lock());
        let _guard = STATE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // `active_workspace` reads the repository itself, so it runs before this call holds it.
        let account = if matches!(req.op, Operation::TrackedMove | Operation::TrackedFlagClear) {
            self.active_workspace(req, true)?.1
        } else {
            None
        };
        let mut r = self.repo()?;
        match req.op {
            Operation::AutomationSave => {
                let mut a: Automation =
                    serde_json::from_value(req.data.clone()).map_err(|_| invalid_form())?;
                a.normalize();
                if let Some(t) = &mut a.track {
                    t.prune_marks(now());
                }
                validate(&a)?;
                super::library::validate_saved(&r, &a)?;
                if a.id.is_empty() {
                    a.id = req.operation_id.clone().unwrap_or_else(id);
                } else if a.id.chars().count() > 200 {
                    return Err(invalid_form());
                }
                let previous = match r.record("automation", &a.id, None, Some(PERSONAL)) {
                    Ok(rec) => Some(rec),
                    Err(e) if e.code == "not_found" => None,
                    Err(e) => return Err(e),
                };
                if previous.is_none()
                    && r.local_records(PERSONAL, "automation")?.len() >= MAX_AUTOMATIONS
                {
                    return Err(invalid(
                        "You can keep up to 50 automations. Delete one first.",
                    ));
                }
                // Turning Today delivery on (or creating with it) puts the Automation results
                // card on Today, unless it is there or the layout is full. A card the user
                // removed stays removed while delivery stays on.
                // Only an automation that is on: a copy that stays off (Duplicate) never brings
                // back a card the user removed.
                let was_on = previous.as_ref().is_some_and(|p| {
                    p.data["deliver"]["today"] == true && p.data["enabled"] != false
                });
                let card = if a.enabled && !was_on {
                    place_today_card(&r, &a)?
                } else {
                    None
                };
                // A reply or post under way stops before it goes out when the automation may now
                // send differently: its gate rebuilds the rule from what is stored
                // (`current_workflow_rule`).
                let sends_changed = previous.as_ref().is_some_and(|p| {
                    serde_json::from_value::<Automation>(p.data.clone()).map_or(true, |old| {
                        old.enabled != a.enabled
                            || old.deliver.write_reply_mode != a.deliver.write_reply_mode
                            || old.deliver.post_target != a.deliver.post_target
                            || outcome_sends_differ(&old.outcomes, &a.outcomes)
                    })
                });
                // "Kept by" marks follow a relevance flow's name and its Inbox switch.
                let marks_change = previous
                    .as_ref()
                    .and_then(|p| serde_json::from_value::<Automation>(p.data.clone()).ok())
                    .is_some_and(|old| {
                        old.relevance.as_ref().is_some_and(|r| r.inbox_fyi)
                            && (old.name != a.name
                                || !a.relevance.as_ref().is_some_and(|r| r.inbox_fyi))
                    });
                let record = automation_record(&a)?;
                r.save_automation(&record, card.as_ref())?;
                if marks_change {
                    super::relevance::sync_kept_marks(&mut r, &a.id, Some(&a))?;
                }
                if let Some(p) = &previous {
                    if a.track.is_none() {
                        tracked::delete_for_flow(&mut r, &a.id)?;
                    } else {
                        let before = serde_json::from_value::<Automation>(p.data.clone())
                            .ok()
                            .and_then(|old| old.track);
                        tracked::reconcile_for_flow(&mut r, &a, before.as_ref(), now())?;
                    }
                }
                let old = previous.and_then(|p| serde_json::from_value(p.data).ok());
                track_stored_posts(&mut r, &a, old.as_ref())?;
                if sends_changed {
                    bump_send_revision(&mut r, PERSONAL)?;
                }
                Ok(json!({"record": record, "todayCard": card.is_some()}))
            }
            Operation::TrackedMove => {
                let c = account
                    .ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
                let key = required(&req.data, "itemId", 2000)?;
                let mut item = tracked::list_tracked(&r, &c.id, PERSONAL)
                    .into_iter()
                    .find(|i| i.conversation_key == key)
                    .ok_or_else(|| WorkspaceError::new("not_found", "This item is gone."))?;
                let flow = stored(&r, &item.automation_id)?;
                let moved = if req.data["done"].as_bool() == Some(true) {
                    tracked::set_manual_first(&mut item, &flow, StageKind::Done, now())
                } else {
                    let stage = required(&req.data, "stageId", 200)?;
                    tracked::set_manual(&mut item, &flow, stage, now())
                };
                if !moved {
                    return Err(invalid("Choose a stage of this flow."));
                }
                tracked::save_tracked_completing(&mut r, &c.id, PERSONAL, &item, Some(&flow))?;
                Ok(json!({"moved": true}))
            }
            Operation::AutomationDelete => {
                let aid = required(&req.data, "id", 200)?;
                let gone = r.record("automation", aid, None, Some(PERSONAL)).ok();
                let existed = gone.is_some();
                r.delete_local("automation", aid, PERSONAL)?;
                if gone
                    .as_ref()
                    .is_some_and(|g| !g.data["relevance"].is_null())
                {
                    super::relevance::sync_kept_marks(&mut r, aid, None)?;
                }
                if existed {
                    bump_send_revision(&mut r, PERSONAL)?;
                }
                r.delete_automation_runs(aid)?;
                tracked::delete_for_flow(&mut r, aid)?;
                // A queued run never starts; a running one is stopped, and as its claim is gone
                // its result is discarded.
                for mut job in r.jobs()? {
                    if job.kind == "automation_run"
                        && matches!(job.state.as_str(), "queued" | "running")
                        && job.payload["automationId"] == aid
                    {
                        job.state = "cancelled".into();
                        job.lease_until = None;
                        job.result = Some("Automation deleted".into());
                        r.save_job(&job)?;
                        self.cancel_ai_job(&job.id);
                    }
                }
                let jobs = r.jobs()?;
                let mut state = load_state(&r, &jobs);
                // Mail the deleted outcome workflow held from the Communication Rule goes back
                // to it, unless another outcome workflow still holds it.
                let held: Vec<String> = match &gone {
                    Some(g) if g.data["outcomes"].as_array().is_some_and(|o| !o.is_empty()) => {
                        state
                            .pending
                            .get(aid)
                            .into_iter()
                            .flatten()
                            .map(|p| p.source_id.clone())
                            .collect()
                    }
                    _ => Vec::new(),
                };
                state.forget(aid);
                save_state(&mut r, &state)?;
                if !held.is_empty() {
                    let outcome_flows: HashSet<String> = load_automations(&r)?
                        .into_iter()
                        .filter(|(_, a)| a.has_outcomes())
                        .map(|(_, a)| a.id)
                        .collect();
                    let free: Vec<String> = held
                        .into_iter()
                        .filter(|id| {
                            !state.pending.iter().any(|(flow, entries)| {
                                outcome_flows.contains(flow)
                                    && entries.iter().any(|p| &p.source_id == id)
                            })
                        })
                        .collect();
                    crate::workspace::twin::engine::offer_again(&mut r, &free)?;
                }
                Ok(json!({"deleted": true}))
            }
            Operation::CheckSetSave => {
                let set_id = req.data["id"].as_str().filter(|s| !s.is_empty());
                let reuse = req.data["reuseByName"].as_bool() == Some(true);
                let new_id = req.operation_id.clone().unwrap_or_else(id);
                let (record, created) =
                    super::library::save_set(&mut r, set_id, &req.data, reuse, &new_id)?;
                Ok(json!({"record": record, "created": created}))
            }
            Operation::CheckSetDelete => {
                let sid = required(&req.data, "id", 200)?;
                super::library::delete_set(&mut r, sid)?;
                Ok(json!({"deleted": true}))
            }
            Operation::AutomationToggle => {
                let aid = required(&req.data, "id", 200)?;
                let Some(enabled) = req.data["enabled"].as_bool() else {
                    return Err(invalid("Choose whether the automation is on or off."));
                };
                let old = stored(&r, aid)?;
                let switched = old.enabled != enabled;
                let a = Automation {
                    enabled,
                    ..old.clone()
                };
                let card = if switched && enabled {
                    place_today_card(&r, &a)?
                } else {
                    None
                };
                let record = automation_record(&a)?;
                r.save_automation(&record, card.as_ref())?;
                track_stored_posts(&mut r, &a, Some(&old))?;
                if switched {
                    bump_send_revision(&mut r, PERSONAL)?;
                }
                Ok(json!({"record": record}))
            }
            // Stores only `flagClearedAt`; the flag itself is derived (`approval::unapproved`).
            // No notification.
            Operation::TrackedFlagClear => {
                let c = account
                    .ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
                let key = required(&req.data, "itemId", 2000)?;
                let mut item = tracked::list_tracked(&r, &c.id, PERSONAL)
                    .into_iter()
                    .find(|i| i.conversation_key == key)
                    .ok_or_else(|| WorkspaceError::new("not_found", "This item is gone."))?;
                item.flag_cleared_at = Some(now());
                tracked::save_tracked(&mut r, &c.id, PERSONAL, &item)?;
                Ok(json!({"cleared": true}))
            }
            Operation::AutomationRunNow => {
                let aid = required(&req.data, "id", 200)?;
                let a = stored(&r, aid)?;
                if !a.runs_claude() {
                    return Err(invalid("This flow only tracks; there is nothing to run."));
                }
                if a.has_outcomes() {
                    return Err(invalid("This workflow runs when an email arrives. To try it, open it and test it on a recent one."));
                }
                let running = r.jobs()?.into_iter().any(|j| {
                    j.kind == "automation_run"
                        && matches!(j.state.as_str(), "queued" | "running")
                        && j.payload["automationId"] == aid
                });
                if running {
                    return Err(WorkspaceError::new(
                        "conflict",
                        "This automation is already running.",
                    ));
                }
                // A manual run counts toward the hourly cap but not the cooldown.
                let jobs = r.jobs()?;
                let mut state = load_state(&r, &jobs);
                if let Some(reason) = state.refusal(aid, false, now()) {
                    return Err(WorkspaceError::new("conflict", reason));
                }
                state.runs.push(now());
                save_state(&mut r, &state)?;
                let key = format!(
                    "automation:{aid}:manual:{}",
                    req.operation_id.as_deref().unwrap_or("")
                );
                let job = enqueue_run(&mut r, &a, key, json!({"kind": "manual"}), None)?;
                Ok(json!({"queued": true, "jobId": job}))
            }
            _ => Err(WorkspaceError::new("validation", "Unsupported operation.")),
        }
    }
}

/// Runs per Run log page unless asked otherwise, and the most one page holds.
const RUNS_PAGE: u64 = 20;
const RUNS_PAGE_MAX: u64 = 50;

/// The cursor after `run`: when it started and its id.
fn cursor(run: &Record) -> String {
    format!("{}:{}", run.data["startedAt"].as_i64().unwrap_or(0), run.id)
}
fn parse_cursor(text: &str) -> Option<(i64, String)> {
    let (at, id) = text.split_once(':')?;
    let at = at.parse().ok()?;
    (!id.is_empty() && id.chars().count() <= 200).then(|| (at, id.to_string()))
}

impl Core {
    /// `automation_runs {automationId?, limit?, before?}`: one page of the Run log, newest first,
    /// with `next`, the cursor of the page after it (null at the end). Read-only like `ai_status`:
    /// no operation id and no revision bump. Shows what the snapshot would show of each run.
    pub(in crate::workspace) fn automation_runs(&self, req: &Request) -> Result<Value> {
        let automation = match req.data.get("automationId") {
            None | Some(Value::Null) => None,
            Some(_) => Some(required(&req.data, "automationId", 200)?),
        };
        let limit = match req.data.get("limit") {
            None | Some(Value::Null) => RUNS_PAGE,
            Some(v) => v
                .as_u64()
                .filter(|n| (1..=RUNS_PAGE_MAX).contains(n))
                .ok_or_else(|| invalid("Ask for 1 to 50 runs."))?,
        } as usize;
        let before = match req.data.get("before") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_str().and_then(parse_cursor).ok_or_else(|| {
                invalid("This page of the run log is no longer available. Reload it.")
            })?),
        };
        let r = self.repo()?;
        let account = r.visible_account(&r.workspace(PERSONAL)?)?;
        let (runs, more) = r.automation_runs(
            PERSONAL,
            account.as_deref(),
            automation,
            limit,
            before.as_ref().map(|(at, id)| (*at, id.as_str())),
        )?;
        let next = more.then(|| runs.last().map(cursor)).flatten();
        Ok(json!({"runs": runs, "next": next}))
    }

    /// The address of the `n`-th link (in reading order) of a stored run's summary blocks, for
    /// Open: the renderer names a link, never an address (DESIGN 6.6, ruling R26). Only a run
    /// the snapshot would show, and only secure links.
    pub(in crate::workspace) fn automation_run_link(&self, run_id: &str, n: i64) -> Result<String> {
        let missing = || WorkspaceError::new("not_found", "This link is no longer available.");
        let r = self.repo()?;
        let run = match r.record("automation_run", run_id, None, Some(PERSONAL)) {
            Err(e) if e.code == "not_found" => return Err(missing()),
            other => other?,
        };
        if let Some(owner) = run.data["connectionId"].as_str() {
            if r.visible_account(&r.workspace(PERSONAL)?)?.as_deref() != Some(owner) {
                return Err(missing());
            }
        }
        let n = usize::try_from(n).map_err(|_| missing())?;
        let href = run.data["output"]["summaryBlocks"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|b| b["inlines"].as_array().into_iter().flatten())
            .filter_map(|i| i["href"].as_str())
            .nth(n)
            .ok_or_else(missing)?;
        if !href.starts_with("https://") {
            return Err(invalid("Connect opens only secure (https) links."));
        }
        Ok(href.into())
    }
}

/// The saved automation `id`.
pub(super) fn stored(r: &Repository, id: &str) -> Result<Automation> {
    let rec = r.record("automation", id, None, Some(PERSONAL))?;
    let mut a: Automation = serde_json::from_value(rec.data).map_err(|_| invalid_form())?;
    a.id = rec.id;
    Ok(a)
}

/// "Draft only" on a workflow's held reply: the automation stops sending on its own. A post to
/// a chat or channel holds for approval from now on; a reply in the thread becomes a reply
/// draft. A send of it already under way stops before it goes out. `false` when the automation
/// is gone.
pub(in crate::workspace) fn hold_automation_sends(r: &mut Repository, id: &str) -> Result<bool> {
    let Ok(mut a) = stored(r, id) else {
        return Ok(false);
    };
    if a.deliver
        .post_target
        .as_deref()
        .is_some_and(|t| !t.trim().is_empty())
    {
        a.deliver.write_reply_mode = Some("ask_approval".into());
    } else {
        a.deliver.write_reply_mode = None;
        a.deliver.draft_reply = true;
    }
    r.save_automation(&automation_record(&a)?, None)?;
    bump_send_revision(r, PERSONAL)?;
    Ok(true)
}

/// Whether the outcomes differ in what may send: one added or removed, or the same id with
/// another send mode, `approvesRequest` or mention address (lower-cased). Labels and texts do
/// not count.
fn mention_address(o: &Outcome) -> Option<String> {
    o.mention
        .as_ref()
        .map(|m| m.email.trim().to_ascii_lowercase())
}

fn outcome_sends_differ(old: &[Outcome], new: &[Outcome]) -> bool {
    old.len() != new.len()
        || new.iter().any(|n| {
            !old.iter().any(|o| {
                o.id == n.id
                    && o.send_mode == n.send_mode
                    && o.approves_request == n.approves_request
                    && mention_address(o) == mention_address(n)
            })
        })
}

/// Computes the Today layout with the Automation results card added, unless it is already
/// there, the layout is full, or `a` doesn't deliver there. Returns the workspace to save, or
/// `None` when no card should be added; it does not persist anything itself, so callers must
/// pass the result to `Repository::save_automation` alongside the automation's own record, to
/// land both in one transaction. Callers decide *when* to call this (Save: turning Today
/// delivery on or creating with it, but not on a resave that stays on; Toggle: enabled going
/// false->true) so a card the user removed stays removed while delivery stays on.
fn place_today_card(r: &Repository, a: &Automation) -> Result<Option<Workspace>> {
    if !a.deliver.today {
        return Ok(None);
    }
    let mut w = r.workspace(PERSONAL)?;
    if w.layout.iter().any(|id| id == "automations") || w.layout.len() >= MAX_WIDGETS {
        return Ok(None);
    }
    w.layout.push("automations".into());
    if let Some(h) = w.today.get_mut("hidden").and_then(Value::as_array_mut) {
        h.retain(|id| id != "automations");
    }
    w.revision += 1;
    Ok(Some(w))
}

fn automation_record(a: &Automation) -> Result<Record> {
    Ok(Record {
        id: a.id.clone(),
        kind: "automation".into(),
        connection_id: None,
        workspace_id: Some(PERSONAL.into()),
        source: "local".into(),
        revision: id(),
        updated_at: now(),
        data: serde_json::to_value(a).map_err(|_| invalid_form())?,
    })
}

/// The "30 min left" and "Overdue" notifications due now for the tracked `items` of `conn`:
/// one per moment that has come and may be sent now (working hours, or the grace after it),
/// none while focus or quiet hours are on or the flow's alerts are off, and no "near" once the item is overdue. A moment
/// already queued keeps its key, so `enqueue` makes a repeat a no-op; a changed limit moves the
/// due moment and so the key. The jobs carry no policy: the caller sets it.
///
/// `flows` come with when each was last saved. A limit that had passed by then sends nothing:
/// turning a flow on, or changing it, must not announce every conversation that is already late.
pub(in crate::workspace) fn deadline_jobs(
    items: &[TrackedItem],
    flows: &[(i64, Automation)],
    s: &Settings,
    conn: &str,
    now: i64,
) -> Vec<Job> {
    if quiet_or_focus(s, now) {
        return Vec::new();
    }
    let zone = prompts::time_zone(&s.time_zone);
    let mut jobs = Vec::new();
    for item in items {
        let Some((saved_at, flow)) = flows.iter().find(|(_, f)| f.id == item.automation_id) else {
            continue;
        };
        let Some((_, d)) = tracked_deadline(item, Some(flow), &s.working_hours, zone, now) else {
            continue;
        };
        if d.due_at <= *saved_at {
            continue;
        }
        let Some(track) = flow.track.as_ref().filter(|t| !t.alerts_off) else {
            continue;
        };
        let hours = hours_in_effect(track, &s.working_hours);
        let overdue = now >= d.due_at;
        let moments = [
            (d.near_at.filter(|_| !overdue), "near", "30 min left"),
            (Some(d.due_at), "over", "Overdue"),
        ];
        for (moment, tag, title) in moments {
            if !moment.is_some_and(|m| now >= m && sendable(hours, zone, m, now)) {
                continue;
            }
            jobs.push(new_job(
                "notification",
                format!(
                    "tracked:{conn}:{}:{}:{tag}",
                    item.conversation_key, d.due_at
                ),
                Some(PERSONAL.into()),
                None,
                now,
                Value::Null,
                json!({"title": title, "body": item.title, "itemId": item.last_source_id,
                    "automationId": item.automation_id, "route": "inbox",
                    "notificationKey": format!("tracked:{}:{tag}", item.automation_id)}),
            ));
        }
    }
    jobs
}

impl Core {
    /// The background loop's once-a-minute look at response limits: queues the deadline
    /// notifications of the active connection's tracked items in the personal workspace.
    pub(in crate::workspace) fn tracked_deadlines_round(&self, now: i64) -> Result<()> {
        if !workspace_id_active(PERSONAL) {
            return Ok(());
        }
        let mut r = self.repo()?;
        let s = r.settings()?;
        let Some(c) = s
            .active_connection
            .as_deref()
            .and_then(|id| r.connection(id).ok())
            .filter(|c| c.status == "connected")
        else {
            return Ok(());
        };
        let items = tracked::list_tracked(&r, &c.id, PERSONAL);
        if items.is_empty() {
            return Ok(());
        }
        let flows: Vec<(i64, Automation)> = load_automations(&r)?
            .into_iter()
            .map(|(rec, a)| (rec.updated_at, a))
            .collect();
        let jobs = deadline_jobs(&items, &flows, &s, &c.id, now);
        if jobs.is_empty() {
            return Ok(());
        }
        let policy = r.policy(Some(PERSONAL), None)?;
        for mut job in jobs {
            job.policy = policy.clone();
            r.enqueue(&job)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod engine_tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::ai::tests::{mutation, ready};
    use crate::workspace::test_core;
    use std::sync::Arc;

    fn core(dir: &std::path::Path) -> Arc<Core> {
        test_core(dir, Arc::new(FakeRunner::new(vec![])), ready())
    }
    fn ts(v: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(v).unwrap().timestamp()
    }
    fn schedule_json() -> Value {
        json!({"id":"auto-schedule","name":"Morning brief","enabled":true,
            "trigger":{"kind":"schedule","days":[1,2,3,4,5],"time":"08:45"},
            "read":{"calendarToday":true,"needsReply":true,"commitmentsNotes":true},
            "prompt":"Summarize my day and what needs a reply.",
            "ai":{"profile":"claude","model":"claude-haiku-4-5"},"capUsd":0.5,
            "deliver":{"today":true,"notify":true},"catchUp":true})
    }
    fn event_json() -> Value {
        json!({"id":"auto-event","name":"Draft replies to Ann","enabled":true,
            "trigger":{"kind":"event","event":"mail_from","senders":["@epam.com","ann@example.org"],"keywords":["budget"]},
            "read":{"triggerConversation":true,"mailFromSenderDays":7},
            "prompt":"Draft a short reply to the message that started this run.",
            "ai":{},"deliver":{"today":true,"draftReply":true},"catchUp":false})
    }
    /// A channel flow: exact picks and a name rule on the trigger, channels in the Read item.
    fn channel_json() -> Value {
        json!({"id":"auto-channel","name":"Release channel digest","enabled":true,
            "trigger":{"kind":"event","event":"channel_message","channels":["team-eng:chan-release"],
                "channelPatterns":[{"teams":["team-eng"],"match":"contains","text":"rel"}]},
            "read":{"channels":["team-eng:chan-general"],"chatsDays":1},
            "prompt":"Summarise what the release channels said.",
            "ai":{},"deliver":{"today":true},"catchUp":false})
    }
    fn jobs_of(core: &Core) -> Vec<Job> {
        core.repo()
            .unwrap()
            .jobs()
            .unwrap()
            .into_iter()
            .filter(|j| j.kind == "automation_run")
            .collect()
    }

    #[tokio::test]
    async fn a_change_to_how_a_workflow_sends_stops_its_sends_under_way() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let revision = || {
            load_autopilot_settings(&core.repo().unwrap(), PERSONAL)
                .unwrap()
                .send_revision
        };
        let post = |mode: &str, target: &str| {
            json!({"id": "auto-post", "name": "Team digest", "enabled": true,
                "trigger": {"kind": "manual"}, "read": {"calendarToday": true},
                "prompt": "Post the digest.",
                "deliver": {"postTarget": target, "writeReplyMode": mode}})
        };
        let op = |op: Operation, data: Value| core.automation_op(&mutation(&core, op, data));
        op(
            Operation::AutomationSave,
            post("auto_confident", "chat:19:team"),
        )
        .unwrap();
        let mut last = revision();
        // A change that does not touch sending (a new name) leaves a send under way alone.
        let mut renamed = post("auto_confident", "chat:19:team");
        renamed["name"] = "Weekly digest".into();
        op(Operation::AutomationSave, renamed).unwrap();
        assert_eq!(revision(), last);

        for (what, data) in [
            ("ask for approval", post("ask_approval", "chat:19:team")),
            ("another target", post("ask_approval", "chat:19:other")),
        ] {
            op(Operation::AutomationSave, data).unwrap();
            assert!(revision() > last, "{what}");
            last = revision();
        }
        let off = json!({"id": "auto-post", "enabled": false});
        op(Operation::AutomationToggle, off.clone()).unwrap();
        assert!(revision() > last, "switched off");
        last = revision();
        op(Operation::AutomationToggle, off).unwrap();
        assert_eq!(revision(), last, "already off");
        assert!(hold_automation_sends(&mut core.repo().unwrap(), "auto-post").unwrap());
        assert!(revision() > last, "Draft only");
        last = revision();
        op(Operation::AutomationDelete, json!({"id": "auto-post"})).unwrap();
        assert!(revision() > last, "deleted");
    }

    /// A workflow whose Approve outcome sends as `mode` and approves a request or not.
    fn outcome_flow(mode: &str, approves: bool) -> Value {
        let mut outcome = json!({"id": "approve", "name": "Approve", "when": "it is fine",
            "replyInstruction": "Say yes.", "sendMode": mode});
        if approves {
            outcome["approvesRequest"] = true.into();
        }
        json!({"id": "auto-outcome", "name": "Outcomes", "enabled": true,
            "trigger": {"kind": "event", "event": "mail_from", "senders": ["ann@example.test"]},
            "read": {}, "prompt": "Decide.", "ai": {}, "deliver": {"today": true},
            "outcomes": [outcome]})
    }

    #[tokio::test]
    async fn run_now_is_refused_for_a_workflow_that_picks_an_outcome_for_an_email() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            outcome_flow("ask_approval", false),
        ))
        .await
        .unwrap();
        let err = core
            .request(mutation(
                &core,
                Operation::AutomationRunNow,
                json!({"id": "auto-outcome"}),
            ))
            .await
            .unwrap_err();
        assert_eq!(err.code, "validation");
        assert!(
            err.message.contains("runs when an email arrives"),
            "{}",
            err.message
        );
        assert!(jobs_of(&core).is_empty());
    }

    #[tokio::test]
    async fn auto_outcome_run_due_at_trigger_plus_settle_secs() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let a: Automation = serde_json::from_value(outcome_flow("auto_confident", false)).unwrap();
        let arrived = now() - 10;
        enqueue_run(
            &mut core.repo().unwrap(),
            &a,
            "k1".into(),
            json!({"kind": "event"}),
            Some(arrived),
        )
        .unwrap();
        assert_eq!(jobs_of(&core)[0].due_at, arrived + i64::from(SETTLE_SECS));
        assert_eq!(SETTLE_SECS, 60);
    }

    #[tokio::test]
    async fn ask_only_outcome_run_due_now() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let a: Automation = serde_json::from_value(outcome_flow("ask_approval", false)).unwrap();
        let arrived = now() + 3_600;
        let before = now();
        enqueue_run(
            &mut core.repo().unwrap(),
            &a,
            "k2".into(),
            json!({"kind": "event"}),
            Some(arrived),
        )
        .unwrap();
        let due = jobs_of(&core)[0].due_at;
        assert!(due >= before && due < before + 60, "due now, not settled");
        // A schedule or manual run of an auto workflow has no trigger to settle after.
        let auto: Automation =
            serde_json::from_value(outcome_flow("auto_confident", false)).unwrap();
        enqueue_run(
            &mut core.repo().unwrap(),
            &auto,
            "k3".into(),
            json!({}),
            None,
        )
        .unwrap();
        let jobs = jobs_of(&core);
        let due = jobs.iter().find(|j| j.key == "k3").unwrap().due_at;
        assert!(due >= before && due < before + 60);
    }

    /// The mail round queues a run of a flow that may send on its own `SETTLE_SECS` after the
    /// trigger mail arrived (its `at`), not after the round saw it; one arrived long ago, and a
    /// flow that only asks, is due now.
    #[tokio::test]
    async fn mail_round_settles_auto_outcome_runs_from_arrival() {
        let due_of = |mode: &'static str, ago: i64| async move {
            let dir = tempfile::tempdir().unwrap();
            let core = core(dir.path());
            seed(&core);
            core.request(mutation(
                &core,
                Operation::AutomationSave,
                outcome_flow(mode, false),
            ))
            .await
            .unwrap();
            core.automations_after_sync().unwrap();
            let mut m = mail("m1", "ann@example.test", false);
            let arrived = now() - ago;
            m.data["at"] = arrived.into();
            core.repo().unwrap().put_record(&m).unwrap();
            let before = now();
            core.automations_after_sync().unwrap();
            let jobs = jobs_of(&core);
            assert_eq!(jobs.len(), 1, "{mode}");
            (jobs[0].due_at, arrived, before)
        };
        let (due, arrived, _) = due_of("auto_confident", 20).await;
        assert_eq!(due, arrived + i64::from(SETTLE_SECS));
        let (due, _, before) = due_of("auto_confident", 600).await;
        assert!(due >= before && due < before + 5, "long arrived: due now");
        let (due, _, before) = due_of("ask_approval", 20).await;
        assert!(due >= before && due < before + 5, "asks: due now");
    }

    /// The schedule round's event path settles from arrival too: an unanswered wait fires long
    /// after the mail arrived, so its automatic run is due now, not a minute after the round.
    #[tokio::test]
    async fn unanswered_round_settles_auto_outcome_runs_from_arrival() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut flow = outcome_flow("auto_confident", false);
        flow["trigger"]["unansweredMins"] = 30.into();
        core.request(mutation(&core, Operation::AutomationSave, flow))
            .await
            .unwrap();
        let t0 = now() - 31 * 60;
        let mut m = mail("m1", "ann@example.test", false);
        m.data["at"] = t0.into();
        m.updated_at = t0;
        core.repo().unwrap().put_record(&m).unwrap();
        let before = now();
        core.automations_round_at(now(), t0 - 60).unwrap();
        let jobs = jobs_of(&core);
        assert_eq!(jobs.len(), 1);
        assert!(
            jobs[0].due_at >= before && jobs[0].due_at < before + 5,
            "due now: {} vs {before}",
            jobs[0].due_at
        );
    }

    /// Saves `data` and says whether the send revision moved.
    fn save_bumps(core: &Core, data: Value) -> bool {
        let revision = || {
            load_autopilot_settings(&core.repo().unwrap(), PERSONAL)
                .unwrap()
                .send_revision
        };
        let before = revision();
        core.automation_op(&mutation(core, Operation::AutomationSave, data))
            .unwrap();
        revision() > before
    }

    #[tokio::test]
    async fn outcome_send_mode_change_bumps_send_revision() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        save_bumps(&core, outcome_flow("auto_confident", false));
        // A label edit leaves a send under way alone.
        let mut renamed = outcome_flow("auto_confident", false);
        renamed["outcomes"][0]["name"] = "Okay".into();
        renamed["outcomes"][0]["replyInstruction"] = "Say yes warmly.".into();
        assert!(!save_bumps(&core, renamed));
        assert!(save_bumps(&core, outcome_flow("ask_approval", false)));
        assert!(save_bumps(&core, outcome_flow("auto_confident", false)));
        // An outcome added or removed changes what may send.
        let mut two = outcome_flow("auto_confident", false);
        let mut extra = two["outcomes"][0].clone();
        extra["id"] = "decline".into();
        two["outcomes"].as_array_mut().unwrap().push(extra);
        assert!(save_bumps(&core, two));
        assert!(save_bumps(&core, outcome_flow("auto_confident", false)));
    }

    #[tokio::test]
    async fn outcome_mention_change_bumps_send_revision() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let with = |email: &str| {
            let mut f = outcome_flow("auto_confident", false);
            f["outcomes"][0]["mention"] = json!({"name": "Ann Lee", "email": email});
            f
        };
        save_bumps(&core, outcome_flow("auto_confident", false));
        assert!(save_bumps(&core, with("ann@example.test")), "mention added");
        assert!(!save_bumps(&core, with("Ann@Example.test")), "same address");
        assert!(
            save_bumps(&core, with("bob@example.test")),
            "mention changed"
        );
        assert!(
            save_bumps(&core, outcome_flow("auto_confident", false)),
            "removed"
        );
    }

    #[tokio::test]
    async fn outcome_approves_request_change_bumps_send_revision() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        save_bumps(&core, outcome_flow("ask_approval", false));
        assert!(save_bumps(&core, outcome_flow("ask_approval", true)));
        assert!(save_bumps(&core, outcome_flow("ask_approval", false)));
    }

    #[tokio::test]
    async fn operations_save_toggle_run_now_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let saved = core
            .request(mutation(&core, Operation::AutomationSave, schedule_json()))
            .await
            .unwrap();
        assert_eq!(saved["record"]["kind"], "automation");
        assert_eq!(saved["record"]["data"]["trigger"]["kind"], "schedule");
        // A mistake comes back as a sentence for the editor and saves nothing.
        let mut bad = event_json();
        bad["trigger"]["senders"] = json!([]);
        let err = core
            .request(mutation(&core, Operation::AutomationSave, bad))
            .await
            .unwrap_err();
        assert_eq!(err.code, "validation");
        assert_eq!(
            err.message,
            "Add at least one sender or domain for this trigger."
        );
        assert_eq!(
            core.repo()
                .unwrap()
                .local_records("personal", "automation")
                .unwrap()
                .len(),
            1
        );

        let off = core
            .request(mutation(
                &core,
                Operation::AutomationToggle,
                json!({"id":"auto-schedule","enabled":false}),
            ))
            .await
            .unwrap();
        assert_eq!(off["record"]["data"]["enabled"], false);

        let run = core
            .request(mutation(
                &core,
                Operation::AutomationRunNow,
                json!({"id":"auto-schedule"}),
            ))
            .await
            .unwrap();
        assert_eq!(run["queued"], true);
        let jobs = jobs_of(&core);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].payload["trigger"]["kind"], "manual");
        // A second run while one is queued is refused, not queued behind it.
        let again = core
            .request(mutation(
                &core,
                Operation::AutomationRunNow,
                json!({"id":"auto-schedule"}),
            ))
            .await
            .unwrap_err();
        assert_eq!(again.message, "This automation is already running.");

        core.request(mutation(
            &core,
            Operation::AutomationDelete,
            json!({"id":"auto-schedule"}),
        ))
        .await
        .unwrap();
        assert!(core
            .repo()
            .unwrap()
            .local_records("personal", "automation")
            .unwrap()
            .is_empty());
        assert_eq!(jobs_of(&core)[0].state, "cancelled");
    }

    #[tokio::test]
    async fn a_missed_schedule_is_caught_up_once_and_the_key_blocks_a_double_enqueue() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        core.request(mutation(&core, Operation::AutomationSave, schedule_json()))
            .await
            .unwrap();
        // Saved a day ago; Connect opened at 09:30 and the 08:45 run was missed.
        let mut record = core
            .repo()
            .unwrap()
            .record("automation", "auto-schedule", None, Some("personal"))
            .unwrap();
        record.updated_at = ts("2026-03-23T00:00:00Z");
        core.repo().unwrap().put_record(&record).unwrap();
        let (now, started) = (ts("2026-03-24T10:00:00Z"), ts("2026-03-24T09:30:00Z"));
        core.automations_round_at(now, started).unwrap();
        core.automations_round_at(now + 15, started).unwrap();
        let jobs = jobs_of(&core);
        assert_eq!(jobs.len(), 1);
        assert_eq!(
            jobs[0].key,
            format!("automation:auto-schedule:{}", ts("2026-03-24T08:45:00Z"))
        );
        assert_eq!(jobs[0].payload["trigger"]["kind"], "catch_up");
        // The same key can never be queued twice, even if the state were lost.
        let a = stored(&core.repo().unwrap(), "auto-schedule").unwrap();
        let key = jobs[0].key.clone();
        enqueue_run(&mut core.repo().unwrap(), &a, key, json!({}), None).unwrap();
        assert_eq!(jobs_of(&core).len(), 1);
    }

    fn seed(core: &Core) {
        let mut r = core.repo().unwrap();
        let c = Connection {
            id: "acct".into(),
            account_key: "acct".into(),
            display_name: "Taylor Reed".into(),
            email: "taylor@example.test".into(),
            user_id: "me-1".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec![
                "Calendars.Read".into(),
                "Mail.Read".into(),
                "Chat.Read".into(),
            ],
            enabled: vec!["calendar".into(), "mail".into(), "chats".into()],
            status: "connected".into(),
            ..Default::default()
        };
        r.save_connection(&c).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some("acct".into());
        r.settings_update(&s).unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.connection_id = Some("acct".into());
        w.sources = json!({"all": true});
        r.save_workspace(&w).unwrap();
    }
    fn mail(id: &str, from: &str, mine: bool) -> Record {
        Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "mail:inbox".into(),
            revision: "v1".into(),
            updated_at: 1,
            data: json!({"channel":"mail","conversationId":format!("c-{id}"),"title":"Q3 budget",
                "from":"Ann","fromAddress":from,"to":[],"isMine":mine,"at":1,"text":"Budget numbers attached"}),
        }
    }

    async fn switch(core: &Arc<Core>, on: bool) {
        core.request(mutation(
            core,
            Operation::SettingsUpdate,
            json!({ "workflows": on }),
        ))
        .await
        .unwrap();
    }

    #[test]
    fn workflows_are_off_until_the_user_turns_them_on() {
        assert!(!Settings::default().workflows);
        // Settings saved before the switch existed, too.
        let old: Settings = serde_json::from_value(json!({"theme": "dark"})).unwrap();
        assert!(!old.workflows);
    }

    /// Off keeps every workflow and starts none: no event or scheduled run, no Run now, no new
    /// one; a queued run is skipped. On again, what came meanwhile is no backlog.
    #[tokio::test]
    async fn switched_off_workflows_are_kept_and_start_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        for a in [event_json(), schedule_json()] {
            core.request(mutation(&core, Operation::AutomationSave, a))
                .await
                .unwrap();
        }
        core.automations_after_sync().unwrap();
        let saved = core.repo().unwrap().local_records(PERSONAL, "automation");
        let saved: Vec<Value> = saved.unwrap().into_iter().map(|r| r.data).collect();
        switch(&core, false).await;
        let put = |m: Record| core.repo().unwrap().put_record(&m).unwrap();
        put(mail("while-off", "pat@epam.com", false));
        core.automations_after_sync().unwrap();
        // Every minute of a week, by the hour: no schedule fires.
        let from = ts("2026-12-07T00:00:00Z");
        for hour in 0..7 * 24 {
            let at = from + hour * 3_600;
            core.automations_round_at(at, at - 60).unwrap();
        }
        assert!(jobs_of(&core).is_empty());
        for (op, data) in [
            (
                Operation::AutomationRunNow,
                json!({"id": event_json()["id"]}),
            ),
            (Operation::AutomationSave, schedule_json()),
            (
                Operation::AutomationToggle,
                json!({"id": event_json()["id"], "enabled": true}),
            ),
            (Operation::AutomationDescribe, json!({"description": "x"})),
            (
                Operation::AutomationTest,
                json!({"automation": event_json(), "list": true}),
            ),
        ] {
            let e = core.request(mutation(&core, op, data)).await.unwrap_err();
            assert_eq!(e.code, "workflows_off");
        }
        let kept = core.repo().unwrap().local_records(PERSONAL, "automation");
        let kept: Vec<Value> = kept.unwrap().into_iter().map(|r| r.data).collect();
        assert_eq!(kept, saved, "kept as they were, still marked on");
        switch(&core, true).await;
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty(), "no backlog");
        put(mail("after", "pat@epam.com", false));
        core.automations_after_sync().unwrap();
        let jobs = jobs_of(&core);
        assert_eq!(jobs.len(), 1);
        // Queued, then switched off before it ran.
        switch(&core, false).await;
        assert_eq!(
            core.run_automation(&{
                let mut r = core.repo().unwrap();
                let far = now() + 3_600;
                r.claim(far).unwrap().unwrap()
            })
            .await
            .unwrap(),
            format!("Skipped: {WORKFLOWS_OFF}")
        );
    }

    #[tokio::test]
    async fn switching_workflows_on_tracks_the_posts_that_came_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed_channels(&core);
        save_flow(&core, client_flow(&[TEAMMATE])).await;
        core.automations_after_sync().unwrap();
        let watched = |core: &Core| {
            let r = core.repo().unwrap();
            graph::watched_channels_with(&r, "acct", None)
                .unwrap()
                .pairs
        };
        assert!(!watched(&core).is_empty());
        switch(&core, false).await;
        assert!(
            watched(&core).is_empty(),
            "no channel is read for a workflow"
        );
        let ask = (CLIENT, "The export page is empty, can you check?");
        put_all(&core, &thread("t", now() - 3_600, &[ask]));
        core.automations_after_sync().unwrap();
        assert!(items(&core).is_empty());
        switch(&core, true).await;
        assert_eq!(items(&core).len(), 1);
    }

    #[tokio::test]
    async fn only_messages_first_seen_after_the_baseline_start_event_runs() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(&core, Operation::AutomationSave, event_json()))
            .await
            .unwrap();
        core.repo()
            .unwrap()
            .put_record(&mail("old", "ann@epam.com", false))
            .unwrap();
        // The first round is only the baseline: the old message starts nothing.
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty());
        core.repo()
            .unwrap()
            .put_record(&mail("mine", "taylor@epam.com", true))
            .unwrap();
        core.repo()
            .unwrap()
            .put_record(&mail("stranger", "x@other.com", false))
            .unwrap();
        core.repo()
            .unwrap()
            .put_record(&mail("new", "pat@epam.com", false))
            .unwrap();
        core.automations_after_sync().unwrap();
        let jobs = jobs_of(&core);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].key, "automation:auto-event:event:new");
        assert_eq!(jobs[0].payload["trigger"]["sourceId"], "new");
        // An edit of a known message is not new.
        core.repo()
            .unwrap()
            .put_record(&mail("old", "ann@epam.com", false))
            .unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(jobs_of(&core).len(), 1);
        // The state is stored without bumping the revision a view fences on.
        let before = core.repo().unwrap().revision().unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(core.repo().unwrap().revision().unwrap(), before);
    }

    /// A Communication Rule for mail from @epam.com that drafts replies.
    fn twin_mail_rule(core: &Core) {
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "rule-epam".into(),
                kind: crate::workspace::twin::KIND_COMM_RULE.into(),
                connection_id: None,
                workspace_id: Some("personal".into()),
                source: "local".into(),
                revision: "v1".into(),
                updated_at: 1,
                data: json!({"id": "rule-epam", "enabled": true, "targetKind": "mail",
                    "targetRef": "@epam.com", "mode": "draft"}),
            })
            .unwrap();
    }
    /// The Twin's settling jobs, as `triggerMessageId`s.
    fn twin_triggers(core: &Core) -> Vec<String> {
        let mut ids: Vec<String> = core
            .repo()
            .unwrap()
            .jobs()
            .unwrap()
            .into_iter()
            .filter(|j| j.kind == crate::workspace::twin::JOB_TWIN_REPLY)
            .map(|j| {
                j.payload["triggerMessageId"]
                    .as_str()
                    .unwrap_or("")
                    .to_string()
            })
            .collect();
        ids.sort();
        ids
    }
    fn twin_activity(core: &Core) -> Vec<Record> {
        core.repo()
            .unwrap()
            .local_records("personal", crate::workspace::twin::KIND_TWIN_ACTIVITY)
            .unwrap()
    }
    /// One sync round's after-sync steps, in the order `execute_job` runs them.
    fn after_sync(core: &Core) {
        core.automations_after_sync().unwrap();
        core.twin_after_sync().unwrap();
    }
    fn fresh_mail(id: &str) -> Record {
        let mut m = mail(id, "pat@epam.com", false);
        m.data["at"] = now().into();
        m.updated_at = now();
        m
    }
    async fn save_outcome_workflow(core: &Arc<Core>) {
        let mut a = event_json();
        a["deliver"] = json!({"today": true});
        a["outcomes"] = json!([{"id": "approve", "name": "Approve", "when": "a budget request",
            "replyInstruction": "Say yes.", "sendMode": "ask_approval"}]);
        core.request(mutation(core, Operation::AutomationSave, a))
            .await
            .unwrap();
    }

    fn track_json() -> Value {
        json!({"stages": [
            {"id": "needs", "label": "Needs you", "kind": "needs_us"},
            {"id": "wait", "label": "Waiting", "kind": "waiting"},
            {"id": "set", "label": "Set", "kind": "done"}],
            "closingPhrases": ["budget set"]})
    }
    /// `event_json` with a Track block (it still drafts replies).
    async fn save_tracked_flow(core: &Arc<Core>) {
        let mut a = event_json();
        a["track"] = track_json();
        core.request(mutation(core, Operation::AutomationSave, a))
            .await
            .unwrap();
    }
    fn items(core: &Core) -> Vec<super::super::tracked::TrackedItem> {
        super::super::tracked::list_tracked(&core.repo().unwrap(), "acct", "personal")
    }
    fn in_conversation(mut m: Record, conv: &str, at: i64) -> Record {
        m.data["conversationId"] = conv.into();
        m.data["at"] = at.into();
        m.updated_at = at;
        m
    }

    #[tokio::test]
    async fn track_only_flow_opens_item_without_run() {
        let dir = tempfile::tempdir().unwrap();
        let runner = Arc::new(FakeRunner::new(vec![]));
        let core = test_core(dir.path(), runner.clone(), ready());
        seed(&core);
        let mut a = event_json();
        a["prompt"] = "".into();
        a["deliver"] = json!({});
        a["track"] = track_json();
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty(), "no run is queued");
        assert!(runner.calls().is_empty());
        let items = items(&core);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].automation_id, "auto-event");
        assert_eq!(items[0].conversation_key, "mail:c-b1");
        assert_eq!(items[0].stage_id, "needs");
        assert_eq!(items[0].last_source_id, "b1");
        assert_eq!(items[0].title, "Q3 budget");
        assert_eq!(items[0].channel, "mail");
    }

    /// The new mail whose full text the next sync round would read.
    fn mail_to_read(core: &Core) -> Vec<String> {
        let wanted = core.new_tracked_mail().unwrap();
        wanted.map_or(vec![], |(_, m)| m.into_iter().map(|m| m.id).collect())
    }

    /// A tracked conversation "c-x" with an unseen mail "q2".
    async fn core_with_new_tracked_mail(dir: &std::path::Path) -> Arc<Core> {
        let core = core(dir);
        seed(&core);
        save_tracked_flow(&core).await;
        core.automations_after_sync().unwrap();
        for id in ["q1", "q2"] {
            core.repo()
                .unwrap()
                .put_record(&in_conversation(fresh_mail(id), "c-x", now()))
                .unwrap();
            if id == "q1" {
                core.automations_after_sync().unwrap();
            }
        }
        assert_eq!(items(&core).len(), 1);
        assert_eq!(mail_to_read(&core), ["q2"]);
        core
    }

    #[tokio::test]
    async fn full_mail_text_is_not_read_while_workflows_are_off() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_with_new_tracked_mail(dir.path()).await;
        switch(&core, false).await;
        assert!(mail_to_read(&core).is_empty());
    }

    #[tokio::test]
    async fn full_mail_text_is_not_read_when_the_workspace_leaves_outlook_out() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_with_new_tracked_mail(dir.path()).await;
        {
            let mut r = core.repo().unwrap();
            let mut w = r.workspace("personal").unwrap();
            w.sources = json!({"calendars": [], "chats": [], "mail": false});
            r.save_workspace(&w).unwrap();
        }
        assert!(mail_to_read(&core).is_empty());
    }

    #[tokio::test]
    async fn full_mail_text_is_not_read_without_the_mail_permission() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_with_new_tracked_mail(dir.path()).await;
        {
            let mut r = core.repo().unwrap();
            let mut c = r.connection("acct").unwrap();
            c.enabled.retain(|s| s != "mail");
            r.save_connection(&c).unwrap();
        }
        assert!(mail_to_read(&core).is_empty());
    }

    #[tokio::test]
    async fn full_mail_text_is_not_read_for_a_deleted_mail() {
        let dir = tempfile::tempdir().unwrap();
        let core = core_with_new_tracked_mail(dir.path()).await;
        let mut m = in_conversation(fresh_mail("q2"), "c-x", now());
        m.data["deleted"] = true.into();
        core.repo().unwrap().put_record(&m).unwrap();
        assert!(mail_to_read(&core).is_empty());
    }

    #[tokio::test]
    async fn their_then_my_reply_same_round_no_run() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        core.automations_after_sync().unwrap();
        let t = now();
        {
            let mut r = core.repo().unwrap();
            r.put_record(&in_conversation(fresh_mail("q1"), "c-x", t - 60))
                .unwrap();
            r.put_record(&in_conversation(
                mail("r1", "taylor@epam.com", true),
                "c-x",
                t - 30,
            ))
            .unwrap();
        }
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty(), "the item ends waiting: no run");
        let now_items = items(&core);
        assert_eq!(now_items.len(), 1);
        assert_eq!(now_items[0].stage_id, "wait");
        assert_eq!(now_items[0].last_source_id, "r1");
        // Their next message needs us again, and runs.
        core.repo()
            .unwrap()
            .put_record(&in_conversation(fresh_mail("q2"), "c-x", t))
            .unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(items(&core)[0].stage_id, "needs");
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, ["automation:auto-event:event:q2"]);
    }

    /// A budget flow whose Approve outcome approves the request and, once its reply is sent,
    /// moves the item to "waiting-operator"; the operator's "budget set" closes it.
    fn move_flow_json() -> Value {
        let mut a = event_json();
        a["deliver"] = json!({"today": true});
        a["outcomes"] = json!([{"id": "approve", "name": "Approve", "when": "a budget request",
            "replyInstruction": "Say yes.", "sendMode": "ask_approval",
            "approvesRequest": true, "moveTo": "waiting-operator"}]);
        a["track"] = json!({"stages": [
            {"id": "needs", "label": "Needs you", "kind": "needs_us"},
            {"id": "wait", "label": "Waiting", "kind": "waiting"},
            {"id": "waiting-operator", "label": "Waiting for the operator", "kind": "waiting"},
            {"id": "set", "label": "Set", "kind": "done"}],
            "ourSide": [{"name": "Olga Operator", "address": "olga@epam.com"}],
            "closingPhrases": ["budget set"]});
        a
    }
    /// The approved Approve run of conversation `mail:<conv>`, stamped `replySentAt`.
    fn put_approved_run(core: &Core, conv: &str, reply_sent_at: i64) {
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: format!("run-{conv}"),
                kind: "automation_run".into(),
                connection_id: None,
                workspace_id: Some(PERSONAL.into()),
                source: "automation".into(),
                revision: "r1".into(),
                updated_at: reply_sent_at,
                data: json!({"automationId": "auto-event", "status": "ok",
                    "startedAt": reply_sent_at - 60, "conversationKey": format!("mail:{conv}"),
                    "outcomeId": "approve", "outcomeReason": "A budget request.",
                    "approvalId": "ap-1", "replySentAt": reply_sent_at}),
            })
            .unwrap();
    }
    /// Saves the move flow and opens its item on a request in `conv` at `at`.
    async fn opened_move_item(core: &Arc<Core>, conv: &str, at: i64) {
        seed(core);
        core.request(mutation(core, Operation::AutomationSave, move_flow_json()))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        core.repo()
            .unwrap()
            .put_record(&in_conversation(fresh_mail("q1"), conv, at))
            .unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(items(core)[0].stage_id, "needs");
    }

    #[tokio::test]
    async fn sync_round_move_to_after_approved_send() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let t = now();
        opened_move_item(&core, "c-x", t - 300).await;
        put_approved_run(&core, "c-x", t - 100);
        {
            let mut r = core.repo().unwrap();
            // Sent before the stamp: not the approved reply, so `onMyReply`.
            r.put_record(&in_conversation(
                mail("r0", "taylor@epam.com", true),
                "c-x",
                t - 150,
            ))
            .unwrap();
        }
        core.automations_after_sync().unwrap();
        assert_eq!(items(&core)[0].stage_id, "wait");
        core.repo()
            .unwrap()
            .put_record(&in_conversation(
                mail("r1", "taylor@epam.com", true),
                "c-x",
                t - 90,
            ))
            .unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(items(&core)[0].stage_id, "waiting-operator");
        // Only the first own message at or after the stamp moves there.
        core.repo()
            .unwrap()
            .put_record(&in_conversation(
                mail("r2", "taylor@epam.com", true),
                "c-x",
                t - 60,
            ))
            .unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(items(&core)[0].stage_id, "wait");
    }

    #[tokio::test]
    async fn approved_reply_sent_just_before_stamp_write_still_moves() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let t = now();
        opened_move_item(&core, "c-x", t - 300).await;
        // `replySentAt` is taken before the dispatch; the stamp lands a few seconds after Graph
        // gave the reply its sent time (t - 97), which is still at or after `replySentAt`.
        put_approved_run(&core, "c-x", t - 100);
        core.repo()
            .unwrap()
            .put_record(&in_conversation(
                mail("r1", "taylor@epam.com", true),
                "c-x",
                t - 97,
            ))
            .unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(items(&core)[0].stage_id, "waiting-operator");
    }

    #[tokio::test]
    async fn sync_round_approved_and_closing_in_one_batch_both_orders() {
        for closing_first in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let core = core(dir.path());
            let t = now();
            opened_move_item(&core, "c-x", t - 300).await;
            put_approved_run(&core, "c-x", t - 100);
            let reply = in_conversation(mail("r1", "taylor@epam.com", true), "c-x", t - 90);
            let mut closing = in_conversation(mail("o1", "olga@epam.com", false), "c-x", t - 30);
            closing.data["text"] = "Budget set, thanks".into();
            let batch = if closing_first {
                [closing, reply]
            } else {
                [reply, closing]
            };
            {
                let mut r = core.repo().unwrap();
                for m in &batch {
                    r.put_record(m).unwrap();
                }
            }
            core.automations_after_sync().unwrap();
            let item = items(&core).remove(0);
            assert_eq!(item.stage_id, "set", "closing first: {closing_first}");
            // The flag's predicate: an approved send of an "approves a request" outcome
            // went out before the item was done.
            let index =
                super::super::approval::ApprovalIndex::load(&core.repo().unwrap(), PERSONAL)
                    .unwrap();
            let sent = index.approved_request_sends("auto-event", "mail:c-x");
            assert!(
                sent.iter().any(|&s| item.done_at.is_some_and(|d| s <= d)),
                "closing first: {closing_first}: {sent:?} {:?}",
                item.done_at
            );
        }
    }

    /// What the window reads for an outcome with "after this reply, move to": the saved
    /// budget flow. Regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixture`.
    #[tokio::test]
    async fn contract_fixture_matches_an_outcome_with_move_to() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(&core, Operation::AutomationSave, move_flow_json()))
            .await
            .unwrap();
        let saved = core
            .repo()
            .unwrap()
            .record("automation", "auto-event", None, Some(PERSONAL))
            .unwrap();
        assert_eq!(saved.data["outcomes"][0]["moveTo"], "waiting-operator");
        let mut v = serde_json::to_value(&saved).unwrap();
        v["revision"] = "rev-1".into();
        v["updatedAt"] = 1_795_000_500.into();
        crate::plugins::testkit::contract_fixture(
            "automation-outcome-move.json",
            &json!({"automation": v}),
        );
    }

    /// Run by hand: `cargo test measure_tracking_pass_2000_runs -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn measure_tracking_pass_2000_runs() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("w.db")).unwrap();
        let t = now();
        let mut flows = Vec::new();
        for f in 0..50 {
            let mut a: Automation = serde_json::from_value(move_flow_json()).unwrap();
            a.id = format!("flow-{f}");
            r.put_record(&Record {
                id: a.id.clone(),
                kind: "automation".into(),
                connection_id: None,
                workspace_id: Some(PERSONAL.into()),
                source: "local".into(),
                revision: "r".into(),
                updated_at: t,
                data: serde_json::to_value(&a).unwrap(),
            })
            .unwrap();
            let item = TrackedItem {
                automation_id: a.id.clone(),
                conversation_key: format!("mail:c-{f}"),
                stage_id: "needs".into(),
                last_message_at: t - 500,
                last_source_id: format!("q-{f}"),
                ..Default::default()
            };
            tracked::save_tracked(&mut r, "acct", PERSONAL, &item).unwrap();
            flows.push(a);
        }
        for i in 0..2000 {
            let f = i % 50;
            r.put_record(&Record {
                id: format!("run-{i}"),
                kind: "automation_run".into(),
                connection_id: None,
                workspace_id: Some(PERSONAL.into()),
                source: "automation".into(),
                revision: "r".into(),
                updated_at: t,
                data: json!({"automationId": format!("flow-{f}"), "status": "ok",
                    "startedAt": t - 400 + (i as i64 / 50), "conversationKey": format!("mail:c-{f}"),
                    "outcomeId": "approve", "outcomeReason": "why", "approvalId": format!("ap-{i}"),
                    "replySentAt": t - 300 + (i as i64 / 50)}),
            })
            .unwrap();
        }
        let msgs: Vec<MessageIn> = (0..50)
            .map(|f| MessageIn {
                id: format!("m-{f}"),
                channel: "mail".into(),
                is_mine: true,
                at: t - 100,
                conversation: format!("mail:c-{f}"),
                text: "Approved.".into(),
                ..MessageIn::default()
            })
            .collect();
        let batch = EventBatch {
            new_messages: &msgs,
            ..EventBatch::default()
        };
        let started = std::time::Instant::now();
        track_round(&mut r, "acct", &flows, &batch).unwrap();
        let took = started.elapsed();
        println!("tracking pass, 50 flows, 2000 runs: {took:?}");
        let moved = tracked::list_tracked(&r, "acct", PERSONAL)
            .into_iter()
            .filter(|i| i.stage_id == "waiting-operator")
            .count();
        assert_eq!(moved, 50);
    }

    #[tokio::test]
    async fn baseline_round_opens_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        core.repo().unwrap().put_record(&fresh_mail("old")).unwrap();
        core.automations_after_sync().unwrap();
        assert!(items(&core).is_empty(), "no backfill on the baseline");
        core.repo().unwrap().put_record(&fresh_mail("new")).unwrap();
        core.automations_after_sync().unwrap();
        let keys: Vec<String> = items(&core)
            .into_iter()
            .map(|i| i.conversation_key)
            .collect();
        assert_eq!(keys, ["mail:c-new"]);
    }

    #[tokio::test]
    async fn quiet_round_deletes_old_done_items() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        core.automations_after_sync().unwrap();
        let t = now();
        let item = |key: &str, stage: &str, done: Option<i64>| super::super::tracked::TrackedItem {
            automation_id: "auto-event".into(),
            conversation_key: key.into(),
            stage_id: stage.into(),
            stage_since: done.unwrap_or(t),
            opened_at: t - 20 * 86_400,
            last_message_at: done.unwrap_or(t),
            last_source_id: format!("{key}-m"),
            done_at: done,
            ..Default::default()
        };
        {
            let mut r = core.repo().unwrap();
            for i in [
                item("mail:old", "set", Some(t - 8 * 86_400)),
                item("mail:recent", "set", Some(t - 86_400)),
                item("mail:open", "needs", None),
            ] {
                super::super::tracked::save_tracked(&mut r, "acct", "personal", &i).unwrap();
            }
        }
        // No new message this round: the old done item still goes.
        core.automations_after_sync().unwrap();
        let mut keys: Vec<String> = items(&core)
            .into_iter()
            .map(|i| i.conversation_key)
            .collect();
        keys.sort();
        assert_eq!(keys, ["mail:open", "mail:recent"]);
    }

    /// `save_tracked_flow` whose Approve outcome approves the request.
    async fn save_flag_flow(core: &Arc<Core>) {
        let mut a = event_json();
        a["deliver"] = json!({"today": true});
        a["outcomes"] = json!([{"id": "approve", "name": "Approve", "when": "a budget request",
            "replyInstruction": "Say yes.", "sendMode": "ask_approval", "approvesRequest": true}]);
        a["track"] = track_json();
        core.request(mutation(core, Operation::AutomationSave, a))
            .await
            .unwrap();
    }
    /// An item of `auto-event` in "set" since `done`, by the sync or (`own`) by the user.
    fn put_done(core: &Core, key: &str, done: i64, own: bool, cleared: Option<i64>) {
        let item = super::super::tracked::TrackedItem {
            automation_id: "auto-event".into(),
            conversation_key: key.into(),
            stage_id: if own { "needs" } else { "set" }.into(),
            stage_since: done,
            opened_at: done - 86_400,
            last_message_at: done,
            last_source_id: format!("{key}-m"),
            manual_stage_id: own.then(|| "set".into()),
            manual_at: own.then_some(done),
            done_at: Some(done),
            flag_cleared_at: cleared,
            ..Default::default()
        };
        let mut r = core.repo().unwrap();
        super::super::tracked::save_tracked(&mut r, "acct", "personal", &item).unwrap();
    }
    fn item_keys(core: &Core) -> Vec<String> {
        let mut keys: Vec<String> = items(core)
            .into_iter()
            .map(|i| i.conversation_key)
            .collect();
        keys.sort();
        keys
    }
    async fn tracked_flag_clear(core: &Arc<Core>, data: Value) -> Result<Value> {
        core.request(mutation(core, Operation::TrackedFlagClear, data))
            .await
    }

    #[tokio::test]
    async fn flagged_done_not_hidden_or_deleted_until_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_flag_flow(&core).await;
        core.automations_after_sync().unwrap();
        let t = now();
        put_done(&core, "mail:flag", t - 8 * 86_400, false, None);
        put_done(&core, "mail:own", t - 8 * 86_400, true, None);
        core.automations_after_sync().unwrap();
        assert_eq!(item_keys(&core), ["mail:flag"], "the flagged item stays");
        tracked_flag_clear(&core, json!({"itemId": "mail:flag"}))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(
            item_keys(&core),
            ["mail:flag"],
            "kept 7 days from the clear"
        );
        put_done(
            &core,
            "mail:flag",
            t - 9 * 86_400,
            false,
            Some(t - 6 * 86_400),
        );
        core.automations_after_sync().unwrap();
        assert_eq!(item_keys(&core), ["mail:flag"]);
        put_done(
            &core,
            "mail:flag",
            t - 9 * 86_400,
            false,
            Some(t - 8 * 86_400),
        );
        core.automations_after_sync().unwrap();
        assert!(
            item_keys(&core).is_empty(),
            "7 days after the clear it goes"
        );
    }

    #[tokio::test]
    async fn tracked_flag_clear_stale_revision_refused() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_flag_flow(&core).await;
        put_done(&core, "mail:c-x", now() - 60, false, None);
        let mut req = mutation(
            &core,
            Operation::TrackedFlagClear,
            json!({"itemId": "mail:c-x"}),
        );
        req.expected_revision = Some(req.expected_revision.unwrap() - 1);
        let err = core.request(req).await.unwrap_err();
        assert_eq!(err.code, "stale_view");
        assert_eq!(items(&core)[0].flag_cleared_at, None);
    }

    #[tokio::test]
    async fn tracked_flag_clear_writes_only_flag_cleared_at() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_flag_flow(&core).await;
        put_done(&core, "mail:c-x", now() - 60, false, None);
        let before = items(&core).remove(0);
        let err = tracked_flag_clear(&core, json!({"itemId": "mail:gone"}))
            .await
            .unwrap_err();
        assert_eq!(err.code, "not_found");
        tracked_flag_clear(&core, json!({"itemId": "mail:c-x"}))
            .await
            .unwrap();
        let after = items(&core).remove(0);
        assert!(after
            .flag_cleared_at
            .is_some_and(|c| c >= before.done_at.unwrap()));
        let mut rest = after.clone();
        rest.flag_cleared_at = None;
        assert_eq!(rest, before, "nothing but flagClearedAt changed");
        assert!(
            core.repo()
                .unwrap()
                .jobs()
                .unwrap()
                .iter()
                .all(|j| j.kind != "notification"),
            "no notification"
        );
    }

    fn put_item(core: &Core, key: &str, stage: &str) {
        let t = now();
        let item = super::super::tracked::TrackedItem {
            automation_id: "auto-event".into(),
            conversation_key: key.into(),
            stage_id: stage.into(),
            stage_since: t - 100,
            opened_at: t - 200,
            last_message_at: t - 100,
            last_source_id: "m-1".into(),
            title: "Q3 budget".into(),
            channel: "mail".into(),
            ..Default::default()
        };
        let mut r = core.repo().unwrap();
        super::super::tracked::save_tracked(&mut r, "acct", "personal", &item).unwrap();
    }
    async fn tracked_move(core: &Arc<Core>, data: Value) -> Result<Value> {
        core.request(mutation(core, Operation::TrackedMove, data))
            .await
    }

    #[tokio::test]
    async fn tracked_move_rejects_unknown_stage() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        put_item(&core, "mail:c-x", "needs");
        let err = tracked_move(&core, json!({"itemId": "mail:c-x", "stageId": "nope"}))
            .await
            .unwrap_err();
        assert_eq!(err.code, "validation");
        let err = tracked_move(&core, json!({"itemId": "mail:gone", "stageId": "wait"}))
            .await
            .unwrap_err();
        assert_eq!(err.code, "not_found");
        assert_eq!(items(&core)[0].manual_stage_id, None);
    }

    #[tokio::test]
    async fn tracked_move_stale_revision_refused() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        put_item(&core, "mail:c-x", "needs");
        let mut req = mutation(
            &core,
            Operation::TrackedMove,
            json!({"itemId": "mail:c-x", "stageId": "wait"}),
        );
        req.expected_revision = Some(req.expected_revision.unwrap() - 1);
        let err = core.request(req).await.unwrap_err();
        assert_eq!(err.code, "stale_view");
        assert_eq!(items(&core)[0].manual_stage_id, None);
    }

    #[tokio::test]
    async fn tracked_move_writes_only_manual_fields() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        put_item(&core, "mail:c-x", "needs");
        let before = items(&core).remove(0);
        tracked_move(&core, json!({"itemId": "mail:c-x", "stageId": "wait"}))
            .await
            .unwrap();
        let moved = items(&core).remove(0);
        assert_eq!(moved.manual_stage_id.as_deref(), Some("wait"));
        assert!(moved.manual_at.is_some());
        assert_eq!(moved.done_at, None);
        let mut rest = moved.clone();
        rest.manual_stage_id = None;
        rest.manual_at = None;
        assert_eq!(rest, before, "nothing but the manual fields changed");
        tracked_move(&core, json!({"itemId": "mail:c-x", "done": true}))
            .await
            .unwrap();
        let done = items(&core).remove(0);
        assert_eq!(done.manual_stage_id.as_deref(), Some("set"));
        assert!(done.done_at.is_some());
        assert_eq!(done.stage_id, "needs");
        assert_eq!(done.last_source_id, before.last_source_id);
    }

    /// A task the workflow linked to the conversation `key` (as an `addTask` outcome makes).
    fn link_task(core: &Core, id: &str, key: &str) {
        let body = json!({"id": id, "text": "Approve: Q3 budget", "status": "todo",
            "conversationKey": key, "automationId": "auto-event"});
        let _folders = core.meeting_lock();
        crate::workspace::tasks::task_save(&mut core.repo().unwrap(), "personal", &body, now())
            .unwrap();
    }
    fn task_status(core: &Core, id: &str) -> String {
        let r = core.repo().unwrap();
        let t = r
            .local_records("personal", crate::workspace::tasks::KIND)
            .unwrap()
            .into_iter()
            .find(|t| t.id == id)
            .unwrap();
        crate::workspace::tasks::status_of(&t.data).to_string()
    }

    #[tokio::test]
    async fn done_by_message_completes_linked_task() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        core.automations_after_sync().unwrap();
        let t = now();
        core.repo()
            .unwrap()
            .put_record(&in_conversation(fresh_mail("q1"), "c-x", t - 60))
            .unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(items(&core)[0].stage_id, "needs");
        link_task(&core, "t1", "mail:c-x");
        link_task(&core, "t-other", "mail:c-y");
        let mut closing = in_conversation(mail("r1", "taylor@epam.com", true), "c-x", t - 30);
        closing.data["text"] = "Budget set for Q3.".into();
        core.repo().unwrap().put_record(&closing).unwrap();
        core.automations_after_sync().unwrap();
        assert_eq!(items(&core)[0].stage_id, "set");
        assert_eq!(task_status(&core, "t1"), "done");
        assert_eq!(
            task_status(&core, "t-other"),
            "todo",
            "another conversation's task"
        );
    }

    #[tokio::test]
    async fn manual_move_to_done_completes_linked_task() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        // Moved on the Workflows page.
        put_item(&core, "mail:c-x", "needs");
        link_task(&core, "t1", "mail:c-x");
        tracked_move(&core, json!({"itemId": "mail:c-x", "stageId": "wait"}))
            .await
            .unwrap();
        assert_eq!(task_status(&core, "t1"), "todo", "waiting is not done");
        tracked_move(&core, json!({"itemId": "mail:c-x", "stageId": "set"}))
            .await
            .unwrap();
        assert_eq!(task_status(&core, "t1"), "done");
        // Done in the Inbox.
        put_item(&core, "mail:c-y", "needs");
        link_task(&core, "t2", "mail:c-y");
        core.tracked_inbox_move("acct", "mail:c-y", StageKind::Done)
            .unwrap();
        assert_eq!(task_status(&core, "t2"), "done");
    }

    #[tokio::test]
    async fn undo_done_does_not_reopen_task() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        put_item(&core, "mail:c-x", "needs");
        link_task(&core, "t1", "mail:c-x");
        core.tracked_inbox_move("acct", "mail:c-x", StageKind::Done)
            .unwrap();
        assert_eq!(task_status(&core, "t1"), "done");
        core.tracked_inbox_undo_done("acct", "mail:c-x").unwrap();
        assert_eq!(items(&core)[0].manual_stage_id, None);
        assert_eq!(task_status(&core, "t1"), "done");
    }

    #[tokio::test]
    async fn deleting_flow_releases_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        put_item(&core, "mail:c-x", "needs");
        // Removing the Track block releases the conversation.
        core.request(mutation(&core, Operation::AutomationSave, event_json()))
            .await
            .unwrap();
        assert!(items(&core).is_empty());
        save_tracked_flow(&core).await;
        put_item(&core, "mail:c-x", "needs");
        core.request(mutation(
            &core,
            Operation::AutomationDelete,
            json!({"id": "auto-event"}),
        ))
        .await
        .unwrap();
        assert!(items(&core).is_empty());
    }

    #[tokio::test]
    async fn switched_off_owner_keeps_item() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        put_item(&core, "mail:c-x", "needs");
        core.request(mutation(
            &core,
            Operation::AutomationToggle,
            json!({"id": "auto-event", "enabled": false}),
        ))
        .await
        .unwrap();
        assert_eq!(items(&core).len(), 1, "hidden, not deleted");
    }

    #[tokio::test]
    async fn their_acknowledgement_on_needs_us_item_queues_no_run() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        core.automations_after_sync().unwrap();
        put_item(&core, "mail:c-x", "needs");
        let mut thanks = in_conversation(fresh_mail("ack"), "c-x", now());
        thanks.data["text"] = "Thanks!".into();
        core.repo().unwrap().put_record(&thanks).unwrap();
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty(), "an acknowledgement is no event");
        assert_eq!(items(&core)[0].stage_id, "needs");
        // A real message in the same conversation still runs.
        core.repo()
            .unwrap()
            .put_record(&in_conversation(fresh_mail("q"), "c-x", now() + 1))
            .unwrap();
        core.automations_after_sync().unwrap();
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, ["automation:auto-event:event:q"]);
    }

    #[tokio::test]
    async fn closing_phrase_past_the_preview_is_read_from_the_own_text() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        core.automations_after_sync().unwrap();
        put_item(&core, "mail:c-x", "needs");
        let mut mine = in_conversation(mail("r1", "taylor@epam.com", true), "c-x", now());
        mine.data["text"] = "Thanks for the numbers, I went through each line".into();
        {
            let mut r = core.repo().unwrap();
            r.put_record(&mine).unwrap();
            crate::workspace::message_text::store(
                &mut r,
                &mine,
                "Thanks for the numbers, I went through each line.\n\nBudget set for Q3.",
            )
            .unwrap();
        }
        core.automations_after_sync().unwrap();
        assert_eq!(items(&core)[0].stage_id, "set", "the closing phrase counts");
    }

    #[tokio::test]
    async fn removing_a_stage_puts_its_items_back_in_a_stage() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        put_item(&core, "mail:c-x", "wait");
        put_item(&core, "mail:c-y", "needs");
        tracked_move(&core, json!({"itemId": "mail:c-y", "stageId": "wait"}))
            .await
            .unwrap();
        let mut a = event_json();
        a["track"] = track_json();
        a["track"]["stages"]
            .as_array_mut()
            .unwrap()
            .retain(|s| s["id"] != "wait");
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        let mut now_items = items(&core);
        now_items.sort_by(|a, b| a.conversation_key.cmp(&b.conversation_key));
        assert_eq!(now_items[0].stage_id, "needs", "the removed stage's item");
        assert_eq!(now_items[0].done_at, None);
        assert_eq!(now_items[1].stage_id, "needs");
        assert_eq!(
            now_items[1].manual_stage_id, None,
            "the manual stage is gone too"
        );
        assert!(tracked_skip(&core.repo().unwrap(), "acct", now())
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn run_now_refuses_a_track_only_flow() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut a = event_json();
        a["prompt"] = "".into();
        a["deliver"] = json!({});
        a["track"] = track_json();
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        let err = core
            .request(mutation(
                &core,
                Operation::AutomationRunNow,
                json!({"id": "auto-event"}),
            ))
            .await
            .unwrap_err();
        assert_eq!(err.code, "validation");
        assert!(jobs_of(&core).is_empty());
    }

    #[tokio::test]
    async fn unanswered_tick_skips_a_waiting_tracked_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut a = event_json();
        a["trigger"]["unansweredMins"] = 30.into();
        a["track"] = track_json();
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        let t0 = now() - 31 * 60;
        {
            let mut r = core.repo().unwrap();
            r.put_record(&in_conversation(fresh_mail("w"), "c-w", t0))
                .unwrap();
            r.put_record(&in_conversation(fresh_mail("n"), "c-n", t0))
                .unwrap();
        }
        put_item(&core, "mail:c-w", "wait");
        put_item(&core, "mail:c-n", "needs");
        core.automations_round_at(now(), t0 - 60).unwrap();
        assert_eq!(
            keys_of(&core, "automation:auto-event:"),
            vec!["automation:auto-event:event:n".to_string()],
            "only the conversation that needs us"
        );
    }

    #[tokio::test]
    async fn tracked_critical_row_starts_no_critical_run() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut tracking = event_json();
        tracking["track"] = track_json();
        tracking["track"]["critical"] = true.into();
        core.request(mutation(&core, Operation::AutomationSave, tracking))
            .await
            .unwrap();
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            json!({"id":"auto-crit","name":"Critical triage","enabled":true,
                "trigger":{"kind":"event","event":"critical","unansweredMins":30},
                "prompt":"Triage this.","deliver":{"notify":true}}),
        ))
        .await
        .unwrap();
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "rule-1".into(),
                kind: "rule".into(),
                connection_id: None,
                workspace_id: Some("personal".into()),
                source: "local".into(),
                revision: "v1".into(),
                updated_at: 1,
                data: json!({"enabled":true,"lane":"critical","keyword":"outage"}),
            })
            .unwrap();
        let t0 = now() - 31 * 60;
        {
            let mut r = core.repo().unwrap();
            for (id, conv) in [("tracked", "c-t"), ("plain", "c-p")] {
                let mut m = in_conversation(mail(id, "ops@other.com", false), conv, t0);
                m.data["text"] = "Production outage in progress".into();
                r.put_record(&m).unwrap();
            }
        }
        let t = now();
        let item = super::super::tracked::TrackedItem {
            automation_id: "auto-event".into(),
            conversation_key: "mail:c-t".into(),
            stage_id: "needs".into(),
            stage_since: t0,
            opened_at: t0 - 1,
            last_message_at: t,
            last_source_id: "tracked".into(),
            ..Default::default()
        };
        super::super::tracked::save_tracked(&mut core.repo().unwrap(), "acct", "personal", &item)
            .unwrap();
        core.automations_round_at(t, t0 - 60).unwrap();
        assert_eq!(
            keys_of(&core, "automation:auto-crit:"),
            vec!["automation:auto-crit:event:plain".to_string()],
            "a tracked-critical row is display only"
        );
    }

    #[tokio::test]
    async fn a_queued_outcome_run_takes_the_mail_from_the_communication_rule() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        twin_mail_rule(&core);
        save_outcome_workflow(&core).await;
        after_sync(&core);
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        after_sync(&core);
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, ["automation:auto-event:event:b1"]);
        assert!(twin_triggers(&core).is_empty(), "the rule drafts nothing");
        let activity = twin_activity(&core);
        assert_eq!(activity.len(), 1);
        assert_eq!(activity[0].data["triggerMessageId"], "b1");
        assert_eq!(activity[0].data["outcome"], "skipped");
        assert_eq!(
            activity[0].data["why"],
            "Handled by workflow Draft replies to Ann."
        );
        // The claim lasts one round: a later mail the workflow does not take goes to the rule.
        let mut lunch = fresh_mail("o1");
        lunch.data["title"] = "Lunch".into();
        lunch.data["text"] = "Lunch on Friday?".into();
        core.repo().unwrap().put_record(&lunch).unwrap();
        after_sync(&core);
        assert_eq!(jobs_of(&core).len(), 1);
        assert_eq!(twin_triggers(&core), ["o1"]);
    }

    #[tokio::test]
    async fn a_to_recipient_filter_fires_on_mail_to_the_account_and_not_on_cc() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut a = event_json();
        a["trigger"]["recipientFilter"] = "to".into();
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        let addr = |a: &str| json!({"emailAddress": {"address": a}});
        let mut cc_only = fresh_mail("cc-only");
        cc_only.data["to"] = json!([addr("someone@epam.com")]);
        cc_only.data["cc"] = json!([addr("Taylor@Example.test")]);
        let mut to_me = fresh_mail("to-me");
        to_me.data["conversationId"] = "c-to-me".into();
        to_me.data["to"] = json!([addr("Taylor@Example.test")]);
        for m in [&cc_only, &to_me] {
            core.repo().unwrap().put_record(m).unwrap();
        }
        core.automations_after_sync().unwrap();
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, ["automation:auto-event:event:to-me"]);
    }

    #[tokio::test]
    async fn a_held_back_outcome_match_is_claimed_so_only_the_workflow_replies() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        twin_mail_rule(&core);
        save_outcome_workflow(&core).await;
        after_sync(&core);
        for id in ["b1", "b2"] {
            core.repo().unwrap().put_record(&fresh_mail(id)).unwrap();
        }
        // One run starts; the other mail is held back, and the workflow still claims it, so
        // the rule drafts neither (requester decision on CR-004).
        after_sync(&core);
        let jobs = jobs_of(&core);
        assert_eq!(jobs.len(), 1);
        let queued = jobs[0].payload["trigger"]["sourceId"]
            .as_str()
            .unwrap()
            .to_string();
        let held = if queued == "b1" { "b2" } else { "b1" };
        assert!(twin_triggers(&core).is_empty(), "the rule drafts nothing");
        let activity = twin_activity(&core);
        assert_eq!(activity.len(), 2);
        let why = |id: &str| {
            activity
                .iter()
                .find(|a| a.data["triggerMessageId"] == id)
                .map(|a| (a.data["outcome"].clone(), a.data["why"].clone()))
                .unwrap()
        };
        assert_eq!(
            why(&queued),
            (
                json!("skipped"),
                json!("Handled by workflow Draft replies to Ann.")
            )
        );
        assert_eq!(
            why(held),
            (
                json!("skipped"),
                json!("Held back for workflow Draft replies to Ann; it starts on a later round.")
            )
        );
        // The later round offers the held mail again: exactly one run for it, still no draft.
        {
            let mut r = core.repo().unwrap();
            for mut job in r.jobs().unwrap() {
                job.state = "succeeded".into();
                r.save_job(&job).unwrap();
            }
        }
        core.automations_round_at(now() + 15, now() - 60).unwrap();
        after_sync(&core);
        let held_runs: Vec<Job> = jobs_of(&core)
            .into_iter()
            .filter(|j| j.payload["trigger"]["sourceId"] == held)
            .collect();
        assert_eq!(held_runs.len(), 1);
        assert!(twin_triggers(&core).is_empty());
        assert_eq!(twin_activity(&core).len(), 2);
    }

    /// Puts a meaning-pending entry for `flow` and `source` into the stored state.
    fn wait_for_meaning(core: &Core, flow: &str, source: &str) {
        let mut r = core.repo().unwrap();
        let jobs = r.jobs().unwrap();
        let mut state = load_state(&r, &jobs);
        state.pending.entry(flow.into()).or_default().push(Pending {
            source_id: source.into(),
            reason: PendingReason::Meaning,
            since: now(),
            version: None,
            conversation: String::new(),
        });
        save_state(&mut r, &state).unwrap();
    }
    fn stored_state(core: &Core) -> State {
        let r = core.repo().unwrap();
        let jobs = r.jobs().unwrap();
        load_state(&r, &jobs)
    }
    fn yes_for(flow: &'static str, source: &'static str) -> impl Fn(&str, &str) -> Option<bool> {
        move |f, s| (f == flow && s == source).then_some(true)
    }

    #[tokio::test]
    async fn round_runs_with_released_pending_and_no_new_messages() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(&core, Operation::AutomationSave, event_json()))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        wait_for_meaning(&core, "auto-event", "b1");
        // Still waiting for its judgment: the new mail starts nothing.
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty());
        // An idle round with nothing judged changes nothing.
        core.automations_after_sync_with(&|_, _| None).unwrap();
        assert!(jobs_of(&core).is_empty());
        assert_eq!(stored_state(&core).pending["auto-event"].len(), 1);
        // The judgment releases it: the round runs though nothing new arrived.
        core.automations_after_sync_with(&yes_for("auto-event", "b1"))
            .unwrap();
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, ["automation:auto-event:event:b1"]);
        assert!(stored_state(&core).pending.is_empty());
        // Released once: a later round does not run it again.
        core.automations_after_sync_with(&yes_for("auto-event", "b1"))
            .unwrap();
        assert_eq!(jobs_of(&core).len(), 1);
    }

    #[tokio::test]
    async fn a_judged_no_drops_the_waiting_message_without_a_run() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(&core, Operation::AutomationSave, event_json()))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        wait_for_meaning(&core, "auto-event", "b1");
        core.automations_after_sync().unwrap();
        core.automations_after_sync_with(&|_, _| Some(false))
            .unwrap();
        assert!(jobs_of(&core).is_empty());
        assert!(stored_state(&core).pending.is_empty());
    }

    #[tokio::test]
    async fn released_pending_feeds_track_round_and_match_event_batch() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_tracked_flow(&core).await;
        core.automations_after_sync().unwrap();
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        wait_for_meaning(&core, "auto-event", "b1");
        // Waiting: no tracked item opens and no run starts.
        core.automations_after_sync().unwrap();
        assert!(items(&core).is_empty());
        assert!(jobs_of(&core).is_empty());
        // Released: the tracking pass opens the item and the run starts, in one round.
        core.automations_after_sync_with(&yes_for("auto-event", "b1"))
            .unwrap();
        let items = items(&core);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].conversation_key, "mail:c-b1");
        assert_eq!(items[0].last_source_id, "b1");
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, ["automation:auto-event:event:b1"]);
    }

    #[tokio::test]
    async fn a_release_for_one_flow_is_not_offered_to_another() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(&core, Operation::AutomationSave, event_json()))
            .await
            .unwrap();
        let mut other = event_json();
        other["id"] = "auto-other".into();
        other["name"] = "Other".into();
        core.request(mutation(&core, Operation::AutomationSave, other))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        wait_for_meaning(&core, "auto-event", "b1");
        // The other flow does not wait: it runs on the new mail.
        core.automations_after_sync().unwrap();
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, ["automation:auto-other:event:b1"]);
        {
            let mut r = core.repo().unwrap();
            for mut job in r.jobs().unwrap() {
                job.state = "succeeded".into();
                r.save_job(&job).unwrap();
            }
        }
        core.automations_after_sync_with(&yes_for("auto-event", "b1"))
            .unwrap();
        let mut keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "automation:auto-event:event:b1",
                "automation:auto-other:event:b1"
            ]
        );
    }

    #[tokio::test]
    async fn meaning_pending_of_outcome_flow_is_claimed() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        twin_mail_rule(&core);
        save_outcome_workflow(&core).await;
        after_sync(&core);
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        wait_for_meaning(&core, "auto-event", "b1");
        after_sync(&core);
        assert!(jobs_of(&core).is_empty(), "waiting starts no run");
        assert!(twin_triggers(&core).is_empty(), "the rule drafts nothing");
        let activity = twin_activity(&core);
        assert_eq!(activity.len(), 1);
        assert_eq!(
            activity[0].data["why"],
            "Held back for workflow Draft replies to Ann; it starts on a later round."
        );
    }

    /// A message a judgment releases runs for its flow even when the user flagged it in the
    /// same round.
    #[tokio::test]
    async fn a_released_message_flagged_the_same_round_still_runs() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(&core, Operation::AutomationSave, event_json()))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        wait_for_meaning(&core, "auto-event", "b1");
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty());
        let mut flagged = fresh_mail("b1");
        flagged.data["flagged"] = true.into();
        core.repo().unwrap().put_record(&flagged).unwrap();
        core.automations_after_sync_with(&yes_for("auto-event", "b1"))
            .unwrap();
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, ["automation:auto-event:event:b1"]);
    }

    /// A mail an outcome workflow held for its meaning and then judged not relevant goes back
    /// to the Communication Rule, which skipped it while it waited.
    #[tokio::test]
    async fn a_judged_no_hands_the_mail_back_to_the_rule() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        twin_mail_rule(&core);
        save_outcome_workflow(&core).await;
        after_sync(&core);
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        wait_for_meaning(&core, "auto-event", "b1");
        after_sync(&core);
        assert!(twin_triggers(&core).is_empty(), "held while it waits");
        core.automations_after_sync_with(&|_, _| Some(false))
            .unwrap();
        core.twin_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty());
        assert_eq!(twin_triggers(&core), ["b1"], "the rule handles it now");
    }

    /// Mail an outcome workflow held while it waited for its meaning goes back to the rule when
    /// the workflow is switched off, or deleted, before the judgment.
    #[tokio::test]
    async fn waiting_mail_goes_back_to_the_rule_when_its_flow_is_off_or_deleted() {
        for delete in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let core = core(dir.path());
            seed(&core);
            twin_mail_rule(&core);
            save_outcome_workflow(&core).await;
            after_sync(&core);
            core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
            wait_for_meaning(&core, "auto-event", "b1");
            after_sync(&core);
            assert!(twin_triggers(&core).is_empty(), "held while it waits");
            let (op, data) = if delete {
                (Operation::AutomationDelete, json!({"id": "auto-event"}))
            } else {
                (
                    Operation::AutomationToggle,
                    json!({"id": "auto-event", "enabled": false}),
                )
            };
            core.request(mutation(&core, op, data)).await.unwrap();
            after_sync(&core);
            assert_eq!(twin_triggers(&core), ["b1"], "delete {delete}");
        }
    }

    /// A held-back mail of an outcome workflow stays held through a switch-off, as before, and is
    /// still there when the workflow is switched back on.
    #[tokio::test]
    async fn a_held_back_mail_survives_a_flow_switched_off_and_on() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_outcome_workflow(&core).await;
        after_sync(&core);
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        {
            let mut r = core.repo().unwrap();
            let jobs = r.jobs().unwrap();
            let mut state = load_state(&r, &jobs);
            state
                .pending
                .entry("auto-event".into())
                .or_default()
                .push(Pending {
                    source_id: "b1".into(),
                    reason: PendingReason::Cooldown,
                    since: now(),
                    version: None,
                    conversation: "mail:c-b1".into(),
                });
            save_state(&mut r, &state).unwrap();
        }
        let toggle = |on: bool| {
            mutation(
                &core,
                Operation::AutomationToggle,
                json!({"id": "auto-event", "enabled": on}),
            )
        };
        core.request(toggle(false)).await.unwrap();
        after_sync(&core);
        core.request(toggle(true)).await.unwrap();
        after_sync(&core);
        let held: Vec<String> = stored_state(&core)
            .pending
            .get("auto-event")
            .into_iter()
            .flatten()
            .filter(|p| p.reason == PendingReason::Cooldown)
            .map(|p| p.source_id.clone())
            .collect();
        assert_eq!(held, ["b1"]);
    }

    /// A body pattern reads the mail's own text when Connect has read it, not the preview.
    #[tokio::test]
    async fn a_body_pattern_reads_the_full_mail_text() {
        for negate in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let core = core(dir.path());
            seed(&core);
            let mut a = event_json();
            a["trigger"]["patterns"] =
                json!([{"field": "body", "pattern": "invoice 42", "negate": negate}]);
            core.request(mutation(&core, Operation::AutomationSave, a))
                .await
                .unwrap();
            core.automations_after_sync().unwrap();
            let m = fresh_mail("b1");
            {
                let mut r = core.repo().unwrap();
                r.put_record(&m).unwrap();
                crate::workspace::message_text::store(
                    &mut r,
                    &m,
                    "Budget numbers attached.\n\nFar below the preview: invoice 42 is due.",
                )
                .unwrap();
            }
            core.automations_after_sync().unwrap();
            assert_eq!(
                jobs_of(&core).len(),
                usize::from(!negate),
                "negate {negate}"
            );
        }
    }

    /// The "Kept by" marks follow the flow: renamed with it, gone when it is deleted or its
    /// "Also show in the Inbox" is switched off.
    #[tokio::test]
    async fn kept_by_marks_follow_rename_fyi_off_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let flow = |name: &str, fyi: bool| {
            json!({"id": "auto-rel", "name": name, "enabled": true,
                "trigger": {"kind": "schedule", "days": [1], "time": "08:00"},
                "read": {"chats": ["19:llm@thread.v2"], "chatsDays": 1},
                "prompt": "Keep what matters.", "ai": {}, "deliver": {"today": true},
                "relevance": {"description": "LLM news", "inboxFyi": fyi}})
        };
        let kept = |id: &str| Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "chat:19:llm@thread.v2".into(),
            revision: "v1".into(),
            updated_at: 1,
            data: json!({"channel": "chat", "text": "GPT-9", "at": 1,
                "keptBy": [{"flowId": "auto-rel", "name": "LLM digest"},
                    {"flowId": "other", "name": "Other"}]}),
        };
        let marks = |id: &str| {
            core.repo()
                .unwrap()
                .record("message", id, Some("acct"), None)
                .unwrap()
                .data["keptBy"]
                .clone()
        };
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            flow("LLM digest", true),
        ))
        .await
        .unwrap();
        core.repo().unwrap().put_record(&kept("k1")).unwrap();
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            flow("AI news", true),
        ))
        .await
        .unwrap();
        assert_eq!(
            marks("k1"),
            json!([{"flowId": "auto-rel", "name": "AI news"}, {"flowId": "other", "name": "Other"}])
        );
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            flow("AI news", false),
        ))
        .await
        .unwrap();
        assert_eq!(marks("k1"), json!([{"flowId": "other", "name": "Other"}]));
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            flow("AI news", true),
        ))
        .await
        .unwrap();
        core.repo().unwrap().put_record(&kept("k2")).unwrap();
        core.request(mutation(
            &core,
            Operation::AutomationDelete,
            json!({"id": "auto-rel"}),
        ))
        .await
        .unwrap();
        assert_eq!(marks("k2"), json!([{"flowId": "other", "name": "Other"}]));
    }

    /// `a` matching by meaning too.
    fn by_meaning(mut a: Value) -> Value {
        a["meaning"] = json!({"description": "Someone asks me to approve a budget"});
        a
    }
    /// Records the judge's verdict on `source` for `flow`'s current meaning version, as the
    /// `meaning_judge` job writes it.
    fn judge(core: &Core, flow: &str, source: &str, relevant: bool) {
        let mut r = core.repo().unwrap();
        let v = super::super::meaning::current_version(&stored(&r, flow).unwrap()).unwrap();
        r.put_record_unversioned(&Record {
            id: super::super::meaning::result_id(flow, &v, source),
            kind: super::super::meaning::KIND.into(),
            connection_id: Some("acct".into()),
            workspace_id: Some("personal".into()),
            source: "meaning".into(),
            revision: crate::workspace::id(),
            updated_at: now(),
            data: super::super::meaning::result_data(relevant, "matches", now()),
        })
        .unwrap();
    }
    fn finish_runs(core: &Core) {
        let mut r = core.repo().unwrap();
        for mut job in r.jobs().unwrap() {
            if job.kind == "automation_run" {
                job.state = "succeeded".into();
                r.save_job(&job).unwrap();
            }
        }
    }

    #[tokio::test]
    async fn unjudged_message_opens_nothing_and_starts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut a = by_meaning(event_json());
        a["track"] = track_json();
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        for _ in 0..3 {
            core.automations_after_sync().unwrap();
            assert!(items(&core).is_empty(), "a waiting message opens no item");
            assert!(jobs_of(&core).is_empty(), "a waiting message starts no run");
            let pending = &stored_state(&core).pending["auto-event"];
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].reason, PendingReason::Meaning);
        }
    }

    #[tokio::test]
    async fn judged_match_runs_tracks_and_claims_next_round() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        twin_mail_rule(&core);
        let mut a = by_meaning(event_json());
        a["deliver"] = json!({"today": true});
        a["outcomes"] = json!([{"id": "approve", "name": "Approve", "when": "a budget request",
            "replyInstruction": "Say yes.", "sendMode": "ask_approval"}]);
        a["track"] = track_json();
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        after_sync(&core);
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        after_sync(&core);
        assert!(items(&core).is_empty());
        assert!(jobs_of(&core).is_empty());
        judge(&core, "auto-event", "b1", true);
        // The claim is read by the Communication Rule right after this round.
        core.automations_after_sync().unwrap();
        let claim = core
            .workflow_claims
            .lock()
            .unwrap()
            .get("b1")
            .cloned()
            .expect("the workflow claims the released mail");
        assert_eq!((claim.0.as_str(), claim.2), ("auto-event", false));
        core.twin_after_sync().unwrap();
        let items = items(&core);
        assert_eq!(items.len(), 1);
        assert_eq!(
            (
                items[0].conversation_key.as_str(),
                items[0].stage_id.as_str()
            ),
            ("mail:c-b1", "needs")
        );
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, ["automation:auto-event:event:b1"]);
        assert!(twin_triggers(&core).is_empty(), "the rule drafts nothing");
        assert!(stored_state(&core).pending.is_empty());
    }

    #[tokio::test]
    async fn judged_burst_for_one_flow_respects_hourly_cap_and_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            by_meaning(event_json()),
        ))
        .await
        .unwrap();
        core.automations_after_sync().unwrap();
        for id in ["b1", "b2", "b3"] {
            core.repo().unwrap().put_record(&fresh_mail(id)).unwrap();
        }
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty());
        for id in ["b1", "b2", "b3"] {
            judge(&core, "auto-event", id, true);
        }
        // The burst is released at once; one run starts and holds the other two back.
        core.automations_after_sync().unwrap();
        assert_eq!(jobs_of(&core).len(), 1);
        let held: Vec<Skip> = stored_state(&core).skipped;
        assert_eq!(held.len(), 2);
        assert!(held
            .iter()
            .all(|s| s.reason == "An earlier run of this automation is still in progress."));
        // That run done, the cooldown holds the next judged match.
        finish_runs(&core);
        core.repo().unwrap().put_record(&fresh_mail("b5")).unwrap();
        core.automations_after_sync().unwrap();
        judge(&core, "auto-event", "b5", true);
        core.automations_after_sync().unwrap();
        assert_eq!(jobs_of(&core).len(), 1, "the cooldown starts no run");
        let skipped = stored_state(&core).skipped;
        let cooled = skipped.iter().find(|s| s.source_id == "b5").unwrap();
        assert_eq!(
            cooled.reason,
            "This automation already ran in the last 10 minutes."
        );
        // Past the cooldown, with 30 runs this hour: the hourly cap holds the next judged match.
        {
            let mut r = core.repo().unwrap();
            let jobs = r.jobs().unwrap();
            let mut state = load_state(&r, &jobs);
            state.fired.insert("auto-event".into(), now() - 601);
            state.runs = vec![now(); 30];
            save_state(&mut r, &state).unwrap();
        }
        core.repo().unwrap().put_record(&fresh_mail("b4")).unwrap();
        core.automations_after_sync().unwrap();
        judge(&core, "auto-event", "b4", true);
        core.automations_after_sync().unwrap();
        assert_eq!(jobs_of(&core).len(), 1, "the cap starts no run");
        let skipped = stored_state(&core).skipped;
        let capped = skipped.iter().find(|s| s.source_id == "b4").unwrap();
        assert_eq!(
            capped.reason,
            "Connect already started 30 automation runs this hour."
        );
    }

    #[tokio::test]
    async fn judged_open_replays_my_later_reply_and_starts_no_run() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut a = by_meaning(event_json());
        a["track"] = track_json();
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        let ask = fresh_mail("b1");
        let at = ask.data["at"].as_i64().unwrap();
        core.repo().unwrap().put_record(&ask).unwrap();
        core.automations_after_sync().unwrap();
        // I answer while the judgment is pending.
        let mut reply = in_conversation(mail("r1", "taylor@example.test", true), "c-b1", at + 5);
        reply.data["text"] = "On it, will check".into();
        core.repo().unwrap().put_record(&reply).unwrap();
        core.automations_after_sync().unwrap();
        assert!(items(&core).is_empty());
        judge(&core, "auto-event", "b1", true);
        core.automations_after_sync().unwrap();
        let items = items(&core);
        assert_eq!(items.len(), 1);
        assert_eq!(
            (items[0].stage_id.as_str(), items[0].last_source_id.as_str()),
            ("wait", "r1"),
            "the late open replays my later reply"
        );
        assert!(jobs_of(&core).is_empty(), "a waiting item starts no run");
    }

    #[tokio::test]
    async fn a_workflow_without_outcomes_never_takes_the_mail_from_the_rule() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        twin_mail_rule(&core);
        core.request(mutation(&core, Operation::AutomationSave, event_json()))
            .await
            .unwrap();
        after_sync(&core);
        core.repo().unwrap().put_record(&fresh_mail("b1")).unwrap();
        after_sync(&core);
        assert_eq!(jobs_of(&core).len(), 1);
        assert_eq!(twin_triggers(&core), ["b1"]);
        assert!(twin_activity(&core).is_empty());
    }

    #[tokio::test]
    async fn a_workflow_with_outcomes_starts_a_held_back_mail_on_a_later_round() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut a = event_json();
        a["deliver"] = json!({"today": true});
        a["outcomes"] = json!([{"id": "approve", "name": "Approve", "when": "a budget request",
            "replyInstruction": "Say yes.", "sendMode": "ask_approval"}]);
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        for id in ["b1", "b2"] {
            core.repo()
                .unwrap()
                .put_record(&mail(id, "pat@epam.com", false))
                .unwrap();
        }
        // Two budget mails in one round, in two threads: one starts, the other is held back.
        core.automations_after_sync().unwrap();
        assert_eq!(jobs_of(&core).len(), 1);
        {
            let mut r = core.repo().unwrap();
            for mut job in r.jobs().unwrap() {
                job.state = "succeeded".into();
                r.save_job(&job).unwrap();
            }
        }
        // The background round (no new mail, no state-derived trigger) offers it again.
        core.automations_round_at(now() + 15, now() - 60).unwrap();
        let mut keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "automation:auto-event:event:b1",
                "automation:auto-event:event:b2"
            ]
        );
    }

    #[tokio::test]
    async fn an_unreadable_mail_is_run_once_more_on_the_next_round() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut a = event_json();
        a["deliver"] = json!({"today": true});
        a["outcomes"] = json!([{"id": "approve", "name": "Approve", "when": "a budget request",
            "replyInstruction": "Say yes.", "sendMode": "ask_approval"}]);
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        core.repo()
            .unwrap()
            .put_record(&mail("b1", "pat@epam.com", false))
            .unwrap();
        core.automations_after_sync().unwrap();
        {
            let mut r = core.repo().unwrap();
            for mut job in r.jobs().unwrap() {
                job.state = "succeeded".into();
                r.save_job(&job).unwrap();
            }
        }
        // The run could not read b1: it asks for one more try.
        assert!(core
            .offer_unread_again("auto-event", "b1", "mail:conv-b1")
            .unwrap());
        core.automations_round_at(now() + 15, now() - 60).unwrap();
        let mut keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "automation:auto-event:event:b1",
                "automation:auto-event:event:b1:retry"
            ]
        );
        // A second ask is refused: the mail is given up.
        assert!(!core
            .offer_unread_again("auto-event", "b1", "mail:conv-b1")
            .unwrap());
    }

    #[tokio::test]
    async fn a_new_account_is_a_baseline_not_a_backlog() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(&core, Operation::AutomationSave, event_json()))
            .await
            .unwrap();
        core.repo()
            .unwrap()
            .put_record(&mail("old", "ann@epam.com", false))
            .unwrap();
        core.automations_after_sync().unwrap();
        // Signing in to another account: its first sync fills the cache with mail Connect has
        // never seen, which must not start a run per matching message.
        {
            let mut r = core.repo().unwrap();
            let mut other = r.connection("acct").unwrap();
            other.id = "acct-2".into();
            other.account_key = "acct-2".into();
            r.save_connection(&other).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some("acct-2".into());
            r.settings_update(&s).unwrap();
            let mut w = r.workspace("personal").unwrap();
            w.connection_id = Some("acct-2".into());
            r.save_workspace(&w).unwrap();
            for id in ["b1", "b2", "b3"] {
                let mut m = mail(id, "pat@epam.com", false);
                m.connection_id = Some("acct-2".into());
                r.put_record(&m).unwrap();
            }
        }
        core.automations_after_sync().unwrap();
        assert!(
            jobs_of(&core).is_empty(),
            "the new account's backlog must not fire"
        );
        // Mail that arrives after that baseline does.
        let mut fresh = mail("b4", "pat@epam.com", false);
        fresh.connection_id = Some("acct-2".into());
        core.repo().unwrap().put_record(&fresh).unwrap();
        core.automations_after_sync().unwrap();
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, vec!["automation:auto-event:event:b4"]);
    }

    #[tokio::test]
    async fn validation_sentences_name_their_field() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let mut cases = Vec::new();
        let mut no_senders = event_json();
        no_senders["trigger"]["senders"] = json!([]);
        cases.push((no_senders, "senders"));
        let mut no_days = schedule_json();
        no_days["trigger"]["days"] = json!([]);
        cases.push((no_days, "days"));
        let mut bad_time = schedule_json();
        bad_time["trigger"]["time"] = "8:45".into();
        cases.push((bad_time, "time"));
        let mut no_name = schedule_json();
        no_name["name"] = " ".into();
        cases.push((no_name, "name"));
        let mut cap = schedule_json();
        cap["capUsd"] = json!(500);
        cases.push((cap, "capUsd"));
        let mut draft = schedule_json();
        draft["deliver"]["draftReply"] = true.into();
        cases.push((draft, "deliver"));
        for (data, field) in cases {
            let err = core
                .request(mutation(&core, Operation::AutomationSave, data))
                .await
                .unwrap_err();
            assert_eq!(err.code, "validation");
            assert_eq!(err.field.as_deref(), Some(field), "{}", err.message);
        }
    }

    #[tokio::test]
    async fn turning_today_delivery_on_brings_back_a_hidden_automations_card() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        {
            let mut r = core.repo().unwrap();
            let mut w = r.workspace(PERSONAL).unwrap();
            w.layout = vec!["brief".into()];
            w.today = json!({"hidden": ["automations"]});
            r.save_workspace(&w).unwrap();
        }
        core.request(mutation(&core, Operation::AutomationSave, schedule_json()))
            .await
            .unwrap();
        let w = core.repo().unwrap().workspace(PERSONAL).unwrap();
        assert_eq!(w.layout, vec!["brief", "automations"]);
        assert_eq!(w.today["hidden"], json!([]));
    }

    #[tokio::test]
    async fn adding_the_automations_card_leaves_an_empty_today_object_empty() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        {
            let mut r = core.repo().unwrap();
            let mut w = r.workspace(PERSONAL).unwrap();
            w.layout = vec!["brief".into()];
            w.today = json!({});
            r.save_workspace(&w).unwrap();
        }
        core.request(mutation(&core, Operation::AutomationSave, schedule_json()))
            .await
            .unwrap();
        let w = core.repo().unwrap().workspace(PERSONAL).unwrap();
        assert_eq!(w.layout, vec!["brief", "automations"]);
        assert_eq!(w.today, json!({}));
    }

    #[tokio::test]
    async fn saving_an_automation_that_delivers_to_today_adds_the_card_once() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let layout = |core: &Core| core.repo().unwrap().workspace(PERSONAL).unwrap().layout;
        let set_layout = |core: &Core, ids: Vec<String>| {
            let mut r = core.repo().unwrap();
            let mut w = r.workspace(PERSONAL).unwrap();
            w.layout = ids;
            r.save_workspace(&w).unwrap();
        };
        set_layout(&core, vec!["brief".into(), "inbox".into()]);
        // A new automation that delivers to Today brings the card, in the same save.
        let saved = core
            .request(mutation(&core, Operation::AutomationSave, schedule_json()))
            .await
            .unwrap();
        assert_eq!(saved["todayCard"], true);
        assert_eq!(layout(&core), vec!["brief", "inbox", "automations"]);
        // Removed by the user, it stays removed while Today delivery stays on.
        set_layout(&core, vec!["brief".into()]);
        core.request(mutation(&core, Operation::AutomationSave, schedule_json()))
            .await
            .unwrap();
        assert_eq!(layout(&core), vec!["brief"]);
        // A copy that is off (Duplicate) never brings it back.
        let mut copy = schedule_json();
        copy["id"] = "auto-copy".into();
        copy["enabled"] = false.into();
        let saved = core
            .request(mutation(&core, Operation::AutomationSave, copy))
            .await
            .unwrap();
        assert_eq!(saved["todayCard"], false);
        assert_eq!(layout(&core), vec!["brief"]);
        // Turning Today delivery on again brings it back.
        let mut off = schedule_json();
        off["deliver"]["today"] = false.into();
        core.request(mutation(&core, Operation::AutomationSave, off))
            .await
            .unwrap();
        assert_eq!(layout(&core), vec!["brief"]);
        core.request(mutation(&core, Operation::AutomationSave, schedule_json()))
            .await
            .unwrap();
        assert_eq!(layout(&core), vec!["brief", "automations"]);
        // A full layout (16 cards) is left alone and the automation is still saved.
        let full: Vec<String> = (0..16).map(|n| format!("plugin:plugin-{n}:w")).collect();
        set_layout(&core, full.clone());
        let mut other = event_json();
        other["id"] = "auto-new".into();
        let saved = core
            .request(mutation(&core, Operation::AutomationSave, other))
            .await
            .unwrap();
        assert_eq!(saved["todayCard"], false);
        assert_eq!(layout(&core), full);
        assert!(core
            .repo()
            .unwrap()
            .record("automation", "auto-new", None, Some(PERSONAL))
            .is_ok());
    }

    #[tokio::test]
    async fn toggling_a_new_today_workflow_on_adds_its_card() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let layout = |core: &Core| core.repo().unwrap().workspace(PERSONAL).unwrap().layout;
        {
            let mut r = core.repo().unwrap();
            let mut w = r.workspace(PERSONAL).unwrap();
            w.layout = vec!["brief".into()];
            r.save_workspace(&w).unwrap();
        }
        let mut off = schedule_json();
        off["enabled"] = false.into();
        let saved = core
            .request(mutation(&core, Operation::AutomationSave, off))
            .await
            .unwrap();
        assert_eq!(saved["todayCard"], false);
        assert_eq!(layout(&core), vec!["brief"]);
        core.request(mutation(
            &core,
            Operation::AutomationToggle,
            json!({"id": "auto-schedule", "enabled": true}),
        ))
        .await
        .unwrap();
        assert_eq!(layout(&core), vec!["brief", "automations"]);
    }

    #[tokio::test]
    async fn a_duplicate_saved_off_adds_no_card() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        core.request(mutation(&core, Operation::AutomationSave, schedule_json()))
            .await
            .unwrap();
        let mut copy = schedule_json();
        copy["id"] = "auto-copy".into();
        copy["enabled"] = false.into();
        let saved = core
            .request(mutation(&core, Operation::AutomationSave, copy))
            .await
            .unwrap();
        assert_eq!(saved["todayCard"], false);
    }

    /// A stored run of `automation` that started at `started`; `today` delivers it to Today.
    fn stored_run(id: &str, automation: &str, started: i64, today: bool, account: Value) -> Record {
        Record {
            id: id.into(),
            kind: "automation_run".into(),
            connection_id: None,
            workspace_id: Some(PERSONAL.into()),
            source: "automation".into(),
            revision: "v1".into(),
            updated_at: started + 5,
            data: json!({"automationId": automation, "status": if today { "ok" } else { "failed" },
                "startedAt": started, "delivered": if today { json!(["today"]) } else { json!([]) },
                "connectionId": account}),
        }
    }
    fn read(op: Operation, data: Value) -> Request {
        Request {
            op,
            workspace_id: Some(PERSONAL.into()),
            expected_revision: None,
            operation_id: None,
            data,
        }
    }
    fn ids(runs: &Value) -> Vec<String> {
        runs.as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect()
    }

    #[tokio::test]
    async fn automation_runs_page_newest_first_and_the_snapshot_keeps_the_latest() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        for data in [schedule_json(), event_json()] {
            core.request(mutation(&core, Operation::AutomationSave, data))
                .await
                .unwrap();
        }
        {
            let mut r = core.repo().unwrap();
            for run in [
                stored_run("s-today", "auto-schedule", 100, true, json!("acct")),
                stored_run("s-failed", "auto-schedule", 200, false, json!("acct")),
                stored_run("s-quiet", "auto-schedule", 150, false, Value::Null),
                // A run that read another account's mail never shows while this one is signed in.
                stored_run("e-other", "auto-event", 120, true, json!("acct-2")),
                stored_run("e-today", "auto-event", 110, true, json!("acct")),
            ] {
                r.put_automation_run(&run, None).unwrap();
            }
        }
        // The snapshot carries each automation's latest run and its latest run on Today.
        let snapshot = core.repo().unwrap().snapshot().unwrap();
        let mut in_snapshot: Vec<&str> = snapshot
            .records
            .iter()
            .filter(|r| r.kind == "automation_run")
            .map(|r| r.id.as_str())
            .collect();
        in_snapshot.sort();
        assert_eq!(in_snapshot, vec!["e-today", "s-failed", "s-today"]);

        // The Run log reads pages, newest first, without an operation id or a revision bump.
        let before = core.repo().unwrap().revision().unwrap();
        let first = core
            .request(read(Operation::AutomationRuns, json!({"limit": 2})))
            .await
            .unwrap();
        assert_eq!(ids(&first["runs"]), vec!["s-failed", "s-quiet"]);
        let next = first["next"].as_str().unwrap().to_string();
        let second = core
            .request(read(
                Operation::AutomationRuns,
                json!({"limit": 2, "before": next}),
            ))
            .await
            .unwrap();
        assert_eq!(ids(&second["runs"]), vec!["e-today", "s-today"]);
        assert!(second["next"].is_null());
        let one = core
            .request(read(
                Operation::AutomationRuns,
                json!({"automationId": "auto-event"}),
            ))
            .await
            .unwrap();
        assert_eq!(ids(&one["runs"]), vec!["e-today"]);
        assert_eq!(core.repo().unwrap().revision().unwrap(), before);

        for (bad, message) in [
            (json!({"limit": 51}), "Ask for 1 to 50 runs."),
            (json!({"limit": 0}), "Ask for 1 to 50 runs."),
            (
                json!({"before": "yesterday"}),
                "This page of the run log is no longer available. Reload it.",
            ),
        ] {
            let err = core
                .request(read(Operation::AutomationRuns, bad))
                .await
                .unwrap_err();
            assert_eq!(err.message, message);
        }
    }

    #[tokio::test]
    async fn run_links_resolve_only_from_the_stored_summary() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut run = stored_run("run-1", "auto-schedule", 100, true, json!("acct"));
        run.data["output"] = json!({"summaryBlocks": [
            {"type": "paragraph", "inlines": [{"text": "See "}, {"text": "the plan", "href": "https://example.test/plan"}]},
            {"type": "item", "inlines": [{"text": "plain"}, {"text": "old", "href": "http://example.test/old"}]},
        ]});
        let mut hidden = run.clone();
        hidden.id = "run-2".into();
        hidden.data["connectionId"] = "acct-2".into();
        {
            let mut r = core.repo().unwrap();
            r.put_automation_run(&run, None).unwrap();
            r.put_automation_run(&hidden, None).unwrap();
        }
        let link = |id: &str, n: i64| core.automation_run_link(id, n);
        assert_eq!(link("run-1", 0).unwrap(), "https://example.test/plan");
        assert_eq!(
            link("run-1", 1).unwrap_err().message,
            "Connect opens only secure (https) links."
        );
        assert_eq!(link("run-1", 2).unwrap_err().code, "not_found");
        assert_eq!(link("run-1", -1).unwrap_err().code, "not_found");
        assert_eq!(link("run-2", 0).unwrap_err().code, "not_found");
        assert_eq!(link("missing", 0).unwrap_err().code, "not_found");
    }

    #[tokio::test]
    async fn contract_fixtures() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        let mut files = Vec::new();
        for (file, data) in [
            ("automation-schedule.json", schedule_json()),
            ("automation-event.json", event_json()),
            ("automation-channel.json", channel_json()),
        ] {
            let saved = core
                .request(mutation(&core, Operation::AutomationSave, data))
                .await
                .unwrap();
            let mut record = saved["record"].clone();
            record["revision"] = "rev-1".into();
            record["updatedAt"] = 1_795_000_500.into();
            files.push((file, record));
        }
        // One file holds them all: a saved schedule, event and channel automation.
        let value = json!({"schedule": files[0].1, "event": files[1].1, "channel": files[2].1});
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../ui/test/fixtures/contract");
        let path = dir.join("automation.json");
        let text = serde_json::to_string_pretty(&value).unwrap() + "\n";
        if std::env::var("UPDATE_CONTRACT_FIXTURES").is_ok_and(|v| v == "1") {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, &text).unwrap();
        } else {
            let saved = std::fs::read_to_string(&path).unwrap_or_default();
            assert_eq!(
                saved, text,
                "automation.json is stale: run UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures"
            );
        }
    }

    fn meeting(id: &str, end: i64) -> Record {
        let at = |t: i64| chrono::DateTime::from_timestamp(t, 0).unwrap().to_rfc3339();
        Record {
            id: id.into(),
            kind: "event".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "calendar:cal1".into(),
            revision: "v1".into(),
            updated_at: 1,
            data: json!({"title":"Planning","start":at(end - 1800),"end":at(end),"allDay":false,"cancelled":false,"response":"accepted"}),
        }
    }
    fn meeting_automation(id: &str) -> Value {
        json!({"id":id,"name":format!("After {id}"),"enabled":true,
            "trigger":{"kind":"event","event":"meeting_ended"},
            "prompt":"Write the follow-ups.","deliver":{"today":true}})
    }

    #[tokio::test]
    async fn meetings_that_ended_during_a_sleep_each_run_once() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        for id in ["m-a", "m-b"] {
            core.request(mutation(
                &core,
                Operation::AutomationSave,
                meeting_automation(id),
            ))
            .await
            .unwrap();
        }
        let t0 = ts("2026-03-24T09:00:00Z");
        let started = t0 - 600;
        core.automations_round_at(t0, started).unwrap();
        {
            let mut r = core.repo().unwrap();
            // One ended 1 h and one 2.5 h before waking; an all-day one and a declined one never count.
            r.put_record(&meeting("ev-1", t0 + 2 * 1800)).unwrap();
            r.put_record(&meeting("ev-2", t0 + 3 * 3600 - 1800))
                .unwrap();
            let mut all_day = meeting("ev-3", t0 + 3600);
            all_day.data["allDay"] = true.into();
            r.put_record(&all_day).unwrap();
            let mut declined = meeting("ev-4", t0 + 3600);
            declined.data["response"] = "declined".into();
            r.put_record(&declined).unwrap();
        }
        assert!(jobs_of(&core).is_empty());
        let woke = t0 + 3 * 3600;
        core.automations_round_at(woke, started).unwrap();
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        // Each automation ran for the first meeting; the second waited out its cooldown.
        assert_eq!(keys.len(), 2, "{keys:?}");
        assert!(keys
            .iter()
            .all(|k| k.ends_with(":event:ev-1") || k.ends_with(":event:ev-2")));
        core.automations_round_at(woke + 15, started).unwrap();
        core.automations_round_at(woke + 7200, started).unwrap();
        assert_eq!(jobs_of(&core).len(), 2);
    }

    #[tokio::test]
    async fn messages_that_leave_and_return_to_the_view_are_not_new() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(&core, Operation::AutomationSave, event_json()))
            .await
            .unwrap();
        core.repo()
            .unwrap()
            .put_record(&mail("old", "ann@epam.com", false))
            .unwrap();
        core.automations_after_sync().unwrap();
        let set_sources = |sources: Value| {
            let mut r = core.repo().unwrap();
            let mut w = r.workspace("personal").unwrap();
            w.sources = sources;
            r.save_workspace(&w).unwrap();
        };
        // The user unticks mail, a sync runs, then mail is ticked again.
        set_sources(json!({"chats": []}));
        core.automations_after_sync().unwrap();
        set_sources(json!({"all": true}));
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty(), "the backlog must not fire");
    }

    #[tokio::test]
    async fn a_critical_message_starts_a_critical_automation() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let critical = json!({"id":"auto-crit","name":"Critical triage","enabled":true,
            "trigger":{"kind":"event","event":"critical"},"prompt":"Triage this.","deliver":{"notify":true}});
        core.request(mutation(&core, Operation::AutomationSave, critical))
            .await
            .unwrap();
        {
            let mut r = core.repo().unwrap();
            r.put_record(&Record {
                id: "rule-1".into(),
                kind: "rule".into(),
                connection_id: None,
                workspace_id: Some("personal".into()),
                source: "local".into(),
                revision: "v1".into(),
                updated_at: 1,
                data: json!({"enabled":true,"lane":"critical","keyword":"outage"}),
            })
            .unwrap();
        }
        core.automations_after_sync().unwrap();
        let mut outage = mail("outage-1", "ops@epam.com", false);
        outage.data["text"] = "Production outage in progress".into();
        let mut calm = mail("calm-1", "ops@epam.com", false);
        calm.data["text"] = "Nothing to do".into();
        core.repo().unwrap().put_record(&outage).unwrap();
        core.repo().unwrap().put_record(&calm).unwrap();
        core.automations_after_sync().unwrap();
        let keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert_eq!(keys, vec!["automation:auto-crit:event:outage-1"]);
    }

    #[tokio::test]
    async fn manual_runs_count_toward_the_hourly_cap_and_delete_forgets_state() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        core.request(mutation(&core, Operation::AutomationSave, schedule_json()))
            .await
            .unwrap();
        {
            let mut r = core.repo().unwrap();
            let mut state = load_state(&r, &[]);
            state.runs = vec![now(); HOURLY_CAP];
            state.last_slot.insert("auto-schedule".into(), 5);
            save_state(&mut r, &state).unwrap();
        }
        let err = core
            .request(mutation(
                &core,
                Operation::AutomationRunNow,
                json!({"id":"auto-schedule"}),
            ))
            .await
            .unwrap_err();
        assert_eq!(
            err.message,
            "Connect already started 30 automation runs this hour."
        );
        core.request(mutation(
            &core,
            Operation::AutomationDelete,
            json!({"id":"auto-schedule"}),
        ))
        .await
        .unwrap();
        let r = core.repo().unwrap();
        assert!(!load_state(&r, &[]).last_slot.contains_key("auto-schedule"));
    }

    #[tokio::test]
    async fn interval_schedule_engine_coalesces_sleep_and_evaluates_v2_events_once() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        {
            let mut r = core.repo().unwrap();
            let mut c = r.connection("acct").unwrap();
            c.scopes.push("ChannelMessage.Read.All".into());
            c.enabled.push("channels".into());
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.time_zone = "Europe/Kyiv".into();
            r.settings_update(&s).unwrap();
        }
        // Save intra-day interval schedule + 5-family event automations.
        for auto_val in [
            json!({
                "id": "auto-interval",
                "name": "2h Intra-day pulse",
                "enabled": true,
                "trigger": {"kind": "schedule", "days": [1, 2, 3, 4, 5], "time": "09:00", "everyHours": 2, "windowEnd": "19:00"},
                "prompt": "Pulse check.",
                "deliver": {"today": true},
                "catchUp": true
            }),
            json!({
                "id": "auto-chan",
                "name": "Channel watch",
                "enabled": true,
                "trigger": {"kind": "event", "event": "channel_message", "channels": ["team-eng:chan-rel"], "keywords": ["rollout"]},
                "prompt": "Summarize channel update.",
                "deliver": {"notify": true}
            }),
            json!({
                "id": "auto-soon",
                "name": "15m Meeting prep",
                "enabled": true,
                "trigger": {"kind": "event", "event": "meeting_soon"},
                "prompt": "Prep me.",
                "deliver": {"today": true}
            }),
            json!({
                "id": "auto-transcript",
                "name": "Transcript digest",
                "enabled": true,
                "trigger": {"kind": "event", "event": "meeting_transcript_ready"},
                "prompt": "Summarize transcript.",
                "deliver": {"today": true}
            }),
            json!({
                "id": "auto-flagged",
                "name": "Flagged mail",
                "enabled": true,
                "trigger": {"kind": "event", "event": "message_flagged"},
                "prompt": "Draft follow-up.",
                "deliver": {"today": true}
            }),
            json!({
                "id": "auto-overdue",
                "name": "Overdue tasks",
                "enabled": true,
                "trigger": {"kind": "event", "event": "task_overdue", "scope": "mine"},
                "prompt": "Remind me.",
                "deliver": {"notify": true}
            }),
        ] {
            core.request(mutation(&core, Operation::AutomationSave, auto_val))
                .await
                .unwrap();
        }
        let prev_day = ts("2026-12-02T17:00:00+02:00");
        {
            let mut r = core.repo().unwrap();
            let mut rec = r
                .record("automation", "auto-interval", None, Some("personal"))
                .unwrap();
            rec.updated_at = prev_day;
            r.put_record(&rec).unwrap();
            let mut t_rec = r
                .record("automation", "auto-transcript", None, Some("personal"))
                .unwrap();
            t_rec.updated_at = prev_day;
            r.put_record(&t_rec).unwrap();
        }

        // Baseline sync round with an unflagged mail.
        core.repo()
            .unwrap()
            .put_record(&mail("m-flag", "sam@example.test", false))
            .unwrap();
        core.automations_after_sync().unwrap();

        // Flag existing mail + receive a channel message -> both fire once!
        {
            let mut r = core.repo().unwrap();
            let mut flagged = mail("m-flag", "sam@example.test", false);
            flagged.data["flagged"] = true.into();
            r.put_record(&flagged).unwrap();
            r.put_record(&Record {
                id: "cm-1".into(),
                kind: "message".into(),
                connection_id: Some("acct".into()),
                workspace_id: None,
                source: "channel:team-eng:chan-rel".into(),
                revision: "v1".into(),
                updated_at: prev_day + 100,
                data: json!({
                    "channel": "chat",
                    "chatKind": "team_channel",
                    "teamId": "team-eng",
                    "channelId": "chan-rel",
                    "title": "Release",
                    "from": "Jordan Lee",
                    "isMine": false,
                    // Read on the real clock: an old post starts no run.
                    "at": crate::workspace::now(),
                    "text": "Starting EU rollout now"
                }),
            })
            .unwrap();
        }
        core.automations_after_sync().unwrap();
        let sync_keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        assert!(sync_keys.contains(&"automation:auto-chan:event:cm-1".to_string()));
        assert!(sync_keys.contains(&"automation:auto-flagged:event:m-flag".to_string()));

        // Woke at 2026-12-03 15:10+02:00: missed 09:00, 11:00, 13:00, and 15:00 just elapsed!
        let woke = ts("2026-12-03T15:10:00+02:00");
        {
            let mut r = core.repo().unwrap();
            // Meeting starting in 10 minutes (within default 15m).
            r.put_record(&Record {
                id: "ev-soon-1".into(),
                kind: "event".into(),
                connection_id: Some("acct".into()),
                workspace_id: None,
                source: "calendar:cal1".into(),
                revision: "v1".into(),
                updated_at: woke - 60,
                data: json!({
                    "title": "Design review",
                    "start": chrono::DateTime::from_timestamp(woke + 600, 0).unwrap().to_rfc3339(),
                    "end": chrono::DateTime::from_timestamp(woke + 2400, 0).unwrap().to_rfc3339(),
                    "allDay": false,
                    "cancelled": false,
                    "response": "accepted"
                }),
            })
            .unwrap();
            // Meeting with newly downloaded transcript.
            r.put_record(&Record {
                id: "mtg-ready-1".into(),
                kind: "meeting".into(),
                connection_id: Some("acct".into()),
                workspace_id: None,
                source: "calendar:cal1".into(),
                revision: "v1".into(),
                updated_at: woke - 30,
                data: json!({"title": "Architecture sync", "state": "downloaded"}),
            })
            .unwrap();
            // Overdue task owned by "You".
            crate::workspace::tasks::task_save(
                &mut r,
                "personal",
                &json!({"id": "t-overdue-1", "text": "Submit Q4 numbers", "status": "todo", "owner": "You", "due": "2026-12-01"}),
                woke - 3600,
            )
            .unwrap();
        }

        core.automations_round_at(woke, woke - 60).unwrap();
        // Second round 15s later must enqueue ZERO duplicates!
        core.automations_round_at(woke + 15, woke - 60).unwrap();

        let all_keys: Vec<String> = jobs_of(&core).into_iter().map(|j| j.key).collect();
        let interval_jobs: Vec<&String> = all_keys
            .iter()
            .filter(|k| k.starts_with("automation:auto-interval:"))
            .collect();
        assert_eq!(
            interval_jobs,
            vec![&format!(
                "automation:auto-interval:{}",
                ts("2026-12-03T15:00:00+02:00")
            )],
            "coalesced into single 15:00 slot without firing 09:00/11:00/13:00"
        );
        assert!(all_keys.contains(&"automation:auto-soon:event:ev-soon-1".to_string()));
        assert!(all_keys.contains(&"automation:auto-transcript:event:mtg-ready-1".to_string()));
        assert!(all_keys.contains(&"automation:auto-overdue:event:t-overdue-1".to_string()));
        assert_eq!(all_keys.len(), 6);
    }

    fn keys_of(core: &Core, prefix: &str) -> Vec<String> {
        jobs_of(core)
            .into_iter()
            .map(|j| j.key)
            .filter(|k| k.starts_with(prefix))
            .collect()
    }

    #[tokio::test]
    async fn an_unanswered_wait_fires_once_after_its_minutes_and_never_for_an_answered_thread() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            json!({"id": "auto-wait", "name": "Unanswered Ann", "enabled": true,
                "trigger": {"kind": "event", "event": "mail_from", "senders": ["@example.org"],
                    "unansweredMins": 30},
                "prompt": "Remind me.", "deliver": {"today": true}}),
        ))
        .await
        .unwrap();
        let t0 = ts("2026-12-03T09:00:00Z");
        let at = |mut m: Record, at: i64, conv: &str| {
            m.data["at"] = at.into();
            m.data["conversationId"] = conv.into();
            m.updated_at = at;
            m
        };
        {
            let mut r = core.repo().unwrap();
            // Two mails from Ann at 09:00; the user answers one of them at 09:10.
            r.put_record(&at(mail("open", "ann@example.org", false), t0, "c-open"))
                .unwrap();
            r.put_record(&at(
                mail("answered", "ann@example.org", false),
                t0,
                "c-answered",
            ))
            .unwrap();
            r.put_record(&at(
                mail("reply", "taylor@example.test", true),
                t0 + 600,
                "c-answered",
            ))
            .unwrap();
        }
        core.automations_round_at(t0 + 29 * 60, t0 - 60).unwrap();
        assert!(
            keys_of(&core, "automation:auto-wait:").is_empty(),
            "not yet"
        );
        core.automations_round_at(t0 + 30 * 60, t0 - 60).unwrap();
        core.automations_round_at(t0 + 45 * 60, t0 - 60).unwrap();
        assert_eq!(
            keys_of(&core, "automation:auto-wait:"),
            vec!["automation:auto-wait:event:open".to_string()],
            "once, and never for the answered thread"
        );
    }

    #[tokio::test]
    async fn transcripts_ready_together_each_start_a_run_once_the_cooldown_lets_them() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            json!({"id": "auto-transcript", "name": "Transcript digest", "enabled": true,
                "trigger": {"kind": "event", "event": "meeting_transcript_ready"},
                "prompt": "Summarize transcript.", "deliver": {"today": true}}),
        ))
        .await
        .unwrap();
        let t0 = ts("2026-12-03T15:00:00Z");
        // The first round takes what is ready as the baseline.
        core.automations_round_at(t0 - 60, t0 - 120).unwrap();
        {
            let mut r = core.repo().unwrap();
            for id in ["mtg-a", "mtg-b"] {
                r.put_record(&Record {
                    id: id.into(),
                    kind: "meeting".into(),
                    connection_id: Some("acct".into()),
                    workspace_id: None,
                    source: "calendar:cal1".into(),
                    revision: "v1".into(),
                    updated_at: t0 - 30,
                    data: json!({"title": "Architecture sync", "state": "downloaded"}),
                })
                .unwrap();
            }
        }
        let prefix = "automation:auto-transcript:event:";
        core.automations_round_at(t0, t0 - 120).unwrap();
        assert_eq!(keys_of(&core, prefix).len(), 1, "one now, one held back");
        // The run ends; the cooldown still holds the second back.
        {
            let mut r = core.repo().unwrap();
            for mut job in r.jobs().unwrap() {
                job.state = "succeeded".into();
                r.save_job(&job).unwrap();
            }
        }
        core.automations_round_at(t0 + 15, t0 - 120).unwrap();
        assert_eq!(keys_of(&core, prefix).len(), 1);
        core.automations_round_at(t0 + COOLDOWN_SECS, t0 - 120)
            .unwrap();
        let mut keys = keys_of(&core, prefix);
        keys.sort();
        assert_eq!(
            keys,
            [format!("{prefix}mtg-a"), format!("{prefix}mtg-b")],
            "each, once"
        );
        core.automations_round_at(t0 + 3 * COOLDOWN_SECS, t0 - 120)
            .unwrap();
        assert_eq!(keys_of(&core, prefix).len(), 2);
    }

    #[tokio::test]
    async fn an_unanswered_wait_at_the_12_hour_maximum_fires_once_even_after_a_short_sleep() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        for (id, sender) in [
            ("auto-max", "ann@example.org"),
            ("auto-slept", "lee@example.org"),
        ] {
            core.request(mutation(
                &core,
                Operation::AutomationSave,
                json!({"id": id, "name": id, "enabled": true,
                    "trigger": {"kind": "event", "event": "mail_from", "senders": [sender],
                        "unansweredMins": 720},
                    "prompt": "Remind me.", "deliver": {"today": true}}),
            ))
            .await
            .unwrap();
        }
        let t0 = ts("2026-12-03T09:00:00Z");
        let wait = 720 * 60;
        let at = |mut m: Record, at: i64, conv: &str| {
            m.data["at"] = at.into();
            m.data["conversationId"] = conv.into();
            m.updated_at = at;
            m
        };
        {
            let mut r = core.repo().unwrap();
            r.put_record(&at(mail("open", "ann@example.org", false), t0, "c-open"))
                .unwrap();
            r.put_record(&at(
                mail("answered", "ann@example.org", false),
                t0,
                "c-answered",
            ))
            .unwrap();
            r.put_record(&at(
                mail("reply", "taylor@example.test", true),
                t0 + 600,
                "c-answered",
            ))
            .unwrap();
            // Two hours older than the others: past the wait and its grace hour at every round.
            r.put_record(&at(
                mail("stale", "ann@example.org", false),
                t0 - 7_200,
                "c-stale",
            ))
            .unwrap();
            r.put_record(&at(
                mail("late", "lee@example.org", false),
                t0 + 600,
                "c-late",
            ))
            .unwrap();
        }
        let opened = t0 - 60;
        core.automations_round_at(t0 + wait - 15, opened).unwrap();
        assert!(keys_of(&core, "automation:auto-").is_empty(), "not yet");
        // Rounds come every 15 s and need not land on the 12-hour second itself.
        core.automations_round_at(t0 + wait + 7, opened).unwrap();
        core.automations_round_at(t0 + wait + 22, opened).unwrap();
        assert_eq!(
            keys_of(&core, "automation:auto-max:"),
            vec!["automation:auto-max:event:open".to_string()],
            "once at the maximum, never for the answered thread or the stale mail"
        );
        // Lee's mail is due at t0 + 600 + 12 h; the computer slept through that and woke
        // 20 minutes later.
        let woke = t0 + 600 + wait + 20 * 60;
        core.automations_round_at(woke, opened).unwrap();
        core.automations_round_at(woke + 15, opened).unwrap();
        assert_eq!(
            keys_of(&core, "automation:auto-slept:"),
            vec!["automation:auto-slept:event:late".to_string()],
            "once after a short sleep that skipped the exact minute"
        );
        assert_eq!(keys_of(&core, "automation:auto-max:").len(), 1);
    }

    /// Saves a 09:00–19:00 every-2-hours weekday schedule in Kyiv, last handled the evening before.
    async fn save_pulse(core: &Arc<Core>, catch_up: bool) {
        {
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.time_zone = "Europe/Kyiv".into();
            r.settings_update(&s).unwrap();
        }
        core.request(mutation(
            core,
            Operation::AutomationSave,
            json!({"id": "auto-pulse", "name": "Pulse", "enabled": true,
                "trigger": {"kind": "schedule", "days": [1, 2, 3, 4, 5], "time": "09:00",
                    "everyMins": 120, "windowEnd": "19:00"},
                "prompt": "Pulse check.", "deliver": {"today": true}, "catchUp": catch_up}),
        ))
        .await
        .unwrap();
        let mut r = core.repo().unwrap();
        let mut rec = r
            .record("automation", "auto-pulse", None, Some("personal"))
            .unwrap();
        rec.updated_at = ts("2026-12-02T19:30:00+02:00");
        r.put_record(&rec).unwrap();
    }

    #[tokio::test]
    async fn an_interval_slept_through_runs_once_for_its_latest_slot() {
        // Review Focus #4: Connect open since 08:00, the computer asleep 08:50 -> 15:10.
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_pulse(&core, false).await;
        let opened = ts("2026-12-03T08:00:00+02:00");
        let woke = ts("2026-12-03T15:10:00+02:00");
        core.automations_round_at(woke, opened).unwrap();
        core.automations_round_at(woke + 15, opened).unwrap();
        let jobs: Vec<Job> = jobs_of(&core);
        assert_eq!(
            keys_of(&core, "automation:auto-pulse:"),
            vec![format!(
                "automation:auto-pulse:{}",
                ts("2026-12-03T15:00:00+02:00")
            )]
        );
        assert_eq!(jobs[0].payload["trigger"]["kind"], "schedule");
    }

    #[tokio::test]
    async fn an_interval_without_catch_up_skips_a_slot_that_came_while_connect_was_closed() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_pulse(&core, false).await;
        // Connect was closed overnight and opened at 15:10, after the 15:00 slot.
        let opened = ts("2026-12-03T15:10:00+02:00");
        core.automations_round_at(opened, opened).unwrap();
        core.automations_round_at(opened + 60, opened).unwrap();
        assert!(
            keys_of(&core, "automation:auto-pulse:").is_empty(),
            "no catch-up: the 15:00 slot came while Connect was closed"
        );
        // The next slot, with Connect open, runs on time.
        core.automations_round_at(ts("2026-12-03T17:00:30+02:00"), opened)
            .unwrap();
        assert_eq!(
            keys_of(&core, "automation:auto-pulse:"),
            vec![format!(
                "automation:auto-pulse:{}",
                ts("2026-12-03T17:00:00+02:00")
            )]
        );
        assert_eq!(jobs_of(&core)[0].payload["trigger"]["kind"], "schedule");
    }

    #[tokio::test]
    async fn an_interval_with_catch_up_runs_the_latest_missed_slot_once_as_a_catch_up() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        save_pulse(&core, true).await;
        let opened = ts("2026-12-03T15:10:00+02:00");
        core.automations_round_at(opened, opened).unwrap();
        core.automations_round_at(opened + 60, opened).unwrap();
        assert_eq!(
            keys_of(&core, "automation:auto-pulse:"),
            vec![format!(
                "automation:auto-pulse:{}",
                ts("2026-12-03T15:00:00+02:00")
            )]
        );
        assert_eq!(jobs_of(&core)[0].payload["trigger"]["kind"], "catch_up");
    }

    #[tokio::test]
    async fn a_mention_or_name_trigger_matches_autopilot_name_aliases_after_a_sync() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(
            &core,
            Operation::AutopilotSet,
            json!({"nameAliases": ["Tay"]}),
        ))
        .await
        .unwrap();
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            json!({"id": "auto-mention", "name": "When Sam names me", "enabled": true,
                "trigger": {"kind": "event", "event": "chat_from", "senders": ["Sam Okafor"],
                    "scope": "group", "mentionOrName": true},
                "prompt": "Draft a reply.", "deliver": {"today": true}}),
        ))
        .await
        .unwrap();
        core.automations_after_sync().unwrap();
        let chat = |id: &str, text: &str| Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "chat:19:crew".into(),
            revision: "v1".into(),
            updated_at: 5,
            data: json!({"channel": "chat", "chatType": "group", "chatId": "19:crew",
                "conversationId": "chat:19:crew", "title": "Launch crew", "from": "Sam Okafor",
                "isMine": false, "at": 5, "text": text}),
        };
        {
            let mut r = core.repo().unwrap();
            r.put_record(&chat("plain", "Lunch is here")).unwrap();
            r.put_record(&chat("named", "Tay, can you check the rollout?"))
                .unwrap();
        }
        core.automations_after_sync().unwrap();
        assert_eq!(
            keys_of(&core, "automation:auto-mention:"),
            vec!["automation:auto-mention:event:named".to_string()]
        );
    }

    #[tokio::test]
    async fn mentions_at_once_matches_name_aliases_without_a_mention_or_name_flow() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        core.request(mutation(
            &core,
            Operation::AutopilotSet,
            json!({"nameAliases": ["Tay"]}),
        ))
        .await
        .unwrap();
        let mut track = track_json();
        track["mentionsAtOnce"] = true.into();
        core.request(mutation(
            &core,
            Operation::AutomationSave,
            json!({"id": "auto-event", "name": "Sam's asks", "enabled": true,
                "trigger": {"kind": "event", "event": "chat_from", "senders": ["Sam Okafor"],
                    "scope": "group"},
                "prompt": "", "deliver": {}, "track": track}),
        ))
        .await
        .unwrap();
        core.automations_after_sync().unwrap();
        let at = now();
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "named".into(),
                kind: "message".into(),
                connection_id: Some("acct".into()),
                workspace_id: None,
                source: "chat:19:crew".into(),
                revision: "v1".into(),
                updated_at: at,
                data: json!({"channel": "chat", "chatType": "group", "chatId": "19:crew",
                    "conversationId": "chat:19:crew", "title": "Launch crew", "from": "Lee Park",
                    "isMine": false, "at": at, "text": "Tay, can you check the rollout?"}),
            })
            .unwrap();
        core.automations_after_sync().unwrap();
        let got = items(&core);
        assert_eq!(got.len(), 1, "the alias counts as a mention");
        assert_eq!(
            (got[0].stage_id.as_str(), got[0].needs_us_since),
            ("needs", Some(at))
        );
    }

    #[tokio::test]
    async fn tracked_deadlines_round_enqueues_over_with_policy() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed(&core);
        let mut a = event_json();
        a["track"] = track_json();
        a["track"]["limitMins"] = 60.into();
        core.request(mutation(&core, Operation::AutomationSave, a))
            .await
            .unwrap();
        // Monday 2026-12-21 10:00 UTC, the default hours: due at 11:00.
        let since = ts("2026-12-21T10:00:00Z");
        {
            // Saved before the limit passed.
            let mut r = core.repo().unwrap();
            let mut rec = r
                .record("automation", "auto-event", None, Some(PERSONAL))
                .unwrap();
            rec.updated_at = since;
            r.put_record(&rec).unwrap();
        }
        let item = super::super::tracked::TrackedItem {
            automation_id: "auto-event".into(),
            conversation_key: "mail:c-x".into(),
            stage_id: "needs".into(),
            stage_since: since,
            needs_us_since: Some(since),
            opened_at: since,
            last_message_at: since,
            last_source_id: "m-1".into(),
            title: "Q3 budget".into(),
            channel: "mail".into(),
            ..Default::default()
        };
        super::super::tracked::save_tracked(&mut core.repo().unwrap(), "acct", "personal", &item)
            .unwrap();
        core.tracked_deadlines_round(since + 3_660).unwrap();
        let r = core.repo().unwrap();
        let key = format!("tracked:acct:mail:c-x:{}:over", since + 3_600);
        let jobs: Vec<Job> = r
            .jobs()
            .unwrap()
            .into_iter()
            .filter(|j| j.key.starts_with("tracked:"))
            .collect();
        assert_eq!(
            jobs.len(),
            1,
            "{:?}",
            jobs.iter().map(|j| &j.key).collect::<Vec<_>>()
        );
        assert_eq!(jobs[0].key, key);
        assert_eq!(jobs[0].policy, r.policy(Some(PERSONAL), None).unwrap());
    }

    // ---- Teams channel threads ----

    const THREADS: &str = "team-1:chan-1";
    const CLIENT: (&str, &str) = ("u-client", "Robin Vale");
    const TEAMMATE: (&str, &str) = ("u-ann", "Ann Lee");
    const OUTSIDER: (&str, &str) = ("u-out", "Casey Moss");
    const ME: (&str, &str) = ("me-1", "Taylor Reed");

    /// The test account with Teams channels allowed.
    fn seed_channels(core: &Core) {
        seed(core);
        let mut r = core.repo().unwrap();
        let mut c = r.connection("acct").unwrap();
        c.enabled.push("channels".into());
        c.scopes.push("ChannelMessage.Read.All".into());
        r.save_connection(&c).unwrap();
    }
    /// A flow that only tracks the threads of [`THREADS`], with `team` on our side.
    fn client_flow(team: &[(&str, &str)]) -> Value {
        let mut track = track_json();
        track["ourSide"] = team
            .iter()
            .map(|(id, name)| json!({"name": name, "userId": id}))
            .collect();
        json!({"id": "auto-clients", "name": "Client channels", "enabled": true,
            "trigger": {"kind": "event", "event": "channel_message", "channels": [THREADS]},
            "prompt": "", "deliver": {}, "track": track})
    }
    fn post(id: &str, thread: &str, from: (&str, &str), text: &str, at: i64) -> Record {
        Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: format!("channel:{THREADS}"),
            revision: "v1".into(),
            updated_at: at,
            data: json!({"channel": "chat", "chatKind": "team_channel", "chatType": "channel",
                "teamId": "team-1", "channelId": "chan-1", "channelName": "acme-support",
                "title": "Acme · #acme-support",
                "conversationId": format!("channel:{THREADS}:{thread}"),
                "from": from.1, "fromId": from.0, "isMine": from.0 == ME.0, "at": at, "text": text}),
        }
    }
    /// One thread's posts a minute apart from `start`, ids `<thread>-0`, `<thread>-1`...
    fn thread(name: &str, start: i64, posts: &[((&str, &str), &str)]) -> Vec<Record> {
        posts
            .iter()
            .enumerate()
            .map(|(n, (from, text))| {
                post(
                    &format!("{name}-{n}"),
                    name,
                    *from,
                    text,
                    start + 60 * n as i64,
                )
            })
            .collect()
    }
    fn put_all(core: &Core, posts: &[Record]) {
        let mut r = core.repo().unwrap();
        for p in posts {
            r.put_record(p).unwrap();
        }
    }
    async fn save_flow(core: &Arc<Core>, flow: Value) {
        core.request(mutation(core, Operation::AutomationSave, flow))
            .await
            .unwrap();
    }
    /// `posts` through `tracked::replay` with `flow`.
    fn replayed(flow: &Value, posts: &[Record]) -> Option<super::super::tracked::TrackedItem> {
        let mut a: Automation = serde_json::from_value(flow.clone()).unwrap();
        a.normalize();
        let mut msgs: Vec<MessageIn> = posts.iter().map(MessageIn::from_record).collect();
        tracked::replay(
            &a,
            &EventBatch::default(),
            &mut msgs,
            &tracked::MoveTo::new(),
        )
    }
    /// What the flow stores for `posts`: all read in one sync round, or one round per post.
    async fn synced(
        flow: &Value,
        posts: &[Record],
        round_each: bool,
    ) -> Option<super::super::tracked::TrackedItem> {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed_channels(&core);
        save_flow(&core, flow.clone()).await;
        core.automations_after_sync().unwrap();
        for round in posts.chunks(if round_each { 1 } else { posts.len() }) {
            put_all(&core, round);
            core.automations_after_sync().unwrap();
        }
        assert!(jobs_of(&core).is_empty(), "a tracking flow runs nothing");
        items(&core).pop()
    }

    /// One message of a test thread: who wrote it (id and name) and what.
    type Said<'a> = ((&'a str, &'a str), &'a str);

    #[tokio::test]
    async fn replay_matches_the_sync_round() {
        let flow = client_flow(&[TEAMMATE]);
        let ask = (CLIENT, "The export page is empty, can you check?");
        let fix = (TEAMMATE, "Please try again, the filter was wrong");
        let cases: [(&str, Vec<Said>, &str); 5] = [
            ("question", vec![ask], "needs"),
            ("team answer", vec![ask, fix], "set"),
            (
                "outsider answer",
                vec![ask, (OUTSIDER, "Same on my side")],
                "needs",
            ),
            (
                "answer, new question",
                vec![ask, fix, (CLIENT, "And the import page?")],
                "needs",
            ),
            ("my answer", vec![ask, (ME, "Fixed it")], "wait"),
        ];
        for (name, posts, stage) in cases {
            let posts = thread("t", now() - 3_600, &posts);
            let want = replayed(&flow, &posts).unwrap();
            assert_eq!(want.stage_id, stage, "{name}");
            for round_each in [false, true] {
                let got = synced(&flow, &posts, round_each).await.unwrap();
                assert_eq!(got, want, "{name}, a round each: {round_each}");
            }
        }
    }

    #[tokio::test]
    async fn a_thread_our_side_started_waits_for_someone_else_to_write() {
        let flow = client_flow(&[TEAMMATE]);
        for starter in [TEAMMATE, ME] {
            let notice = [
                (starter, "Maintenance tonight at 22:00"),
                (TEAMMATE, "It will take an hour"),
            ];
            let quiet = thread("t", now() - 3_600, &notice);
            assert_eq!(replayed(&flow, &quiet), None);
            assert_eq!(synced(&flow, &quiet, false).await, None);
            assert_eq!(synced(&flow, &quiet, true).await, None);

            let asked = thread(
                "t",
                now() - 3_600,
                &[
                    notice[0],
                    notice[1],
                    (CLIENT, "Will the reports work then?"),
                ],
            );
            let want = replayed(&flow, &asked).unwrap();
            assert_eq!(
                (want.stage_id.as_str(), want.last_source_id.as_str()),
                ("needs", "t-2")
            );
            assert_eq!(want.needs_us_since, asked[2].data["at"].as_i64());
            assert_eq!(synced(&flow, &asked, false).await, Some(want.clone()));
            assert_eq!(synced(&flow, &asked, true).await, Some(want));
        }
    }

    #[tokio::test]
    async fn settled_messages_close_answered_threads() {
        let flow = client_flow(&[TEAMMATE]);
        let ask = (CLIENT, "The export page is empty, can you check?");
        let fix = (TEAMMATE, "Please open it again");
        let cases: [(&[Said], &str); 17] = [
            (
                &[
                    ask,
                    fix,
                    (CLIENT, "I'll try it"),
                    (CLIENT, "Thank you, that helped"),
                ],
                "set",
            ),
            (
                &[
                    ask,
                    fix,
                    (CLIENT, "I'll try it"),
                    (CLIENT, "Thank you Ann Lee! 🙂"),
                ],
                "set",
            ),
            (
                &[
                    ask,
                    fix,
                    (CLIENT, "Спробую"),
                    (CLIENT, "Дуже дякую за допомогу!"),
                ],
                "set",
            ),
            (&[ask, (CLIENT, "It works now, thanks")], "set"),
            (&[ask, (CLIENT, "Заработало, спасибо")], "set"),
            (
                &[
                    ask,
                    (OUTSIDER, "Try again"),
                    (CLIENT, "Alex Kim now I have access, thanks for the help."),
                ],
                "set",
            ),
            (
                &[
                    ask,
                    (ME, "Fixed on our side"),
                    (CLIENT, "Thanks a lot, Taylor!"),
                ],
                "set",
            ),
            (
                &[ask, (OUTSIDER, "Try another browser"), (CLIENT, "Thanks!")],
                "needs",
            ),
            (
                &[
                    ask,
                    (OUTSIDER, "Try another browser"),
                    (CLIENT, "Thank you Casey Moss!"),
                ],
                "needs",
            ),
            (&[ask, fix, (CLIENT, "Thanks, but it still fails")], "needs"),
            (&[ask, fix, (CLIENT, "Дякую, але не працює")], "needs"),
            (
                &[
                    ask,
                    fix,
                    (CLIENT, "Also the import page is empty"),
                    (CLIENT, "Thanks!"),
                ],
                "needs",
            ),
            (
                &[
                    ask,
                    fix,
                    (CLIENT, "And the import page?"),
                    (CLIENT, "thanks in advance"),
                ],
                "needs",
            ),
            (&[ask, fix, (CLIENT, "not solved")], "needs"),
            (
                &[
                    ask,
                    fix,
                    (CLIENT, "Thank you, can you also check the import page?"),
                ],
                "needs",
            ),
            (&[ask, fix, (CLIENT, "Не решено")], "needs"),
            (
                &[
                    ask,
                    fix,
                    (CLIENT, "Thank you Ann Lee!"),
                    (CLIENT, "The page is empty again"),
                ],
                "needs",
            ),
        ];
        for (posts, stage) in cases {
            let posts = thread("t", now() - 3_600, posts);
            let said: Vec<&str> = posts
                .iter()
                .map(|p| p.data["text"].as_str().unwrap())
                .collect();
            let want = replayed(&flow, &posts).unwrap();
            assert_eq!(want.stage_id, stage, "{said:?}");
            assert_eq!(synced(&flow, &posts, true).await, Some(want), "{said:?}");
        }
        for lone in ["Thanks all", "It works now, thanks", "👍", "Дякую, Анно!"] {
            let posts = thread(
                "t",
                now() - 60,
                &[(TEAMMATE, "Release is out"), (CLIENT, lone)],
            );
            assert_eq!(replayed(&flow, &posts), None, "{lone}");
        }
    }

    #[tokio::test]
    async fn thanks_keep_the_wait_where_it_started() {
        // A mention of the user is what this flow answers at once; naming them in thanks is not.
        let mut flow = client_flow(&[TEAMMATE]);
        flow["track"]["mentionsAtOnce"] = true.into();
        let mut posts = thread(
            "t",
            now() - 3_600,
            &[
                (CLIENT, "The export page is empty"),
                (OUTSIDER, "Try another browser"),
                (CLIENT, "Thank you Taylor Reed!"),
            ],
        );
        posts[2].data["mentionsMe"] = true.into();
        let waiting = replayed(&flow, &posts).unwrap();
        assert_eq!(waiting.needs_us_since, posts[0].data["at"].as_i64());
        posts[1].data["isMine"] = true.into();
        assert_eq!(replayed(&flow, &posts).unwrap().stage_id, "set");
    }

    #[tokio::test]
    async fn our_sides_own_thread_starts_no_run() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed_channels(&core);
        let mut flow = client_flow(&[TEAMMATE]);
        flow["prompt"] = "Summarize the question.".into();
        flow["deliver"] = json!({"today": true});
        save_flow(&core, flow).await;
        core.automations_after_sync().unwrap();
        put_all(
            &core,
            &thread("t", now() - 60, &[(TEAMMATE, "Maintenance tonight")]),
        );
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty());
        put_all(&core, &thread("q", now(), &[(CLIENT, "Is it down?")]));
        core.automations_after_sync().unwrap();
        assert_eq!(jobs_of(&core).len(), 1);
    }

    fn stored_thread(core: &Core, name: &str) -> super::super::tracked::TrackedItem {
        let key = format!("chat:channel:{THREADS}:{name}");
        items(core)
            .into_iter()
            .find(|i| i.conversation_key == key)
            .unwrap_or_else(|| panic!("no item for {name}"))
    }
    /// The conversations that need us now, by thread name.
    fn needing_us(core: &Core) -> Vec<String> {
        let r = core.repo().unwrap();
        let flows = load_automations(&r).unwrap();
        let mut names: Vec<String> = tracked::list_tracked(&r, "acct", PERSONAL)
            .iter()
            .filter(|i| {
                let flow = flows.iter().find(|(_, a)| a.id == i.automation_id);
                let cur = tracked::current_stage(i, flow.map(|(_, a)| a), now());
                cur.kind == StageKind::NeedsUs && !cur.hidden
            })
            .map(|i| i.conversation_key.rsplit(':').next().unwrap().to_string())
            .collect();
        names.sort();
        names
    }
    async fn toggle(core: &Arc<Core>, enabled: bool) {
        core.request(mutation(
            core,
            Operation::AutomationToggle,
            json!({"id": "auto-clients", "enabled": enabled}),
        ))
        .await
        .unwrap();
    }
    /// Threads as they come in client channels; only `open`, `still` and `outsider` wait for us.
    fn client_threads(start: i64) -> Vec<Record> {
        let ask = (CLIENT, "The export page is empty, can you check?");
        [
            thread("open", start, &[ask]),
            thread(
                "thanks",
                start,
                &[
                    ask,
                    (TEAMMATE, "Please open it again"),
                    (CLIENT, "Thank you Ann Lee! 🙂"),
                ],
            ),
            thread(
                "solved",
                start,
                &[
                    ask,
                    (OUTSIDER, "Try again"),
                    (CLIENT, "Casey Moss now I have access, thanks for the help."),
                ],
            ),
            thread("answered", start, &[ask, (TEAMMATE, "Fixed, sorry")]),
            thread("outsider", start, &[ask, (OUTSIDER, "Same for me")]),
            thread(
                "notice",
                start,
                &[
                    (TEAMMATE, "Maintenance tonight at 22:00"),
                    (CLIENT, "Thanks!"),
                ],
            ),
            thread(
                "still",
                start,
                &[
                    ask,
                    (TEAMMATE, "Please open it again"),
                    (CLIENT, "Thanks, but it is still empty"),
                ],
            ),
        ]
        .concat()
    }
    /// The channel posts of [`client_threads`], read before any flow tracked them.
    fn read_before(core: &Core) {
        seed_channels(core);
        core.automations_after_sync().unwrap();
        put_all(core, &client_threads(now() - 7_200));
        core.automations_after_sync().unwrap();
        assert!(items(core).is_empty());
    }

    #[tokio::test]
    async fn only_open_client_threads_need_us() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed_channels(&core);
        save_flow(&core, client_flow(&[TEAMMATE])).await;
        core.automations_after_sync().unwrap();
        put_all(&core, &client_threads(now() - 7_200));
        core.automations_after_sync().unwrap();
        assert_eq!(needing_us(&core), ["open", "outsider", "still"]);
    }

    #[tokio::test]
    async fn turning_on_tracks_channels_already_read() {
        for saved_off in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let core = core(dir.path());
            read_before(&core);
            let mut flow = client_flow(&[TEAMMATE]);
            flow["enabled"] = (!saved_off).into();
            save_flow(&core, flow).await;
            if saved_off {
                assert!(items(&core).is_empty(), "a flow that is off tracks nothing");
                toggle(&core, true).await;
            }
            assert_eq!(needing_us(&core), ["open", "outsider", "still"]);
            let before = items(&core);
            core.automations_after_sync().unwrap();
            assert_eq!(
                items(&core),
                before,
                "the next round finds them as they are"
            );
        }
    }

    #[tokio::test]
    async fn turning_on_reads_only_covered_recent_posts() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed_channels(&core);
        let day = 86_400;
        let ask = (CLIENT, "Is the report late?");
        let mut elsewhere = thread("elsewhere", now() - 60, &[ask]);
        elsewhere[0].source = "channel:team-1:chan-2".into();
        let mut deleted = thread("deleted", now() - 60, &[ask]);
        deleted[0].data["deleted"] = true.into();
        put_all(&core, &thread("old", now() - 20 * day, &[ask]));
        put_all(&core, &elsewhere);
        put_all(&core, &deleted);
        // An old thread with a recent reply is read from its first post.
        let mut woken = thread("woken", now() - 20 * day, &[ask, (OUTSIDER, "Same for me")]);
        woken[1].data["at"] = (now() - day).into();
        put_all(&core, &woken);
        save_flow(&core, client_flow(&[TEAMMATE])).await;
        assert_eq!(needing_us(&core), ["woken"]);
        assert_eq!(
            stored_thread(&core, "woken").needs_us_since,
            woken[0].data["at"].as_i64()
        );
    }

    #[tokio::test]
    async fn a_team_change_moves_open_items() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed_channels(&core);
        save_flow(&core, client_flow(&[])).await;
        core.automations_after_sync().unwrap();
        put_all(&core, &client_threads(now() - 7_200));
        core.automations_after_sync().unwrap();
        assert_eq!(
            needing_us(&core),
            ["answered", "notice", "open", "outsider", "still", "thanks"]
        );
        // The notice was opened by the teammate's own post: once they are on our side, nobody
        // is left waiting in it.
        save_flow(&core, client_flow(&[TEAMMATE])).await;
        assert_eq!(needing_us(&core), ["open", "outsider", "still"]);
        save_flow(&core, client_flow(&[TEAMMATE, OUTSIDER])).await;
        assert_eq!(needing_us(&core), ["open", "still"]);
        // Taken off again: their answer is no longer ours.
        save_flow(&core, client_flow(&[TEAMMATE])).await;
        assert_eq!(needing_us(&core), ["open", "outsider", "still"]);
    }

    #[tokio::test]
    async fn set_aside_until_a_new_message() {
        let start = now() - 3_600;
        let ask = (CLIENT, "Lunch at noon?");
        let posts = thread("t", start, &[ask, (OUTSIDER, "Count me in")]);
        let later = thread(
            "t",
            start,
            &[
                ask,
                (OUTSIDER, "Count me in"),
                (CLIENT, "Is the export down?"),
            ],
        );
        let mut flow = client_flow(&[TEAMMATE]);
        assert_eq!(replayed(&flow, &posts).unwrap().stage_id, "needs");
        flow["track"]["setAside"] =
            json!([{"conversation": format!("chat:channel:{THREADS}:t"), "at": start + 60}]);
        let marked = replayed(&flow, &posts).unwrap();
        assert_eq!(marked.manual_stage_id.as_deref(), Some("set"));
        // Followed live, the mark works the same.
        assert_eq!(synced(&flow, &posts, false).await, Some(marked));
        for item in [
            replayed(&flow, &later).unwrap(),
            synced(&flow, &later, false).await.unwrap(),
            synced(&flow, &later, true).await.unwrap(),
        ] {
            assert_eq!(
                (item.manual_stage_id, item.stage_id),
                (None, "needs".into())
            );
        }
    }

    #[tokio::test]
    async fn setting_aside_moves_the_live_item_on_save_and_back() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        read_before(&core);
        save_flow(&core, client_flow(&[TEAMMATE])).await;
        assert_eq!(needing_us(&core), ["open", "outsider", "still"]);
        let at = stored_thread(&core, "outsider").last_message_at;
        let mut flow = client_flow(&[TEAMMATE]);
        flow["track"]["setAside"] =
            json!([{"conversation": format!("chat:channel:{THREADS}:outsider"), "at": at}]);
        save_flow(&core, flow.clone()).await;
        assert_eq!(needing_us(&core), ["open", "still"]);
        core.automations_after_sync().unwrap();
        // Moved back by hand in the Inbox: a later save leaves it there.
        core.request(mutation(
            &core,
            Operation::TrackedMove,
            json!({"itemId": format!("chat:channel:{THREADS}:outsider"), "stageId": "needs"}),
        ))
        .await
        .unwrap();
        save_flow(&core, flow).await;
        assert_eq!(needing_us(&core), ["open", "outsider", "still"]);

        let mut flow = client_flow(&[TEAMMATE]);
        let at = stored_thread(&core, "open").last_message_at;
        flow["track"]["setAside"] =
            json!([{"conversation": format!("chat:channel:{THREADS}:open"), "at": at}]);
        save_flow(&core, flow).await;
        assert_eq!(needing_us(&core), ["outsider", "still"]);
        save_flow(&core, client_flow(&[TEAMMATE])).await;
        assert_eq!(needing_us(&core), ["open", "outsider", "still"], "Undo");
    }

    #[tokio::test]
    async fn old_marks_are_dropped_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed_channels(&core);
        let mut flow = client_flow(&[TEAMMATE]);
        let mark = |n: i64, at: i64| json!({"conversation": format!("chat:c{n}"), "at": at});
        let recent = now() - 86_400;
        let mut marks: Vec<Value> = (0..210).map(|n| mark(n, recent + n)).collect();
        marks.push(mark(999, now() - 31 * 86_400));
        flow["track"]["setAside"] = marks.into();
        save_flow(&core, flow).await;
        let stored = core
            .repo()
            .unwrap()
            .record("automation", "auto-clients", None, Some(PERSONAL))
            .unwrap();
        let kept = stored.data["track"]["setAside"].as_array().unwrap();
        assert_eq!(kept.len(), 200);
        assert_eq!(kept[0], mark(10, recent + 10));
        assert_eq!(kept[199], mark(209, recent + 209));
    }

    #[tokio::test]
    async fn an_item_whose_first_post_is_gone_stays_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed_channels(&core);
        save_flow(&core, client_flow(&[])).await;
        core.automations_after_sync().unwrap();
        let posts = thread(
            "t",
            now() - 3_600,
            &[
                (CLIENT, "Is it late?"),
                (OUTSIDER, "Yes"),
                (CLIENT, "Since when?"),
            ],
        );
        put_all(&core, &posts);
        core.automations_after_sync().unwrap();
        let before = stored_thread(&core, "t");
        core.repo()
            .unwrap()
            .delete_record("message", "t-0", "acct", "")
            .unwrap();
        save_flow(&core, client_flow(&[TEAMMATE])).await;
        assert_eq!(stored_thread(&core, "t"), before);
    }

    #[tokio::test]
    async fn a_manual_stage_survives_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        read_before(&core);
        save_flow(&core, client_flow(&[])).await;
        for (name, stage) in [("open", "wait"), ("answered", "needs")] {
            tracked_move(
                &core,
                json!({"itemId": format!("chat:channel:{THREADS}:{name}"), "stageId": stage}),
            )
            .await
            .unwrap();
        }
        let before = (
            stored_thread(&core, "open"),
            stored_thread(&core, "answered"),
        );
        save_flow(&core, client_flow(&[TEAMMATE])).await;
        toggle(&core, false).await;
        toggle(&core, true).await;
        assert_eq!(
            (
                stored_thread(&core, "open"),
                stored_thread(&core, "answered")
            ),
            before
        );
        assert_eq!(needing_us(&core), ["answered", "outsider", "still"]);
    }

    #[tokio::test]
    async fn another_flows_conversation_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        read_before(&core);
        save_flow(&core, client_flow(&[])).await;
        let before = items(&core);
        let mut other = client_flow(&[TEAMMATE]);
        other["id"] = "auto-other".into();
        other["name"] = "A second look".into();
        save_flow(&core, other).await;
        assert_eq!(items(&core), before);
    }

    #[tokio::test]
    async fn turning_on_queues_no_claude_run() {
        let dir = tempfile::tempdir().unwrap();
        let runner = Arc::new(FakeRunner::new(vec![]));
        let core = test_core(dir.path(), runner.clone(), ready());
        read_before(&core);
        let mut flow = client_flow(&[TEAMMATE]);
        flow["prompt"] = "Summarize the question.".into();
        flow["deliver"] = json!({"today": true});
        save_flow(&core, flow.clone()).await;
        assert_eq!(needing_us(&core), ["open", "outsider", "still"]);
        core.automations_after_sync().unwrap();
        assert!(jobs_of(&core).is_empty());
        assert!(runner.calls().is_empty());
        // Matching by meaning needs Claude's judgment, so such a flow opens nothing by itself.
        flow["id"] = "auto-meaning".into();
        flow["meaning"] = json!({"description": "Questions about exports"});
        core.request(mutation(
            &core,
            Operation::AutomationDelete,
            json!({"id": "auto-clients"}),
        ))
        .await
        .unwrap();
        save_flow(&core, flow).await;
        assert!(items(&core).is_empty());
    }

    #[tokio::test]
    async fn conversations_already_late_when_a_flow_is_saved_send_no_overdue() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(dir.path());
        seed_channels(&core);
        {
            // Working hours around the clock, so the test does not depend on when it runs.
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.quiet_start = "00:00".into();
            s.quiet_end = "00:00".into();
            r.settings_update(&s).unwrap();
        }
        let mut flow = client_flow(&[TEAMMATE]);
        flow["track"]["limitMins"] = 60.into();
        flow["track"]["workingHours"] =
            json!({"days": [1, 2, 3, 4, 5, 6, 7], "start": "00:00", "end": "23:59"});
        put_all(&core, &client_threads(now() - 6 * 3_600));
        put_all(&core, &thread("fresh", now(), &[(CLIENT, "Is it down?")]));
        save_flow(&core, flow.clone()).await;
        let sent = |core: &Core| {
            let r = core.repo().unwrap();
            let mut keys: Vec<String> = r.jobs().unwrap().into_iter().map(|j| j.key).collect();
            keys.retain(|k| k.starts_with("tracked:"));
            keys
        };
        core.tracked_deadlines_round(now()).unwrap();
        assert!(sent(&core).is_empty(), "{:?}", sent(&core));
        flow["track"]["limitMins"] = 90.into();
        save_flow(&core, flow).await;
        core.tracked_deadlines_round(now()).unwrap();
        assert!(sent(&core).is_empty(), "{:?}", sent(&core));
        // One that becomes late after the save is still announced.
        core.tracked_deadlines_round(now() + 2 * 3_600).unwrap();
        let keys = sent(&core);
        assert_eq!(keys.len(), 1, "{keys:?}");
        assert!(keys[0].contains(":fresh:") && keys[0].ends_with(":over"));
    }
}

#[cfg(test)]
mod deadline_tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::ai::tests::ready;
    use crate::workspace::test_core;
    use crate::workspace::working_hours::{self, WorkingHours};
    use chrono::TimeZone;
    use std::sync::Arc;

    const KYIV: chrono_tz::Tz = chrono_tz::Europe::Kyiv;

    /// Kyiv wall time on Monday 2026-12-21 (`d` = 0) or the days after.
    fn at(d: u32, h: u32, m: u32) -> i64 {
        KYIV.with_ymd_and_hms(2026, 12, 21 + d, h, m, 0)
            .unwrap()
            .timestamp()
    }
    /// Kyiv, default hours (Mon–Fri 09:00–18:00), no quiet hours, no focus.
    fn settings() -> Settings {
        Settings {
            time_zone: "Europe/Kyiv".into(),
            quiet_start: "00:00".into(),
            quiet_end: "00:00".into(),
            ..Settings::default()
        }
    }
    fn flow(limit: i64) -> Automation {
        let mut a: Automation = serde_json::from_value(json!({"id":"flow-1","name":"Budget asks",
            "enabled":true,
            "trigger":{"kind":"event","event":"mail_from","senders":["@epam.com"]},
            "read":{"triggerConversation":true},"prompt":"Track it.","ai":{},
            "deliver":{"today":true},"catchUp":false,
            "track":{"stages":[
                {"id":"needs","label":"Needs you","kind":"needs_us"},
                {"id":"wait","label":"Waiting","kind":"waiting"},
                {"id":"set","label":"Set","kind":"done"}],
                "limitMins": limit}}))
        .unwrap();
        a.id = "flow-1".into();
        a
    }
    /// An item that started needing us at `since`.
    fn item(since: i64) -> TrackedItem {
        TrackedItem {
            automation_id: "flow-1".into(),
            conversation_key: "mail:conv-1".into(),
            stage_id: "needs".into(),
            stage_since: since,
            opened_at: since,
            last_message_at: since,
            last_source_id: "m-1".into(),
            title: "Q3 budget".into(),
            channel: "mail".into(),
            needs_us_since: Some(since),
            ..Default::default()
        }
    }
    fn keys(jobs: &[Job]) -> Vec<String> {
        jobs.iter().map(|j| j.key.clone()).collect()
    }
    fn run_jobs(i: &TrackedItem, f: &Automation, s: &Settings, now: i64) -> Vec<Job> {
        deadline_jobs(std::slice::from_ref(i), &[(0, f.clone())], s, "acct", now)
    }
    fn run(i: &TrackedItem, f: &Automation, s: &Settings, now: i64) -> Vec<String> {
        keys(&run_jobs(i, f, s, now))
    }

    #[test]
    fn alerts_switched_off_send_none() {
        let (i, mut f, s) = (item(at(0, 10, 0)), flow(60), settings());
        assert_eq!(run(&i, &f, &s, at(0, 11, 1)).len(), 1);
        f.track.as_mut().unwrap().alerts_off = true;
        for now in [at(0, 10, 31), at(0, 11, 1)] {
            assert!(run(&i, &f, &s, now).is_empty());
        }
    }

    #[test]
    fn near_then_over_once_each() {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        // 10:00 + 60 working minutes: near at 10:30, due at 11:00.
        let (i, f, s) = (item(at(0, 10, 0)), flow(60), settings());
        let due = at(0, 11, 0);
        let near = format!("tracked:acct:mail:conv-1:{due}:near");
        let over = format!("tracked:acct:mail:conv-1:{due}:over");
        assert!(run(&i, &f, &s, at(0, 10, 29)).is_empty());
        let mut r = core.repo().unwrap();
        for now in [at(0, 10, 31), at(0, 10, 32), at(0, 11, 1), at(0, 11, 2)] {
            for job in run_jobs(&i, &f, &s, now) {
                r.enqueue(&job).unwrap();
            }
        }
        let stored: Vec<Job> = r
            .jobs()
            .unwrap()
            .into_iter()
            .filter(|j| j.key.starts_with("tracked:"))
            .collect();
        let mut got = keys(&stored);
        got.sort();
        assert_eq!(got, [near.clone(), over.clone()]);
        let near_job = stored.iter().find(|j| j.key == near).unwrap();
        assert_eq!(near_job.kind, "notification");
        assert_eq!(near_job.due_at, at(0, 10, 31));
        assert_eq!(near_job.workspace_id.as_deref(), Some(PERSONAL));
        assert_eq!(near_job.payload["title"], "30 min left");
        assert_eq!(near_job.payload["body"], "Q3 budget");
        assert_eq!(near_job.payload["itemId"], "m-1");
        assert_eq!(near_job.payload["automationId"], "flow-1");
        assert_eq!(near_job.payload["route"], "inbox");
        assert_eq!(near_job.payload["notificationKey"], "tracked:flow-1:near");
        let over_job = stored.iter().find(|j| j.key == over).unwrap();
        assert_eq!(over_job.payload["title"], "Overdue");
        assert_eq!(over_job.payload["notificationKey"], "tracked:flow-1:over");
        assert_eq!(over_job.due_at, at(0, 11, 1));
    }

    #[test]
    fn none_outside_hours_then_at_next_start() {
        // Monday 16:00 + 120 working minutes: near at 17:30, due at 18:00; the app was closed
        // from 17:00 until the next morning.
        let (i, f, s) = (item(at(0, 16, 0)), flow(120), settings());
        let due = at(0, 18, 0);
        assert!(run(&i, &f, &s, at(1, 7, 30)).is_empty());
        assert_eq!(
            run(&i, &f, &s, at(1, 9, 0)),
            [format!("tracked:acct:mail:conv-1:{due}:over")]
        );
    }

    #[test]
    fn held_during_focus_or_quiet() {
        let (i, f) = (item(at(0, 10, 0)), flow(60));
        let now = at(0, 10, 31);
        let mut focus = settings();
        focus.focus_until = Some(now + 600);
        assert!(run(&i, &f, &focus, now).is_empty());
        let mut quiet = settings();
        quiet.quiet_start = "10:00".into();
        quiet.quiet_end = "11:00".into();
        assert!(run(&i, &f, &quiet, now).is_empty());
        let mut ended = settings();
        ended.focus_until = Some(now - 1);
        assert_eq!(run(&i, &f, &ended, now).len(), 1);
    }

    #[test]
    fn none_when_not_needs_us_hidden_or_moved() {
        let s = settings();
        let now = at(0, 11, 1);
        let open = item(at(0, 10, 0));
        assert_eq!(run(&open, &flow(60), &s, now).len(), 1);
        let mut moved = open.clone();
        moved.stage_id = "wait".into();
        assert!(run(&moved, &flow(60), &s, now).is_empty());
        let mut by_hand = open.clone();
        by_hand.manual_stage_id = Some("set".into());
        assert!(run(&by_hand, &flow(60), &s, now).is_empty());
        let mut off = flow(60);
        off.enabled = false;
        assert!(run(&open, &off, &s, now).is_empty());
        let mut quiet = open.clone();
        quiet.last_message_at = now - tracked::QUIET_SECS - 1;
        assert!(run(&quiet, &flow(60), &s, now).is_empty());
        let mut unlimited = flow(60);
        unlimited.track.as_mut().unwrap().limit_mins = None;
        assert!(run(&open, &unlimited, &s, now).is_empty());
        assert!(deadline_jobs(std::slice::from_ref(&open), &[], &s, "acct", now).is_empty());
        // The limit edited while the item is open: a new due moment, so a new key.
        let later = at(0, 11, 31);
        assert_eq!(
            run(&open, &flow(90), &s, later),
            [format!("tracked:acct:mail:conv-1:{}:over", at(0, 11, 30))]
        );
        assert_ne!(
            run(&open, &flow(60), &s, later),
            run(&open, &flow(90), &s, later)
        );
    }

    #[test]
    fn no_near_when_limit_30() {
        let (i, f, s) = (item(at(0, 10, 0)), flow(30), settings());
        for m in [0, 1, 15, 29] {
            assert!(run(&i, &f, &s, at(0, 10, m)).is_empty(), "10:{m:02}");
        }
        assert_eq!(
            run(&i, &f, &s, at(0, 10, 30)),
            [format!("tracked:acct:mail:conv-1:{}:over", at(0, 10, 30))]
        );
    }

    #[test]
    fn window_end_grace() {
        // Due at 18:00, the window end: it still goes out within five minutes after.
        let (i, f, s) = (item(at(0, 16, 0)), flow(120), settings());
        let due = at(0, 18, 0);
        assert_eq!(
            run(&i, &f, &s, due + 4 * 60),
            [format!("tracked:acct:mail:conv-1:{due}:over")]
        );
        assert!(run(&i, &f, &s, due + working_hours::GRACE_SECS).is_empty());
        // Near at 17:30 goes out inside the hours.
        assert_eq!(
            run(&i, &f, &s, at(0, 17, 30)),
            [format!("tracked:acct:mail:conv-1:{due}:near")]
        );
    }

    #[test]
    fn flow_override_hours_set_the_due_moment() {
        let mut f = flow(60);
        f.track.as_mut().unwrap().working_hours = Some(WorkingHours {
            days: (1..=5).collect(),
            start: "13:00".into(),
            end: "18:00".into(),
        });
        let i = item(at(0, 10, 0));
        assert_eq!(
            run(&i, &f, &settings(), at(0, 14, 1)),
            [format!("tracked:acct:mail:conv-1:{}:over", at(0, 14, 0))]
        );
    }

    #[test]
    fn settings_hours_set_the_due_moment() {
        let mut s = settings();
        s.working_hours.start = "12:00".into();
        let i = item(at(0, 10, 0));
        assert!(run(&i, &flow(60), &s, at(0, 11, 1)).is_empty());
        assert_eq!(
            run(&i, &flow(60), &s, at(0, 13, 1)),
            [format!("tracked:acct:mail:conv-1:{}:over", at(0, 13, 0))]
        );
    }
}
