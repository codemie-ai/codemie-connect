//! Arms (spec §3): each choice to record (Record, Join & record, Always) writes one, and the next
//! call that is its own takes it; every recording starts by taking one. One at a time, single-use:
//! taken before the recording starts and used up even if the start fails. It expires after
//! [`ARM_EXPIRES_S`]; one waiting for its own meeting's call lasts until that meeting ends. Join &
//! record opens its meeting in Teams, so for [`JOIN_TAKES_S`] its arm takes the next call whatever
//! the call matched. Setting, cancelling, expiring and taking all hold
//! one lock, so none of them acts on an arm another one just changed.
use super::CallInfo;
use serde::Serialize;
use std::sync::{Mutex, PoisonError};

/// An arm lives this long (seconds) unless it waits for a meeting that ends later.
pub const ARM_EXPIRES_S: i64 = 900;
/// A Join & record arm takes any call starting this long (seconds) after it was written.
pub const JOIN_TAKES_S: i64 = 600;

/// Who wrote the arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ArmBy {
    /// Record (popup, top bar, tray, meeting page) before the call.
    Record,
    /// Join & record.
    JoinRecord,
    /// "Always record" (the setting, or a meeting's own in a later task).
    Always,
    /// Record now for any call (Zoom, Google Meet, a browser): a part that starts at once and
    /// follows no Teams call. Never written as an arm.
    Any,
}

/// What the next call records. Times are Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Arm {
    /// The calendar meeting whose call it waits for; `None` takes the next call.
    pub meeting_id: Option<String>,
    pub start: Option<i64>,
    pub end: Option<i64>,
    /// When it was written.
    pub at: i64,
    pub by: ArmBy,
}

impl Arm {
    /// [`ARM_EXPIRES_S`] after it was written, or the end of its meeting when that is later.
    fn expires(&self) -> i64 {
        let own = self.at + ARM_EXPIRES_S;
        match (&self.meeting_id, self.end) {
            (Some(_), Some(end)) => own.max(end),
            _ => own,
        }
    }
}

#[derive(Debug, Default)]
pub struct Arms(Mutex<Option<Arm>>);

impl Arms {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Arm>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes `a` in place of any earlier arm.
    pub fn set(&self, a: Arm) {
        *self.slot() = Some(a);
    }

    pub fn cancel(&self) {
        *self.slot() = None;
    }

    /// The arm `call` takes at `now`, which is then gone: one with no meeting is taken by any
    /// call, one for a meeting only by that meeting's call (or, Join & record's, by any call in
    /// its first [`JOIN_TAKES_S`]). An expired arm is dropped.
    pub fn take(&self, now: i64, call: &CallInfo) -> Option<Arm> {
        let mut slot = self.slot();
        let arm = slot.as_ref()?;
        if now >= arm.expires() {
            *slot = None;
            return None;
        }
        let its_call = arm
            .meeting_id
            .as_ref()
            .is_none_or(|m| call.meeting_id.as_ref() == Some(m));
        let joined = arm.by == ArmBy::JoinRecord && now - arm.at <= JOIN_TAKES_S;
        if !its_call && !joined {
            return None;
        }
        slot.take()
    }

    /// The arm waiting at `now`, if any (an expired one is dropped).
    pub fn peek(&self, now: i64) -> Option<Arm> {
        let mut slot = self.slot();
        if slot.as_ref().is_some_and(|a| now >= a.expires()) {
            *slot = None;
        }
        slot.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_800_000_000;

    fn call(meeting: Option<&str>) -> CallInfo {
        CallInfo {
            stamp: "2027-01-15_100000".into(),
            started: T,
            title: None,
            people: Vec::new(),
            meeting_id: meeting.map(String::from),
        }
    }

    fn arm(meeting: Option<&str>, end: Option<i64>) -> Arm {
        Arm {
            meeting_id: meeting.map(String::from),
            start: end.map(|e| e - 1800),
            end,
            at: T,
            by: ArmBy::Record,
        }
    }

    #[test]
    fn an_arm_is_taken_once() {
        let arms = Arms::default();
        arms.set(arm(None, None));
        assert_eq!(arms.take(T + 5, &call(None)), Some(arm(None, None)));
        assert_eq!(arms.take(T + 6, &call(None)), None);
        assert_eq!(arms.peek(T + 6), None);
    }

    #[test]
    fn an_arm_expires_after_15_min() {
        let arms = Arms::default();
        arms.set(arm(None, None));
        assert!(arms.peek(T + ARM_EXPIRES_S - 1).is_some());
        assert_eq!(arms.take(T + ARM_EXPIRES_S, &call(None)), None);
        // Gone, not only refused.
        assert_eq!(arms.peek(T + 1), None);
        // Cancel drops one that still waits.
        arms.set(arm(None, None));
        arms.cancel();
        assert_eq!(arms.take(T + 1, &call(None)), None);
    }

    #[test]
    fn an_arm_waiting_for_its_meeting_lives_until_it_ends() {
        let arms = Arms::default();
        let end = T + 3600;
        arms.set(arm(Some("m-a"), Some(end)));
        // Long past 15 minutes, its meeting is still on.
        assert!(arms.peek(end - 1).is_some());
        // Another call doesn't take it.
        assert_eq!(arms.take(end - 60, &call(None)), None);
        assert_eq!(arms.take(end - 60, &call(Some("m-b"))), None);
        assert_eq!(
            arms.take(end - 60, &call(Some("m-a"))),
            Some(arm(Some("m-a"), Some(end)))
        );
        // Once the meeting is over it's gone.
        arms.set(arm(Some("m-a"), Some(end)));
        assert_eq!(arms.take(end, &call(Some("m-a"))), None);
    }

    #[test]
    fn a_join_arm_takes_any_call_for_10_min() {
        let arms = Arms::default();
        let join = Arm {
            by: ArmBy::JoinRecord,
            ..arm(Some("m-a"), Some(T + 3600))
        };
        arms.set(join.clone());
        assert_eq!(arms.take(T + JOIN_TAKES_S, &call(None)), Some(join.clone()));
        arms.set(join);
        assert_eq!(arms.take(T + JOIN_TAKES_S + 1, &call(Some("m-b"))), None);
        assert!(arms
            .take(T + JOIN_TAKES_S + 1, &call(Some("m-a")))
            .is_some());
    }

    #[test]
    fn a_failed_start_still_uses_up_the_arm() {
        let arms = Arms::default();
        arms.set(arm(None, None));
        // The recorder takes the arm before it starts; the start then fails and drops it.
        let taken = arms.take(T + 5, &call(None));
        assert!(taken.is_some());
        drop(taken);
        // Nothing is left to start the same call again.
        assert_eq!(arms.take(T + 6, &call(None)), None);
        assert_eq!(arms.peek(T + 6), None);
    }
}
