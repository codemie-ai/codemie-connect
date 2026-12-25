//! Answers while they are given: reading, joining, stopping and forgetting them.
use super::super::streams::{KEPT, RUNNING};
use super::*;
use std::time::Duration;

fn text(chat: &str) -> Value {
    json!({"chat": chat, "assistant": "a-1", "text": "x"})
}

fn from_start(stream: &str) -> Value {
    json!({"stream": stream, "after": 0, "epoch": 0, "length": 0})
}

impl World {
    /// A message whose answer the test gives.
    async fn begins(&self) -> (String, Feed) {
        let (says, feed) = feeding();
        self.next(says);
        (self.send(text("c-1")).await, feed)
    }

    fn many_chats(&self, n: usize) {
        self.set(|k| {
            for i in 0..n {
                let id = format!("m-{i}");
                k.chats.insert(id.clone(), chat(&id, json!([])));
            }
        });
    }

    fn kept_streams(&self) -> usize {
        self.env.services.codemie.held().chats.streams.len()
    }
}

#[tokio::test]
async fn an_answer_is_followed_as_it_comes() {
    let w = World::new().await;
    let (s, feed) = w.begins().await;
    // In the middle of a character, and of an object.
    let bytes = joined(&[says("m-1", "Grüße 🙂")]);
    let cut = bytes.windows(4).position(|b| b == "🙂".as_bytes()).unwrap() + 2;
    feed.say(&bytes[..cut]);
    feed.say(&bytes[cut..]);
    let known = w.hears(&s, |now| now["text"] != "").await;
    assert_eq!(
        (&known["text"], &known["turn"]),
        (&json!("Grüße 🙂"), &json!(null))
    );
    // Nothing new: it waits, and answers as soon as there is something.
    let args =
        json!({"stream": s, "after": known["version"], "epoch": known["epoch"], "length": 8});
    let next = call(&w.env, "chat.next", args.clone());
    tokio::pin!(next);
    let early = tokio::time::timeout(Duration::from_millis(100), &mut next).await;
    assert!(early.is_err(), "{early:?}");
    feed.chunks(&[says("m-1", "!")]);
    let news = next.await.unwrap();
    assert_eq!((&news["from"], &news["text"]), (&json!(8), &json!("!")));
    // It is in the list and in the chat, whose turn says whose stream it is.
    let one = json!([{"chat": "c-1", "name": "Release notes", "stream": s, "state": "running"}]);
    assert_eq!(call(&w.env, "chat.running", json!({})).await.unwrap(), one);
    let now = w.get("c-1").await;
    assert_eq!((&now["running"], &now["busy"]), (&json!(s), &json!(false)));
    let last = items(&now["turns"]).last().unwrap().clone();
    assert_eq!(
        (&last["stream"], &last["answers"][0]["state"]),
        (&json!(s), &json!("running"))
    );
    assert!(now["turns"][0].get("stream").is_none());
    assert_eq!(
        call(&w.env, "chat.join", json!({"chat": "c-1"}))
            .await
            .unwrap(),
        json!({"stream": s})
    );
    w.store(
        "c-1",
        json!({"inProgress": false, "message": "Grüße 🙂!", "inputTokens": 12}),
    );
    feed.chunks(&[closing("Grüße 🙂!")]);
    drop(feed);
    let end = w.over(&s).await;
    assert_eq!(
        (&end["text"], &end["error"]),
        (&json!("Grüße 🙂!"), &json!(null))
    );
    assert_eq!(
        end["turn"],
        items(&w.get("c-1").await["turns"]).last().unwrap().clone()
    );
    assert_eq!(end["turn"]["answers"][0]["input"], 12);
    // Over is over: an answer that ended isn't joined.
    assert_eq!(
        refused(&w.env, "chat.join", json!({"chat": "c-1"})).await,
        "not_found"
    );
    // Asked once more, it says so at once.
    let args = json!({"stream": s, "after": end["version"], "epoch": end["epoch"], "length": 0});
    let again = tokio::time::timeout(Duration::from_secs(5), call(&w.env, "chat.next", args)).await;
    assert_eq!(again.unwrap().unwrap()["state"], "done");
}

#[tokio::test]
async fn a_chat_shows_its_new_turn_before_the_send_is_answered() {
    let w = World::new().await;
    let hold = w.server.hold("/v1/assistants/a-1/model");
    w.next(saying("ok"));
    let sending = w.ask("chat.send", text("c-1"));
    let looking = async {
        w.server.hears("/v1/assistants/a-1/model", 0).await;
        let now = w.get("c-1").await;
        hold.notify_one();
        now
    };
    let (sent, now) = tokio::join!(sending, looking);
    let s = value(sent)["stream"].clone();
    let last = items(&now["turns"]).last().unwrap().clone();
    assert_eq!((&now["running"], &last["stream"]), (&s, &s));
    assert_eq!(
        (&last["index"], &last["user"]["text"]),
        (&json!(2), &json!("x"))
    );
}

#[tokio::test]
async fn stop_calls_abort_and_the_stream_ends_as_stopped() {
    let w = World::new().await;
    let (s, feed) = w.begins().await;
    let step = json!({"id": "t-1", "author_name": "Search", "input_text": "{}", "message": "", "in_progress": true});
    feed.chunks(&[json!({"thought": step}), says("m-1", "So far")]);
    w.hears(&s, |now| now["text"] == "So far").await;
    let stop = json!({"chat": "c-1"});
    assert_eq!(
        call(&w.env, "chat.stop", stop.clone()).await.unwrap(),
        json!(null)
    );
    assert_eq!(w.posts("/v1/conversations/c-1/abort").len(), 1);
    // The server ends the body without a closing object. Its stored answer has no text.
    drop(feed);
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["error"], &end["text"]),
        (&json!("stopped"), &json!(null), &json!("So far"))
    );
    let answer = &end["turn"]["answers"][0];
    assert_eq!(
        (&answer["state"], &answer["text"]),
        (&json!("stopped"), &json!("So far"))
    );
    assert_eq!(answer["steps"][0]["state"], "stopped");
    // One that was over before it was stopped is what it is.
    let (s, feed) = w.begins().await;
    w.store("c-1", json!({"inProgress": false, "message": "Whole."}));
    call(&w.env, "chat.stop", stop.clone()).await.unwrap();
    feed.chunks(&[closing("Whole.")]);
    drop(feed);
    assert_eq!(w.over(&s).await["state"], "done");
    // Calls that wait: nothing runs on the server, so there is nothing to abort. Nothing is
    // allowed or refused either, since either would let the assistant go on.
    let aborts = w.posts("/v1/conversations/c-1/abort").len();
    w.next(pausing(&[("t-1", "Send Mail", "{}")]));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    call(&w.env, "chat.stop", stop.clone()).await.unwrap();
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["steps"][0]["state"]),
        (&json!("stopped"), &json!("stopped"))
    );
    assert_eq!(
        (
            w.posts("/v1/conversations/c-1/abort").len(),
            w.decisions().len()
        ),
        (aborts, 0)
    );
    let last = w.get("c-1").await["turns"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()["answers"][0]
        .clone();
    assert_eq!(
        (&last["state"], &last["steps"][0]["state"]),
        (&json!("stopped"), &json!("stopped"))
    );
    for op in ["chat.review", "chat.deny"] {
        assert_eq!(refused(&w.env, op, stop.clone()).await, "not_found", "{op}");
    }
    // The next message takes its place.
    w.next(saying("ok"));
    let s = w.send(text("c-1")).await;
    assert_eq!(w.over(&s).await["state"], "done");
    // A chat with nothing to stop, and none at all.
    call(&w.env, "chat.stop", stop).await.unwrap();
    assert_eq!(
        refused(&w.env, "chat.stop", json!({"chat": "c-9"})).await,
        "not_found"
    );
}

#[tokio::test]
async fn a_stop_reaches_an_answer_that_hasnt_begun() {
    let w = World::new().await;
    let hold = w.server.hold("/v1/assistants/a-1/model");
    let (says, feed) = feeding();
    w.next(says);
    let sending = w.ask("chat.send", text("c-1"));
    let stopping = async {
        w.server.hears("/v1/assistants/a-1/model", 0).await;
        call(&w.env, "chat.stop", json!({"chat": "c-1"}))
            .await
            .unwrap();
        // Too early: now it begins after all.
        w.store("c-1", json!({"inProgress": true, "status": "success"}));
        hold.notify_one();
        w.server.hears("/v1/conversations/c-1/abort", 1).await;
        drop(feed);
    };
    let (sent, _) = tokio::join!(sending, stopping);
    let s = value(sent)["stream"].as_str().unwrap().to_string();
    assert_eq!(w.over(&s).await["state"], "stopped");
}

#[tokio::test]
async fn a_failed_answer_still_has_its_turn() {
    let w = World::new().await;
    // It fails in the middle; the server stored nothing of it.
    let mut last = closing(MARK);
    last["success"] = json!(false);
    last["execution_error"] = json!("llm_rate_limited");
    last["agent_error"] = json!({"message": MARK});
    let (says_, feed) = feeding();
    w.next(says_);
    let s = w.send(text("c-1")).await;
    w.set(|k| k.chats.get_mut("c-1").unwrap()["history"] = some_turns());
    feed.chunks(&[says("m-1", "Half"), last]);
    drop(feed);
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["error"]["code"]),
        (&json!("error"), &json!("limit"))
    );
    assert!(!end.to_string().contains(MARK), "{end}");
    let answer = json!({"text": "Half", "state": "error"});
    let turn = &end["turn"];
    assert_eq!(
        (&turn["index"], &turn["user"]["text"]),
        (&json!(2), &json!("x"))
    );
    for field in ["text", "state"] {
        assert_eq!(turn["answers"][0][field], answer[field], "{field}");
    }
    // Something that isn't CodeMie answers.
    w.next((
        Answer::pieces([b"{\"thought\": nonsense}".to_vec()]),
        json!({"message": "", "status": "error"}),
    ));
    let s = w.send(text("c-1")).await;
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["error"]["code"]),
        (&json!("error"), &json!("server"))
    );
}

#[tokio::test]
async fn a_lost_connection_is_joined_again() {
    let w = World::new().await;
    let (s, feed) = w.begins().await;
    feed.chunks(&[says("m-1", "One ")]);
    w.hears(&s, |now| now["text"] == "One ").await;
    // The connection ends, the answer doesn't. Whoever joins hears all of it again.
    let more = w.joins(&w.asked_last("c-1"));
    drop(feed);
    more.chunks(&[says("m-1", "One "), says("m-1", "two")]);
    w.hears(&s, |now| now["text"] == "One two").await;
    w.store(
        "c-1",
        json!({"inProgress": false, "message": "One two three"}),
    );
    more.chunks(&[closing("One two three")]);
    drop(more);
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["text"]),
        (&json!("done"), &json!("One two three"))
    );
    assert_eq!(w.messages().len(), 1);
}

#[tokio::test]
async fn an_empty_rejoin_polls_the_chat() {
    let w = World::new().await;
    // Another window of CodeMie sent it, and another process of the server gives the answer.
    w.store("c-1", json!({"inProgress": true, "message": ""}));
    let now = w.get("c-1").await;
    assert_eq!(
        (&now["running"], &now["busy"]),
        (&json!(null), &json!(true))
    );
    let s = call(&w.env, "chat.join", json!({"chat": "c-1"}))
        .await
        .unwrap();
    let s = s["stream"].as_str().unwrap().to_string();
    // Joined once, whoever asks again.
    let again = call(&w.env, "chat.join", json!({"chat": "c-1"}))
        .await
        .unwrap();
    assert_eq!(again, json!({"stream": s}));
    let polls = |w: &World| {
        let seen = w.server.seen();
        seen.iter()
            .filter(|r| r.path() == "/v1/conversations/c-1" && r.asked("per_page").is_some())
            .count()
    };
    let polling = async {
        while polls(&w) < 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    soon(polling).await;
    assert_eq!(
        call(&w.env, "chat.next", from_start(&s)).await.unwrap()["state"],
        "running"
    );
    w.store(
        "c-1",
        json!({"inProgress": false, "message": "Given elsewhere."}),
    );
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["turn"]["answers"][1]["text"]),
        (&json!("done"), &json!("Given elsewhere."))
    );
    // A pause that it came to is the user's, too.
    w.store("c-1", json!({"inProgress": true, "message": ""}));
    let s = call(&w.env, "chat.join", json!({"chat": "c-1"}))
        .await
        .unwrap();
    let step = waiting_step("t-1", "Send Mail", "{}");
    w.store("c-1", json!({"inProgress": false, "thoughts": [step]}));
    let now = w.follow(s["stream"].as_str().unwrap(), &OVER).await;
    assert_eq!(
        (&now["state"], &now["steps"][0]["state"]),
        (&json!("waiting"), &json!("waiting"))
    );
}

#[tokio::test]
async fn another_plugin_cannot_read_a_stream() {
    let w = World::new().await;
    w.env.plugin("other", all(), json!([]));
    let (s, feed) = w.begins().await;
    feed.chunks(&[says("m-1", "secret")]);
    let s_env = &w.env.services;
    let other = |op: &'static str, args: Value| request(s_env, "other", op, args, true);
    let e = other("chat.next", from_start(&s)).await.unwrap_err();
    assert_eq!(e.code, "not_found");
    assert_eq!(value(other("chat.running", json!({})).await), json!([]));
    let now = value(other("chat.get", json!({"chat": "c-1"})).await);
    assert_eq!(
        (&now["running"], &now["busy"]),
        (&json!(null), &json!(true))
    );
    // Nor send in between.
    let e = other("chat.send", text("c-1")).await.unwrap_err();
    assert_eq!(e.code, "busy");
    // It can join the answer, as any window can: that is a stream of its own.
    let more = w.joins(&w.asked_last("c-1"));
    let joined = value(other("chat.join", json!({"chat": "c-1"})).await);
    assert_ne!(joined["stream"], json!(s));
    drop((feed, more));
}

#[tokio::test]
async fn six_streams_at_most() {
    let w = World::new().await;
    w.many_chats(RUNNING + 1);
    let mut feeds = Vec::new();
    for i in 0..RUNNING {
        let (says, feed) = feeding();
        w.next(says);
        feeds.push((w.send(text(&format!("m-{i}"))).await, feed));
    }
    let last = text(&format!("m-{RUNNING}"));
    assert_eq!(refused(&w.env, "chat.send", last.clone()).await, "limit");
    assert_eq!(w.messages().len(), RUNNING);
    // One that ended makes room, and so does one that waits for the user.
    let (s, feed) = feeds.pop().unwrap();
    let id = format!("m-{}", RUNNING - 1);
    let step = waiting_step("t-1", "Send Mail", "{}");
    w.store(&id, json!({"inProgress": false, "thoughts": [step]}));
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    w.follow(&s, &OVER).await;
    w.next(saying("ok"));
    let s = w.send(last).await;
    w.over(&s).await;
}

#[tokio::test]
async fn a_stream_over_its_limit_ends_with_words() {
    let w = World::new().await;
    let (s, feed) = w.begins().await;
    // Nobody reads it, and it is bounded all the same.
    let piece = "x".repeat(1024 * 1024);
    for _ in 0..6 {
        feed.chunks(&[says("m-1", &piece)]);
    }
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["error"]["code"]),
        (&json!("error"), &json!("limit"))
    );
    assert!(
        end["error"]["message"]
            .as_str()
            .unwrap()
            .contains("CodeMie"),
        "{}",
        end["error"]
    );
    assert!(end["text"].as_str().unwrap().len() >= 4 * 1024 * 1024);
    // One object that never ends.
    w.store("c-1", json!({"inProgress": false}));
    let (s, feed) = w.begins().await;
    feed.say("{\"thought\": {\"id\": \"");
    for _ in 0..9 {
        feed.say(piece.as_str());
    }
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["error"]["code"]),
        (&json!("error"), &json!("limit"))
    );
    // The connections are closed.
    closes(&feed).await;
}

#[tokio::test]
async fn an_ended_stream_goes_after_five_minutes() {
    let w = World::new().await;
    w.next(saying("ok"));
    let s = w.send(text("c-1")).await;
    w.over(&s).await;
    assert_eq!(w.kept_streams(), 1);
    tokio::time::pause();
    tokio::time::advance(KEPT - Duration::from_secs(5)).await;
    assert_eq!(
        call(&w.env, "chat.next", from_start(&s)).await.unwrap()["state"],
        "done"
    );
    tokio::time::advance(Duration::from_secs(10)).await;
    // Its memory is free although nobody asked.
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(w.kept_streams(), 0);
    assert_eq!(
        refused(&w.env, "chat.next", from_start(&s)).await,
        "not_found"
    );
}

#[tokio::test]
async fn sign_out_ends_every_stream() {
    let w = World::new().await;
    let (s, feed) = w.begins().await;
    feed.chunks(&[says("m-1", "a")]);
    let known = w.hears(&s, |now| now["text"] != "").await;
    let args =
        json!({"stream": s, "after": known["version"], "epoch": known["epoch"], "length": 1});
    let signing_out = async {
        tokio::time::sleep(Duration::from_millis(20)).await;
        w.env.services.codemie.sign_out().unwrap();
    };
    // Who waits hears it at once.
    let (next, ()) = tokio::join!(call(&w.env, "chat.next", args), signing_out);
    assert_eq!(next.unwrap_err().code, "signed_out");
    assert_eq!(w.kept_streams(), 0);
    assert_eq!(
        refused(&w.env, "chat.next", from_start(&s)).await,
        "signed_out"
    );
    // Another account that signs in gets nothing of it, and the connection is closed.
    w.env
        .services
        .codemie
        .save(account(&w.server, "noor"))
        .unwrap();
    assert_eq!(
        refused(&w.env, "chat.next", from_start(&s)).await,
        "not_found"
    );
    assert_eq!(
        call(&w.env, "chat.running", json!({})).await.unwrap(),
        json!([])
    );
    closes(&feed).await;
}

#[tokio::test]
async fn an_unloaded_plugin_loses_its_streams() {
    let w = World::new().await;
    let (s, feed) = w.begins().await;
    w.env.services.codemie.forget("codemie");
    assert_eq!(w.kept_streams(), 0);
    assert_eq!(
        refused(&w.env, "chat.next", from_start(&s)).await,
        "not_found"
    );
    closes(&feed).await;
    // Unloaded while a message is on its way: nothing is left either.
    w.store("c-1", json!({"inProgress": false}));
    let hold = w.server.hold("/v1/assistants/a-1/model");
    w.next(saying("ok"));
    let sending = w.ask("chat.send", text("c-1"));
    let unloading = async {
        w.server.hears("/v1/assistants/a-1/model", 1).await;
        w.env.services.codemie.forget("codemie");
        hold.notify_one();
    };
    let (sent, ()) = tokio::join!(sending, unloading);
    assert_eq!((sent.unwrap_err().code, w.kept_streams()), ("cancelled", 0));
}

#[tokio::test]
async fn a_pause_that_was_answered_elsewhere_is_over_here() {
    let w = World::new().await;
    w.next(pausing(&[("t-1", "Send Mail", "{}")]));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    let now = w.get("c-1").await;
    assert_eq!((&now["running"], &now["busy"]), (&json!(s), &json!(false)));
    w.store("c-1", json!({"thoughts": [], "message": "Done there."}));
    let now = w.get("c-1").await;
    assert_eq!(
        (&now["running"], &now["busy"]),
        (&json!(null), &json!(false))
    );
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["turn"]["answers"][0]["text"]),
        (&json!("done"), &json!("Done there."))
    );
    // After a restart Connect knows the pause from the stored chat alone.
    w.store(
        "c-1",
        json!({"message": "", "thoughts": [waiting_step("t-2", "Send Mail", "{}")]}),
    );
    w.env
        .services
        .codemie
        .save(account(&w.server, "mira"))
        .unwrap();
    let now = w.get("c-1").await;
    let last = items(&now["turns"]).last().unwrap()["answers"][0].clone();
    assert_eq!(
        (&now["running"], &last["state"]),
        (&json!(null), &json!("waiting"))
    );
    let (token, facts) = asked(w.ask("chat.review", json!({"chat": "c-1"})).await, "tools");
    // Nobody knows any more why it waits, so each pause of it is a question.
    assert_eq!(facts["whole"], false);
    w.next(saying("Sent."));
    let done = value(w.choose(&token, json!({"allow": [0]})).await);
    let end = w.over(done["stream"].as_str().unwrap()).await;
    assert_eq!(
        (&end["text"], &end["turn"]["index"]),
        (&json!("Sent."), &json!(2))
    );
}

#[tokio::test]
async fn a_stop_that_meets_a_pause_ends_it() {
    let w = World::new().await;
    let (s, feed) = w.begins().await;
    // The answer came to a pause, and the server hasn't stored it when the user stops.
    let of = "/v1/conversations/c-1";
    let (before, hold) = (w.server.heard(of), w.server.hold(of));
    let step = waiting_step("t-1", "Send Mail", "{}");
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    w.server.hears(of, before).await;
    call(&w.env, "chat.stop", json!({"chat": "c-1"}))
        .await
        .unwrap();
    w.store(
        "c-1",
        json!({"inProgress": false, "status": "success", "thoughts": [step]}),
    );
    w.server.hold("/nothing/more");
    hold.notify_one();
    let end = w.follow(&s, &OVER).await;
    assert_eq!((&end["state"], w.decisions().len()), (&json!("stopped"), 0));
    assert_eq!(
        refused(&w.env, "chat.review", json!({"chat": "c-1"})).await,
        "not_found"
    );
}

#[tokio::test]
async fn a_silent_server_is_asked_how_it_goes() {
    let w = World::new().await;
    // The connection stays open and says nothing, while the answer goes on and ends.
    let (s, feed) = w.begins().await;
    feed.chunks(&[says("m-1", "So far")]);
    w.hears(&s, |now| now["text"] == "So far").await;
    w.server
        .hears(
            "/v1/conversations/c-1",
            w.server.heard("/v1/conversations/c-1"),
        )
        .await;
    assert_eq!(w.hears(&s, |_| true).await["state"], "running");
    w.store(
        "c-1",
        json!({"inProgress": false, "message": "So far, so good."}),
    );
    let end = w.over(&s).await;
    assert_eq!(
        (&end["state"], &end["turn"]["answers"][0]["text"]),
        (&json!("done"), &json!("So far, so good."))
    );
    assert_eq!(w.messages().len(), 1);
    closes(&feed).await;
    // One that was stopped doesn't keep anybody waiting either.
    let (s, feed) = w.begins().await;
    feed.chunks(&[says("m-1", "Half")]);
    w.hears(&s, |now| now["text"] == "Half").await;
    call(&w.env, "chat.stop", json!({"chat": "c-1"}))
        .await
        .unwrap();
    assert_eq!(w.over(&s).await["state"], "stopped");
    drop(feed);
}

#[tokio::test]
async fn an_old_history_says_nothing_about_a_new_pause() {
    let w = World::new().await;
    let long: Vec<Value> = (0..40)
        .flat_map(|i| [asks(i, "q"), answers(i, "a")])
        .collect();
    w.set(|k| k.chats.insert("c-1".into(), chat("c-1", json!(long))));
    w.get("c-1").await;
    let old = {
        let held = w.env.services.codemie.held();
        held.chats.histories.of("c-1").unwrap().chat
    };
    w.next(pausing(&[("t-1", "Send Mail", "{}")]));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    // The page asks for earlier turns, which come from what was read before the message.
    let c = &w.env.services.codemie;
    let began = tokio::time::Instant::now() - Duration::from_secs(60);
    super::super::streams::agree(c, &old, c.generation(), began).await;
    let args = json!({"chat": "c-1", "before": 10});
    let got = call(&w.env, "chat.get", args).await.unwrap();
    assert_eq!(got["running"], json!(s));
    assert_eq!(w.hears(&s, |_| true).await["state"], "waiting");
}

#[tokio::test]
async fn a_stop_during_a_decision_ends_what_it_begins() {
    let w = World::new().await;
    w.next(pausing(&[("t-1", "Send Mail", "{}")]));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    let resume = "/v1/assistants/a-1/model/tool-call/resume";
    let hold = w.server.hold(resume);
    let (says, feed) = feeding();
    w.next(says);
    let denying = w.ask("chat.deny", json!({"chat": "c-1"}));
    let stopping = async {
        w.server.hears(resume, 0).await;
        // Nobody else decides or sends there meanwhile.
        for op in ["chat.deny", "chat.review", "chat.remove"] {
            assert_eq!(
                refused(&w.env, op, json!({"chat": "c-1"})).await,
                "busy",
                "{op}"
            );
        }
        assert_eq!(refused(&w.env, "chat.send", text("c-1")).await, "busy");
        let done = call(&w.env, "chat.stop", json!({"chat": "c-1"})).await;
        assert_eq!(done.unwrap(), json!(null));
        w.store("c-1", json!({"inProgress": true, "status": "success"}));
        hold.notify_one();
        w.server.hears("/v1/conversations/c-1/abort", 1).await;
        drop(feed);
    };
    let (denied, ()) = tokio::join!(denying, stopping);
    assert_eq!(value(denied), json!({"stream": s}));
    assert_eq!(w.over(&s).await["state"], "stopped");
    assert_eq!(w.decisions().len(), 1);
}

#[tokio::test]
async fn a_pause_that_only_the_stored_chat_shows_is_a_pause() {
    let w = World::new().await;
    // The answer closes as if it were done, and says nothing of the call that waits.
    let (closes, _) = saying("");
    let step = waiting_step("t-1", "Send Mail", "{}");
    w.next((closes, json!({"message": "", "thoughts": [step]})));
    let s = w.send(text("c-1")).await;
    let now = w.follow(&s, &OVER).await;
    assert_eq!(
        (&now["state"], &now["steps"][0]["id"]),
        (&json!("waiting"), &json!("t-1"))
    );
}

#[tokio::test]
async fn ended_streams_are_bounded_together() {
    let w = World::new().await;
    let mut first = None;
    for _ in 0..34 {
        w.next(saying("ok"));
        let s = w.send(text("c-1")).await;
        w.over(&s).await;
        first.get_or_insert(s);
    }
    assert_eq!(w.kept_streams(), 32);
    // The oldest went.
    assert_eq!(
        refused(&w.env, "chat.next", from_start(&first.unwrap())).await,
        "not_found"
    );
}

#[tokio::test]
async fn long_ended_streams_are_bounded_by_their_size() {
    let w = World::new().await;
    w.many_chats(4);
    let long = "x".repeat(3 * 1024 * 1024);
    let mut all = Vec::new();
    for i in 0..4 {
        w.next(saying(&long));
        let s = w.send(text(&format!("m-{i}"))).await;
        assert_eq!(w.over(&s).await["state"], "done");
        all.push(s);
    }
    // Each is its text and the turn it became. The oldest went, the last one is there.
    let kept = w.kept_streams();
    assert!((1..4).contains(&kept), "{kept}");
    let (first, last) = (from_start(&all[0]), from_start(&all[3]));
    assert_eq!(refused(&w.env, "chat.next", first).await, "not_found");
    call(&w.env, "chat.next", last).await.unwrap();
}

#[tokio::test]
async fn an_old_stop_doesnt_end_what_was_allowed_later() {
    let w = World::new().await;
    w.next(pausing(&[("t-1", "Create Issue", "{}")]));
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    // What is left of a stop that was for another answer in this chat.
    let waiting = {
        let held = w.env.services.codemie.held();
        held.chats.streams.going_in("c-1")
    };
    for s in &waiting {
        s.stop();
    }
    w.next(saying("All done."));
    assert_eq!(w.allow_all(false).await, s);
    assert_eq!(w.over(&s).await["state"], "done");
    assert!(w.posts("/v1/conversations/c-1/abort").is_empty());
}

#[tokio::test]
async fn an_answer_nobody_can_read_is_done_only_when_that_was_said() {
    for (success, state) in [(json!(true), "done"), (json!(null), "error")] {
        let w = World::new().await;
        let (s, feed) = w.begins().await;
        w.set(|k| k.chats.remove("c-1"));
        let mut last = closing("Fine.");
        last["success"] = success;
        feed.chunks(&[last]);
        drop(feed);
        let end = w.over(&s).await;
        assert_eq!(
            (&end["state"], &end["text"]),
            (&json!(state), &json!("Fine."))
        );
        assert_eq!(end["turn"]["answers"][0]["state"], state);
    }
}

/// Who reads a long answer holds up those who want this one, and not all other calls.
#[tokio::test]
async fn an_answer_that_is_read_holds_up_nobody_else() {
    use std::sync::mpsc::channel;
    let w = World::new().await;
    let (_, _feed) = w.begins().await;
    let c = &w.env.services.codemie;
    let stream = c.held().chats.streams.going("codemie", "c-1").unwrap();
    let ((reads, is_read), (end, may_end)) = (channel(), channel::<()>());
    let own = stream.clone();
    let reading = std::thread::spawn(move || {
        own.look(|_| {
            reads.send(()).unwrap();
            let _ = may_end.recv();
        })
    });
    is_read.recv().unwrap();
    let own = stream.clone();
    let waiting = std::thread::spawn(move || own.wait());
    std::thread::sleep(Duration::from_millis(50));
    let (done, is_done) = channel();
    let services = w.env.services.clone();
    let ending = std::thread::spawn(move || {
        let mut held = services.codemie.held();
        stream.since();
        held.chats.streams.end_plugin("codemie");
        let _ = done.send(());
    });
    let is_free = is_done.recv_timeout(Duration::from_secs(2)).is_ok();
    drop(end);
    for one in [reading, ending] {
        one.join().unwrap();
    }
    waiting.join().unwrap();
    assert!(is_free);
}

/// Nor does who wants to know why one failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_answer_that_failed_holds_up_nobody_else() {
    use std::sync::mpsc::channel;
    let w = World::new().await;
    let failed = json!({"execution_error": "budget_exceeded", "last": true, "success": false});
    let stored = json!({"status": "error", "message": ""});
    w.next((Answer::pieces([joined(&[failed])]), stored));
    let s = w.send(text("c-1")).await;
    soon(w.over(&s)).await;
    let c = &w.env.services.codemie;
    let stream = c.held().chats.streams.failed("codemie", "c-1").remove(0);
    let here = tokio::runtime::Handle::current();
    std::thread::scope(|all| {
        let ((reads, is_read), (end, may_end)) = (channel(), channel::<()>());
        all.spawn(move || {
            stream.look(|_| {
                reads.send(()).unwrap();
                let _ = may_end.recv();
            })
        });
        is_read.recv().unwrap();
        let asks = all.spawn(|| here.block_on(w.get("c-1")));
        std::thread::sleep(Duration::from_millis(300));
        let (done, is_done) = channel();
        all.spawn(move || {
            drop(c.held());
            let _ = done.send(());
        });
        let is_free = is_done.recv_timeout(Duration::from_secs(2)).is_ok();
        let still_asks = !asks.is_finished();
        drop(end);
        let turns = asks.join().unwrap()["turns"].clone();
        let last = items(&turns).last().unwrap();
        assert_eq!(last["answers"][0]["error"]["code"], "limit");
        assert!(still_asks && is_free);
    });
}
