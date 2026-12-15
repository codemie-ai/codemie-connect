//! The notes operations a person starts: Make notes (`meeting_notes`), the meeting's own
//! template and automatic notes (`meeting_set`), and the documents (`meeting_doc`).
use super::docs;
use super::folder;
use super::folder_files::meta_json;
use super::model::*;
use super::notes::WISHES_MAX;
use super::notes_job::{folder_name, steps_for};
use super::record::*;
use super::rules::{self, Rule};
use super::sources::{self, Source};
use super::templates::{self, Template};
use crate::ai::stream::{AiError, ErrorClass};
use crate::recording::{capture, finish};
use crate::workspace::{ai::chosen_profile, graph, models::*, new_job, Core};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// The most parts one "Delete recordings…" names.
const DELETE_MAX: usize = 50;

/// `true`/`false` from an optional field (missing is `default`).
fn flag(data: &Value, key: &str, default: bool, message: &str) -> Result<bool> {
    match data.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v.as_bool().ok_or_else(|| invalid(message)),
    }
}

impl Core {
    /// `meeting_notes`, `meeting_set`, `meeting_doc`. Like every writer of meeting records,
    /// they take the meeting lock before the repository.
    pub(in crate::workspace) fn notes_op(&self, req: &Request) -> Result<Value> {
        if matches!(req.op, Operation::MeetingRecordingDelete) {
            // Plugins hear the transcript written again once the meeting lock is let go.
            let (out, rewritten) = {
                let _w = self.meeting_lock();
                self.meeting_recording_delete(req)?
            };
            if let Some(id) = rewritten {
                self.tell_transcribed(&id);
            }
            return Ok(out);
        }
        let _w = self.meeting_lock();
        match req.op {
            Operation::MeetingNotes => self.queue_notes(req),
            Operation::MeetingSet => self.meeting_set(req),
            Operation::MeetingDoc => self.meeting_doc(req),
            Operation::MeetingVoiceName => self.meeting_voice_name(req),
            Operation::MeetingRecordingRetry => self.meeting_recording_retry(req),
            _ => Err(invalid("Unsupported operation.")),
        }
    }

    /// `meeting_notes {meetingId, templateId, wishes?, findTasks?, remember?}`: queues notes
    /// with one template; while a run of the same template for the meeting is waiting or
    /// running, that job is returned. A meeting whose transcript is still in Teams has it saved
    /// first. `remember` makes the meeting's title a rule (first in the list) for the template.
    fn queue_notes(&self, req: &Request) -> Result<Value> {
        let t = self.target(req)?;
        let template_id = required(&req.data, "templateId", 200)?;
        let wishes = match &req.data["wishes"] {
            Value::Null => String::new(),
            v => v
                .as_str()
                .map(str::trim)
                .filter(|w| w.chars().count() <= WISHES_MAX && !w.contains('\0'))
                .ok_or_else(|| invalid("Keep what to focus on to 1,000 characters."))?
                .to_string(),
        };
        let find_tasks = flag(
            &req.data,
            "findTasks",
            true,
            "Choose whether to find tasks.",
        )?;
        let remember = flag(
            &req.data,
            "remember",
            false,
            "Choose whether to remember it.",
        )?;
        // One of Make notes for all: claimed after the person's own Claude requests.
        let batch = flag(
            &req.data,
            "batch",
            false,
            "Choose whether it is one of many.",
        )?;
        let knowledge_vault = req
            .data
            .get("knowledgeVault")
            .map(|v| valid_knowledge_vault(v, "knowledgeVault", "Choose a Knowledge vault."))
            .transpose()?
            .flatten();
        let knowledge_transcript_mode = req
            .data
            .get("knowledgeTranscriptMode")
            .or_else(|| req.data.get("knowledgeTranscript"))
            .map(|v| {
                valid_knowledge_transcript_mode(
                    v,
                    "knowledgeTranscriptMode",
                    "Choose how transcripts are saved to Knowledge.",
                )
            })
            .transpose()?
            .flatten();
        let knowledge_compile_topics = match req.data.get("knowledgeCompileTopics") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_bool()
                    .ok_or_else(|| invalid("Choose whether to compile topic pages."))?,
            ),
        };
        let event = t.event.as_ref();
        let m = match t.meeting.clone() {
            Some(m) => m,
            None => from_event(event.ok_or_else(not_found)?),
        };
        let in_teams = m.state == MeetingState::Available
            && m.external.as_deref().is_some_and(|e| !e.is_empty())
            && !m.transcript_ids.is_empty();
        let recorded = sources::has_ready(&m);
        if !saved(m.state) && !in_teams && !recorded {
            return Err(no_transcript());
        }
        // With Meeting Recorder off, notes read Teams' transcript only (the job's rule).
        if sources::only_recorded(&m) && !self.feature_active("recording") {
            return Err(notes_need_recorder());
        }
        let source = match req.data.get("source") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                v.as_str()
                    .and_then(Source::parse)
                    .ok_or_else(|| invalid("Choose Teams, your recording or Best of both."))?,
            ),
        };
        if (saved(m.state) || recorded)
            && !m
                .folder
                .as_deref()
                .map(PathBuf::from)
                .is_some_and(|d| d.is_dir())
        {
            return Err(folder_missing());
        }
        if in_teams && !saved(m.state) && !recorded && !graph::transcripts_permitted(&t.c) {
            return Err(transcripts_off());
        }
        let mut r = self.repo()?;
        let settings = r.settings()?;
        let all = templates::all(&r.local_records(&t.w.id, templates::KIND)?);
        let template = templates::find(&all, template_id)
            .cloned()
            .ok_or_else(|| invalid("Choose a note template."))?;
        if chosen_profile(&settings.ai, Purpose::Meeting).is_none() {
            return Err(AiError::new(ErrorClass::NeedsChoice).into());
        }
        let key = format!("{}:{}", t.id, template.id);
        if let Some(mut running) = r.jobs()?.into_iter().find(|j| {
            j.kind == "meeting_notes"
                && j.workspace_id.as_deref() == Some(&t.w.id)
                && j.payload["notesKey"] == key.as_str()
                && matches!(j.state.as_str(), "queued" | "running")
        }) {
            if knowledge_vault.is_some()
                || knowledge_transcript_mode.is_some()
                || knowledge_compile_topics.is_some()
            {
                if let Some(ref kv) = knowledge_vault {
                    running.payload["knowledgeVault"] = json!(kv);
                }
                if let Some(ref tm) = knowledge_transcript_mode {
                    running.payload["knowledgeTranscriptMode"] = json!(tm);
                }
                if let Some(ct) = knowledge_compile_topics {
                    running.payload["knowledgeCompileTopics"] = json!(ct);
                }
                let _ = r.save_job(&running);
            }
            return Ok(json!({"queued": true, "jobId": running.id}));
        }
        if remember {
            let first = r
                .local_records(&t.w.id, rules::KIND)?
                .iter()
                .filter_map(rules::from_record)
                .map(|rule| rule.order)
                .min()
                .unwrap_or(1);
            let rule = Rule {
                id: format!("{}-rule", req.operation_id.clone().unwrap_or_else(id)),
                field: "title".into(),
                value: m.title.trim().chars().take(rules::VALUE_MAX).collect(),
                template: template.id.clone(),
                auto_notes: false,
                knowledge_vault: knowledge_vault.clone().filter(|v| v != "off"),
                on: true,
                order: first - 1,
            };
            r.put_record(&local_rule(&t.w.id, &rule)?)?;
            if t.meeting.is_some() {
                let (mut current, _, source) = self.current(&r, &t.c, &t.id)?;
                current.template = None;
                store(&mut r, &t.c, &source, &current)?;
            }
        }
        let policy = r.policy(Some(&t.w.id), Some(&t.c.id))?;
        let extract = find_tasks && template.extract_tasks;
        let steps = steps_for(
            in_teams && !saved(m.state),
            &template.name,
            extract,
            folder_name(&m).as_deref(),
        );
        let mut payload = json!({"meetingId": t.id, "title": m.title, "templateId": template.id,
            "notesKey": key, "wishes": wishes, "findTasks": find_tasks, "auto": false,
            "batch": batch, "step": null, "steps": steps});
        if let Some(kv) = knowledge_vault {
            payload["knowledgeVault"] = json!(kv);
        }
        if let Some(tm) = knowledge_transcript_mode {
            payload["knowledgeTranscriptMode"] = json!(tm);
        }
        if let Some(ct) = knowledge_compile_topics {
            payload["knowledgeCompileTopics"] = json!(ct);
        }
        if let Some(source) = source {
            payload["source"] = source.as_str().into();
        }
        let job = new_job(
            "meeting_notes",
            format!(
                "meeting_notes:{}",
                req.operation_id.as_deref().unwrap_or("")
            ),
            Some(t.w.id.clone()),
            Some(t.c.id.clone()),
            now(),
            policy,
            payload,
        );
        r.enqueue(&job)?;
        Ok(json!({"queued": true, "jobId": job.id}))
    }

    /// `meeting_set {meetingId, template?: string|null, auto?: bool|null}`: the template chosen
    /// for this meeting and whether its notes are made as soon as the transcript is saved; a
    /// field left out stays, null takes the choice back.
    fn meeting_set(&self, req: &Request) -> Result<Value> {
        let t = self.target(req)?;
        let mut r = self.repo()?;
        let (mut m, _, source) = self.current(&r, &t.c, &t.id)?;
        if let Some(v) = req.data.get("template") {
            m.template = match v {
                Value::Null => None,
                v => {
                    let all = templates::all(&r.local_records(&t.w.id, templates::KIND)?);
                    let chosen = v
                        .as_str()
                        .and_then(|id| templates::find(&all, id))
                        .ok_or_else(|| invalid("Choose a note template."))?;
                    Some(chosen.id.clone())
                }
            };
        }
        if let Some(v) = req.data.get("auto") {
            m.auto = match v {
                Value::Null => None,
                v => Some(
                    v.as_bool()
                        .ok_or_else(|| invalid("Turn automatic notes on or off."))?,
                ),
            };
        }
        if let Some(v) = req.data.get("knowledgeVault") {
            m.knowledge_vault =
                valid_knowledge_vault(v, "knowledgeVault", "Choose a Knowledge vault.")?;
        }
        if let Some(v) = req.data.get("teamsAfterNotes") {
            // "Not now" on the Teams transcript is here banner.
            if v != false {
                return Err(invalid("The banner can only be dismissed."));
            }
            m.teams_after_notes = false;
        }
        store(&mut r, &t.c, &source, &m)?;
        Ok(json!({"saved": true}))
    }

    /// Recorded meetings' own operations need the recording feature (Meeting Recorder on).
    fn recording_needed(&self) -> Result<()> {
        if self.feature_active("recording") {
            Ok(())
        } else {
            Err(WorkspaceError::new(
                "feature_off",
                "Turn on Meeting Recorder to change recordings.",
            ))
        }
    }

    /// `meeting_voice_name {meetingId, stamp, voice, name}`: "Who's this?" names every line of a
    /// recorded voice in this meeting (`picked by you`); an empty name takes the choice back.
    /// The part's `speakers.json` and `segments.json` and `transcript.md` are written again.
    fn meeting_voice_name(&self, req: &Request) -> Result<Value> {
        self.recording_needed()?;
        let t = self.target(req)?;
        let stamp = required(&req.data, "stamp", 200)?.to_string();
        let voice = req.data["voice"]
            .as_u64()
            .filter(|v| (1..=255).contains(v))
            .ok_or_else(|| invalid("Choose a voice."))?;
        let name = req.data["name"]
            .as_str()
            .map(str::trim)
            .filter(|n| n.chars().count() <= 200 && !n.contains('\0'))
            .ok_or_else(|| invalid("Choose who this is."))?
            .to_string();
        let mut r = self.repo()?;
        let (mut m, event, source) = self.current(&r, &t.c, &t.id)?;
        if !m.recordings.iter().any(|p| p.stamp == stamp) {
            return Err(invalid("That part isn’t recorded in this meeting."));
        }
        let dir = m
            .folder
            .as_deref()
            .map(PathBuf::from)
            .filter(|d| d.is_dir())
            .ok_or_else(folder_missing)?;
        let key = format!("{stamp}:{voice}");
        if name.is_empty() {
            m.voice_names.remove(&key);
        } else {
            m.voice_names.insert(key, name);
        }
        let teams = sources::teams_segments(&dir);
        sources::rename_voices(&dir, &m, &teams);
        let zone = r.settings()?.time_zone;
        let header = super::folder_files::header_lines(&m, event.as_ref(), &zone);
        sources::write_best(&dir, &m, &header);
        store(&mut r, &t.c, &source, &m)?;
        Ok(json!({"saved": true}))
    }

    /// `meeting_recording_retry {meetingId, stamp}`: Retry on a failed part: its error goes (the
    /// work folder's `transcribe.error` too) and the recorder transcribes it again.
    fn meeting_recording_retry(&self, req: &Request) -> Result<Value> {
        self.recording_needed()?;
        let t = self.target(req)?;
        let stamp = required(&req.data, "stamp", 200)?.to_string();
        // The part must be failed. Its error is cleared (and its pass queued) before the record
        // changes, so an error that can't be cleared leaves the part as it was.
        {
            let r = self.repo()?;
            let (m, _, _) = self.current(&r, &t.c, &t.id)?;
            if !m
                .recordings
                .iter()
                .any(|p| p.stamp == stamp && p.state == PartState::Failed)
            {
                return Err(invalid("This part isn’t waiting to be tried again."));
            }
        }
        match self.recorder() {
            // The recorder clears the error and the crash count, and queues the pass (the
            // meeting lock, held by this op, keeps its result from being written first).
            Some(recorder) => recorder.retry(stamp.clone(), t.id.clone())?,
            // No recorder to do it: at least the error doesn't keep the part from being tried
            // again at the next start.
            None => {
                let work = crate::recording::capture::work_dir(&self.paths.data, &stamp);
                match std::fs::remove_file(work.join(crate::recording::capture::TRANSCRIBE_ERROR)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => return Err(invalid("Connect can’t clear this part’s error.")),
                }
            }
        }
        let mut r = self.repo()?;
        let (mut m, _, source) = self.current(&r, &t.c, &t.id)?;
        if let Some(part) = m.recordings.iter_mut().find(|p| p.stamp == stamp) {
            part.state = PartState::Transcribing;
            part.error = None;
        }
        store(&mut r, &t.c, &source, &m)?;
        Ok(json!({"queued": true}))
    }

    /// `meeting_recording_delete {meetingId, stamps}`: "Delete recordings…" removes parts for
    /// good: each one's work folder (audio, live lines, `meta.json`) and its text in the meeting
    /// folder's `recording/<stamp>/`, and the part from the record with the names picked for its
    /// voices; the transcript files are written again without its lines. A part being recorded
    /// or transcribed is refused, and then nothing is removed. An ad-hoc call left with no part
    /// goes whole: its record, and its folder when that is inside the meetings folder (answers
    /// `{deleted: "meeting"}`, with `folderKept` when the folder stays); otherwise
    /// `{deleted: "parts", count}`, and the meeting whose transcript was written again. A folder
    /// moved or deleted outside Connect is refused (`folder_missing`), but for a whole call.
    /// Notes and tasks stay.
    fn meeting_recording_delete(&self, req: &Request) -> Result<(Value, Option<String>)> {
        self.recording_needed()?;
        let t = self.target(req)?;
        let choose = || invalid("Choose the parts to delete.");
        let mut stamps: Vec<String> = Vec::new();
        for v in req.data["stamps"]
            .as_array()
            .filter(|list| (1..=DELETE_MAX).contains(&list.len()))
            .ok_or_else(choose)?
        {
            let stamp = v.as_str().filter(|s| plain_name(s)).ok_or_else(choose)?;
            if !stamps.iter().any(|s| s == stamp) {
                stamps.push(stamp.to_string());
            }
        }
        // Every part named is the meeting's and settled, before anything is removed.
        {
            let r = self.repo()?;
            let (m, _, _) = self.current(&r, &t.c, &t.id)?;
            for stamp in &stamps {
                match m
                    .recordings
                    .iter()
                    .find(|p| p.stamp == *stamp)
                    .map(|p| p.state)
                {
                    None => return Err(choose()),
                    Some(PartState::Recording) => return Err(invalid("Stop the recording first.")),
                    Some(PartState::Transcribing) => return Err(being_transcribed()),
                    Some(_) => {}
                }
            }
        }
        // The recorder may still work on a part its record calls settled. The meeting lock,
        // held by this op, keeps its events from changing the record meanwhile.
        if let Some(recorder) = self.recorder() {
            for stamp in &stamps {
                if recorder.records_part(stamp) {
                    return Err(invalid("Stop the recording first."));
                }
                if recorder.transcribes(stamp) {
                    return Err(being_transcribed());
                }
            }
        }
        let mut r = self.repo()?;
        let (mut m, event, source) = self.current(&r, &t.c, &t.id)?;
        let settings = r.settings()?;
        // An ad-hoc call with every part chosen goes whole.
        let whole = is_adhoc(&t.id) && m.recordings.iter().all(|p| stamps.contains(&p.stamp));
        let folder = m.folder.as_deref().map(PathBuf::from);
        let dir = folder.clone().filter(|d| d.is_dir());
        // A folder moved or renamed outside Connect still holds the parts' text, which Connect
        // can't reach: refused. A whole call goes all the same, as nothing of it stays listed.
        if folder.is_some() && dir.is_none() && !whole {
            return Err(WorkspaceError::new(
                "folder_missing",
                "The meeting folder was moved or deleted, so these parts can’t be deleted from it.",
            ));
        }
        // A whole call's folder first: a folder that can't go leaves the call and its parts
        // as they were, to try again. One outside the meetings folder stays, and the answer
        // says where.
        let mut kept = None;
        if whole {
            if let Some(d) = dir.as_deref() {
                match self.inside_meetings_root(d, &settings.meetings) {
                    Some(f) => remove_dir(&f)?,
                    None => kept = Some(d.to_string_lossy().into_owned()),
                }
            }
        }
        // Then the audio: a part whose files can't all go stays listed, and the ones before it
        // are gone all the same.
        let mut gone: Vec<String> = Vec::new();
        let mut failed = None;
        for stamp in &stamps {
            let removed = remove_dir(&capture::work_dir(&self.paths.data, stamp)).and_then(|_| {
                dir.as_deref()
                    .map_or(Ok(()), |d| remove_dir(&finish::out_dir(d, stamp)))
            });
            if let Err(e) = removed {
                failed = Some(WorkspaceError::from(e));
                break;
            }
            gone.push(stamp.clone());
        }
        let had_lines = m
            .recordings
            .iter()
            .any(|p| p.state == PartState::Ready && gone.contains(&p.stamp));
        m.recordings.retain(|p| !gone.contains(&p.stamp));
        m.voice_names.retain(|key, _| {
            !gone.iter().any(|s| {
                key.strip_prefix(s.as_str())
                    .is_some_and(|v| v.starts_with(':'))
            })
        });
        if whole && m.recordings.is_empty() {
            r.delete_local(KIND, &t.id, &settings.active_workspace)?;
            drop(r);
            // A call still on records its next part into a meeting of its own, not this one.
            if let Some(recorder) = self.recorder() {
                recorder.forget_meeting(&t.id);
            }
            // Every part went (one that couldn't would still be listed).
            let mut out = json!({"deleted": "meeting"});
            if let Some(folder) = kept {
                out["folderKept"] = json!(folder);
            }
            return Ok((out, None));
        }
        let rewritten = match (had_lines, &dir) {
            (true, Some(dir)) => {
                let header =
                    super::folder_files::header_lines(&m, event.as_ref(), &settings.time_zone);
                sources::rewrite_without_parts(dir, &m, &header);
                Some(t.id.clone())
            }
            _ => None,
        };
        if !sources::has_ready(&m) {
            // Nothing recorded is left to remake the notes with.
            m.teams_after_notes = false;
        }
        store(&mut r, &t.c, &source, &m)?;
        failed.map_or(
            Ok((json!({"deleted": "parts", "count": gone.len()}), rewritten)),
            Err,
        )
    }

    /// `dir`, resolved, when it is a folder inside the meetings folder (never the meetings
    /// folder itself, nor a link out of it).
    fn inside_meetings_root(&self, dir: &Path, s: &MeetingSettings) -> Option<PathBuf> {
        let (root, _) = self.meetings_root(s).ok()?;
        let root = root.canonicalize().ok()?;
        let dir = dir.canonicalize().ok()?;
        (dir != root && dir.starts_with(&root)).then_some(dir)
    }

    /// `meeting_doc {meetingId, docId, action, version?, text?, baseVersion?, baseRev?}`: `main`
    /// makes a document `notes.md`, `delete` moves it to `notes-history/`, `version` uses an
    /// earlier version again, `edit` saves the person's text. Delete, version and edit send the
    /// document's `version` and `rev` as the person saw them (`baseVersion`, `baseRev`); when its
    /// text changed since (a run, an earlier version used again, another edit) they are refused
    /// with `conflict`. Making a document the main one only renames files, so it needs no fence.
    fn meeting_doc(&self, req: &Request) -> Result<Value> {
        let action = req.data["action"].as_str().unwrap_or("");
        if !matches!(action, "main" | "delete" | "version" | "edit") {
            return Err(invalid("Choose what to do with the document."));
        }
        let t = self.target(req)?;
        let doc_id = required(&req.data, "docId", 200)?;
        let (mut m, source, zone) = {
            let r = self.repo()?;
            let (m, _, source) = self.current(&r, &t.c, &t.id)?;
            (m, source, r.settings()?.time_zone)
        };
        if !m.docs.iter().any(|d| d.id == doc_id) {
            return Err(WorkspaceError::new(
                "not_found",
                "This document is no longer there.",
            ));
        }
        let dir = m
            .folder
            .as_deref()
            .map(PathBuf::from)
            .filter(|d| d.is_dir())
            .ok_or_else(folder_missing)?;
        let version = |key: &str| req.data[key].as_u64().and_then(|v| u32::try_from(v).ok());
        // What the person saw: delete, an earlier version and an edit are refused when the
        // document changed since.
        let base = docs::Base {
            version: version("baseVersion"),
            rev: version("baseRev"),
        };
        match action {
            "main" => docs::set_main(&dir, &mut m, doc_id, &zone)?,
            "delete" => docs::delete(&dir, &mut m, doc_id, base, &zone)?,
            "version" => {
                let v = version("version").ok_or_else(|| invalid("Choose a version."))?;
                docs::use_version(&dir, &mut m, doc_id, v, base, &zone)?
            }
            _ => {
                let text = req.data["text"]
                    .as_str()
                    .ok_or_else(|| invalid("Write the notes."))?;
                docs::edit(&dir, &mut m, doc_id, text, base, now())?
            }
        }
        if folder::write_file(&dir.join("meta.json"), meta_json(&m).as_bytes()).is_err() {
            log::warn!("meetings: cannot rewrite meta.json");
        }
        store(&mut *self.repo()?, &t.c, &source, &m)?;
        Ok(if action == "delete" {
            json!({"deleted": true})
        } else {
            json!({"saved": true})
        })
    }
}

fn being_transcribed() -> WorkspaceError {
    invalid("Wait until this part is transcribed.")
}

/// A part's stamp as a folder name of its own: letters, digits, `-` and `_`.
fn plain_name(stamp: &str) -> bool {
    !stamp.is_empty()
        && stamp
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Removes folder `path` and what it holds; one already gone is fine.
fn remove_dir(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The local record of a rule in workspace `wid`.
pub(super) fn local_rule(wid: &str, rule: &Rule) -> Result<Record> {
    Ok(Record {
        id: rule.id.clone(),
        kind: rules::KIND.into(),
        connection_id: None,
        workspace_id: Some(wid.into()),
        source: "local".into(),
        revision: id(),
        updated_at: now(),
        data: serde_json::to_value(rule).map_err(storage)?,
    })
}

/// The local record of a template in workspace `wid`.
pub(super) fn local_template(wid: &str, t: &Template) -> Record {
    Record {
        id: t.id.clone(),
        kind: templates::KIND.into(),
        connection_id: None,
        workspace_id: Some(wid.into()),
        source: "local".into(),
        revision: id(),
        updated_at: now(),
        data: t.body(),
    }
}
