use super::*;
use crate::ai::fake::FakeRunner;
use crate::workspace::ai::tests::{mutation, ready};
use crate::workspace::test_core;
use std::sync::Arc;

/// 2026-12-10T10:00:00Z.
const T: i64 = 1_796_896_800;
/// The test account (`crate::testing::signed_in`).
const ACCT: &str = "acct";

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
        "peopleCount": 2,
        "organizer": {"name": "Ann Lee", "address": "ann@example.test"},
        "response": "accepted",
    });
    for (k, v) in extra.as_object().unwrap() {
        data[k] = v.clone();
    }
    Record {
        id: id.into(),
        kind: "event".into(),
        connection_id: Some(ACCT.into()),
        workspace_id: None,
        source: "calendar:cal-1".into(),
        revision: "v1".into(),
        updated_at: T - 86_400,
        data,
    }
}

/// The calendar as `Alerts::step` asks it: an open card's meeting as it is now.
fn calendar(events: &[Record]) -> impl Fn(&Alert) -> Option<Record> + '_ {
    |a| events.iter().find(|e| e.id == a.event_id).cloned()
}

/// One look over `events`, all of them on the calendar and the due ones offered.
fn look(alerts: &mut Alerts, events: &[Record], now: i64, lead: Option<i64>) -> bool {
    alerts.step(now, lead, events, ACCT, calendar(events))
}

fn keys(alerts: &Alerts) -> Vec<&str> {
    alerts.open().iter().map(|a| a.key.as_str()).collect()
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
    let both = [later.clone(), now_one.clone()];
    assert!(!look(&mut alerts, &both, T - 30, Some(0)));
    assert!(look(&mut alerts, &both, T, Some(0)));
    assert_eq!(keys(&alerts), [format!("now@{T}")]);
    assert!(look(&mut alerts, &both, T + 60, Some(0)));
    assert_eq!(
        keys(&alerts),
        [format!("now@{T}"), format!("later@{}", T + 60)]
    );
    // Closed, it doesn't come back while it is still due.
    alerts.remove(&format!("now@{T}"));
    assert!(!look(&mut alerts, &both, T + 90, Some(0)));
    assert_eq!(alerts.open().len(), 1);
    // Two at the same time share the popup.
    let same = event("same", T + 60, json!({}));
    let three = [later, now_one, same];
    assert!(look(&mut alerts, &three, T + 91, Some(0)));
    assert_eq!(
        keys(&alerts),
        [format!("later@{}", T + 60), format!("same@{}", T + 60)]
    );
}

#[test]
fn ended_meetings_leave_and_turning_the_popup_off_clears_all_but_a_preview() {
    let mut alerts = Alerts::default();
    let e = [event("a", T, json!({}))];
    assert!(look(&mut alerts, &e, T, Some(0)));
    assert!(look(&mut alerts, &e, T + 1800, Some(0)), "ended");
    assert!(alerts.open().is_empty());

    let b = [event("b", T + 3600, json!({}))];
    look(&mut alerts, &b, T + 3600, Some(0));
    alerts.preview(T + 3600, 2);
    assert_eq!(alerts.open().len(), 2);
    assert!(alerts.open()[0].preview, "the preview comes first");
    assert!(look(&mut alerts, &b, T + 3601, None));
    assert_eq!(alerts.open().len(), 1);
    assert!(alerts.open()[0].preview);
    // A second preview replaces the first.
    alerts.preview(T + 3700, 0);
    assert_eq!(alerts.open().len(), 1);
    assert_eq!(alerts.open()[0].start, "2026-12-10T11:01:40Z");
}

#[test]
fn open_cards_follow_the_calendar() {
    let mut alerts = Alerts::default();
    let first = ["a", "b", "c", "d"].map(|id| event(id, T, json!({})));
    assert!(look(&mut alerts, &first, T, Some(0)));
    assert_eq!(alerts.open().len(), 4);
    // Past the five minutes that admit a card, a meeting still on keeps its card, with its
    // latest title. b is cancelled, c moved to the afternoon, d declined.
    let now = T + LATE + 60;
    let calendar_now = [
        event("a", T, json!({"title": "Design review"})),
        event("b", T, json!({"cancelled": true})),
        event("c", T + 4 * 3600, json!({})),
        event("d", T, json!({"response": "declined"})),
    ];
    assert!(alerts.step(now, Some(0), &[], ACCT, calendar(&calendar_now)));
    assert_eq!(keys(&alerts), [format!("a@{T}")]);
    assert_eq!(alerts.open()[0].title, "Design review");
    // Gone from the calendar, or hidden from this workspace.
    assert!(alerts.step(now, Some(0), &[], ACCT, |_| None));
    assert!(alerts.open().is_empty());
    // The moved one pops up again at its new time.
    let moved = [event("c", T + 4 * 3600, json!({}))];
    assert!(look(&mut alerts, &moved, T + 4 * 3600, Some(0)));
    assert_eq!(keys(&alerts), [format!("c@{}", T + 4 * 3600)]);
}

#[test]
fn the_window_draws_each_change_of_the_list() {
    let mut alerts = Alerts::default();
    assert!(!alerts.undrawn(), "nothing to draw");
    let e = [event("a", T, json!({}))];
    look(&mut alerts, &e, T, Some(0));
    assert!(alerts.undrawn());
    let first = alerts.revision();
    alerts.drawn = first;
    assert!(!alerts.undrawn());
    // No change, nothing new to draw; a change is.
    assert!(!look(&mut alerts, &e, T + 5, Some(0)));
    assert!(!alerts.undrawn());
    alerts.preview(T + 6, 0);
    assert!(alerts.undrawn());
    assert!(alerts.revision() > first);
}

#[test]
fn a_late_answer_about_an_older_list_doesnt_undo_a_newer_one() {
    let dir = tempfile::tempdir().unwrap();
    let core = signed_in_core(dir.path());
    core.alerts().preview(T, 0);
    core.alerts().preview(T + 1, 0);
    let latest = core.alerts().revision();
    core.popup_drawn(latest);
    core.popup_drawn(latest - 1);
    assert!(!core.alerts().undrawn());
}

#[test]
fn the_popup_says_who_and_never_carries_the_link_or_account() {
    let a = alert_of(&event("a", T, json!({})), "a@1".into(), ACCT);
    assert_eq!(a.organizer.as_deref(), Some("Ann Lee"));
    let shown = serde_json::to_value(&a).unwrap();
    assert!(
        !shown.to_string().contains("teams.microsoft.com"),
        "{shown}"
    );
    assert!(shown.get("eventId").is_none());
    assert!(shown.get("account").is_none());
    let untitled = alert_of(&event("u", T, json!({"title": "  "})), "u@1".into(), ACCT);
    assert_eq!(untitled.title, "Untitled meeting");
}

#[test]
fn the_popup_shows_the_first_faces_and_counts_the_people_but_rooms() {
    let a = alert_of(&event("a", T, json!({})), "a@1".into(), ACCT);
    let names: Vec<&str> = a.people.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Taylor Reed", "Sam Ortiz"]);
    assert_eq!(a.people[0].address, "taylor@example.test");
    assert_eq!((a.attendees, a.attendees_partial), (2, false));
    // A big meeting: four faces, and the sync's count of the people among all 120 entries.
    let crowd: Vec<Value> = (0..50)
        .map(|i| json!({"name": format!("P{i}"), "address": format!("p{i}@example.test"), "type": "required"}))
        .collect();
    let big = alert_of(
        &event(
            "b",
            T,
            json!({"attendees": crowd.clone(), "attendeeCount": 120, "peopleCount": 117}),
        ),
        "b@1".into(),
        ACCT,
    );
    assert_eq!(big.people.len(), 4);
    assert_eq!((big.attendees, big.attendees_partial), (117, false));
    // Synced before the sync counted people: the 50 kept, and there may be more.
    let older = alert_of(
        &event(
            "o",
            T,
            json!({"attendees": crowd, "attendeeCount": 120, "peopleCount": null}),
        ),
        "o@1".into(),
        ACCT,
    );
    assert_eq!((older.attendees, older.attendees_partial), (50, true));
    // Nobody listed: no faces.
    let alone = alert_of(
        &event(
            "c",
            T,
            json!({"attendees": [], "attendeeCount": 0, "peopleCount": 0}),
        ),
        "c@1".into(),
        ACCT,
    );
    assert!(alone.people.is_empty());
    assert_eq!(alone.attendees, 0);
}

/// Signed in, with the popup turned on (it is off by default).
fn signed_in_core(dir: &std::path::Path) -> Arc<Core> {
    let core = test_core(dir, Arc::new(FakeRunner::new(vec![])), ready());
    crate::testing::signed_in(&core);
    {
        let mut r = core.repo().unwrap();
        let mut s = r.settings().unwrap();
        s.meeting_popup = true;
        r.settings_update(&s).unwrap();
    }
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
    let view = core.popup_view(T).unwrap();
    let keys: Vec<&str> = view["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, [format!("soon@{T}")]);
    assert_eq!(view["revision"], 1);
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

#[test]
fn cards_leave_once_the_main_window_no_longer_shows_their_calendar() {
    let dir = tempfile::tempdir().unwrap();
    let core = signed_in_core(dir.path());
    core.repo()
        .unwrap()
        .put_record(&event("a", T, json!({})))
        .unwrap();
    // A fresh popup over the same meeting each time.
    let pops_up = |at: i64| {
        core.popup_closed();
        core.alerts().shown.clear();
        core.meeting_alerts_round(at);
        assert_eq!(core.alerts().open().len(), 1, "pops up at {at}");
    };
    let change = |f: &dyn Fn(&mut Repository)| f(&mut core.repo().unwrap());
    let status = |s: &'static str| {
        move |r: &mut Repository| {
            let mut c = r.connection(ACCT).unwrap();
            c.status = s.into();
            r.save_connection(&c).unwrap();
        }
    };
    let sources = |v: Value| {
        move |r: &mut Repository| {
            let mut w = r.workspace("personal").unwrap();
            w.sources = v.clone();
            r.save_workspace(&w).unwrap();
        }
    };

    // The account asks to sign in again: the main window hides its calendar, so does the popup.
    pops_up(T);
    change(&status("needs_login"));
    core.meeting_alerts_round(T + 5);
    assert!(core.alerts().open().is_empty(), "needs sign-in");
    change(&status("connected"));

    // The workspace leaves the meeting's calendar out.
    pops_up(T + 10);
    change(&sources(json!({"calendars": ["cal-2"]})));
    core.meeting_alerts_round(T + 15);
    assert!(core.alerts().open().is_empty(), "calendar left out");
    change(&sources(json!({"all": true})));

    // Signed out, the account's records deleted: the window reads nothing.
    pops_up(T + 20);
    change(&|r| {
        r.purge_connection(ACCT, false).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = None;
        r.settings_update(&s).unwrap();
    });
    let view = core.popup_view(T + 21).unwrap();
    assert!(view["alerts"].as_array().unwrap().is_empty(), "signed out");
}

#[tokio::test]
async fn a_change_made_in_connect_reaches_open_cards_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let core = signed_in_core(dir.path());
    core.repo()
        .unwrap()
        .put_record(&event("a", now(), json!({})))
        .unwrap();
    core.meeting_alerts_round(now());
    assert_eq!(core.alerts().open().len(), 1);
    core.request(mutation(
        &core,
        Operation::SettingsUpdate,
        json!({"meetingPopup": false}),
    ))
    .await
    .unwrap();
    assert!(
        core.alerts().open().is_empty(),
        "without waiting for the next round"
    );
}

#[tokio::test]
async fn the_popup_is_off_by_default_and_takes_the_offered_lead_times_only() {
    let dir = tempfile::tempdir().unwrap();
    let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
    crate::testing::signed_in(&core);
    let s = core.repo().unwrap().settings().unwrap();
    assert!(
        !s.meeting_popup,
        "off by default: Teams shows its own reminder"
    );
    assert_eq!(s.meeting_popup_min, 0, "at the start by default");
    // Off, a due meeting doesn't pop up.
    core.repo()
        .unwrap()
        .put_record(&event("a", T, json!({})))
        .unwrap();
    core.meeting_alerts_round(T);
    assert!(core.alerts().open().is_empty());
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
        core.popup_act(&open[1].key, "snooze", T).unwrap_err().code,
        "validation"
    );
    // Join on the sample opens nothing and closes it.
    let view = core.popup_act(&open[0].key, "join", T).unwrap();
    assert_eq!(view["alerts"].as_array().unwrap().len(), 1);
    let view = core.popup_act(&open[1].key, "close", T).unwrap();
    assert!(view["alerts"].as_array().unwrap().is_empty());
    // A key that is gone already answers what is left.
    let view = core.popup_act(&open[1].key, "close", T).unwrap();
    assert!(view["alerts"].as_array().unwrap().is_empty());
    // Closed, it stays closed.
    core.meeting_alerts_round(T + 30);
    assert!(core.alerts().open().is_empty());
}

#[test]
fn join_on_a_meeting_that_changed_since_it_popped_up_opens_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let core = signed_in_core(dir.path());
    let put = |e: Record| core.repo().unwrap().put_record(&e).unwrap();
    put(event("a", T, json!({})));
    put(event("b", T, json!({})));
    core.meeting_alerts_round(T);
    assert_eq!(core.alerts().open().len(), 2);
    // Cancelled, and moved to a room without its Teams link, after they popped up.
    put(event("a", T, json!({"cancelled": true})));
    put(event("b", T, json!({"joinUrl": null})));
    for key in [format!("a@{T}"), format!("b@{T}")] {
        let e = core.popup_act(&key, "join", T + 30).unwrap_err();
        assert_eq!(e.code, "validation", "{key}");
    }
    assert!(core.alerts().open().is_empty(), "both left the popup");
}
