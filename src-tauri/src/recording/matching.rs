//! Which calendar meeting a Teams call is (spec §2). A call matches a Teams meeting on the selected
//! calendars from [`MATCH_EARLY_MIN`] before its start to [`MATCH_LATE_MIN`] after it, or anywhere
//! inside a running meeting shorter than [`RUNNING_MAX_H`]. When the window reader can read the
//! call window, a title naming the meeting confirms the match; a title naming something else, or a
//! call timer saying the call began more than [`MATCH_EARLY_MIN`] before the meeting, means it's a
//! different call ([`Match::Other`]). No meeting at the time at all: [`Match::Unmatched`], an ad-hoc
//! call.
use crate::workspace::models::Record;

pub const MATCH_EARLY_MIN: i64 = 10;
pub const MATCH_LATE_MIN: i64 = 30;
pub const RUNNING_MAX_H: i64 = 2;

/// From when to when (Unix seconds) a meeting may start for a call at `now` to be it: the
/// meetings `RecorderSink::events_now` gives.
pub fn window(now: i64) -> (i64, i64) {
    (now - RUNNING_MAX_H * 3600, now + MATCH_EARLY_MIN * 60)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Match {
    /// This meeting's call (its event id).
    Meeting(String),
    /// Meetings were on, but the window says this call is none of them.
    Other,
    /// No meeting at the time.
    Unmatched,
}

/// The meeting of a call that started at `start` (Unix seconds), among `events` (the Teams
/// meetings on the selected calendars around then). `title` is the call window's title and `began`
/// when its timer says the call began, when the window reader read them.
pub fn meeting_for_call(
    start: i64,
    events: &[Record],
    title: Option<&str>,
    began: Option<i64>,
) -> Match {
    let early = MATCH_EARLY_MIN * 60;
    let at_time: Vec<(&Record, i64)> = events
        .iter()
        .filter_map(|e| {
            let (from, to) = (time(&e.data["start"])?, time(&e.data["end"])?);
            let near_start = start >= from - early && start <= from + MATCH_LATE_MIN * 60;
            let inside_short = start >= from && start < to && to - from < RUNNING_MAX_H * 3600;
            (near_start || inside_short).then_some((e, from))
        })
        .collect();
    if at_time.is_empty() {
        return Match::Unmatched;
    }
    let title = title.map(words).filter(|t| !t.is_empty());
    let candidates = at_time.iter().filter(|(e, from)| {
        let began_before = began.is_some_and(|b| b < from - early);
        let named = title.as_deref().is_none_or(|t| {
            let subject = words(e.data["title"].as_str().unwrap_or(""));
            !subject.is_empty() && (t.contains(&subject) || subject.contains(t))
        });
        !began_before && named
    });
    candidates
        .min_by_key(|(_, from)| (from - start).abs())
        .map_or(Match::Other, |(e, _)| Match::Meeting(e.id.clone()))
}

/// The meeting on at `now` among `events`, for Record now: one from [`MATCH_EARLY_MIN`] before
/// its start until its end, never after it (a Teams call's [`MATCH_LATE_MIN`] window is for a call
/// joined late, which Record now isn't). A meeting already started wins over one about to start;
/// among those, the latest start, then the soonest.
pub fn meeting_on_now(now: i64, events: &[Record]) -> Option<String> {
    let early = MATCH_EARLY_MIN * 60;
    events
        .iter()
        .filter_map(|e| {
            let (from, to) = (time(&e.data["start"])?, time(&e.data["end"])?);
            (now >= from - early && now < to).then_some((e, from))
        })
        .min_by_key(|(_, from)| (*from > now, (from - now).abs()))
        .map(|(e, _)| e.id.clone())
}

/// A calendar meeting on now, as Record's chooser shows it (Unix seconds).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingOnNow {
    pub id: String,
    pub title: String,
    pub start: i64,
    pub end: i64,
}

/// Every meeting among `events` on at `now`, as [`meeting_on_now`] counts it, soonest start
/// first: what Record asks between when it can't tell.
pub fn meetings_on_now(now: i64, events: &[Record]) -> Vec<MeetingOnNow> {
    let early = MATCH_EARLY_MIN * 60;
    let mut on: Vec<MeetingOnNow> = events
        .iter()
        .filter_map(|e| {
            let (start, end) = (time(&e.data["start"])?, time(&e.data["end"])?);
            (now >= start - early && now < end).then(|| MeetingOnNow {
                id: e.id.clone(),
                title: e.data["title"].as_str().unwrap_or_default().to_string(),
                start,
                end,
            })
        })
        .collect();
    on.sort_by_key(|m| (m.start, m.end));
    on.dedup_by(|a, b| a.id == b.id);
    on
}

/// Teams' own pages: a window titled after one shows Teams (its compact call bar over a chat,
/// say), not which call it is.
const TEAMS_PAGES: [&str; 11] = [
    "activity",
    "chat",
    "teams",
    "calendar",
    "calls",
    "files",
    "onedrive",
    "apps",
    "communities",
    "copilot",
    "meet",
];

/// The call's name from its window's title: "Weekly sync | Microsoft Teams" is "Weekly sync".
/// `None` when the title is only Teams' name or names one of its own pages ("Chat | …").
pub fn call_title(raw: &str) -> Option<String> {
    let mut parts: Vec<&str> = raw
        .split(" | ")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    while parts
        .last()
        .is_some_and(|p| p.to_lowercase().starts_with("microsoft teams"))
    {
        parts.pop();
    }
    let first = parts.first()?.to_lowercase();
    if TEAMS_PAGES.contains(&first.as_str()) {
        return None;
    }
    Some(parts.join(" | "))
}

/// Whether two call names are the same, case and spacing aside.
pub fn same_title(a: &str, b: &str) -> bool {
    words(a) == words(b)
}

/// Lowercase words, one space apart, for comparing a window title with a meeting's.
fn words(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn time(v: &serde_json::Value) -> Option<i64> {
    v.as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 10:00 UTC on a weekday.
    const TEN: i64 = 1_800_007_200;

    fn at(t: i64) -> String {
        chrono::DateTime::from_timestamp(t, 0)
            .unwrap()
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string()
    }

    fn event(id: &str, title: &str, start: i64, minutes: i64) -> Record {
        Record {
            id: id.into(),
            kind: "event".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "calendar:cal".into(),
            revision: "r".into(),
            updated_at: 0,
            data: json!({"title": title, "start": at(start), "end": at(start + minutes * 60),
                "joinUrl": "https://teams.microsoft.com/l/meetup-join/x"}),
        }
    }

    fn meeting(id: &str) -> Match {
        Match::Meeting(id.into())
    }

    #[test]
    fn on_now_is_a_meeting_from_10_min_before_until_its_end() {
        // 10:00–10:15.
        let events = [event("sync", "Sync", TEN, 15)];
        assert_eq!(meeting_on_now(TEN - 10 * 60, &events), Some("sync".into()));
        assert_eq!(meeting_on_now(TEN + 14 * 60, &events), Some("sync".into()));
        assert_eq!(meeting_on_now(TEN - 10 * 60 - 1, &events), None);
        assert_eq!(meeting_on_now(TEN + 15 * 60, &events), None);
        // A Teams call joined at 10:27 would still be this meeting; Record now isn't.
        assert_eq!(meeting_on_now(TEN + 27 * 60, &events), None);
    }

    #[test]
    fn on_now_prefers_a_meeting_already_started_then_the_latest_start() {
        // A workshop 10:00–11:00 and a review 10:30–11:00.
        let events = [
            event("ws", "Workshop", TEN, 60),
            event("review", "Review", TEN + 30 * 60, 30),
        ];
        // 10:25: the workshop is on; the review only starts in 5 minutes.
        assert_eq!(meeting_on_now(TEN + 25 * 60, &events), Some("ws".into()));
        // 10:31: both are on; the review started last.
        assert_eq!(
            meeting_on_now(TEN + 31 * 60, &events),
            Some("review".into())
        );
        // 9:55: neither has started; the workshop starts in 5 minutes.
        assert_eq!(meeting_on_now(TEN - 5 * 60, &events), Some("ws".into()));
    }

    #[test]
    fn call_10_min_early_matches() {
        let events = [event("sync", "Weekly sync", TEN, 30)];
        assert_eq!(
            meeting_for_call(TEN - 10 * 60, &events, None, None),
            meeting("sync")
        );
        assert_eq!(
            meeting_for_call(TEN - 10 * 60 - 1, &events, None, None),
            Match::Unmatched
        );
    }

    #[test]
    fn call_31_min_late_doesnt() {
        // A long workshop: 31 minutes in is neither near its start nor inside a short meeting.
        let events = [event("ws", "Workshop", TEN, 180)];
        assert_eq!(
            meeting_for_call(TEN + 30 * 60, &events, None, None),
            meeting("ws")
        );
        assert_eq!(
            meeting_for_call(TEN + 31 * 60, &events, None, None),
            Match::Unmatched
        );
        // A 30-minute meeting is over by then.
        let events = [event("short", "Stand-up", TEN, 30)];
        assert_eq!(
            meeting_for_call(TEN + 31 * 60, &events, None, None),
            Match::Unmatched
        );
    }

    #[test]
    fn inside_a_running_meeting_under_2h_matches() {
        let events = [event("plan", "Planning", TEN, 90)];
        assert_eq!(
            meeting_for_call(TEN + 75 * 60, &events, None, None),
            meeting("plan")
        );
        // Not once it ended.
        assert_eq!(
            meeting_for_call(TEN + 90 * 60, &events, None, None),
            Match::Unmatched
        );
        // Of two at the time, the one whose start is nearest.
        let events = [
            event("plan", "Planning", TEN, 90),
            event("next", "Design review", TEN + 60 * 60, 30),
        ];
        assert_eq!(
            meeting_for_call(TEN + 58 * 60, &events, None, None),
            meeting("next")
        );
    }

    #[test]
    fn call_title_drops_teams_and_its_pages() {
        let t = |raw: &str| call_title(raw);
        assert_eq!(
            t("Weekly sync | Microsoft Teams").as_deref(),
            Some("Weekly sync")
        );
        assert_eq!(
            t("Sam Roe, Kim Park | Microsoft Teams (work or school)").as_deref(),
            Some("Sam Roe, Kim Park")
        );
        assert_eq!(t("Weekly sync").as_deref(), Some("Weekly sync"));
        // Teams' own pages say nothing about the call.
        assert_eq!(t("Chat | Anna Koval | Microsoft Teams"), None);
        assert_eq!(t("Calendar | Microsoft Teams"), None);
        assert_eq!(t("Microsoft Teams"), None);
        assert_eq!(t("  "), None);
        assert!(same_title("Weekly  SYNC", "weekly sync"));
        assert!(!same_title("Weekly sync", "Daily sync"));
    }

    #[test]
    fn meetings_on_now_lists_every_one_soonest_first() {
        let events = [
            event("late", "Late", TEN + 5 * 60, 30),
            event("sync", "Sync", TEN, 60),
            event("over", "Over", TEN - 60 * 60, 30),
        ];
        let on = meetings_on_now(TEN + 60, &events);
        let ids: Vec<&str> = on.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["sync", "late"]);
        assert_eq!(on[0].title, "Sync");
        assert_eq!((on[0].start, on[0].end), (TEN, TEN + 3600));
        assert!(meetings_on_now(TEN + 2 * 3600, &events).is_empty());
    }

    #[test]
    fn title_naming_another_meeting_is_other() {
        let events = [
            event("sync", "Weekly sync", TEN, 30),
            event("1on1", "Anna / Taylor 1:1", TEN, 30),
        ];
        // The title confirms one of two meetings at the same time.
        assert_eq!(
            meeting_for_call(TEN, &events, Some("Anna / Taylor 1:1"), None),
            meeting("1on1")
        );
        assert_eq!(
            meeting_for_call(TEN, &events, Some("weekly SYNC | Microsoft Teams"), None),
            meeting("sync")
        );
        // A title naming something else: a different call.
        assert_eq!(
            meeting_for_call(TEN, &events, Some("Call with Anna Koval"), None),
            Match::Other
        );
        // A blank title says nothing.
        assert_eq!(
            meeting_for_call(TEN + 60, &events[..1], Some("  "), None),
            meeting("sync")
        );
    }

    #[test]
    fn timer_says_began_11_min_before_is_other() {
        let events = [event("sync", "Weekly sync", TEN, 30)];
        // The mic was taken at 10:00, but the call window's timer says it began at 9:49.
        assert_eq!(
            meeting_for_call(TEN, &events, None, Some(TEN - 11 * 60)),
            Match::Other
        );
        assert_eq!(
            meeting_for_call(TEN, &events, None, Some(TEN - 10 * 60)),
            meeting("sync")
        );
    }
}
