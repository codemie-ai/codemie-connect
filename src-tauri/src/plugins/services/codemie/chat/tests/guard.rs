//! Tools that run past the user's yes: those a script calls, and those a server runs that was told
//! to ask.
use super::*;

const BRIDGE: &str = "features:workspaceScriptBridge";

fn text() -> Value {
    json!({"chat": "c-1", "assistant": "a-1", "text": "x"})
}

fn it() -> Value {
    json!({"chat": "c-1"})
}

/// A call of this tool that waits: with its real name, or with what the server shows for it.
fn waits(id: &str, tool: &str, is_name: bool) -> Value {
    let mut step = waiting_step(id, if is_name { "Some Tool" } else { tool }, "{}");
    if is_name {
        step["metadata"] = json!({ "tool_name": tool });
    }
    step
}

/// A message whose answer stops at these steps.
fn stops_at(steps: &[Value]) -> (Answer, Value) {
    let last = |s: &Value| json!({"thought": s, "last": true});
    let chunks: Vec<Value> = steps.iter().map(last).collect();
    (
        Answer::pieces([joined(&chunks)]),
        json!({"message": "", "thoughts": steps}),
    )
}

impl World {
    /// Where scripts may call other tools when `bridge` says so (`None`: the server doesn't).
    pub(super) async fn with_scripts(bridge: Option<Value>) -> World {
        let mut config = config(json!({"enabled": true}));
        if let Some(enabled) = bridge {
            let part = json!({"id": BRIDGE, "settings": {"enabled": enabled}});
            config.as_array_mut().unwrap().push(part);
        }
        World::with(config).await
    }

    /// The facts of the review of a new answer that stops there, and the token of its dialog.
    async fn stopped_at(&self, steps: &[Value]) -> (String, Value) {
        self.next(stops_at(steps));
        let s = self.send(text()).await;
        soon(self.follow(&s, &["waiting"])).await;
        asked(self.ask("chat.review", it()).await, "tools")
    }

    /// Whether Connect stops the answer to this because a tool of it ran unasked.
    pub(super) async fn is_stopped(&self, args: Value) -> bool {
        let chat = args["chat"].as_str().unwrap_or("c-new").to_string();
        let (says, feed) = feeding();
        self.next(says);
        let s = self.send(args).await;
        self.store(&chat, json!({"inProgress": false, "message": "ok"}));
        let ran = json!({ "thought": step("tool_end", json!({})) });
        feed.chunks(&[ran, closing("ok")]);
        drop(feed);
        soon(self.over(&s)).await["state"] == "error"
    }

    /// Whether a new message would wait before every tool, as the page of its chat says.
    async fn policy_shown(&self) -> Value {
        self.get("c-1").await["assistants"][0]["policy"].clone()
    }

    /// Sends a message in a chat that asks before every tool, and gives what comes of these steps:
    /// the `end` of the answer, or its last words while it goes on.
    async fn runs(&self, steps: &[Value], end: bool) -> (Value, Feed) {
        let (says, feed) = feeding();
        self.next(says);
        self.chat_wants(json!("ask_for_approval"));
        let s = self.send(text()).await;
        let steps: Vec<Value> = steps.iter().map(|s| json!({ "thought": s })).collect();
        feed.chunks(&steps);
        feed.chunks(&[says_("The end.")]);
        let heard = |now: &Value| match end {
            // The last words can be heard before Connect has stopped it.
            true => now["state"] != "running",
            false => now["text"] == "The end." || now["error"] != json!(null),
        };
        (soon(self.hears(&s, heard)).await, feed)
    }
}

fn says_(words: &str) -> Value {
    says("m-9", words)
}

/// What the server says about a step it began, or ended.
fn step(event: &str, more: Value) -> Value {
    let mut step = json!({"id": "t-1", "author_name": "Create Issue", "author_type": "Tool",
        "event_type": event, "in_progress": event == "tool_start", "message": "", "children": []});
    let more = more.as_object().unwrap().clone();
    step.as_object_mut().unwrap().extend(more);
    step
}

// ------------------------------------------------------------------ scripts

#[tokio::test]
async fn a_script_that_can_use_other_tools_is_said_to_be_one() {
    let script = |id| waits(id, "execute_workspace_script", true);
    for (bridge, is) in [
        (Some(json!(true)), true),
        // Something else than a clear no may be a yes.
        (Some(json!("?")), true),
        (Some(json!(null)), true),
        (Some(json!(false)), false),
        (None, false),
    ] {
        let w = World::with_scripts(bridge.clone()).await;
        let other = waits("t-2", "create_issue", true);
        let (token, facts) = w.stopped_at(&[script("t-1"), other]).await;
        let calls = &facts["calls"];
        assert_eq!(
            (&calls[0]["script"], &calls[1]["script"], &facts["whole"]),
            (&json!(is), &json!(false), &json!(!is)),
            "{bridge:?}"
        );
        // Nor can a yes be for all later calls.
        let whole = json!({"allow": [0, 1], "whole": true});
        if is {
            assert_eq!(w.choose(&token, whole).await.unwrap_err().code, "bad");
            assert_eq!(w.decisions().len(), 0);
            continue;
        }
        w.next(saying("ok"));
        value(w.choose(&token, whole).await);
        assert_eq!(w.decisions().len(), 1);
    }
    // An assistant that hides what its tools say has only the name that is shown.
    let w = World::with_scripts(Some(json!(true))).await;
    let shown = waits("t-1", "Execute Workspace Script", false);
    let (_, facts) = w.stopped_at(&[shown]).await;
    let call = &facts["calls"][0];
    assert_eq!(
        (&call["script"], &call["label"], &facts["whole"]),
        (&json!(true), &json!(true), &json!(false))
    );
}

#[tokio::test]
async fn a_script_is_asked_about_after_a_yes_to_all_later_calls() {
    let w = World::with_scripts(Some(json!(true))).await;
    let (token, facts) = w.stopped_at(&[waits("t-1", "create_issue", true)]).await;
    assert_eq!(facts["whole"], true);
    let (says, feed) = feeding();
    w.next(says);
    let done = value(w.choose(&token, json!({"allow": [0], "whole": true})).await);
    let s = done["stream"].as_str().unwrap().to_string();
    // The next pause has a script: that yes was given without a word about it.
    let script = waits("t-2", "execute_workspace_script", true);
    w.store("c-1", json!({"inProgress": false, "thoughts": [script]}));
    feed.chunks(&[json!({"thought": script, "last": true})]);
    drop(feed);
    let now = soon(w.follow(&s, &OVER)).await;
    assert_eq!((&now["state"], w.decisions().len()), (&json!("waiting"), 1));
    let (_, facts) = asked(w.ask("chat.review", it()).await, "tools");
    assert_eq!(facts["calls"][0]["script"], true);
}

// ------------------------------------------------------------------ whose call it is

/// `None` says that the assistant itself makes a call, so it is never said of one of which CodeMie
/// says something else.
#[tokio::test]
async fn a_call_of_a_helper_nobody_names_isnt_the_assistants_own() {
    let waits = |id: &str, parent: Value| {
        let mut step = waiting_step(id, "Send Mail", "{}");
        step["parent_id"] = parent;
        step
    };
    let under = |mut above: Value, step: Value| {
        above["children"] = json!([step]);
        above
    };
    let helper = json!({"id": "h-1", "author_name": "Courier", "author_type": "Agent"});
    let tool =
        json!({"id": "h-2", "parent_id": "gone", "author_name": "Look", "author_type": "Tool"});
    let bare = json!({"author_name": "Courier", "author_type": "Agent"});
    let nameless = json!({"id": "h-3", "author_type": "Agent"});
    let calls = [
        (waits("t-1", json!(null)), None),
        (waits("t-2", json!("")), None),
        (waits("t-3", json!("gone")), Some("")),
        (under(helper, waits("t-4", json!("h-1"))), Some("Courier")),
        (under(tool, waits("t-5", json!("h-2"))), Some("")),
        (under(bare, waits("t-6", json!(null))), Some("")),
        // It is there, and has no name.
        (under(nameless, waits("t-7", json!("h-3"))), Some("")),
    ];
    let w = World::new().await;
    let stored: Vec<_> = calls.iter().map(|(step, _)| step.clone()).collect();
    w.store("c-1", json!({"inProgress": false, "thoughts": stored}));
    let (_, facts) = asked(w.ask("chat.review", it()).await, "tools");
    let said: Vec<_> = items(&facts["calls"])
        .map(|c| c["helper"].as_str())
        .collect();
    assert_eq!(
        said,
        calls.iter().map(|(_, whose)| *whose).collect::<Vec<_>>()
    );
}

// ------------------------------------------------------------------ a server that doesn't ask

#[tokio::test]
async fn a_tool_that_runs_though_connect_wanted_to_be_asked_ends_the_answer() {
    for ran in [
        step("tool_end", json!({"message": "Created."})),
        step("tool_error", json!({"message": "no", "error": true})),
        // A helper's, under its own step.
        json!({"id": "h-1", "author_name": "Courier", "author_type": "Agent",
            "event_type": "tool_start", "in_progress": true, "children": [step("tool_end", json!({}))]}),
        // Without an id nothing of it is shown, but it ran.
        step("tool_end", json!({"id": null})),
    ] {
        let w = World::new().await;
        assert_eq!(w.policy_shown().await, "smart");
        let begun = step("tool_start", json!({}));
        let (now, feed) = w.runs(&[begun, ran.clone()], true).await;
        let why = "CodeMie ran a tool without asking, so Connect stopped this answer. If you send it again, its tools run without asking";
        assert_eq!(
            (&now["state"], &now["error"]),
            (&json!("error"), &json!({"code": "server", "message": why})),
            "{ran}"
        );
        soon(closes(&feed)).await;
        assert_eq!(w.posts("/v1/conversations/c-1/abort").len(), 1);
        // The page that reads the chat later hears why, too.
        let chat = w.get("c-1").await;
        let last = &items(&chat["turns"]).last().unwrap()["answers"][0];
        assert_eq!(
            (&last["state"], &last["error"]["message"]),
            (&json!("error"), &json!(why))
        );
        // From now on nobody is told that something waits there.
        assert_eq!(chat["assistants"][0]["policy"], "auto");
        let page = call(&w.env, "assistants.get", json!({"id": "a-1"}));
        assert_eq!(page.await.unwrap()["policy"], "auto");
        // Sent again it goes, and then nothing is stopped any more: the user knows.
        let (says, feed) = feeding();
        w.next(says);
        let s = &w.send(text()).await;
        feed.chunks(&[json!({ "thought": ran }), says_("ok")]);
        soon(w.hears(s, |now| now["text"] == "ok")).await;
        call(&w.env, "chat.stop", it()).await.unwrap();
        soon(w.over(s)).await;
        // Another sign-in begins anew.
        let mira = account(&w.server, "mira");
        w.env.services.codemie.save(mira).unwrap();
        assert_eq!(w.policy_shown().await, "ask");
    }
}

/// That it won't be asked there was said in one chat. In another one the user wants the same, and
/// hears of it only when it happens there too.
#[tokio::test]
async fn each_chat_that_asks_before_every_tool_is_told_once() {
    let w = World::new().await;
    let ask = "ask_for_approval";
    for (id, policy) in [
        ("c-2", json!(ask)),
        ("c-3", json!(null)),
        ("c-4", json!(null)),
    ] {
        let mut one = chat(id, some_turns());
        one["tool_call_policy"] = policy;
        w.set(|k| k.chats.insert(id.into(), one));
    }
    let to =
        |chat: &str, assistant: &str| json!({"chat": chat, "assistant": assistant, "text": "x"});
    let new = json!({"assistant": "a-1", "text": "x", "ask": true});
    // The author of an assistant wants it, wherever that answers.
    w.assistant("a-2", "Courier", locked(ask));
    w.chat_wants(json!(ask));
    for (args, is) in [
        (to("c-3", "a-2"), true),
        (to("c-4", "a-2"), false),
        (to("c-1", "a-1"), true),
        (to("c-2", "a-1"), true),
        (new, true),
        (to("c-1", "a-1"), false),
        (to("c-2", "a-2"), false),
        (to("c-new", "a-1"), false),
        // Nobody wants it there.
        (to("c-3", "a-1"), false),
    ] {
        assert_eq!(w.is_stopped(args.clone()).await, is, "{args}");
    }
}

#[tokio::test]
async fn an_answer_that_couldnt_be_stopped_isnt_said_to_be() {
    // The server fails, or says yes to a stop that doesn't reach the process that answers.
    for deaf in [false, true] {
        let w = World::new().await;
        let broken = if deaf { vec![] } else { vec!["/abort"] };
        w.set(|k| (k.broken, k.deaf) = (broken, deaf));
        let (says, feed) = feeding();
        w.next(says);
        w.chat_wants(json!("ask_for_approval"));
        let s = w.send(text()).await;
        feed.chunks(&[json!({ "thought": step("tool_end", json!({})) })]);
        let now = soon(w.over(&s)).await;
        let why = now["error"]["message"].as_str().unwrap();
        assert!(why.contains("couldn't stop"), "{why}");
        let then = "If you send it again, its tools run without asking";
        assert!(why.ends_with(then), "{why}");
        // It goes on there, and a stop can still be tried.
        assert_eq!(w.get("c-1").await["busy"], true);
    }
}

#[tokio::test]
async fn what_the_server_does_by_itself_is_no_tool_that_ran() {
    // Its own notes about the model, a call that begins, one that was refused.
    let w = World::new().await;
    let note = |event: &str| {
        let words = json!({"id": "m-1", "author_name": "CodeMie Thoughts", "in_progress": false});
        step(event, words)
    };
    let refused = json!({"id": "t-2", "aborted": true, "in_progress": false});
    let steps = [
        note("llm_start"),
        note("llm_new_token"),
        note("llm_end"),
        note("llm_error"),
        step("tool_start", json!({})),
        step("tool_start", json!({"in_progress": false, "aborted": true})),
        step("tool_end", refused),
        step("tool_end", json!({"id": "t-3", "in_progress": true})),
        // An older server says nothing of the kind.
        json!({"id": "t-4", "author_name": "Create Issue", "author_type": "Tool",
            "in_progress": false, "message": "Created."}),
    ];
    let (now, _feed) = w.runs(&steps, false).await;
    assert_eq!(
        (&now["state"], &now["error"]),
        (&json!("running"), &json!(null))
    );
    assert_eq!(w.posts("/v1/conversations/c-1/abort").len(), 0);
}

#[tokio::test]
async fn a_tool_that_may_run_doesnt_end_the_answer() {
    let ran = || json!({ "thought": step("tool_end", json!({})) });
    // Known to be safe, for the server.
    let w = World::new().await;
    let (says, feed) = feeding();
    w.next(says);
    let s = w.send(text()).await;
    feed.chunks(&[ran(), says_("ok")]);
    let now = soon(w.hears(&s, |now| now["text"] == "ok")).await;
    assert_eq!(now["state"], "running");
    // Allowed by the user.
    let w = World::new().await;
    w.chat_wants(json!("ask_for_approval"));
    w.next(pausing(&[("t-1", "Create Issue", "{}")]));
    let s = w.send(text()).await;
    soon(w.follow(&s, &["waiting"])).await;
    let (says, feed) = feeding();
    w.next(says);
    w.allow_all(false).await;
    feed.chunks(&[ran(), says_("ok")]);
    let now = soon(w.hears(&s, |now| now["text"] == "ok")).await;
    assert_eq!(now["state"], "running");
    // A helper that nobody can hold back.
    let w = World::new().await;
    w.assistant("a-2", "Courier", locked("auto_approve"));
    let writer = json!({"assistant_ids": ["a-2"]});
    w.assistant("a-1", "Release Writer", writer);
    w.chat_wants(json!("ask_for_approval"));
    assert!(!w.is_stopped(text()).await);
}
