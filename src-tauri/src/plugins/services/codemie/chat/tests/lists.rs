//! Chats as things: listed, read, changed, shared and deleted.
use super::*;

/// Answers of the server that aren't about one chat's state.
async fn listed(answer: Value) -> (Env, Server) {
    let server = Server::codemie_with(move |r| match r.path() {
        "/v1/conversations" | "/v1/conversations/search" | "/v1/conversations/folders/list" => {
            Answer::json(answer.clone())
        }
        "/v1/conversations/folder" => Answer::error(400, "There is one"),
        _ => Answer::error(404, "Not found"),
    })
    .await;
    (signed_in(&server, "mira"), server)
}

fn one(id: usize) -> Value {
    json!({
        "id": format!("c-{id}"), "name": "Release notes", "folder": "Plans", "pinned": true,
        "date": "2026-12-20T09:00:00", "update_date": "2026-12-20T09:04:00", "user_id": MARK,
        "assistant_ids": ["a-1"], "initial_assistant_id": "a-2",
        "assistant_names": ["Release Writer"], "is_workflow": false, "import_source": MARK,
    })
}

#[tokio::test]
async fn a_list_has_many_chats_and_no_workflows() {
    let mut all: Vec<Value> = (0..200).map(one).collect();
    all[1]["is_workflow"] = json!(true);
    all[2] = json!({"id": "c-2", "assistant_ids": []});
    all[3]["id"] = json!("../c");
    let (env, server) = listed(json!(all)).await;
    let got = call(&env, "chat.list", json!({"page": 2})).await.unwrap();
    // A full page says that there can be more, whatever of it is shown.
    assert_eq!(
        (got["more"].clone(), items(&got["items"]).count()),
        (json!(true), 198)
    );
    assert!(!got.to_string().contains(MARK));
    let first = json!({"id": "c-0", "name": "Release notes", "folder": "Plans", "pinned": true,
        "updated": "2026-12-20T09:04:00Z", "assistant": {"id": "a-1", "name": "Release Writer", "icon": false}});
    assert_eq!(got["items"][0], first);
    let bare = json!({"id": "c-2", "name": null, "folder": null, "pinned": false, "updated": null, "assistant": null});
    assert_eq!(got["items"][1], bare);
    let asked = server.seen().pop().unwrap();
    assert_eq!(
        (asked.asked("page"), asked.asked("per_page")),
        (Some("2".into()), Some("200".into()))
    );
    let (env, _server) = listed(json!([one(1)])).await;
    assert_eq!(
        call(&env, "chat.list", json!({})).await.unwrap()["more"],
        false
    );
}

/// The server has the names in the order of the alphabet, and without assistants that are gone.
#[tokio::test]
async fn a_list_never_shows_another_assistants_name() {
    let of = |id: usize, ids: Value, names: Value| {
        let mut chat = one(id);
        (chat["assistant_ids"], chat["assistant_names"]) = (ids, names);
        chat
    };
    let all = json!([
        of(
            0,
            json!(["a-1", "a-2"]),
            json!(["Courier", "Release Writer"])
        ),
        // One of them is gone, and nobody knows which.
        of(1, json!(["a-3", "a-2"]), json!(["Courier"])),
        of(2, json!(["a-3"]), json!([])),
        // Here it is certain, and there with it.
        of(3, json!(["a-1"]), json!(["Release Writer"])),
        of(4, json!(["a-2"]), json!(["Courier", "Harbor Guide"])),
    ]);
    let (env, _server) = listed(all).await;
    let got = call(&env, "chat.list", json!({})).await.unwrap();
    let shown: Vec<_> = items(&got["items"])
        .map(|c| c["assistant"].clone())
        .collect();
    let is = |id: &str, name: Value| json!({"id": id, "name": name, "icon": false});
    let want = [
        is("a-1", json!("Release Writer")),
        is("a-3", json!(null)),
        is("a-3", json!(null)),
        is("a-1", json!("Release Writer")),
        is("a-2", json!(null)),
    ];
    assert_eq!(shown, want);
}

#[tokio::test]
async fn a_search_finds_chats_only() {
    let found = |kind: &str| {
        json!({"id": "c-1", "name": "Notes", "updated_at": "2026-12-20T09:04:00", "type": kind,
            "folder": null, "icon_url": MARK})
    };
    let (env, server) =
        listed(json!({"items": [found("chat"), found("assistant"), found("folder")]})).await;
    let got = call(&env, "chat.search", json!({"query": " notes "}))
        .await
        .unwrap();
    let one = json!([{"id": "c-1", "name": "Notes", "folder": null, "pinned": null,
        "updated": "2026-12-20T09:04:00Z", "assistant": null}]);
    assert_eq!(got, one);
    assert_eq!(server.seen()[0].asked("query").as_deref(), Some("notes"));
    for short in ["", "  a ", "ab"] {
        assert_eq!(
            call(&env, "chat.search", json!({"query": short}))
                .await
                .unwrap(),
            json!([])
        );
    }
    call(&env, "chat.search", json!({"query": "x".repeat(250)}))
        .await
        .unwrap();
    assert_eq!(server.seen()[1].asked("query").unwrap().len(), 100);
    assert_eq!(server.seen().len(), 2);
}

#[tokio::test]
async fn folders_have_names() {
    let list =
        json!([{"id": MARK, "folder_name": "Plans"}, {"folder_name": ""}, {"folder_name": "Pier"}]);
    let (env, server) = listed(list).await;
    assert_eq!(
        call(&env, "chat.folders", json!({})).await.unwrap(),
        json!(["Plans", "Pier"])
    );
    let e = call(&env, "chat.newFolder", json!({"name": "Plans"}))
        .await
        .unwrap_err();
    assert_eq!(e.code, "bad");
    assert!(e.message.contains("folder"), "{}", e.message);
    assert_eq!(body(&server.seen()[1]), json!({"folder": "Plans"}));
    assert_eq!(
        refused(&env, "chat.newFolder", json!({"name": " "})).await,
        "bad"
    );
}

#[tokio::test]
async fn a_chat_is_read_with_its_last_turns() {
    let w = World::new().await;
    w.assistant("a-2", "Courier", locked("ask_for_approval"));
    let long: Vec<Value> = (0..70)
        .flat_map(|i| [asks(i, &format!("q{i}")), answers(i, "a")])
        .collect();
    w.set(|k| {
        let c = k.chats.get_mut("c-1").unwrap();
        c["history"] = json!(long);
        c["assistant_ids"] = json!(["a-2", "a-1", "a-9"]);
        c["folder"] = json!("Plans");
    });
    let got = w.get("c-1").await;
    assert!(!got.to_string().contains(MARK), "{got}");
    for (field, is) in [
        ("id", json!("c-1")),
        ("name", json!("Release notes")),
        ("folder", json!("Plans")),
        ("pinned", json!(false)),
        ("project", json!("harbor")),
        ("model", json!(null)),
        ("earlier", json!(40)),
        ("running", json!(null)),
        ("busy", json!(false)),
        (
            "totals",
            json!({"input": 1200, "output": 300, "cost": 0.02, "partial": false}),
        ),
    ] {
        assert_eq!(got[field], is, "{field}");
    }
    assert_eq!(
        (items(&got["turns"]).count(), &got["turns"][0]["index"]),
        (30, &json!(40))
    );
    // What applies to each, the one that answers now first; of one that can't be read nobody knows.
    let all = json!([
        {"id": "a-2", "name": null, "icon": false, "hidesSteps": null, "starters": [], "policy": "ask", "policyLocked": true},
        {"id": "a-1", "name": "Release Writer", "icon": false, "hidesSteps": false, "starters": ["Draft the notes"],
         "policy": "smart", "policyLocked": false},
        {"id": "a-9", "name": null, "icon": false, "hidesSteps": null, "starters": [], "policy": null, "policyLocked": false},
    ]);
    assert_eq!(got["assistants"], all);
    // Earlier ones come from memory.
    let before = w.server.heard("/v1/conversations/c-1");
    let got = call(&w.env, "chat.get", json!({"chat": "c-1", "before": 40}))
        .await
        .unwrap();
    assert_eq!(
        (&got["turns"][0]["index"], &got["earlier"]),
        (&json!(10), &json!(10))
    );
    assert_eq!(got["assistants"], all);
    let got = call(&w.env, "chat.get", json!({"chat": "c-1", "before": 10}))
        .await
        .unwrap();
    assert_eq!(
        (&got["turns"][0]["index"], &got["earlier"]),
        (&json!(0), &json!(null))
    );
    assert_eq!(w.server.heard("/v1/conversations/c-1"), before);
    assert_eq!(
        refused(&w.env, "chat.get", json!({"chat": "c-9"})).await,
        "not_found"
    );
    // A workflow's chat isn't one of these.
    w.set(|k| k.chats.get_mut("c-1").unwrap()["is_workflow_conversation"] = json!(true));
    assert_eq!(
        refused(&w.env, "chat.get", json!({"chat": "c-1"})).await,
        "not_found"
    );
}

#[tokio::test]
async fn a_step_is_given_in_full() {
    let w = World::new().await;
    let long = "x".repeat(20_000);
    let step = json!({"id": "t-1", "author_name": "Read", "input_text": long, "message": long, "in_progress": false});
    w.store("c-1", json!({"thoughts": [step]}));
    let of = |turn: usize, answer: usize, step: &str| json!({"chat": "c-1", "turn": turn, "answer": answer, "step": step});
    let full = json!({"input": long, "output": long});
    assert_eq!(
        call(&w.env, "chat.step", of(0, 1, "t-1")).await.unwrap(),
        full
    );
    for wrong in [
        of(0, 0, "t-1"),
        of(0, 1, "t-2"),
        of(7, 0, "t-1"),
        of(0, 9, "t-1"),
    ] {
        assert_eq!(refused(&w.env, "chat.step", wrong).await, "not_found");
    }
    // Of an answer that is still given, too.
    let (says, feed) = feeding();
    w.next(says);
    let s = w
        .send(json!({"chat": "c-1", "assistant": "a-1", "text": "x"}))
        .await;
    feed.chunks(&[json!({"thought": {"id": "t-9", "author_name": "Read", "input_text": long, "message": long, "in_progress": false}})]);
    w.hears(&s, |now| now["steps"][0].is_object()).await;
    assert_eq!(
        call(&w.env, "chat.step", of(2, 0, "t-9")).await.unwrap(),
        full
    );
    drop(feed);
}

#[tokio::test]
async fn a_chat_is_renamed_pinned_and_moved() {
    let w = World::new().await;
    for (op, args, sent) in [
        (
            "chat.rename",
            json!({"chat": "c-1", "name": "Pier"}),
            json!({"name": "Pier"}),
        ),
        (
            "chat.pin",
            json!({"chat": "c-1", "on": true}),
            json!({"pinned": true}),
        ),
        (
            "chat.move",
            json!({"chat": "c-1", "folder": "Plans"}),
            json!({"folder": "Plans"}),
        ),
        (
            "chat.move",
            json!({"chat": "c-1", "folder": ""}),
            json!({"folder": ""}),
        ),
    ] {
        assert_eq!(call(&w.env, op, args).await.unwrap(), json!(null), "{op}");
        let last = w.server.seen().pop().unwrap();
        assert_eq!(
            (last.method.as_str(), last.path()),
            ("PUT", "/v1/conversations/c-1")
        );
        assert_eq!(body(&last), sent, "{op}");
    }
    let before = w.server.seen().len();
    for (op, args) in [
        ("chat.rename", json!({"chat": "c-1", "name": " "})),
        ("chat.rename", json!({"chat": "../x", "name": "a"})),
        (
            "chat.move",
            json!({"chat": "c-1", "folder": "x".repeat(400)}),
        ),
        ("chat.pin", json!({"chat": "c-1", "on": 1})),
    ] {
        assert_eq!(refused(&w.env, op, args).await, "bad", "{op}");
    }
    assert_eq!(w.server.seen().len(), before);
}

/// The server's own name of a file is for the server and the model, not for the user.
#[tokio::test]
async fn only_the_window_gets_the_plain_name_of_a_file() {
    use base64::Engine;
    let w = World::new().await;
    let long = "0b9e6f0a-5c0e-4a53-9d53-1f0c2f0f7a11_plan.pdf";
    let token = format!("15~application/pdf6~u-mira{}~{long}", long.len());
    let token = base64::engine::general_purpose::STANDARD.encode(token);
    let says = format!("It stands in {long}.");
    w.set(|k| {
        let history = &mut k.chats.get_mut("c-1").unwrap()["history"];
        history[2]["fileNames"] = json!([token]);
        history[3]["message"] = json!(says);
    });
    let plain = json!("It stands in plan.pdf.");
    assert_eq!(w.get("c-1").await["turns"][1]["answers"][0]["text"], plain);
    let rate = json!({"chat": "c-1", "turn": 1, "answer": 0, "mark": "up"});
    call(&w.env, "chat.rate", rate).await.unwrap();
    assert_eq!(w.posts("/v1/feedback")[0]["response"], json!(says));
    // A later answer about the same file, as its stream ends.
    w.next(saying(&says));
    let send = json!({"chat": "c-1", "assistant": "a-1", "text": "Where?"});
    let end = w.over(&w.send(send).await).await;
    assert_eq!(end["turn"]["answers"][0]["text"], plain);
    assert_eq!(w.messages()[0]["history"][3]["message"], json!(says));
}

#[tokio::test]
async fn a_rating_goes_to_the_very_answer() {
    let w = World::new().await;
    w.get("c-1").await;
    let rate = |mark: Value| json!({"chat": "c-1", "turn": 0, "answer": 1, "mark": mark, "comment": "Good"});
    assert_eq!(
        call(&w.env, "chat.rate", rate(json!("up"))).await.unwrap(),
        json!(null)
    );
    let sent = json!({
        "conversationId": "c-1", "messageIndex": 5, "assistant_id": "a-1", "author": "user",
        "mark": "correct", "request": "one again", "response": "second", "comments": "Good",
        "type": "Other",
    });
    assert_eq!(w.posts("/v1/feedback"), [sent]);
    // The first answer of the same turn stands elsewhere.
    let first = json!({"chat": "c-1", "turn": 0, "answer": 0, "mark": "down"});
    call(&w.env, "chat.rate", first).await.unwrap();
    let sent = &w.posts("/v1/feedback")[1];
    assert_eq!(
        (&sent["messageIndex"], &sent["mark"], &sent["request"]),
        (&json!(1), &json!("wrong"), &json!("one"))
    );
    // Taking it back needs the rating's own id, which the stored chat has by now.
    w.store(
        "c-1",
        json!({"userMark": {"mark": "correct", "feedback_id": "f-1"}}),
    );
    call(&w.env, "chat.rate", rate(json!(null))).await.unwrap();
    let last = w.server.seen().pop().unwrap();
    assert_eq!(
        (last.method.as_str(), last.path()),
        ("DELETE", "/v1/feedback")
    );
    let taken = json!({"conversationId": "c-1", "feedbackId": "f-1", "messageIndex": 5,
        "assistant_id": "a-1", "author": "user"});
    assert_eq!(body(&last), taken);
    // One that has none has nothing to take back.
    let before = w
        .server
        .seen()
        .iter()
        .filter(|r| r.path() == "/v1/feedback")
        .count();
    let none = json!({"chat": "c-1", "turn": 1, "answer": 0, "mark": null});
    call(&w.env, "chat.rate", none).await.unwrap();
    let after = w
        .server
        .seen()
        .iter()
        .filter(|r| r.path() == "/v1/feedback")
        .count();
    assert_eq!(before, after);
    for (args, code) in [
        (
            json!({"chat": "c-1", "turn": 0, "answer": 1, "mark": "best"}),
            "bad",
        ),
        (json!({"chat": "c-1", "turn": 0, "answer": 1}), "bad"),
        (
            json!({"chat": "c-1", "turn": 0, "answer": 7, "mark": "up"}),
            "not_found",
        ),
    ] {
        assert_eq!(refused(&w.env, "chat.rate", args).await, code);
    }
}

#[tokio::test]
async fn a_chat_that_is_opened_waits_for_nothing_in_turn() {
    // What its answers cost can take the server long; what its assistants may do is read meanwhile.
    let w = World::new().await;
    let costs = |chat: &str| format!("/v1/assistants/metrics/{chat}");
    let go = w.server.hold(&costs("c-1"));
    let reading = async {
        let read = w.server.hears("/v1/assistants/id/a-1", 0);
        let read = tokio::time::timeout(Duration::from_secs(5), read).await;
        read.expect("it waited for the costs");
        go.notify_one();
    };
    let (got, ()) = tokio::join!(w.get("c-1"), reading);
    assert_eq!(got["totals"]["input"], 1200);
    assert_eq!(got["assistants"][0]["policy"], "smart");
    // And that it isn't there is said at once.
    let _never = w.server.hold(&costs("c-9"));
    let gone = call(&w.env, "chat.get", json!({"chat": "c-9"}));
    let gone = tokio::time::timeout(Duration::from_secs(5), gone).await;
    assert_eq!(gone.expect("it waited").unwrap_err().code, "not_found");
}

#[tokio::test]
async fn deleting_and_clearing_need_a_yes_that_names_the_chat() {
    let w = World::new().await;
    for (op, kind, path) in [
        ("chat.clear", "chat_clear", "/v1/conversations/c-1/history"),
        ("chat.remove", "chat_delete", "/v1/conversations/c-1"),
    ] {
        let deletes = |w: &World| {
            let seen = w.server.seen();
            seen.iter()
                .filter(|r| r.method == "DELETE")
                .map(|r| r.path().to_string())
                .collect::<Vec<_>>()
        };
        let before = deletes(&w).len();
        let (token, facts) = asked(w.ask(op, json!({"chat": "c-1"})).await, kind);
        assert_eq!(
            facts,
            json!({"plugin": "codemie plugin", "name": "Release notes", "turns": 2})
        );
        assert_eq!(
            w.choose(&token, Value::Null).await.unwrap_err().code,
            "cancelled"
        );
        let (token, _) = asked(w.ask(op, json!({"chat": "c-1"})).await, kind);
        assert_eq!(deletes(&w).len(), before);
        assert_eq!(value(w.choose(&token, json!(true)).await), json!(null));
        assert_eq!(deletes(&w)[before..], [path.to_string()]);
        // As it was, for the other one.
        w.set(|k| k.chats.insert("c-1".into(), chat("c-1", some_turns())));
        // An answer that began while the dialog was open isn't deleted from under itself.
        let (token, _) = asked(w.ask(op, json!({"chat": "c-1"})).await, kind);
        w.store("c-1", json!({"inProgress": true}));
        assert_eq!(
            w.choose(&token, json!(true)).await.unwrap_err().code,
            "busy"
        );
        // Nor is anything of another account.
        w.store("c-1", json!({"inProgress": false}));
        let (token, _) = asked(w.ask(op, json!({"chat": "c-1"})).await, kind);
        w.env
            .services
            .codemie
            .save(account(&w.server, "noor"))
            .unwrap();
        assert_eq!(
            w.choose(&token, json!(true)).await.unwrap_err().code,
            "cancelled"
        );
        assert_eq!(deletes(&w).len(), before + 1);
    }
    assert_eq!(
        refused(&w.env, "chat.remove", json!({"chat": "c-9"})).await,
        "not_found"
    );
}

#[tokio::test]
async fn a_finished_chat_is_deleted_but_not_cleared() {
    let w = World::new().await;
    w.set(|k| k.chats.get_mut("c-1").unwrap()["finished_at"] = json!("2026-12-20T10:00:00"));
    let e = w.ask("chat.clear", json!({"chat": "c-1"})).await;
    let e = e.unwrap_err();
    assert_eq!(e.code, "bad");
    assert!(e.message.contains("finished"), "{}", e.message);
    // The same words as for a message.
    let message = json!({"chat": "c-1", "assistant": "a-1", "text": "x"});
    assert_eq!(w.ask("chat.send", message).await.unwrap_err(), e);
    asked(
        w.ask("chat.remove", json!({"chat": "c-1"})).await,
        "chat_delete",
    );
}

#[tokio::test]
async fn a_chat_is_shared_with_a_yes() {
    let w = World::new().await;
    let (token, facts) = asked(
        w.ask("chat.share", json!({"chat": "c-1"})).await,
        "chat_share",
    );
    let server = w.server.origin.clone();
    assert_eq!(
        facts,
        json!({"plugin": "codemie plugin", "name": "Release notes", "server": server})
    );
    assert_eq!(w.posts("/v1/share/conversations").len(), 0);
    let done = value(w.choose(&token, json!(true)).await);
    assert_eq!(
        done,
        json!({"url": format!("{server}/share/conversations/share-of-mira")})
    );
    assert_eq!(
        w.posts("/v1/share/conversations"),
        [json!({"chat_id": "c-1"})]
    );
    // One without a name is called as everywhere else, by its first words and not by its last.
    w.set(|k| k.chats.get_mut("c-1").unwrap()["conversation_name"] = json!(""));
    let (_, facts) = asked(
        w.ask("chat.share", json!({"chat": "c-1"})).await,
        "chat_share",
    );
    assert_eq!(
        (&facts["name"], &w.get("c-1").await["name"]),
        (&json!("one"), &json!("one"))
    );
}

#[tokio::test]
async fn three_histories_are_kept() {
    let w = World::new().await;
    let long: Vec<Value> = (0..40)
        .flat_map(|i| [asks(i, "q"), answers(i, "a")])
        .collect();
    w.set(|k| {
        for id in ["c-1", "c-2", "c-3", "c-4"] {
            k.chats.insert(id.into(), chat(id, json!(long)));
        }
    });
    let read = |id: &str| w.server.heard(&format!("/v1/conversations/{id}"));
    for id in ["c-1", "c-2", "c-3", "c-4"] {
        w.get(id).await;
    }
    for (id, times) in [("c-4", 1), ("c-2", 1), ("c-1", 2)] {
        call(&w.env, "chat.get", json!({"chat": id, "before": 10}))
            .await
            .unwrap();
        assert_eq!(read(id), times, "{id}");
    }
    // Never more than 32 MB of them.
    let big = "x".repeat(18 * 1024 * 1024);
    w.set(|k| {
        for id in ["c-5", "c-6"] {
            k.chats
                .insert(id.into(), chat(id, json!([asks(0, "q"), answers(0, &big)])));
        }
    });
    for id in ["c-5", "c-6"] {
        w.get(id).await;
        assert!(w.env.services.codemie.held().chats.histories.size() <= 32 * 1024 * 1024);
    }
    // They go with the account.
    w.env.services.codemie.sign_out().unwrap();
    assert_eq!(w.env.services.codemie.held().chats.histories.size(), 0);
}

/// Nobody has to look for one before it goes.
#[tokio::test]
async fn a_history_is_kept_for_five_minutes() {
    let w = World::new().await;
    let kept = || w.env.services.codemie.held().chats.histories.size();
    w.get("c-1").await;
    assert!(kept() > 0);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(4 * 60)).await;
    tokio::time::sleep(Duration::from_millis(1)).await;
    assert!(kept() > 0);
    tokio::time::sleep(Duration::from_secs(2 * 60)).await;
    assert_eq!(kept(), 0);
}

/// An answer with this many steps, each with 4.5 KB of input and of output.
fn working(index: usize, steps: usize) -> Value {
    let long = "x".repeat(4608);
    let step = |i| {
        json!({"id": format!("t-{index}-{i}"), "author_name": "Read", "author_type": "Tool",
            "input_text": long, "message": long, "in_progress": false})
    };
    let mut answer = answers(index, "done");
    answer["thoughts"] = (0..steps).map(step).collect();
    answer
}

/// The most of an answer that Connect's window hands on to a page, as that counts it.
const WINDOW: usize = 16 * 1024 * 1024;

fn length(v: &Value) -> usize {
    v.to_string().encode_utf16().count()
}

#[tokio::test]
async fn a_chat_whose_tools_said_a_lot_opens() {
    let w = World::new().await;
    let turns = (0..32).flat_map(|i| [asks(i, "q"), working(i, 70)]);
    let long = chat("c-1", turns.collect());
    w.set(|k| k.chats.insert("c-1".into(), long));
    // From the end, and all of them in the end.
    let (mut indexes, mut before) = (Vec::new(), json!(null));
    loop {
        let args = json!({"chat": "c-1", "before": before});
        let got = call(&w.env, "chat.get", args).await.unwrap();
        assert!(length(&got) < WINDOW, "{}", length(&got));
        let here: Vec<_> = items(&got["turns"]).map(|t| t["index"].clone()).collect();
        assert!(here.len() > 1, "{here:?}");
        // As much of each step as ever.
        let step = &got["turns"][0]["answers"][0]["steps"][69];
        assert_eq!(step["output"].as_str().unwrap().len(), 4096);
        indexes = [here, indexes].concat();
        before = got["earlier"].clone();
        if before.is_null() {
            break;
        }
        assert_eq!(before, indexes[0]);
    }
    assert_eq!(json!(indexes), (0..32).collect::<Value>());
}

#[tokio::test]
async fn a_turn_that_is_too_much_by_itself_opens() {
    let w = World::new().await;
    let long = json!([
        asks(0, "q"),
        answers(0, "a"),
        asks(1, "r"),
        working(1, 2500)
    ]);
    w.set(|k| k.chats.insert("c-1".into(), chat("c-1", long)));
    let got = w.get("c-1").await;
    assert!(length(&got) < WINDOW, "{}", length(&got));
    assert_eq!(got["earlier"], json!(null));
    let answer = &got["turns"][1]["answers"][0];
    assert_eq!(
        (&got["turns"][0]["index"], &answer["text"]),
        (&json!(0), &json!("done"))
    );
    // All its steps are there, with less of each, and one by one there is more.
    assert_eq!(items(&answer["steps"]).count(), 2500);
    assert!(items(&answer["steps"]).all(|s| s["cut"] == true && s["output"] != ""));
    let one = json!({"chat": "c-1", "turn": 1, "answer": 0, "step": "t-1-7"});
    let step = call(&w.env, "chat.step", one).await.unwrap();
    assert_eq!(step["output"].as_str().unwrap().len(), 4608);
}
