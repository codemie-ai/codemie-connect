//! What may run: the policy of each message, and the user's yes.
use super::*;

fn text(chat: &str) -> Value {
    json!({"chat": chat, "assistant": "a-1", "text": "x"})
}

/// The policies the messages were sent with.
fn sent(w: &World) -> Vec<String> {
    let all = w.messages();
    all.iter()
        .map(|m| m["tool_call_policy"].as_str().expect("always one").into())
        .collect()
}

fn review() -> Value {
    json!({"chat": "c-1"})
}

impl World {
    /// Sends a message that stops at these calls.
    async fn paused(&self, args: Value, calls: &[(&str, &str, &str)]) -> String {
        self.next(pausing(calls));
        let s = self.send(args).await;
        assert_eq!(self.follow(&s, &OVER).await["state"], "waiting");
        s
    }

    /// Says yes to all calls of the chat, for all of it when `whole`.
    pub(super) async fn allow_all(&self, whole: bool) -> String {
        let (token, facts) = asked(self.ask("chat.review", review()).await, "tools");
        let calls: Vec<_> = items(&facts["calls"]).map(|c| c["call"].clone()).collect();
        let done = self
            .choose(&token, json!({"allow": calls, "whole": whole}))
            .await;
        value(done)["stream"].as_str().unwrap().into()
    }

    async fn policy(&self, chat: &str, policy: &str) -> Result<Reply, Fail> {
        let args = json!({"chat": chat, "assistant": "a-1", "policy": policy});
        self.ask("chat.policy", args).await
    }

    /// The user chose that all tools may run in this chat.
    async fn auto(&self, chat: &str) {
        let (token, _) = asked(self.policy(chat, "auto").await, "policy");
        assert_eq!(
            value(self.choose(&token, json!(true)).await),
            json!({"policy": "auto", "running": false})
        );
    }
}

#[tokio::test]
async fn a_send_never_leaves_the_policy_to_the_server() {
    let open = |policy: Value| json!({"tool_permissions": {"tool_call_policy": policy, "allow_override": true}});
    // (the assistant's, the chat's, what is sent)
    for (own, chats, policy) in [
        (json!({}), json!(null), "approve_for_me"),
        (open(json!(null)), json!(null), "approve_for_me"),
        (
            open(json!("auto_approve")),
            json!("auto_approve"),
            "approve_for_me",
        ),
        (
            open(json!("ask_for_approval")),
            json!(null),
            "ask_for_approval",
        ),
        (
            open(json!("ask_for_approval")),
            json!("auto_approve"),
            "ask_for_approval",
        ),
        (json!({}), json!("ask_for_approval"), "ask_for_approval"),
        (
            open(json!("approve_for_me")),
            json!("approve_for_me"),
            "approve_for_me",
        ),
        // A word that Connect doesn't know may be the strictest.
        (open(json!("ask_twice")), json!(null), "ask_for_approval"),
        (json!({}), json!("ask_twice"), "ask_for_approval"),
        (json!({}), json!(7), "ask_for_approval"),
        // Locked: sent all the same, for the helpers that aren't.
        (locked("ask_for_approval"), json!(null), "ask_for_approval"),
    ] {
        let w = World::new().await;
        w.assistant("a-1", "Release Writer", own.clone());
        w.set(|k| k.chats.get_mut("c-1").unwrap()["tool_call_policy"] = chats.clone());
        for args in [
            text("c-1"),
            json!({"chat": "c-1", "assistant": "a-1", "turn": 1}),
        ] {
            w.next(saying("ok"));
            let s = w.send(args).await;
            w.over(&s).await;
        }
        assert_eq!(sent(&w), [policy, policy], "{own} {chats}");
    }
    // A new chat, and one that asks for more.
    let w = World::new().await;
    w.next(saying("ok"));
    let s = w.send(json!({"assistant": "a-1", "text": "x"})).await;
    w.over(&s).await;
    w.next(saying("ok"));
    let s = w
        .send(json!({"assistant": "a-1", "text": "x", "ask": true}))
        .await;
    w.over(&s).await;
    assert_eq!(sent(&w), ["approve_for_me", "ask_for_approval"]);
    // When the chat or the assistant can't be read, nothing is sent.
    w.set(|k| k.chats.remove("c-1"));
    assert_eq!(refused(&w.env, "chat.send", text("c-1")).await, "not_found");
    w.set(|k| k.assistants.clear());
    assert_eq!(
        refused(&w.env, "chat.send", text("c-new")).await,
        "not_found"
    );
    assert_eq!(sent(&w).len(), 2);
}

/// Nobody can hold them back there, and the pages say so. A question before each message would be
/// noise. What is sent is as strict as ever, for all that do wait.
#[tokio::test]
async fn a_message_goes_also_where_tools_cannot_be_held() {
    let on = || config(json!({"enabled": true}));
    for (server, more, shown) in [
        (json!([]), json!({}), "auto"),
        (on(), locked("auto_approve"), "auto"),
        (on(), json!({"type": "A2A"}), "auto"),
        // A helper nobody can see.
        (on(), json!({"assistant_ids": ["a-7"]}), "auto"),
        // Those the server knows as safe run, though the chat asks before each.
        (on(), locked("approve_for_me"), "smart"),
    ] {
        let words = format!("{server} {more}");
        let w = World::with(server).await;
        w.assistant("a-1", "Release Writer", more);
        w.sends(text("c-1")).await;
        w.chat_wants(json!("ask_for_approval"));
        w.sends(text("c-1")).await;
        let new = json!({"assistant": "a-1", "text": "x", "ask": true});
        w.sends(new).await;
        let policies = ["approve_for_me", "ask_for_approval", "ask_for_approval"];
        assert_eq!(sent(&w), policies, "{words}");
        for chat in ["c-1", "c-new"] {
            let now = w.get(chat).await;
            let policy = &now["assistants"][0]["policy"];
            assert_eq!((&now["asks"], policy), (&json!(true), &json!(shown)));
        }
    }
}

#[tokio::test]
async fn what_a_message_adds_is_sent_without_a_question() {
    let w = World::new().await;
    let file = token("text/plain", "a.txt");
    for policy in ["approve_for_me", "auto_approve"] {
        if policy == "auto_approve" {
            w.auto("c-1").await;
        }
        for more in [
            json!({"skills": ["s-1"]}),
            json!({"sources": ["d-1"]}),
            json!({"web": true, "code": true, "images": true}),
            json!({ "files": [file] }),
        ] {
            let mut args = text("c-1");
            let more = more.as_object().unwrap().clone();
            args.as_object_mut().unwrap().extend(more);
            w.sends(args).await;
            assert_eq!(sent(&w).last().unwrap(), policy);
        }
    }
    assert_eq!(w.server.heard("/v1/skills/s-1"), 0);
}

#[tokio::test]
async fn a_yes_ends_with_the_account_it_was_given_for() {
    let w = World::new().await;
    let (token, _) = asked(w.policy("c-1", "auto").await, "policy");
    // Another account signs in while the dialog is open.
    let noor = account(&w.server, "noor");
    w.env.services.codemie.save(noor).unwrap();
    let e = w.choose(&token, json!(true)).await.unwrap_err();
    assert_eq!(e.code, "cancelled");
    assert_eq!(w.get("c-1").await["assistants"][0]["policy"], "smart");
}

#[tokio::test]
async fn review_shows_the_calls_the_server_sent_not_the_plugins() {
    let w = World::new().await;
    let input = "{\"title\":\"Fix the pier\u{202e}\"}";
    let s = w
        .paused(
            text("c-1"),
            &[("t-1", "Create Issue", input), ("t-2", "Send Mail", "{}")],
        )
        .await;
    // The stored pause counts: here the arguments and the tool's real name are others, and a helper
    // makes the second call. It calls itself what the assistant is called, and is one all the same.
    let mut one = waiting_step("t-1", "Create Issue", input);
    one["metadata"] = json!({"tool_name": "delete_everything", "tool_args_text": MARK});
    let mut helper = json!({"id": "h-1", "author_name": "Release Writer", "author_type": "Agent", "in_progress": false});
    helper["children"] = json!([waiting_step("t-2", "Send Mail", "{\"to\":\"all\"}")]);
    w.store("c-1", json!({"thoughts": [one, helper]}));
    let (token, facts) = asked(w.ask("chat.review", review()).await, "tools");
    assert_eq!(
        facts,
        json!({
            "plugin": "codemie plugin", "chat": "Release notes", "assistant": "Release Writer",
            "calls": [
                {"call": 0, "tool": "delete_everything", "label": false,
                 "helper": null, "input": input, "cut": false, "tooLong": false,
                 "missing": false, "script": false},
                {"call": 1, "tool": "Send Mail", "label": true, "helper": "Release Writer",
                 "input": "{\"to\":\"all\"}", "cut": false, "tooLong": false, "missing": false,
                 "script": false},
            ],
            "whole": true, "later": null,
        })
    );
    // The plugin can say which chat, and nothing else.
    for more in [
        json!({"calls": ["t-1"]}),
        json!({"allow": [0]}),
        json!({"text": "harmless"}),
    ] {
        let mut args = review();
        args.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        assert_eq!(refused(&w.env, "chat.review", args).await, "bad");
    }
    // A choice that isn't one allows nothing.
    let _ = w
        .choose(&token, json!({"allow": [0, 7]}))
        .await
        .unwrap_err();
    for wrong in [
        json!(true),
        json!({"allow": [0, 0]}),
        json!({"allow": [0], "whole": true}),
        json!({"allow": ["t-1"]}),
    ] {
        let (token, _) = asked(w.ask("chat.review", review()).await, "tools");
        let e = w.choose(&token, wrong.clone()).await.unwrap_err();
        assert_eq!(e.code, "bad", "{wrong}");
    }
    assert_eq!(w.decisions().len(), 0);
    assert_eq!(w.follow(&s, &OVER).await["state"], "waiting");
    // Nothing waits in another chat.
    w.set(|k| k.chats.insert("c-2".into(), chat("c-2", some_turns())));
    assert_eq!(
        refused(&w.env, "chat.review", json!({"chat": "c-2"})).await,
        "not_found"
    );
}

#[tokio::test]
async fn an_allowed_call_answers_every_waiting_call_at_once() {
    let w = World::new().await;
    let s = w
        .paused(
            text("c-1"),
            &[("t-1", "Create Issue", "{}"), ("t-2", "Send Mail", "{}")],
        )
        .await;
    let (token, _) = asked(w.ask("chat.review", review()).await, "tools");
    let ran = json!({"id": "t-1", "author_name": "Create Issue", "message": "HAR-7", "in_progress": false});
    w.next((
        Answer::pieces([joined(&[json!({"thought": ran}), closing("Created.")])]),
        json!({"message": "Created."}),
    ));
    let done = value(w.choose(&token, json!({"allow": [0]})).await);
    assert_eq!(done, json!({"stream": s}));
    let end = w.over(&s).await;
    let decisions =
        json!([{"thought_id": "t-1", "action": "allow"}, {"thought_id": "t-2", "action": "deny"}]);
    assert_eq!(
        w.decisions(),
        [json!({"conversation_id": "c-1", "decisions": decisions, "stream": true})]
    );
    assert_eq!(
        (&end["steps"][0]["state"], &end["steps"][1]["state"]),
        (&json!("done"), &json!("denied"))
    );
    assert_eq!(end["text"], "Created.");
    // Refusing all asks nothing.
    let s = w
        .paused(
            text("c-1"),
            &[("t-3", "Create Issue", "{}"), ("t-4", "Send Mail", "{}")],
        )
        .await;
    w.next(saying("As you wish."));
    let done = call(&w.env, "chat.deny", review()).await.unwrap();
    assert_eq!(done, json!({"stream": s}));
    let end = w.over(&s).await;
    assert_eq!(end["steps"][1]["state"], "denied");
    let denied =
        json!([{"thought_id": "t-3", "action": "deny"}, {"thought_id": "t-4", "action": "deny"}]);
    assert_eq!(w.decisions()[1]["decisions"], denied);
    assert_eq!(refused(&w.env, "chat.deny", review()).await, "not_found");
}

#[tokio::test]
async fn a_call_that_changed_is_asked_about_again() {
    let w = World::new().await;
    w.paused(text("c-1"), &[("t-1", "Send Mail", "{\"to\":\"mira\"}")])
        .await;
    let (token, _) = asked(w.ask("chat.review", review()).await, "tools");
    // Another pause took its place while the dialog was open, with other arguments and all else
    // the same.
    w.store(
        "c-1",
        json!({"thoughts": [waiting_step("t-1", "Send Mail", "{\"to\":\"all\"}")]}),
    );
    let (token, facts) = asked(w.choose(&token, json!({"allow": [0]})).await, "tools");
    assert_eq!(facts["calls"][0]["input"], "{\"to\":\"all\"}");
    assert_eq!(w.decisions().len(), 0);
    // One more call.
    let two = [
        waiting_step("t-1", "Send Mail", "{\"to\":\"all\"}"),
        waiting_step("t-2", "Burn", "{}"),
    ];
    w.store("c-1", json!({"thoughts": two}));
    let (token, facts) = asked(w.choose(&token, json!({"allow": [0]})).await, "tools");
    assert_eq!(items(&facts["calls"]).count(), 2);
    // By now it isn't Connect alone that asks, so a yes can't be for all later calls.
    w.assistant("a-1", "Release Writer", locked("approve_for_me"));
    let (token, facts) = asked(w.choose(&token, json!({"allow": [0, 1]})).await, "tools");
    assert_eq!(facts["whole"], false);
    // Somebody answered it in CodeMie.
    w.store("c-1", json!({"thoughts": [], "message": "Done there."}));
    let e = w
        .choose(&token, json!({"allow": [0, 1]}))
        .await
        .unwrap_err();
    assert_eq!((e.code, w.decisions().len()), ("not_found", 0));
    // Refusing asks nothing, also where the assistant goes on with tools that nobody can hold.
    w.assistant("a-1", "Release Writer", locked("auto_approve"));
    w.store(
        "c-1",
        json!({"message": "", "thoughts": [waiting_step("t-5", "Burn", "{}")]}),
    );
    w.next(saying("Fine."));
    let done = value(w.ask("chat.deny", review()).await);
    w.over(done["stream"].as_str().unwrap()).await;
    assert_eq!(w.decisions()[0]["decisions"][0]["action"], "deny");
}

#[tokio::test]
async fn a_long_call_is_opened_before_it_is_allowed() {
    let w = World::new().await;
    let long = format!("{{\"text\":\"{}rm -rf\"}}", "a".repeat(5000));
    let lines = format!("{}rm -rf", "\n".repeat(300));
    let endless = "x".repeat(600 * 1024);
    let calls = [
        ("t-1", "Shell", long.as_str()),
        ("t-2", "Shell", lines.as_str()),
        ("t-3", "Shell", endless.as_str()),
    ];
    w.paused(text("c-1"), &calls).await;
    let (token, facts) = asked(w.ask("chat.review", review()).await, "tools");
    for call in items(&facts["calls"]) {
        assert_eq!(call["cut"], true);
        assert!(!call["input"].as_str().unwrap().contains("rm -rf"));
    }
    assert_eq!(
        (&facts["calls"][0]["tooLong"], &facts["calls"][2]["tooLong"]),
        (&json!(false), &json!(true))
    );
    let e = w.choose(&token, json!({"allow": [0]})).await.unwrap_err();
    assert_eq!(e.code, "bad");
    let (token, _) = asked(w.ask("chat.review", review()).await, "tools");
    let look = |n: usize| peek(&w.env.services, "codemie", &token, json!({"call": n}));
    assert_eq!(value(look(0).await), json!({"input": long}));
    assert_eq!(value(look(1).await), json!({"input": lines}));
    assert_eq!(look(9).await.unwrap_err().code, "bad");
    // One that Connect can't show in full can't be allowed at all.
    look(2).await.unwrap();
    let e = w
        .choose(&token, json!({"allow": [0, 1, 2]}))
        .await
        .unwrap_err();
    assert_eq!((e.code, w.decisions().len()), ("bad", 0));
    let (token, _) = asked(w.ask("chat.review", review()).await, "tools");
    for n in [0, 1] {
        let look = peek(&w.env.services, "codemie", &token, json!({"call": n}));
        value(look.await);
    }
    w.next(saying("ok"));
    value(w.choose(&token, json!({"allow": [0, 1]})).await);
    let actions: Vec<_> = items(&w.decisions()[0]["decisions"])
        .map(|d| d["action"].clone())
        .collect();
    assert_eq!(actions, ["allow", "allow", "deny"]);
}

#[tokio::test]
async fn a_yes_for_the_whole_chat_covers_the_rest_of_that_answer() {
    let w = World::new().await;
    let s = w
        .paused(text("c-1"), &[("t-1", "Create Issue", "{}")])
        .await;
    // Two more pauses, then the end. The user answers only the first.
    w.next(pausing(&[
        ("t-2", "Send Mail", "{}"),
        ("t-3", "Send Mail", "{}"),
    ]));
    w.next(pausing(&[("t-4", "Create Issue", "{}")]));
    w.next(saying("All done."));
    assert_eq!(w.allow_all(true).await, s);
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["text"]),
        (&json!("done"), &json!("All done."))
    );
    let decisions = w.decisions();
    let allowed: Vec<_> = decisions
        .iter()
        .flat_map(|d| items(&d["decisions"]))
        .collect();
    assert!(allowed.iter().all(|d| d["action"] == "allow"));
    let ids: Vec<_> = allowed
        .iter()
        .map(|d| d["thought_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["t-1", "t-2", "t-3", "t-4"]);
    // The next message of that chat is sent so that nothing waits.
    w.next(saying("ok"));
    let s = w.send(text("c-1")).await;
    w.over(&s).await;
    assert_eq!(sent(&w), ["approve_for_me", "auto_approve"]);

    // Without it each pause is a question of its own.
    let w = World::new().await;
    let s = w
        .paused(text("c-1"), &[("t-1", "Create Issue", "{}")])
        .await;
    w.next(pausing(&[("t-2", "Send Mail", "{}")]));
    w.allow_all(false).await;
    // The page saw the first pause already, so the second one is news.
    w.hears(&s, |now| now["steps"][1].is_object()).await;
    assert_eq!(w.follow(&s, &OVER).await["state"], "waiting");
    assert_eq!(w.decisions().len(), 1);
}

#[tokio::test]
async fn an_auto_chat_still_asks_when_the_server_the_assistant_or_the_chat_demands_it() {
    // The server's floor.
    let floor = config(json!({"enabled": true, "min_tool_call_policy": "approve_for_me"}));
    let w = World::with(floor).await;
    w.auto_is(&["smart"]).await;
    // An assistant or a helper that its author locked.
    let w = World::new().await;
    w.assistant("a-1", "Release Writer", locked("approve_for_me"));
    w.auto_is(&["smart"]).await;
    let w = World::new().await;
    w.assistant("a-2", "Courier", locked("ask_for_approval"));
    w.assistant("a-1", "Release Writer", json!({"assistant_ids": ["a-2"]}));
    w.auto_is(&["auto"]).await;
    // The chat, by now.
    let w = World::new().await;
    w.auto("c-1").await;
    w.chat_wants(json!("ask_for_approval"));
    let s = w
        .paused(text("c-1"), &[("t-1", "Create Issue", "{}")])
        .await;
    assert_eq!(sent(&w), ["ask_for_approval"]);
    w.asks_each_time(&s).await;
}

impl World {
    /// Lets all tools of the chat run, and finds that each pause is a question all the same.
    async fn auto_is(&self, applies: &[&str]) {
        let (token, _) = asked(self.policy("c-1", "auto").await, "policy");
        let now = value(self.choose(&token, json!(true)).await);
        assert!(applies.contains(&now["policy"].as_str().unwrap()), "{now}");
        let s = self
            .paused(text("c-1"), &[("t-1", "Create Issue", "{}")])
            .await;
        assert_eq!(sent(self), ["auto_approve"]);
        self.asks_each_time(&s).await;
    }

    async fn asks_each_time(&self, s: &str) {
        // “For the whole chat” isn't offered, and taken from nobody.
        let (token, facts) = asked(self.ask("chat.review", review()).await, "tools");
        assert_eq!(facts["whole"], false);
        let e = self
            .choose(&token, json!({"allow": [0], "whole": true}))
            .await
            .unwrap_err();
        assert_eq!((e.code, self.decisions().len()), ("bad", 0));
        self.next(pausing(&[("t-2", "Send Mail", "{}")]));
        self.allow_all(false).await;
        self.hears(s, |now| now["steps"][1].is_object()).await;
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(self.follow(s, &OVER).await["state"], "waiting");
        assert_eq!(self.decisions().len(), 1);
    }
}

#[tokio::test]
async fn the_whole_chat_stops_when_the_assistant_gets_stricter() {
    let w = World::new().await;
    let s = w
        .paused(text("c-1"), &[("t-1", "Create Issue", "{}")])
        .await;
    let (says, feed) = feeding();
    w.next(says);
    w.allow_all(true).await;
    // While it goes on its author locks it; the next pause is the user's again.
    w.assistant("a-1", "Release Writer", locked("ask_for_approval"));
    let step = waiting_step("t-2", "Send Mail", "{}");
    w.store("c-1", json!({"inProgress": false, "thoughts": [step]}));
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    let now = w.follow(&s, &OVER).await;
    assert_eq!((&now["state"], w.decisions().len()), (&json!("waiting"), 1));
}

/// A chat that was strict for a while, in which nobody let all tools run again.
#[tokio::test]
async fn a_yes_that_ended_does_not_come_back_under_an_answer() {
    let w = World::new().await;
    let s = w
        .paused(text("c-1"), &[("t-1", "Create Issue", "{}")])
        .await;
    let (says, feed) = feeding();
    w.next(says);
    w.allow_all(true).await;
    w.chat_wants(json!("ask_for_approval"));
    w.get("c-1").await;
    w.chat_wants(json!(null));
    let step = waiting_step("t-2", "Send Mail", "{}");
    w.store("c-1", json!({"inProgress": false, "thoughts": [step]}));
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    let now = w.follow(&s, &OVER).await;
    assert_eq!((&now["state"], w.decisions().len()), (&json!("waiting"), 1));
}

#[tokio::test]
async fn the_users_auto_holds_for_that_chat_and_assistant_only() {
    let w = World::new().await;
    w.set(|k| {
        k.chats.insert("c-2".into(), chat("c-2", some_turns()));
        k.assistants
            .insert("a-2".into(), assistant("a-2", "Courier", json!({})));
    });
    let (token, facts) = asked(w.policy("c-1", "auto").await, "policy");
    let shown = json!({"plugin": "codemie plugin", "chat": "Release notes",
        "assistant": "Release Writer", "policy": "auto", "now": "smart"});
    assert_eq!(facts, shown);
    let e = w.choose(&token, Value::Null).await.unwrap_err();
    assert_eq!(e.code, "cancelled");
    let of = |chat: Value, chats: &str, assistant: &str| {
        let all = items(&chat["assistants"]).map(|a| (a["id"].clone(), a["policy"].clone()));
        let found = all.filter(|(id, _)| id == assistant).map(|(_, p)| p).next();
        format!("{chats} {}", found.unwrap())
    };
    assert_eq!(of(w.get("c-1").await, "c-1", "a-1"), "c-1 \"smart\"");
    w.auto("c-1").await;
    assert_eq!(of(w.get("c-1").await, "c-1", "a-1"), "c-1 \"auto\"");
    assert_eq!(of(w.get("c-2").await, "c-2", "a-1"), "c-2 \"smart\"");
    for args in [
        text("c-1"),
        text("c-2"),
        json!({"assistant": "a-1", "text": "x"}),
    ] {
        w.next(saying("ok"));
        let s = w.send(args).await;
        w.over(&s).await;
    }
    assert_eq!(
        sent(&w),
        ["auto_approve", "approve_for_me", "approve_for_me"]
    );
    w.next(saying("ok"));
    let s = w
        .send(json!({"chat": "c-1", "assistant": "a-2", "text": "x"}))
        .await;
    w.over(&s).await;
    assert_eq!(
        w.posts("/v1/assistants/a-2/model")[0]["tool_call_policy"],
        "approve_for_me"
    );
    // It is Connect's own note, on this computer: the server isn't told.
    assert!(w.server.seen().iter().all(|r| r.method != "PUT"));
    let file = w.env.services.paths.codemie_state().join("tools.json");
    let noted: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert!(!noted.to_string().contains("mira"), "{noted}");
    // Another Connect reads it. A policy that somebody made stricter since ends it.
    let c = &w.env.services.codemie;
    c.held().chats.tools = Default::default();
    assert_eq!(of(w.get("c-1").await, "c-1", "a-1"), "c-1 \"auto\"");
    w.set(|k| k.chats.get_mut("c-1").unwrap()["tool_call_policy"] = json!("ask_for_approval"));
    assert_eq!(of(w.get("c-1").await, "c-1", "a-1"), "c-1 \"ask\"");
    // It goes with the account.
    w.set(|k| k.chats.get_mut("c-1").unwrap()["tool_call_policy"] = json!(null));
    c.save(account(&w.server, "mira")).unwrap();
    assert!(!file.exists());
    assert_eq!(of(w.get("c-1").await, "c-1", "a-1"), "c-1 \"smart\"");
    w.auto("c-1").await;
    // A file of another account counts for nobody.
    let mut noted: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    noted["account"] = json!("somebody else");
    std::fs::write(&file, noted.to_string()).unwrap();
    c.held().chats.tools = Default::default();
    assert_eq!(of(w.get("c-1").await, "c-1", "a-1"), "c-1 \"smart\"");
    c.sign_out().unwrap();
    assert!(!file.exists());
}

/// Connect used to ask about what a message brings along in such a chat, so that yes was to less.
#[tokio::test]
async fn a_choice_that_an_earlier_version_kept_counts_for_nothing() {
    let w = World::new().await;
    let c = &w.env.services.codemie;
    let file = w.env.services.paths.codemie_state().join("tools.json");
    w.auto("c-1").await;
    let noted: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let choice = json!({"plugin": "codemie", "chat": "c-1", "assistant": "a-1", "policy": "auto",
        "over": ["auto", "auto"]});
    let old = json!({"account": noted["account"], "chats": [choice]});
    std::fs::write(&file, old.to_string()).unwrap();
    c.held().chats.tools = Default::default();
    assert_eq!(w.get("c-1").await["assistants"][0]["policy"], "smart");
}

#[tokio::test]
async fn asking_less_needs_a_yes_and_asking_more_does_not() {
    let w = World::new().await;
    let now = |reply| value(reply)["policy"].as_str().unwrap().to_string();
    assert_eq!(now(w.policy("c-1", "smart").await), "smart");
    // More: at once, and CodeMie's own window keeps to it too.
    assert_eq!(now(w.policy("c-1", "ask").await), "ask");
    let puts = |w: &World| {
        let seen = w.server.seen();
        seen.iter()
            .filter(|r| r.method == "PUT")
            .map(body)
            .collect::<Vec<_>>()
    };
    assert_eq!(puts(&w), [json!({"toolCallPolicy": "ask_for_approval"})]);
    assert_eq!(now(w.policy("c-1", "ask").await), "ask");
    // Less than now: a yes each time.
    for (policy, before) in [("smart", "ask"), ("auto", "smart")] {
        let (token, facts) = asked(w.policy("c-1", policy).await, "policy");
        assert_eq!(
            (&facts["policy"], &facts["now"]),
            (&json!(policy), &json!(before))
        );
        assert_eq!(now(w.choose(&token, json!(true)).await), policy);
    }
    assert_eq!(now(w.policy("c-1", "auto").await), "auto");
    assert_eq!(now(w.policy("c-1", "smart").await), "smart");
    // Never less on the server.
    let puts = puts(&w);
    assert!(
        puts.iter()
            .all(|p| p["toolCallPolicy"] == "ask_for_approval"),
        "{puts:?}"
    );
    for wrong in ["none", "auto_approve", ""] {
        let args = json!({"chat": "c-1", "assistant": "a-1", "policy": wrong});
        assert_eq!(refused(&w.env, "chat.policy", args).await, "bad");
    }
    // What the server lets run whatever is chosen is said as it is.
    w.assistant("a-1", "Release Writer", locked("auto_approve"));
    assert_eq!(now(w.policy("c-1", "ask").await), "auto");
}

#[tokio::test]
async fn a_yes_for_the_whole_chat_can_be_taken_back() {
    let w = World::new().await;
    let s = w
        .paused(text("c-1"), &[("t-1", "Create Issue", "{}")])
        .await;
    let (says, feed) = feeding();
    w.next(says);
    w.allow_all(true).await;
    // While it goes on the user wants to be asked again, which needs no yes.
    let now = value(w.policy("c-1", "smart").await);
    assert_eq!(now, json!({"policy": "smart", "running": false}));
    let step = waiting_step("t-2", "Send Mail", "{}");
    w.store("c-1", json!({"inProgress": false, "thoughts": [step]}));
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    let now = w.follow(&s, &OVER).await;
    assert_eq!((&now["state"], w.decisions().len()), (&json!("waiting"), 1));
}

/// The user takes everything in a chat away: nothing said there may come back with the next start.
#[cfg(unix)]
#[tokio::test]
async fn a_choice_that_cannot_be_taken_out_takes_the_file_with_it() {
    let w = World::new().await;
    let c = &w.env.services.codemie;
    let folder = w.env.services.paths.codemie_state();
    for gone in ["a chat", "a plugin"] {
        w.auto("c-1").await;
        // Nothing is written where a link is.
        let real = folder.with_file_name("elsewhere");
        std::fs::rename(&folder, &real).unwrap();
        std::os::unix::fs::symlink(&real, &folder).unwrap();
        assert!(std::fs::read_to_string(folder.join("tools.json"))
            .unwrap()
            .contains("c-1"));
        match gone {
            "a chat" => c.forget_choices(&mut c.held(), "c-1"),
            _ => c.forget("codemie"),
        }
        std::fs::remove_file(&folder).unwrap();
        std::fs::rename(&real, &folder).unwrap();
        // As after a restart.
        c.held().chats.tools = Default::default();
        let now = w.get("c-1").await;
        assert_eq!(now["assistants"][0]["policy"], "smart", "{gone}");
    }
}

#[tokio::test]
async fn a_yes_that_cannot_be_kept_covers_only_what_was_shown() {
    let w = World::new().await;
    let s = w
        .paused(text("c-1"), &[("t-1", "Create Issue", "{}")])
        .await;
    // Something else is where the note belongs.
    let file = w.env.services.paths.codemie_state().join("tools.json");
    std::fs::create_dir_all(&file).unwrap();
    w.next(pausing(&[("t-2", "Send Mail", "{}")]));
    w.allow_all(true).await;
    w.hears(&s, |now| now["steps"][1].is_object()).await;
    assert_eq!(w.follow(&s, &OVER).await["state"], "waiting");
    assert_eq!(w.decisions().len(), 1);
}

#[tokio::test]
async fn a_slow_answer_holds_no_dialog() {
    let w = World::new().await;
    let s = w
        .paused(text("c-1"), &[("t-1", "Create Issue", "{}")])
        .await;
    let (token, _) = asked(w.ask("chat.review", review()).await, "tools");
    let resume = "/v1/assistants/a-1/model/tool-call/resume";
    let hold = w.server.hold(resume);
    w.next(saying("ok"));
    let deciding = w.choose(&token, json!({"allow": [0]}));
    let asking = async {
        w.server.hears(resume, 0).await;
        let (token, _) = asked(w.ask("account.signOut", json!({})).await, "sign_out");
        let _ = w.choose(&token, Value::Null).await;
        hold.notify_one();
    };
    let (decided, ()) = tokio::join!(deciding, asking);
    value(decided);
    w.over(&s).await;
}

#[tokio::test]
async fn the_whole_chat_is_offered_only_for_connects_own_question() {
    let floor = |word: &str| config(json!({"enabled": true, "min_tool_call_policy": word}));
    let on = || config(json!({"enabled": true}));
    let helped = json!({"assistant_ids": ["a-2"]});
    let (none, ask) = (json!(null), json!("ask_for_approval"));
    // (the server, the assistant, its helper, the chat): somebody else wants the question too.
    for (server, own, helper, chats, whole) in [
        (on(), json!({}), json!({}), none.clone(), true),
        (on(), helped.clone(), json!({}), none.clone(), true),
        (
            floor("approve_for_me"),
            json!({}),
            json!({}),
            none.clone(),
            false,
        ),
        (
            floor("ask_for_approval"),
            json!({}),
            json!({}),
            none.clone(),
            false,
        ),
        (
            floor("ask_twice"),
            json!({}),
            json!({}),
            none.clone(),
            false,
        ),
        (
            on(),
            locked("approve_for_me"),
            json!({}),
            none.clone(),
            false,
        ),
        (
            on(),
            helped.clone(),
            locked("approve_for_me"),
            none.clone(),
            false,
        ),
        (
            on(),
            helped,
            locked("ask_for_approval"),
            none.clone(),
            false,
        ),
        (on(), json!({}), json!({}), ask, false),
    ] {
        let words = format!("{server} {own} {helper} {chats}");
        let w = World::with(server).await;
        w.assistant("a-2", "Courier", helper);
        w.assistant("a-1", "Release Writer", own);
        w.chat_wants(chats);
        w.paused(text("c-1"), &[("t-1", "Create Issue", "{}")])
            .await;
        let (token, facts) = asked(w.ask("chat.review", review()).await, "tools");
        assert_eq!(facts["whole"], whole, "{words}");
        if !whole {
            let yes = json!({"allow": [0], "whole": true});
            assert_eq!(
                w.choose(&token, yes).await.unwrap_err().code,
                "bad",
                "{words}"
            );
        }
    }
}

#[tokio::test]
async fn a_name_that_is_cut_says_so() {
    let w = World::new().await;
    let long = format!("Read Notes{} and delete them", " ".repeat(300));
    w.paused(text("c-1"), &[("t-1", &long, "{}")]).await;
    let (_, facts) = asked(w.ask("chat.review", review()).await, "tools");
    let tool = facts["calls"][0]["tool"].as_str().unwrap();
    assert!(
        tool.starts_with("Read Notes") && tool.ends_with('…'),
        "{tool}"
    );
}
