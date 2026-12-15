//! Recorded calls on meeting records (spec §2, §11). A Teams call that is no calendar meeting gets
//! a local meeting record `call:<stamp>` in the active workspace, titled from the call window
//! ("Call with Anna Koval") or "Teams call · 14:05", with the people the window showed; a call
//! recorded with Record now is titled after the app holding the mic, "Zoom call · 14:05", or
//! "Call · 14:05". Each part
//! the recorder starts is listed in its meeting's `recordings`: `recording` while it goes, then
//! `transcribing` (or `failed`). Writers hold the meeting lock, then the repository.
use super::model::*;
use super::record::{self, local_time, not_found, rfc3339, storage};
use super::{folder, folder_files, sources};
use crate::recording::{capture, finish, ArmBy, StopReason};
use crate::workspace::{models::*, Core};
use std::path::PathBuf;

/// The meeting record id of ad-hoc call `stamp`.
pub(crate) fn adhoc_id(stamp: &str) -> String {
    format!("call:{stamp}")
}

/// `HH:MM` of `at` (Unix seconds) in time zone `zone`.
fn clock_time(at: i64, zone: &str) -> String {
    let tz: chrono_tz::Tz = zone.parse().unwrap_or(chrono_tz::UTC);
    chrono::DateTime::from_timestamp(at, 0)
        .unwrap_or_default()
        .with_timezone(&tz)
        .format("%H:%M")
        .to_string()
}

/// An ad-hoc call's title: the call window's, else "`label` · 14:05" (its start in `zone`), as
/// "Teams call · 14:05" or "Zoom call · 14:05".
pub(crate) fn adhoc_title(title: Option<&str>, label: &str, start: i64, zone: &str) -> String {
    title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(String::from)
        .unwrap_or_else(|| format!("{label} · {}", clock_time(start, zone)))
}

impl Core {
    /// The meeting record of ad-hoc call `stamp`, made once, titled `title` or after `label`
    /// ([`adhoc_title`]); `by` [`ArmBy::Any`] marks Record now's call (`any_call`). Answers its
    /// id.
    pub(crate) fn ensure_adhoc_meeting(
        &self,
        stamp: &str,
        title: Option<&str>,
        people: &[String],
        start: i64,
        label: &str,
        by: ArmBy,
    ) -> Result<String> {
        let id = adhoc_id(stamp);
        let _folders = self.meeting_lock();
        let mut r = self.repo()?;
        let s = r.settings()?;
        // Made once, in the workspace shown when the call started: a call already there stays.
        if r.records_with_id(KIND, &id)?
            .iter()
            .any(|x| x.workspace_id.is_some())
        {
            return Ok(id);
        }
        let title = adhoc_title(title, label, start, &s.time_zone);
        let m = MeetingRecord {
            event_id: id.clone(),
            title,
            start: rfc3339(start),
            state: MeetingState::Upcoming,
            adhoc: Some(Adhoc {
                people: people.to_vec(),
                any_call: by == ArmBy::Any,
            }),
            ..Default::default()
        };
        r.put_record(&Record {
            id: id.clone(),
            kind: KIND.into(),
            connection_id: None,
            workspace_id: Some(s.active_workspace),
            source: "local".into(),
            revision: crate::workspace::models::id(),
            updated_at: now(),
            data: serde_json::to_value(&m).map_err(storage)?,
        })?;
        Ok(id)
    }

    /// Part `stamp` of meeting `meeting_id` started at `at`. Answers the meeting's title.
    pub(crate) fn recording_part_started(
        &self,
        meeting_id: &str,
        stamp: &str,
        at: i64,
    ) -> Result<String> {
        let m = self.change_recorded(meeting_id, |m| {
            m.recordings.push(RecordingPart {
                stamp: stamp.into(),
                start: at,
                ..Default::default()
            })
        })?;
        Ok(m.title)
    }

    /// Part `stamp` of meeting `meeting_id` stopped at `at`: next it is transcribed, unless it
    /// failed. An ad-hoc call's meeting ends with it.
    pub(crate) fn recording_part_stopped(
        &self,
        meeting_id: &str,
        stamp: &str,
        at: i64,
        reason: StopReason,
    ) -> Result<()> {
        self.change_recorded(meeting_id, |m| {
            if let Some(part) = m.recordings.iter_mut().rev().find(|p| p.stamp == stamp) {
                part.end = Some(at);
                part.state = if reason == StopReason::Failed {
                    part.error = Some(ErrorInfo {
                        code: "recording_failed".into(),
                        message: "The recording stopped: Connect couldn't capture the call.".into(),
                    });
                    PartState::Failed
                } else {
                    PartState::Transcribing
                };
            }
            if m.adhoc.is_some() {
                m.end = rfc3339(at);
                m.state = MeetingState::Pending;
            }
        })?;
        Ok(())
    }

    /// Parts a crash or force quit left `recording`: closed where their audio ends (the part's
    /// `meta.json`, closed by [`capture::recover`]), then transcribed, or failed when no audio
    /// was captured. Run once at start, before the recorder. Answers how many were closed.
    pub(crate) fn close_left_parts(&self) -> Result<usize> {
        let _folders = self.meeting_lock();
        let mut r = self.repo()?;
        let mut closed = 0;
        for mut stored in r.records_of_kind(KIND)? {
            let Ok(mut m) = record::parse(&stored) else {
                continue;
            };
            let mut end = None;
            for part in m.recordings.iter_mut() {
                if part.state != PartState::Recording {
                    continue;
                }
                let work = capture::work_dir(&self.paths.data, &part.stamp);
                let at = capture::read_meta(&work)
                    .and_then(|meta| meta.end)
                    .map_or(part.start, |ms| (ms / 1000).max(part.start));
                part.end = Some(at);
                // Headers are repaired by now: a file that says no samples has no audio.
                let audio = capture::TRACKS
                    .iter()
                    .any(|t| capture::samples_in(&work.join(format!("{t}.wav"))) > 0);
                part.state = if audio {
                    PartState::Transcribing
                } else {
                    part.error = Some(ErrorInfo {
                        code: "recording_failed".into(),
                        message: "Connect quit before any sound of this part was captured.".into(),
                    });
                    PartState::Failed
                };
                end = end.max(Some(at));
                closed += 1;
            }
            let Some(end) = end else {
                continue;
            };
            if m.adhoc.is_some() {
                m.end = rfc3339(end);
                m.state = MeetingState::Pending;
            }
            stored.data = serde_json::to_value(&m).map_err(storage)?;
            stored.revision = crate::workspace::models::id();
            stored.updated_at = now();
            r.put_record(&stored)?;
        }
        Ok(closed)
    }

    /// A track of part `stamp` of meeting `meeting_id` wasn't captured, for `reason`.
    pub(crate) fn recording_part_problem(
        &self,
        meeting_id: &str,
        stamp: &str,
        track: &str,
        reason: &str,
    ) -> Result<()> {
        self.change_recorded(meeting_id, |m| {
            if let Some(part) = m.recordings.iter_mut().rev().find(|p| p.stamp == stamp) {
                part.problems.push(TrackProblem {
                    track: track.into(),
                    reason: reason.into(),
                });
            }
        })?;
        Ok(())
    }

    /// Part `stamp`'s final pass ended: `ready`, or `failed` with `error` (code, message), which
    /// stays until the person tries again.
    pub(crate) fn recording_part_transcribed(
        &self,
        meeting_id: &str,
        stamp: &str,
        error: Option<(String, String)>,
    ) -> Result<()> {
        self.change_recorded(meeting_id, |m| {
            if let Some(part) = m.recordings.iter_mut().rev().find(|p| p.stamp == stamp) {
                part.state = if error.is_some() {
                    PartState::Failed
                } else {
                    PartState::Ready
                };
                part.error = error.map(|(code, message)| ErrorInfo { code, message });
            }
        })?;
        Ok(())
    }

    /// Part `stamp`'s final pass ended ([`Core::recording_part_transcribed`]). A ready part
    /// changes the meeting's sources: its voices are named again, `transcript.md` is written from
    /// the best source, a calendar meeting without Teams' transcript waits for it
    /// (`waitTeamsUntil`), and automatic notes are queued when due. Plugins hear `transcribed`.
    pub(crate) fn recording_transcribed(
        &self,
        meeting_id: &str,
        stamp: &str,
        error: Option<(String, String)>,
    ) -> Result<()> {
        let ok = error.is_none();
        let noted = self.recording_part_transcribed(meeting_id, stamp, error);
        if ok && noted.is_ok() {
            if let Err(e) = self.recording_sources_changed(meeting_id) {
                log::warn!(
                    "recording: part {stamp}'s sources weren't joined: {}",
                    e.message
                );
            }
        } else if noted.is_ok() {
            // A failed part settles too: notes held for it come from the other parts.
            if let Err(e) = self.recorded_auto_notes(meeting_id) {
                log::warn!("recording: notes after part {stamp} failed: {}", e.message);
            }
        }
        self.tell_recording_transcribed(stamp, ok);
        noted
    }

    /// See [`Core::recording_transcribed`].
    fn recording_sources_changed(&self, meeting_id: &str) -> Result<()> {
        let s = self.repo()?.settings()?;
        let wait = s.meetings.recording.wait_teams_min;
        let mut written = false;
        self.change_recorded(meeting_id, |m| {
            let Some(dir) = m
                .folder
                .as_deref()
                .map(PathBuf::from)
                .filter(|d| d.is_dir())
            else {
                return;
            };
            let teams = sources::teams_segments(&dir);
            sources::rename_voices(&dir, m, &teams);
            sources::write_best(&dir, m, &folder_files::header_lines(m, None, &s.time_zone));
            written = true;
            if teams.is_empty() && m.adhoc.is_none() && wait > 0 && m.wait_teams_until.is_none() {
                m.wait_teams_until = Some(now() + wait * 60);
            }
        })?;
        // transcript.md changed: plugins hear it with a call they can read (spec decision 13).
        if written {
            self.tell_transcribed(meeting_id);
        }
        // An ad-hoc call waits for no Teams transcript: its notes may be made now.
        self.recorded_auto_notes(meeting_id)
    }

    /// Automatic notes of a recorded meeting, when due (see [`Core::auto_notes_after_save`]).
    fn recorded_auto_notes(&self, meeting_id: &str) -> Result<()> {
        // The settings read lets go of the repository before the connection is read.
        let active = self.repo()?.settings()?.active_connection;
        if let Some(cid) = active {
            let c = self.repo()?.connection(&cid)?;
            self.auto_notes_after_save(&c, meeting_id);
        }
        Ok(())
    }

    /// Meeting `meeting_id`'s folder, made now (with its `meeting.json`) when it has none:
    /// recorded parts write their text into `recording/<stamp>/` there.
    pub(crate) fn recording_folder(&self, meeting_id: &str) -> Result<PathBuf> {
        let s = self.repo()?.settings()?;
        let (root, is_default) = self.meetings_root(&s.meetings)?;
        let mut made = None;
        self.change_recorded(meeting_id, |m| {
            let own = m
                .folder
                .as_deref()
                .map(PathBuf::from)
                .filter(|d| d.is_dir());
            made = Some(match own {
                Some(dir) => Ok(dir),
                None => {
                    let name = folder::folder_name(
                        local_time(&m.start, &s.time_zone),
                        &m.title,
                        &s.meetings.folder_pattern,
                    );
                    let json = folder_files::meeting_json(m, None);
                    folder::make_meeting_folder(&root, is_default, &name, &json).inspect(|dir| {
                        m.folder = Some(dir.to_string_lossy().into_owned());
                    })
                }
            });
        })?;
        made.unwrap_or_else(|| Err(not_found()))
    }

    /// Of the parts [`capture::recover`] found (`parts`, their work folders), those a meeting
    /// lists as `transcribing`: `(stamp, meeting id)`, for the speech thread.
    pub(crate) fn parts_to_transcribe(&self, parts: &[PathBuf]) -> Result<Vec<(String, String)>> {
        let stamps: Vec<String> = parts
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        let r = self.repo()?;
        let mut out = Vec::new();
        for stored in r.records_of_kind(KIND)? {
            let Ok(m) = record::parse(&stored) else {
                continue;
            };
            for part in &m.recordings {
                if part.state == PartState::Transcribing && stamps.contains(&part.stamp) {
                    out.push((part.stamp.clone(), stored.id.clone()));
                }
            }
        }
        Ok(out)
    }

    /// At start, after [`capture::recover`]: the parts still `transcribing` that aren't queued
    /// again (`queued`) take the state their work folder says, `ready` when the pass wrote its
    /// text and `failed` with its error (`recording_failed` when the folder is gone), so none
    /// waits for ever. Every workspace's and account's meetings in the data folder, not only the
    /// active ones. Answers how many changed.
    pub(crate) fn settle_parts(&self, queued: &[(String, String)]) -> Result<usize> {
        let _folders = self.meeting_lock();
        let mut r = self.repo()?;
        let mut settled = 0;
        for mut stored in r.records_of_kind(KIND)? {
            let Ok(mut m) = record::parse(&stored) else {
                continue;
            };
            let mut changed = false;
            for part in &mut m.recordings {
                if part.state != PartState::Transcribing
                    || queued.iter().any(|(stamp, _)| *stamp == part.stamp)
                {
                    continue;
                }
                let work = capture::work_dir(&self.paths.data, &part.stamp);
                let out = if work.is_dir() {
                    finish::outcome(&work)
                } else {
                    let e = finish::files_gone();
                    Some(Err((e.code, e.message)))
                };
                let Some(out) = out else {
                    continue;
                };
                part.state = if out.is_ok() {
                    PartState::Ready
                } else {
                    PartState::Failed
                };
                part.error = out.err().map(|(code, message)| ErrorInfo { code, message });
                (changed, settled) = (true, settled + 1);
            }
            if changed {
                stored.data = serde_json::to_value(&m).map_err(storage)?;
                stored.revision = crate::workspace::models::id();
                stored.updated_at = now();
                r.put_record(&stored)?;
            }
        }
        Ok(settled)
    }

    /// Changes meeting `id`'s record in its own workspace or account, not the one shown now: a
    /// recording goes on when the person switches while it runs. An ad-hoc call's is local to
    /// its workspace; a calendar meeting's is its account's (made from its event when it has
    /// none yet), the active account's when no account has it yet.
    fn change_recorded(
        &self,
        id: &str,
        change: impl FnOnce(&mut MeetingRecord),
    ) -> Result<MeetingRecord> {
        let _folders = self.meeting_lock();
        let mut r = self.repo()?;
        let s = r.settings()?;
        if id.starts_with("call:") {
            let mut found = r.records_with_id(KIND, id)?;
            found.retain(|x| x.workspace_id.is_some());
            let at = found
                .iter()
                .position(|x| x.workspace_id.as_deref() == Some(s.active_workspace.as_str()))
                .unwrap_or(0);
            if found.is_empty() {
                return Err(not_found());
            }
            let mut stored = found.swap_remove(at);
            let mut m = record::parse(&stored)?;
            change(&mut m);
            stored.data = serde_json::to_value(&m).map_err(storage)?;
            stored.revision = crate::workspace::models::id();
            stored.updated_at = now();
            r.put_record(&stored)?;
            return Ok(m);
        }
        let mut owners: Vec<String> = r
            .records_with_id(KIND, id)?
            .into_iter()
            .chain(r.records_with_id("event", id)?)
            .filter_map(|x| x.connection_id)
            .collect();
        let cid = match s.active_connection {
            Some(a) if owners.is_empty() || owners.contains(&a) => a,
            _ if !owners.is_empty() => owners.swap_remove(0),
            _ => return Err(not_found()),
        };
        let c = r.connection(&cid)?;
        let (mut m, _, source) = self.current(&r, &c, id)?;
        change(&mut m);
        record::store(&mut r, &c, &source, &m)?;
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{env, event, put, ACCT, END, START};
    use super::*;
    use crate::recording::TEAMS_CALL;
    use crate::workspace::graph;
    use serde_json::{json, Value};

    /// A part stopped after the person switched to another workspace still lands on its call.
    #[test]
    fn a_call_keeps_its_parts_when_the_workspace_changes() {
        let e = env();
        let at = graph::timestamp(START);
        let id = e
            .core
            .ensure_adhoc_meeting(
                "2026-11-04_140000",
                None,
                &[],
                at,
                TEAMS_CALL,
                ArmBy::Record,
            )
            .unwrap();
        e.core
            .recording_part_started(&id, "2026-11-04_140000", at)
            .unwrap();
        {
            let mut r = e.core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.active_workspace = "elsewhere".into();
            r.settings_update(&s).unwrap();
        }
        e.core
            .recording_part_stopped(
                &id,
                "2026-11-04_140000",
                at + 300,
                crate::recording::StopReason::User,
            )
            .unwrap();
        let r = e.core.repo().unwrap();
        let m = record::parse(&r.record(KIND, &id, None, Some("personal")).unwrap()).unwrap();
        assert_eq!(m.recordings.len(), 1);
        assert_ne!(m.recordings[0].state, PartState::Recording);
        drop(r);
        // The same call made again from the other workspace is still the one call.
        let again = e
            .core
            .ensure_adhoc_meeting(
                "2026-11-04_140000",
                None,
                &[],
                at,
                TEAMS_CALL,
                ArmBy::Record,
            )
            .unwrap();
        assert_eq!(again, id);
        let r = e.core.repo().unwrap();
        assert!(r.record(KIND, &id, None, Some("elsewhere")).is_err());
    }

    #[test]
    fn an_adhoc_call_is_a_local_meeting_made_once() {
        let e = env();
        let at = graph::timestamp(START);
        let id = e
            .core
            .ensure_adhoc_meeting(
                "2026-11-04_140000",
                None,
                &[],
                at,
                TEAMS_CALL,
                ArmBy::Record,
            )
            .unwrap();
        assert_eq!(id, "call:2026-11-04_140000");
        let again = e
            .core
            .ensure_adhoc_meeting(
                "2026-11-04_140000",
                Some("Call with Anna Koval"),
                &[],
                at,
                TEAMS_CALL,
                ArmBy::Record,
            )
            .unwrap();
        assert_eq!(again, id);
        let r = e.core.repo().unwrap();
        let stored = r.record(KIND, &id, None, Some("personal")).unwrap();
        assert_eq!(stored.source, "local");
        assert_eq!(stored.connection_id, None);
        let m = record::parse(&stored).unwrap();
        assert!(m.title.starts_with("Teams call · "), "{}", m.title);
        assert_eq!(
            m.adhoc,
            Some(Adhoc {
                people: vec![],
                any_call: false
            })
        );
        // The snapshot shows it.
        let snapshot = r.snapshot().unwrap();
        assert!(snapshot.records.iter().any(|x| x.id == id));
    }

    /// A call Record now recorded is no Teams call: its meeting says so (`anyCall`), and its
    /// folder's meeting.json, meta.json and transcript.md name no Teams source. A Teams call's
    /// ad-hoc meeting is as before, even one whose mic holder named it "Teams call".
    #[test]
    fn a_record_now_call_claims_no_teams() {
        let e = env();
        let at = graph::timestamp(START);
        let any = |stamp: &str, label: &str| {
            e.core
                .ensure_adhoc_meeting(stamp, None, &[], at, label, ArmBy::Any)
                .unwrap()
        };
        let zoom = any("2026-11-04_140000", "Zoom call");
        let in_teams_app = any("2026-11-04_141000", TEAMS_CALL);
        let teams = e
            .core
            .ensure_adhoc_meeting(
                "2026-11-04_150000",
                None,
                &[],
                at,
                TEAMS_CALL,
                ArmBy::Record,
            )
            .unwrap();
        let meeting = |id: &str| {
            let r = e.core.repo().unwrap();
            record::parse(&r.record(KIND, id, None, Some("personal")).unwrap()).unwrap()
        };
        let adhoc = |any_call| {
            Some(Adhoc {
                people: vec![],
                any_call,
            })
        };
        assert_eq!(meeting(&zoom).adhoc, adhoc(true));
        assert_eq!(meeting(&in_teams_app).adhoc, adhoc(true));
        assert_eq!(meeting(&teams).adhoc, adhoc(false));
        // What its folder says it came from.
        let source = |id: &str| {
            let dir = e.core.recording_folder(id).unwrap();
            let text = std::fs::read_to_string(dir.join("meeting.json")).unwrap();
            let json: Value = serde_json::from_str(&text).unwrap();
            let m = meeting(id);
            let meta: Value = serde_json::from_str(&folder_files::meta_json(&m)).unwrap();
            let header = folder_files::header_lines(&m, None, "UTC");
            (
                json["source"].clone(),
                meta["source"].clone(),
                header.last().cloned().unwrap(),
            )
        };
        let call = (
            json!("call"),
            json!("call"),
            "Source: Recorded call (on this computer)".to_string(),
        );
        assert_eq!(source(&zoom), call);
        assert_eq!(source(&in_teams_app), call);
        assert_eq!(
            source(&teams),
            (
                json!("teams"),
                json!("teams"),
                "Source: Microsoft Teams".to_string()
            )
        );
    }

    /// The title says which app the call is in ("Zoom call · 10:00"), else "Call · 10:00"; a
    /// Teams call's is as before, and a title the call window gave wins.
    #[test]
    fn adhoc_title_names_the_calls_app() {
        let ten = 1_800_007_200; // 10:00 UTC
        assert_eq!(
            adhoc_title(None, "Zoom call", ten, "UTC"),
            "Zoom call · 10:00"
        );
        assert_eq!(adhoc_title(None, "Call", ten, "UTC"), "Call · 10:00");
        assert_eq!(
            adhoc_title(None, "Teams call", ten, "UTC"),
            "Teams call · 10:00"
        );
        assert_eq!(
            adhoc_title(Some("Call with Anna Koval"), "Zoom call", ten, "UTC"),
            "Call with Anna Koval"
        );
    }

    /// Record now joins any calendar meeting on now (`calendar_now`), not only a Teams one
    /// (`events_now`); cancelled, declined and all-day ones aren't meetings to record.
    #[test]
    fn calendar_now_lists_every_meeting_events_now_only_teams_ones() {
        use crate::recording::RecorderSink;
        let e = env();
        let no_link = |extra: Value| {
            let mut v = json!({"joinUrl": null, "isOnlineMeeting": false});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        put(
            &e.core,
            event("m-teams", "Weekly sync", START, END, json!({})),
        );
        put(
            &e.core,
            event("m-room", "Planning", START, END, no_link(json!({}))),
        );
        for (id, extra) in [
            ("m-declined", json!({"response": "declined"})),
            ("m-allday", json!({"allDay": true})),
            ("m-cancelled", json!({"cancelled": true})),
        ] {
            put(&e.core, event(id, "Offsite", START, END, no_link(extra)));
        }
        let at = graph::timestamp(START);
        let ids = |records: Vec<Record>| {
            let mut ids: Vec<String> = records.into_iter().map(|r| r.id).collect();
            ids.sort();
            ids
        };
        assert_eq!(ids(e.core.events_now(at)), ["m-teams"]);
        assert_eq!(ids(e.core.calendar_now(at)), ["m-room", "m-teams"]);
    }

    /// Record now joins only meetings with someone else in them: Focus time, Lunch and other
    /// blocks of the person's own are never the call. A meeting someone else organizes counts,
    /// as does one the person organizes with others invited; rooms aren't people. The Teams path
    /// (`events_now`) keeps them all.
    #[test]
    fn calendar_now_leaves_out_blocks_with_nobody_else() {
        use crate::recording::RecorderSink;
        let e = env();
        let me = json!({"name": "Taylor Morgan", "address": "taylor@example.test"});
        let mine = |extra: Value| {
            let mut v = json!({"isOrganizer": true, "organizer": me.clone(), "attendees": []});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            v
        };
        for (id, data) in [
            ("m-focus", mine(json!({}))),
            (
                "m-lunch",
                mine(
                    json!({"attendees": [{"name": "Taylor Morgan", "address": "TAYLOR@example.test", "type": "required"}]}),
                ),
            ),
            (
                "m-room",
                mine(
                    json!({"attendees": [{"name": "Room 4", "address": "room4@example.test", "type": "resource"}]}),
                ),
            ),
            (
                "m-mine",
                mine(
                    json!({"attendees": [{"name": "Marek Novak", "address": "marek.novak@example.test", "type": "required"}]}),
                ),
            ),
            // Someone else's 1:1 lists only the person: the organizer is the other one.
            (
                "m-theirs",
                json!({"attendees": [{"name": "Taylor Morgan", "address": "taylor@example.test", "type": "required"}]}),
            ),
        ] {
            put(&e.core, event(id, "Block", START, END, data));
        }
        let at = graph::timestamp(START);
        let ids = |records: Vec<Record>| {
            let mut ids: Vec<String> = records.into_iter().map(|r| r.id).collect();
            ids.sort();
            ids
        };
        assert_eq!(ids(e.core.calendar_now(at)), ["m-mine", "m-theirs"]);
        assert_eq!(
            ids(e.core.events_now(at)),
            ["m-focus", "m-lunch", "m-mine", "m-room", "m-theirs"]
        );
    }

    /// Core, as the recorder's sink, saves a stopped part's end at the time the stop carries (a
    /// sleep's is when the computer was last awake, not when it woke).
    #[test]
    fn a_stopped_part_keeps_the_time_it_stopped() {
        use crate::recording::{RecorderEvent, RecorderSink};
        let e = env();
        let at = graph::timestamp(START);
        let id = e
            .core
            .ensure_adhoc_meeting(
                "2026-11-04_140000",
                None,
                &[],
                at,
                TEAMS_CALL,
                ArmBy::Record,
            )
            .unwrap();
        let stamp = "2026-11-04_140000".to_string();
        RecorderSink::emit(
            &*e.core,
            RecorderEvent::Started {
                stamp: stamp.clone(),
                meeting_id: id.clone(),
            },
        );
        RecorderSink::emit(
            &*e.core,
            RecorderEvent::Stopped {
                stamp,
                meeting_id: id.clone(),
                reason: StopReason::ComputerSlept,
                since: at,
                at: at + 600,
            },
        );
        let r = e.core.repo().unwrap();
        let m = record::parse(&r.record(KIND, &id, None, Some("personal")).unwrap()).unwrap();
        assert_eq!(m.recordings[0].end, Some(at + 600));
        assert_eq!(m.recordings[0].state, PartState::Transcribing);
        assert_eq!(m.end, rfc3339(at + 600));
    }

    /// Core, as the recorder's sink: a track that wasn't captured is written on its part, the
    /// meeting gets a folder for the part's text (once), a recovered part listed `transcribing`
    /// is handed back, and the final pass leaves the part failed with its error, or ready.
    #[test]
    fn track_problem_is_written_on_the_part() {
        use crate::recording::{capture, RecorderEvent, RecorderSink};
        let e = env();
        let at = graph::timestamp(START);
        let stamp = "2026-11-04_140000".to_string();
        let id = e
            .core
            .ensure_adhoc_meeting(&stamp, None, &[], at, TEAMS_CALL, ArmBy::Record)
            .unwrap();
        let tell = |ev: RecorderEvent| RecorderSink::emit(&*e.core, ev);
        tell(RecorderEvent::Started {
            stamp: stamp.clone(),
            meeting_id: id.clone(),
        });
        tell(RecorderEvent::Problem {
            stamp: stamp.clone(),
            meeting_id: id.clone(),
            track: "mic".into(),
            reason: "the microphone went away".into(),
        });
        tell(RecorderEvent::Stopped {
            stamp: stamp.clone(),
            meeting_id: id.clone(),
            reason: StopReason::CallEnded,
            since: at,
            at: at + 600,
        });
        let part = |core: &Core| {
            let r = core.repo().unwrap();
            let m = record::parse(&r.record(KIND, &id, None, Some("personal")).unwrap()).unwrap();
            m.recordings[0].clone()
        };
        let p = part(&e.core);
        assert_eq!(
            p.problems,
            [TrackProblem {
                track: "mic".into(),
                reason: "the microphone went away".into()
            }]
        );
        assert_eq!(p.state, PartState::Transcribing);
        // The text's folder: made once, with a meeting.json naming the meeting.
        let dir = e.core.recording_folder(&id).unwrap();
        assert!(dir.is_dir());
        assert_eq!(folder::folder_event(&dir).as_deref(), Some(id.as_str()));
        assert_eq!(e.core.recording_folder(&id).unwrap(), dir);
        // At the next start, recovery hands the part back.
        let work = capture::work_dir(&e.core.paths.data, &stamp);
        let other = capture::work_dir(&e.core.paths.data, "2026-11-04_150000");
        assert_eq!(
            e.core.parts_to_transcribe(&[work.clone(), other]).unwrap(),
            [(stamp.clone(), id.clone())]
        );
        // A failed pass: the part says why.
        tell(RecorderEvent::Transcribed {
            stamp: stamp.clone(),
            meeting_id: id.clone(),
            ok: false,
            error: Some((
                "speech_unavailable".into(),
                "The speech models aren't downloaded.".into(),
            )),
        });
        let p = part(&e.core);
        assert_eq!(p.state, PartState::Failed);
        assert_eq!(p.error.unwrap().code, "speech_unavailable");
        assert!(e.core.parts_to_transcribe(&[work]).unwrap().is_empty());
        // Tried again and done: ready.
        tell(RecorderEvent::Transcribed {
            stamp: stamp.clone(),
            meeting_id: id.clone(),
            ok: true,
            error: None,
        });
        let p = part(&e.core);
        assert_eq!((p.state, p.error), (PartState::Ready, None));
    }

    /// At start, parts left `transcribing` that recovery doesn't queue settle from their work
    /// folders: ready when the pass wrote its text, failed with the error it wrote.
    #[test]
    fn parts_left_transcribing_settle_from_their_work_folders() {
        use crate::recording::capture::{self, Audio, SessionMeta, TRANSCRIBE_ERROR};
        use crate::recording::{RecorderEvent, RecorderSink};
        let e = env();
        let at = graph::timestamp(START);
        let stamps = [
            "2026-11-04_140000",
            "2026-11-04_141000",
            "2026-11-04_142000",
        ];
        let id = e
            .core
            .ensure_adhoc_meeting(stamps[0], None, &[], at, TEAMS_CALL, ArmBy::Record)
            .unwrap();
        for (i, stamp) in stamps.iter().enumerate() {
            let since = at + i as i64 * 600;
            RecorderSink::emit(
                &*e.core,
                RecorderEvent::Started {
                    stamp: stamp.to_string(),
                    meeting_id: id.clone(),
                },
            );
            RecorderSink::emit(
                &*e.core,
                RecorderEvent::Stopped {
                    stamp: stamp.to_string(),
                    meeting_id: id.clone(),
                    reason: StopReason::CallEnded,
                    since,
                    at: since + 300,
                },
            );
        }
        let work = |s: &str| capture::work_dir(&e.core.paths.data, s);
        let meta = |audio| SessionMeta {
            start: at * 1000,
            end: Some(at * 1000 + 300_000),
            audio,
            ..Default::default()
        };
        // The first wrote its text and deleted its audio; the second failed; the third is
        // queued again by recovery.
        for s in stamps {
            std::fs::create_dir_all(work(s)).unwrap();
        }
        capture::write_meta(&work(stamps[0]), &meta(Audio::Deleted)).unwrap();
        capture::write_meta(&work(stamps[1]), &meta(Audio::Present)).unwrap();
        std::fs::write(
            work(stamps[1]).join(TRANSCRIBE_ERROR),
            "speech_unavailable: The speech models aren't downloaded.\n",
        )
        .unwrap();
        let queued = vec![(stamps[2].to_string(), id.clone())];
        assert_eq!(e.core.settle_parts(&queued).unwrap(), 2);
        let r = e.core.repo().unwrap();
        let m = record::parse(&r.record(KIND, &id, None, Some("personal")).unwrap()).unwrap();
        let states: Vec<PartState> = m.recordings.iter().map(|p| p.state).collect();
        assert_eq!(
            states,
            [PartState::Ready, PartState::Failed, PartState::Transcribing]
        );
        let error = m.recordings[1].error.clone().unwrap();
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("speech_unavailable", "The speech models aren't downloaded.")
        );
    }

    /// A part whose work folder is gone fails (`recording_failed`), and a workspace that isn't
    /// the active one has its parts settled too, so none holds its meeting's notes for ever.
    #[test]
    fn parts_gone_or_in_another_workspace_settle_at_start() {
        use crate::recording::capture::{self, Audio, SessionMeta};
        use crate::recording::{RecorderEvent, RecorderSink};
        let e = env();
        let at = graph::timestamp(START);
        let stamps = ["2026-11-04_140000", "2026-11-04_141000"];
        let id = e
            .core
            .ensure_adhoc_meeting(stamps[0], None, &[], at, TEAMS_CALL, ArmBy::Record)
            .unwrap();
        for stamp in stamps {
            for event in [
                RecorderEvent::Started {
                    stamp: stamp.to_string(),
                    meeting_id: id.clone(),
                },
                RecorderEvent::Stopped {
                    stamp: stamp.to_string(),
                    meeting_id: id.clone(),
                    reason: StopReason::CallEnded,
                    since: at,
                    at: at + 300,
                },
            ] {
                RecorderSink::emit(&*e.core, event);
            }
        }
        // The first wrote its text; the second's folder is gone.
        let work = capture::work_dir(&e.core.paths.data, stamps[0]);
        std::fs::create_dir_all(&work).unwrap();
        let meta = SessionMeta {
            start: at * 1000,
            end: Some(at * 1000 + 300_000),
            audio: Audio::Deleted,
            ..Default::default()
        };
        capture::write_meta(&work, &meta).unwrap();
        // The meeting's workspace isn't the active one any more.
        {
            let mut r = e.core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.active_workspace = "elsewhere".into();
            r.settings_update(&s).unwrap();
        }
        assert_eq!(e.core.settle_parts(&[]).unwrap(), 2);
        let r = e.core.repo().unwrap();
        let m = record::parse(&r.record(KIND, &id, None, Some("personal")).unwrap()).unwrap();
        let states: Vec<PartState> = m.recordings.iter().map(|p| p.state).collect();
        assert_eq!(states, [PartState::Ready, PartState::Failed]);
        let error = m.recordings[1].error.clone().unwrap();
        assert_eq!(
            (error.code.as_str(), error.message.as_str()),
            ("recording_failed", "The recording's files are gone.")
        );
    }

    /// After a crash, parts still listed `recording` are closed where their audio ends (from the
    /// folder `capture::recover` closed) and transcribed; one whose files hold no audio fails.
    #[test]
    fn parts_a_crash_left_recording_are_closed_at_start() {
        use crate::recording::capture;
        let e = env();
        put(
            &e.core,
            event("m-rec", "Weekly sync", START, END, json!({})),
        );
        let at = graph::timestamp(START);
        let adhoc = e
            .core
            .ensure_adhoc_meeting(
                "2026-11-04_140000",
                None,
                &[],
                at,
                TEAMS_CALL,
                ArmBy::Record,
            )
            .unwrap();
        e.core
            .recording_part_started(&adhoc, "2026-11-04_140000", at)
            .unwrap();
        e.core
            .recording_part_started("m-rec", "2026-11-04_140500", at + 300)
            .unwrap();
        // The ad-hoc part has audio and a closed meta.json; the calendar part's file is empty (a
        // crash before its first sample).
        let work = capture::work_dir(&e.core.paths.data, "2026-11-04_140000");
        std::fs::create_dir_all(&work).unwrap();
        let mut w = capture::TrackWriter::create(&work.join("mic.wav")).unwrap();
        w.write(&[0.1; 1600]).unwrap();
        w.finish().unwrap();
        let meta = capture::SessionMeta {
            start: at * 1000,
            end: Some((at + 900) * 1000),
            reason: Some("quit".into()),
            ..Default::default()
        };
        std::fs::write(work.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        let empty = capture::work_dir(&e.core.paths.data, "2026-11-04_140500");
        std::fs::create_dir_all(&empty).unwrap();
        capture::TrackWriter::create(&empty.join("mic.wav"))
            .unwrap()
            .finish()
            .unwrap();

        assert_eq!(e.core.close_left_parts().unwrap(), 2);
        let r = e.core.repo().unwrap();
        let m = record::parse(&r.record(KIND, &adhoc, None, Some("personal")).unwrap()).unwrap();
        assert_eq!(m.recordings[0].state, PartState::Transcribing);
        assert_eq!(m.recordings[0].end, Some(at + 900));
        assert_eq!(m.end, rfc3339(at + 900));
        let m = record::parse(&r.record(KIND, "m-rec", Some(ACCT), None).unwrap()).unwrap();
        assert_eq!(m.recordings[0].state, PartState::Failed);
        assert_eq!(m.recordings[0].end, Some(at + 300));
        drop(r);
        // Once.
        assert_eq!(e.core.close_left_parts().unwrap(), 0);
    }

    /// An arm written 20 minutes before its meeting gets the meeting's times from Core, though the
    /// meetings a call may be (`events_now`) don't include it yet.
    #[test]
    fn an_arm_gets_its_meetings_times_from_core() {
        use crate::recording::{Recorder, RecorderSink, RecorderState};
        let e = env();
        put(
            &e.core,
            event("m-arm", "Weekly sync", START, END, json!({})),
        );
        let (start, end) = (graph::timestamp(START), graph::timestamp(END));
        let now = start - 20 * 60;
        assert!(e.core.events_now(start).iter().any(|r| r.id == "m-arm"));
        assert!(!e.core.events_now(now).iter().any(|r| r.id == "m-arm"));
        assert_eq!(e.core.meeting_times("m-arm"), Some((start, end)));
        assert_eq!(e.core.meeting_times("m-none"), None);
        // The feature on, as a plugin turns it.
        *e.core.recorder.active.lock().unwrap() = Some((0, true));
        let rec = Recorder::with_clock(e.core.clone(), Box::new(move || now * 1000));
        rec.join_record("m-arm".into()).unwrap();
        let RecorderState::Armed(arm) = rec.state() else {
            panic!("armed: {:?}", rec.state())
        };
        assert_eq!((arm.start, arm.end, arm.at), (Some(start), Some(end), now));
    }

    /// `meeting-recordings.json`: an ad-hoc call's meeting and a calendar meeting, each with a
    /// part recorded (one stopped, one going), then Record now's call recording, as the snapshot
    /// carries them.
    #[test]
    fn contract_fixture_meeting_recordings() {
        let e = env();
        put(
            &e.core,
            event("m-rec", "Weekly sync", START, END, json!({})),
        );
        let at = graph::timestamp(START);
        let adhoc = e
            .core
            .ensure_adhoc_meeting(
                "2026-11-04_140000",
                Some("Call with Anna Koval"),
                &["Anna Koval".to_string()],
                at,
                TEAMS_CALL,
                ArmBy::Record,
            )
            .unwrap();
        e.core
            .recording_part_started(&adhoc, "2026-11-04_140000", at)
            .unwrap();
        e.core
            .recording_part_stopped(&adhoc, "2026-11-04_140000", at + 1200, StopReason::User)
            .unwrap();
        assert_eq!(
            e.core
                .recording_part_started("m-rec", "2026-11-04_140500", at + 300)
                .unwrap(),
            "Weekly sync"
        );
        let any = e
            .core
            .ensure_adhoc_meeting(
                "2026-11-04_160000",
                None,
                &[],
                at + 7200,
                "Zoom call",
                ArmBy::Any,
            )
            .unwrap();
        e.core
            .recording_part_started(&any, "2026-11-04_160000", at + 7200)
            .unwrap();
        let r = e.core.repo().unwrap();
        let records: Vec<Value> = [
            r.record(KIND, &adhoc, None, Some("personal")).unwrap(),
            r.record(KIND, "m-rec", Some(ACCT), None).unwrap(),
            r.record(KIND, &any, None, Some("personal")).unwrap(),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, rec)| {
            let mut v = serde_json::to_value(&rec).unwrap();
            v["revision"] = format!("rev-{i}").into();
            v["updatedAt"] = 1_795_000_500.into();
            v
        })
        .collect();
        let m = record::parse(&r.record(KIND, "m-rec", Some(ACCT), None).unwrap()).unwrap();
        assert_eq!(m.recordings[0].state, PartState::Recording);
        crate::plugins::testkit::contract_fixture("meeting-recordings.json", &json!(records));
    }
}
