//! Notes job and operation tests: a real `Core` over a temp folder, Teams answered by
//! `FakeGraph`, Claude by `FakeRunner`.
use super::model::*;
use super::notes::{NOTES_SCHEMA, NOTES_SYSTEM};
use super::tests::*;
use super::transcripts::{content_url, list_url, lookup_url};
use super::*;
use crate::ai::fake::FakeRunner;
use crate::ai::stream::{AiError, ErrorClass, RunOutcome, Usage};
use crate::workspace::graph;
use crate::workspace::models::*;
use crate::workspace::Core;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Three people talking for almost four minutes.
const LONG_VTT: &str = "WEBVTT\n\n00:00:01.000 --> 00:01:10.000\n<v Jeroen de Vries>Welcome. Let us go through the pilot plan.</v>\n\n00:01:12.000 --> 00:02:30.000\n<v Taylor Morgan>We will send the export sample by Friday.</v>\n\n00:02:31.000 --> 00:03:40.000\n<v Novak, Marek>I will prepare the demo.</v>\n";

const FOLDER: &str = "2026-11-04_160426-parnell-codemie-conversations-syncup";

fn outcome(notes: &str, tasks: Value) -> std::result::Result<RunOutcome, AiError> {
    Ok(RunOutcome {
        structured: Some(json!({"notesMarkdown": notes, "tasks": tasks})),
        text: String::new(),
        usage: Usage::default(),
        cost_usd: Some(0.02),
        duration_ms: 4200,
        model: Some("claude-sonnet-4-5".into()),
    })
}

struct Notes {
    e: Env,
    runner: Arc<FakeRunner>,
}

/// A signed-in account with transcripts on and Claude Code chosen, Claude answering `script`.
fn notes_env(script: Vec<std::result::Result<RunOutcome, AiError>>) -> Notes {
    let runner = Arc::new(FakeRunner::new(script));
    let e = env_with(runner.clone());
    choose_claude(&e.core);
    Notes { e, runner }
}

fn choose_claude(core: &Core) {
    let mut r = core.repo().unwrap();
    let mut s = r.settings().unwrap();
    s.ai.default_profile = Some("claude".into());
    r.settings_update(&s).unwrap();
}

/// The weekly sync of 4 Nov, its transcript saved from Teams; its folder.
async fn downloaded(e: &Env, id: &str) -> PathBuf {
    put(&e.core, event(id, SYNC, START, END, json!({})));
    teams(&e.graph, CREATED, VTT);
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": id}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert_eq!(meeting(&e.core, id).state, MeetingState::Downloaded);
    folder_of(&e.core, id)
}

async fn make_notes(e: &Env, id: &str, template: &str, extra: Value) -> Result<Value> {
    let mut data = json!({"meetingId": id, "templateId": template});
    for (k, v) in extra.as_object().unwrap() {
        data[k] = v.clone();
    }
    op(&e.core, Operation::MeetingNotes, data).await
}

fn text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn tasks_of(core: &Core, id: &str) -> Vec<Record> {
    let mut tasks: Vec<Record> = core
        .repo()
        .unwrap()
        .local_records("personal", crate::workspace::tasks::KIND)
        .unwrap()
        .into_iter()
        .filter(|t| t.data["meetingId"] == id)
        .collect();
    tasks.sort_by_key(|t| t.data["line"].as_u64());
    tasks
}

fn notes_jobs(core: &Core) -> Vec<Job> {
    jobs(core, "meeting_notes")
}

#[tokio::test]
async fn notes_job_writes_documents_tasks_and_run_log() {
    let n = notes_env(vec![outcome(
        "---\ntitle: Sync\ntags: [meeting]\n---\n# Sync\n\n## Action Items\n- Send the notes",
        json!([
            {"title": "Send the notes", "owner": "Taylor Morgan", "due": "", "line": 3, "confidence": "high"},
            {"title": "Prepare the demo", "owner": "Marek Novak", "due": "2026-11-20", "line": 1, "confidence": "low"}
        ]),
    )]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    assert_eq!(dir.file_name().unwrap(), FOLDER);
    let queued = make_notes(
        e,
        "m1",
        "meeting-notes",
        json!({"wishes": "focus on the demo"}),
    )
    .await
    .unwrap();
    let ran = run_jobs(&e.core).await;
    let job = ran.iter().find(|j| j.kind == "meeting_notes").unwrap();
    assert_eq!(job.id, queued["jobId"]);
    assert_eq!(job.state, "succeeded", "{job:?}");
    assert_eq!(job.result.as_deref(), Some("Notes ready"));
    assert_eq!(
        job.payload["steps"],
        json!([
            "Writing notes with Meeting notes",
            "Finding tasks",
            format!("Saving to {FOLDER}")
        ])
    );
    assert_eq!(job.payload["step"], format!("Saving to {FOLDER}"));
    assert_eq!(job.payload["notesKey"], "m1:meeting-notes");
    assert_eq!(job.payload["auto"], false);
    // What Claude was given.
    let calls = n.runner.calls();
    assert_eq!(calls.len(), 1);
    let spec = &calls[0];
    assert_eq!(spec.purpose, "meeting");
    assert_eq!(spec.system, NOTES_SYSTEM);
    assert_eq!(
        spec.schema,
        Some(serde_json::from_str::<Value>(NOTES_SCHEMA).unwrap())
    );
    assert_eq!(spec.timeout, std::time::Duration::from_secs(600));
    let input = &spec.input;
    assert!(input["transcript"].as_str().unwrap().starts_with(
        "L0 [00:00] Jeroen de Vries: Welcome to the sync.\nL1 [00:00] Marek Novak: Thanks."
    ));
    assert_eq!(input["lines"], 4);
    let instructions = input["instructions"].as_str().unwrap();
    assert!(instructions.contains("Extra wishes for this run: focus on the demo"));
    assert!(instructions.contains(
        "Meeting: Parnell CodeMie conversations syncup · 2026-11-04 (Wednesday), 16:00–16:30"
    ));
    assert!(instructions.contains("Taylor Morgan (me)"));
    // The folder: the main notes, run.log, tasks.json and meta.json.
    assert_eq!(
        text(&dir.join("notes.md")),
        "---\ntitle: Sync\ntags: [meeting]\n---\n# Sync\n\n## Action Items\n- Send the notes"
    );
    let log = text(&dir.join("run.log"));
    assert!(log.contains("Meeting notes"), "{log}");
    assert!(
        log.contains("Wrote notes.md (Meeting notes, version 1)"),
        "{log}"
    );
    assert!(log.contains("claude-sonnet-4-5"), "{log}");
    assert!(log.contains("2 new tasks to review"), "{log}");
    let meta: Value = serde_json::from_str(&text(&dir.join("meta.json"))).unwrap();
    assert_eq!(meta["templates"], json!(["meeting-notes"]));
    assert_eq!(meta["versions"], json!({"meeting-notes": 1}));
    assert_eq!(meta["ai_profile"], "claude");
    assert_eq!(meta["model"], "claude-sonnet-4-5");
    let listed: Vec<Value> = serde_json::from_str(&text(&dir.join("tasks.json"))).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["owner"], "Taylor Morgan");
    assert_eq!(listed[1]["owner"], "Marek Novak");
    // The meeting is ready, its first document the main one.
    let m = meeting(&e.core, "m1");
    assert_eq!(m.state, MeetingState::Ready);
    assert_eq!(m.main.as_deref(), Some("meeting-notes"));
    assert_eq!(m.docs.len(), 1);
    assert_eq!(m.docs[0].file, "notes.md");
    assert_eq!(m.docs[0].wishes.as_deref(), Some("focus on the demo"));
    assert_eq!(m.docs[0].model.as_deref(), Some("claude-sonnet-4-5"));
    // Tasks wait in To review with attendee owners and their quote.
    let tasks = tasks_of(&e.core, "m1");
    assert_eq!(tasks.len(), 2);
    let demo = &tasks[0].data;
    assert_eq!(demo["text"], "Prepare the demo");
    assert_eq!(demo["status"], "review");
    assert_eq!(demo["owner"], "marek.novak@example.test");
    assert_eq!(demo["ownerName"], "Marek Novak");
    assert_eq!(demo["due"], "2026-11-20");
    assert_eq!(demo["confidence"], "low");
    assert_eq!(demo["quote"], "Thanks. The demo is ready.");
    assert_eq!(demo["quoteAt"], 5.0);
    assert_eq!(
        demo["history"][0]["text"],
        "Found in the notes (Meeting notes)"
    );
    let mine = &tasks[1].data;
    assert_eq!(mine["owner"], "taylor@example.test");
    assert_eq!(mine["line"], 3);
    assert_eq!(tasks[1].id, super::notes::task_id("m1", 3));
}

#[tokio::test]
async fn notes_job_downloads_first_when_available() {
    let n = notes_env(vec![outcome("# Notes", json!([]))]);
    let e = &n.e;
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    teams(&e.graph, CREATED, VTT);
    let content = content_url(ONLINE, "t1");
    // Found, but the automatic save fails: the transcript waits in Teams.
    e.graph.fail(
        &content,
        WorkspaceError::new("throttled", "Too many requests."),
    );
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": "m1"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let m = meeting(&e.core, "m1");
    assert_eq!(m.state, MeetingState::Available);
    assert_eq!(m.save_error.unwrap().code, "throttled");
    // Make notes saves it first; while that fails, no notes and no Claude.
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    let ran = run_jobs(&e.core).await;
    let failed = ran.iter().find(|j| j.kind == "meeting_notes").unwrap();
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.error_code.as_deref(), Some("throttled"));
    assert_eq!(
        failed.payload["steps"][0],
        "Getting the transcript from Teams"
    );
    assert_eq!(failed.payload["step"], "Getting the transcript from Teams");
    let m = meeting(&e.core, "m1");
    assert_eq!(
        m.state,
        MeetingState::Available,
        "a failed save is not a failed notes run"
    );
    assert_eq!(m.save_error.unwrap().code, "throttled");
    assert!(n.runner.calls().is_empty());
    // Teams answers: one Make notes saves the transcript and writes the notes.
    e.graph.answer_text(&content, VTT);
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    let ran = run_jobs(&e.core).await;
    let job = ran.iter().find(|j| j.kind == "meeting_notes").unwrap();
    assert_eq!(job.state, "succeeded", "{job:?}");
    assert_eq!(
        job.payload["steps"],
        json!([
            "Getting the transcript from Teams",
            "Writing notes with Meeting notes",
            "Finding tasks",
            format!("Saving to {FOLDER}")
        ])
    );
    let dir = folder_of(&e.core, "m1");
    for file in ["transcript.vtt", "segments.json", "notes.md", "run.log"] {
        assert!(dir.join(file).is_file(), "{file}");
    }
    let m = meeting(&e.core, "m1");
    assert_eq!(m.state, MeetingState::Ready);
    assert_eq!(m.save_error, None);
    assert_eq!(n.runner.calls().len(), 1);
}

#[tokio::test]
async fn queue_notes_twice_returns_the_running_job() {
    let n = notes_env(vec![]);
    let e = &n.e;
    downloaded(e, "m1").await;
    let first = make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    let again = make_notes(e, "m1", "meeting-notes", json!({"wishes": "other"}))
        .await
        .unwrap();
    assert_eq!(first["jobId"], again["jobId"]);
    let other = make_notes(e, "m1", "short-summary", json!({}))
        .await
        .unwrap();
    assert_ne!(first["jobId"], other["jobId"]);
    let queued = notes_jobs(&e.core);
    assert_eq!(queued.len(), 2);
    assert!(queued
        .iter()
        .all(|j| j.key.starts_with("meeting_notes:") && !j.key.starts_with("meeting_notes:auto:")));
    // What can't be queued.
    let unknown = make_notes(e, "m1", "no-such-template", json!({}))
        .await
        .unwrap_err();
    assert_eq!(unknown.code, "validation");
    let long = make_notes(
        e,
        "m1",
        "meeting-notes",
        json!({"wishes": "x".repeat(1001)}),
    )
    .await
    .unwrap_err();
    assert_eq!(long.code, "validation");
    put(&e.core, ended("later", 5, json!({"title": "Not yet"})));
    let none = make_notes(e, "later", "meeting-notes", json!({}))
        .await
        .unwrap_err();
    assert_eq!(none.code, "not_found");
    {
        let mut r = e.core.repo().unwrap();
        let mut s = r.settings().unwrap();
        s.ai.default_profile = None;
        r.settings_update(&s).unwrap();
    }
    let choose = make_notes(e, "m1", "short-summary", json!({"wishes": "new"}))
        .await
        .unwrap_err();
    assert_eq!(choose.code, "needs_choice");
}

#[tokio::test]
async fn notes_same_template_after_success_queues_again() {
    let n = notes_env(vec![
        outcome("# Version one", json!([])),
        outcome("# Version two", json!([])),
        outcome("# Version three", json!([])),
    ]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    let first = make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let second = make_notes(e, "m1", "meeting-notes", json!({"wishes": "shorter"}))
        .await
        .unwrap();
    assert_ne!(first["jobId"], second["jobId"]);
    run_jobs(&e.core).await;
    assert_eq!(
        job_by_id(&e.core, second["jobId"].as_str().unwrap()).state,
        "succeeded"
    );
    assert_eq!(n.runner.calls().len(), 2);
    assert_eq!(text(&dir.join("notes.md")), "# Version two");
    let m = meeting(&e.core, "m1");
    let doc = &m.docs[0];
    assert_eq!(doc.version, 2);
    let kept = doc.versions[0].file.clone().unwrap();
    assert!(
        kept.starts_with("notes-history/") && kept.ends_with("-meeting-notes.md"),
        "{kept}"
    );
    assert_eq!(text(&dir.join(&kept)), "# Version one");
    assert!(text(&dir.join("run.log")).contains("version 1 kept in notes-history/"));
    // Earlier versions read back, by number.
    let v1 = e
        .core
        .request(read(
            Operation::MeetingRead,
            json!({"meetingId": "m1", "part": "doc", "docId": "meeting-notes", "version": 1}),
        ))
        .await
        .unwrap();
    assert_eq!(v1["text"], "# Version one");
    let current = e
        .core
        .request(read(
            Operation::MeetingRead,
            json!({"meetingId": "m1", "part": "doc", "docId": "meeting-notes"}),
        ))
        .await
        .unwrap();
    assert_eq!(current["text"], "# Version two");
    // Use version 1 again: it is the document, version 2 is kept.
    op(
        &e.core,
        Operation::MeetingDoc,
        json!({"meetingId": "m1", "docId": "meeting-notes", "action": "version", "version": 1, "baseVersion": 2, "baseRev": 2}),
    )
    .await
    .unwrap();
    assert_eq!(text(&dir.join("notes.md")), "# Version one");
    let doc = meeting(&e.core, "m1").docs[0].clone();
    assert_eq!(doc.version, 1);
    assert_eq!(
        doc.versions.iter().map(|v| v.version).collect::<Vec<_>>(),
        vec![2]
    );
    let v2 = doc.versions[0].file.clone().unwrap();
    assert_eq!(text(&dir.join(v2)), "# Version two");
    assert!(
        !dir.join(kept).exists(),
        "version 1's history copy is the document now"
    );
    // Notes again after using version 1: version 3, and version 2 is still there to read.
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert_eq!(text(&dir.join("notes.md")), "# Version three");
    let doc = meeting(&e.core, "m1").docs[0].clone();
    assert_eq!(doc.version, 3);
    assert_eq!(
        doc.versions.iter().map(|v| v.version).collect::<Vec<_>>(),
        vec![1, 2]
    );
    for (version, said) in [
        (1, "# Version one"),
        (2, "# Version two"),
        (3, "# Version three"),
    ] {
        let read_back = e
            .core
            .request(read(
                Operation::MeetingRead,
                json!({"meetingId": "m1", "part": "doc", "docId": "meeting-notes", "version": version}),
            ))
            .await
            .unwrap();
        assert_eq!(read_back["text"], said, "version {version}");
    }
}

#[tokio::test]
async fn notes_failure_keeps_existing_documents() {
    let n = notes_env(vec![
        outcome("# Meeting notes", json!([])),
        Err(AiError::new(ErrorClass::NeedsLogin)),
        Err(AiError::new(ErrorClass::InvalidOutput)),
    ]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    // The second template fails on a Claude sign-in.
    make_notes(e, "m1", "short-summary", json!({}))
        .await
        .unwrap();
    let ran = run_jobs(&e.core).await;
    let failed = ran.iter().find(|j| j.kind == "meeting_notes").unwrap();
    assert_eq!(failed.state, "blocked");
    assert_eq!(failed.error_code.as_deref(), Some("needs_login"));
    let m = meeting(&e.core, "m1");
    assert_eq!(m.state, MeetingState::Ready, "documents keep it ready");
    assert_eq!(m.notes_error.as_ref().unwrap().code, "needs_login");
    assert_eq!(m.docs.len(), 1);
    assert_eq!(text(&dir.join("notes.md")), "# Meeting notes");
    assert!(!dir.join("notes.short-summary.md").exists());
    let log = text(&dir.join("run.log"));
    assert!(log.contains("Short summary · failed"), "{log}");
    assert!(log.contains("Claude is not signed in."), "{log}");
    assert!(log.contains("Your documents were not changed."), "{log}");
    // A meeting without documents fails.
    put(
        &e.core,
        event(
            "m2",
            "Roadmap review",
            START,
            END,
            json!({"joinUrl": "https://teams.microsoft.com/l/m2"}),
        ),
    );
    e.graph.answer(
        &lookup_url("https://teams.microsoft.com/l/m2"),
        json!({"value": [{"id": "ONLINE-2"}]}),
    );
    e.graph.answer(
        &list_url("ONLINE-2"),
        json!({"value": [{"id": "t2", "createdDateTime": CREATED}]}),
    );
    e.graph.answer_text(&content_url("ONLINE-2", "t2"), VTT);
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": "m2"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    make_notes(e, "m2", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let m2 = meeting(&e.core, "m2");
    assert_eq!(m2.state, MeetingState::Failed);
    assert_eq!(m2.notes_error.unwrap().code, "invalid_output");
    assert!(m2.docs.is_empty());
    let dir2 = folder_of(&e.core, "m2");
    assert!(!dir2.join("notes.md").exists());
    let log = text(&dir2.join("run.log"));
    assert!(log.contains("Meeting notes · failed"), "{log}");
    assert!(log.contains("No notes were written."), "{log}");
}

#[tokio::test]
async fn skill_template_reads_skill_md_each_run() {
    let n = notes_env(vec![
        outcome("# One", json!([])),
        outcome("# Two", json!([])),
    ]);
    let e = &n.e;
    // Joined part by part, so the expected path has this platform's separators.
    let skills = e.core.home.clone().unwrap().join(".claude").join("skills");
    let folder = skills.join("interview-review");
    std::fs::create_dir_all(&folder).unwrap();
    let skill = folder.join("SKILL.md");
    std::fs::write(
        &skill,
        "---\nname: interview-review\ndescription: Assess an interview you ran.\n---\n# Interview review\nVERSION ONE",
    )
    .unwrap();
    std::fs::create_dir_all(skills.join("not-a-skill")).unwrap();
    // The skills on this Mac.
    let found = e
        .core
        .request(read(Operation::MeetingSkills, json!({})))
        .await
        .unwrap();
    assert_eq!(
        found,
        json!([{"name": "interview-review", "path": skill.to_string_lossy(), "description": "Assess an interview you ran."}])
    );
    let saved = op(
        &e.core,
        Operation::TemplateSave,
        json!({"name": "Interview assessment", "kind": "skill", "skillPath": skill.to_string_lossy(), "extractTasks": false}),
    )
    .await
    .unwrap();
    let id = saved["id"].as_str().unwrap().to_string();
    downloaded(e, "m1").await;
    make_notes(e, "m1", &id, json!({})).await.unwrap();
    run_jobs(&e.core).await;
    std::fs::write(&skill, "# Interview review\nVERSION TWO").unwrap();
    make_notes(e, "m1", &id, json!({})).await.unwrap();
    run_jobs(&e.core).await;
    let calls = n.runner.calls();
    assert_eq!(calls.len(), 2);
    assert!(calls[0].system.starts_with(NOTES_SYSTEM));
    assert!(calls[0].system.contains("VERSION ONE"));
    assert!(calls[1].system.contains("VERSION TWO"));
    assert!(!calls[1].system.contains("VERSION ONE"));
    assert_eq!(calls[1].input["instructions"], "");
    assert_eq!(calls[1].input["taskRules"]["findTasks"], false);
    // The skill file is gone: the run says so and Claude is not asked.
    std::fs::remove_file(&skill).unwrap();
    make_notes(e, "m1", &id, json!({})).await.unwrap();
    let ran = run_jobs(&e.core).await;
    let failed = ran.iter().find(|j| j.kind == "meeting_notes").unwrap();
    assert_eq!(failed.error_code.as_deref(), Some("skill_missing"));
    assert_eq!(n.runner.calls().len(), 2);
    let m = meeting(&e.core, "m1");
    assert_eq!(m.state, MeetingState::Ready);
    assert_eq!(m.notes_error.unwrap().code, "skill_missing");
}

#[tokio::test]
async fn auto_notes_follow_rules_and_wait() {
    let n = notes_env(vec![
        outcome("# Parnell", json!([])),
        outcome(
            "# Planning",
            json!([{"title": "Send the notes", "owner": "Taylor Morgan", "due": "", "line": 3, "confidence": "high"}]),
        ),
    ]);
    let e = &n.e;
    {
        let mut r = e.core.repo().unwrap();
        let mut s = r.settings().unwrap();
        s.notifications = true;
        r.settings_update(&s).unwrap();
    }
    op(
        &e.core,
        Operation::MeetingRuleSave,
        json!({"field": "title", "value": "Parnell", "template": "short-summary", "autoNotes": true}),
    )
    .await
    .unwrap();
    // A Parnell meeting that ended 10 minutes ago, its transcript saved now.
    let end = now() - 600;
    put(
        &e.core,
        event("auto", SYNC, &rfc(end - 1800), &rfc(end), json!({})),
    );
    teams(&e.graph, &rfc(end - 1500), LONG_VTT);
    meetings_round_at(&e.core, now()).unwrap();
    run_jobs(&e.core).await;
    assert_eq!(meeting(&e.core, "auto").state, MeetingState::Downloaded);
    // The rule waits 15 minutes after the meeting.
    assert!(notes_jobs(&e.core).is_empty());
    meetings_round_at(&e.core, now()).unwrap();
    assert!(notes_jobs(&e.core).is_empty());
    meetings_round_at(&e.core, end + 15 * 60).unwrap();
    let auto = notes_jobs(&e.core);
    assert_eq!(auto.len(), 1);
    assert_eq!(auto[0].key, "meeting_notes:auto:auto");
    assert_eq!(auto[0].payload["auto"], true);
    assert_eq!(auto[0].payload["templateId"], "short-summary");
    // Queued by the round of 15 minutes after the meeting: due then.
    run_jobs_ahead(&e.core, 300).await;
    let m = meeting(&e.core, "auto");
    assert_eq!(m.state, MeetingState::Ready);
    assert!(m.docs[0].auto);
    // The notification opens the meeting.
    let note = jobs(&e.core, "notification")
        .into_iter()
        .find(|j| j.payload["meetingId"] == "auto")
        .expect("a Notes ready notification");
    assert_eq!(note.payload["title"], format!("Notes ready: {SYNC}"));
    assert_eq!(note.payload["route"], "meetings");
    assert!(note.payload["body"]
        .as_str()
        .unwrap()
        .contains("Short summary"));
    // One automatic attempt per meeting.
    meetings_round_at(&e.core, end + 3600).unwrap();
    assert_eq!(notes_jobs(&e.core).len(), 1);

    // Tasks that skip review: the notification says where they went, as run.log does.
    op(
        &e.core,
        Operation::SettingsUpdate,
        json!({"meetings": {"review": false}}),
    )
    .await
    .unwrap();
    // "Make notes as soon as it arrives" on a meeting still waiting for Teams: the notes follow
    // the automatic save at once.
    let end2 = now() - 12 * 60;
    let join = "https://teams.microsoft.com/l/planning";
    put(
        &e.core,
        event(
            "asap",
            "Sprint 25 planning",
            &rfc(end2 - 1800),
            &rfc(end2),
            json!({"joinUrl": join}),
        ),
    );
    op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": "asap", "auto": true}),
    )
    .await
    .unwrap();
    assert_eq!(meeting(&e.core, "asap").auto, Some(true));
    assert_eq!(meeting(&e.core, "asap").state, MeetingState::Pending);
    e.graph
        .answer(&lookup_url(join), json!({"value": [{"id": "ONLINE-P"}]}));
    e.graph.answer(
        &list_url("ONLINE-P"),
        json!({"value": [{"id": "tp", "createdDateTime": rfc(end2 - 1700)}]}),
    );
    e.graph.answer_text(&content_url("ONLINE-P", "tp"), VTT);
    meetings_round_at(&e.core, now()).unwrap();
    let ran = run_jobs(&e.core).await;
    let kinds: Vec<&str> = ran.iter().map(|j| j.kind.as_str()).collect();
    assert_eq!(
        &kinds[..3],
        &["transcript_check", "transcript_download", "meeting_notes"]
    );
    let asap = notes_jobs(&e.core)
        .into_iter()
        .find(|j| j.payload["meetingId"] == "asap")
        .unwrap();
    assert_eq!(asap.key, "meeting_notes:auto:asap");
    assert_eq!(asap.state, "succeeded");
    assert_eq!(asap.payload["templateId"], "meeting-notes");
    assert_eq!(meeting(&e.core, "asap").state, MeetingState::Ready);
    let note = jobs(&e.core, "notification")
        .into_iter()
        .find(|j| j.payload["meetingId"] == "asap")
        .unwrap();
    assert_eq!(
        note.payload["body"],
        "Made with Meeting notes. 1 new task on the board."
    );
    assert!(text(&folder_of(&e.core, "asap").join("run.log"))
        .contains("Tasks: 1 new task on the board"));

    // Very short meetings, or ones with almost no talking, get no automatic notes.
    for (id, minutes, vtt) in [("short", 2, LONG_VTT), ("quiet", 30, VTT)] {
        let end = now() - 30 * 60;
        let join = format!("https://teams.microsoft.com/l/{id}");
        put(
            &e.core,
            event(
                id,
                "Parnell quick call",
                &rfc(end - minutes * 60),
                &rfc(end),
                json!({"joinUrl": join}),
            ),
        );
        e.graph.answer(
            &lookup_url(&join),
            json!({"value": [{"id": format!("ONLINE-{id}")}]}),
        );
        e.graph.answer(
            &list_url(&format!("ONLINE-{id}")),
            json!({"value": [{"id": "t", "createdDateTime": rfc(end - minutes * 60 + 10)}]}),
        );
        e.graph
            .answer_text(&content_url(&format!("ONLINE-{id}"), "t"), vtt);
        op(&e.core, Operation::MeetingCheck, json!({"meetingId": id}))
            .await
            .unwrap();
        run_jobs(&e.core).await;
        assert_eq!(meeting(&e.core, id).state, MeetingState::Downloaded, "{id}");
        meetings_round_at(&e.core, now()).unwrap();
        assert!(
            !notes_jobs(&e.core)
                .iter()
                .any(|j| j.payload["meetingId"] == id),
            "{id}"
        );
    }
    // With Skip very short meetings off, the quiet one gets its notes.
    op(
        &e.core,
        Operation::SettingsUpdate,
        json!({"meetings": {"skipShort": false}}),
    )
    .await
    .unwrap();
    meetings_round_at(&e.core, now()).unwrap();
    assert!(notes_jobs(&e.core)
        .iter()
        .any(|j| j.payload["meetingId"] == "quiet"));
}

#[tokio::test]
async fn meeting_doc_main_delete_and_edit() {
    let n = notes_env(vec![outcome("# A", json!([])), outcome("# B", json!([]))]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    make_notes(e, "m1", "short-summary", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert_eq!(text(&dir.join("notes.short-summary.md")), "# B");
    let doc = |action: &str, extra: Value| {
        let mut data = json!({"meetingId": "m1", "action": action});
        for (k, v) in extra.as_object().unwrap() {
            data[k] = v.clone();
        }
        op(&e.core, Operation::MeetingDoc, data)
    };
    // Make Short summary the main notes: the files swap names.
    doc("main", json!({"docId": "short-summary"}))
        .await
        .unwrap();
    assert_eq!(text(&dir.join("notes.md")), "# B");
    assert_eq!(text(&dir.join("notes.meeting-notes.md")), "# A");
    assert!(!dir.join("notes.short-summary.md").exists());
    let m = meeting(&e.core, "m1");
    assert_eq!(m.main.as_deref(), Some("short-summary"));
    let files: Vec<(&str, &str)> = m
        .docs
        .iter()
        .map(|d| (d.id.as_str(), d.file.as_str()))
        .collect();
    assert_eq!(
        files,
        vec![
            ("meeting-notes", "notes.meeting-notes.md"),
            ("short-summary", "notes.md")
        ]
    );
    // An edit sends the version and rev it was opened on; one made on an older version, or
    // without saying what it was opened on, is refused.
    assert_eq!(meeting(&e.core, "m1").docs[0].rev, 1);
    for base in [
        json!({"baseVersion": 2, "baseRev": 1}),
        json!({"baseVersion": 1}),
    ] {
        let mut data = json!({"docId": "meeting-notes", "text": "# A, edited"});
        data.as_object_mut()
            .unwrap()
            .extend(base.as_object().unwrap().clone());
        let stale = doc("edit", data).await.unwrap_err();
        assert_eq!(stale.code, "conflict", "{base}");
    }
    assert_eq!(text(&dir.join("notes.meeting-notes.md")), "# A");
    doc(
        "edit",
        json!({"docId": "meeting-notes", "text": "# A, edited", "baseVersion": 1, "baseRev": 1}),
    )
    .await
    .unwrap();
    assert_eq!(text(&dir.join("notes.meeting-notes.md")), "# A, edited");
    let m = meeting(&e.core, "m1");
    assert!(m.docs[0].edited);
    assert_eq!((m.docs[0].version, m.docs[0].rev), (1, 2));
    // A second window that opened the same text: refused, the first edit stays.
    let other = doc(
        "edit",
        json!({"docId": "meeting-notes", "text": "# A, other window", "baseVersion": 1, "baseRev": 1}),
    )
    .await
    .unwrap_err();
    assert_eq!(other.code, "conflict");
    assert_eq!(text(&dir.join("notes.meeting-notes.md")), "# A, edited");
    let read_back = e
        .core
        .request(read(
            Operation::MeetingRead,
            json!({"meetingId": "m1", "part": "doc", "docId": "meeting-notes"}),
        ))
        .await
        .unwrap();
    assert_eq!(read_back["text"], "# A, edited");
    // Deleting the main document promotes the next one; its text is kept in notes-history/.
    doc(
        "delete",
        json!({"docId": "short-summary", "baseVersion": 1, "baseRev": 1}),
    )
    .await
    .unwrap();
    assert_eq!(text(&dir.join("notes.md")), "# A, edited");
    assert!(!dir.join("notes.meeting-notes.md").exists());
    let history: Vec<String> = std::fs::read_dir(dir.join("notes-history"))
        .unwrap()
        .map(|f| text(&f.unwrap().path()))
        .collect();
    assert_eq!(history, vec!["# B"]);
    let m = meeting(&e.core, "m1");
    assert_eq!(m.main.as_deref(), Some("meeting-notes"));
    assert_eq!(m.docs.len(), 1);
    assert_eq!(m.docs[0].file, "notes.md");
    assert_eq!(m.state, MeetingState::Ready);
    // Deleting the last one: the transcript is still there, no notes.
    doc(
        "delete",
        json!({"docId": "meeting-notes", "baseVersion": 1, "baseRev": 2}),
    )
    .await
    .unwrap();
    let m = meeting(&e.core, "m1");
    assert_eq!(m.state, MeetingState::Downloaded);
    assert!(m.docs.is_empty());
    assert_eq!(m.main, None);
    assert!(!dir.join("notes.md").exists());
    assert!(dir.join("transcript.md").exists());
    let meta: Value = serde_json::from_str(&text(&dir.join("meta.json"))).unwrap();
    assert_eq!(meta["templates"], json!([]));
    // A document that isn't there, an unknown action.
    assert_eq!(
        doc("delete", json!({"docId": "nope"}))
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
    assert_eq!(
        doc("rename", json!({"docId": "nope"}))
            .await
            .unwrap_err()
            .code,
        "validation"
    );
}

#[tokio::test]
async fn delete_and_using_a_version_are_fenced_by_what_was_shown() {
    let n = notes_env(vec![
        outcome("# One", json!([])),
        outcome("# Two", json!([])),
    ]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    for _ in 0..2 {
        make_notes(e, "m1", "meeting-notes", json!({}))
            .await
            .unwrap();
        run_jobs(&e.core).await;
    }
    let doc = |action: &str, extra: Value| {
        let mut data = json!({"meetingId": "m1", "docId": "meeting-notes", "action": action});
        for (k, v) in extra.as_object().unwrap() {
            data[k] = v.clone();
        }
        op(&e.core, Operation::MeetingDoc, data)
    };
    // Shown when it was version 1: a new version was made since, so neither is done.
    for (action, extra) in [
        ("delete", json!({"baseVersion": 1, "baseRev": 1})),
        ("delete", json!({})),
        (
            "version",
            json!({"version": 1, "baseVersion": 1, "baseRev": 1}),
        ),
    ] {
        let refused = doc(action, extra.clone()).await.unwrap_err();
        assert_eq!(refused.code, "conflict", "{action} {extra}");
    }
    assert_eq!(text(&dir.join("notes.md")), "# Two");
    assert_eq!(meeting(&e.core, "m1").docs[0].version, 2);
    // What is shown now: done.
    doc(
        "version",
        json!({"version": 1, "baseVersion": 2, "baseRev": 2}),
    )
    .await
    .unwrap();
    assert_eq!(text(&dir.join("notes.md")), "# One");
    let shown = meeting(&e.core, "m1").docs[0].clone();
    doc(
        "delete",
        json!({"baseVersion": shown.version, "baseRev": shown.rev}),
    )
    .await
    .unwrap();
    assert!(meeting(&e.core, "m1").docs.is_empty());
}

#[tokio::test]
async fn notes_runs_count_against_the_ai_limit() {
    let e = env();
    let mut r = e.core.repo().unwrap();
    let job = |kind: &str, key: &str| {
        crate::workspace::new_job(
            kind,
            key.into(),
            Some("personal".into()),
            None,
            now() - 10,
            json!({}),
            json!({}),
        )
    };
    r.enqueue(&job("ai_summarize", "s1")).unwrap();
    r.enqueue(&job("ai_summarize", "s2")).unwrap();
    r.enqueue(&job("meeting_notes", "n1")).unwrap();
    let a = r.claim(now()).unwrap().unwrap();
    let b = r.claim(now()).unwrap().unwrap();
    assert_eq!(
        (a.kind.as_str(), b.kind.as_str()),
        ("ai_summarize", "ai_summarize")
    );
    // Two Claude runs at once: the notes wait.
    assert!(r.claim(now()).unwrap().is_none());
    let mut done = a.clone();
    done.state = "succeeded".into();
    done.lease_until = None;
    r.save_job(&done).unwrap();
    let notes = r.claim(now()).unwrap().unwrap();
    assert_eq!(notes.kind, "meeting_notes");
    // Notes runs count too: a draft waits behind them.
    r.enqueue(&job("ai_draft", "d1")).unwrap();
    assert!(r.claim(now()).unwrap().is_none());
}

#[tokio::test]
async fn a_draft_asked_for_after_make_notes_for_all_runs_next() {
    let n = notes_env(vec![]);
    let e = &n.e;
    downloaded(e, "m1").await;
    // Make notes for all: five runs (two through the operation, which marks them as a batch).
    for (i, template) in ["meeting-notes", "short-summary"].iter().enumerate() {
        make_notes(e, "m1", template, json!({"batch": true}))
            .await
            .unwrap();
        assert_eq!(notes_jobs(&e.core)[i].payload["batch"], true);
    }
    let mut r = e.core.repo().unwrap();
    for i in 0..3 {
        r.enqueue(&crate::workspace::new_job(
            "meeting_notes",
            format!("meeting_notes:batch-{i}"),
            Some("personal".into()),
            None,
            now() - 60,
            json!({}),
            json!({"meetingId": format!("m{i}"), "batch": true}),
        ))
        .unwrap();
    }
    // Then "Draft with AI" and Make notes on one meeting: they go before the batch.
    let draft = crate::workspace::new_job(
        "ai_draft",
        "d1".into(),
        Some("personal".into()),
        None,
        now(),
        json!({}),
        json!({}),
    );
    r.enqueue(&draft).unwrap();
    let first = r.claim(now() + 5).unwrap().unwrap();
    assert_eq!(first.kind, "ai_draft", "{first:?}");
    r.enqueue(&crate::workspace::new_job(
        "meeting_notes",
        "meeting_notes:single".into(),
        Some("personal".into()),
        None,
        now() + 1,
        json!({}),
        json!({"meetingId": "m9"}),
    ))
    .unwrap();
    let second = r.claim(now() + 5).unwrap().unwrap();
    assert_eq!(second.key, "meeting_notes:single", "{second:?}");
    // Still two Claude runs at once: the batch waits for a free one.
    assert!(r.claim(now() + 5).unwrap().is_none());
}

#[tokio::test]
async fn meeting_set_chooses_the_template_and_auto() {
    let e = env();
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": "m1", "template": "short-summary", "auto": false}),
    )
    .await
    .unwrap();
    let m = meeting(&e.core, "m1");
    assert_eq!(
        (m.template.as_deref(), m.auto),
        (Some("short-summary"), Some(false))
    );
    // Only what is given changes; null takes it back.
    op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": "m1", "auto": null}),
    )
    .await
    .unwrap();
    let m = meeting(&e.core, "m1");
    assert_eq!(
        (m.template.as_deref(), m.auto),
        (Some("short-summary"), None)
    );
    op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": "m1", "template": null}),
    )
    .await
    .unwrap();
    assert_eq!(meeting(&e.core, "m1").template, None);
    let bad = op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": "m1", "template": "gone"}),
    )
    .await
    .unwrap_err();
    assert_eq!(bad.code, "validation");
    let bad = op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": "m1", "auto": "yes"}),
    )
    .await
    .unwrap_err();
    assert_eq!(bad.code, "validation");
    // Remember: the meeting's title becomes a rule, first in the list.
    let n = notes_env(vec![]);
    downloaded(&n.e, "m2").await;
    op(
        &n.e.core,
        Operation::MeetingRuleSave,
        json!({"field": "org", "value": "parnell", "template": "meeting-notes"}),
    )
    .await
    .unwrap();
    op(
        &n.e.core,
        Operation::MeetingSet,
        json!({"meetingId": "m2", "template": "meeting-notes"}),
    )
    .await
    .unwrap();
    make_notes(&n.e, "m2", "short-summary", json!({"remember": true}))
        .await
        .unwrap();
    let rules: Vec<super::rules::Rule> =
        n.e.core
            .repo()
            .unwrap()
            .local_records("personal", super::rules::KIND)
            .unwrap()
            .iter()
            .filter_map(super::rules::from_record)
            .collect();
    let first = rules.iter().min_by_key(|r| r.order).unwrap();
    assert_eq!(
        (
            first.field.as_str(),
            first.value.as_str(),
            first.template.as_str()
        ),
        ("title", SYNC, "short-summary")
    );
    assert!(!first.auto_notes);
    assert_eq!(meeting(&n.e.core, "m2").template, None);
}

#[tokio::test]
async fn templates_and_rules_save_validate_and_delete() {
    let e = env();
    let save = |data: Value| op(&e.core, Operation::TemplateSave, data);
    // A template of your own.
    let mine = save(json!({"name": "  My client recap ", "prompt": "Recap {{title}}", "sections": ["summary", "risks"], "color": "#C084FC", "icon": "users"}))
        .await
        .unwrap();
    let mine = mine["id"].as_str().unwrap().to_string();
    let snapshot = |core: &Arc<Core>| {
        let core = core.clone();
        async move {
            core.request(read(Operation::Snapshot, json!({})))
                .await
                .unwrap()["snapshot"]
                .clone()
        }
    };
    let s = snapshot(&e.core).await;
    let names: Vec<&str> = s["noteTemplates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["Meeting notes", "Short summary", "My client recap"]
    );
    let own = &s["noteTemplates"][2];
    assert_eq!(
        (own["kind"].as_str(), own["id"].as_str()),
        (Some("custom"), Some(mine.as_str()))
    );
    // Edit a built-in: it stays built in and says Edited; Reset brings the original back.
    save(json!({"id": "meeting-notes", "prompt": "Only the decisions."}))
        .await
        .unwrap();
    let s = snapshot(&e.core).await;
    let notes = &s["noteTemplates"][0];
    assert_eq!(
        (
            notes["prompt"].as_str(),
            notes["edited"].as_bool(),
            notes["kind"].as_str(),
            notes["name"].as_str()
        ),
        (
            Some("Only the decisions."),
            Some(true),
            Some("builtin"),
            Some("Meeting notes")
        )
    );
    let reset = op(
        &e.core,
        Operation::TemplateDelete,
        json!({"id": "meeting-notes"}),
    )
    .await
    .unwrap();
    assert_eq!(reset["reset"], true);
    let s = snapshot(&e.core).await;
    assert_eq!(s["noteTemplates"][0]["edited"], false);
    assert!(s["noteTemplates"][0]["prompt"]
        .as_str()
        .unwrap()
        .starts_with("You turn one meeting transcript"));
    // What a template can't be.
    // A new template may bring its own id (a retried save makes one template).
    let given = save(json!({"id": "custom-1", "name": "Given", "prompt": "p"}))
        .await
        .unwrap();
    assert_eq!(given["id"], "custom-1");
    op(
        &e.core,
        Operation::TemplateDelete,
        json!({"id": "custom-1"}),
    )
    .await
    .unwrap();
    for (data, field) in [
        (
            json!({"id": "bad id/../x", "name": "A", "prompt": "p"}),
            "id",
        ),
        (json!({"name": ""}), "name"),
        (json!({"name": "x".repeat(81)}), "name"),
        (json!({"name": "A", "prompt": ""}), "prompt"),
        (json!({"name": "A", "prompt": "x".repeat(50_001)}), "prompt"),
        (
            json!({"name": "A", "prompt": "p", "sections": ["ok", "no spaces"]}),
            "sections",
        ),
        (json!({"name": "A", "prompt": "p", "color": "red"}), "color"),
        (json!({"name": "A", "kind": "skill"}), "skillPath"),
        (
            json!({"name": "A", "kind": "skill", "skillPath": "relative/SKILL.md"}),
            "skillPath",
        ),
        (
            json!({"name": "A", "kind": "skill", "skillPath": "/nowhere/SKILL.md"}),
            "skillPath",
        ),
        (
            json!({"name": "A", "prompt": "p", "extractTasks": "yes"}),
            "extractTasks",
        ),
    ] {
        let err = save(data.clone()).await.unwrap_err();
        assert_eq!(
            (err.code.as_str(), err.field.as_deref()),
            ("validation", Some(field)),
            "{data}"
        );
    }
    // Rules: added at the end, reordered, deleted with what Undo needs.
    let rule = |data: Value| op(&e.core, Operation::MeetingRuleSave, data);
    let r1 =
        rule(json!({"field": "title", "value": "Parnell", "template": mine, "autoNotes": true}))
            .await
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();
    let r2 = rule(json!({"field": "people", "value": "2", "template": "short-summary"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let rules = || {
        let mut rules: Vec<super::rules::Rule> = e
            .core
            .repo()
            .unwrap()
            .local_records("personal", super::rules::KIND)
            .unwrap()
            .iter()
            .filter_map(super::rules::from_record)
            .collect();
        rules.sort_by_key(|r| r.order);
        rules
    };
    assert_eq!(
        rules().iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
        vec![r1.clone(), r2.clone()]
    );
    assert!(rules()[0].on && rules()[0].auto_notes);
    op(
        &e.core,
        Operation::MeetingRuleOrder,
        json!({"ids": [r2, r1]}),
    )
    .await
    .unwrap();
    assert_eq!(
        rules().iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
        vec![r2.clone(), r1.clone()]
    );
    rule(json!({"id": r2, "field": "people", "value": "2", "template": "short-summary", "on": false})).await.unwrap();
    assert!(!rules()[0].on, "an edit keeps its place");
    for (data, field) in [
        (
            json!({"field": "subject", "value": "x", "template": "meeting-notes"}),
            "field",
        ),
        (
            json!({"field": "title", "value": "x", "template": "gone"}),
            "template",
        ),
        (
            json!({"field": "title", "value": "x".repeat(201), "template": "meeting-notes"}),
            "value",
        ),
        (
            json!({"field": "title", "value": "x", "template": "meeting-notes", "autoNotes": 1}),
            "autoNotes",
        ),
    ] {
        let err = rule(data.clone()).await.unwrap_err();
        assert_eq!(
            (err.code.as_str(), err.field.as_deref()),
            ("validation", Some(field)),
            "{data}"
        );
    }
    // Deleting a template moves its rules to the default template.
    let gone = op(&e.core, Operation::TemplateDelete, json!({"id": mine}))
        .await
        .unwrap();
    assert_eq!(gone["deleted"], true);
    assert_eq!(rules()[1].template, "meeting-notes");
    let deleted = op(&e.core, Operation::MeetingRuleDelete, json!({"id": r1}))
        .await
        .unwrap();
    assert_eq!(deleted["deleted"], true);
    assert_eq!(deleted["body"]["value"], "Parnell");
    assert_eq!(rules().len(), 1);
    // Undo: the body saved back under its id.
    let mut body = deleted["body"].clone();
    body["id"] = r1.clone().into();
    rule(body).await.unwrap();
    assert_eq!(
        rules().iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
        vec![r2, r1]
    );
}

#[tokio::test]
async fn glossary_and_tags_are_saved_in_the_root_or_read_from_linked_files() {
    let e = env();
    let text_of = |name: &str| {
        let core = e.core.clone();
        let name = name.to_string();
        async move {
            core.request(read(Operation::MeetingText, json!({"name": name})))
                .await
        }
    };
    let root = default_root(&e.core);
    let empty = text_of("glossary").await.unwrap();
    assert_eq!(
        empty,
        json!({"text": "", "path": root.join("glossary.md").to_string_lossy(), "linked": false, "cut": false})
    );
    let saved = op(
        &e.core,
        Operation::MeetingTextSave,
        json!({"name": "glossary", "text": "## Me\n**Taylor Morgan** — “TM”"}),
    )
    .await
    .unwrap();
    assert_eq!(saved["saved"], true);
    assert_eq!(
        text(&root.join("glossary.md")),
        "## Me\n**Taylor Morgan** — “TM”"
    );
    assert_eq!(
        text_of("glossary").await.unwrap()["text"],
        "## Me\n**Taylor Morgan** — “TM”"
    );
    op(
        &e.core,
        Operation::MeetingTextSave,
        json!({"name": "tags", "text": "- `meeting`"}),
    )
    .await
    .unwrap();
    assert_eq!(text(&root.join("tags.md")), "- `meeting`");
    // The glossary's Me names me in transcripts and tasks.
    let c = e.core.repo().unwrap().connection(ACCT).unwrap();
    let s = e.core.repo().unwrap().settings().unwrap().meetings;
    let me = e.core.me_alias(&c, &s);
    assert_eq!(
        (me.name.as_str(), me.aliases.clone()),
        ("Taylor Morgan", vec!["TM".to_string()])
    );
    // Too large, an unknown name.
    let big = op(
        &e.core,
        Operation::MeetingTextSave,
        json!({"name": "tags", "text": "x".repeat(100 * 1024 + 1)}),
    )
    .await
    .unwrap_err();
    assert_eq!(big.code, "too_large");
    assert_eq!(text_of("notes").await.unwrap_err().code, "validation");
    // Files I already keep: read from there, never written by Connect.
    let terms = e.core.paths.data.join("TERMS_TAXONOMY.md");
    std::fs::write(&terms, "- **LiteLLM** — heard as “light LLM”").unwrap();
    op(
        &e.core,
        Operation::SettingsUpdate,
        json!({"meetings": {"glossarySource": "file", "glossaryFile": terms.to_string_lossy()}}),
    )
    .await
    .unwrap();
    assert_eq!(
        text_of("glossary").await.unwrap(),
        json!({"text": "- **LiteLLM** — heard as “light LLM”", "path": terms.to_string_lossy(), "linked": true, "cut": false})
    );
    assert_eq!(
        text_of("tags").await.unwrap(),
        json!({"text": "", "path": null, "linked": true, "cut": false})
    );
    let refused = op(
        &e.core,
        Operation::MeetingTextSave,
        json!({"name": "glossary", "text": "x"}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "validation");
    assert_eq!(text(&terms), "- **LiteLLM** — heard as “light LLM”");
}

#[tokio::test]
async fn changing_the_meetings_folder_brings_the_glossary_and_tags_along() {
    let e = env();
    let save = |name: &str, text: &str| {
        op(
            &e.core,
            Operation::MeetingTextSave,
            json!({"name": name, "text": text}),
        )
    };
    let root_to = |root: Value| {
        op(
            &e.core,
            Operation::SettingsUpdate,
            json!({"meetings": {"root": root}}),
        )
    };
    save("glossary", "## Me\n**Taylor Morgan**").await.unwrap();
    save("tags", "- `meeting`").await.unwrap();
    // A chosen folder that has a tag list of its own: it is kept, never written over.
    let chosen = e.core.paths.data.join("Chosen");
    std::fs::create_dir(&chosen).unwrap();
    std::fs::write(chosen.join("tags.md"), "- `mine`").unwrap();
    let moved = root_to(chosen.to_string_lossy().into()).await.unwrap();
    assert_eq!(
        moved["texts"],
        json!({"copied": ["glossary.md"], "kept": ["tags.md"], "failed": []})
    );
    assert_eq!(
        text(&chosen.join("glossary.md")),
        "## Me\n**Taylor Morgan**"
    );
    assert_eq!(text(&chosen.join("tags.md")), "- `mine`");
    let glossary = e
        .core
        .request(read(Operation::MeetingText, json!({"name": "glossary"})))
        .await
        .unwrap();
    assert_eq!(glossary["text"], "## Me\n**Taylor Morgan**");
    // Back to the default: the same glossary is nothing to say; the other tag list is kept.
    let back = root_to(Value::Null).await.unwrap();
    assert_eq!(
        back["texts"],
        json!({"copied": [], "kept": ["tags.md"], "failed": []})
    );
    assert_eq!(text(&default_root(&e.core).join("tags.md")), "- `meeting`");
    // Other settings carry no texts.
    let other = op(
        &e.core,
        Operation::SettingsUpdate,
        json!({"meetings": {"waitMin": 20}}),
    )
    .await
    .unwrap();
    assert!(other.get("texts").is_none(), "{other}");
}

#[tokio::test]
async fn a_glossary_that_cannot_be_read_whole_is_never_written_over() {
    let e = env();
    let root = default_root(&e.core);
    std::fs::create_dir_all(&root).unwrap();
    let text_of = |name: &str| {
        e.core
            .request(read(Operation::MeetingText, json!({"name": name})))
    };
    let save = |name: &str, text: &str| {
        op(
            &e.core,
            Operation::MeetingTextSave,
            json!({"name": name, "text": text}),
        )
    };
    // Longer than 100 KB: the first 100 KB, said to be cut; saving over it is refused.
    let long = format!(
        "## Me\n**Taylor Morgan**\n{}",
        "- **Term**\n".repeat(12_000)
    );
    std::fs::write(root.join("glossary.md"), &long).unwrap();
    let cut = text_of("glossary").await.unwrap();
    assert_eq!(cut["cut"], true);
    assert_eq!(cut["text"].as_str().unwrap().len(), 100 * 1024);
    let refused = save("glossary", "## Me\n**Taylor Morgan**")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "too_large", "{refused:?}");
    assert!(refused.message.contains("glossary.md"), "{refused:?}");
    assert_eq!(text(&root.join("glossary.md")), long);
    let tags = root.join("tags.md");
    // A file Connect may not read: an error that names it, and nothing is written over it (mode
    // bits; Windows denies reads through ACLs instead).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(&tags, "- `meeting`\n- `pilot`\n").unwrap();
        std::fs::set_permissions(&tags, std::fs::Permissions::from_mode(0o000)).unwrap();
        let read_error = text_of("tags").await;
        let save_error = save("tags", "").await;
        std::fs::set_permissions(&tags, std::fs::Permissions::from_mode(0o644)).unwrap();
        let read_error = read_error.unwrap_err();
        assert_eq!(read_error.code, "unreadable");
        assert!(read_error.message.contains("tags.md"), "{read_error:?}");
        assert_eq!(save_error.unwrap_err().code, "unreadable");
        assert_eq!(text(&tags), "- `meeting`\n- `pilot`\n");
        std::fs::remove_file(&tags).unwrap();
    }
    // A folder where the file should be.
    std::fs::create_dir(&tags).unwrap();
    assert_eq!(text_of("tags").await.unwrap_err().code, "unreadable");
    assert_eq!(save("tags", "- `x`").await.unwrap_err().code, "unreadable");
    assert!(tags.is_dir());
    // Missing is simply empty, and can be written.
    std::fs::remove_dir(&tags).unwrap();
    assert_eq!(text_of("tags").await.unwrap()["text"], "");
    save("tags", "- `x`").await.unwrap();
    assert_eq!(text(&tags), "- `x`");
}

/// The notes job, a meeting with two documents, the glossary parse and the template choice the
/// UI (Tasks 4 and 5) mirrors. Regenerate with
/// `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
#[tokio::test]
async fn contract_fixtures_match_the_real_meeting_notes() {
    use super::glossary::{parse_glossary, parse_tags, EXAMPLE_GLOSSARY, EXAMPLE_TAGS, TAG_EDGES};
    use super::rules::Rule;
    use super::templates;
    let (runner, gate) = FakeRunner::gated(vec![
        outcome(
            "---\ntitle: Parnell CodeMie conversations syncup — 2026-11-04\ntags: [meeting, parnell]\n---\n# Parnell CodeMie conversations syncup\n\n## TL;DR\n- The demo is ready.\n\n## Action Items\n| Owner | Action | Due | Said at |\n|---|---|---|---|\n| Taylor Morgan | Send the notes | — | [00:20] |",
            json!([{"title": "Send the notes", "owner": "Taylor Morgan", "due": "", "line": 3, "confidence": "high"}]),
        ),
        outcome(
            "# Parnell CodeMie conversations syncup\n\n## Summary\nThe weekly sync: the demo is ready.\n\n## Action items\n- Taylor Morgan · Send the notes",
            json!([{"title": "Send the notes", "owner": "Taylor Morgan", "due": "", "line": 3, "confidence": "high"}]),
        ),
    ]);
    let runner = Arc::new(runner);
    let e = env_with(runner.clone());
    choose_claude(&e.core);
    downloaded(&e, "m-ready").await;
    // Each run waits at the gate: the first one is caught while Claude writes.
    let mut running = None;
    for (template, wishes) in [
        ("meeting-notes", "focus on the pilot"),
        ("short-summary", ""),
    ] {
        make_notes(&e, "m-ready", template, json!({"wishes": wishes}))
            .await
            .unwrap();
        let job = e.core.repo().unwrap().claim(now()).unwrap().unwrap();
        let core = e.core.clone();
        let run = tokio::spawn(async move { core.run_claimed_job(job).await });
        gate.started.notified().await;
        if running.is_none() {
            running = notes_jobs(&e.core)
                .into_iter()
                .find(|j| j.state == "running");
        }
        gate.release.notify_one();
        run.await.unwrap();
    }
    let mut job = serde_json::to_value(running.unwrap()).unwrap();
    assert_eq!(job["payload"]["step"], "Writing notes with Meeting notes");
    job["id"] = "job-notes-1".into();
    job["key"] = "meeting_notes:op-1".into();
    job["dueAt"] = 1_795_000_400.into();
    job["leaseUntil"] = 1_795_000_700.into();
    job["payload"]["startedAt"] = 1_795_000_401.into();
    let home = e.core.home.clone().unwrap();
    let pin = |mut v: Value| -> Value {
        crate::plugins::testkit::pin_paths(&mut v, &[(home.as_path(), "/Users/taylor")]);
        v
    };
    let record = e
        .core
        .repo()
        .unwrap()
        .record(KIND, "m-ready", Some(ACCT), None)
        .unwrap();
    let mut ready = serde_json::to_value(&record).unwrap();
    ready["revision"] = "rev-ready".into();
    ready["updatedAt"] = 1_795_000_900.into();
    ready["data"]["checkedAt"] = 1_795_000_400.into();
    for (i, doc) in ready["data"]["docs"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        doc["createdAt"] = (1_795_000_500 + 60 * i as i64).into();
        doc["updatedAt"] = (1_795_000_500 + 60 * i as i64).into();
    }
    let ready = pin(ready);
    assert_eq!(ready["data"]["state"], "ready");
    assert_eq!(ready["data"]["docs"].as_array().unwrap().len(), 2);
    assert_eq!(ready["data"]["main"], "meeting-notes");

    // The glossary and tag list as Settings › Glossary & tags shows them parsed.
    let glossary = format!("{EXAMPLE_GLOSSARY}- **Jeroen** — heard as “Yeroen”\n");
    let parse = json!({"glossary": glossary, "tags": EXAMPLE_TAGS, "tagEdges": TAG_EDGES,
        "expected": {"glossary": parse_glossary(&glossary), "tags": parse_tags(EXAMPLE_TAGS),
            "tagEdges": parse_tags(TAG_EDGES)}});

    // Which template a meeting uses, and whether notes are made by themselves.
    let local = |id: &str, kind: &str, data: Value| Record {
        id: id.into(),
        kind: kind.into(),
        connection_id: None,
        workspace_id: Some("personal".into()),
        source: "local".into(),
        revision: format!("rev-{id}"),
        updated_at: 1_795_000_000,
        data,
    };
    let rule =
        |id: &str, field: &str, value: &str, template: &str, auto: bool, on: bool, order: i64| {
            local(
                id,
                super::rules::KIND,
                serde_json::to_value(Rule {
                    id: String::new(),
                    field: field.into(),
                    value: value.into(),
                    template: template.into(),
                    auto_notes: auto,
                    on,
                    order,
                    ..Default::default()
                })
                .unwrap(),
            )
        };
    let records = vec![
        local(
            "client",
            templates::KIND,
            json!({"name": "My client recap", "kind": "custom", "blurb": "", "prompt": "Recap {{title}}", "sections": ["summary"], "extractTasks": true, "color": "#C084FC", "icon": "users", "skillPath": null}),
        ),
        rule("r-off", "title", "Parnell", "short-summary", true, false, 0),
        rule(
            "r-standup",
            "title",
            "stand-up",
            "short-summary",
            false,
            true,
            1,
        ),
        rule(
            "r-parnell",
            "org",
            "parnell",
            "meeting-notes",
            true,
            true,
            2,
        ),
        rule("r-pair", "people", "2", "client", false, true, 3),
        rule(
            "r-boss",
            "organizer",
            "priya",
            "deleted-template",
            false,
            true,
            4,
        ),
    ];
    let settings = MeetingSettings {
        default_template: "client".into(),
        ..Default::default()
    };
    let all = templates::all(&records);
    let rules: Vec<Rule> = records
        .iter()
        .filter_map(super::rules::from_record)
        .collect();
    let person =
        |name: &str, address: &str| json!({"name": name, "address": address, "type": "required"});
    let cases = [
        (
            "chosen for the meeting",
            json!({"title": "Parnell stand-up", "attendees": [person("Jeroen de Vries", "jeroen@parnell.com")]}),
            json!({"template": "short-summary", "auto": null}),
        ),
        (
            "title rule",
            json!({"title": "Daily stand-up", "attendees": [person("Sam", "sam@epam.com"), person("Ann", "ann@epam.com"), person("Lee", "lee@epam.com")]}),
            Value::Null,
        ),
        (
            "company rule makes notes automatically",
            json!({"title": "Weekly sync", "organizer": person("Jeroen de Vries", "jeroen@parnell.com"), "attendees": [person("Taylor Morgan", "taylor@epam.com")]}),
            Value::Null,
        ),
        (
            "the meeting says no",
            json!({"title": "Weekly sync", "attendees": [person("Anouk Bakker", "anouk@parnell.com"), person("Taylor Morgan", "taylor@epam.com"), person("Sam", "sam@epam.com")]}),
            json!({"template": null, "auto": false}),
        ),
        (
            "people count",
            json!({"title": "1:1", "organizer": person("Sam", "sam@epam.com"), "attendees": [person("Taylor Morgan", "taylor@epam.com")]}),
            Value::Null,
        ),
        (
            "rule template gone",
            json!({"title": "Budget", "organizer": person("Priya Raman", "priya@epam.com"), "attendees": [person("A", "a@epam.com"), person("B", "b@epam.com")]}),
            Value::Null,
        ),
        (
            "default",
            json!({"title": "Lunch and learn", "attendees": []}),
            json!({"template": null, "auto": true}),
        ),
    ];
    let cases: Vec<Value> = cases
        .into_iter()
        .map(|(name, event, own)| {
            let m = MeetingRecord {
                template: own["template"].as_str().map(String::from),
                auto: own["auto"].as_bool(),
                ..Default::default()
            };
            let (t, why) = templates::resolve(&m, &event, &rules, &settings, &all);
            let (auto, _) = super::rules::auto_notes(m.auto, &event, &rules, &settings);
            let mut expected = why.to_json();
            expected["template"] = t.id.into();
            expected["auto"] = auto.into();
            json!({"name": name, "event": event, "meeting": own, "expected": expected})
        })
        .collect();
    let expected: Vec<(&str, &str)> = cases
        .iter()
        .map(|c| {
            (
                c["expected"]["template"].as_str().unwrap(),
                c["expected"]["why"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        expected,
        vec![
            ("short-summary", "meeting"),
            ("short-summary", "rule"),
            ("meeting-notes", "rule"),
            ("meeting-notes", "rule"),
            ("client", "rule"),
            ("client", "default"),
            ("client", "default"),
        ]
    );
    assert_eq!(cases[2]["expected"]["auto"], true);
    assert_eq!(cases[3]["expected"]["auto"], false);
    assert_eq!(cases[6]["expected"]["auto"], true);
    let rule_cases = json!({"settings": {"meetings": serde_json::to_value(&settings).unwrap()},
        "records": records, "noteTemplates": all, "cases": cases});

    crate::plugins::testkit::contract_fixture("meeting-notes-job.json", &job);
    crate::plugins::testkit::contract_fixture("meeting-ready.json", &ready);
    crate::plugins::testkit::contract_fixture("glossary-parse.json", &parse);
    crate::plugins::testkit::contract_fixture("meeting-rules-cases.json", &rule_cases);
    // `noteTemplates` as a snapshot carries it with no template of the person's own.
    let snapshot = e
        .core
        .request(read(Operation::Snapshot, json!({})))
        .await
        .unwrap();
    assert_eq!(
        snapshot["snapshot"]["noteTemplates"],
        serde_json::to_value(templates::all(&[])).unwrap()
    );
    crate::plugins::testkit::contract_fixture(
        "note-templates.json",
        &snapshot["snapshot"]["noteTemplates"],
    );
}

#[tokio::test]
async fn deleted_tasks_stay_deleted_when_notes_are_made_again() {
    let found = json!([
        {"title": "Send the notes", "owner": "Taylor Morgan", "due": "", "line": 3, "confidence": "high"},
        {"title": "Prepare the demo", "owner": "Marek Novak", "due": "", "line": 1, "confidence": "high"}
    ]);
    // The second run finds the same two, one of them twice.
    let again = json!([
        {"title": "Send the notes", "owner": "Taylor Morgan", "due": "", "line": 3, "confidence": "high"},
        {"title": "Send the notes today", "owner": "Taylor Morgan", "due": "", "line": 3, "confidence": "high"},
        {"title": "Prepare the demo", "owner": "Marek Novak", "due": "", "line": 1, "confidence": "high"}
    ]);
    let n = notes_env(vec![outcome("# Notes", found), outcome("# Summary", again)]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert_eq!(tasks_of(&e.core, "m1").len(), 2);
    // The demo task was wrong: deleted, its line is remembered on the meeting.
    let wrong = tasks_of(&e.core, "m1")
        .into_iter()
        .find(|t| t.data["line"] == 1)
        .unwrap();
    let deleted = op(&e.core, Operation::TaskDelete, json!({"id": wrong.id}))
        .await
        .unwrap();
    assert_eq!(meeting(&e.core, "m1").removed_lines, vec![1]);
    // Another summary finds the same tasks: nothing comes back, nothing is doubled.
    make_notes(e, "m1", "short-summary", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let left = tasks_of(&e.core, "m1");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].data["line"], 3);
    let log = text(&dir.join("run.log"));
    assert!(
        log.contains(
            "Tasks: 1 task already on the board, 1 task you deleted before, not added again"
        ),
        "{log}"
    );
    // Undo still brings the deleted task back.
    let mut body = deleted["body"].clone();
    body["id"] = wrong.id.clone().into();
    op(&e.core, Operation::TaskSave, body).await.unwrap();
    let back = tasks_of(&e.core, "m1");
    assert_eq!(back.len(), 2);
    assert_eq!(back[0].data["text"], "Prepare the demo");
}

#[tokio::test]
async fn history_copies_never_overwrite_an_archived_document() {
    let n = notes_env(vec![
        outcome("# A1", json!([])),
        outcome("# A2", json!([])),
        outcome("# A3", json!([])),
    ]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    // Deleted: its text is archived in notes-history/ under the time it was written.
    op(
        &e.core,
        Operation::MeetingDoc,
        json!({"meetingId": "m1", "docId": "meeting-notes", "action": "delete", "baseVersion": 1, "baseRev": 1}),
    )
    .await
    .unwrap();
    // The same template twice more within the same minute: the replaced version gets its own
    // history file next to the archived one.
    for _ in 0..2 {
        make_notes(e, "m1", "meeting-notes", json!({}))
            .await
            .unwrap();
        run_jobs(&e.core).await;
    }
    assert_eq!(text(&dir.join("notes.md")), "# A3");
    let mut history: Vec<String> = std::fs::read_dir(dir.join("notes-history"))
        .unwrap()
        .map(|f| text(&f.unwrap().path()))
        .collect();
    history.sort();
    assert_eq!(history, vec!["# A1", "# A2"]);
    let kept = meeting(&e.core, "m1").docs[0].versions[0]
        .file
        .clone()
        .unwrap();
    assert_eq!(text(&dir.join(kept)), "# A2");
}

#[tokio::test]
async fn save_and_notes_failures_are_kept_apart() {
    let n = notes_env(vec![
        outcome("# A", json!([])),
        Err(AiError::new(ErrorClass::NeedsLogin)),
        outcome("# A again", json!([])),
    ]);
    let e = &n.e;
    downloaded(e, "m1").await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let download = || {
        op(
            &e.core,
            Operation::MeetingDownload,
            json!({"meetingId": "m1"}),
        )
    };
    // Download again fails on a meeting with notes: a save error, no notes error.
    let content = content_url(ONLINE, "t1");
    e.graph.fail(
        &content,
        WorkspaceError::new("throttled", "Too many requests."),
    );
    download().await.unwrap();
    run_jobs(&e.core).await;
    let m = meeting(&e.core, "m1");
    assert_eq!(m.state, MeetingState::Ready);
    assert_eq!(m.save_error.as_ref().unwrap().code, "throttled");
    assert!(m.notes_error.is_none(), "not a notes failure");
    // A notes run that fails: the notes error; the save error is left as it was.
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let m = meeting(&e.core, "m1");
    assert_eq!(m.notes_error.as_ref().unwrap().code, "needs_login");
    assert_eq!(m.save_error.as_ref().unwrap().code, "throttled");
    // Download again works: only the save error goes.
    e.graph.answer_text(&content, VTT);
    download().await.unwrap();
    run_jobs(&e.core).await;
    let m = meeting(&e.core, "m1");
    assert!(m.save_error.is_none());
    assert_eq!(m.notes_error.as_ref().unwrap().code, "needs_login");
    // Notes that work: the notes error goes.
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let m = meeting(&e.core, "m1");
    assert!(m.notes_error.is_none() && m.save_error.is_none());
}

/// A meeting that ended 15 minutes ago, found in Teams, whose first save fails with `code`.
async fn found_but_not_saved(e: &Env, code: &str) -> i64 {
    let record = ended("m1", 15, json!({}));
    let created = rfc(graph::timestamp(record.data["start"].as_str().unwrap()) + 60);
    put(&e.core, record);
    teams(&e.graph, &created, VTT);
    e.graph.fail(
        &content_url(ONLINE, "t1"),
        WorkspaceError::new(code, "Teams didn’t answer."),
    );
    let at = now();
    super::round::meetings_round_at(&e.core, at).unwrap();
    run_jobs(&e.core).await;
    let m = meeting(&e.core, "m1");
    assert_eq!(m.state, MeetingState::Available);
    assert_eq!(m.save_error.as_ref().unwrap().code, code);
    at
}

#[tokio::test]
async fn notes_asked_for_while_a_save_fails_follow_the_next_save_once() {
    let n = notes_env(vec![outcome("# Decisions", json!([]))]);
    let e = &n.e;
    let at = found_but_not_saved(e, "throttled").await;
    // Make notes with a template and wishes: its save fails the same way; the request is kept.
    make_notes(
        e,
        "m1",
        "short-summary",
        json!({"wishes": "Only the decisions", "findTasks": false}),
    )
    .await
    .unwrap();
    let ran = run_jobs(&e.core).await;
    assert_eq!(ran[0].kind, "meeting_notes");
    assert_eq!(ran[0].state, "failed");
    let pending = meeting(&e.core, "m1").pending_notes.unwrap();
    assert_eq!(
        (
            pending.template_id.as_str(),
            pending.wishes.as_str(),
            pending.find_tasks
        ),
        ("short-summary", "Only the decisions", false)
    );
    assert!(n.runner.calls().is_empty());
    // Teams answers: the round's next save works and queues exactly those notes.
    e.graph.answer_text(&content_url(ONLINE, "t1"), VTT);
    super::round::meetings_round_at(&e.core, at + 600).unwrap();
    let ran = run_jobs_ahead(&e.core, 600).await;
    let notes: Vec<&Job> = ran.iter().filter(|j| j.kind == "meeting_notes").collect();
    assert_eq!(notes.len(), 1, "{ran:#?}");
    assert_eq!(notes[0].state, "succeeded", "{:?}", notes[0]);
    assert_eq!(notes[0].payload["templateId"], "short-summary");
    assert_eq!(notes[0].payload["wishes"], "Only the decisions");
    assert_eq!(notes[0].payload["findTasks"], false);
    assert_eq!(notes[0].payload["auto"], false);
    let m = meeting(&e.core, "m1");
    assert_eq!(m.state, MeetingState::Ready);
    assert!(m.pending_notes.is_none() && m.save_error.is_none());
    assert_eq!(m.docs[0].template, "short-summary");
    assert_eq!(m.docs[0].wishes.as_deref(), Some("Only the decisions"));
    // Later rounds queue nothing more.
    for later in [1200, 1800] {
        super::round::meetings_round_at(&e.core, at + later).unwrap();
        run_jobs_ahead(&e.core, later).await;
    }
    assert_eq!(notes_jobs(&e.core).len(), 2);
    assert_eq!(n.runner.calls().len(), 1);
}

#[tokio::test]
async fn a_permanent_save_failure_shows_and_keeps_no_hidden_notes() {
    let n = notes_env(vec![outcome("# Automatic", json!([]))]);
    let e = &n.e;
    // Notes are made automatically for every meeting, at once.
    op(
        &e.core,
        Operation::SettingsUpdate,
        json!({"meetings": {"autoNotes": "all", "waitMin": 0, "skipShort": false}}),
    )
    .await
    .unwrap();
    // The chosen meetings folder is gone: every save fails until the person chooses it again.
    let chosen = e.core.paths.data.join("Chosen");
    std::fs::create_dir(&chosen).unwrap();
    op(
        &e.core,
        Operation::SettingsUpdate,
        json!({"meetings": {"root": chosen.to_string_lossy()}}),
    )
    .await
    .unwrap();
    std::fs::remove_dir(&chosen).unwrap();
    let record = ended("m1", 15, json!({}));
    let created = rfc(graph::timestamp(record.data["start"].as_str().unwrap()) + 60);
    put(&e.core, record);
    teams(&e.graph, &created, VTT);
    super::round::meetings_round_at(&e.core, now()).unwrap();
    run_jobs(&e.core).await;
    make_notes(e, "m1", "short-summary", json!({"wishes": "x"}))
        .await
        .unwrap();
    let ran = run_jobs(&e.core).await;
    assert_eq!(ran[0].error_code.as_deref(), Some("folder_unwritable"));
    let m = meeting(&e.core, "m1");
    assert_eq!(m.save_error.as_ref().unwrap().code, "folder_unwritable");
    assert!(m.pending_notes.is_none(), "no hidden request");
    // The folder is back and Try again saves it: the failed run doesn't count as notes made,
    // so the automatic notes the setting asks for are made.
    std::fs::create_dir(&chosen).unwrap();
    op(
        &e.core,
        Operation::MeetingDownload,
        json!({"meetingId": "m1"}),
    )
    .await
    .unwrap();
    let ran = run_jobs(&e.core).await;
    let notes: Vec<&Job> = ran.iter().filter(|j| j.kind == "meeting_notes").collect();
    assert_eq!(notes.len(), 1, "{ran:#?}");
    assert_eq!(notes[0].key, "meeting_notes:auto:m1");
    assert_eq!(notes[0].state, "succeeded");
    assert_eq!(meeting(&e.core, "m1").state, MeetingState::Ready);
}

/// The texts in `notes-history/`, sorted.
fn history_texts(dir: &Path) -> Vec<String> {
    let mut texts: Vec<String> = std::fs::read_dir(dir.join("notes-history"))
        .map(|entries| entries.map(|f| text(&f.unwrap().path())).collect())
        .unwrap_or_default();
    texts.sort();
    texts
}

#[tokio::test]
async fn notes_never_overwrite_a_document_the_meeting_does_not_know() {
    // Signed out and back in: the folder is reused, the new record knows no documents.
    let n = notes_env(vec![
        outcome("# New notes", json!([])),
        outcome("# New summary", json!([])),
    ]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    std::fs::write(dir.join("notes.md"), "# My notes, edited by hand").unwrap();
    std::fs::write(dir.join("notes.short-summary.md"), "# My old summary").unwrap();
    assert!(meeting(&e.core, "m1").docs.is_empty());
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    let ran = run_jobs(&e.core).await;
    assert_eq!(ran[0].state, "succeeded", "{ran:?}");
    assert_eq!(text(&dir.join("notes.md")), "# New notes");
    assert_eq!(history_texts(&dir), vec!["# My notes, edited by hand"]);
    let log = text(&dir.join("run.log"));
    assert!(
        log.contains("notes.md was already in the folder: kept as notes-history/"),
        "{log}"
    );
    // A second template's file, unique among the meeting's documents but already on disk.
    make_notes(e, "m1", "short-summary", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert_eq!(text(&dir.join("notes.short-summary.md")), "# New summary");
    assert_eq!(
        history_texts(&dir),
        vec!["# My notes, edited by hand", "# My old summary"]
    );
}

#[tokio::test]
async fn choosing_the_main_document_never_overwrites_an_unknown_file_and_rolls_back() {
    let n = notes_env(vec![outcome("# A", json!([])), outcome("# B", json!([]))]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    for template in ["meeting-notes", "short-summary"] {
        make_notes(e, "m1", template, json!({})).await.unwrap();
        run_jobs(&e.core).await;
    }
    let main = |id: &str| {
        op(
            &e.core,
            Operation::MeetingDoc,
            json!({"meetingId": "m1", "action": "main", "docId": id}),
        )
    };
    // The old main document can't be renamed (a folder has its name): nothing changes, and no
    // hidden swap file is left behind.
    std::fs::create_dir(dir.join("notes.meeting-notes.md")).unwrap();
    let failed = main("short-summary").await.unwrap_err();
    assert_eq!(failed.code, "folder_unwritable", "{failed:?}");
    assert!(!dir.join(".notes.md.swap").exists());
    assert_eq!(text(&dir.join("notes.md")), "# A");
    assert_eq!(text(&dir.join("notes.short-summary.md")), "# B");
    assert_eq!(
        meeting(&e.core, "m1").main.as_deref(),
        Some("meeting-notes")
    );
    // A file the meeting doesn't know has that name: it is kept in notes-history/ first.
    std::fs::remove_dir(dir.join("notes.meeting-notes.md")).unwrap();
    std::fs::write(dir.join("notes.meeting-notes.md"), "# Mine").unwrap();
    main("short-summary").await.unwrap();
    assert_eq!(text(&dir.join("notes.md")), "# B");
    assert_eq!(text(&dir.join("notes.meeting-notes.md")), "# A");
    assert_eq!(history_texts(&dir), vec!["# Mine"]);
    assert!(!dir.join(".notes.md.swap").exists());
}

#[tokio::test]
async fn a_failure_after_the_document_is_written_says_so() {
    let n = notes_env(vec![
        outcome("# Old", json!([])),
        outcome("# New", json!([])),
    ]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    // The data folder goes read-only right after notes.md is written.
    super::notes_job::FAIL_AFTER_WRITE.with(|f| f.set(true));
    let job = e.core.repo().unwrap().claim(now()).unwrap().unwrap();
    e.core.clone().run_claimed_job(job).await;
    assert_eq!(text(&dir.join("notes.md")), "# New");
    let log = text(&dir.join("run.log"));
    let last = log.trim_end().rsplit("\n\n").next().unwrap();
    assert!(last.contains("Meeting notes · failed"), "{log}");
    assert!(
        last.contains("notes.md has the new notes, but Connect couldn’t record them."),
        "{last}"
    );
    assert!(!last.contains("not changed"), "{last}");
    // The record still names version 1: making notes again sets it right.
    assert_eq!(meeting(&e.core, "m1").docs[0].version, 1);
}

#[tokio::test]
async fn plugins_hear_transcribed_then_minutes_written() {
    use crate::workspace::plugin_data::tests::Heard;
    let n = notes_env(vec![
        outcome(
            "# Sync\n\n## Summary\n\nThe pilot starts.\n\n## Decisions\n\n- Start the pilot\n",
            json!([]),
        ),
        outcome(
            "# Sync\n\n## Summary\n\nThe pilot starts in May.\n",
            json!([]),
        ),
    ]);
    let e = &n.e;
    let heard = Arc::new(Heard::default());
    e.core.set_event_sink(heard.clone());
    downloaded(e, "m1").await;
    let told = heard.of("transcribed");
    assert_eq!(
        told,
        [json!({"call": FOLDER, "stamp": "2026-11-04_160426", "ok": true})]
    );
    assert!(heard.of("minutes_written").is_empty());
    // The first main document: written, not rewritten, with its minutes.
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let told = heard.of("minutes_written");
    assert_eq!(told.len(), 1, "{told:?}");
    let w = &told[0];
    assert_eq!(w["call"], FOLDER);
    assert_eq!(w["id"], format!("call:{FOLDER}"));
    assert_eq!(w["link"], format!("echo://call/{FOLDER}"));
    assert_eq!(w["rewritten"], false);
    assert_eq!(w["minutes"]["summary"], "The pilot starts.");
    assert_eq!(w["minutes"]["decisions"], json!(["Start the pilot"]));
    assert_eq!(w["revision"].as_str().unwrap().len(), 16);
    // Made again: rewritten, a new revision.
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let told = heard.of("minutes_written");
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(told[1]["rewritten"], true);
    assert_ne!(told[1]["revision"], told[0]["revision"]);
}

#[tokio::test]
async fn notes_job_syncs_to_knowledge_for_make_notes_rule_and_default_setting() {
    use crate::workspace::plugin_data::tests::Heard;
    use crate::workspace::plugin_data::{CheckAnswer, CheckDef, PluginCaller};
    use futures_util::future::BoxFuture;
    use std::sync::Mutex;

    /// Records plugin calls. Checks: `check_defs` answers from `checks`, and each `ask_check`
    /// is recorded as `(plugin, id, value)` and answered from `check_answers` (else an `Error`).
    struct RecordedPluginCalls {
        calls: Mutex<Vec<(String, String, Value)>>,
        next_state: Mutex<&'static str>,
        checks: Mutex<std::collections::HashMap<(String, String), CheckDef>>,
        check_answers: Mutex<std::collections::HashMap<(String, String), CheckAnswer>>,
        check_calls: Mutex<Vec<(String, String, String)>>,
    }
    impl Default for RecordedPluginCalls {
        fn default() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                next_state: Mutex::new("saved"),
                checks: Mutex::default(),
                check_answers: Mutex::default(),
                check_calls: Mutex::default(),
            }
        }
    }
    impl PluginCaller for RecordedPluginCalls {
        fn ask_check(
            &self,
            plugin: &str,
            id: &str,
            value: &str,
            _cancel: tokio_util::sync::CancellationToken,
        ) -> BoxFuture<'static, Option<CheckAnswer>> {
            self.check_calls
                .lock()
                .unwrap()
                .push((plugin.into(), id.into(), value.into()));
            let answer = self
                .check_answers
                .lock()
                .unwrap()
                .get(&(plugin.to_string(), id.to_string()))
                .cloned()
                .unwrap_or_else(|| CheckAnswer::error("the plugin is not available"));
            Box::pin(async move { Some(answer) })
        }

        fn check_defs(&self, plugin: &str, id: &str) -> Option<CheckDef> {
            self.checks
                .lock()
                .unwrap()
                .get(&(plugin.to_string(), id.to_string()))
                .cloned()
        }

        fn call_plugin(
            &self,
            plugin: &str,
            command: &str,
            args: Value,
        ) -> BoxFuture<'static, std::result::Result<Value, String>> {
            self.calls
                .lock()
                .unwrap()
                .push((plugin.into(), command.into(), args.clone()));
            let state = *self.next_state.lock().unwrap();
            if args["vaults"] == json!([]) {
                return Box::pin(async { Ok(json!({"saved": []})) });
            }
            Box::pin(async move {
                Ok(json!({
                    "state": state,
                    "path": "knowledge/notes/sync.md",
                    "saved": [{"state": state, "path": "knowledge/notes/sync.md"}],
                }))
            })
        }
    }

    let n = notes_env(vec![
        outcome("# Sync\n\n## Summary\n\nRun 1.\n", json!([])),
        outcome("# Sync\n\n## Summary\n\nRun 2.\n", json!([])),
        outcome("# Sync\n\n## Summary\n\nRun 3.\n", json!([])),
        outcome("# Sync\n\n## Summary\n\nRun 4.\n", json!([])),
        outcome("# Sync\n\n## Summary\n\nRun 5.\n", json!([])),
    ]);
    let e = &n.e;
    let recorded = Arc::new(RecordedPluginCalls::default());
    let heard = Arc::new(Heard::default());
    e.core.set_plugin_caller(recorded.clone());
    e.core.set_event_sink(heard.clone());

    let dir = downloaded(e, "m1").await;

    // 1. Unconfigured Knowledge (`PluginDefault`) does not call `save_minutes` directly; plugins still hear `minutes_written`.
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert!(recorded.calls.lock().unwrap().is_empty());
    assert_eq!(heard.of("minutes_written").len(), 1);

    // 2. Explicit per-run knowledgeVault passes `replace: false` and `setChoice: true` even when main notes already exist.
    make_notes(
        e,
        "m1",
        "meeting-notes",
        json!({
            "knowledgeVault": "ai-twin-knowledge",
            "knowledgeTranscriptMode": "raw_link",
            "knowledgeCompileTopics": true,
        }),
    )
    .await
    .unwrap();
    run_jobs(&e.core).await;
    {
        let calls = recorded.calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert_eq!(calls[0].0, "obsidian");
        assert_eq!(calls[0].1, "save_minutes");
        assert_eq!(calls[0].2["vaults"], json!(["ai-twin-knowledge"]));
        assert_eq!(calls[0].2["replace"], false);
        assert_eq!(calls[0].2["setChoice"], true);
        assert_eq!(calls[0].2["transcriptMode"], "raw_link");
        assert_eq!(calls[0].2["compileTopics"], true);
    }
    assert!(text(&dir.join("run.log"))
        .contains("Knowledge: saved to ai-twin-knowledge (knowledge/notes/sync.md)"));

    // 3. Rule with knowledgeVault routes matching meetings with `replace: false` + `setChoice: true`, and logs `kept` hand-edited notes.
    *recorded.next_state.lock().unwrap() = "kept";
    let saved_rule = op(
        &e.core,
        Operation::MeetingRuleSave,
        json!({
            "field": "title",
            "value": "Parnell",
            "template": "meeting-notes",
            "autoNotes": true,
            "knowledgeVault": "client-vault",
            "on": true,
        }),
    )
    .await
    .unwrap();
    let rule_id = saved_rule["id"].as_str().unwrap().to_string();
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    {
        let calls = recorded.calls.lock().unwrap();
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert_eq!(calls[1].2["vaults"], json!(["client-vault"]));
        assert_eq!(calls[1].2["replace"], false);
        assert_eq!(calls[1].2["setChoice"], true);
    }
    let log = text(&dir.join("run.log"));
    assert!(
        log.contains("Knowledge: kept hand-edited note in client-vault (knowledge/notes/sync.md)"),
        "{log}"
    );

    // 4. Explicit "off" on `meeting_notes` records `choice = "none"` (`vaults: []`, `setChoice: true`) before `minutes_written`.
    op(
        &e.core,
        Operation::SettingsUpdate,
        json!({"meetings": {"defaultKnowledgeVault": "ai-twin-knowledge"}}),
    )
    .await
    .unwrap();
    make_notes(e, "m1", "meeting-notes", json!({"knowledgeVault": "off"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    {
        let calls = recorded.calls.lock().unwrap();
        assert_eq!(calls.len(), 3, "{calls:?}");
        assert_eq!(calls[2].0, "obsidian");
        assert_eq!(calls[2].1, "save_minutes");
        assert_eq!(
            calls[2].2,
            json!({"call": FOLDER, "vaults": [], "setChoice": true})
        );
    }

    // 5. Explicit "off" on matching rule also records `choice = "none"` (`vaults: []`, `setChoice: true`).
    op(
        &e.core,
        Operation::MeetingRuleSave,
        json!({
            "id": rule_id,
            "knowledgeVault": "off",
        }),
    )
    .await
    .unwrap();
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    {
        let calls = recorded.calls.lock().unwrap();
        assert_eq!(calls.len(), 4, "{calls:?}");
        assert_eq!(
            calls[3].2,
            json!({"call": FOLDER, "vaults": [], "setChoice": true})
        );
    }
    assert_eq!(heard.of("minutes_written").len(), 5);
}

// ---------------------------------------------------------------- sources (Task 8)

const STAMP: &str = "2026-11-04_140000";

/// Meeting Recorder turns the recording feature on.
struct RecordingOn;
impl crate::workspace::plugin_data::PluginCaller for RecordingOn {
    fn call_plugin(
        &self,
        _plugin: &str,
        _command: &str,
        _args: Value,
    ) -> futures_util::future::BoxFuture<'static, std::result::Result<Value, String>> {
        Box::pin(async { Ok(json!({})) })
    }
    fn features(&self) -> std::collections::BTreeSet<String> {
        ["recording".to_string()].into()
    }
}

fn recording_on(core: &Core) {
    if !core.feature_active("recording") {
        core.set_plugin_caller(Arc::new(RecordingOn));
    }
}

/// The meeting's own switch: notes by themselves, however long ago it ended.
async fn auto_on(e: &Env, id: &str) {
    op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": id, "auto": true}),
    )
    .await
    .unwrap();
}

/// Notes by themselves for every meeting, at once, short ones too.
async fn auto_all(e: &Env) {
    op(
        &e.core,
        Operation::SettingsUpdate,
        json!({"meetings": {"autoNotes": "all", "waitMin": 0, "skipShort": false}}),
    )
    .await
    .unwrap();
}

/// Records part `STAMP` of meeting `id` (ready) with recording on: one line before Teams
/// started, one that Teams heard too. Answers the meeting folder.
fn record_part(e: &Env, id: &str) -> PathBuf {
    recording_on(&e.core);
    record_part_as_is(e, id)
}

/// [`record_part`] without turning recording on.
fn record_part_as_is(e: &Env, id: &str) -> PathBuf {
    let start = graph::timestamp(START);
    let dir = e.core.recording_folder(id).unwrap();
    e.core.recording_part_started(id, STAMP, start).unwrap();
    e.core
        .recording_part_stopped(id, STAMP, start + 600, crate::recording::StopReason::User)
        .unwrap();
    let ms = |s: i64| (start + s) * 1000;
    let teams_at = graph::timestamp(CREATED) - start;
    let out = dir.join("recording").join(STAMP);
    std::fs::create_dir_all(&out).unwrap();
    let segs = json!([
        {"start": ms(10), "end": ms(18), "track": "remote", "voice": 1, "name": "Speaker 1",
            "nameFrom": "unknown", "text": "Please send the deck to Anna by Friday.", "lang": "en"},
        {"start": ms(teams_at + 1), "end": ms(teams_at + 4), "track": "remote", "voice": 1,
            "name": "Speaker 1", "nameFrom": "unknown", "text": "Welcome to the sync.", "lang": "en"},
    ]);
    std::fs::write(out.join("segments.json"), segs.to_string()).unwrap();
    std::fs::write(
        out.join("speakers.json"),
        json!({"me": "Taylor Morgan", "voices": [{"voice": 1, "name": "Speaker 1",
            "nameFrom": "unknown", "ringVotes": {}}]})
        .to_string(),
    )
    .unwrap();
    e.core.recording_transcribed(id, STAMP, None).unwrap();
    dir
}

fn connection(core: &Core) -> Connection {
    core.repo().unwrap().connection(ACCT).unwrap()
}

/// The wait for Teams' transcript is over.
fn end_wait(core: &Core, id: &str) {
    let r = core.repo().unwrap();
    let mut stored = r.record(KIND, id, Some(ACCT), None).unwrap();
    stored.data["waitTeamsUntil"] = json!(now() - 1);
    drop(r);
    core.repo().unwrap().put_record(&stored).unwrap();
}

fn task_line(title: &str, line: usize, same_as: &str) -> Value {
    json!({"title": title, "owner": "Taylor Morgan", "due": "", "line": line,
        "confidence": "high", "sameAs": same_as})
}

#[tokio::test]
async fn model_same_as_attaches_evidence_not_a_task() {
    let n = notes_env(vec![outcome(
        "# Sync",
        json!([task_line("Send the notes", 3, "")]),
    )]);
    let e = &n.e;
    downloaded(e, "m1").await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let first = tasks_of(&e.core, "m1");
    assert_eq!(first.len(), 1);
    let id = first[0].id.clone();
    // The recording's run: the model names the task already on the board.
    let dir = record_part(e, "m1");
    n.runner.push_json(json!({"notesMarkdown": "# Sync again", "tasks": json!([task_line("Share the meeting notes", 0, &id)])}));
    make_notes(e, "m1", "meeting-notes", json!({"source": "recording"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let calls = n.runner.calls();
    let input = &calls.last().unwrap().input;
    assert_eq!(input["board"][0]["id"], json!(id), "{input:#}");
    let tasks = tasks_of(&e.core, "m1");
    assert_eq!(tasks.len(), 1, "no second task: {tasks:#?}");
    assert_eq!(
        tasks[0].data["evidence"],
        json!([{"source": "recording", "at": 0.0, "quote": "Please send the deck to Anna by Friday."}])
    );
    assert!(text(&dir.join("run.log"))
        .contains("Matched 1 task already on your board; not added again."));
    let m = meeting(&e.core, "m1");
    assert_eq!(m.docs[0].source.as_deref(), Some("recording"));
}

#[tokio::test]
async fn fuzzy_guard_catches_what_the_model_missed() {
    let n = notes_env(vec![outcome(
        "# Sync",
        json!([task_line("Send the deck to Anna by Friday", 3, "")]),
    )]);
    let e = &n.e;
    downloaded(e, "m1").await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let dir = record_part(e, "m1");
    n.runner.push_json(json!({"notesMarkdown": "# Again", "tasks": json!([task_line("send deck to Anna", 0, "")])}));
    make_notes(e, "m1", "meeting-notes", json!({"source": "combined"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let tasks = tasks_of(&e.core, "m1");
    assert_eq!(tasks.len(), 1, "{tasks:#?}");
    assert_eq!(tasks[0].data["evidence"][0]["source"], "combined");
    assert!(text(&dir.join("run.log"))
        .contains("Matched 1 task already on your board; not added again."));
    assert!(dir.join("transcript.combined.md").is_file());
}

#[tokio::test]
async fn teams_task_ids_are_unchanged() {
    use sha2::{Digest, Sha256};
    let n = notes_env(vec![
        outcome("# Sync", json!([task_line("Send the notes", 3, "")])),
        outcome("# Sync", json!([task_line("Book the room", 2, "")])),
    ]);
    let e = &n.e;
    downloaded(e, "m1").await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let old = |line: usize| {
        let hash = Sha256::digest(format!("m1\n{line}").as_bytes());
        let hex: String = hash.iter().take(12).map(|b| format!("{b:02x}")).collect();
        format!("notes-{hex}")
    };
    let tasks = tasks_of(&e.core, "m1");
    assert_eq!(tasks[0].id, old(3));
    assert!(tasks[0].data.get("source").is_none());
    // With a recording there, Teams' tasks keep their ids.
    record_part(e, "m1");
    make_notes(e, "m1", "meeting-notes", json!({"source": "teams"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let ids: Vec<String> = tasks_of(&e.core, "m1")
        .iter()
        .map(|t| t.id.clone())
        .collect();
    assert_eq!(ids, vec![old(2), old(3)]);
    assert_ne!(
        notes::task_id_for("m1", notes::Source::Recording, 3),
        old(3)
    );
    assert_eq!(notes::task_id_for("m1", notes::Source::Teams, 3), old(3));
}

#[tokio::test]
async fn auto_notes_wait_for_teams_then_use_combined() {
    let n = notes_env(vec![outcome("# Both", json!([]))]);
    let e = &n.e;
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    auto_on(e, "m1").await;
    record_part(e, "m1");
    let m = meeting(&e.core, "m1");
    let until = m.wait_teams_until.expect("waits for Teams");
    assert!(until > now() + 14 * 60 && until <= now() + 15 * 60);
    assert!(notes_jobs(&e.core).is_empty(), "waits");
    assert_eq!(notes_job::auto_source(&m, now()), None);
    assert_eq!(
        notes_job::auto_source(&m, until),
        Some(notes::Source::Recording)
    );
    // Teams' transcript comes within the wait: Best of both.
    teams(&e.graph, CREATED, VTT);
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": "m1"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let jobs = notes_jobs(&e.core);
    assert_eq!(jobs.len(), 1, "{jobs:#?}");
    assert_eq!(jobs[0].payload["source"], "combined");
    assert_eq!(jobs[0].state, "succeeded", "{:?}", jobs[0]);
    let m = meeting(&e.core, "m1");
    assert_eq!(m.docs[0].source.as_deref(), Some("combined"));
    assert!(m.docs[0]
        .source_note
        .as_deref()
        .unwrap()
        .starts_with("Teams + "));
}

#[tokio::test]
async fn auto_notes_after_wait_use_recording() {
    let n = notes_env(vec![outcome("# Recorded", json!([]))]);
    let e = &n.e;
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    auto_on(e, "m1").await;
    record_part(e, "m1");
    assert!(notes_jobs(&e.core).is_empty());
    end_wait(&e.core, "m1");
    e.core.auto_notes_after_save(&connection(&e.core), "m1");
    run_jobs(&e.core).await;
    let jobs = notes_jobs(&e.core);
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].payload["source"], "recording");
    assert_eq!(jobs[0].state, "succeeded", "{:?}", jobs[0]);
    let m = meeting(&e.core, "m1");
    assert_eq!(m.docs[0].source.as_deref(), Some("recording"));
    let calls = n.runner.calls();
    assert!(calls[0].input["transcript"]
        .as_str()
        .unwrap()
        .contains("Please send the deck to Anna by Friday."));
}

#[tokio::test]
async fn late_teams_transcript_sets_the_banner_not_a_rerun() {
    let n = notes_env(vec![outcome("# Recorded", json!([]))]);
    let e = &n.e;
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    auto_on(e, "m1").await;
    record_part(e, "m1");
    end_wait(&e.core, "m1");
    e.core.auto_notes_after_save(&connection(&e.core), "m1");
    run_jobs(&e.core).await;
    assert!(!meeting(&e.core, "m1").teams_after_notes);
    // Teams' transcript after the notes.
    teams(&e.graph, CREATED, VTT);
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": "m1"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let m = meeting(&e.core, "m1");
    assert!(m.teams_after_notes, "{m:?}");
    assert_eq!(notes_jobs(&e.core).len(), 1, "never remade by itself");
    assert_eq!(n.runner.calls().len(), 1);
    // "Not now" takes the banner away.
    op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": "m1", "teamsAfterNotes": false}),
    )
    .await
    .unwrap();
    assert!(!meeting(&e.core, "m1").teams_after_notes);
}

#[tokio::test]
async fn transcript_md_is_the_best_available_source_and_transcribed_fires_on_change() {
    use crate::workspace::plugin_calls::TRANSCRIBED_TOLD;
    let n = notes_env(Vec::new());
    let e = &n.e;
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    let told = || TRANSCRIBED_TOLD.with(|t| t.get());
    let before = told();
    let dir = record_part(e, "m1");
    // The part's (its stamp, as `recording_started` names it) and transcript.md's (the folder).
    assert_eq!(told(), before + 2);
    let md = text(&dir.join("transcript.md"));
    assert!(
        md.contains("Please send the deck to Anna by Friday."),
        "{md}"
    );
    // Teams' transcript joins: Best of both, and plugins hear it once more.
    teams(&e.graph, CREATED, VTT);
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": "m1"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert_eq!(told(), before + 3);
    let md = text(&dir.join("transcript.md"));
    assert!(
        md.contains("Please send the deck to Anna by Friday."),
        "{md}"
    );
    assert!(md.contains("The demo is ready."), "{md}");
    // The voice that said Teams' lines keeps its name only with enough lines (3).
    let speakers: Value = serde_json::from_str(&text(
        &dir.join("recording").join(STAMP).join("speakers.json"),
    ))
    .unwrap();
    assert_eq!(speakers["voices"][0]["voice"], 1);
}

#[tokio::test]
async fn retry_clears_the_error_and_transcribes_again() {
    let n = notes_env(Vec::new());
    let e = &n.e;
    recording_on(&e.core);
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    let start = graph::timestamp(START);
    e.core.recording_folder("m1").unwrap();
    e.core.recording_part_started("m1", STAMP, start).unwrap();
    e.core
        .recording_part_stopped("m1", STAMP, start + 60, crate::recording::StopReason::User)
        .unwrap();
    e.core
        .recording_transcribed(
            "m1",
            STAMP,
            Some(("speech_failed".into(), "The speech engine stopped.".into())),
        )
        .unwrap();
    let work = crate::recording::capture::work_dir(&e.core.paths.data, STAMP);
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join("transcribe.error"), "speech_failed: x\n").unwrap();
    let part = &meeting(&e.core, "m1").recordings[0];
    assert_eq!(part.state, PartState::Failed);
    op(
        &e.core,
        Operation::MeetingRecordingRetry,
        json!({"meetingId": "m1", "stamp": STAMP}),
    )
    .await
    .unwrap();
    assert!(!work.join("transcribe.error").exists());
    let part = &meeting(&e.core, "m1").recordings[0];
    assert_eq!(part.state, PartState::Transcribing);
    assert_eq!(part.error, None);
    // A part that isn't failed has nothing to retry.
    let refused = op(
        &e.core,
        Operation::MeetingRecordingRetry,
        json!({"meetingId": "m1", "stamp": STAMP}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "validation");
}

// ---------------------------------------------------------------- fix round 1 (Task 8)

/// A recorded part's transcript tells plugins `transcribed` with a call they can read: the
/// payload's call resolves through `echo.read('source', call)` for a calendar meeting with no
/// Teams transcript and for an ad-hoc call (spec decision 13).
#[tokio::test]
async fn plugins_can_read_the_call_a_recording_transcribed() {
    use crate::workspace::plugin_data::tests::Heard;
    let n = notes_env(Vec::new());
    let e = &n.e;
    let heard = Arc::new(Heard::default());
    e.core.set_event_sink(heard.clone());
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    record_part(e, "m1");
    let call = new_call(e);
    record_part(e, &call);
    let told = heard.of("transcribed");
    // The call each `transcribed` names, as `echo.read('source')` finds it: "<title>: no
    // minutes yet" (found, no notes), not "no call ...".
    let read: Vec<String> = told
        .iter()
        .filter(|p| p["ok"] == true)
        .filter_map(|p| p["call"].as_str())
        .map(
            |c| match e.core.plugin_call_source(&format!("call:{c}"), &json!({})) {
                Ok(v) => v["title"].as_str().unwrap_or_default().to_string(),
                Err(err) => err.message,
            },
        )
        .collect();
    for title in [SYNC, "Call with Anna Koval"] {
        assert!(
            read.contains(&format!("{title}: no minutes yet")),
            "{title} in {read:?} from {told:?}"
        );
    }
}

fn adhoc_meeting(core: &Core, id: &str) -> MeetingRecord {
    let r = core.repo().unwrap();
    serde_json::from_value(r.record(KIND, id, None, Some("personal")).unwrap().data).unwrap()
}

fn new_call(e: &Env) -> String {
    e.core
        .ensure_adhoc_meeting(
            STAMP,
            Some("Call with Anna Koval"),
            &[],
            graph::timestamp(START),
            crate::recording::TEAMS_CALL,
            crate::recording::ArmBy::Record,
        )
        .unwrap()
}

#[tokio::test]
async fn adhoc_call_reads_its_transcript_and_makes_notes_from_the_recording() {
    let n = notes_env(vec![outcome(
        "# Call",
        json!([task_line("Book the venue", 0, "")]),
    )]);
    let e = &n.e;
    let id = new_call(e);
    record_part(e, &id);
    let read = e
        .core
        .request(super::tests::read(
            Operation::MeetingRead,
            json!({"meetingId": id, "part": "transcript"}),
        ))
        .await
        .unwrap();
    assert_eq!(
        read["recording"][0]["segments"].as_array().unwrap().len(),
        2,
        "{read}"
    );
    make_notes(e, &id, "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let jobs = notes_jobs(&e.core);
    assert_eq!(jobs[0].state, "succeeded", "{:?}", jobs[0]);
    let m = adhoc_meeting(&e.core, &id);
    assert_eq!(m.docs[0].source.as_deref(), Some("recording"));
    let stored = e
        .core
        .repo()
        .unwrap()
        .record(KIND, &id, None, Some("personal"))
        .unwrap();
    assert_eq!(
        (stored.connection_id, stored.source.as_str()),
        (None, "local")
    );
    let tasks = tasks_of(&e.core, &id);
    assert_eq!(tasks.len(), 1);
    // A deleted task of the call is remembered on the call.
    op(&e.core, Operation::TaskDelete, json!({"id": tasks[0].id}))
        .await
        .unwrap();
    assert_eq!(
        adhoc_meeting(&e.core, &id).removed_titles,
        vec!["Book the venue"]
    );
}

#[tokio::test]
async fn adhoc_call_gets_automatic_notes_without_waiting_for_teams() {
    let n = notes_env(vec![outcome("# Call", json!([]))]);
    let e = &n.e;
    let id = new_call(e);
    auto_on(e, &id).await;
    record_part(e, &id);
    let jobs = notes_jobs(&e.core);
    assert_eq!(jobs.len(), 1, "queued at once");
    assert_eq!(jobs[0].payload["source"], "recording");
    run_jobs(&e.core).await;
    assert_eq!(notes_jobs(&e.core)[0].state, "succeeded");
    assert_eq!(adhoc_meeting(&e.core, &id).docs.len(), 1);
}

/// A downloaded, recorded meeting whose Teams notes made a task on Teams line 0 that the person
/// deleted, and whose recording notes made `recorded` (a recording task) on line 0.
async fn deleted_teams_task_and_recording_task(e: &Env, n: &Notes) {
    downloaded(e, "m1").await;
    n.runner.push_json(
        json!({"notesMarkdown": "# Teams", "tasks": [task_line("Book the venue", 0, "")]}),
    );
    make_notes(e, "m1", "meeting-notes", json!({"source": "teams"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let deleted = tasks_of(&e.core, "m1");
    op(&e.core, Operation::TaskDelete, json!({"id": deleted[0].id}))
        .await
        .unwrap();
    record_part(e, "m1");
    n.runner.push_json(
        json!({"notesMarkdown": "# Recording", "tasks": [task_line("Prepare the agenda", 0, "")]}),
    );
    make_notes(e, "m1", "meeting-notes", json!({"source": "recording"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert_eq!(tasks_of(&e.core, "m1").len(), 1);
}

#[tokio::test]
async fn a_recording_task_on_the_same_line_does_not_bring_a_deleted_teams_task_back() {
    let n = notes_env(Vec::new());
    let e = &n.e;
    deleted_teams_task_and_recording_task(e, &n).await;
    n.runner.push_json(
        json!({"notesMarkdown": "# Teams again", "tasks": [task_line("Order the catering", 0, "")]}),
    );
    make_notes(e, "m1", "meeting-notes", json!({"source": "teams"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let titles: Vec<String> = tasks_of(&e.core, "m1")
        .iter()
        .map(|t| t.data["text"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(titles, vec!["Prepare the agenda"]);
    let log = text(&folder_of(&e.core, "m1").join("run.log"));
    assert!(
        log.lines()
            .last()
            .unwrap()
            .contains("1 task you deleted before"),
        "{log}"
    );
}

#[tokio::test]
async fn a_title_deleted_from_the_recording_is_not_added_by_teams() {
    let n = notes_env(Vec::new());
    let e = &n.e;
    downloaded(e, "m1").await;
    record_part(e, "m1");
    n.runner.push_json(
        json!({"notesMarkdown": "# Recording", "tasks": [task_line("Book the venue", 0, "")]}),
    );
    make_notes(e, "m1", "meeting-notes", json!({"source": "recording"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let made = tasks_of(&e.core, "m1");
    op(&e.core, Operation::TaskDelete, json!({"id": made[0].id}))
        .await
        .unwrap();
    n.runner.push_json(
        json!({"notesMarkdown": "# Teams", "tasks": [task_line("Book the venue", 1, "")]}),
    );
    make_notes(e, "m1", "meeting-notes", json!({"source": "teams"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert!(tasks_of(&e.core, "m1").is_empty());
}

#[tokio::test]
async fn run_log_counts_lines_of_its_own_transcript() {
    let n = notes_env(Vec::new());
    let e = &n.e;
    downloaded(e, "m1").await;
    record_part(e, "m1");
    n.runner.push_json(
        json!({"notesMarkdown": "# Recording", "tasks": [task_line("Prepare the agenda", 1, "")]}),
    );
    make_notes(e, "m1", "meeting-notes", json!({"source": "recording"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    n.runner.push_json(
        json!({"notesMarkdown": "# Teams", "tasks": [task_line("Order the catering", 1, "")]}),
    );
    make_notes(e, "m1", "meeting-notes", json!({"source": "teams"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert_eq!(tasks_of(&e.core, "m1").len(), 2);
    let log = text(&folder_of(&e.core, "m1").join("run.log"));
    let last = log
        .lines()
        .rfind(|l| l.contains("Tasks:"))
        .unwrap()
        .to_string();
    assert!(!last.contains("already on the board"), "{last}");
}

#[tokio::test]
async fn a_teams_only_meeting_dedupes_by_line_as_before() {
    let n = notes_env(Vec::new());
    let e = &n.e;
    downloaded(e, "m1").await;
    n.runner.push_json(
        json!({"notesMarkdown": "# One", "tasks": [task_line("Send the deck to Anna", 1, "")]}),
    );
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    // Another template finds it again on another line: a second task, as always.
    n.runner.push_json(
        json!({"notesMarkdown": "# Two", "tasks": [task_line("Send deck to Anna", 3, "")]}),
    );
    make_notes(e, "m1", "short-summary", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert_eq!(tasks_of(&e.core, "m1").len(), 2);
    let input = &n.runner.calls()[1].input;
    assert!(input.get("board").is_none(), "{input}");
}

#[tokio::test]
async fn recorded_meeting_without_the_feature_gets_no_notes_from_its_recording() {
    let n = notes_env(Vec::new());
    let e = &n.e;
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    auto_on(e, "m1").await;
    record_part_as_is(e, "m1");
    end_wait(&e.core, "m1");
    e.core.auto_notes_after_save(&connection(&e.core), "m1");
    meetings_round_at(&e.core, now()).unwrap();
    assert!(notes_jobs(&e.core).is_empty());
}

/// With Meeting Recorder off, notes read Teams' transcript only: a meeting whose only transcript
/// is its recording is refused with what to do, when asked and when a run queued while it was
/// on starts. Once Teams' transcript is saved, notes are made from it alone.
#[tokio::test]
async fn without_the_feature_notes_wait_for_teams_transcript() {
    let n = notes_env(vec![outcome("# Teams", json!([]))]);
    let e = &n.e;
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    record_part_as_is(e, "m1");
    let refused = make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "feature_off");
    assert!(notes_jobs(&e.core).is_empty());
    {
        let mut r = e.core.repo().unwrap();
        let policy = r.policy(Some("personal"), Some(ACCT)).unwrap();
        r.enqueue(&crate::workspace::new_job(
            "meeting_notes",
            "meeting_notes:queued-while-on".into(),
            Some("personal".into()),
            Some(ACCT.into()),
            now() - 10,
            policy,
            json!({"meetingId": "m1", "templateId": "meeting-notes",
                "notesKey": "m1:meeting-notes", "findTasks": true, "auto": false}),
        ))
        .unwrap();
    }
    run_jobs(&e.core).await;
    let jobs = notes_jobs(&e.core);
    let failed = &jobs[0];
    assert_eq!(failed.state, "failed", "{failed:?}");
    assert_eq!(failed.error_code.as_deref(), Some("feature_off"));
    assert!(n.runner.calls().is_empty());
    teams(&e.graph, CREATED, VTT);
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": "m1"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let calls = n.runner.calls();
    let transcript = calls[0].input["transcript"].as_str().unwrap();
    assert!(transcript.contains("The demo is ready."), "{transcript}");
    assert!(
        !transcript.contains("Please send the deck to Anna by Friday."),
        "{transcript}"
    );
}

/// Saved recorded text stays readable with Meeting Recorder off: Teams' transcript saved later,
/// or a Teams speaker named, leaves transcript.md Best of both.
#[tokio::test]
async fn without_the_feature_transcript_md_keeps_the_recorded_lines() {
    let e = env();
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    let dir = record_part_as_is(&e, "m1");
    let said = "Please send the deck to Anna by Friday.";
    teams(&e.graph, CREATED, VTT);
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": "m1"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    assert!(!meeting(&e.core, "m1").transcript_ids.is_empty());
    let md = text(&dir.join("transcript.md"));
    assert!(md.contains(said), "{md}");
    assert!(md.contains("The demo is ready."), "{md}");
    op(
        &e.core,
        Operation::MeetingSpeakers,
        json!({"meetingId": "m1", "voice": "@1", "address": "marek.novak@example.test"}),
    )
    .await
    .unwrap();
    let md = text(&dir.join("transcript.md"));
    assert!(md.contains(said), "{md}");
    assert!(md.contains("The demo is ready."), "{md}");
    assert!(!e.core.feature_active("recording"));
}

#[tokio::test]
async fn a_short_recorded_call_gets_no_automatic_notes() {
    let n = notes_env(Vec::new());
    let e = &n.e;
    op(
        &e.core,
        Operation::SettingsUpdate,
        json!({"meetings": {"autoNotes": "all", "waitMin": 0, "skipShort": true}}),
    )
    .await
    .unwrap();
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    record_part(e, "m1");
    end_wait(&e.core, "m1");
    e.core.auto_notes_after_save(&connection(&e.core), "m1");
    assert!(notes_jobs(&e.core).is_empty(), "11 seconds of talk");
}

#[tokio::test]
async fn recorded_meeting_follows_the_rules_for_automatic_notes() {
    let n = notes_env(Vec::new());
    let e = &n.e;
    // Make notes automatically: only by rules, and none matches.
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    record_part(e, "m1");
    end_wait(&e.core, "m1");
    e.core.auto_notes_after_save(&connection(&e.core), "m1");
    meetings_round_at(&e.core, now()).unwrap();
    assert!(notes_jobs(&e.core).is_empty());
}

#[tokio::test]
async fn the_round_finds_teams_after_notes_from_the_recording() {
    let n = notes_env(vec![outcome("# Recorded", json!([]))]);
    let e = &n.e;
    auto_all(e).await;
    let at = now();
    let (start, end) = (
        super::record::rfc3339(at - 40 * 60),
        super::record::rfc3339(at - 10 * 60),
    );
    put(&e.core, event("m1", SYNC, &start, &end, json!({})));
    record_part(e, "m1");
    end_wait(&e.core, "m1");
    meetings_round_at(&e.core, now()).unwrap();
    run_jobs(&e.core).await;
    let m = meeting(&e.core, "m1");
    assert_eq!(m.state, MeetingState::Ready);
    assert_eq!(m.docs[0].source.as_deref(), Some("recording"));
    // Teams' transcript arrives later; the round looks for it by itself.
    teams(&e.graph, &super::record::rfc3339(at - 36 * 60), VTT);
    meetings_round_at(&e.core, at + 30 * 60).unwrap();
    run_jobs_ahead(&e.core, 31 * 60).await;
    let m = meeting(&e.core, "m1");
    assert!(m.teams_after_notes, "{m:?}");
    assert_eq!(n.runner.calls().len(), 1, "no remake by itself");
}

#[test]
fn deleted_titles_are_capped() {
    let e = env();
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    {
        let mut r = e.core.repo().unwrap();
        let c = r.connection(ACCT).unwrap();
        let (m, _, source) = e.core.current(&r, &c, "m1").unwrap();
        super::record::store(&mut r, &c, &source, &m).unwrap();
        for i in 0..(super::record::REMOVED_TITLES_MAX + 5) {
            super::record::remember_removed(&mut r, "m1", 0, "recording", &format!("Task {i}"))
                .unwrap();
        }
    }
    let m = meeting(&e.core, "m1");
    assert_eq!(m.removed_titles.len(), super::record::REMOVED_TITLES_MAX);
    assert_eq!(m.removed_titles[0], "Task 5");
}

/// The shapes a recorded meeting adds (Task 8), for the window's tests and the browser mock:
/// its record after Teams came late (`teamsAfterNotes`, `removedTitles`, `voiceNames`), after
/// notes from Best of both (docs with `source`, `sourceNote`), its `meeting_read` transcript
/// (`recording[]`, `combined[]`, `teamsStart`) and its tasks (`source`, `evidence`).
#[tokio::test]
async fn contract_fixtures_match_a_recorded_meeting() {
    let n = notes_env(Vec::new());
    let e = &n.e;
    let home = e.core.home.clone().unwrap();
    let data = e.core.paths.data.clone();
    let pin = |mut v: Value| {
        v["revision"] = "rev".into();
        v["updatedAt"] = 1_795_000_500.into();
        let d = &mut v["data"];
        if d["waitTeamsUntil"].is_i64() {
            d["waitTeamsUntil"] = 1_795_001_300.into();
        }
        for key in ["checkedAt", "createdAt", "updatedAt"] {
            if d[key].is_i64() {
                d[key] = 1_795_000_400.into();
            }
        }
        for doc in d["docs"].as_array_mut().into_iter().flatten() {
            doc["createdAt"] = 1_795_000_450.into();
            doc["updatedAt"] = 1_795_000_450.into();
            for v in doc["versions"].as_array_mut().into_iter().flatten() {
                v["at"] = 1_795_000_450.into();
                v["file"] = "notes-history/2026-11-04_1530-meeting-notes.md".into();
            }
        }
        if d["order"].is_number() {
            d["order"] = 1_795_000_400.into();
        }
        for h in d["history"].as_array_mut().into_iter().flatten() {
            h["at"] = 1_795_000_450.into();
        }
        crate::plugins::testkit::pin_paths(
            &mut v,
            &[
                (home.as_path(), "/Users/taylor"),
                (data.as_path(), "/Users/taylor/Work"),
            ],
        );
        v
    };
    let stored = |id: &str| {
        let r = e.core.repo().unwrap();
        let record = if id.starts_with("call:") {
            r.record(KIND, id, None, Some("personal"))
        } else {
            r.record(KIND, id, Some(ACCT), None)
        };
        serde_json::to_value(record.unwrap()).unwrap()
    };
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    record_part(e, "m1");
    let waiting = pin(stored("m1"));
    assert!(waiting["data"]["waitTeamsUntil"].is_i64(), "{waiting:#}");
    n.runner
        .push_json(json!({"notesMarkdown": "# Sync", "tasks": [
        task_line("Send the deck to Anna", 0, ""), task_line("Book the venue", 1, "")]}));
    make_notes(e, "m1", "meeting-notes", json!({"source": "recording"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let made = tasks_of(&e.core, "m1");
    op(&e.core, Operation::TaskDelete, json!({"id": made[1].id}))
        .await
        .unwrap();
    teams(&e.graph, CREATED, VTT);
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": "m1"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    op(
        &e.core,
        Operation::MeetingVoiceName,
        json!({"meetingId": "m1", "stamp": STAMP, "voice": 1, "name": "Anna Koval"}),
    )
    .await
    .unwrap();
    let after_teams = pin(stored("m1"));
    assert_eq!(after_teams["data"]["teamsAfterNotes"], true);
    assert_eq!(
        after_teams["data"]["removedTitles"],
        json!(["Book the venue"])
    );
    assert_eq!(
        after_teams["data"]["voiceNames"][format!("{STAMP}:1")],
        "Anna Koval"
    );
    // Best of both: the task is found again and kept once, with the new quote as evidence.
    n.runner
        .push_json(json!({"notesMarkdown": "# Sync, both", "tasks": [
        task_line("Send the deck to Anna", 2, &made[0].id)]}));
    make_notes(e, "m1", "meeting-notes", json!({"source": "combined"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let record = pin(stored("m1"));
    assert_eq!(record["data"]["docs"][0]["source"], "combined");
    let transcript = e
        .core
        .request(super::tests::read(
            Operation::MeetingRead,
            json!({"meetingId": "m1", "part": "transcript"}),
        ))
        .await
        .unwrap();
    assert!(transcript["combined"].is_array() && transcript["teamsStart"].is_i64());
    let tasks: Vec<Value> = tasks_of(&e.core, "m1")
        .into_iter()
        .map(|t| pin(serde_json::to_value(t).unwrap()))
        .collect();
    assert_eq!(tasks.len(), 1);
    assert!(tasks[0]["data"]["evidence"].is_array(), "{:#}", tasks[0]);
    // An ad-hoc call: a local record, no connection.
    let call = new_call(e);
    record_part(e, &call);
    let adhoc = pin(stored(&call));
    assert_eq!(
        (&adhoc["connectionId"], &adhoc["source"]),
        (&Value::Null, &json!("local"))
    );
    assert!(adhoc["data"]["adhoc"].is_object(), "{adhoc:#}");
    crate::plugins::testkit::contract_fixture(
        "meeting-recorded.json",
        &json!({"recordWaiting": waiting, "recordAfterTeams": after_teams, "record": record,
            "transcript": transcript, "tasks": tasks, "adhocRecord": adhoc}),
    );
}

// ---------------------------------------------------------------- fix round 2 (Task 8)

/// A Teams transcript of `lines` six-second lines.
fn long_vtt(lines: i64) -> String {
    let ts = |s: i64| format!("00:{:02}:{:02}.000", s / 60, s % 60);
    let mut vtt = String::from("WEBVTT\n\n");
    for i in 0..lines {
        vtt.push_str(&format!(
            "{} --> {}\n<v Anna Koval>Point {i} of the rollout plan.</v>\n\n",
            ts(i * 6),
            ts(i * 6 + 6)
        ));
    }
    vtt
}

#[tokio::test]
async fn a_late_recording_is_not_a_short_call_when_teams_heard_it_all() {
    let n = notes_env(vec![outcome("# Both", json!([]))]);
    let e = &n.e;
    op(
        &e.core,
        Operation::SettingsUpdate,
        json!({"meetings": {"autoNotes": "all", "waitMin": 0, "skipShort": true}}),
    )
    .await
    .unwrap();
    let at = now();
    let (start, end) = (
        super::record::rfc3339(at - 40 * 60),
        super::record::rfc3339(at - 10 * 60),
    );
    put(&e.core, event("m1", SYNC, &start, &end, json!({})));
    // The recording started late: 11 seconds of talk. Teams heard 4 minutes.
    record_part(e, "m1");
    assert!(notes_jobs(&e.core).is_empty(), "waits for Teams");
    teams(
        &e.graph,
        &super::record::rfc3339(at - 36 * 60),
        &long_vtt(40),
    );
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": "m1"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let jobs = notes_jobs(&e.core);
    assert_eq!(jobs.len(), 1, "notes from Best of both");
    assert_eq!(jobs[0].payload["source"], "combined");
}

#[tokio::test]
async fn automatic_notes_wait_until_every_part_is_transcribed() {
    let n = notes_env(vec![outcome("# Call", json!([]))]);
    let e = &n.e;
    let id = new_call(e);
    auto_on(e, &id).await;
    recording_on(&e.core);
    let start = graph::timestamp(START);
    const SECOND: &str = "2026-11-04_141500";
    e.core.recording_folder(&id).unwrap();
    // Record again before part 1's transcript is ready.
    e.core
        .recording_part_started(&id, SECOND, start + 900)
        .unwrap();
    let dir = record_part(e, &id);
    assert!(notes_jobs(&e.core).is_empty(), "part 2 is still recording");
    e.core
        .recording_part_stopped(&id, SECOND, start + 960, crate::recording::StopReason::User)
        .unwrap();
    assert!(notes_jobs(&e.core).is_empty(), "part 2 is transcribing");
    // A failed part 2 settles too: notes come from part 1.
    let out = dir.join("recording").join(SECOND);
    std::fs::create_dir_all(&out).unwrap();
    e.core
        .recording_transcribed(&id, SECOND, Some(("transcribe_failed".into(), "x".into())))
        .unwrap();
    assert_eq!(notes_jobs(&e.core).len(), 1);
}

#[tokio::test]
async fn teams_refusing_the_transcript_ends_the_look_without_an_error() {
    let n = notes_env(vec![outcome("# Recorded", json!([]))]);
    let e = &n.e;
    auto_all(e).await;
    let at = now();
    let (start, end) = (
        super::record::rfc3339(at - 40 * 60),
        super::record::rfc3339(at - 10 * 60),
    );
    put(&e.core, event("m1", SYNC, &start, &end, json!({})));
    record_part(e, "m1");
    end_wait(&e.core, "m1");
    meetings_round_at(&e.core, now()).unwrap();
    run_jobs(&e.core).await;
    assert_eq!(meeting(&e.core, "m1").state, MeetingState::Ready);
    e.graph.answer(
        &lookup_url(JOIN),
        json!({"value": [{"id": ONLINE, "joinWebUrl": JOIN}]}),
    );
    e.graph.fail(
        &list_url(ONLINE),
        WorkspaceError::new("permission_required", "Forbidden"),
    );
    meetings_round_at(&e.core, at + 30 * 60).unwrap();
    run_jobs_ahead(&e.core, 31 * 60).await;
    let m = meeting(&e.core, "m1");
    assert_eq!(
        (m.state, m.error.as_ref()),
        (MeetingState::Ready, None),
        "{m:?}"
    );
    assert!(m.teams_blocked);
    let checks = jobs(&e.core, "transcript_check").len();
    meetings_round_at(&e.core, at + 45 * 60).unwrap();
    assert_eq!(
        jobs(&e.core, "transcript_check").len(),
        checks,
        "no more looks"
    );
}

/// Retry on a part that was given up after crashes queues it again and starts its count over
/// (`Recorder::transcribe`, which startup recovery uses, leaves the count).
#[tokio::test]
async fn retry_queues_the_part_and_resets_its_crash_count() {
    let e = env();
    downloaded(&e, "m1").await;
    recording_on(&e.core);
    let recorder = crate::recording::Recorder::new(e.core.clone());
    recorder.set_capture(crate::recording::Capture {
        root: e.core.paths.data.clone(),
        open: Box::new(|| Err("no devices in this test".into())),
        open_any: Box::new(|_| Err("no devices in this test".into())),
    });
    e.core.set_recorder(&recorder);
    record_part_as_is(&e, "m1");
    e.core
        .recording_part_transcribed(
            "m1",
            STAMP,
            Some(("speech_failed".into(), "Stopped Connect.".into())),
        )
        .unwrap();
    let work = crate::recording::capture::work_dir(&e.core.paths.data, STAMP);
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(work.join(crate::recording::finish::ATTEMPT), "2\n").unwrap();
    std::fs::write(
        work.join(crate::recording::capture::TRANSCRIBE_ERROR),
        "speech_failed: Stopped Connect.\n",
    )
    .unwrap();
    op(
        &e.core,
        Operation::MeetingRecordingRetry,
        json!({"meetingId": "m1", "stamp": STAMP}),
    )
    .await
    .unwrap();
    assert!(recorder.is_queued(STAMP), "queued again");
    assert_eq!(crate::recording::finish::attempts(&work), 0, "count reset");
    assert!(!work
        .join(crate::recording::capture::TRANSCRIBE_ERROR)
        .exists());
    assert_eq!(
        meeting(&e.core, "m1").recordings[0].state,
        PartState::Transcribing
    );
}

/// While a part is recorded the meeting's transcript read carries its live lines (text only,
/// from the part's `live.jsonl`); an ad-hoc call with no folder yet has them too; nothing of it
/// with the feature off or once the part stopped.
#[tokio::test]
async fn meeting_read_carries_the_live_lines_while_recording() {
    let e = env();
    let read = |id: &str| {
        let core = e.core.clone();
        let id = id.to_string();
        async move {
            core.request(super::tests::read(
                Operation::MeetingRead,
                json!({"meetingId": id, "part": "transcript"}),
            ))
            .await
        }
    };
    downloaded(&e, "m1").await;
    let start = graph::timestamp(START);
    e.core.recording_part_started("m1", STAMP, start).unwrap();
    let work = crate::recording::capture::work_dir(&e.core.paths.data, STAMP);
    std::fs::create_dir_all(&work).unwrap();
    let line = |track: &str, from: f64, text: &str| {
        format!(
            r#"{{"track":"{track}","from":{from},"to":{},"pieces":[{{"start":{from},"end":{from},"text":"{text}","lang":null}}]}}"#,
            from + 2.0
        )
    };
    std::fs::write(
        work.join(crate::recording::finish::LIVE),
        format!(
            "{}\n{}\n",
            line("remote", 1.0, "Hello."),
            line("me", 4.0, "Hi.")
        ),
    )
    .unwrap();
    // The feature off: as before, no `live`.
    assert!(read("m1").await.unwrap().get("live").is_none());
    recording_on(&e.core);
    let got = read("m1").await.unwrap();
    assert_eq!(got["live"]["stamp"], STAMP);
    let lines = got["live"]["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 2, "{got:#}");
    assert_eq!(
        lines[1],
        json!({"n": 1, "who": "You", "text": "Hi.", "at": 4.0})
    );
    assert!(
        got["segments"].is_array(),
        "the Teams lines are still there"
    );
    // An ad-hoc call: no folder yet, and still its lines.
    let call = e
        .core
        .ensure_adhoc_meeting(
            "2026-11-04_150000",
            Some("Call"),
            &[],
            start,
            crate::recording::TEAMS_CALL,
            crate::recording::ArmBy::Record,
        )
        .unwrap();
    e.core
        .recording_part_started(&call, "2026-11-04_150000", start)
        .unwrap();
    let w2 = crate::recording::capture::work_dir(&e.core.paths.data, "2026-11-04_150000");
    std::fs::create_dir_all(&w2).unwrap();
    std::fs::write(
        w2.join(crate::recording::finish::LIVE),
        format!("{}\n", line("remote", 2.0, "Hey.")),
    )
    .unwrap();
    let adhoc = read(&call).await.unwrap();
    assert_eq!(adhoc["segments"], json!([]));
    assert_eq!(adhoc["live"]["lines"][0]["who"], "Them");
    crate::plugins::testkit::contract_fixture("meeting-live-read.json", &adhoc);
    // The part stopped: no live lines.
    e.core
        .recording_part_stopped("m1", STAMP, start + 60, crate::recording::StopReason::User)
        .unwrap();
    assert!(read("m1").await.unwrap().get("live").is_none());
    let text = serde_json::to_string(&got).unwrap();
    assert!(!text.contains(".wav"), "{text}");
}

/// A Retry that can't clear the part's error says so, and leaves the part failed and the
/// record as it was.
#[tokio::test]
async fn retry_that_cannot_clear_the_error_changes_nothing() {
    let e = env();
    downloaded(&e, "m1").await;
    recording_on(&e.core);
    let recorder = crate::recording::Recorder::new(e.core.clone());
    recorder.set_capture(crate::recording::Capture {
        root: e.core.paths.data.clone(),
        open: Box::new(|| Err("no devices in this test".into())),
        open_any: Box::new(|_| Err("no devices in this test".into())),
    });
    e.core.set_recorder(&recorder);
    record_part_as_is(&e, "m1");
    e.core
        .recording_part_transcribed("m1", STAMP, Some(("speech_failed".into(), "x".into())))
        .unwrap();
    // `transcribe.error` that can't be removed as a file.
    let work = crate::recording::capture::work_dir(&e.core.paths.data, STAMP);
    std::fs::create_dir_all(work.join(crate::recording::capture::TRANSCRIBE_ERROR)).unwrap();
    let refused = op(
        &e.core,
        Operation::MeetingRecordingRetry,
        json!({"meetingId": "m1", "stamp": STAMP}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.message, "Connect can’t clear this part’s error.");
    assert_eq!(
        meeting(&e.core, "m1").recordings[0].state,
        PartState::Failed
    );
    assert!(!recorder.is_queued(STAMP), "not queued");
}

// ---------------------------------------------------------------- Delete recordings…

const STAMP2: &str = "2026-11-04_141500";

/// Part `stamp` of meeting `id`, recorded `at` seconds after its start and transcribed (ready):
/// one line, `said`, its work folder holding audio, and its text in the meeting folder. Answers
/// the meeting folder.
fn ready_part(e: &Env, id: &str, stamp: &str, at: i64, said: &str) -> PathBuf {
    recording_on(&e.core);
    let start = graph::timestamp(START) + at;
    let dir = e.core.recording_folder(id).unwrap();
    e.core.recording_part_started(id, stamp, start).unwrap();
    e.core
        .recording_part_stopped(id, stamp, start + 120, crate::recording::StopReason::User)
        .unwrap();
    let work = crate::recording::capture::work_dir(&e.core.paths.data, stamp);
    std::fs::create_dir_all(&work).unwrap();
    for file in ["mic.wav", "remote.wav", "live.jsonl", "meta.json"] {
        std::fs::write(work.join(file), "x").unwrap();
    }
    let out = dir.join("recording").join(stamp);
    std::fs::create_dir_all(&out).unwrap();
    let ms = (start + 10) * 1000;
    let segs = json!([{"start": ms, "end": ms + 4000, "track": "remote", "voice": 1,
        "name": "Speaker 1", "nameFrom": "unknown", "text": said, "lang": "en"}]);
    std::fs::write(out.join("segments.json"), segs.to_string()).unwrap();
    std::fs::write(
        out.join("speakers.json"),
        json!({"me": "Taylor Morgan", "voices": [{"voice": 1, "name": "Speaker 1",
            "nameFrom": "unknown", "ringVotes": {}}]})
        .to_string(),
    )
    .unwrap();
    e.core.recording_transcribed(id, stamp, None).unwrap();
    dir
}

async fn delete_parts(e: &Env, id: &str, stamps: Value) -> Result<Value> {
    op(
        &e.core,
        Operation::MeetingRecordingDelete,
        json!({"meetingId": id, "stamps": stamps}),
    )
    .await
}

fn work_of(e: &Env, stamp: &str) -> PathBuf {
    crate::recording::capture::work_dir(&e.core.paths.data, stamp)
}

/// Deleting a ready part takes its audio (the work folder) and its text (`recording/<stamp>/`)
/// for good, drops it from the record with the names picked for its voices, and writes the
/// transcript again without its lines: Best of both while a part is left, then Teams' alone.
/// Notes stay.
#[tokio::test]
async fn deleting_a_ready_part_removes_its_files_and_its_lines() {
    let n = notes_env(vec![outcome("# Notes", json!([]))]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    ready_part(e, "m1", STAMP, 0, "Please send the deck to Anna by Friday.");
    ready_part(e, "m1", STAMP2, 900, "The budget review moves to Thursday.");
    op(
        &e.core,
        Operation::MeetingVoiceName,
        json!({"meetingId": "m1", "stamp": STAMP, "voice": 1, "name": "Marek Novak"}),
    )
    .await
    .unwrap();
    choose_claude(&e.core);
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let notes = text(&dir.join("notes.md"));
    let md = text(&dir.join("transcript.md"));
    assert!(
        md.contains("Please send the deck to Anna by Friday."),
        "{md}"
    );
    assert!(md.contains("The budget review moves to Thursday."), "{md}");
    assert!(
        dir.join("transcript.combined.md").is_file(),
        "the notes run's input"
    );

    let answer = delete_parts(e, "m1", json!([STAMP])).await.unwrap();
    assert_eq!(answer, json!({"deleted": "parts", "count": 1}));
    assert!(!work_of(e, STAMP).exists(), "the audio is gone");
    assert!(
        !dir.join("recording").join(STAMP).exists(),
        "its text is gone"
    );
    assert!(work_of(e, STAMP2).is_dir(), "the other part stays");
    assert!(dir.join("recording").join(STAMP2).is_dir());
    let m = meeting(&e.core, "m1");
    assert_eq!(
        m.recordings
            .iter()
            .map(|p| p.stamp.as_str())
            .collect::<Vec<_>>(),
        [STAMP2]
    );
    assert!(m.voice_names.is_empty(), "{:?}", m.voice_names);
    let md = text(&dir.join("transcript.md"));
    assert!(
        !md.contains("Please send the deck to Anna by Friday."),
        "{md}"
    );
    assert!(md.contains("The budget review moves to Thursday."), "{md}");
    assert!(md.contains("The demo is ready."), "{md}");
    let read = e
        .core
        .request(super::tests::read(
            Operation::MeetingRead,
            json!({"meetingId": "m1", "part": "transcript"}),
        ))
        .await
        .unwrap();
    assert!(!read.to_string().contains("Please send the deck"), "{read}");
    let combined = text(&dir.join("transcript.combined.md"));
    assert!(!combined.contains("Please send the deck"), "{combined}");
    assert!(
        combined.contains("The budget review moves to Thursday."),
        "{combined}"
    );

    // The last part goes: the transcript is Teams' as it was saved, the notes stay.
    delete_parts(e, "m1", json!([STAMP2])).await.unwrap();
    let m = meeting(&e.core, "m1");
    assert!(m.recordings.is_empty());
    let md = text(&dir.join("transcript.md"));
    assert!(!md.contains("The budget review moves to Thursday."), "{md}");
    assert!(md.contains("The demo is ready."), "{md}");
    assert!(md.contains("Source: Microsoft Teams"), "{md}");
    assert!(!dir.join("transcript.combined.md").exists());
    assert_eq!(text(&dir.join("notes.md")), notes);
    assert_eq!(m.docs.len(), 1);
}

/// A part being recorded or transcribed is refused with what to do, and nothing of a request
/// that names one is removed.
#[tokio::test]
async fn a_part_recording_or_transcribing_is_not_deleted() {
    let e = env();
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    let dir = ready_part(
        &e,
        "m1",
        STAMP,
        0,
        "Please send the deck to Anna by Friday.",
    );
    let start = graph::timestamp(START);
    e.core
        .recording_part_started("m1", STAMP2, start + 900)
        .unwrap();
    std::fs::create_dir_all(work_of(&e, STAMP2)).unwrap();
    let refused = delete_parts(&e, "m1", json!([STAMP, STAMP2]))
        .await
        .unwrap_err();
    assert_eq!(
        (refused.code.as_str(), refused.message.as_str()),
        ("validation", "Stop the recording first.")
    );
    e.core
        .recording_part_stopped(
            "m1",
            STAMP2,
            start + 960,
            crate::recording::StopReason::User,
        )
        .unwrap();
    let refused = delete_parts(&e, "m1", json!([STAMP2, STAMP]))
        .await
        .unwrap_err();
    assert_eq!(refused.message, "Wait until this part is transcribed.");
    // Nothing went.
    assert!(work_of(&e, STAMP).is_dir());
    assert!(work_of(&e, STAMP2).is_dir());
    assert!(dir.join("recording").join(STAMP).is_dir());
    assert_eq!(meeting(&e.core, "m1").recordings.len(), 2);
}

/// A part the recorder still works on (its pass queued) is refused even when its record says
/// it failed.
#[tokio::test]
async fn a_part_the_recorder_works_on_is_not_deleted() {
    let e = env();
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    let recorder = crate::recording::Recorder::new(e.core.clone());
    recorder.set_capture(crate::recording::Capture {
        root: e.core.paths.data.clone(),
        open: Box::new(|| Err("no devices in this test".into())),
        open_any: Box::new(|_| Err("no devices in this test".into())),
    });
    e.core.set_recorder(&recorder);
    ready_part(
        &e,
        "m1",
        STAMP,
        0,
        "Please send the deck to Anna by Friday.",
    );
    e.core
        .recording_part_transcribed("m1", STAMP, Some(("speech_failed".into(), "x".into())))
        .unwrap();
    recorder.transcribe(STAMP.into(), "m1".into());
    assert!(recorder.is_queued(STAMP));
    let refused = delete_parts(&e, "m1", json!([STAMP])).await.unwrap_err();
    assert_eq!(refused.message, "Wait until this part is transcribed.");
    assert!(work_of(&e, STAMP).is_dir());
}

/// What "Delete recordings…" names must be parts of the meeting: a list of 1 to 50 stamps.
#[tokio::test]
async fn deleting_an_unknown_part_is_refused() {
    let e = env();
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    ready_part(
        &e,
        "m1",
        STAMP,
        0,
        "Please send the deck to Anna by Friday.",
    );
    let fifty_one: Vec<&str> = std::iter::repeat_n(STAMP, 51).collect();
    for stamps in [
        json!(["2026-11-04_150000"]),
        json!([]),
        json!(STAMP),
        json!([STAMP, 7]),
        json!(["../.."]),
        json!(fifty_one),
        Value::Null,
    ] {
        let refused = delete_parts(&e, "m1", stamps.clone()).await.unwrap_err();
        assert_eq!(
            (refused.code.as_str(), refused.message.as_str()),
            ("validation", "Choose the parts to delete."),
            "{stamps}"
        );
    }
    assert!(work_of(&e, STAMP).is_dir());
    assert_eq!(meeting(&e.core, "m1").recordings.len(), 1);
}

/// An ad-hoc call with every part deleted goes whole: its record and its folder.
#[tokio::test]
async fn an_adhoc_call_with_every_part_deleted_is_deleted() {
    let e = env();
    let id = new_call(&e);
    let dir = ready_part(&e, &id, STAMP, 0, "Please send the deck to Anna by Friday.");
    assert!(dir.starts_with(default_root(&e.core)), "{}", dir.display());
    let answer = delete_parts(&e, &id, json!([STAMP])).await.unwrap();
    assert_eq!(answer, json!({"deleted": "meeting"}));
    assert!(e
        .core
        .repo()
        .unwrap()
        .record(KIND, &id, None, Some("personal"))
        .is_err());
    assert!(!dir.exists(), "its folder is gone");
    assert!(!work_of(&e, STAMP).exists());
    assert!(default_root(&e.core).is_dir(), "the meetings folder stays");
}

/// A meeting folder moved or renamed outside Connect still holds the parts' text: deleting
/// parts is refused and nothing changes. A whole call goes all the same.
#[tokio::test]
async fn a_moved_meeting_folder_refuses_parts_but_not_a_whole_call() {
    let e = env();
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    let dir = ready_part(
        &e,
        "m1",
        STAMP,
        0,
        "Please send the deck to Anna by Friday.",
    );
    let moved = dir.with_file_name("moved");
    std::fs::rename(&dir, &moved).unwrap();
    let refused = delete_parts(&e, "m1", json!([STAMP])).await.unwrap_err();
    assert_eq!(refused.code, "folder_missing");
    assert_eq!(meeting(&e.core, "m1").recordings.len(), 1);
    assert!(work_of(&e, STAMP).is_dir(), "the audio stays");
    assert!(moved.join("recording").join(STAMP).is_dir());

    let id = new_call(&e);
    let call = ready_part(&e, &id, STAMP2, 900, "The budget review moves to Thursday.");
    std::fs::rename(&call, call.with_file_name("call-moved")).unwrap();
    let answer = delete_parts(&e, &id, json!([STAMP2])).await.unwrap();
    assert_eq!(answer, json!({"deleted": "meeting"}));
    assert!(!work_of(&e, STAMP2).exists());
}

/// Naming a Teams speaker keeps transcript.md Best of both: what only the recording heard
/// stays, and the Teams line takes the name.
#[tokio::test]
async fn naming_a_teams_speaker_keeps_the_recorded_lines() {
    let e = env();
    let dir = downloaded(&e, "m1").await;
    ready_part(
        &e,
        "m1",
        STAMP,
        0,
        "Please send the deck to Anna by Friday.",
    );
    let said = "Please send the deck to Anna by Friday.";
    assert!(text(&dir.join("transcript.md")).contains(said));
    op(
        &e.core,
        Operation::MeetingSpeakers,
        json!({"meetingId": "m1", "voice": "@1", "address": "marek.novak@example.test"}),
    )
    .await
    .unwrap();
    let md = text(&dir.join("transcript.md"));
    assert!(md.contains(said), "{md}");
    assert!(md.contains("Marek Novak"), "{md}");
}

/// Deleting a part whose lines were in transcript.md tells plugins it changed, once; a whole
/// call doesn't (it is gone).
#[tokio::test]
async fn deleting_a_part_with_lines_tells_plugins() {
    use crate::workspace::plugin_calls::TRANSCRIBED_TOLD;
    let e = env();
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    ready_part(
        &e,
        "m1",
        STAMP,
        0,
        "Please send the deck to Anna by Friday.",
    );
    ready_part(
        &e,
        "m1",
        STAMP2,
        900,
        "The budget review moves to Thursday.",
    );
    let told = || TRANSCRIBED_TOLD.with(|t| t.get());
    let before = told();
    delete_parts(&e, "m1", json!([STAMP])).await.unwrap();
    assert_eq!(told(), before + 1);
    let id = new_call(&e);
    ready_part(&e, &id, "2026-12-09_120000", 0, "Thanks, bye.");
    let before = told();
    delete_parts(&e, &id, json!(["2026-12-09_120000"]))
        .await
        .unwrap();
    assert_eq!(told(), before);
}

/// A call whose folder can't be removed stays listed, to try again: the folder goes before the
/// record.
#[cfg(unix)]
#[tokio::test]
async fn a_call_whose_folder_cant_go_stays_listed() {
    use std::os::unix::fs::PermissionsExt;
    let e = env();
    let id = new_call(&e);
    let dir = ready_part(&e, &id, STAMP, 0, "Please send the deck to Anna by Friday.");
    let locked = dir.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(locked.join("keep.txt"), "x").unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let failed = delete_parts(&e, &id, json!([STAMP])).await;
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(failed.is_err());
    assert!(
        e.core
            .repo()
            .unwrap()
            .record(KIND, &id, None, Some("personal"))
            .is_ok(),
        "the call stays listed"
    );
    // Again, with the folder free: the call goes.
    let answer = delete_parts(&e, &id, json!([STAMP])).await.unwrap();
    assert_eq!(answer, json!({"deleted": "meeting"}));
    assert!(!dir.exists());
}

/// An ad-hoc call with one of two parts deleted keeps the other, its folder and its record;
/// the last part takes the call with it.
#[tokio::test]
async fn an_adhoc_call_keeps_its_other_parts() {
    let e = env();
    let id = new_call(&e);
    ready_part(&e, &id, STAMP, 0, "Please send the deck to Anna by Friday.");
    let dir = ready_part(&e, &id, STAMP2, 900, "The budget review moves to Thursday.");
    let parts = delete_parts(&e, &id, json!([STAMP])).await.unwrap();
    assert_eq!(parts, json!({"deleted": "parts", "count": 1}));
    let m = adhoc_meeting(&e.core, &id);
    assert_eq!(m.recordings.len(), 1);
    assert_eq!(m.recordings[0].stamp, STAMP2);
    assert!(dir.join("recording").join(STAMP2).is_dir());
    assert!(!dir.join("recording").join(STAMP).exists());
    let md = text(&dir.join("transcript.md"));
    assert!(!md.contains("Please send the deck"), "{md}");
    assert!(md.contains("The budget review moves to Thursday."), "{md}");
}

/// `meeting_recording_delete`'s answers, parts and a whole call, as the window reads them.
#[tokio::test]
async fn contract_fixtures_match_the_recording_delete() {
    let e = env();
    let id = new_call(&e);
    ready_part(&e, &id, STAMP, 0, "Please send the deck to Anna by Friday.");
    ready_part(&e, &id, STAMP2, 900, "The budget review moves to Thursday.");
    let parts = delete_parts(&e, &id, json!([STAMP])).await.unwrap();
    let call = delete_parts(&e, &id, json!([STAMP2])).await.unwrap();
    crate::plugins::testkit::contract_fixture(
        "meeting-recording-delete.json",
        &json!({"parts": parts, "call": call}),
    );
}

/// The folder of a call is removed only inside the meetings folder: one elsewhere, or the
/// meetings folder itself, stays (the record goes), and the answer says where it is.
#[tokio::test]
async fn a_call_folder_outside_the_meetings_folder_is_never_removed() {
    let e = env();
    let root = default_root(&e.core);
    std::fs::create_dir_all(&root).unwrap();
    let elsewhere = e.core.home.clone().unwrap().join("Elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("keep.txt"), "mine").unwrap();
    for (stamp, folder) in [(STAMP, &elsewhere), (STAMP2, &root)] {
        let id = e
            .core
            .ensure_adhoc_meeting(
                stamp,
                Some("Call"),
                &[],
                graph::timestamp(START),
                crate::recording::TEAMS_CALL,
                crate::recording::ArmBy::Record,
            )
            .unwrap();
        let mut stored = e
            .core
            .repo()
            .unwrap()
            .record(KIND, &id, None, Some("personal"))
            .unwrap();
        stored.data["folder"] = json!(folder.to_string_lossy());
        put(&e.core, stored);
        ready_part(&e, &id, stamp, 0, "Please send the deck to Anna by Friday.");
        let answer = delete_parts(&e, &id, json!([stamp])).await.unwrap();
        assert_eq!(
            answer,
            json!({"deleted": "meeting", "folderKept": folder.to_string_lossy()})
        );
        assert!(folder.is_dir(), "{} stays", folder.display());
    }
    assert_eq!(text(&elsewhere.join("keep.txt")), "mine");
}
