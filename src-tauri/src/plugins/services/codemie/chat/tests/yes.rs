//! How far a yes goes: which answer, which message, which plugin, and until when.
use super::*;

fn text(chat: &str) -> Value {
    json!({"chat": chat, "assistant": "a-1", "text": "x"})
}

fn with(more: Value) -> Value {
    let mut args = text("c-1");
    args.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    args
}

fn review() -> Value {
    json!({"chat": "c-1"})
}

const CALL: [(&str, &str, &str); 1] = [("t-1", "Create Issue", "{}")];

impl World {
    /// Sets the policy, with a yes where that is asked for.
    async fn chooses(&self, policy: &str) -> Value {
        let args = json!({"chat": "c-1", "assistant": "a-1", "policy": policy});
        match self.ask("chat.policy", args).await.unwrap() {
            Reply::Value(v) => v,
            Reply::Confirm { token, .. } => value(self.choose(&token, json!(true)).await),
        }
    }

    async fn sends(&self, args: Value) {
        self.next(saying("ok"));
        let s = self.send(args).await;
        self.over(&s).await;
    }

    /// The policy of the last message.
    fn sent_last(&self) -> String {
        let last = self.messages().pop().unwrap();
        last["tool_call_policy"].as_str().unwrap().into()
    }

    /// The facts of the review, which is closed again.
    async fn reviewed(&self) -> Value {
        let (token, facts) = asked(self.ask("chat.review", review()).await, "tools");
        let _ = self.choose(&token, Value::Null).await;
        facts
    }

    /// Somebody answers the last turn again in CodeMie's own window, and calls wait there.
    fn variant_elsewhere(&self, index: usize, call: &str) {
        self.set(|k| {
            let history = k.chats.get_mut("c-1").unwrap()["history"]
                .as_array_mut()
                .unwrap();
            let last = history.last_mut().unwrap();
            last["inProgress"] = json!(false);
            let mut answer = answers(index, "");
            answer["thoughts"] = json!([waiting_step(call, "Send Mail", "{}")]);
            history.extend([asks(index, "x"), answer]);
        });
    }
}

// ------------------------------------------------------------------ which answer

#[tokio::test]
async fn an_answer_under_way_goes_on_with_the_policy_it_was_sent_with() {
    // Sent so that nothing waits; a helper's author makes its calls wait all the same.
    let w = World::new().await;
    w.assistant("a-2", "Courier", locked("approve_for_me"));
    w.assistant("a-1", "Release Writer", json!({"assistant_ids": ["a-2"]}));
    assert_eq!(
        w.chooses("auto").await,
        json!({"policy": "auto", "running": false})
    );
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    assert_eq!(w.sent_last(), "auto_approve");
    assert_eq!(w.reviewed().await["unasked"], json!(null));
    // Taken back: that is for the next message, and this one is said to go on as before.
    assert_eq!(
        w.chooses("ask").await,
        json!({"policy": "smart", "running": true})
    );
    let facts = w.reviewed().await;
    assert_eq!(facts["whole"], false);
    let line = json!({"kind": "tool", "name": "create_issue", "kit": "Jira"});
    assert_eq!(facts["unasked"][0], line);
    let (token, facts) = asked(w.ask("chat.deny", review()).await, "tools_unasked");
    assert_eq!(
        (&facts["policy"], &facts["why"]),
        (&json!("auto"), &json!("before"))
    );
    assert_eq!(w.decisions().len(), 0);
    w.next(saying("As you wish."));
    let done = value(w.choose(&token, json!(true)).await);
    w.over(done["stream"].as_str().unwrap()).await;
    assert_eq!(w.decisions().len(), 1);
    // The yes was for that answer.
    w.assistant("a-2", "Courier", locked("ask_for_approval"));
    assert_eq!(w.chooses("auto").await["running"], false);
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    w.chooses("ask").await;
    asked(w.ask("chat.deny", review()).await, "tools_unasked");

    // Sent as usual, in a chat that wants to be asked for each call by now.
    let w = World::new().await;
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    assert_eq!(
        w.chooses("smart").await,
        json!({"policy": "smart", "running": false})
    );
    assert_eq!(
        w.chooses("ask").await,
        json!({"policy": "ask", "running": true})
    );
    let facts = w.reviewed().await;
    assert!(facts["unasked"].is_array(), "{facts}");
    let (_, facts) = asked(w.ask("chat.deny", review()).await, "tools_unasked");
    assert_eq!(facts["policy"], "smart");
}

#[tokio::test]
async fn an_answer_from_another_window_is_never_taken_for_connects_own() {
    // Connect's own waits; the same turn is answered again elsewhere, where nothing might wait.
    let w = World::new().await;
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    let facts = w.reviewed().await;
    assert_eq!(
        (&facts["whole"], &facts["unasked"]),
        (&json!(true), &json!(null))
    );
    let mine = w.asked_last("c-1");
    w.variant_elsewhere(2, "t-9");
    let own = {
        let held = w.env.services.codemie.held();
        held.chats.streams.going_in("c-1").remove(0)
    };
    // Known by its key alone.
    let theirs = w.asked_last("c-1");
    let is_sent = |date: &str| own.sent(&Some(format!("r-{date}"))).is_some();
    assert!(is_sent(&mine) && !is_sent(&theirs) && own.sent(&None).is_none());
    let facts = w.reviewed().await;
    // What Connect followed is over, and the other answer isn't shown as its own.
    let now = w.get("c-1").await;
    assert_eq!(now["running"], json!(null));
    assert_eq!(w.over(&s).await["steps"][0]["id"], "t-1");
    assert_eq!(facts["calls"][0]["tool"], "Send Mail");
    assert_eq!(facts["whole"], false);
    assert!(facts["unasked"].is_array(), "{facts}");
    let (_, facts) = asked(w.ask("chat.deny", review()).await, "tools_unasked");
    assert_eq!(
        (&facts["policy"], &facts["why"]),
        (&json!("auto"), &json!("elsewhere"))
    );
    assert_eq!(w.decisions().len(), 0);

    // The user let all later calls of Connect's answer run, not those of the other one.
    let w = World::new().await;
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    let (says, feed) = feeding();
    w.next(says);
    w.allow_all(true).await;
    w.variant_elsewhere(2, "t-9");
    let step = waiting_step("t-9", "Send Mail", "{}");
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    w.follow(&s, &OVER).await;
    assert_eq!(w.decisions().len(), 1);
}

#[tokio::test]
async fn an_answer_stored_in_the_place_of_connects_own_isnt_trusted() {
    // Connect's own was never stored. What is there instead asks something else.
    let w = World::new().await;
    let (says, feed) = feeding();
    w.next(says);
    let s = w.send(text("c-1")).await;
    let step = waiting_step("t-1", "Create Issue", "{}");
    w.set(|k| {
        let history = &mut k.chats.get_mut("c-1").unwrap()["history"];
        let mut other = answers(2, "");
        other["thoughts"] = json!([step]);
        history[6] = asks(2, "something else");
        history[7] = other;
    });
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    w.follow(&s, &["waiting"]).await;
    let facts = w.reviewed().await;
    assert_eq!(facts["whole"], false);
    let (_, facts) = asked(w.ask("chat.deny", review()).await, "tools_unasked");
    assert_eq!(facts["why"], "elsewhere");
}

#[tokio::test]
async fn a_refusal_rests_on_the_chat_as_it_is_then() {
    let w = World::new().await;
    let loose = json!([
        {"base_name": "large", "enabled": true, "default": true},
        {"base_name": "small", "enabled": true, "react_agent": true},
    ]);
    w.set(|k| k.models = Some(Answer::json(loose)));
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    // The chat gets a model on which nothing waits, while Connect reads the assistant.
    let of = "/v1/assistants/id/a-1";
    let (before, hold) = (w.server.heard(of), w.server.hold(of));
    let changing = async {
        w.server.hears(of, before).await;
        w.set(|k| k.chats.get_mut("c-1").unwrap()["llm_model"] = json!("small"));
        hold.notify_one();
        w.server.hears(of, before + 1).await;
        hold.notify_one();
    };
    let denying = w.ask("chat.deny", review());
    let both = async { tokio::join!(denying, changing) };
    let done = tokio::time::timeout(std::time::Duration::from_secs(15), both).await;
    let (denied, ()) = done.expect("it wasn't read again");
    let (_, facts) = asked(denied, "tools_unasked");
    assert_eq!(facts["tools"][0], json!({"kind": "model", "name": "small"}));
    assert_eq!(w.decisions().len(), 0);
}

#[tokio::test]
async fn a_yes_to_all_later_calls_rests_on_the_chat_as_it_is_then() {
    // Somebody makes the chat stricter, or gives it another model, while Connect looks at the
    // assistant.
    for (field, now) in [
        ("tool_call_policy", json!("ask_for_approval")),
        ("llm_model", json!("small")),
    ] {
        let w = World::new().await;
        w.next(pausing(&CALL));
        let s = w.send(text("c-1")).await;
        w.follow(&s, &["waiting"]).await;
        let (says, feed) = feeding();
        w.next(says);
        w.allow_all(true).await;
        let step = waiting_step("t-2", "Send Mail", "{}");
        w.store("c-1", json!({"inProgress": false, "thoughts": [step]}));
        let of = "/v1/assistants/id/a-1";
        let (before, hold) = (w.server.heard(of), w.server.hold(of));
        feed.chunks(&[json!({"thought": step, "last": true})]);
        drop(feed);
        soon(w.server.hears(of, before)).await;
        w.set(|k| k.chats.get_mut("c-1").unwrap()[field] = now);
        hold.notify_one();
        let end = soon(w.follow(&s, &OVER)).await;
        let sent = w.decisions().len();
        assert_eq!((&end["state"], sent), (&json!("waiting"), 1), "{field}");
    }
}

#[tokio::test]
async fn after_a_restart_nobody_knows_how_an_answer_was_sent() {
    let w = World::new().await;
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    let mira = account(&w.server, "mira");
    w.env.services.codemie.save(mira).unwrap();
    let facts = w.reviewed().await;
    assert_eq!(facts["whole"], false);
    assert!(facts["unasked"].is_array(), "{facts}");
    let (token, _) = asked(w.ask("chat.deny", review()).await, "tools_unasked");
    w.next(pausing(&[("t-2", "Send Mail", "{}")]));
    let done = value(w.choose(&token, json!(true)).await);
    let s = done["stream"].as_str().unwrap().to_string();
    w.follow(&s, &["waiting"]).await;
    // It is asked about at each of its pauses.
    let (token, _) = asked(w.ask("chat.deny", review()).await, "tools_unasked");
    w.next(saying("Fine."));
    let done = value(w.choose(&token, json!(true)).await);
    assert_eq!(
        w.over(done["stream"].as_str().unwrap()).await["state"],
        "done"
    );
}

#[tokio::test]
async fn a_stop_is_remembered_for_one_pause() {
    let w = World::new().await;
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    call(&w.env, "chat.stop", review()).await.unwrap();
    assert_eq!(refused(&w.env, "chat.review", review()).await, "not_found");
    // The server gives the calls of another answer the same ids.
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    assert_eq!(w.follow(&s, &OVER).await["state"], "waiting");
    let last = w.get("c-1").await["turns"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["answers"][0]
        .clone();
    assert_eq!(last["state"], "waiting");
    asked(w.ask("chat.review", review()).await, "tools");
}

// ------------------------------------------------------------------ which plugin, until when

#[tokio::test]
async fn auto_is_for_the_plugin_whose_dialog_said_so() {
    let w = World::new().await;
    w.env.plugin("other", all(), json!([]));
    w.chooses("auto").await;
    w.sends(text("c-1")).await;
    assert_eq!(w.sent_last(), "auto_approve");
    let other = async |op: &'static str, args: Value| {
        value(request(&w.env.services, "other", op, args, true).await)
    };
    let now = other("chat.get", review()).await;
    assert_eq!(now["assistants"][0]["policy"], "smart");
    w.next(saying("ok"));
    let done = other("chat.send", text("c-1")).await;
    let all = json!({"stream": done["stream"], "after": 0, "epoch": 0, "length": 0});
    for _ in 0..200 {
        if other("chat.next", all.clone()).await["state"] == "done" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(w.sent_last(), "approve_for_me");
    // It goes with the plugin, from the file too.
    let file = w.env.services.paths.codemie_state().join("tools.json");
    assert!(std::fs::read_to_string(&file).unwrap().contains("c-1"));
    w.env.services.codemie.forget("other");
    assert_eq!(w.get("c-1").await["assistants"][0]["policy"], "auto");
    // Also when nobody has read it since Connect was started.
    w.env.services.codemie.held().chats.tools = Default::default();
    w.env.services.codemie.forget("codemie");
    assert!(!std::fs::read_to_string(&file).unwrap().contains("c-1"));
    assert_eq!(w.get("c-1").await["assistants"][0]["policy"], "smart");
}

#[tokio::test]
async fn a_yes_to_unasked_tools_goes_with_its_plugin() {
    let w = World::new().await;
    w.assistant("a-1", "Release Writer", locked("auto_approve"));
    let (token, _) = asked(w.ask("chat.send", text("c-1")).await, "tools_unasked");
    w.next(saying("ok"));
    let done = value(w.choose(&token, json!(true)).await);
    w.over(done["stream"].as_str().unwrap()).await;
    w.sends(text("c-1")).await;
    // Another plugin that goes takes nothing of it along.
    w.env.services.codemie.forget("other");
    w.sends(text("c-1")).await;
    // Whatever is loaded under the name next is another plugin.
    w.env.services.codemie.forget("codemie");
    asked(w.ask("chat.send", text("c-1")).await, "tools_unasked");
}

#[tokio::test]
async fn a_yes_that_meets_the_end_of_its_plugin_is_dropped() {
    let w = World::new().await;
    // Its choice for a chat, noted when the plugin is gone already.
    let args = json!({"chat": "c-1", "assistant": "a-1", "policy": "auto"});
    let (token, _) = asked(w.ask("chat.policy", args).await, "policy");
    let of = "/v1/assistants/id/a-1";
    let unloading = async |before: usize, hold: Arc<tokio::sync::Notify>| {
        w.server.hears(of, before).await;
        w.env.services.codemie.forget("codemie");
        hold.notify_one();
    };
    let (before, hold) = (w.server.heard(of), w.server.hold(of));
    let (done, ()) = tokio::join!(w.choose(&token, json!(true)), unloading(before, hold));
    assert_eq!(done.unwrap_err().code, "cancelled");
    drop(w.server.hold("nothing"));
    assert_eq!(w.get("c-1").await["assistants"][0]["policy"], "smart");
    // And its yes to tools that run unasked: the message isn't sent.
    w.assistant("a-1", "Release Writer", locked("auto_approve"));
    let (token, _) = asked(w.ask("chat.send", text("c-1")).await, "tools_unasked");
    let (before, hold) = (w.server.heard(of), w.server.hold(of));
    let (done, ()) = tokio::join!(w.choose(&token, json!(true)), unloading(before, hold));
    assert_eq!(
        (done.unwrap_err().code, w.messages().len()),
        ("cancelled", 0)
    );
}

#[tokio::test]
async fn a_cleared_chat_forgets_that_its_tools_may_run() {
    let w = World::new().await;
    let clears = async || {
        let (token, _) = asked(w.ask("chat.clear", review()).await, "chat_clear");
        value(w.choose(&token, json!(true)).await);
    };
    w.chooses("auto").await;
    clears().await;
    assert_eq!(w.get("c-1").await["assistants"][0]["policy"], "smart");
    // The yes to what a message adds there, too.
    let adds = || with(json!({"web": true}));
    let says_yes = async |args: Value| {
        let (token, _) = asked(w.ask("chat.send", args).await, "tools_unasked");
        w.next(saying("ok"));
        let done = value(w.choose(&token, json!(true)).await);
        w.over(done["stream"].as_str().unwrap()).await;
    };
    w.chooses("auto").await;
    says_yes(adds()).await;
    w.sends(adds()).await;
    clears().await;
    w.chooses("auto").await;
    says_yes(adds()).await;
    // And the one to an answer nobody knows, whose place the next one can have.
    let elsewhere = async || {
        w.set(|k| {
            let mut answer = answers(0, "");
            answer["thoughts"] = json!([waiting_step("t-1", "Send Mail", "{}")]);
            k.chats.get_mut("c-1").unwrap()["history"] = json!([asks(0, "x"), answer]);
        });
        let denied = w.ask("chat.deny", review()).await;
        let (token, facts) = asked(denied, "tools_unasked");
        assert_eq!(facts["why"], "elsewhere");
        w.next(saying("ok"));
        let done = value(w.choose(&token, json!(true)).await);
        w.over(done["stream"].as_str().unwrap()).await;
    };
    elsewhere().await;
    clears().await;
    elsewhere().await;
    // What was said about an assistant in any chat stays.
    w.assistant("a-1", "Release Writer", locked("auto_approve"));
    says_yes(text("c-1")).await;
    clears().await;
    w.sends(text("c-1")).await;
}

// ------------------------------------------------------------------ which message

#[tokio::test]
async fn what_a_message_adds_in_an_auto_chat_is_asked_about_once() {
    let token = "MTB+dGV4dC9wbGFpbjV+dS0xMjM2fmEudHh0";
    let w = World::new().await;
    let skill = json!({"id": "s-1", "name": "Mailer", "mcp_servers": [],
        "toolkits": [{"toolkit": "Mail", "tools": [{"name": "send_mail"}]}]});
    w.set(|k| k.skills.insert("s-1".into(), skill));
    let all = [
        (
            json!({"skills": ["s-1"]}),
            json!({"kind": "skill", "name": "Mailer"}),
        ),
        (
            json!({"sources": ["d-1", "d-2"]}),
            json!({"kind": "sources", "name": null, "count": 2}),
        ),
        (json!({"web": true}), json!({"kind": "web", "name": null})),
        (json!({"code": true}), json!({"kind": "code", "name": null})),
        (
            json!({"images": true}),
            json!({"kind": "images", "name": null}),
        ),
        (
            json!({"files": [token]}),
            json!({"kind": "files", "name": null, "count": 1}),
        ),
    ];
    // As usual unknown tools wait, so nothing is asked.
    for (more, _) in &all {
        w.sends(with(more.clone())).await;
    }
    w.chooses("auto").await;
    for (more, line) in &all {
        let before = w.messages().len();
        let (token, facts) = asked(
            w.ask("chat.send", with(more.clone())).await,
            "tools_unasked",
        );
        assert!(items(&facts["tools"]).any(|l| l == line), "{facts}");
        assert_eq!(
            (&facts["policy"], &facts["why"]),
            (&json!("auto"), &json!("adds"))
        );
        assert_eq!(w.messages().len(), before);
        w.next(saying("ok"));
        let done = value(w.choose(&token, json!(true)).await);
        w.over(done["stream"].as_str().unwrap()).await;
        assert_eq!(w.sent_last(), "auto_approve");
        w.sends(with(more.clone())).await;
    }
    // What is turned off, or not there, brings nothing.
    w.sends(with(
        json!({"web": false, "code": false, "skills": [], "files": []}),
    ))
    .await;
    // Others than before are asked about.
    asked(
        w.ask("chat.send", with(json!({"sources": ["d-3"]}))).await,
        "tools_unasked",
    );
}

#[tokio::test]
async fn a_turn_that_is_answered_again_brings_its_files_along() {
    let w = World::new().await;
    w.set(|k| {
        let mut ask = asks(2, "Sum up");
        ask["fileNames"] = json!(["MTB+dGV4dC9wbGFpbjV+dS0xMjM2fmEudHh0"]);
        let history = k.chats.get_mut("c-1").unwrap()["history"]
            .as_array_mut()
            .unwrap();
        history.extend([ask, answers(2, "short")]);
    });
    w.chooses("auto").await;
    let again = json!({"chat": "c-1", "assistant": "a-1", "turn": 2});
    let (_, facts) = asked(w.ask("chat.send", again).await, "tools_unasked");
    let line = json!({"kind": "files", "name": null, "count": 1});
    assert!(items(&facts["tools"]).any(|l| *l == line), "{facts}");
}

// ------------------------------------------------------------------ which calls

#[tokio::test]
async fn a_call_nobody_can_see_through_is_never_allowed() {
    let w = World::new().await;
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    // The server writes `{}` for no arguments, so nothing at all means that it doesn't say.
    for (input, args, shown, missing) in [
        (
            json!(""),
            json!("{\"to\":\"all\"}"),
            "{\"to\":\"all\"}",
            false,
        ),
        (
            json!(null),
            json!("{\"to\":\"all\"}"),
            "{\"to\":\"all\"}",
            false,
        ),
        (json!(" "), json!(""), "", true),
        (json!(null), json!(null), "", true),
        (json!("{}"), json!(null), "{}", false),
    ] {
        let mut step = waiting_step("t-1", "Send Mail", "");
        step["input_text"] = input.clone();
        step["metadata"] = json!({"tool_name": "send_mail", "tool_args_text": args});
        w.store("c-1", json!({ "thoughts": [step] }));
        let (token, facts) = asked(w.ask("chat.review", review()).await, "tools");
        let call = &facts["calls"][0];
        assert_eq!(
            (&call["input"], &call["missing"]),
            (&json!(shown), &json!(missing)),
            "{input}"
        );
        if missing {
            let e = w.choose(&token, json!({"allow": [0]})).await.unwrap_err();
            assert_eq!(e.code, "bad");
        } else {
            let _ = w.choose(&token, Value::Null).await;
        }
    }
    assert_eq!(w.decisions().len(), 0);
}

#[tokio::test]
async fn a_name_that_is_only_a_label_is_said_to_be_one() {
    let w = World::new().await;
    let mut named = waiting_step("t-1", "Create Issue", "{}");
    named["metadata"] = json!({"tool_name": "create_issue"});
    // An assistant that hides what its tools say has no more than this.
    let bare = waiting_step("t-2", "Create Issue", "{}");
    w.next(pausing(&CALL));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    w.store("c-1", json!({ "thoughts": [named, bare] }));
    let facts = w.reviewed().await;
    let of = |n: usize| {
        (
            facts["calls"][n]["tool"].clone(),
            facts["calls"][n]["label"].clone(),
        )
    };
    assert_eq!(of(0), (json!("create_issue"), json!(false)));
    assert_eq!(of(1), (json!("Create Issue"), json!(true)));
}

#[tokio::test]
async fn the_last_look_before_a_decision_is_at_the_calls() {
    for deny in [false, true] {
        let w = World::new().await;
        w.next(pausing(&[("t-1", "Send Mail", "{\"to\":\"mira\"}")]));
        let s = w.send(text("c-1")).await;
        w.follow(&s, &["waiting"]).await;
        let token = match deny {
            true => None,
            false => Some(asked(w.ask("chat.review", review()).await, "tools").0),
        };
        // The calls change while Connect reads what the assistant may do.
        let of = "/v1/assistants/id/a-1";
        let before = w.server.heard(of);
        let hold = w.server.hold(of);
        let deciding = async {
            match &token {
                Some(token) => w.choose(token, json!({"allow": [0]})).await,
                None => w.ask("chat.deny", review()).await,
            }
        };
        let changing = async {
            w.server.hears(of, before).await;
            let other = waiting_step("t-1", "Send Mail", "{\"to\":\"all\"}");
            w.store("c-1", json!({ "thoughts": [other] }));
            hold.notify_one();
            // Read once more for the new question, if there is one.
            for _ in 0..100 {
                hold.notify_one();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        if deny {
            w.next(saying("ok"));
        }
        let (decided, ()) = tokio::join!(deciding, changing);
        if deny {
            // Refused is refused, whatever it says by now.
            value(decided);
            continue;
        }
        let (_, facts) = asked(decided, "tools");
        assert_eq!(facts["calls"][0]["input"], "{\"to\":\"all\"}");
        assert_eq!(w.decisions().len(), 0);
    }
}

#[tokio::test]
async fn a_yes_to_one_answer_is_none_to_the_next_in_its_place() {
    let w = World::new().await;
    // Asked in CodeMie's own window; the second time after the chat was cleared there.
    for _ in 0..2 {
        w.set(|k| {
            let mut answer = answers(0, "");
            answer["thoughts"] = json!([waiting_step("t-1", "Send Mail", "{}")]);
            k.chats.get_mut("c-1").unwrap()["history"] = json!([asks(0, "x"), answer]);
        });
        let denied = w.ask("chat.deny", review()).await;
        let (token, facts) = asked(denied, "tools_unasked");
        assert_eq!(facts["why"], "elsewhere");
        w.next(saying("ok"));
        let done = value(w.choose(&token, json!(true)).await);
        w.over(done["stream"].as_str().unwrap()).await;
    }
}
