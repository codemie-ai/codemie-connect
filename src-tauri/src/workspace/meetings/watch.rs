//! When the round last watched Teams for this account, a gap it found but hasn't caught up yet,
//! and the last gaps it caught up: the `meetings-watch` cursor.
use super::model::{MeetingRecord, MeetingState};
use super::record::has_link;
use super::transcripts::STOP_AFTER;
use crate::workspace::{graph, meeting_alert::is_leave, models::*, repository::Repository};
use serde::{Deserialize, Serialize};

/// The cursor resource, one per account.
pub const RESOURCE: &str = "meetings-watch";
/// The caught-up gaps kept for the Meetings page's catch-up line.
const GAPS_KEPT: usize = 10;

/// What the round knows about its own watching (unix seconds).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Watch {
    /// The last round that got past its guards (connected, permitted, personal workspace).
    pub watched_at: Option<i64>,
    /// A gap found and not caught up yet: it waits for a sync after it.
    pub waiting: Option<Span>,
    /// The last caught-up gaps that had a missed meeting, newest last.
    pub gaps: Vec<Gap>,
}

/// A time Connect wasn't watching. `backfill`: the first look back, which catches up only
/// meetings Connect never checked. `windowQueued`: the part of it before the window the
/// regular sync refreshes was queued for a calendar refresh (see [`older_window`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Span {
    pub from: i64,
    pub to: i64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub backfill: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub window_queued: bool,
}

/// A caught-up gap: its span, when it was caught up and how many meetings it queued.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Gap {
    pub from: i64,
    pub to: i64,
    pub at: i64,
    pub count: usize,
}

impl Watch {
    /// Keeps the gap, and only the last [`GAPS_KEPT`].
    pub fn push_gap(&mut self, gap: Gap) {
        self.gaps.push(gap);
        let extra = self.gaps.len().saturating_sub(GAPS_KEPT);
        self.gaps.drain(..extra);
    }
}

/// The account's watch; `None` before the round first watched. A cursor that doesn't parse
/// reads as an empty watch, so the round starts over without a look back.
pub fn read(r: &Repository, cid: &str) -> Result<Option<Watch>> {
    Ok(r.cursor(cid, RESOURCE)?
        .map(|raw| serde_json::from_str(&raw).unwrap_or_default()))
}

/// The first look back, when the round has never watched for this account.
pub const LOOK_BACK: i64 = 14 * 86_400;
/// How long a gap waits for a sync after it before it is caught up anyway.
pub const SYNC_WAIT: i64 = 30 * 60;
/// `watchedAt` is written at most this often.
const WRITE_EVERY: i64 = 60;

/// A Teams meeting worth asking Teams about, whenever: a join link, not declined, cancelled,
/// all-day or out of office.
pub fn teams_meeting(event: &Record) -> bool {
    let d = &event.data;
    let declined = d["response"]
        .as_str()
        .is_some_and(|r| r.eq_ignore_ascii_case("declined"));
    has_link(event)
        && d["allDay"] != true
        && !is_leave(event)
        && d["cancelled"] != true
        && !declined
}

/// Whether a meeting was missed in `span`, caught up at `now`: a Teams meeting whose check
/// window (until [`STOP_AFTER`] after its end) closed inside it, and that no check settled: no
/// record, or one still waiting (`upcoming`, `pending`) or `none`. The first look back
/// (`backfill`) takes only meetings Connect never checked. So does the time since the gap: a
/// meeting the sync after it brought in only once its window had closed, which the normal round
/// no longer checks. A window still open at `now` is the normal round's.
pub fn missed_in(span: &Span, event: &Record, record: Option<&MeetingRecord>, now: i64) -> bool {
    let end = graph::timestamp(event.data["end"].as_str().unwrap_or(""));
    let closed = end + STOP_AFTER;
    let unsettled = match record {
        None => true,
        Some(_) if span.backfill => false,
        Some(m) => matches!(
            m.state,
            MeetingState::Upcoming | MeetingState::Pending | MeetingState::None
        ),
    };
    let in_gap = span.from < closed && closed <= span.to && unsettled;
    let since = span.to < closed && closed <= now && record.is_none();
    teams_meeting(event) && end > 0 && (in_gap || since)
}

/// What a round's [`step`] needs written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    Nothing,
    /// Only `watchedAt` moved: the window needn't hear of it.
    Quiet,
    /// A gap was found: the window shows it.
    Bump,
}

/// The watch after a round at `now` that got past its guards. The first round looks back
/// [`LOOK_BACK`]; a round more than two slots after the last one found a gap, which joins one
/// still waiting; otherwise `watchedAt` moves, at most every [`WRITE_EVERY`] seconds.
pub fn step(watch: Option<Watch>, now: i64, slot_len: i64) -> (Watch, Write) {
    let Some(mut w) = watch else {
        let first = Watch {
            watched_at: Some(now),
            waiting: Some(Span {
                from: now - LOOK_BACK,
                to: now,
                backfill: true,
                window_queued: false,
            }),
            gaps: vec![],
        };
        return (first, Write::Bump);
    };
    let Some(last) = w.watched_at else {
        w.watched_at = Some(now);
        return (w, Write::Quiet);
    };
    if now - last > 2 * slot_len {
        let gap = Span {
            from: last,
            to: now,
            ..Default::default()
        };
        // A joined gap is a new one: its older part is refreshed again, up to its new end.
        w.waiting = Some(match w.waiting {
            Some(s) => Span {
                from: s.from.min(gap.from),
                to: s.to.max(gap.to),
                ..Default::default()
            },
            None => gap,
        });
        w.watched_at = Some(now);
        return (w, Write::Bump);
    }
    if now - last >= WRITE_EVERY {
        w.watched_at = Some(now);
        return (w, Write::Quiet);
    }
    (w, Write::Nothing)
}

/// A waiting gap is caught up once the account synced after it, or [`SYNC_WAIT`] after it.
pub fn ready(span: &Span, last_sync: Option<i64>, now: i64) -> bool {
    last_sync.is_some_and(|s| s > span.to) || now - span.to >= SYNC_WAIT
}

/// The longest calendar refresh a catch-up asks for, as long as the Calendar page may ask for.
pub const WINDOW_AT_MOST: i64 = 124 * 86_400;

/// The part of `span` before the window the regular sync refreshes at `now`
/// ([`graph::sync_window`]), at most [`WINDOW_AT_MOST`] long, ending where that window starts:
/// a meeting made or moved there while Connect was off is in no sync's records. `None` when the
/// gap is inside the window.
pub fn older_window(span: &Span, now: i64) -> Option<(i64, i64)> {
    let (synced_from, _) = graph::sync_window(now)?;
    (span.from < synced_from).then(|| (span.from.max(synced_from - WINDOW_AT_MOST), synced_from))
}

/// The watch a view carries (`meetingsWatch`): the account the workspace may see (`visible`,
/// the snapshot scope's), read in the same repository; `None` without one or before the round
/// first watched.
pub(crate) fn shown(r: &Repository, visible: Option<&Connection>) -> Option<Watch> {
    read(r, &visible?.id).ok().flatten()
}

/// Writes the watch and queues `jobs` in one transaction; `bump` tells the window.
pub fn commit(
    r: &mut Repository,
    cid: &str,
    watch: &Watch,
    jobs: &[Job],
    bump: bool,
) -> Result<()> {
    let raw = serde_json::to_string(watch)
        .map_err(|_| WorkspaceError::new("storage", "Cannot encode workspace data."))?;
    r.commit_cursor_and_jobs(cid, RESOURCE, &raw, jobs, bump)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{env, ACCT};
    use super::*;
    use crate::workspace::new_job;
    use serde_json::json;

    fn gap(at: i64) -> Gap {
        Gap {
            from: at - 10,
            to: at,
            at,
            count: 1,
        }
    }

    #[test]
    fn leave_with_a_teams_link_is_not_a_teams_meeting() {
        let event = |show_as: &str| Record {
            id: "ev".into(),
            kind: "event".into(),
            connection_id: Some(ACCT.into()),
            workspace_id: None,
            source: "calendar:cal-1".into(),
            revision: "v1".into(),
            updated_at: 0,
            data: json!({"showAs": show_as, "joinUrl": "https://teams.microsoft.com/l/meetup-join/x"}),
        };
        assert!(!teams_meeting(&event("oof")));
        assert!(teams_meeting(&event("busy")));
    }

    #[test]
    fn watch_round_trips_through_the_cursor() {
        let e = env();
        let w = Watch {
            watched_at: Some(100),
            waiting: Some(Span {
                from: 1,
                to: 2,
                backfill: true,
                window_queued: false,
            }),
            gaps: vec![],
        };
        commit(&mut e.core.repo().unwrap(), ACCT, &w, &[], false).unwrap();
        let r = e.core.repo().unwrap();
        assert_eq!(read(&r, ACCT).unwrap(), Some(w));
        let raw = r.cursor(ACCT, RESOURCE).unwrap().unwrap();
        assert!(raw.contains("\"watchedAt\":100"), "{raw}");
        assert!(raw.contains("\"backfill\":true"), "{raw}");
        assert_eq!(read(&r, "someone-else").unwrap(), None);
    }

    #[test]
    fn push_gap_keeps_the_last_ten() {
        let mut w = Watch::default();
        for at in 1..=12 {
            w.push_gap(gap(at));
        }
        assert_eq!(w.gaps.len(), 10);
        assert_eq!(w.gaps[0].at, 3);
        assert_eq!(w.gaps[9].at, 12);
    }

    #[test]
    fn commit_writes_jobs_and_cursor_together() {
        let e = env();
        let job = new_job(
            "transcript_check",
            "transcript_check:missed:m1:5".into(),
            Some("personal".into()),
            Some(ACCT.into()),
            5,
            json!({}),
            json!({"meetingId": "m1"}),
        );
        let w = Watch {
            watched_at: Some(5),
            waiting: None,
            gaps: vec![gap(5)],
        };
        commit(
            &mut e.core.repo().unwrap(),
            ACCT,
            &w,
            std::slice::from_ref(&job),
            true,
        )
        .unwrap();
        let mut again = job.clone();
        again.id = "another-id".into();
        commit(&mut e.core.repo().unwrap(), ACCT, &w, &[again], true).unwrap();
        let r = e.core.repo().unwrap();
        let jobs: Vec<Job> = r
            .jobs()
            .unwrap()
            .into_iter()
            .filter(|j| j.kind == "transcript_check")
            .collect();
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        assert_eq!(read(&r, ACCT).unwrap().unwrap().gaps, vec![gap(5)]);
    }
}
