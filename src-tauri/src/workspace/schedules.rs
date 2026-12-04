use super::models::*;
use chrono::{Datelike, LocalResult, NaiveTime, TimeZone, Timelike, Utc};
use chrono_tz::Tz;

/// Daily recurrence has a local wall time and an IANA zone. Folds execute once;
/// gaps advance to the next valid minute instead of dropping the occurrence.
pub fn next_occurrence(zone: &str, time: &str, weekdays: bool, after: i64) -> Result<i64> {
    const WEEKDAYS: [u8; 5] = [1, 2, 3, 4, 5];
    const EVERY_DAY: [u8; 7] = [1, 2, 3, 4, 5, 6, 7];
    next_occurrence_on(
        zone,
        time,
        if weekdays { &WEEKDAYS } else { &EVERY_DAY },
        after,
    )
}

/// Like [`next_occurrence`] for any set of ISO weekdays (1 = Monday ... 7 = Sunday).
pub fn next_occurrence_on(zone: &str, time: &str, days: &[u8], after: i64) -> Result<i64> {
    let tz: Tz = zone
        .parse()
        .map_err(|_| WorkspaceError::new("validation", "Select a valid IANA time zone."))?;
    let time = NaiveTime::parse_from_str(time, "%H:%M")
        .map_err(|_| WorkspaceError::new("validation", "Enter time as HH:MM."))?;
    let start = chrono::DateTime::from_timestamp(after, 0)
        .ok_or_else(|| WorkspaceError::new("validation", "Invalid schedule date."))?
        .with_timezone(&tz)
        .date_naive();
    for day in 0..10 {
        let date = start + chrono::Duration::days(day);
        if !days.contains(&(date.weekday().number_from_monday() as u8)) {
            continue;
        }
        let local = date
            .and_hms_opt(time.hour(), time.minute(), 0)
            .ok_or_else(|| WorkspaceError::new("validation", "Invalid schedule time."))?;
        for minute in 0..181 {
            let utc = match tz.from_local_datetime(&(local + chrono::Duration::minutes(minute))) {
                LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
                LocalResult::Ambiguous(a, b) => Some(a.min(b).with_timezone(&Utc)),
                LocalResult::None => None,
            };
            if let Some(utc) = utc {
                if utc.timestamp() > after {
                    return Ok(utc.timestamp());
                }
                break;
            }
        }
    }
    Err(WorkspaceError::new(
        "validation",
        "Cannot calculate the next schedule occurrence.",
    ))
}

/// Event creation rejects gaps and requires an explicit offset during folds.
pub fn event_time(local: &str, zone: &str, offset: Option<i64>) -> Result<String> {
    let tz: Tz = zone
        .parse()
        .map_err(|_| WorkspaceError::new("validation", "Select a valid IANA time zone."))?;
    let dt = chrono::NaiveDateTime::parse_from_str(local, "%Y-%m-%dT%H:%M")
        .map_err(|_| WorkspaceError::new("validation", "Enter a complete event date and time."))?;
    let resolved = match tz.from_local_datetime(&dt) {
        LocalResult::Single(v) => v,
        LocalResult::None => {
            return Err(WorkspaceError::new(
                "validation",
                "This time falls in a daylight-saving gap. Choose a valid time.",
            ))
        }
        LocalResult::Ambiguous(a, b) => {
            use chrono::Offset;
            match offset {
                Some(o) if a.offset().fix().local_minus_utc() as i64 == o => a,
                Some(o) if b.offset().fix().local_minus_utc() as i64 == o => b,
                _ => {
                    return Err(WorkspaceError::new(
                        "ambiguous_time",
                        format!(
                            "This time occurs twice. Choose UTC offset {} or {} seconds.",
                            a.offset().fix().local_minus_utc(),
                            b.offset().fix().local_minus_utc()
                        ),
                    ))
                }
            }
        }
    };
    Ok(resolved.with_timezone(&Utc).to_rfc3339())
}
/// A scheduled slot within 15 minutes of `now` is treated as on-time; older slots are catch-ups.
pub const ON_TIME_SECS: i64 = 15 * 60;

fn parse_hhmm_strict(hhmm: &str) -> Result<NaiveTime> {
    let b = hhmm.as_bytes();
    if b.len() != 5 || b[2] != b':' {
        return Err(WorkspaceError::new("validation", "Enter time as HH:MM."));
    }
    NaiveTime::parse_from_str(hhmm, "%H:%M")
        .map_err(|_| WorkspaceError::new("validation", "Enter time as HH:MM."))
}

fn resolve_local_slot(tz: Tz, date: chrono::NaiveDate, total_mins: u32) -> Option<i64> {
    let local = date.and_hms_opt(total_mins / 60, total_mins % 60, 0)?;
    for minute in 0..181 {
        let utc = match tz.from_local_datetime(&(local + chrono::Duration::minutes(minute))) {
            LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
            LocalResult::Ambiguous(a, b) => Some(a.min(b).with_timezone(&Utc)),
            LocalResult::None => None,
        };
        if let Some(utc) = utc {
            return Some(utc.timestamp());
        }
    }
    None
}

/// Returns only the single latest elapsed intra-day slot `<= now_ts` within `[start_hhmm, end_hhmm]`
/// on an active ISO weekday (`1 = Mon ... 7 = Sun`) when `last_slot < Some(slot)`.
/// Missed sleep slots coalesce into this single latest slot, with `is_catch_up = (now_ts - slot) > ON_TIME_SECS`.
pub fn due_interval_slot(
    zone: &str,
    days: &[u8],
    start_hhmm: &str,
    end_hhmm: &str,
    every_mins: u16,
    last_slot: Option<i64>,
    now_ts: i64,
) -> Result<Option<(i64, bool)>> {
    let tz: Tz = zone
        .parse()
        .map_err(|_| WorkspaceError::new("validation", "Select a valid IANA time zone."))?;
    let start = parse_hhmm_strict(start_hhmm)?;
    let end = parse_hhmm_strict(end_hhmm)?;
    if end < start {
        return Err(WorkspaceError::new(
            "validation",
            "End time must be at or after the start time.",
        ));
    }
    if !(15..=720).contains(&every_mins) {
        return Err(WorkspaceError::new(
            "validation",
            "Choose an interval between 15 and 720 minutes.",
        ));
    }
    if days.is_empty() || days.iter().any(|d| !(1..=7).contains(d)) {
        return Ok(None);
    }
    let now_date = chrono::DateTime::from_timestamp(now_ts, 0)
        .ok_or_else(|| WorkspaceError::new("validation", "Invalid schedule date."))?
        .with_timezone(&tz)
        .date_naive();
    let start_min = start.hour() * 60 + start.minute();
    let end_min = end.hour() * 60 + end.minute();
    let step = u32::from(every_mins);

    let mut latest: Option<i64> = None;
    for back in (0..=3).rev() {
        let date = now_date - chrono::Duration::days(back);
        if !days.contains(&(date.weekday().number_from_monday() as u8)) {
            continue;
        }
        let mut m = start_min;
        while m <= end_min {
            if let Some(slot_ts) = resolve_local_slot(tz, date, m) {
                if slot_ts <= now_ts && latest.is_none_or(|prev| slot_ts > prev) {
                    latest = Some(slot_ts);
                }
            }
            m += step;
        }
    }
    let Some(slot) = latest else {
        return Ok(None);
    };
    if last_slot.is_some_and(|prev| prev >= slot) {
        return Ok(None);
    }
    Ok(Some((slot, (now_ts - slot) > ON_TIME_SECS)))
}

/// Next intra-day interval slot strictly after `after` in `zone`.
pub fn next_interval_occurrence(
    zone: &str,
    start_hhmm: &str,
    end_hhmm: &str,
    every_mins: u16,
    days: &[u8],
    after: i64,
) -> Result<i64> {
    let tz: Tz = zone
        .parse()
        .map_err(|_| WorkspaceError::new("validation", "Select a valid IANA time zone."))?;
    let start = parse_hhmm_strict(start_hhmm)?;
    let end = parse_hhmm_strict(end_hhmm)?;
    if end < start || !(15..=720).contains(&every_mins) {
        return Err(WorkspaceError::new(
            "validation",
            "Cannot calculate the next schedule occurrence.",
        ));
    }
    let start_date = chrono::DateTime::from_timestamp(after, 0)
        .ok_or_else(|| WorkspaceError::new("validation", "Invalid schedule date."))?
        .with_timezone(&tz)
        .date_naive();
    let start_min = start.hour() * 60 + start.minute();
    let end_min = end.hour() * 60 + end.minute();
    let step = u32::from(every_mins);

    for day in 0..10 {
        let date = start_date + chrono::Duration::days(day);
        if !days.contains(&(date.weekday().number_from_monday() as u8)) {
            continue;
        }
        let mut m = start_min;
        while m <= end_min {
            if let Some(slot_ts) = resolve_local_slot(tz, date, m) {
                if slot_ts > after {
                    return Ok(slot_ts);
                }
            }
            m += step;
        }
    }
    Err(WorkspaceError::new(
        "validation",
        "Cannot calculate the next schedule occurrence.",
    ))
}

pub fn quiet(zone: &str, start: &str, end: &str, at: i64) -> bool {
    let Ok(tz) = zone.parse::<Tz>() else {
        return false;
    };
    let Some(at) = chrono::DateTime::from_timestamp(at, 0) else {
        return false;
    };
    let (Ok(start), Ok(end)) = (
        NaiveTime::parse_from_str(start, "%H:%M"),
        NaiveTime::parse_from_str(end, "%H:%M"),
    ) else {
        return false;
    };
    let time = at.with_timezone(&tz).time();
    if start == end {
        false
    } else if start < end {
        time >= start && time < end
    } else {
        time >= start || time < end
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recurrence_handles_dst_without_duplicates() {
        let before = chrono::DateTime::parse_from_rfc3339("2026-03-28T12:00:00Z")
            .unwrap()
            .timestamp();
        let spring = next_occurrence("Europe/Berlin", "02:30", false, before).unwrap();
        assert_eq!(
            chrono::DateTime::from_timestamp(spring, 0)
                .unwrap()
                .to_rfc3339(),
            "2026-03-29T01:00:00+00:00"
        );
        let before = chrono::DateTime::parse_from_rfc3339("2026-10-24T12:00:00Z")
            .unwrap()
            .timestamp();
        let fold = next_occurrence("Europe/Berlin", "02:30", false, before).unwrap();
        let next = next_occurrence("Europe/Berlin", "02:30", false, fold).unwrap();
        assert!(next - fold > 86400);
    }
    #[test]
    fn event_gap_and_fold_require_review() {
        assert!(event_time("2026-03-29T02:30", "Europe/Berlin", None).is_err());
        assert_eq!(
            event_time("2026-10-25T02:30", "Europe/Berlin", None)
                .unwrap_err()
                .code,
            "ambiguous_time"
        );
        assert!(event_time("2026-10-25T02:30", "Europe/Berlin", Some(3600)).is_ok());
    }

    fn ts(v: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(v).unwrap().timestamp()
    }

    #[test]
    fn interval_schedule_coalesces_missed_sleep_slots_into_single_catchup_run() {
        // Review Focus #4: 09:00..19:00 every 120m; slept at 08:50, woke at 15:10 Europe/Kyiv
        let last_slot = Some(ts("2026-12-02T17:00:00+02:00"));
        let woke = ts("2026-12-03T15:10:00+02:00");
        let (slot, is_catch_up) = due_interval_slot(
            "Europe/Kyiv",
            &[1, 2, 3, 4, 5],
            "09:00",
            "19:00",
            120,
            last_slot,
            woke,
        )
        .unwrap()
        .unwrap();
        assert_eq!(slot, ts("2026-12-03T15:00:00+02:00"));
        assert!(!is_catch_up); // 15:00 is within ON_TIME_SECS (10m <= 15m), and 09:00/11:00/13:00 do NOT fire separately!

        // Calling again with last_slot = Some(slot) produces None (never double-fires).
        assert_eq!(
            due_interval_slot(
                "Europe/Kyiv",
                &[1, 2, 3, 4, 5],
                "09:00",
                "19:00",
                120,
                Some(slot),
                woke + 60,
            )
            .unwrap(),
            None
        );

        // Waking 30 minutes after the 15:00 slot marks is_catch_up = true (> ON_TIME_SECS).
        let late_woke = ts("2026-12-03T15:30:00+02:00");
        let (late_slot, late_catch_up) = due_interval_slot(
            "Europe/Kyiv",
            &[1, 2, 3, 4, 5],
            "09:00",
            "19:00",
            120,
            last_slot,
            late_woke,
        )
        .unwrap()
        .unwrap();
        assert_eq!(late_slot, ts("2026-12-03T15:00:00+02:00"));
        assert!(late_catch_up);

        // Inactive weekend day (Saturday 2026-12-05) when Friday's final 19:00 slot was already handled -> None.
        let fri_last = Some(ts("2026-12-04T19:00:00+02:00"));
        let sat_noon = ts("2026-12-05T12:00:00+02:00");
        assert_eq!(
            due_interval_slot(
                "Europe/Kyiv",
                &[1, 2, 3, 4, 5],
                "09:00",
                "19:00",
                120,
                fri_last,
                sat_noon,
            )
            .unwrap(),
            None
        );

        // DST spring-forward gap in Europe/Berlin (2026-03-29 02:30 jumps to 03:00 CEST = 01:00Z).
        let (dst_slot, _) = due_interval_slot(
            "Europe/Berlin",
            &[7],
            "01:30",
            "04:30",
            60,
            None,
            ts("2026-03-29T01:05:00Z"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(dst_slot, ts("2026-03-29T01:00:00Z"));

        // Invalid interval outside 15..=720 or end < start returns validation error.
        assert!(due_interval_slot("Europe/Kyiv", &[1], "09:00", "19:00", 10, None, woke).is_err());
        assert!(due_interval_slot("Europe/Kyiv", &[1], "19:00", "09:00", 60, None, woke).is_err());
    }
}
