//! Working time: the weekly hours in which a response limit counts, and the arithmetic over them
//! (due moments, "near" moments, free spans). Windows are built per local day with
//! `slots::local`, so a clock change moves no window by more than its own hour.

use super::models::{Result, WorkspaceError};
use super::slots::local;
use chrono::{Datelike, Duration, NaiveDate, TimeZone};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

/// A message due at `moment` may still go out this long after it (window-end grace).
pub const GRACE_SECS: i64 = 300;
/// "Near" is this many working minutes before the due moment.
const NEAR_MINS: i64 = 30;
/// How far ahead a deadline is searched.
const HORIZON_DAYS: i64 = 3 * 366;

/// The weekly working hours; `days` are ISO weekdays (1 = Monday .. 7 = Sunday).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingHours {
    pub days: Vec<u8>,
    pub start: String,
    pub end: String,
}

impl Default for WorkingHours {
    fn default() -> Self {
        Self {
            days: (1..=5).collect(),
            start: "09:00".into(),
            end: "18:00".into(),
        }
    }
}

impl WorkingHours {
    /// Whether these are the default hours (Settings leaves them out when they are).
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Deadline {
    pub due_at: i64,
    /// `None` when the limit is 30 minutes or less.
    pub near_at: Option<i64>,
}

/// Minutes after midnight of an `HH:MM` text, `None` when malformed.
pub(super) fn minutes(text: &str) -> Option<i64> {
    let (h, m) = text.split_once(':')?;
    if h.len() != 2 || m.len() != 2 || !text.bytes().all(|b| b == b':' || b.is_ascii_digit()) {
        return None;
    }
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Refuses hours that hold no working time; the error names `field.days`, `field.start` or
/// `field.end`.
pub fn validate(h: &WorkingHours, field: &str) -> Result<()> {
    let invalid = |sub: &str, message: &str| {
        let mut e = WorkspaceError::new("validation", message);
        e.field = Some(format!("{field}.{sub}"));
        e
    };
    if h.days.is_empty() || h.days.iter().any(|d| !(1..=7).contains(d)) {
        return Err(invalid("days", "Pick at least one working day."));
    }
    let start =
        minutes(&h.start).ok_or_else(|| invalid("start", "Use a start time like 09:00."))?;
    let end = minutes(&h.end).ok_or_else(|| invalid("end", "Use an end time like 18:00."))?;
    if start >= end {
        return Err(invalid(
            "start",
            "Working hours must start before they end.",
        ));
    }
    Ok(())
}

/// The working windows of each local day from the day of `from`, as unix seconds, in order.
fn windows(h: &WorkingHours, zone: Tz, from: i64) -> impl Iterator<Item = (i64, i64)> + '_ {
    let first: NaiveDate = zone
        .timestamp_opt(from, 0)
        .earliest()
        .map(|t| t.date_naive())
        .unwrap_or_default();
    let (s, e) = (minutes(&h.start), minutes(&h.end));
    (0..HORIZON_DAYS).filter_map(move |i| {
        let day = first + Duration::days(i);
        let (s, e) = (s?, e?);
        let weekday = day.weekday().number_from_monday() as u8;
        (s < e && h.days.contains(&weekday)).then(|| (local(zone, day, s), local(zone, day, e)))
    })
}

/// The moment `secs` of working time after `start` (counting from the next window start when
/// `start` is outside hours).
fn walk(h: &WorkingHours, zone: Tz, start: i64, secs: i64) -> Option<i64> {
    let mut left = secs;
    for (ws, we) in windows(h, zone, start) {
        let from = ws.max(start);
        if from >= we {
            continue;
        }
        if left <= we - from {
            return Some(from + left);
        }
        left -= we - from;
    }
    None
}

/// When a limit of `limit_mins` working minutes set at `start` runs out, and the moment 30
/// working minutes before it. `None` when there is no working time within three years.
pub fn deadline(h: &WorkingHours, zone: Tz, start: i64, limit_mins: i64) -> Option<Deadline> {
    let due_at = walk(h, zone, start, limit_mins * 60)?;
    let near_at = if limit_mins > NEAR_MINS {
        walk(h, zone, start, (limit_mins - NEAR_MINS) * 60)
    } else {
        None
    };
    Some(Deadline { due_at, near_at })
}

/// The working spans inside `[from, to)`.
pub fn spans(h: &WorkingHours, zone: Tz, from: i64, to: i64) -> Vec<(i64, i64)> {
    windows(h, zone, from)
        .take_while(|(ws, _)| *ws < to)
        .filter_map(|(ws, we)| {
            let (a, b) = (ws.max(from), we.min(to));
            (a < b).then_some((a, b))
        })
        .collect()
}

/// Whether something due at `moment` may be sent at `now`: `now` is inside working hours, or
/// within the grace after `moment` (so a limit ending at the window end still fires).
pub fn sendable(h: &WorkingHours, zone: Tz, moment: i64, now: i64) -> bool {
    if (moment..moment + GRACE_SECS).contains(&now) {
        return true;
    }
    windows(h, zone, now)
        .next()
        .is_some_and(|(ws, we)| (ws..we).contains(&now))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use chrono_tz::Tz;

    const KYIV: Tz = chrono_tz::Europe::Kyiv;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> i64 {
        KYIV.with_ymd_and_hms(y, m, d, h, min, 0)
            .unwrap()
            .timestamp()
    }

    fn wall(t: i64) -> String {
        KYIV.timestamp_opt(t, 0)
            .unwrap()
            .format("%Y-%m-%d %H:%M")
            .to_string()
    }

    #[test]
    fn deadline_spans_night_and_weekend() {
        // Friday 2026-12-18 16:00 + 4 h: two hours Friday, two on Monday morning.
        let d = deadline(&WorkingHours::default(), KYIV, at(2026, 12, 18, 16, 0), 240).unwrap();
        assert_eq!(wall(d.due_at), "2026-12-21 11:00");
    }

    #[test]
    fn deadline_across_dst() {
        let h = WorkingHours::default();
        // Fridays before the last Sundays of March and October: two full days of 9 h.
        for (start, due) in [
            (at(2026, 3, 27, 9, 0), "2026-03-30 18:00"),
            (at(2026, 10, 23, 9, 0), "2026-10-26 18:00"),
        ] {
            assert_eq!(wall(deadline(&h, KYIV, start, 1080).unwrap().due_at), due);
        }
        // One minute into the second day.
        let d = deadline(&h, KYIV, at(2026, 3, 27, 9, 0), 541).unwrap();
        assert_eq!(wall(d.due_at), "2026-03-30 09:01");
    }

    #[test]
    fn start_before_inside_after_hours() {
        let h = WorkingHours::default();
        let due = |start| wall(deadline(&h, KYIV, start, 60).unwrap().due_at);
        assert_eq!(due(at(2026, 12, 16, 7, 0)), "2026-12-16 10:00");
        assert_eq!(due(at(2026, 12, 16, 12, 0)), "2026-12-16 13:00");
        assert_eq!(due(at(2026, 12, 16, 19, 0)), "2026-12-17 10:00");
    }

    #[test]
    fn near_is_30_min_before_and_absent_at_30() {
        let h = WorkingHours::default();
        let d = deadline(&h, KYIV, at(2026, 12, 18, 16, 0), 240).unwrap();
        assert_eq!(wall(d.near_at.unwrap()), "2026-12-21 10:30");
        assert_eq!(
            deadline(&h, KYIV, at(2026, 12, 16, 10, 0), 30)
                .unwrap()
                .near_at,
            None
        );
        assert_eq!(
            deadline(&h, KYIV, at(2026, 12, 16, 10, 0), 15)
                .unwrap()
                .near_at,
            None
        );
        assert!(deadline(&h, KYIV, at(2026, 12, 16, 10, 0), 31)
            .unwrap()
            .near_at
            .is_some());
    }

    #[test]
    fn due_at_window_end() {
        let h = WorkingHours::default();
        let d = deadline(&h, KYIV, at(2026, 12, 16, 14, 0), 240).unwrap();
        let due = at(2026, 12, 16, 18, 0);
        assert_eq!(d.due_at, due);
        assert!(sendable(&h, KYIV, due, at(2026, 12, 16, 18, 4)));
        assert!(!sendable(&h, KYIV, due, at(2026, 12, 16, 18, 6)));
        assert!(sendable(&h, KYIV, due, at(2026, 12, 16, 17, 59)));
    }

    #[test]
    fn no_working_minute_returns_none() {
        let h = WorkingHours {
            days: vec![],
            ..Default::default()
        };
        assert_eq!(deadline(&h, KYIV, at(2026, 12, 16, 10, 0), 60), None);
        assert!(spans(&h, KYIV, at(2026, 12, 16, 0, 0), at(2026, 12, 30, 0, 0)).is_empty());
    }

    #[test]
    fn settings_without_working_hours_load_the_default() {
        let s: super::super::models::Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.working_hours, WorkingHours::default());
        let v = serde_json::to_value(&s).unwrap();
        assert!(v.get("workingHours").is_none(), "the default is left out");
    }

    #[test]
    fn spans_clip_to_the_range() {
        let h = WorkingHours::default();
        let s = spans(&h, KYIV, at(2026, 12, 18, 17, 0), at(2026, 12, 21, 10, 0));
        assert_eq!(
            s,
            vec![
                (at(2026, 12, 18, 17, 0), at(2026, 12, 18, 18, 0)),
                (at(2026, 12, 21, 9, 0), at(2026, 12, 21, 10, 0)),
            ]
        );
    }

    #[test]
    fn validate_rejects_empty_days_and_start_not_before_end() {
        let ok = WorkingHours::default();
        assert!(validate(&ok, "workingHours").is_ok());
        let field = |h: WorkingHours| validate(&h, "workingHours").unwrap_err().field;
        let bad = |days: Vec<u8>, s: &str, e: &str| WorkingHours {
            days,
            start: s.into(),
            end: e.into(),
        };
        assert_eq!(
            field(bad(vec![], "09:00", "18:00")).as_deref(),
            Some("workingHours.days")
        );
        assert_eq!(
            field(bad(vec![0], "09:00", "18:00")).as_deref(),
            Some("workingHours.days")
        );
        assert_eq!(
            field(bad(vec![8], "09:00", "18:00")).as_deref(),
            Some("workingHours.days")
        );
        assert_eq!(
            field(bad(vec![1], "18:00", "18:00")).as_deref(),
            Some("workingHours.start")
        );
        assert_eq!(
            field(bad(vec![1], "9:00", "18:00")).as_deref(),
            Some("workingHours.start")
        );
        assert_eq!(
            field(bad(vec![1], "09:00", "24:00")).as_deref(),
            Some("workingHours.end")
        );
        assert_eq!(
            field(bad(vec![1], "09:00", "x")).as_deref(),
            Some("workingHours.end")
        );
    }

    #[test]
    fn default_hours_not_serialized_in_settings() {
        let plain = serde_json::to_value(super::super::models::Settings::default()).unwrap();
        assert!(plain.get("workingHours").is_none(), "{plain}");
        let back: super::super::models::Settings = serde_json::from_value(plain).unwrap();
        assert_eq!(back.working_hours, WorkingHours::default());
        let mut s = super::super::models::Settings::default();
        s.working_hours.start = "10:00".into();
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["workingHours"]["start"], "10:00");
    }
}
