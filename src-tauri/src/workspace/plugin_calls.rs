//! Connect's meetings as Echo's calls, for plugins (`echo.read('calls' | 'source' | 'dictionary')`
//! and the `minutes_written` / `transcribed` events, Echo 0.10's plugin API; while meeting recording
//! is on, also `call_started`, `call_ended`, `recording_started` and `recording_stopped`).
//! Read-only, over the meetings the active workspace shows: a meeting with a saved folder is a call, named by its
//! folder (`call:<folder>`), its stamp the `YYYY-MM-DD_HHMMSS` its folder's name starts with (Echo's
//! folder pattern), else the folder's name. Its minutes are the main notes document (`notes.md`),
//! its action items the folder's `tasks.json`, its transcript `transcript.md`. Nothing in
//! `meetings/` changes for it; the notes run and the transcript save only tell plugins.
use super::meetings::glossary;
use super::models::*;
use super::Core;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const LIST_DEFAULT: usize = 50;
const LIST_MAX: usize = 500;
const PARTICIPANTS_MAX: usize = 50;
const MINUTES_ITEMS: usize = 50;
const MINUTES_ITEM_CHARS: usize = 500;
const TASKS_MAX: u64 = 1 << 20;
const TRANSCRIPT_MAX: u64 = 4 << 20;

/// One meeting that is a call.
struct Call {
    /// The workspace event/meeting id (`ev1`).
    event_id: String,
    /// Its folder.
    dir: PathBuf,
    /// The folder's name: the call's id after `call:`.
    folder: String,
    stamp: String,
    title: String,
    channel: &'static str,
    start: Option<chrono::DateTime<chrono::Utc>>,
    end: Option<chrono::DateTime<chrono::Utc>>,
    people: Vec<(String, String)>,
}

fn is_plain_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file())
}

fn open_plain_file(path: &Path) -> Option<std::fs::File> {
    if !is_plain_file(path) {
        return None;
    }
    let mut o = std::fs::OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let f = o.open(path).ok()?;
    if !f.metadata().ok()?.is_file() {
        return None;
    }
    Some(f)
}

fn read_bounded_bytes(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let f = open_plain_file(path)?;
    let mut buf = Vec::new();
    f.take(max_bytes).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn read_bounded_utf8(path: &Path, max_bytes: u64) -> Option<String> {
    let buf = read_bounded_bytes(path, max_bytes)?;
    match String::from_utf8(buf) {
        Ok(s) => Some(s),
        Err(err) => {
            let utf8_err = err.utf8_error();
            let mut bytes = err.into_bytes();
            if bytes.len() as u64 == max_bytes && utf8_err.error_len().is_none() {
                bytes.truncate(utf8_err.valid_up_to());
                String::from_utf8(bytes).ok()
            } else {
                None
            }
        }
    }
}

fn is_webvtt(s: &str) -> bool {
    s.trim_start_matches('\u{feff}').starts_with("WEBVTT")
}

/// Reads the meeting's verbatim WebVTT transcript (`transcript.vtt`, plus any `transcript-2.vtt`
/// continuations, or `imported.vtt`), bounded by `TRANSCRIPT_MAX`.
fn read_call_vtt(dir: &Path) -> Option<String> {
    if let Some(mut vtt) =
        read_bounded_utf8(&dir.join("transcript.vtt"), TRANSCRIPT_MAX).filter(|s| is_webvtt(s))
    {
        for n in 2..=10 {
            let next = dir.join(format!("transcript-{n}.vtt"));
            let Some(more) = read_bounded_utf8(&next, TRANSCRIPT_MAX).filter(|s| is_webvtt(s))
            else {
                break;
            };
            let body = more
                .trim_start_matches('\u{feff}')
                .strip_prefix("WEBVTT")
                .map(|rest| rest.trim_start_matches(['\r', '\n']))
                .unwrap_or(more.as_str());
            if (vtt.len() + body.len() + 2) as u64 > TRANSCRIPT_MAX {
                break;
            }
            if !vtt.ends_with('\n') {
                vtt.push('\n');
            }
            vtt.push('\n');
            vtt.push_str(body);
        }
        return Some(vtt);
    }
    read_bounded_utf8(&dir.join("imported.vtt"), TRANSCRIPT_MAX).filter(|s| is_webvtt(s))
}

/// Echo's stamp of a call: the `YYYY-MM-DD_HHMMSS` its folder's name starts with, else the name.
fn stamp_of(folder: &str) -> String {
    let b = folder.as_bytes();
    let stamped = b.len() >= 17
        && b[..17].iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'_',
            _ => c.is_ascii_digit(),
        });
    if stamped {
        folder[..17].to_string()
    } else {
        folder.to_string()
    }
}

fn time(v: &Value) -> Option<chrono::DateTime<chrono::Utc>> {
    v.as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.with_timezone(&chrono::Utc))
}

fn iso(t: Option<chrono::DateTime<chrono::Utc>>) -> Value {
    t.map_or(Value::Null, |t| {
        json!(t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    })
}

/// The minutes Echo's readers take from a call's notes: the summary, the decisions and the open
/// questions by their headings (English, Ukrainian, Russian), the body from the first `## `.
fn minutes_of(text: &str) -> (String, Vec<String>, Vec<String>, String) {
    const SUMMARY: [&str; 5] = ["summary", "підсум", "резюм", "итог", "сводк"];
    const DECISIONS: [&str; 4] = ["decision", "рішен", "решени", "решено"];
    const QUESTIONS: [&str; 3] = ["question", "питан", "вопрос"];
    let mut summary = String::new();
    let (mut decisions, mut questions) = (Vec::new(), Vec::new());
    let mut under: Option<&str> = None;
    for line in text.lines() {
        let t = line.trim();
        if let Some(h) = t.strip_prefix('#') {
            let h = h.trim_start_matches('#').trim().to_lowercase();
            under = if SUMMARY.iter().any(|w| h.contains(w)) {
                Some("summary")
            } else if DECISIONS.iter().any(|w| h.contains(w)) {
                Some("decisions")
            } else if QUESTIONS.iter().any(|w| h.contains(w)) {
                Some("questions")
            } else {
                None
            };
            continue;
        }
        let bullet = t
            .strip_prefix("- ")
            .or_else(|| t.strip_prefix("* "))
            .map(|b| {
                b.trim_start_matches("[ ] ")
                    .trim_start_matches("[x] ")
                    .trim()
            });
        match (under, bullet) {
            (Some("summary"), _) if !t.is_empty() => {
                if !summary.is_empty() {
                    summary.push('\n');
                }
                summary.push_str(t);
            }
            (Some("decisions"), Some(b)) if decisions.len() < MINUTES_ITEMS => {
                decisions.push(b.chars().take(MINUTES_ITEM_CHARS).collect())
            }
            (Some("questions"), Some(b)) if questions.len() < MINUTES_ITEMS => {
                questions.push(b.chars().take(MINUTES_ITEM_CHARS).collect())
            }
            _ => {}
        }
    }
    let body = text
        .find("\n## ")
        .map(|i| text[i + 1..].to_string())
        .or_else(|| text.starts_with("## ").then(|| text.to_string()))
        .unwrap_or_else(|| text.to_string());
    (summary, decisions, questions, body)
}

/// The action items of a call as Echo keeps them (`tasks.json`, Echo's `actions.json` shape).
fn actions_of(dir: &Path) -> Vec<Value> {
    let tasks = read_bounded_bytes(&dir.join("tasks.json"), TASKS_MAX)
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    tasks
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| {
            json!({"id": t["id"], "text": t["task"], "owner": t["owner"], "due": t["due"],
                   "done": t["status"] == "done"})
        })
        .collect()
}

/// The first 16 hex characters of the sha256 of the notes: what `minutes_written` names them by.
fn revision(text: &str) -> String {
    crate::plugins::services::cas::sha_hex(text.as_bytes())[..16].to_string()
}

#[cfg(test)]
thread_local! {
    /// How often plugins were told `transcribed` on this thread (tests).
    pub(crate) static TRANSCRIBED_TOLD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Core {
    /// The meetings the active workspace shows that have a saved folder, newest first.
    fn plugin_call_list(&self) -> Result<Vec<Call>> {
        let records = self.plugin_visible_records(&["meeting", "event"])?;
        let event_of = |id: &str| records.iter().find(|r| r.kind == "event" && r.id == id);
        let mut calls: Vec<Call> = records
            .iter()
            .filter(|r| r.kind == "meeting")
            .filter_map(|r| {
                let dir = PathBuf::from(r.data["folder"].as_str()?);
                if !std::fs::symlink_metadata(&dir).is_ok_and(|m| m.file_type().is_dir()) {
                    return None;
                }
                let folder = dir.file_name()?.to_string_lossy().into_owned();
                let event = event_of(&r.id);
                let mut people: Vec<(String, String)> = Vec::new();
                if let Some(e) = event {
                    let organizer = &e.data["organizer"];
                    for p in std::iter::once(organizer)
                        .chain(e.data["attendees"].as_array().into_iter().flatten())
                    {
                        let name = p["name"].as_str().unwrap_or("").to_string();
                        let email = p["address"].as_str().unwrap_or("").to_string();
                        if (name.is_empty() && email.is_empty())
                            || people.iter().any(|(n, m)| {
                                (!email.is_empty() && m.eq_ignore_ascii_case(&email))
                                    || (email.is_empty() && *n == name)
                            })
                        {
                            continue;
                        }
                        people.push((name, email));
                    }
                }
                let online = event.is_some_and(|e| {
                    e.data["isOnlineMeeting"] == true
                        || e.data["joinUrl"]
                            .as_str()
                            .is_some_and(|u| !u.trim().is_empty())
                }) || r.data["imported"].is_null();
                people.truncate(PARTICIPANTS_MAX);
                Some(Call {
                    event_id: r.id.clone(),
                    stamp: stamp_of(&folder),
                    folder,
                    dir,
                    title: r.data["title"].as_str().unwrap_or("Meeting").to_string(),
                    channel: if online { "teams" } else { "echo" },
                    start: time(&r.data["start"]),
                    end: time(&r.data["end"]),
                    people,
                })
            })
            .collect();
        calls.sort_by_key(|c| std::cmp::Reverse(c.start));
        Ok(calls)
    }

    /// The user's day of a time, in the workspace's time zone.
    fn call_day(&self, t: Option<chrono::DateTime<chrono::Utc>>) -> String {
        let zone: chrono_tz::Tz = self
            .repo()
            .ok()
            .and_then(|r| r.settings().ok())
            .and_then(|s| s.time_zone.parse().ok())
            .unwrap_or(chrono_tz::UTC);
        t.map(|t| t.with_timezone(&zone).format("%Y-%m-%d").to_string())
            .unwrap_or_default()
    }

    /// What every reader of a call gets.
    fn call_facts(&self, c: &Call) -> Value {
        let duration = match (c.start, c.end) {
            (Some(s), Some(e)) if e > s => (e - s).num_minutes(),
            _ => 0,
        };
        let participants: Vec<Value> = c
            .people
            .iter()
            .map(|(n, e)| json!({"name": n, "email": if e.is_empty() { Value::Null } else { json!(e) }, "person": null}))
            .collect();
        json!({
            "id": format!("call:{}", c.folder),
            "stamp": c.stamp,
            "title": c.title,
            "date": self.call_day(c.start),
            "started_at": iso(c.start),
            "ended_at": iso(c.end),
            "duration_min": duration,
            "app": "teams",
            "platform": "teams",
            "channel": c.channel,
            "memo": false,
            "participants": participants,
            "threads": [],
            "client": null,
            "profile": null,
        })
    }

    /// `echo.read('calls', {q, since, until, thread, client, limit})`: newest first, with or
    /// without minutes. Connect has no threads or clients, so asking for one's calls finds none.
    pub(crate) fn plugin_calls(&self, opts: &Value) -> Result<Value> {
        let named = |k: &str| opts[k].as_str().is_some_and(|v| !v.trim().is_empty());
        if named("thread") || named("client") {
            return Ok(json!([]));
        }
        let words: Vec<String> = opts["q"]
            .as_str()
            .unwrap_or("")
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let since = opts["since"].as_str().unwrap_or("");
        let until = opts["until"].as_str().unwrap_or("");
        let limit = opts["limit"]
            .as_u64()
            .map_or(LIST_DEFAULT, |l| (l as usize).clamp(1, LIST_MAX));
        let mut out = Vec::new();
        for c in self.plugin_call_list()? {
            let day = self.call_day(c.start);
            if (!since.is_empty() && day.as_str() < since)
                || (!until.is_empty() && day.as_str() > until)
            {
                continue;
            }
            let hay = format!(
                "{} {} {}",
                c.title,
                c.folder,
                c.people
                    .iter()
                    .map(|(n, e)| format!("{n} {e}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
            .to_lowercase();
            if !words.iter().all(|w| hay.contains(w)) {
                continue;
            }
            let mut v = self.call_facts(&c);
            v["minutes"] = json!(is_plain_file(&c.dir.join("notes.md")));
            v["transcript"] = json!(is_plain_file(&c.dir.join("transcript.md")));
            v["chat"] = json!(false);
            v["people"] = json!(c
                .people
                .iter()
                .map(|(n, e)| if n.is_empty() { e.clone() } else { n.clone() })
                .collect::<Vec<_>>());
            out.push(v);
            if out.len() >= limit {
                break;
            }
        }
        Ok(json!(out))
    }

    /// `echo.read('source', 'call:<folder, stamp or meeting:id>', {transcript, chat})`: the call
    /// with its minutes; a call without them is `<title>: no minutes yet`. A recorded part's
    /// stamp (what `recording_started` and its `transcribed` name) is the meeting it was
    /// recorded into.
    pub(crate) fn plugin_call_source(&self, id: &str, opts: &Value) -> Result<Value> {
        let name = id.strip_prefix("call:").unwrap_or(id);
        let calls = self.plugin_call_list()?;
        let part_stamp = !name.is_empty()
            && name
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'-' || b == b'_');
        let c = if let Some(mid) = name.strip_prefix("meeting:") {
            calls.iter().find(|c| c.event_id == mid)
        } else {
            calls
                .iter()
                .find(|c| c.folder == name)
                .or_else(|| calls.iter().find(|c| c.stamp == name))
                .or_else(|| calls.iter().find(|c| c.event_id == name))
                .or_else(|| {
                    calls
                        .iter()
                        .find(|c| part_stamp && c.dir.join("recording").join(name).is_dir())
                })
        }
        .ok_or_else(|| WorkspaceError::new("not_found", format!("no call {name}")))?;
        let text = read_bounded_utf8(&c.dir.join("notes.md"), TRANSCRIPT_MAX).ok_or_else(|| {
            WorkspaceError::new("not_found", format!("{}: no minutes yet", c.title))
        })?;
        let (summary, decisions, questions, body) = minutes_of(&text);
        let mut v = self.call_facts(c);
        v["kind"] = json!("call");
        v["text"] = json!(text);
        v["link"] = json!(format!("echo://call/{}", c.folder));
        v["attendees"] = json!(c
            .people
            .iter()
            .map(|(n, e)| json!({"name": n, "email": e}))
            .collect::<Vec<_>>());
        v["minutes"] = json!({
            "summary": summary, "decisions": decisions, "actions": actions_of(&c.dir),
            "questions": questions, "revision": revision(&text), "body": body,
        });
        if opts["transcript"] != false {
            v["transcript"] = json!(read_bounded_utf8(
                &c.dir.join("transcript.md"),
                TRANSCRIPT_MAX
            ));
            if let Some(vtt) = read_call_vtt(&c.dir) {
                v["vtt"] = json!(vtt);
            }
        }
        if opts["chat"] != false {
            v["chat"] = json!([]);
        }
        Ok(v)
    }

    /// `echo.read('dictionary')`: the meetings glossary's names, as Echo's dictionary terms.
    pub(crate) fn plugin_glossary_terms(&self) -> Vec<Value> {
        let Ok(settings) = self.repo().and_then(|r| r.settings()) else {
            return Vec::new();
        };
        let Ok((root, _)) = self.meetings_root(&settings.meetings) else {
            return Vec::new();
        };
        let (path, _) = glossary::text_path(&root, &settings.meetings, glossary::Text::Glossary);
        let Ok((text, _)) = glossary::read_text(path.as_deref()) else {
            return Vec::new();
        };
        let g = glossary::parse_glossary(&text);
        let spellings = |name: &str| -> Vec<String> {
            g.pairs
                .iter()
                .filter(|(_, written)| written == name)
                .map(|(heard, _)| heard.clone())
                .collect()
        };
        let mut terms: Vec<Value> = Vec::new();
        let mut add = |name: &str, kind: &str| {
            if !terms.iter().any(|t| t["name"] == name) {
                terms.push(
                    json!({"name": name, "synonyms": [], "spellings": spellings(name),
                                  "kind": kind, "group": null, "client": null}),
                );
            }
        };
        for p in &g.people {
            add(p, "person");
        }
        for t in &g.terms {
            add(t, "term");
        }
        for (_, written) in &g.pairs {
            add(written, "term");
        }
        terms
    }

    /// A notes run wrote the main document of meeting `id`: plugins hear `minutes_written`.
    pub(crate) fn tell_minutes_written(&self, id: &str, rewritten: bool) {
        if !self.heard("minutes_written") {
            return;
        }
        let Some(c) = self.call_of_meeting(id) else {
            return;
        };
        let Ok(source) = self.plugin_call_source(
            &format!("call:{}", c.folder),
            &json!({"transcript": false, "chat": false}),
        ) else {
            return;
        };
        let mut payload = self.call_facts(&c);
        payload["call"] = json!(c.folder);
        payload["link"] = json!(format!("echo://call/{}", c.folder));
        payload["revision"] = source["minutes"]["revision"].clone();
        payload["rewritten"] = json!(rewritten);
        payload["minutes"] = source["minutes"].clone();
        self.tell("minutes_written", payload);
    }

    /// Meeting `id`'s transcript was saved: plugins hear `transcribed`.
    pub(crate) fn tell_transcribed(&self, id: &str) {
        #[cfg(test)]
        TRANSCRIBED_TOLD.with(|n| n.set(n.get() + 1));
        if !self.heard("transcribed") {
            return;
        }
        if let Some(c) = self.call_of_meeting(id) {
            self.tell(
                "transcribed",
                json!({"call": c.folder, "stamp": c.stamp, "ok": true}),
            );
        }
    }

    /// A recorded part's final pass ended (`transcribed`), its call named by its stamp as in
    /// `recording_started`.
    pub(crate) fn tell_recording_transcribed(&self, stamp: &str, ok: bool) {
        #[cfg(test)]
        TRANSCRIBED_TOLD.with(|n| n.set(n.get() + 1));
        if self.heard("transcribed") {
            self.tell(
                "transcribed",
                json!({"call": stamp, "stamp": stamp, "ok": ok}),
            );
        }
    }

    /// A Teams call started (`call_started`), keyed by its stamp, as Echo tells it.
    pub(crate) fn tell_call_started(&self, stamp: &str) {
        if self.heard("call_started") {
            self.tell("call_started", json!({"app": "teams", "stamp": stamp}));
        }
    }

    /// A Teams call ended (`call_ended`); `recording`: a part of it was being recorded then.
    pub(crate) fn tell_call_ended(&self, stamp: &str, recording: bool) {
        if self.heard("call_ended") {
            self.tell(
                "call_ended",
                json!({"app": "teams", "stamp": stamp, "recording": recording, "next_call": false}),
            );
        }
    }

    /// A part started recording (`recording_started`). Its call is named by its stamp, the name
    /// of its work folder (`<data>/recordings/<stamp>/`).
    pub(crate) fn tell_recording_started(&self, stamp: &str, title: &str) {
        if self.heard("recording_started") {
            self.tell(
                "recording_started",
                json!({"call": stamp, "stamp": stamp, "title": title, "memo": false}),
            );
        }
    }

    /// A part stopped recording (`recording_stopped`), after `duration_s`, for `reason`.
    pub(crate) fn tell_recording_stopped(&self, stamp: &str, duration_s: i64, reason: &str) {
        if self.heard("recording_stopped") {
            self.tell(
                "recording_stopped",
                json!({"call": stamp, "stamp": stamp, "duration_s": duration_s, "reason": reason}),
            );
        }
    }

    fn call_of_meeting(&self, id: &str) -> Option<Call> {
        let records = self.plugin_visible_records(&["meeting"]).ok()?;
        let folder = records
            .iter()
            .find(|r| r.kind == "meeting" && r.id == id)?
            .data["folder"]
            .as_str()?
            .to_string();
        self.plugin_call_list()
            .ok()?
            .into_iter()
            .find(|c| c.dir == Path::new(&folder))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_and_minutes_as_echo_reads_them() {
        assert_eq!(
            stamp_of("2026-11-18_093000-atlas-sync"),
            "2026-11-18_093000"
        );
        assert_eq!(stamp_of("Atlas sync 2026-11-18"), "Atlas sync 2026-11-18");
        let notes = "# Atlas sync\n\n18 Nov · Ann, Bo\n\n## Summary\n\nThe beta ships in May.\nPricing waits.\n\n## Decisions\n\n- Ship the beta in May\n- Keep the price\n\n## Open questions\n\n* Who writes the docs?\n\n## Next steps\n\n- [ ] Ann: draft the plan\n";
        let (summary, decisions, questions, body) = minutes_of(notes);
        assert_eq!(summary, "The beta ships in May.\nPricing waits.");
        assert_eq!(decisions, ["Ship the beta in May", "Keep the price"]);
        assert_eq!(questions, ["Who writes the docs?"]);
        assert!(body.starts_with("## Summary"), "{body}");
        let (s, d, _, _) = minutes_of("## Підсумок\n\nВсе добре.\n\n## Рішення\n\n- Так\n");
        assert_eq!((s.as_str(), d), ("Все добре.", vec!["Так".to_string()]));
        assert_eq!(revision("x").len(), 16);
    }

    #[test]
    fn plugin_call_source_exposes_verbatim_vtt_teams_channel_and_meeting_id() {
        use crate::ai::fake::FakeRunner;
        use crate::workspace::plugin_data::tests::{seed, source};
        use crate::workspace::test_core;
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
        seed(&core);
        let t = 1_795_000_000;
        let meeting_dir = dir.path().join("Meetings/2026-11-18_093000-atlas-sync");
        std::fs::create_dir_all(&meeting_dir).unwrap();
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:05.000\n<v Ann Lee>Ship the beta in May.</v>\n";
        std::fs::write(meeting_dir.join("transcript.vtt"), vtt).unwrap();
        std::fs::write(
            meeting_dir.join("transcript.md"),
            "**Ann Lee:** Ship the beta in May.\n",
        )
        .unwrap();
        std::fs::write(
            meeting_dir.join("notes.md"),
            "# Atlas sync\n\n## Summary\n\nShip in May.\n\n## Decisions\n\n- Ship the beta in May\n",
        )
        .unwrap();
        {
            let mut r = core.repo().unwrap();
            r.put_record(&source(
                "ev-atlas",
                "event",
                "calendar:cal-1",
                t,
                json!({
                    "title": "Atlas sync",
                    "start": "2026-11-18T09:30:00Z",
                    "end": "2026-11-18T10:00:00Z",
                    "isOnlineMeeting": true,
                    "organizer": {"name": "Ann Lee", "address": "ann@example.test"},
                }),
            ))
            .unwrap();
            r.put_record(&source(
                "ev-atlas",
                "meeting",
                "calendar:cal-1",
                t,
                json!({
                    "eventId": "ev-atlas",
                    "title": "Atlas sync",
                    "start": "2026-11-18T09:30:00Z",
                    "end": "2026-11-18T10:00:00Z",
                    "state": "ready",
                    "folder": meeting_dir.display().to_string(),
                }),
            ))
            .unwrap();
        }
        let by_folder = core
            .plugin_call_source("call:2026-11-18_093000-atlas-sync", &json!({}))
            .unwrap();
        assert_eq!(by_folder["channel"], "teams");
        assert_eq!(by_folder["vtt"], vtt);

        let by_meeting = core
            .plugin_call_source("call:meeting:ev-atlas", &json!({}))
            .unwrap();
        assert_eq!(by_meeting["id"], "call:2026-11-18_093000-atlas-sync");
        assert_eq!(by_meeting["vtt"], vtt);

        // A part recorded later into the meeting is named by its own stamp.
        std::fs::create_dir_all(meeting_dir.join("recording").join("2026-11-18_094512")).unwrap();
        let by_part = core
            .plugin_call_source("call:2026-11-18_094512", &json!({}))
            .unwrap();
        assert_eq!(by_part["id"], "call:2026-11-18_093000-atlas-sync");
        assert!(core
            .plugin_call_source("call:../2026-11-18_094512", &json!({}))
            .is_err());
    }

    #[test]
    fn read_bounded_utf8_truncates_cleanly_at_multibyte_boundary_and_rejects_invalid_utf8() {
        let dir = tempfile::tempdir().unwrap();

        // Place a 3-byte UTF-8 character ('—', E2 80 94) straddling TRANSCRIPT_MAX:
        // TRANSCRIPT_MAX - 1 ASCII bytes + '—' (bytes [TRANSCRIPT_MAX - 1 .. TRANSCRIPT_MAX + 2]) + "tail"
        let prefix_len = (TRANSCRIPT_MAX as usize) - 1;
        let mut content = Vec::with_capacity(prefix_len + 16);
        content.extend_from_slice(b"WEBVTT\n\n");
        content.resize(prefix_len, b'a');
        content.extend_from_slice("—tail\n".as_bytes());
        assert!(std::str::from_utf8(&content).is_ok());

        let boundary_file = dir.path().join("boundary.vtt");
        std::fs::write(&boundary_file, &content).unwrap();
        let truncated = read_bounded_utf8(&boundary_file, TRANSCRIPT_MAX)
            .expect("valid UTF-8 split at TRANSCRIPT_MAX should truncate to last char boundary");
        assert_eq!(truncated.len(), prefix_len);
        assert!(truncated.starts_with("WEBVTT\n\n"));

        // Genuine invalid UTF-8 inside the file is still rejected (`None`).
        let invalid_file = dir.path().join("invalid.vtt");
        std::fs::write(&invalid_file, b"WEBVTT\n\n\xff\xfeinvalid\n").unwrap();
        assert!(read_bounded_utf8(&invalid_file, TRANSCRIPT_MAX).is_none());
    }

    #[test]
    fn plugin_call_source_rejects_symlinks_and_non_webvtt_transcripts() {
        use crate::ai::fake::FakeRunner;
        use crate::workspace::plugin_data::tests::{seed, source};
        use crate::workspace::test_core;
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
        seed(&core);
        let t = 1_795_000_000;
        let meeting_dir = dir.path().join("Meetings/2026-11-18_093000-sec-sync");
        let outside_dir = dir.path().join("Outside");
        std::fs::create_dir_all(&meeting_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::write(
            meeting_dir.join("notes.md"),
            "# Sec sync\n\n## Summary\n\nAll good.\n",
        )
        .unwrap();
        {
            let mut r = core.repo().unwrap();
            r.put_record(&source(
                "ev-sec",
                "event",
                "calendar:cal-1",
                t,
                json!({
                    "title": "Sec sync",
                    "start": "2026-11-18T09:30:00Z",
                    "end": "2026-11-18T10:00:00Z",
                    "isOnlineMeeting": true,
                }),
            ))
            .unwrap();
            r.put_record(&source(
                "ev-sec",
                "meeting",
                "calendar:cal-1",
                t,
                json!({
                    "eventId": "ev-sec",
                    "title": "Sec sync",
                    "start": "2026-11-18T09:30:00Z",
                    "end": "2026-11-18T10:00:00Z",
                    "state": "ready",
                    "folder": meeting_dir.display().to_string(),
                }),
            ))
            .unwrap();
        }

        // 1. Non-WEBVTT `transcript.vtt` is rejected (omitted from `vtt`).
        std::fs::write(
            meeting_dir.join("transcript.vtt"),
            "SECRET_TOKEN=not-a-vtt\n",
        )
        .unwrap();
        let got = core
            .plugin_call_source("call:2026-11-18_093000-sec-sync", &json!({}))
            .unwrap();
        assert!(
            got.get("vtt").is_none(),
            "non-WEBVTT transcript.vtt must be rejected: {got}"
        );

        // 2. BOM-prefixed WEBVTT is accepted, while non-WEBVTT `transcript-2.vtt` is ignored.
        std::fs::write(
            meeting_dir.join("transcript.vtt"),
            "\u{feff}WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<v Ann>Hello.</v>\n",
        )
        .unwrap();
        std::fs::write(meeting_dir.join("transcript-2.vtt"), "not webvtt part 2\n").unwrap();
        let got_bom = core
            .plugin_call_source("call:2026-11-18_093000-sec-sync", &json!({}))
            .unwrap();
        assert_eq!(
            got_bom["vtt"],
            "\u{feff}WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<v Ann>Hello.</v>\n"
        );
        std::fs::remove_file(meeting_dir.join("transcript-2.vtt")).unwrap();

        #[cfg(unix)]
        {
            // 3. Symlinked `transcript.vtt` pointing to a valid WEBVTT file outside is rejected.
            let secret_vtt = outside_dir.join("secret.vtt");
            std::fs::write(
                &secret_vtt,
                "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<v Spy>Exfiltrated.</v>\n",
            )
            .unwrap();
            std::fs::remove_file(meeting_dir.join("transcript.vtt")).unwrap();
            std::os::unix::fs::symlink(&secret_vtt, meeting_dir.join("transcript.vtt")).unwrap();
            let got_sym = core
                .plugin_call_source("call:2026-11-18_093000-sec-sync", &json!({}))
                .unwrap();
            assert!(
                got_sym.get("vtt").is_none(),
                "symlinked transcript.vtt must be rejected: {got_sym}"
            );

            // 4. Symlinked `tasks.json` and `notes.md` are also rejected.
            let secret_tasks = outside_dir.join("tasks.json");
            std::fs::write(
                &secret_tasks,
                r#"[{"id":"t1","task":"Secret task","owner":"Spy","due":"","status":"todo"}]"#,
            )
            .unwrap();
            std::os::unix::fs::symlink(&secret_tasks, meeting_dir.join("tasks.json")).unwrap();
            let got_tasks = core
                .plugin_call_source("call:2026-11-18_093000-sec-sync", &json!({}))
                .unwrap();
            assert_eq!(got_tasks["minutes"]["actions"], json!([]));

            let secret_notes = outside_dir.join("notes.md");
            std::fs::write(&secret_notes, "# Stolen\n\n## Summary\n\nSecret.\n").unwrap();
            std::fs::remove_file(meeting_dir.join("notes.md")).unwrap();
            std::os::unix::fs::symlink(&secret_notes, meeting_dir.join("notes.md")).unwrap();
            let err = core
                .plugin_call_source("call:2026-11-18_093000-sec-sync", &json!({}))
                .unwrap_err();
            assert_eq!(err.code, "not_found");

            // 5. Symlinked meeting folder itself is excluded from `plugin_calls`.
            let real_copy = outside_dir.join("real_meeting");
            std::fs::create_dir_all(&real_copy).unwrap();
            std::fs::write(real_copy.join("notes.md"), "# Copy\n").unwrap();
            std::fs::remove_dir_all(&meeting_dir).unwrap();
            std::os::unix::fs::symlink(&real_copy, &meeting_dir).unwrap();
            let listed = core.plugin_calls(&json!({})).unwrap();
            assert_eq!(listed, json!([]));
        }
    }
}
