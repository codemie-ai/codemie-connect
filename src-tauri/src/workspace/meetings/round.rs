//! The background look at meetings: which ended meetings to check, which found transcripts to
//! save (and when a failed save is tried again), which saved ones get notes by themselves, and
//! when a meeting stops waiting.
use super::model::*;
use super::notes_job::AutoNotes;
use super::record::{parse, saved, slot, store};
use super::transcripts;
use super::watch::{self, Gap, Write};
use crate::workspace::{
    graph,
    models::*,
    new_job,
    repository::{record_selected, source_permitted},
    workspace_id_active, Core,
};
use serde_json::json;
use std::collections::{HashMap, HashSet};

/// Round jobs belong to the workspace Connect boots into.
const PERSONAL: &str = "personal";
/// Finished check and save jobs are kept this long (a slot each, so a meeting without a
/// transcript leaves up to 144 a day), then the round deletes them.
const JOBS_KEPT: i64 = 48 * 3600;

/// Checks start this long after a meeting starts, so one that ends early is found within a
/// slot of its end; the look for a later transcript waits this long after the scheduled end.
pub(super) const CHECK_AFTER: i64 = 5 * 60;

/// The most checks, and the most saves, one round queues.
pub(super) const ROUND_LIMIT: usize = 25;

/// A save that failed with one of these is tried again by the round in its next slot, within
/// the check window: they pass by themselves, and `needs_login` passes once the person signs in
/// again (the round runs only while the account is connected). The rest (`folder_unwritable`,
/// `transcript_missing`, a save the person stopped, …) wait for the person.
pub(super) const RETRYABLE: [&str; 4] = ["throttled", "offline", "provider", "needs_login"];

/// How long after a meeting ended the round still tries a failed save of a found transcript.
pub(super) const RETRY_FOR: i64 = 24 * 3600;

/// A meeting with notes made from its recording alone, no Teams transcript yet: Teams' may
/// still come within the check window, and its banner offers notes with both. Not once Teams
/// refused it.
fn teams_may_follow(m: &MeetingRecord) -> bool {
    m.transcript_ids.is_empty()
        && m.imported.is_none()
        && !m.teams_blocked
        && super::sources::has_ready(m)
        && m.docs
            .iter()
            .any(|d| d.source.as_deref() == Some("recording"))
}

/// A Teams meeting worth asking Teams about: not declined, cancelled or all-day, with a join
/// link, started at least 5 minutes ago and ended less than two hours ago. It is asked while it
/// is still on too: Teams lists a transcript once the meeting ends, which may be early.
pub(super) fn checkable(event: &Record, now: i64) -> bool {
    let d = &event.data;
    let start = graph::timestamp(d["start"].as_str().unwrap_or(""));
    let end = graph::timestamp(d["end"].as_str().unwrap_or(""));
    watch::teams_meeting(event)
        && start > 0
        && end > 0
        && start + CHECK_AFTER <= now
        && now - end < transcripts::STOP_AFTER
}

/// A transcript saved before the meeting's scheduled end is looked at once more after it: Teams
/// writes another one when transcription starts again or the meeting goes on. Due from 5
/// minutes after the end, within the check window, unless the transcript was imported.
pub(super) fn late_look_due(m: &MeetingRecord, now: i64) -> bool {
    let end = graph::timestamp(&m.end);
    saved(m.state)
        && m.imported.is_none()
        && end > 0
        && m.checked_at.is_some_and(|at| at < end)
        && end + CHECK_AFTER <= now
        && now - end < transcripts::STOP_AFTER
}

/// Whether the round may still try a failed save again: its last error is one that passes
/// ([`RETRYABLE`]) and the meeting ended, or the catch-up found it, less than [`RETRY_FOR`] ago.
/// After that only Try again / Download again run it.
pub(super) fn retry_due(m: &MeetingRecord, now: i64) -> bool {
    let Some(e) = &m.save_error else {
        return true;
    };
    let end = graph::timestamp(&m.end);
    let since = end.max(m.missed.map_or(0, |x| x.at));
    RETRYABLE.contains(&e.code.as_str()) && end > 0 && now - since < RETRY_FOR
}

/// Whether a caught-up meeting's check, which didn't get through for a reason that passes
/// ([`RETRYABLE`]), is asked again: for [`RETRY_FOR`] after the catch-up queued it.
pub(super) fn missed_retry_due(m: &MeetingRecord, now: i64) -> bool {
    m.missed.is_some_and(|x| now - x.at < RETRY_FOR)
        && m.state == MeetingState::None
        && m.error
            .as_ref()
            .is_some_and(|e| RETRYABLE.contains(&e.code.as_str()))
}

/// The background look at meetings, every 15 seconds: queues a check for every Teams meeting
/// on or ended still waiting for its transcript (once per slot, at most 25 a round), and one
/// late look at each transcript saved before its meeting's scheduled end ([`late_look_due`]); queues a save
/// for every transcript found but not saved (a failed one again only while [`retry_due`], and
/// not while notes for it are saving it), queues automatic notes for saved transcripts that ask
/// for them (see `notes_job::auto_due`), and gives up on meetings that waited two hours. Finished
/// check and save jobs older than two days are deleted first.
pub(crate) fn meetings_round_at(core: &Core, now: i64) -> Result<()> {
    if !workspace_id_active(PERSONAL) {
        return Ok(());
    }
    // Tasks due today: one reminder a day from 09:00. Its failure never holds up transcripts.
    if let Err(e) = crate::workspace::tasks::due_today_reminders(core, now) {
        log::warn!("tasks: the due-today reminder failed: {}", e.code);
    }
    let _w = core.meeting_lock();
    let mut r = core.repo()?;
    r.prune_finished_jobs(
        &["transcript_check", "transcript_download"],
        now - JOBS_KEPT,
    )?;
    let Some(c) = r
        .settings()?
        .active_connection
        .and_then(|id| r.connection(&id).ok())
        .filter(|c| c.status == "connected")
    else {
        return Ok(());
    };
    if !graph::transcripts_permitted(&c) || !graph::permitted(&c, "calendar") {
        return Ok(());
    }
    let w = r.workspace(PERSONAL)?;
    if w.archived || w.connection_id.as_deref() != Some(&c.id) {
        return Ok(());
    }
    let settings = r.settings()?.meetings;
    let slot = slot(now, &settings);
    let policy = r.policy(Some(PERSONAL), Some(&c.id))?;
    let jobs = r.jobs()?;
    let keys: HashSet<&str> = jobs.iter().map(|j| j.key.as_str()).collect();
    let busy = |kind: &str, id: &str| {
        jobs.iter().any(|j| {
            j.kind == kind
                && j.payload["meetingId"] == id
                && matches!(j.state.as_str(), "queued" | "running")
        })
    };
    let visible = |rec: &Record| record_selected(rec, &w) && source_permitted(rec, &c);
    let meetings: HashMap<String, (String, MeetingRecord)> = r
        .provider_records(&c.id, KIND)?
        .into_iter()
        .filter(|rec| visible(rec))
        .filter_map(|rec| Some((rec.id.clone(), (rec.source.clone(), parse(&rec).ok()?))))
        .collect();
    let events: Vec<Record> = r
        .provider_records(&c.id, "event")?
        .into_iter()
        .filter(|e| visible(e))
        .collect();
    // Meetings whose window passed while Connect wasn't watching: once the account synced
    // after the gap, one check each, queued with the watch in one transaction.
    let slot_len = settings.check_every_min.max(1) * 60;
    let (mut watched, mut write) = watch::step(watch::read(&r, &c.id)?, now, slot_len);
    let mut missed_jobs = Vec::new();
    // The part of a gap before the regular sync's window holds no meeting made or moved while
    // Connect was off: that part of the calendar is refreshed first, and the gap waits for it
    // (a refresh that failed lets it go with what the calendar has).
    let window_key = |span: &watch::Span| format!("calendar-window:catch-up:{}", span.to);
    let mut window_job = None;
    let ready = watched
        .waiting
        .filter(|s| watch::ready(s, c.last_sync, now));
    let refresh = ready.and_then(|s| Some(s).zip(watch::older_window(&s, now)));
    if let Some((span, (start, end))) = refresh.filter(|(s, _)| !s.window_queued) {
        window_job = Some(new_job(
            "calendar_window",
            window_key(&span),
            Some(PERSONAL.into()),
            Some(c.id.clone()),
            now,
            policy.clone(),
            json!({"start": start, "end": end}),
        ));
        watched.waiting = Some(watch::Span {
            window_queued: true,
            ..span
        });
        write = Write::Bump;
    }
    let refreshing = |span: &watch::Span| {
        window_job.is_some()
            || jobs.iter().any(|j| {
                j.key == window_key(span) && matches!(j.state.as_str(), "queued" | "running")
            })
    };
    if let Some(span) = ready.filter(|s| !refreshing(s)) {
        let mut hits: Vec<&Record> = events
            .iter()
            .filter(|e| watch::missed_in(&span, e, meetings.get(&e.id).map(|(_, m)| m), now))
            .filter(|e| !busy("transcript_check", &e.id))
            .collect();
        hits.sort_by(|a, b| {
            b.data["end"]
                .as_str()
                .cmp(&a.data["end"].as_str())
                .then_with(|| a.id.cmp(&b.id))
        });
        // The first look back doesn't know when Connect was last on: its gap starts at the
        // first meeting it caught up, not 14 days back.
        let from = if span.backfill {
            hits.iter()
                .map(|e| graph::timestamp(e.data["start"].as_str().unwrap_or("")))
                .filter(|t| *t > 0)
                .min()
                .map_or(span.from, |t| t.max(span.from))
        } else {
            span.from
        };
        for e in hits {
            missed_jobs.push(new_job(
                "transcript_check",
                format!("transcript_check:missed:{}:{}", e.id, span.to),
                Some(PERSONAL.into()),
                Some(c.id.clone()),
                now,
                policy.clone(),
                json!({"meetingId": e.id, "title": e.data["title"],
                    "missed": {"from": from, "to": span.to, "at": now}}),
            ));
        }
        if !missed_jobs.is_empty() {
            watched.push_gap(Gap {
                from,
                to: span.to,
                at: now,
                count: missed_jobs.len(),
            });
        }
        watched.waiting = None;
        write = Write::Bump;
    }
    match write {
        Write::Nothing => {}
        Write::Quiet => watch::commit(&mut r, &c.id, &watched, &[], false)?,
        Write::Bump => {
            let queued: Vec<Job> = missed_jobs.iter().cloned().chain(window_job).collect();
            watch::commit(&mut r, &c.id, &watched, &queued, true)?
        }
    }
    // Caught-up checks that didn't get through: once a slot, for a day.
    let mut again: Vec<(&String, &MeetingRecord)> = meetings
        .iter()
        .filter(|(id, (_, m))| missed_retry_due(m, now) && !busy("transcript_check", id))
        .map(|(id, (_, m))| (id, m))
        .collect();
    again.sort_by(|a, b| b.1.end.cmp(&a.1.end).then_with(|| a.0.cmp(b.0)));
    // Counts what it queues, so meetings already tried this slot don't hold back older ones.
    let mut retried = 0;
    for (id, m) in again {
        if retried >= ROUND_LIMIT {
            break;
        }
        let key = format!("transcript_check:missed:{id}:{slot}");
        if keys.contains(key.as_str()) {
            continue;
        }
        retried += 1;
        r.enqueue(&new_job(
            "transcript_check",
            key,
            Some(PERSONAL.into()),
            Some(c.id.clone()),
            now,
            policy.clone(),
            json!({"meetingId": id, "title": m.title, "missed": m.missed}),
        ))?;
    }
    let recording = core.feature_active("recording");
    let caught_up: HashSet<String> = missed_jobs
        .iter()
        .filter_map(|j| j.payload["meetingId"].as_str().map(String::from))
        .collect();
    let mut due: Vec<(i64, Record)> = events
        .iter()
        .filter(|e| checkable(e, now))
        .filter(|e| {
            meetings.get(&e.id).is_none_or(|(_, m)| {
                matches!(m.state, MeetingState::Pending | MeetingState::Upcoming)
                    || (recording && teams_may_follow(m))
            })
        })
        .filter(|e| !busy("transcript_check", &e.id))
        .map(|e| {
            (
                graph::timestamp(e.data["end"].as_str().unwrap_or("")),
                e.clone(),
            )
        })
        .collect();
    // The most recent meetings first: theirs are the transcripts people wait for.
    due.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    let mut queued = 0;
    for (_, e) in due {
        if queued >= ROUND_LIMIT {
            break;
        }
        let key = format!("transcript_check:{}:{slot}", e.id);
        if keys.contains(key.as_str()) {
            continue;
        }
        r.enqueue(&new_job(
            "transcript_check",
            key,
            Some(PERSONAL.into()),
            Some(c.id.clone()),
            now,
            policy.clone(),
            json!({"meetingId": e.id, "title": e.data["title"], "slot": slot}),
        ))?;
        queued += 1;
    }
    let mut late: Vec<(&String, &MeetingRecord)> = meetings
        .iter()
        .filter(|(id, (_, m))| {
            late_look_due(m, now)
                && !busy("transcript_check", id)
                && !busy("transcript_download", id)
                && !busy("meeting_notes", id)
        })
        .map(|(id, (_, m))| (id, m))
        .collect();
    late.sort_by(|a, b| b.1.end.cmp(&a.1.end).then_with(|| a.0.cmp(b.0)));
    for (id, m) in late.into_iter().take(ROUND_LIMIT) {
        let key = format!("transcript_check:late:{id}");
        if keys.contains(key.as_str()) {
            continue;
        }
        r.enqueue(&new_job(
            "transcript_check",
            key,
            Some(PERSONAL.into()),
            Some(c.id.clone()),
            now,
            policy.clone(),
            json!({"meetingId": id, "title": m.title, "late": true}),
        ))?;
    }
    let mut found: Vec<(&String, &MeetingRecord)> = meetings
        .iter()
        .filter(|(id, (_, m))| {
            m.state == MeetingState::Available
                && retry_due(m, now)
                && !busy("transcript_download", id)
                && !busy("meeting_notes", id)
        })
        .map(|(id, (_, m))| (id, m))
        .collect();
    found.sort_by(|a, b| b.1.end.cmp(&a.1.end).then_with(|| a.0.cmp(b.0)));
    let mut saves = 0;
    for (id, m) in found {
        if saves >= ROUND_LIMIT {
            break;
        }
        let key = format!("transcript_download:auto:{id}:{slot}");
        if keys.contains(key.as_str()) {
            continue;
        }
        r.enqueue(&new_job(
            "transcript_download",
            key,
            Some(PERSONAL.into()),
            Some(c.id.clone()),
            now,
            policy.clone(),
            json!({"meetingId": id, "title": m.title, "auto": true}),
        ))?;
        saves += 1;
    }
    // Notes by themselves: the meeting's own switch, a rule or the setting.
    let auto = AutoNotes::read(&r, &c, &jobs, recording)?;
    let mut waiting: Vec<(&String, &MeetingRecord)> = meetings
        .iter()
        .filter(|(_, (_, m))| {
            m.state == MeetingState::Downloaded
                || (recording && super::sources::has_ready(m) && m.docs.is_empty())
        })
        .map(|(id, (_, m))| (id, m))
        .collect();
    waiting.sort_by(|a, b| b.1.end.cmp(&a.1.end).then_with(|| a.0.cmp(b.0)));
    for (id, m) in waiting {
        let event = events.iter().find(|e| &e.id == id);
        auto.queue(&mut r, m, event, now)?;
    }
    for (id, (source, m)) in &meetings {
        let end = graph::timestamp(&m.end);
        if m.state == MeetingState::Pending
            && end > 0
            && now - end >= transcripts::STOP_AFTER
            && !busy("transcript_check", id)
            && !caught_up.contains(id)
        {
            let mut m = m.clone();
            m.state = MeetingState::None;
            store(&mut r, &c, source, &m)?;
        }
    }
    Ok(())
}
