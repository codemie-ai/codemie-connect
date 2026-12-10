use super::*;
use crate::ai::fake::FakeRunner;
use crate::workspace::ai::tests::{mutation, ready};
use crate::workspace::test_core;
use std::sync::Arc;

/// 2026-12-10T10:00:00Z.
const T: i64 = 1_796_896_800;

/// As Microsoft Graph writes times, seven fractional digits and the `Z` the sync adds.
fn at(t: i64) -> String {
    let d = chrono::DateTime::from_timestamp(t, 0).unwrap();
    format!("{}.0000000Z", d.format("%Y-%m-%dT%H:%M:%S"))
}

/// A Teams meeting `id` from `start` for 30 minutes, as the calendar sync writes it.
fn event(id: &str, start: i64, extra: Value) -> Record {
    let mut data = json!({
        "title": format!("Meeting {id}"),
        "start": at(start),
        "end": at(start + 1800),
        "joinUrl": "https://teams.microsoft.com/l/meetup-join/19%3ameeting_x%40thread.v2/0",
        "isOnlineMeeting": true,
        "attendees": [
            {"name": "Taylor Reed", "address": "taylor@example.test", "type": "required", "response": "accepted"},
            {"name": "Sam Ortiz", "address": "sam@example.test", "type": "optional", "response": "none"},
            {"name": "Room 4", "address": "room4@example.test", "type": "resource", "response": "accepted"},
        ],
        "attendeeCount": 3,
        "organizer": {"name": "Ann Lee", "address": "ann@example.test"},
        "response": "accepted",
    });
    for (k, v) in extra.as_object().unwrap() {
        data[k] = v.clone();
    }
    Record {
        id: id.into(),
        kind: "event".into(),
        connection_id: Some("acct".into()),
        workspace_id: None,
        source: "calendar:cal-1".into(),
        revision: "v1".into(),
        updated_at: T - 86_400,
        data,
    }
}

#[test]
fn only_teams_meetings_pop_up() {
    assert!(alertable(&event("teams", T, json!({}))));
    for link in [
        "https://teams.live.com/meet/9876543210",
        "https://gov.teams.microsoft.us/l/meetup-join/x",
    ] {
        assert!(
            alertable(&event("t", T, json!({ "joinUrl": link }))),
            "{link}"
        );
    }
    // In person, a block with nobody else in it, or another service's link: nothing to join.
    for other in [
        json!({"joinUrl": null, "isOnlineMeeting": false, "location": "Room 4"}),
        json!({"joinUrl": null, "attendeeCount": 0}),
        json!({"joinUrl": "https://zoom.us/j/123"}),
        json!({"joinUrl": "https://teams.microsoft.com.example.test/l/x"}),
        json!({"joinUrl": "http://teams.microsoft.com/l/meetup-join/x"}),
        json!({"joinUrl": "javascript:alert(1)"}),
    ] {
        assert!(!alertable(&event("x", T, other.clone())), "{other}");
    }
    for gone in [
        json!({"cancelled": true}),
        json!({"allDay": true}),
        json!({"response": "declined"}),
    ] {
        assert!(!alertable(&event("x", T, gone.clone())), "{gone}");
    }
}

#[test]
fn a_meeting_is_due_from_its_lead_time_until_five_minutes_after_it_starts() {
    let e = event("a", T, json!({}));
    // At the start (the default).
    assert!(!due(&e, T - 1, 0));
    assert!(due(&e, T, 0));
    assert!(due(&e, T + LATE - 1, 0));
    assert!(!due(&e, T + LATE, 0));
    // A minute and five minutes before.
    assert!(!due(&e, T - 61, 1));
    assert!(due(&e, T - 60, 1));
    assert!(due(&e, T - 300, 5));
    assert!(!due(&e, T - 301, 5));
    // Never once it has ended: a 3-minute meeting.
    let short = event("b", T, json!({"end": at(T + 180)}));
    assert!(due(&short, T + 179, 0));
    assert!(!due(&short, T + 180, 0));
}

#[test]
fn each_occurrence_pops_up_once_soonest_first() {
    let mut alerts = Alerts::default();
    let later = event("later", T + 60, json!({}));
    let now_one = event("now", T, json!({}));
    assert!(!alerts.step(&[later.clone(), now_one.clone()], T - 30, Some(0)));
    assert!(alerts.step(&[later.clone(), now_one.clone()], T, Some(0)));
    assert_eq!(alerts.open().len(), 1);
    assert!(alerts.step(&[later.clone(), now_one.clone()], T + 60, Some(0)));
    let keys: Vec<&str> = alerts.open().iter().map(|a| a.key.as_str()).collect();
    assert_eq!(keys, [format!("now@{T}"), format!("later@{}", T + 60)]);
    // Closed, it doesn't come back while it is still due.
    alerts.remove(&format!("now@{T}"));
    assert!(!alerts.step(&[later.clone(), now_one.clone()], T + 90, Some(0)));
    assert_eq!(alerts.open().len(), 1);
    // Two at the same time share the popup.
    let same = event("same", T + 60, json!({}));
    assert!(alerts.step(&[same], T + 61, Some(0)));
    let keys: Vec<&str> = alerts.open().iter().map(|a| a.key.as_str()).collect();
    assert_eq!(
        keys,
        [format!("later@{}", T + 60), format!("same@{}", T + 60)]
    );
    // Moved to another time, it is another occurrence.
    let moved = event("now", T + 120, json!({}));
    assert!(alerts.step(&[moved], T + 120, Some(0)));
    assert_eq!(alerts.open().len(), 3);
}

#[test]
fn ended_meetings_leave_and_turning_the_popup_off_clears_all_but_a_preview() {
    let mut alerts = Alerts::default();
    let e = event("a", T, json!({}));
    assert!(alerts.step(std::slice::from_ref(&e), T, Some(0)));
    assert!(alerts.step(&[], T + 1800, Some(0)), "ended");
    assert!(alerts.open().is_empty());

    let b = event("b", T + 3600, json!({}));
    alerts.step(std::slice::from_ref(&b), T + 3600, Some(0));
    alerts.preview(T + 3600, 2);
    assert_eq!(alerts.open().len(), 2);
    assert!(alerts.open()[0].preview, "the preview comes first");
    assert!(alerts.step(&[], T + 3601, None));
    assert_eq!(alerts.open().len(), 1);
    assert!(alerts.open()[0].preview);
    // A second preview replaces the first.
    alerts.preview(T + 3700, 0);
    assert_eq!(alerts.open().len(), 1);
    assert_eq!(alerts.open()[0].start, "2026-12-10T11:01:40Z");
}

#[test]
fn the_popup_says_who_and_never_carries_the_link() {
    let a = alert_of(&event("a", T, json!({})), "a@1".into());
    assert_eq!(a.organizer.as_deref(), Some("Ann Lee"));
    let shown = serde_json::to_value(&a).unwrap();
    assert!(
        !shown.to_string().contains("teams.microsoft.com"),
        "{shown}"
    );
    assert!(shown.get("eventId").is_none());
    let untitled = alert_of(&event("u", T, json!({"title": "  "})), "u@1".into());
    assert_eq!(untitled.title, "Untitled meeting");
}

#[test]
fn the_popup_shows_the_first_faces_and_counts_everyone_invited_but_rooms() {
    let a = alert_of(&event("a", T, json!({})), "a@1".into());
    let names: Vec<&str> = a.people.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Taylor Reed", "Sam Ortiz"]);
    assert_eq!(a.people[0].address, "taylor@example.test");
    assert_eq!(a.attendees, 2, "the room isn't counted");
    // A big meeting: four faces, and the calendar's count past the first 50 listed.
    let crowd: Vec<Value> = (0..50)
        .map(|i| json!({"name": format!("P{i}"), "address": format!("p{i}@example.test"), "type": "required"}))
        .collect();
    let big = alert_of(
        &event("b", T, json!({"attendees": crowd, "attendeeCount": 120})),
        "b@1".into(),
    );
    assert_eq!(big.people.len(), 4);
    assert_eq!(big.attendees, 120);
    // Nobody listed: no faces.
    let alone = alert_of(
        &event("c", T, json!({"attendees": [], "attendeeCount": 0})),
        "c@1".into(),
    );
    assert!(alone.people.is_empty());
    assert_eq!(alone.attendees, 0);
}

fn signed_in_core(dir: &std::path::Path) -> Arc<Core> {
    let core = test_core(dir, Arc::new(FakeRunner::new(vec![])), ready());
    crate::testing::signed_in(&core);
    core
}

#[test]
fn the_round_reads_the_active_accounts_calendar_and_follows_the_setting() {
    let dir = tempfile::tempdir().unwrap();
    let core = signed_in_core(dir.path());
    {
        let mut r = core.repo().unwrap();
        r.put_record(&event("soon", T, json!({}))).unwrap();
        r.put_record(&event("tomorrow", T + 86_400, json!({})))
            .unwrap();
        // Another account's meeting never pops up.
        let mut other = event("other", T, json!({}));
        other.connection_id = Some("someone-else".into());
        r.put_record(&other).unwrap();
    }
    core.meeting_alerts_round(T - 60);
    assert!(
        core.alerts().open().is_empty(),
        "not yet: at the start by default"
    );
    core.meeting_alerts_round(T);
    let view = core.popup_view().unwrap();
    let keys: Vec<&str> = view["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, [format!("soon@{T}")]);
    assert_eq!(view["timeZone"], "UTC");
    assert_eq!(view["theme"], "system");
    crate::plugins::testkit::contract_fixture("meeting-alert-state.json", &view);

    // Off: the popup empties and nothing new pops up.
    {
        let mut r = core.repo().unwrap();
        let mut s = r.settings().unwrap();
        s.meeting_popup = false;
        r.settings_update(&s).unwrap();
    }
    core.meeting_alerts_round(T + 10);
    assert!(core.alerts().open().is_empty());

    // Ten minutes before, the next day's meeting.
    {
        let mut r = core.repo().unwrap();
        let mut s = r.settings().unwrap();
        s.meeting_popup = true;
        s.meeting_popup_min = 10;
        r.settings_update(&s).unwrap();
    }
    core.meeting_alerts_round(T + 86_400 - 601);
    assert!(core.alerts().open().is_empty());
    core.meeting_alerts_round(T + 86_400 - 600);
    assert_eq!(
        core.alerts().open()[0].key,
        format!("tomorrow@{}", T + 86_400)
    );
}

#[tokio::test]
async fn settings_take_the_offered_lead_times_only() {
    let dir = tempfile::tempdir().unwrap();
    let core = signed_in_core(dir.path());
    let s = core.repo().unwrap().settings().unwrap();
    assert!(s.meeting_popup, "on by default");
    assert_eq!(s.meeting_popup_min, 0, "at the start by default");
    let set = |data: Value| mutation(&core, Operation::SettingsUpdate, data);
    core.request(set(json!({"meetingPopupMin": 5, "meetingPopup": false})))
        .await
        .unwrap();
    let s = core.repo().unwrap().settings().unwrap();
    assert_eq!((s.meeting_popup, s.meeting_popup_min), (false, 5));
    for bad in [json!(7), json!(-1), json!("5"), json!(null)] {
        let e = core
            .request(set(json!({ "meetingPopupMin": bad })))
            .await
            .unwrap_err();
        assert_eq!(e.code, "validation", "{bad}");
    }
    assert_eq!(
        core.repo().unwrap().settings().unwrap().meeting_popup_min,
        5
    );
}

#[tokio::test]
async fn close_and_preview_join_take_a_meeting_off_the_popup() {
    let dir = tempfile::tempdir().unwrap();
    let core = signed_in_core(dir.path());
    core.repo()
        .unwrap()
        .put_record(&event("a", T, json!({})))
        .unwrap();
    core.meeting_alerts_round(T);
    let preview = core
        .request(Request {
            op: Operation::MeetingAlertPreview,
            workspace_id: Some("personal".into()),
            expected_revision: None,
            operation_id: None,
            data: json!({}),
        })
        .await
        .unwrap();
    assert_eq!(preview["shown"], true);
    let open = core.alerts().open().to_vec();
    assert_eq!(open.len(), 2);
    assert!(open[0].preview);

    assert_eq!(
        core.popup_act(&open[1].key, "snooze").unwrap_err().code,
        "validation"
    );
    // Join on the sample opens nothing and closes it.
    let view = core.popup_act(&open[0].key, "join").unwrap();
    assert_eq!(view["alerts"].as_array().unwrap().len(), 1);
    let view = core.popup_act(&open[1].key, "close").unwrap();
    assert!(view["alerts"].as_array().unwrap().is_empty());
    // A key that is gone already answers what is left.
    let view = core.popup_act(&open[1].key, "close").unwrap();
    assert!(view["alerts"].as_array().unwrap().is_empty());
    // Closed, it stays closed.
    core.meeting_alerts_round(T + 30);
    assert!(core.alerts().open().is_empty());
}

#[test]
fn a_meeting_that_lost_its_teams_link_has_nothing_to_join() {
    let dir = tempfile::tempdir().unwrap();
    let core = signed_in_core(dir.path());
    core.repo()
        .unwrap()
        .put_record(&event("a", T, json!({})))
        .unwrap();
    core.meeting_alerts_round(T);
    // Moved to a room after it popped up.
    core.repo()
        .unwrap()
        .put_record(&event("a", T, json!({"joinUrl": null})))
        .unwrap();
    let key = core.alerts().open()[0].key.clone();
    let e = core.popup_act(&key, "join").unwrap_err();
    assert_eq!(e.code, "validation");
    assert_eq!(core.alerts().open().len(), 1, "still listed");
}
