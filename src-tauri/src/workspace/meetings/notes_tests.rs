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

const FOLDER: &str = "2026-11-04_160426-philips-codemie-conversations-syncup";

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
        "Meeting: Philips CodeMie conversations syncup · 2026-11-04 (Wednesday), 16:00–16:30"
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
async fn meeting_notes_with_run_uses_that_profile_and_model() {
    let n = notes_env(vec![
        outcome("# Chosen", json!([])),
        outcome("# Route", json!([])),
    ]);
    let e = &n.e;
    downloaded(e, "m1").await;
    let refused = make_notes(
        e,
        "m1",
        "meeting-notes",
        json!({"run": {"profile": "codemie:prod", "model": "opus"}}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "validation");
    assert_eq!(refused.field.as_deref(), Some("run"));
    assert!(notes_jobs(&e.core).is_empty(), "nothing is queued");
    let queued = make_notes(
        e,
        "m1",
        "meeting-notes",
        json!({"run": {"profile": "codemie:prod", "model": "haiku"}}),
    )
    .await
    .unwrap();
    run_jobs(&e.core).await;
    let done = job_by_id(&e.core, queued["jobId"].as_str().unwrap());
    assert_eq!(done.state, "succeeded", "{done:?}");
    assert_eq!(
        done.payload["run"],
        json!({"profile": "codemie:prod", "model": "haiku"})
    );
    // The next run, asked for without one, uses the route again.
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let calls = n.runner.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].profile_id, "codemie:prod");
    assert_eq!(calls[0].model.as_deref(), Some("haiku"));
    assert_eq!(calls[1].profile_id, "claude");
    let runs = e.core.repo().unwrap().records_of_kind("ai_run").unwrap();
    let chosen: Vec<_> = runs
        .iter()
        .filter(|r| r.data["chosen"] == true)
        .map(|r| r.data["profile"].clone())
        .collect();
    assert_eq!(chosen, [json!("codemie:prod")]);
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
    let skills = e.core.home.clone().unwrap().join(".claude/skills");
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
        outcome("# Philips", json!([])),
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
        json!({"field": "title", "value": "Philips", "template": "short-summary", "autoNotes": true}),
    )
    .await
    .unwrap();
    // A Philips meeting that ended 10 minutes ago, its transcript saved now.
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
                "Philips quick call",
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

/// Review fix (Important 2 / Task 5 brief step 3's pin): a Formal-summary-style job
/// (`meeting_notes:auto:<id>:<template>`) must not stand in for the meeting's own one automatic
/// attempt (`meeting_notes:auto:<id>`) — the round must still queue the plain key.
#[tokio::test]
async fn a_summary_job_does_not_stand_in_for_the_meetings_own_automatic_notes() {
    let n = notes_env(vec![]);
    let e = &n.e;
    op(
        &e.core,
        Operation::MeetingRuleSave,
        json!({"field": "title", "value": "Philips", "template": "short-summary", "autoNotes": true}),
    )
    .await
    .unwrap();
    let end = now() - 600;
    put(
        &e.core,
        event("m1", SYNC, &rfc(end - 1800), &rfc(end), json!({})),
    );
    teams(&e.graph, &rfc(end - 1500), LONG_VTT);
    meetings_round_at(&e.core, now()).unwrap();
    run_jobs(&e.core).await;
    assert_eq!(meeting(&e.core, "m1").state, MeetingState::Downloaded);

    // A Formal-summary automation already queued its own job for this meeting, under its own
    // key, before the meeting's automatic attempt was due.
    {
        let mut r = e.core.repo().unwrap();
        r.enqueue(&crate::workspace::new_job(
            "meeting_notes",
            "meeting_notes:auto:m1:formal-summary".into(),
            Some("personal".into()),
            Some(ACCT.into()),
            now(),
            json!({}),
            json!({"meetingId": "m1", "title": SYNC, "templateId": "formal-summary",
                "notesKey": "m1:formal-summary", "wishes": "", "findTasks": false,
                "auto": true, "step": null, "steps": []}),
        ))
        .unwrap();
    }

    // The rule waits 15 minutes after the meeting; at that point the round still queues the
    // meeting's own automatic key, undeterred by the summary job that already exists for it.
    meetings_round_at(&e.core, end + 15 * 60).unwrap();
    let auto = notes_jobs(&e.core);
    assert!(
        auto.iter().any(|j| j.key == "meeting_notes:auto:m1"),
        "{auto:?}"
    );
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
        json!({"field": "org", "value": "philips", "template": "meeting-notes"}),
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
        vec![
            "Meeting notes",
            "Short summary",
            "Formal summary",
            "My client recap"
        ]
    );
    let own = &s["noteTemplates"][3];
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
        rule(json!({"field": "title", "value": "Philips", "template": mine, "autoNotes": true}))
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
    assert_eq!(deleted["body"]["value"], "Philips");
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
    use std::os::unix::fs::PermissionsExt;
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
    // A file Connect may not read: an error that names it, and nothing is written over it.
    let tags = root.join("tags.md");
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
    // A folder where the file should be.
    std::fs::remove_file(&tags).unwrap();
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
            "---\ntitle: Philips CodeMie conversations syncup — 2026-11-04\ntags: [meeting, philips]\n---\n# Philips CodeMie conversations syncup\n\n## TL;DR\n- The demo is ready.\n\n## Action Items\n| Owner | Action | Due | Said at |\n|---|---|---|---|\n| Taylor Morgan | Send the notes | — | [00:20] |",
            json!([{"title": "Send the notes", "owner": "Taylor Morgan", "due": "", "line": 3, "confidence": "high"}]),
        ),
        outcome(
            "# Philips CodeMie conversations syncup\n\n## Summary\nThe weekly sync: the demo is ready.\n\n## Action items\n- Taylor Morgan · Send the notes",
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
    let pin = |v: Value| -> Value {
        let text = serde_json::to_string(&v)
            .unwrap()
            .replace(&home.to_string_lossy().to_string(), "/Users/taylor");
        serde_json::from_str(&text).unwrap()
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
        rule("r-off", "title", "Philips", "short-summary", true, false, 0),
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
            "r-philips",
            "org",
            "philips",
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
            json!({"title": "Philips stand-up", "attendees": [person("Jeroen de Vries", "jeroen@philips.com")]}),
            json!({"template": "short-summary", "auto": null}),
        ),
        (
            "title rule",
            json!({"title": "Daily stand-up", "attendees": [person("Sam", "sam@epam.com"), person("Ann", "ann@epam.com"), person("Lee", "lee@epam.com")]}),
            Value::Null,
        ),
        (
            "company rule makes notes automatically",
            json!({"title": "Weekly sync", "organizer": person("Jeroen de Vries", "jeroen@philips.com"), "attendees": [person("Taylor Morgan", "taylor@epam.com")]}),
            Value::Null,
        ),
        (
            "the meeting says no",
            json!({"title": "Weekly sync", "attendees": [person("Anouk Bakker", "anouk@philips.com"), person("Taylor Morgan", "taylor@epam.com"), person("Sam", "sam@epam.com")]}),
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
async fn notes_kept_while_a_save_fails_keep_their_run() {
    let n = notes_env(vec![outcome("# Decisions", json!([]))]);
    let e = &n.e;
    let at = found_but_not_saved(e, "throttled").await;
    make_notes(
        e,
        "m1",
        "short-summary",
        json!({"run": {"profile": "codemie:prod", "model": "haiku"}}),
    )
    .await
    .unwrap();
    run_jobs(&e.core).await;
    let pending = meeting(&e.core, "m1").pending_notes.unwrap();
    assert_eq!(pending.run.as_ref().unwrap().profile, "codemie:prod");
    e.graph.answer_text(&content_url(ONLINE, "t1"), VTT);
    super::round::meetings_round_at(&e.core, at + 600).unwrap();
    let ran = run_jobs_ahead(&e.core, 600).await;
    let notes: Vec<&Job> = ran.iter().filter(|j| j.kind == "meeting_notes").collect();
    assert_eq!(notes.len(), 1, "{ran:#?}");
    assert_eq!(notes[0].state, "succeeded", "{:?}", notes[0]);
    assert_eq!(
        notes[0].payload["run"],
        json!({"profile": "codemie:prod", "model": "haiku"})
    );
    let calls = n.runner.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].profile_id, "codemie:prod");
    assert_eq!(calls[0].model.as_deref(), Some("haiku"));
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

/// The menu bar's "meetings with new notes": `menu_bar_seen` marks a meeting or the automation
/// results seen, and editing or choosing in a meeting stamps it seen in the same request.
#[tokio::test]
async fn menu_bar_seen_clears_and_meeting_ops_stamp() {
    use crate::workspace::menu_bar;
    let n = notes_env(vec![outcome("# A", json!([]))]);
    let e = &n.e;
    downloaded(e, "m1").await;
    let start_over = || menu_bar::reset_seen_for_tests(&mut e.core.repo().unwrap(), now() - 100);
    start_over();
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let menu = || async {
        e.core
            .request(read(Operation::Snapshot, json!({})))
            .await
            .unwrap()["snapshot"]["menuBar"]
            .clone()
    };
    assert_eq!(menu().await["newMeetings"], json!(["m1"]));

    let seen = op(&e.core, Operation::MenuBarSeen, json!({"meetingId": "m1"}))
        .await
        .unwrap();
    assert_eq!(seen, json!({"seen": true}));
    assert_eq!(menu().await["newMeetings"], json!([]));

    // An automation result made after the mark, then seen.
    put(
        &e.core,
        Record {
            id: "run-1".into(),
            kind: "automation_run".into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "automation".into(),
            revision: "v1".into(),
            updated_at: now() - 10,
            data: json!({"automationId": "auto-brief", "status": "ok", "startedAt": now() - 15,
                "delivered": ["today"]}),
        },
    );
    assert_eq!(menu().await["sources"]["automations"], 1);
    op(
        &e.core,
        Operation::MenuBarSeen,
        json!({"automations": true}),
    )
    .await
    .unwrap();
    assert_eq!(menu().await["sources"]["automations"], 0);

    let gone = op(
        &e.core,
        Operation::MenuBarSeen,
        json!({"meetingId": "nope"}),
    )
    .await
    .unwrap_err();
    assert_eq!(gone.code, "not_found");
    assert_eq!(gone.message, "This meeting is no longer available.");
    let nothing = op(&e.core, Operation::MenuBarSeen, json!({}))
        .await
        .unwrap_err();
    assert_eq!(nothing.code, "validation");
    assert_eq!(nothing.message, "Say what was seen.");
    for said in [json!({"meetingId": ""}), json!({"automations": false})] {
        let e = op(&e.core, Operation::MenuBarSeen, said.clone())
            .await
            .unwrap_err();
        assert_eq!(
            (e.code.as_str(), e.message.as_str()),
            ("validation", "Say what was seen."),
            "{said}"
        );
    }

    // Editing the notes stamps the meeting seen.
    start_over();
    assert_eq!(menu().await["newMeetings"], json!(["m1"]));
    op(
        &e.core,
        Operation::MeetingDoc,
        json!({"meetingId": "m1", "docId": "meeting-notes", "action": "edit",
            "text": "# A, edited", "baseVersion": 1, "baseRev": 1}),
    )
    .await
    .unwrap();
    assert_eq!(menu().await["newMeetings"], json!([]));

    // So does choosing in it.
    start_over();
    assert_eq!(menu().await["newMeetings"], json!(["m1"]));
    op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": "m1", "auto": false}),
    )
    .await
    .unwrap();
    assert_eq!(menu().await["newMeetings"], json!([]));
}

/// The stamp finds the meeting under the account that stored it, whichever account is active
/// (`target()` resolves it under the workspace's bound account), and switching accounts does not
/// drop the marks of the other account's meetings.
#[tokio::test]
async fn meeting_stamp_follows_the_meetings_own_account() {
    use crate::workspace::menu_bar;
    let n = notes_env(vec![]);
    let e = &n.e;
    downloaded(e, "m1").await;
    let mut r = e.core.repo().unwrap();
    let mut s = r.settings().unwrap();
    s.active_connection = Some("another-account".into());
    r.settings_update(&s).unwrap();
    menu_bar::mark_meeting(&mut r, "m1", now()).unwrap();
    menu_bar::mark_automations(&mut r, now()).unwrap();
    assert!(menu_bar::seen(&r).meetings.contains_key("m1"));
    let gone = menu_bar::mark_meeting(&mut r, "nope", now()).unwrap_err();
    assert_eq!(gone.code, "not_found");
    assert!(menu_bar::seen(&r).meetings.contains_key("m1"));
}

/// What the runner gives back when a model answered in its text instead of the structured
/// output the schema asked for (an Ollama model behind CodeMie): `invalid_output`, the answer
/// kept as what the run spent.
fn text_answer(text: &str) -> std::result::Result<RunOutcome, AiError> {
    Err(
        AiError::new(ErrorClass::InvalidOutput).with_spent(RunOutcome {
            structured: None,
            text: text.into(),
            usage: Usage::default(),
            cost_usd: None,
            duration_ms: 155_000,
            model: Some("gemma4-26b-64k".into()),
        }),
    )
}

#[tokio::test]
async fn notes_from_a_local_model_are_read_from_its_text() {
    let envelope = r##"{"notesMarkdown": "# Синк\n\n- Решили: пилот в декабре", "tasks": [{"title": "Подготовить демо", "owner": "Marek Novak", "due": "", "line": 1, "confidence": "high",},],}"##;
    let markdown = "# Синк\n\n- Решили: пилот в декабре\n- Марек готовит демо";
    let n = notes_env(vec![
        text_answer(&format!("```json\n{envelope}\n```")),
        text_answer(&format!(
            "Конечно! Вот заметки по встрече:\n\n{envelope}\n\nЕсли нужно, могу сократить."
        )),
        text_answer(&format!(
            "<think>\nThe template wants {{informal}} notes. JSON with notesMarkdown.\n</think>\n{envelope}"
        )),
        text_answer(&format!("<think>Пишу заметки.</think>\n\n{markdown}\n")),
    ]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    for round in 1..=4 {
        make_notes(e, "m1", "meeting-notes", json!({}))
            .await
            .unwrap();
        let ran = run_jobs(&e.core).await;
        let job = ran.iter().find(|j| j.kind == "meeting_notes").unwrap();
        assert_eq!(job.state, "succeeded", "round {round}: {job:?}");
        let notes = text(&dir.join("notes.md"));
        assert!(
            notes.starts_with("# Синк\n\n- Решили: пилот в декабре"),
            "round {round}: {notes}"
        );
        assert!(
            !notes.contains("think") && !notes.contains("```"),
            "{notes}"
        );
        // The task the JSON rounds found, once; the Markdown round finds none.
        assert_eq!(tasks_of(&e.core, "m1").len(), 1, "round {round}");
    }
    assert_eq!(
        text(&dir.join("notes.md")),
        markdown,
        "Markdown with no JSON at all is the notes"
    );
}

#[tokio::test]
async fn a_cut_off_answer_fails_and_run_log_keeps_its_beginning() {
    // A sentinel at the start, cut off by the output limit long after 4,000 characters.
    let long = format!(
        "{{\"notesMarkdown\": \"SENTINEL-OLLAMA-7f3 {}",
        "очень длинные заметки ".repeat(400)
    );
    let n = notes_env(vec![
        text_answer(&long),
        text_answer("<think>Let me think about the {notesMarkdown"),
        text_answer("   "),
    ]);
    let e = &n.e;
    let dir = downloaded(e, "m1").await;
    for _ in 0..3 {
        make_notes(e, "m1", "meeting-notes", json!({}))
            .await
            .unwrap();
        let ran = run_jobs(&e.core).await;
        let job = ran.iter().find(|j| j.kind == "meeting_notes").unwrap();
        assert_eq!(job.error_code.as_deref(), Some("invalid_output"), "{job:?}");
    }
    assert!(!dir.join("notes.md").exists());
    let log = text(&dir.join("run.log"));
    assert!(log.contains("Meeting notes · failed"), "{log}");
    assert!(
        log.contains("Claude’s answer, its first 4,000 characters:"),
        "{log}"
    );
    assert!(log.contains("SENTINEL-OLLAMA-7f3"), "{log}");
    let kept: String = long.chars().take(4000).collect();
    assert!(log.contains(&kept), "the first 4,000 characters");
    assert!(!log.contains(&long.chars().take(4001).collect::<String>()));
    assert!(
        log.contains("<think>Let me think about the {notesMarkdown"),
        "{log}"
    );
    // Never the ledger.
    let runs = e.core.repo().unwrap().records_of_kind("ai_run").unwrap();
    assert_eq!(runs.len(), 3);
    assert!(runs
        .iter()
        .all(|r| !r.data.to_string().contains("SENTINEL")));
}

/// Final review M3: with review off, the tasks the notes find go straight to the active
/// provider, so their push is queued at once rather than left for the background round.
#[tokio::test]
async fn tasks_the_notes_hand_to_a_provider_are_pushed_at_once() {
    let n = notes_env(vec![outcome(
        "# Sync\n\n## Action Items\n- Send the notes",
        json!([{"title": "Send the notes", "owner": "Taylor Morgan", "due": "", "line": 3, "confidence": "high"}]),
    )]);
    let e = &n.e;
    {
        let mut r = e.core.repo().unwrap();
        let mut s = r.settings().unwrap();
        s.tasks.provider = "plugin:todoist".into();
        s.meetings.review = false;
        r.settings_update(&s).unwrap();
    }
    downloaded(e, "m1").await;
    make_notes(e, "m1", "meeting-notes", json!({}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let tasks = tasks_of(&e.core, "m1");
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].data["pending"], true, "{}", tasks[0].data);
    assert!(
        !jobs(&e.core, "task_sync").is_empty(),
        "a task_sync job was queued"
    );
}

// ------------------------------------------------- plugin note templates (plugin-templates §3)

use crate::workspace::plugin_templates::testing as plugin;

const FEEDBACK: &str = "plugin.people.feedback";

fn rules_of(core: &Core) -> Vec<super::rules::Rule> {
    let mut rules: Vec<super::rules::Rule> = core
        .repo()
        .unwrap()
        .local_records("personal", super::rules::KIND)
        .unwrap()
        .iter()
        .filter_map(super::rules::from_record)
        .collect();
    rules.sort_by_key(|r| r.order);
    rules
}

/// The template `resolve` gives meeting `id` from what is stored now, and why.
fn resolved(core: &Core, id: &str) -> (String, super::templates::Why) {
    let m = meeting(core, id);
    let rules = rules_of(core);
    let r = core.repo().unwrap();
    let event = r.record("event", id, Some(ACCT), None).unwrap();
    let all = core.note_templates(&r.local_records("personal", super::templates::KIND).unwrap());
    let settings = r.settings().unwrap().meetings;
    let (t, why) = super::templates::resolve(&m, &event.data, &rules, &settings, &all);
    (t.id, why)
}

#[tokio::test]
async fn make_notes_and_a_meetings_choice_take_a_plugin_template_while_it_is_there() {
    let n = notes_env(vec![]);
    let e = &n.e;
    plugin::install_feedback(&e.core);
    downloaded(e, "m1").await;
    let queued = make_notes(e, "m1", FEEDBACK, json!({})).await.unwrap();
    let job = job_by_id(&e.core, queued["jobId"].as_str().unwrap());
    assert_eq!(job.payload["templateId"], FEEDBACK);
    assert_eq!(job.payload["notesKey"], format!("m1:{FEEDBACK}"));
    op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": "m1", "template": FEEDBACK}),
    )
    .await
    .unwrap();
    assert_eq!(meeting(&e.core, "m1").template.as_deref(), Some(FEEDBACK));
    assert_eq!(
        resolved(&e.core, "m1"),
        (FEEDBACK.to_string(), super::templates::Why::Meeting)
    );

    // Off: Make notes can't use it; the meeting keeps its choice and uses the rule, then the
    // default.
    op(
        &e.core,
        Operation::MeetingRuleSave,
        json!({"field": "title", "value": "Philips", "template": "short-summary"}),
    )
    .await
    .unwrap();
    plugin::turn(&e.core, "people", false);
    let err = make_notes(e, "m1", FEEDBACK, json!({})).await.unwrap_err();
    assert_eq!(
        (err.code.as_str(), err.message.as_str()),
        ("validation", "Choose a note template.")
    );
    let rule = rules_of(&e.core)[0].id.clone();
    assert_eq!(
        resolved(&e.core, "m1"),
        (
            "short-summary".to_string(),
            super::templates::Why::Rule(rule.clone())
        )
    );
    op(&e.core, Operation::MeetingRuleDelete, json!({"id": rule}))
        .await
        .unwrap();
    assert_eq!(
        resolved(&e.core, "m1"),
        ("meeting-notes".to_string(), super::templates::Why::Default)
    );
    assert_eq!(meeting(&e.core, "m1").template.as_deref(), Some(FEEDBACK));
    // Back on: the choice works again.
    plugin::turn(&e.core, "people", true);
    assert_eq!(
        resolved(&e.core, "m1"),
        (FEEDBACK.to_string(), super::templates::Why::Meeting)
    );
}

#[tokio::test]
async fn a_queued_plugin_template_runs_its_prompt_or_fails_once_it_is_gone() {
    let n = notes_env(vec![outcome("# Feedback", json!([]))]);
    let e = &n.e;
    plugin::install_feedback(&e.core);
    downloaded(e, "m1").await;
    make_notes(e, "m1", FEEDBACK, json!({})).await.unwrap();
    let ran = run_jobs(&e.core).await;
    assert_eq!(ran[0].state, "succeeded", "{:?}", ran[0].result);
    let calls = n.runner.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].input["instructions"]
        .as_str()
        .unwrap()
        .contains("Write feedback for Taylor Morgan"));
    assert_eq!(meeting(&e.core, "m1").docs[0].template, FEEDBACK);

    // Queued while it was on, run after it went off: fails as a deleted template does.
    let queued = make_notes(e, "m1", FEEDBACK, json!({})).await.unwrap();
    plugin::turn(&e.core, "people", false);
    run_jobs(&e.core).await;
    let job = job_by_id(&e.core, queued["jobId"].as_str().unwrap());
    assert_eq!(job.state, "failed");
    assert!(job
        .result
        .as_deref()
        .unwrap()
        .contains("This note template no longer exists. Choose another one."));
    assert_eq!(n.runner.calls().len(), 1, "Claude is not asked");
}

/// Notes asked for with the plugin's template while the save failed: queued after the next save
/// while the plugin is on; dropped, as for a deleted template, once it is off.
#[tokio::test]
async fn notes_waiting_for_a_save_follow_a_plugin_template() {
    for on in [true, false] {
        let n = notes_env(vec![outcome("# Feedback", json!([]))]);
        let e = &n.e;
        plugin::install_feedback(&e.core);
        let at = found_but_not_saved(e, "throttled").await;
        make_notes(e, "m1", FEEDBACK, json!({})).await.unwrap();
        run_jobs(&e.core).await;
        assert_eq!(
            meeting(&e.core, "m1").pending_notes.unwrap().template_id,
            FEEDBACK
        );
        if !on {
            plugin::turn(&e.core, "people", false);
        }
        e.graph.answer_text(&content_url(ONLINE, "t1"), VTT);
        super::round::meetings_round_at(&e.core, at + 600).unwrap();
        run_jobs_ahead(&e.core, 600).await;
        let m = meeting(&e.core, "m1");
        assert!(m.pending_notes.is_none(), "{on}");
        let notes = notes_jobs(&e.core);
        if on {
            assert_eq!(notes.len(), 2, "{on}");
            let after = notes.iter().find(|j| j.state == "succeeded").unwrap();
            assert_eq!(after.payload["templateId"], FEEDBACK);
            assert_eq!(m.docs[0].template, FEEDBACK);
        } else {
            assert_eq!(notes.len(), 1, "only the failed one: {notes:#?}");
            assert!(m.docs.is_empty());
            assert!(n.runner.calls().is_empty());
        }
    }
}

#[tokio::test]
async fn automatic_notes_take_the_rules_plugin_template_and_its_newest_prompt() {
    // Right after a save: a meeting that asked for its notes at once.
    let n = notes_env(vec![outcome("# Feedback", json!([]))]);
    let e = &n.e;
    plugin::install_feedback(&e.core);
    op(
        &e.core,
        Operation::MeetingRuleSave,
        json!({"field": "title", "value": "Philips", "template": FEEDBACK, "autoNotes": true}),
    )
    .await
    .unwrap();
    put(&e.core, event("m1", SYNC, START, END, json!({})));
    op(
        &e.core,
        Operation::MeetingSet,
        json!({"meetingId": "m1", "auto": true}),
    )
    .await
    .unwrap();
    teams(&e.graph, CREATED, VTT);
    op(&e.core, Operation::MeetingCheck, json!({"meetingId": "m1"}))
        .await
        .unwrap();
    run_jobs(&e.core).await;
    let auto = notes_jobs(&e.core);
    assert_eq!(auto.len(), 1);
    assert_eq!(auto[0].key, "meeting_notes:auto:m1");
    assert_eq!(auto[0].payload["templateId"], FEEDBACK);
    assert_eq!(auto[0].state, "succeeded", "{:?}", auto[0].result);

    // From the round: the rule's template, with the prompt the installed file has at the run.
    let n = notes_env(vec![outcome("# Feedback", json!([]))]);
    let e = &n.e;
    plugin::install_feedback(&e.core);
    op(
        &e.core,
        Operation::MeetingRuleSave,
        json!({"field": "title", "value": "Philips", "template": FEEDBACK, "autoNotes": true}),
    )
    .await
    .unwrap();
    let end = now() - 600;
    put(
        &e.core,
        event("auto", SYNC, &rfc(end - 1800), &rfc(end), json!({})),
    );
    teams(&e.graph, &rfc(end - 1500), LONG_VTT);
    meetings_round_at(&e.core, now()).unwrap();
    run_jobs(&e.core).await;
    meetings_round_at(&e.core, end + 15 * 60).unwrap();
    let auto = notes_jobs(&e.core);
    assert_eq!(auto.len(), 1);
    assert_eq!(auto[0].payload["templateId"], FEEDBACK);
    let file = plugin::installed(&e.core, "people").join("templates/feedback.json");
    let mut changed = plugin::feedback();
    changed["note"]["prompt"] = json!("VERSION TWO for {{me}}");
    std::fs::write(&file, changed.to_string()).unwrap();
    e.core.refresh_plugin_templates();
    assert!(n.runner.calls().is_empty(), "nothing ran before it");
    run_jobs_ahead(&e.core, 300).await;
    let calls = n.runner.calls();
    assert_eq!(calls.len(), 1);
    let instructions = calls[0].input["instructions"].as_str().unwrap();
    assert!(instructions.contains("VERSION TWO for Taylor Morgan"));
    assert!(!instructions.contains("Write feedback"));
}

/// The rule's plugin template is off: the rule still makes notes, with the default, or with
/// Meeting notes when the default is that missing template too.
#[tokio::test]
async fn automatic_notes_fall_back_when_the_rules_plugin_template_is_gone() {
    for (default, used) in [
        ("short-summary", "short-summary"),
        (FEEDBACK, "meeting-notes"),
    ] {
        let n = notes_env(vec![]);
        let e = &n.e;
        plugin::install_feedback(&e.core);
        op(
            &e.core,
            Operation::MeetingRuleSave,
            json!({"field": "title", "value": "Philips", "template": FEEDBACK, "autoNotes": true}),
        )
        .await
        .unwrap();
        {
            let mut r = e.core.repo().unwrap();
            let mut s = r.settings().unwrap();
            s.meetings.default_template = default.into();
            r.settings_update(&s).unwrap();
        }
        plugin::turn(&e.core, "people", false);
        let end = now() - 600;
        put(
            &e.core,
            event("auto", SYNC, &rfc(end - 1800), &rfc(end), json!({})),
        );
        teams(&e.graph, &rfc(end - 1500), LONG_VTT);
        meetings_round_at(&e.core, now()).unwrap();
        run_jobs(&e.core).await;
        meetings_round_at(&e.core, end + 15 * 60).unwrap();
        let auto = notes_jobs(&e.core);
        assert_eq!(auto.len(), 1, "{default}");
        assert_eq!(auto[0].payload["templateId"], used, "{default}");
        // Nothing the person chose was rewritten.
        assert_eq!(rules_of(&e.core)[0].template, FEEDBACK);
        let s = e.core.repo().unwrap().settings().unwrap();
        assert_eq!(s.meetings.default_template, default);
    }
}

#[tokio::test]
async fn rules_take_a_plugin_template_only_while_it_is_there_except_for_undo() {
    let e = env();
    let rule = |data: Value| op(&e.core, Operation::MeetingRuleSave, data);
    plugin::install_feedback(&e.core);
    let id = rule(json!({"field": "title", "value": "Philips", "template": FEEDBACK}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let other = rule(json!({"field": "title", "value": "Sprint", "template": "short-summary"}))
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    plugin::turn(&e.core, "people", false);
    let refused = |what: &str, err: WorkspaceError| {
        assert_eq!(
            (
                err.code.as_str(),
                err.field.as_deref(),
                err.message.as_str()
            ),
            ("validation", Some("template"), "Choose a note template."),
            "{what}"
        );
    };
    // A new or changed choice is refused.
    refused(
        "new",
        rule(json!({"field": "title", "value": "Retro", "template": FEEDBACK}))
            .await
            .unwrap_err(),
    );
    refused(
        "changed",
        rule(json!({"id": other, "template": FEEDBACK}))
            .await
            .unwrap_err(),
    );
    // A rule that already has it keeps it through other changes.
    rule(json!({"id": id, "value": "Philips sync"}))
        .await
        .unwrap();
    assert_eq!(rules_of(&e.core)[0].template, FEEDBACK);

    // Undo of a delete: restore brings back a missing plugin template, and nothing else.
    let deleted = op(&e.core, Operation::MeetingRuleDelete, json!({"id": id}))
        .await
        .unwrap();
    let mut body = deleted["body"].clone();
    body["id"] = id.clone().into();
    refused("no restore", rule(body.clone()).await.unwrap_err());
    let mut gone = body.clone();
    gone["template"] = "gone-recap".into();
    gone["restore"] = true.into();
    refused("not a plugin's", rule(gone).await.unwrap_err());
    let mut restore = body.clone();
    restore["restore"] = true.into();
    refused(
        "the rule exists",
        rule(json!({"id": other, "template": FEEDBACK, "restore": true}))
            .await
            .unwrap_err(),
    );
    rule(restore).await.unwrap();
    let back = rules_of(&e.core);
    assert_eq!(back[0].id, id);
    assert_eq!(back[0].template, FEEDBACK);
    assert_eq!(back[0].value, "Philips sync");
}

#[tokio::test]
async fn plugin_templates_cant_be_changed_or_deleted() {
    let e = env();
    plugin::install_feedback(&e.core);
    op(
        &e.core,
        Operation::MeetingRuleSave,
        json!({"field": "title", "value": "Philips", "template": FEEDBACK}),
    )
    .await
    .unwrap();
    {
        let mut r = e.core.repo().unwrap();
        let mut s = r.settings().unwrap();
        s.meetings.default_template = FEEDBACK.into();
        s.meetings.summary_tabs = vec![FEEDBACK.into()];
        r.settings_update(&s).unwrap();
    }
    for (op_, data) in [
        (
            Operation::TemplateSave,
            json!({"id": FEEDBACK, "name": "Mine now", "prompt": "p"}),
        ),
        (
            Operation::TemplateSave,
            json!({"id": "plugin.other.x", "name": "X", "prompt": "p"}),
        ),
        (Operation::TemplateDelete, json!({"id": FEEDBACK})),
        (Operation::TemplateDelete, json!({"id": "plugin.gone.x"})),
    ] {
        let err = op(&e.core, op_, data.clone()).await.unwrap_err();
        assert_eq!(
            (err.code.as_str(), err.message.as_str()),
            (
                "validation",
                "Plugin templates can't be changed. Edit a copy instead."
            ),
            "{data}"
        );
    }
    // Nothing was written.
    let r = e.core.repo().unwrap();
    assert!(r
        .local_records("personal", super::templates::KIND)
        .unwrap()
        .is_empty());
    let s = r.settings().unwrap().meetings;
    assert_eq!(s.default_template, FEEDBACK);
    assert_eq!(s.summary_tabs, vec![FEEDBACK.to_string()]);
    drop(r);
    assert_eq!(rules_of(&e.core)[0].template, FEEDBACK);
}

#[tokio::test]
async fn notes_job_syncs_to_knowledge_for_make_notes_rule_and_default_setting() {
    use crate::workspace::plugin_data::tests::Heard;
    use crate::workspace::plugin_data::PluginCaller;
    use futures_util::future::BoxFuture;
    use std::sync::Mutex;

    struct RecordedPluginCalls {
        calls: Mutex<Vec<(String, String, Value)>>,
        next_state: Mutex<&'static str>,
    }
    impl Default for RecordedPluginCalls {
        fn default() -> Self {
            Self {
                calls: Mutex::new(Vec::new()),
                next_state: Mutex::new("saved"),
            }
        }
    }
    impl PluginCaller for RecordedPluginCalls {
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
            "value": "Philips",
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
