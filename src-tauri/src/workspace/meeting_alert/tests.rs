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
        json!({"showAs": "oof"}),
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

// ---- Recording (spec §4): the cards a plugin's `recording` feature adds.

use crate::recording::settings::When;
use crate::recording::{
    stamp, ArmBy, CallInfo, Recorder, RecorderEvent, RecorderSink, RecorderState,
};
use std::sync::atomic::{AtomicI64, Ordering};

/// Turns Connect's `recording` feature on, as the Meeting Recorder plugin does.
struct RecordingOn;

impl crate::workspace::plugin_data::PluginCaller for RecordingOn {
    fn call_plugin(
        &self,
        _plugin: &str,
        _command: &str,
        _args: Value,
    ) -> futures_util::future::BoxFuture<'static, std::result::Result<Value, String>> {
        Box::pin(async { Err("not_found".into()) })
    }

    fn features(&self) -> std::collections::BTreeSet<String> {
        ["recording".to_string()].into()
    }
}

/// A signed-in core with recording on, the reminder popup on or off, calendar meetings recorded as
/// `calendar` says, and a recorder over it whose clock the test moves.
struct Rec {
    core: Arc<Core>,
    recorder: Arc<Recorder>,
    clock: Arc<AtomicI64>,
    _dir: tempfile::TempDir,
}

impl Rec {
    fn new(popup: bool, calendar: When) -> Rec {
        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
        crate::testing::signed_in(&core);
        core.set_plugin_caller(Arc::new(RecordingOn));
        {
            let mut r = core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.meeting_popup = popup;
            s.meetings.recording.calendar = calendar;
            r.settings_update(&s).unwrap();
        }
        let clock = Arc::new(AtomicI64::new(T * 1000));
        let ms = clock.clone();
        let recorder =
            Recorder::with_clock(core.clone(), Box::new(move || ms.load(Ordering::SeqCst)));
        core.set_recorder(&recorder);
        Rec {
            core,
            recorder,
            clock,
            _dir: dir,
        }
    }

    /// Moves the recorder's clock to `t` (Unix seconds); answers `t`.
    fn at(&self, t: i64) -> i64 {
        self.clock.store(t * 1000, Ordering::SeqCst);
        t
    }

    fn put(&self, e: Record) {
        self.core.repo().unwrap().put_record(&e).unwrap();
    }

    fn card(&self, key: &str) -> Option<Alert> {
        self.core.alerts().find(key).cloned()
    }

    fn act(&self, key: &str, action: &str, now: i64) -> Result<Value> {
        self.core.popup_act(key, action, self.at(now))
    }

    fn opened(&self) -> Vec<String> {
        self.core
            .meeting_popup
            .opener
            .lock()
            .unwrap()
            .opened
            .clone()
    }

    /// What the recorder says, as it says it to `Core`.
    fn hear(&self, e: RecorderEvent) {
        RecorderSink::emit(&*self.core, e);
    }
}

const LINK: &str = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_x%40thread.v2/0";

fn adhoc(started: i64, title: Option<&str>, people: &[&str]) -> CallInfo {
    CallInfo {
        stamp: stamp(started),
        started,
        title: title.map(String::from),
        people: people.iter().map(|p| p.to_string()).collect(),
        meeting_id: None,
    }
}

#[test]
fn meeting_card_offers_join_record_when_feature_on() {
    let rec = Rec::new(true, When::Ask);
    rec.put(event("a", T, json!({})));
    rec.core.meeting_alerts_round(T);
    let view = rec.core.popup_view(T).unwrap();
    let a = &view["alerts"][0];
    assert_eq!(a["key"], format!("a@{T}"));
    assert_eq!(a["record"], "ask", "Close · Join · Join & record");
    // A calendar meeting, not in its call, nothing armed: those stay out of the card.
    for k in ["kind", "inCall", "phase"] {
        assert!(a.get(k).is_none(), "{k}: {a}");
    }
    assert_eq!(view["remindTell"], true);
}

#[test]
fn card_is_unchanged_when_feature_off() {
    let dir = tempfile::tempdir().unwrap();
    // The reminder popup off (the default) and calendar meetings on Ask (the default): without
    // the feature nothing pops up at the start.
    let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), ready());
    crate::testing::signed_in(&core);
    core.repo()
        .unwrap()
        .put_record(&event("a", T, json!({})))
        .unwrap();
    core.meeting_alerts_round(T);
    assert!(core.alerts().open().is_empty());
    // On: today's card, with today's fields only (Close and Join).
    let dir = tempfile::tempdir().unwrap();
    let core = signed_in_core(dir.path());
    core.repo()
        .unwrap()
        .put_record(&event("a", T, json!({})))
        .unwrap();
    core.meeting_alerts_round(T);
    let view = core.popup_view(T).unwrap();
    let fields: Vec<&str> = view["alerts"][0]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        fields,
        [
            "attendees",
            "attendeesPartial",
            "end",
            "key",
            "organizer",
            "people",
            "preview",
            "start",
            "title"
        ]
    );
    assert!(view.get("remindTell").is_none());
    let key = format!("a@{T}");
    for action in [
        "join_record",
        "record",
        "not_now",
        "cancel",
        "stop",
        "dont_record",
    ] {
        let e = core.popup_act(&key, action, T).unwrap_err();
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            ("validation", "Choose Join or Close.")
        );
    }
    // An offer the recorder might still make finds no card to show.
    RecorderSink::emit(&*core, RecorderEvent::Offer(adhoc(T, None, &[])));
    assert_eq!(core.alerts().open().len(), 1);
}

#[test]
fn in_call_meeting_offers_record() {
    let rec = Rec::new(true, When::Ask);
    rec.put(event("a", T, json!({})));
    rec.core.meeting_alerts_round(T);
    let key = format!("a@{T}");
    // Join (today's) opens Teams and closes the card...
    rec.act(&key, "join", T).unwrap();
    assert_eq!(rec.opened(), [LINK]);
    assert!(rec.card(&key).is_none());
    // ...Teams takes the mic: the call is the meeting's, and its card comes back with Record.
    rec.recorder.call_started(rec.at(T + 20));
    let a = rec.card(&key).expect("in its call");
    assert!(a.in_call);
    assert_eq!(a.phase, Phase::Offer);
    assert!(!rec.recorder.recording(), "Ask: only offered");
    // Record records the call into the meeting.
    rec.act(&key, "record", T + 25).unwrap();
    assert!(rec.recorder.recording());
    assert_eq!(
        rec.card(&key).unwrap().phase,
        Phase::Recording { since: T + 25 }
    );
    // Stop ends the recording and its card.
    rec.act(&key, "stop", T + 27).unwrap();
    assert!(!rec.recorder.recording());
    assert!(rec.card(&key).is_none());
    // Leaving the call takes an in-call card with it.
    rec.recorder.call_ended(rec.at(T + 60));
    rec.put(event("b", T + 3600, json!({})));
    rec.recorder.call_started(rec.at(T + 3600));
    let b = format!("b@{}", T + 3600);
    assert!(rec.card(&b).unwrap().in_call);
    rec.recorder.call_ended(rec.at(T + 3700));
    assert!(rec.card(&b).is_none());
}

#[test]
fn always_meeting_says_recorded_when_you_join() {
    let rec = Rec::new(true, When::Always);
    rec.put(event("a", T, json!({})));
    rec.put(event("b", T + 3600, json!({})));
    rec.core.meeting_alerts_round(T);
    let a = format!("a@{T}");
    assert_eq!(rec.card(&a).unwrap().record, RecordOffer::Always);
    let view = rec.core.popup_view(T).unwrap();
    assert_eq!(view["alerts"][0]["record"], "always");
    // Join opens Teams; the call records by itself and the card says so.
    rec.act(&a, "join", T).unwrap();
    rec.recorder.call_started(rec.at(T + 15));
    assert!(rec.recorder.recording());
    assert_eq!(
        rec.card(&a).unwrap().phase,
        Phase::Recording { since: T + 15 }
    );
    rec.recorder.call_ended(rec.at(T + 600));
    // Don't record: this meeting's call is offered instead of recorded, and the card offers
    // Join & record.
    let b = format!("b@{}", T + 3600);
    rec.core.meeting_alerts_round(T + 3600);
    rec.act(&b, "dont_record", T + 3600).unwrap();
    assert_eq!(rec.card(&b).unwrap().record, RecordOffer::Ask);
    rec.recorder.call_started(rec.at(T + 3610));
    assert!(!rec.recorder.recording());
    assert!(rec.card(&b).unwrap().in_call);
}

#[test]
fn ask_shows_at_start_even_when_reminder_popup_is_off() {
    for (calendar, shows) in [
        (When::Ask, true),
        (When::Always, false),
        (When::Manual, false),
    ] {
        let rec = Rec::new(false, calendar);
        rec.put(event("a", T, json!({})));
        rec.core.meeting_alerts_round(T - 60);
        assert!(rec.core.alerts().open().is_empty(), "{calendar:?}");
        rec.core.meeting_alerts_round(T);
        let open = rec.core.alerts().open().to_vec();
        assert_eq!(open.len(), usize::from(shows), "{calendar:?}");
        if shows {
            assert_eq!(open[0].record, RecordOffer::Ask);
        }
    }
}

#[test]
fn adhoc_offer_appears_once_per_call() {
    let rec = Rec::new(true, When::Ask);
    rec.recorder.call_started(rec.at(T));
    let key = format!("call:{}", stamp(T));
    let c = rec.card(&key).expect("offered");
    assert_eq!(c.kind, AlertKind::Call);
    assert_eq!(
        c.title, "Teams call · 10:00",
        "no window title: the time, in the workspace's zone"
    );
    assert!(c.people.is_empty());
    let view = rec.core.popup_view(T + 1).unwrap();
    assert_eq!(view["alerts"][0]["kind"], "call");
    assert_eq!(view["alerts"][0]["inCall"], true);
    // Not now: gone, and the same call isn't offered again.
    rec.act(&key, "not_now", T + 3).unwrap();
    assert!(rec.card(&key).is_none());
    rec.hear(RecorderEvent::Offer(adhoc(T, None, &[])));
    assert!(rec.card(&key).is_none());
    // The next call is: with the title and people the window shows.
    rec.recorder.call_ended(rec.at(T + 60));
    rec.hear(RecorderEvent::Offer(adhoc(
        T + 120,
        Some("Call with Anna Koval"),
        &["Anna Koval"],
    )));
    let next = rec
        .card(&format!("call:{}", stamp(T + 120)))
        .expect("the next call");
    assert_eq!(next.title, "Call with Anna Koval");
    assert_eq!(next.people[0].name, "Anna Koval");
}

#[test]
fn adhoc_offer_hides_after_120s() {
    assert_eq!(CALL_OFFER_S, 120);
    let rec = Rec::new(false, When::Ask);
    rec.recorder.call_started(rec.at(T));
    let key = format!("call:{}", stamp(T));
    rec.core.meeting_alerts_round(T + CALL_OFFER_S - 1);
    assert!(
        rec.card(&key).is_some(),
        "the reminder popup off doesn't take it"
    );
    rec.core.meeting_alerts_round(T + CALL_OFFER_S);
    assert!(rec.card(&key).is_none());
    // The call ending takes it at once.
    rec.recorder.call_ended(rec.at(T + 200));
    rec.recorder.call_started(rec.at(T + 300));
    let next = format!("call:{}", stamp(T + 300));
    assert!(rec.card(&next).is_some());
    rec.recorder.call_ended(rec.at(T + 310));
    assert!(rec.card(&next).is_none());
}

#[test]
fn join_record_opens_teams_and_arms_then_waits() {
    let rec = Rec::new(true, When::Ask);
    rec.put(event("a", T, json!({})));
    rec.core.meeting_alerts_round(T);
    let key = format!("a@{T}");
    // Teams doesn't open: nothing is armed, and the error shows as Join's does.
    rec.core.meeting_popup.opener.lock().unwrap().fail = true;
    let e = rec.act(&key, "join_record", T).unwrap_err();
    assert_eq!(e.code, "io");
    assert_eq!(rec.recorder.state(), RecorderState::Idle { call: None });
    assert_eq!(rec.card(&key).unwrap().phase, Phase::Offer);
    // It opens: armed for this meeting, and the card waits.
    rec.core.meeting_popup.opener.lock().unwrap().fail = false;
    let view = rec.act(&key, "join_record", T).unwrap();
    assert_eq!(rec.opened(), [LINK]);
    match rec.recorder.state() {
        RecorderState::Armed(arm) => {
            assert_eq!(
                (arm.meeting_id.as_deref(), arm.by),
                (Some("a"), ArmBy::JoinRecord)
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(view["alerts"][0]["phase"], json!({"state": "waiting"}));
    // Cancel drops the arm; the card offers Join & record again.
    rec.act(&key, "cancel", T + 5).unwrap();
    assert_eq!(rec.recorder.state(), RecorderState::Idle { call: None });
    assert_eq!(rec.card(&key).unwrap().phase, Phase::Offer);
    // Join & record again, and Teams takes the mic: it records, and the card says so.
    rec.act(&key, "join_record", T + 10).unwrap();
    rec.recorder.call_started(rec.at(T + 20));
    assert!(rec.recorder.recording());
    assert_eq!(
        rec.card(&key).unwrap().phase,
        Phase::Recording { since: T + 20 }
    );
}

/// While the start's recovery of a crash's parts runs, Join & record refuses before Teams opens
/// (else the person would be in the call with nothing recording).
#[test]
fn join_record_refuses_before_teams_while_recovery_runs() {
    let rec = Rec::new(true, When::Ask);
    rec.put(event("a", T, json!({})));
    rec.core.meeting_alerts_round(T);
    let key = format!("a@{T}");
    rec.recorder.recovering();
    let e = rec.act(&key, "join_record", T).unwrap_err();
    assert_eq!(
        (e.code.as_str(), e.message.as_str()),
        ("busy", "Recording is getting ready. Try again in a moment.")
    );
    assert!(rec.opened().is_empty(), "Teams stays closed");
    assert_eq!(rec.recorder.state(), RecorderState::Idle { call: None });
    rec.recorder.recovered();
    rec.act(&key, "join_record", T).unwrap();
    assert_eq!(rec.opened(), [LINK]);
}

#[test]
fn recording_card_hides_after_5s() {
    assert_eq!(RECORDING_CARD_S, 5);
    let rec = Rec::new(false, When::Ask);
    rec.recorder.call_started(rec.at(T));
    let key = format!("call:{}", stamp(T));
    rec.act(&key, "record", T + 3).unwrap();
    assert!(rec.recorder.recording());
    let view = rec.core.popup_view(T + 4).unwrap();
    assert_eq!(
        view["alerts"][0]["phase"],
        json!({"state": "recording", "since": T + 3})
    );
    rec.core.meeting_alerts_round(T + 3 + RECORDING_CARD_S - 1);
    assert!(rec.card(&key).is_some());
    rec.core.meeting_alerts_round(T + 3 + RECORDING_CARD_S);
    assert!(rec.card(&key).is_none());
    assert!(
        rec.recorder.recording(),
        "the card hides; the recording goes on"
    );
}

#[test]
fn not_now_never_records() {
    let rec = Rec::new(true, When::Ask);
    rec.recorder.call_started(rec.at(T));
    let key = format!("call:{}", stamp(T));
    rec.act(&key, "not_now", T + 2).unwrap();
    assert!(rec.card(&key).is_none());
    for t in [T + 5, T + 60, T + 600] {
        rec.core.meeting_alerts_round(t);
        assert!(!rec.recorder.recording());
        assert!(rec.card(&key).is_none());
    }
    assert!(matches!(
        rec.recorder.state(),
        RecorderState::Idle { call: Some(_) }
    ));
}

/// The cards with recording on, as the popup window reads them (`meeting_alert_state`).
#[test]
fn contract_fixture_meeting_alert_recording_state() {
    let rec = Rec::new(true, When::Ask);
    rec.put(event("a", T, json!({"title": "Weekly team sync"})));
    rec.put(event("b", T, json!({"title": "Design review"})));
    rec.put(event("c", T, json!({"title": "Client onboarding"})));
    rec.core.meeting_alerts_round(T);
    // b waits for its call; you're in c's; a Teams call nobody planned is offered.
    rec.act(&format!("b@{T}"), "join_record", T).unwrap();
    rec.hear(RecorderEvent::Offer(CallInfo {
        meeting_id: Some("c".into()),
        ..adhoc(T + 1, Some("Client onboarding"), &[])
    }));
    // A stamp of its own: `stamp` reads the machine's time zone.
    rec.hear(RecorderEvent::Offer(CallInfo {
        stamp: "2026-12-10_100002".into(),
        ..adhoc(T + 2, Some("Call with Anna Koval"), &["Anna Koval"])
    }));
    let view = rec.core.popup_view(T + 3).unwrap();
    crate::plugins::testkit::contract_fixture("meeting-alert-recording-state.json", &view);
}

#[test]
fn waiting_card_goes_when_the_arm_does() {
    let rec = Rec::new(true, When::Ask);
    rec.put(event("a", T, json!({})));
    rec.put(event("b", T, json!({"title": "Design review"})));
    rec.core.meeting_alerts_round(T);
    let (a, b) = (format!("a@{T}"), format!("b@{T}"));
    rec.act(&a, "join_record", T).unwrap();
    assert_eq!(rec.card(&a).unwrap().phase, Phase::Waiting);
    // The arm is still there: the card stays through the rounds.
    rec.core.meeting_alerts_round(T + 30);
    assert_eq!(rec.card(&a).unwrap().phase, Phase::Waiting);
    // Cancelled somewhere else than the card (the top bar, the tray): the card goes.
    rec.recorder.cancel();
    rec.core.meeting_alerts_round(T + 31);
    assert!(rec.card(&a).is_none());
    // Other cards stay.
    assert_eq!(rec.card(&b).unwrap().phase, Phase::Offer);
    // An arm that ran out goes the same way.
    rec.act(&b, "join_record", T + 40).unwrap();
    assert_eq!(rec.card(&b).unwrap().phase, Phase::Waiting);
    rec.core.meeting_alerts_round(rec.at(T + 3 * 3600));
    assert!(rec.card(&b).is_none());
    assert!(matches!(
        rec.recorder.state(),
        RecorderState::Idle { call: None }
    ));
}

/// A popup window that notes the thread each change ran on and, like a window build on macOS
/// waiting for a busy main thread, holds `open` until the test lets it go.
#[derive(Default)]
struct HeldWindow {
    open: std::sync::atomic::AtomicBool,
    fail: std::sync::atomic::AtomicBool,
    threads: std::sync::Mutex<Vec<std::thread::ThreadId>>,
    gate: (std::sync::Mutex<bool>, std::sync::Condvar),
}

impl HeldWindow {
    fn release(&self) {
        *self.gate.0.lock().unwrap() = true;
        self.gate.1.notify_all();
    }

    /// Waits up to 5 s for the window to be open or closed.
    fn wait_open(&self, open: bool) -> bool {
        for _ in 0..500 {
            if self.open.load(Ordering::SeqCst) == open {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    }
}

impl PopupWindow for HeldWindow {
    fn is_open(&self) -> bool {
        self.open.load(Ordering::SeqCst)
    }
    fn open(&self) -> std::result::Result<(), String> {
        self.threads
            .lock()
            .unwrap()
            .push(std::thread::current().id());
        let released = self.gate.0.lock().unwrap();
        drop(self.gate.1.wait_while(released, |r| !*r).unwrap());
        if self.fail.load(Ordering::SeqCst) {
            return Err("no window".into());
        }
        self.open.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn close(&self) {
        self.threads
            .lock()
            .unwrap()
            .push(std::thread::current().id());
        self.open.store(false, Ordering::SeqCst);
    }
    fn redraw(&self) {}
}

/// A-C1: the recorder's news changes the popup's list and never waits for its window (a
/// window build waits for the main thread, which may be waiting for the recorder's turn).
#[test]
fn recorder_news_never_opens_the_window_inline() {
    let rec = Arc::new(Rec::new(true, When::Ask));
    let window = Arc::new(HeldWindow::default());
    rec.core.meeting_popup.set_window(window.clone());
    let (tx, rx) = std::sync::mpsc::channel();
    let r = rec.clone();
    let caller = std::thread::spawn(move || {
        // An ad-hoc call is offered, then recorded: both cards need the closed window.
        r.recorder.call_started(r.at(T));
        r.recorder.record_now(None).unwrap();
        tx.send(std::thread::current().id()).unwrap();
    });
    let caller_id = rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("the recorder waited for the popup's window");
    caller.join().unwrap();
    assert!(rec.recorder.recording());
    window.release();
    assert!(window.wait_open(true), "the worker opened it");
    // Stop takes the Recording card; the worker closes the window (Quit's stop runs on the
    // main thread, which must not wait either).
    rec.recorder.stop();
    assert!(window.wait_open(false), "the worker closed it");
    let me = std::thread::current().id();
    let threads = window.threads.lock().unwrap().clone();
    assert_eq!(threads.len(), 2, "{threads:?}");
    assert!(
        threads.iter().all(|t| *t != caller_id && *t != me),
        "no window change on the recorder's caller"
    );
}

/// Preview waits for the worker and says when the window can't open; its card goes.
#[test]
fn preview_says_when_the_window_does_not_open() {
    let rec = Rec::new(true, When::Ask);
    let window = Arc::new(HeldWindow::default());
    window.release();
    window.fail.store(true, Ordering::SeqCst);
    rec.core.meeting_popup.set_window(window.clone());
    let e = rec.core.popup_preview(T).unwrap_err();
    assert!(e.message.contains("didn't open"), "{}", e.message);
    assert!(rec.core.alerts().open().is_empty());
    window.fail.store(false, Ordering::SeqCst);
    assert_eq!(rec.core.popup_preview(T).unwrap()["shown"], true);
    assert!(window.is_open());
}

/// Only Join and Join & record leave Connect for Teams; every other button gives the keyboard
/// back to the app the person was in, so the main window doesn't come forward.
#[test]
fn every_button_but_join_gives_focus_back() {
    for action in [
        "close",
        "record",
        "not_now",
        "cancel",
        "stop",
        "dont_record",
    ] {
        assert!(gives_focus_back(action), "{action}");
    }
    for action in ["join", "join_record"] {
        assert!(!gives_focus_back(action), "{action}");
    }
}
