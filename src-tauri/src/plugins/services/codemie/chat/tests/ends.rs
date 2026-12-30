//! Answers that don't end as they should: a stop that isn't heard, a limit, a body that is no
//! answer, a pause that was decided on elsewhere; and what the reading of a chat costs.
use super::super::{streams::Stream, Histories};
use super::*;
use std::time::Duration;

fn text() -> Value {
    json!({"chat": "c-1", "assistant": "a-1", "text": "x"})
}

fn it() -> Value {
    json!({"chat": "c-1"})
}

const CALL: [(&str, &str, &str); 1] = [("t-1", "Send Mail", "{}")];

/// One word after the other, as long as somebody listens.
async fn talks(feed: &Feed) {
    while feed.is_heard() {
        feed.chunks(&[says("m-1", "x ")]);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

impl World {
    /// A message whose answer the test gives.
    async fn opens(&self) -> (String, Feed) {
        let (says, feed) = feeding();
        self.next(says);
        (self.send(text()).await, feed)
    }

    /// A message whose answer waits for the user.
    async fn pauses(&self) -> String {
        self.next(pausing(&CALL));
        let s = self.send(text()).await;
        soon(self.follow(&s, &["waiting"])).await;
        s
    }

    /// How often the chat was read: with its whole history, and just its end.
    fn reads(&self) -> (usize, usize) {
        let seen = self.server.seen();
        let of = seen
            .iter()
            .filter(|r| r.path() == "/v1/conversations/c-1" && r.method == "GET");
        let (ends, whole): (Vec<_>, Vec<_>) = of.partition(|r| r.asked("per_page").is_some());
        (whole.len(), ends.len())
    }

    fn aborts(&self) -> usize {
        self.posts("/v1/conversations/c-1/abort").len()
    }
}

// ------------------------------------------------------------------ stopping

#[tokio::test]
async fn a_stop_ends_an_answer_whose_words_keep_coming() {
    // A server of several processes says yes to a stop that doesn't reach the one that answers.
    for reached in [true, false] {
        let w = World::new().await;
        let (s, feed) = w.opens().await;
        feed.chunks(&[says("m-1", "a ")]);
        w.hears(&s, |now| now["text"] != "").await;
        call(&w.env, "chat.stop", it()).await.unwrap();
        if !reached {
            w.store("c-1", json!({"inProgress": true, "status": "success"}));
        }
        let ((), end) = tokio::join!(soon(talks(&feed)), soon(w.over(&s)));
        if reached {
            assert_eq!(
                (&end["state"], &end["error"]),
                (&json!("stopped"), &json!(null))
            );
            continue;
        }
        // It goes on there, and that is what the page hears.
        assert_eq!(
            (&end["state"], &end["error"]["code"]),
            (&json!("error"), &json!("server"))
        );
        let why = end["error"]["message"].as_str().unwrap();
        assert!(why.contains("stop"), "{why}");
        assert_eq!(w.get("c-1").await["busy"], true);
    }
}

#[tokio::test]
async fn a_stop_waits_behind_no_other_call() {
    let w = World::new().await;
    let (s, _feed) = w.opens().await;
    // As many slow reads as may run at once.
    let _never = w.server.hold("/v1/slow");
    let slow = || {
        let call = api::Call::new(Method::GET, &["v1", "slow"]);
        w.env.services.codemie.json(call)
    };
    let stopping = async {
        w.server.hears("/v1/slow", PLACES - 1).await;
        call(&w.env, "chat.stop", it()).await.unwrap();
        assert_eq!(w.aborts(), 1);
    };
    tokio::select! {
        _ = join_all((0..PLACES).map(|_| slow())) => panic!("nobody answers these"),
        () = soon(stopping) => {}
    }
    assert_eq!(soon(w.over(&s)).await["state"], "stopped");
}

#[tokio::test]
async fn a_stop_that_failed_isnt_said_to_have_worked() {
    for fails in [false, true] {
        let w = World::new().await;
        let model = "/v1/assistants/a-1/model";
        let hold = w.server.hold(model);
        let (says, feed) = feeding();
        w.next(says);
        let stopping = async {
            w.server.hears(model, 0).await;
            // Too early: there was nothing to stop yet, so it is asked once more.
            call(&w.env, "chat.stop", it()).await.unwrap();
            let broken: &[&str] = if fails {
                &["/abort", "/c-1"]
            } else {
                &["/c-1"]
            };
            w.set(|k| k.broken = broken.to_vec());
            hold.notify_one();
            w.server.hears("/v1/conversations/c-1/abort", 1).await;
            drop(feed);
        };
        let (sent, ()) = tokio::join!(w.ask("chat.send", text()), stopping);
        let end = soon(w.over(value(sent)["stream"].as_str().unwrap())).await;
        let state = if fails { "error" } else { "stopped" };
        assert_eq!(end["state"], state, "{end}");
    }
}

#[tokio::test]
async fn an_answer_goes_on_after_a_stop_that_failed() {
    let w = World::new().await;
    let (s, feed) = w.opens().await;
    feed.chunks(&[says("m-1", "a ")]);
    w.hears(&s, |now| now["text"] == "a ").await;
    w.set(|k| k.broken = vec!["/abort"]);
    assert_eq!(refused(&w.env, "chat.stop", it()).await, "server");
    // Longer than an answer has that was stopped.
    let whole = w.reads().0;
    tokio::time::sleep(Duration::from_millis(600)).await;
    feed.chunks(&[says("m-1", "b")]);
    let now = soon(w.hears(&s, |now| now["text"] == "a b")).await;
    assert_eq!(now["state"], "running");
    let joined = w.server.heard("/v1/conversations/c-1/stream");
    assert_eq!((w.reads().0, joined), (whole, 0));
}

#[tokio::test]
async fn a_later_stop_counts_as_much_as_the_first() {
    // The first one failed, the second one was heard; and the other way round.
    for first in [false, true] {
        let w = World::new().await;
        let model = "/v1/assistants/a-1/model";
        let hold = w.server.hold(model);
        let (says, feed) = feeding();
        w.next(says);
        let stopping = async {
            w.server.hears(model, 0).await;
            call(&w.env, "chat.stop", it()).await.unwrap();
            // What is asked once more, when there is something to stop.
            w.set(|k| k.broken = if first { vec![] } else { vec!["/abort"] });
            hold.notify_one();
            w.server.hears("/v1/conversations/c-1/abort", 1).await;
        };
        let (sent, ()) = tokio::join!(w.ask("chat.send", text()), stopping);
        let s = value(sent)["stream"].as_str().unwrap().to_string();
        tokio::time::sleep(Duration::from_millis(50)).await;
        if first {
            w.set(|k| k.broken = vec!["/abort", "/c-1"]);
            assert_eq!(refused(&w.env, "chat.stop", it()).await, "server");
        } else {
            w.set(|k| k.broken = vec!["/c-1"]);
            call(&w.env, "chat.stop", it()).await.unwrap();
        }
        drop(feed);
        let end = soon(w.over(&s)).await;
        assert_eq!(end["state"], "stopped", "{first} {end}");
    }
}

#[tokio::test]
async fn a_stop_that_failed_takes_back_itself_only() {
    // Two at once, and the first one hears of its end last.
    for first_fails in [true, false] {
        let w = World::new().await;
        let (s, feed) = w.opens().await;
        feed.chunks(&[says("m-1", "a ")]);
        w.hears(&s, |now| now["text"] == "a ").await;
        let fails = |fails: bool| {
            let broken: &[&str] = if fails {
                &["/abort", "/c-1"]
            } else {
                &["/c-1"]
            };
            w.set(|k| k.broken = broken.to_vec());
        };
        let abort = "/v1/conversations/c-1/abort";
        let hold = w.server.hold(abort);
        fails(first_fails);
        let second = async {
            w.server.hears(abort, 0).await;
            drop(w.server.hold("nothing"));
            fails(!first_fails);
            let done = w.ask("chat.stop", it()).await;
            hold.notify_one();
            done.is_ok()
        };
        let (first, second) = tokio::join!(w.ask("chat.stop", it()), second);
        assert_eq!((first.is_ok(), second), (!first_fails, first_fails));
        drop(feed);
        assert_eq!(soon(w.over(&s)).await["state"], "stopped");
    }
}

#[tokio::test]
async fn a_stop_just_before_a_decision_ends_the_pause() {
    // Also when it would have been asked about once more, since its tools don't wait any more; or
    // when what is read last before it can't be read. A no needs to know nothing of the tools.
    let (chat, tools) = ("/v1/conversations/c-1", "/v1/assistants/id/a-1");
    for (deny, of, then) in [
        (false, tools, "goes"),
        (false, tools, "asks"),
        (false, tools, "fails"),
        (true, chat, "goes"),
        (true, chat, "fails"),
    ] {
        let w = World::new().await;
        let s = w.pauses().await;
        let token = match deny {
            true => None,
            false => Some(asked(w.ask("chat.review", it()).await, "tools").0),
        };
        match then {
            "asks" => w.assistant("a-1", "Release Writer", locked("auto_approve")),
            "fails" => w.set(|k| k.broken = vec![of]),
            _ => {}
        }
        let (before, hold) = (w.server.heard(of), w.server.hold(of));
        let deciding = async {
            match &token {
                Some(token) => w.choose(token, json!({"allow": [0]})).await,
                None => w.ask("chat.deny", it()).await,
            }
        };
        let stopping = async {
            w.server.hears(of, before).await;
            call(&w.env, "chat.stop", it()).await.unwrap();
            hold.notify_one();
        };
        let (decided, ()) = soon(async { tokio::join!(deciding, stopping) }).await;
        assert_eq!(decided.unwrap_err().code, "cancelled", "{then}");
        assert_eq!(w.decisions().len(), 0);
        drop(w.server.hold("nothing"));
        w.set(|k| k.broken.clear());
        // It isn't as before: the user stopped it.
        assert_eq!(soon(w.over(&s)).await["state"], "stopped");
        assert_eq!(refused(&w.env, "chat.review", it()).await, "not_found");
        let last = items(&w.get("c-1").await["turns"]).last().unwrap().clone();
        assert_eq!(last["answers"][0]["state"], "stopped");
        // So the next message goes.
        w.assistant("a-1", "Release Writer", json!({}));
        w.next(saying("ok"));
        let s = w.send(text()).await;
        soon(w.over(&s)).await;
    }
}

#[tokio::test]
async fn a_stop_ends_what_was_decided_on_elsewhere() {
    let w = World::new().await;
    // Allowed in CodeMie's own window, and the answer goes on there.
    let s = w.pauses().await;
    w.store(
        "c-1",
        json!({"inProgress": true, "status": "success", "thoughts": []}),
    );
    call(&w.env, "chat.stop", it()).await.unwrap();
    assert_eq!(w.aborts(), 1);
    assert_eq!(soon(w.over(&s)).await["state"], "stopped");
    // It ended there already.
    let s = w.pauses().await;
    w.store("c-1", json!({"thoughts": [], "message": "Done there."}));
    call(&w.env, "chat.stop", it()).await.unwrap();
    let end = soon(w.over(&s)).await;
    let answer = &end["turn"]["answers"][0];
    assert_eq!(
        (&end["state"], &answer["text"]),
        (&json!("done"), &json!("Done there."))
    );
    // The server never stored the pause.
    let (s, feed) = w.opens().await;
    feed.chunks(&[json!({"thought": waiting_step("t-1", "Send Mail", "{}"), "last": true})]);
    drop(feed);
    soon(w.follow(&s, &["waiting"])).await;
    call(&w.env, "chat.stop", it()).await.unwrap();
    assert_eq!(soon(w.over(&s)).await["state"], "stopped");
}

// ------------------------------------------------------------------ what can't be followed

#[tokio::test]
async fn a_body_that_stops_making_sense_is_over_there() {
    let w = World::new().await;
    let (s, feed) = w.opens().await;
    let again = w.joins(&w.asked_last("c-1"));
    let mut piece = joined(&[says("m-1", "Half")]);
    piece.extend(b"<html>");
    again.say(piece.clone());
    feed.say(piece);
    // What came before counts, and the stored chat says how it goes.
    let now = soon(w.hears(&s, |now| now["text"] == "Half")).await;
    assert_eq!(now["state"], "running");
    tokio::time::sleep(Duration::from_millis(200)).await;
    w.store(
        "c-1",
        json!({"inProgress": false, "message": "Half, and the rest."}),
    );
    let end = soon(w.over(&s)).await;
    let answer = &end["turn"]["answers"][0];
    assert_eq!(
        (&end["state"], &answer["text"]),
        (&json!("done"), &json!("Half, and the rest."))
    );
    // Whoever joins hears the same: once is enough.
    assert_eq!(w.server.heard("/v1/conversations/c-1/stream"), 1);
}

#[tokio::test]
async fn an_answer_over_a_limit_isnt_followed_again() {
    let w = World::new().await;
    w.env.plugin("other", all(), json!([]));
    let (s, feed) = w.opens().await;
    let piece = "x".repeat(1024 * 1024);
    for _ in 0..5 {
        feed.chunks(&[says("m-1", &piece)]);
    }
    assert_eq!(soon(w.over(&s)).await["error"]["code"], "limit");
    // The server goes on with it, for a page that reads the chat again and asks to join.
    let now = w.get("c-1").await;
    assert_eq!(
        (&now["running"], &now["busy"]),
        (&json!(null), &json!(false))
    );
    let last = items(&now["turns"]).last().unwrap();
    assert_eq!(last["answers"][0]["state"], "error");
    let e = call(&w.env, "chat.join", it()).await.unwrap_err();
    assert_eq!(e.code, "limit");
    assert!(e.message.contains("CodeMie"), "{}", e.message);
    // In the same words wherever it is said.
    let why = json!({"code": "limit", "message": e.message});
    assert_eq!(last["answers"][0]["error"], why);
    let end = w.over(&s).await;
    let kept = &end["turn"]["answers"][0]["error"];
    assert_eq!((&end["error"], kept), (&why, &why));
    assert_eq!(w.server.heard("/v1/conversations/c-1/stream"), 0);
    // It is on its way all the same: nothing is sent in between, and it can be stopped.
    assert_eq!(refused(&w.env, "chat.send", text()).await, "busy");
    call(&w.env, "chat.stop", it()).await.unwrap();
    assert_eq!(w.aborts(), 1);
    // That was about this answer, not about the next one there.
    w.set(|k| {
        let history = &mut k.chats.get_mut("c-1").unwrap()["history"];
        let mut next = answers(2, "");
        next["inProgress"] = json!(true);
        history.as_array_mut().unwrap().extend([asks(2, "x"), next]);
    });
    assert_eq!(w.get("c-1").await["busy"], true);
    call(&w.env, "chat.join", it()).await.unwrap();
}

#[tokio::test]
async fn an_answer_that_was_given_up_leaves_no_text_behind() {
    let w = World::new().await;
    let (s, feed) = w.opens().await;
    let question = {
        let held = w.env.services.codemie.held();
        let own = held.chats.streams.going_in("c-1").remove(0);
        Arc::downgrade(&own.about.turn.user.text)
    };
    for _ in 0..5 {
        feed.chunks(&[says("m-1", &"x".repeat(1024 * 1024))]);
    }
    assert_eq!(soon(w.over(&s)).await["error"]["code"], "limit");
    w.env.services.codemie.held().chats.streams.end_one(&s);
    // The answer is still known, by less than the question was.
    let last = items(&w.get("c-1").await["turns"]).last().unwrap().clone();
    assert_eq!(last["answers"][0]["error"]["code"], "limit");
    assert!(question.upgrade().is_none());
}

#[tokio::test]
async fn an_answer_says_why_it_failed_while_that_is_known() {
    let w = World::new().await;
    // One from before: the server doesn't keep why.
    w.store("c-1", json!({"status": "error", "message": ""}));
    let answer = async |turn: usize| {
        let now = w.get("c-1").await;
        let mut turns = items(&now["turns"]);
        let turn = turns.find(|t| t["index"] == turn).unwrap();
        let last = items(&turn["answers"]).last().unwrap().clone();
        (last["state"].clone(), last["error"].clone())
    };
    assert_eq!(answer(0).await, (json!("error"), json!(null)));
    // All others say that there is nothing to say.
    let now = w.get("c-1").await;
    assert!(now["turns"][1]["answers"][0].get("error") == Some(&json!(null)));
    let failed = json!({"execution_error": "budget_exceeded", "last": true, "success": false});
    let stored = json!({"status": "error", "message": ""});
    w.next((Answer::pieces([joined(&[failed])]), stored));
    let s = w.send(text()).await;
    let end = soon(w.over(&s)).await;
    let why = end["error"].clone();
    assert_eq!(why["code"], "limit");
    assert_eq!(end["turn"]["answers"][0]["error"], why);
    assert_eq!(answer(2).await, (json!("error"), why.clone()));
    // Also when it isn't the last one any more.
    w.next(saying("ok"));
    let next = w.send(text()).await;
    soon(w.over(&next)).await;
    assert_eq!(answer(2).await, (json!("error"), why));
    assert_eq!(answer(3).await, (json!("done"), json!(null)));
    // Nobody remembers it for longer than the stream.
    w.env.services.codemie.held().chats.streams.end_one(&s);
    assert_eq!(answer(2).await, (json!("error"), json!(null)));
}

#[tokio::test]
async fn an_old_answer_that_never_ended_blocks_nothing() {
    let w = World::new().await;
    // The server was restarted in the middle of it, and the user went on.
    w.set(|k| k.chats.get_mut("c-1").unwrap()["history"][1]["inProgress"] = json!(true));
    let now = w.get("c-1").await;
    assert_eq!(
        (&now["running"], &now["busy"]),
        (&json!(null), &json!(false))
    );
    assert_eq!(now["turns"][0]["answers"][0]["state"], "stopped");
    w.next(saying("ok"));
    let s = w.send(text()).await;
    assert_eq!(soon(w.over(&s)).await["state"], "done");
    asked(w.ask("chat.clear", it()).await, "chat_clear");
}

// ------------------------------------------------------------------ what a chat says

#[tokio::test]
async fn a_new_turn_has_its_number_in_a_chat_without_numbers() {
    let w = World::new().await;
    w.set(|k| {
        let history = k.chats.get_mut("c-1").unwrap()["history"]
            .as_array_mut()
            .unwrap();
        *history = vec![
            asks(0, "one"),
            answers(0, "first"),
            asks(1, "two"),
            answers(1, "other"),
        ];
        history
            .iter_mut()
            .for_each(|e| drop(e.as_object_mut().unwrap().remove("historyIndex")));
    });
    w.next(saying("third"));
    let s = w.send(text()).await;
    let end = soon(w.over(&s)).await;
    assert_eq!(
        (&end["state"], &end["turn"]["index"]),
        (&json!("done"), &json!(2))
    );
    assert_eq!(w.messages()[0]["history_index"], 2);
    let now = w.get("c-1").await;
    let texts: Vec<_> = items(&now["turns"])
        .map(|t| t["answers"][0]["text"].clone())
        .collect();
    assert_eq!(texts, ["first", "other", "third"]);
}

#[tokio::test]
async fn an_answer_that_is_stored_late_costs_one_whole_reading() {
    let w = World::new().await;
    let (s, feed) = w.opens().await;
    let (whole, ends) = w.reads();
    feed.chunks(&[closing("ok")]);
    drop(feed);
    let looks = async {
        while w.reads().1 < ends + 3 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    soon(looks).await;
    assert_eq!(w.reads().0, whole);
    w.store("c-1", json!({"inProgress": false, "message": "ok"}));
    assert_eq!(soon(w.over(&s)).await["state"], "done");
    assert_eq!(w.reads().0, whole + 1);
}

#[tokio::test]
async fn a_chat_that_never_fits_is_read_a_few_times() {
    let w = World::new().await;
    let (s, feed) = w.opens().await;
    // Decided on in CodeMie's window, where another message waits by now.
    w.store(
        "c-1",
        json!({"inProgress": false, "message": "Done there."}),
    );
    w.set(|k| {
        let mut other = answers(9, "");
        other["thoughts"] = json!([waiting_step("t-9", "Send Mail", "{}")]);
        let history = &mut k.chats.get_mut("c-1").unwrap()["history"];
        history
            .as_array_mut()
            .unwrap()
            .extend([asks(9, "y"), other]);
    });
    let before = w.reads().0;
    let step = waiting_step("t-1", "Send Mail", "{}");
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    let end = soon(w.over(&s)).await;
    assert_eq!(end["turn"]["answers"][0]["text"], "Done there.");
    let whole = w.reads().0 - before;
    assert!(whole <= 4, "{whole}");
}

#[tokio::test]
async fn a_chat_is_shown_while_its_policies_arent_known() {
    let w = World::new().await;
    for (id, name) in [("a-2", "Courier"), ("a-3", "Archivist")] {
        w.assistant(id, name, json!({}));
    }
    w.set(|k| {
        k.chats.get_mut("c-1").unwrap()["assistant_ids"] = json!(["a-1", "a-2", "a-3"]);
    });
    let policies = |now: &Value| -> Vec<Value> {
        let all = items(&now["assistants"]);
        all.map(|a| json!([a["policy"], a["policyLocked"]]))
            .collect()
    };
    let now = w.get("c-1").await;
    assert_eq!(policies(&now), vec![json!(["smart", false]); 3]);
    // What they share is read once.
    let seen = w.server.seen();
    let heard = |path: &str| seen.iter().filter(|r| r.path() == path).count();
    assert_eq!((heard("/v1/config"), heard("/v1/llm_models")), (1, 1));
    // One of them says nothing.
    let _hold = w.server.hold("/v1/assistants/id/a-2");
    let now = soon(w.get("c-1")).await;
    let smart = json!(["smart", false]);
    assert_eq!(
        policies(&now),
        // Nobody knows, which isn't what its author wants.
        [smart.clone(), json!([null, false]), smart]
    );
}

#[tokio::test]
async fn an_older_reading_never_replaces_a_newer_one() {
    let read = |name: &str| {
        let v = json!({"conversation_name": name, "history": []});
        Arc::new(Chat::of("c-1", &v).unwrap())
    };
    let first = tokio::time::Instant::now() - Duration::from_secs(1);
    let then = |s: u64| first + Duration::from_millis(s);
    let mut kept = Histories::default();
    let name = |kept: &Histories| kept.of("c-1").and_then(|h| h.chat.name.clone());
    kept.keep(&read("new"), then(2));
    kept.keep(&read("old"), then(1));
    assert_eq!(name(&kept).as_deref(), Some("new"));
    kept.keep(&read("newer"), then(3));
    assert_eq!(name(&kept).as_deref(), Some("newer"));
    // Nor does one that began before the chat was changed.
    kept.forget("c-1");
    kept.keep(&read("before"), then(3));
    assert_eq!(name(&kept), None);
    kept.keep(&read("after"), tokio::time::Instant::now());
    assert_eq!(name(&kept).as_deref(), Some("after"));
}

#[tokio::test]
async fn what_an_old_reading_doesnt_have_is_read_again() {
    let w = World::new().await;
    w.get("c-1").await;
    // A turn that came in CodeMie's own window since.
    let step = json!({"id": "t-7", "author_name": "Search", "author_type": "Tool",
        "input_text": "tide", "message": "low at noon", "in_progress": false});
    w.set(|k| {
        let mut answer = answers(2, "Low at noon.");
        answer["thoughts"] = json!([step]);
        let history = &mut k.chats.get_mut("c-1").unwrap()["history"];
        history
            .as_array_mut()
            .unwrap()
            .extend([asks(2, "Tide?"), answer]);
    });
    let one = json!({"chat": "c-1", "turn": 2, "answer": 0, "step": "t-7"});
    let whole = json!({"input": "tide", "output": "low at noon"});
    assert_eq!(call(&w.env, "chat.step", one.clone()).await.unwrap(), whole);
    w.set(|k| {
        let history = &mut k.chats.get_mut("c-1").unwrap()["history"];
        history
            .as_array_mut()
            .unwrap()
            .extend([asks(3, "And?"), answers(3, "High at six.")]);
    });
    w.get("c-1").await;
    let rating = json!({"chat": "c-1", "turn": 3, "answer": 0, "mark": "up"});
    call(&w.env, "chat.rate", rating).await.unwrap();
    assert_eq!(w.posts("/v1/feedback")[0]["messageIndex"], 9);
    // What isn't there at all costs one more reading, and no more.
    let before = w.reads().0;
    let none = json!({"chat": "c-1", "turn": 9, "answer": 0, "step": "t-7"});
    call(&w.env, "chat.step", one).await.unwrap();
    assert_eq!(refused(&w.env, "chat.step", none).await, "not_found");
    assert!(w.reads().0 <= before + 2, "{} {before}", w.reads().0);
}

// ------------------------------------------------------------------ who listens

#[tokio::test]
async fn two_who_listen_hear_the_same() {
    let w = World::new().await;
    let (s, feed) = w.opens().await;
    feed.chunks(&[says("m-1", "a")]);
    let now = w.hears(&s, |now| now["text"] == "a").await;
    let args = json!({"stream": s, "after": now["version"], "epoch": now["epoch"], "length": 1});
    let saying = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        feed.chunks(&[says("m-1", "b")]);
    };
    let one = call(&w.env, "chat.next", args.clone());
    let two = call(&w.env, "chat.next", args);
    let (one, two, ()) = soon(async { tokio::join!(one, two, saying) }).await;
    assert_eq!(one.as_ref().unwrap()["text"], "b");
    assert_eq!(one.unwrap(), two.unwrap());
}

#[tokio::test]
async fn a_long_look_at_one_answer_doesnt_hold_up_the_others() {
    let w = World::new().await;
    let (s, feed) = w.opens().await;
    feed.chunks(&[says("m-1", "a")]);
    w.hears(&s, |now| now["text"] == "a").await;
    let busy = w.env.services.codemie.held().chats.streams.going_in("c-1");
    let (looks, looked) = std::sync::mpsc::channel();
    let looking = std::thread::spawn(move || {
        busy[0].look(|_| {
            looks.send(()).unwrap();
            std::thread::sleep(Duration::from_secs(3));
        });
    });
    looked.recv().unwrap();
    let began = std::time::Instant::now();
    call(&w.env, "chat.running", json!({})).await.unwrap();
    call(&w.env, "chat.list", json!({})).await.unwrap();
    let other = json!({"stream": "no-such", "after": 0, "epoch": 0, "length": 0});
    assert_eq!(refused(&w.env, "chat.next", other).await, "not_found");
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "{:?}",
        began.elapsed()
    );
    looking.join().unwrap();
}

#[tokio::test]
async fn the_end_of_a_long_answer_doesnt_hold_up_the_others() {
    let w = World::new().await;
    let (s, feed) = w.opens().await;
    feed.chunks(&[says("m-1", &"x".repeat(1024 * 1024))]);
    let step = waiting_step("t-1", "Send Mail", "{}");
    w.store("c-1", json!({"inProgress": false, "thoughts": [step]}));
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    soon(w.follow(&s, &["waiting"])).await;
    // Somebody looks at it for a while, and it is stopped then.
    let own = w.env.services.codemie.held().chats.streams.going_in("c-1");
    let (looks, looked) = std::sync::mpsc::channel();
    let looking = std::thread::spawn(move || {
        own[0].look(|_| {
            looks.send(()).unwrap();
            std::thread::sleep(Duration::from_secs(2));
        });
    });
    looked.recv().unwrap();
    let longest = async {
        let (began, mut last, mut longest) = (Instant::now(), Instant::now(), Duration::ZERO);
        while began.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(5)).await;
            longest = longest.max(last.elapsed());
            last = Instant::now();
        }
        longest
    };
    let (stopped, longest) = tokio::join!(call(&w.env, "chat.stop", it()), longest);
    stopped.unwrap();
    assert!(longest < Duration::from_secs(1), "{longest:?}");
    assert_eq!(soon(w.over(&s)).await["state"], "stopped");
    looking.join().unwrap();
}

#[tokio::test]
async fn an_answer_that_goes_on_after_a_pause_can_be_joined_again() {
    let w = World::new().await;
    let s = w.pauses().await;
    let (says_, feed) = feeding();
    w.next(says_);
    assert_eq!(w.allow_all(false).await, s);
    let mut done = waiting_step("t-1", "Send Mail", "{}");
    done["interrupted"] = json!(false);
    done["message"] = json!("Sent.");
    feed.chunks(&[json!({"thought": done}), says("m-2", "One ")]);
    w.hears(&s, |now| now["text"] == "One ").await;
    let more = w.joins(&w.asked_last("c-1"));
    drop(feed);
    more.chunks(&[
        json!({"thought": done}),
        says("m-2", "One "),
        says("m-2", "two"),
    ]);
    let now = soon(w.hears(&s, |now| now["text"] == "One two")).await;
    assert_eq!(items(&now["steps"]).count(), 1, "{now}");
    let step = &now["steps"][0];
    assert_eq!(
        (&step["state"], &step["output"]),
        (&json!("done"), &json!("Sent."))
    );
    w.store(
        "c-1",
        json!({"inProgress": false, "thoughts": [done], "message": "One two"}),
    );
    more.chunks(&[closing("One two")]);
    drop(more);
    let end = soon(w.over(&s)).await;
    assert_eq!(
        (&end["state"], &end["text"]),
        (&json!("done"), &json!("One two"))
    );
    assert_eq!((w.messages().len(), w.decisions().len()), (1, 1));
}

#[tokio::test]
async fn an_answer_is_over_when_the_work_on_its_end_breaks_off() {
    let w = World::new().await;
    let (s, _feed) = w.opens().await;
    let own = {
        let held = w.env.services.codemie.held();
        held.chats.streams.going_in("c-1").remove(0)
    };
    let breaks = |_: &Stream| -> bool { panic!("this belongs to the test") };
    assert!(!own.ends(usize::MAX, breaks).await);
    let end = soon(w.over(&s)).await;
    assert_eq!(
        (&end["state"], &end["error"]["code"]),
        (&json!("error"), &json!("server"))
    );
    assert_eq!(end["turn"]["user"]["text"], "x");
}

#[tokio::test]
async fn a_stopped_answer_keeps_its_text_after_a_restart() {
    let w = World::new().await;
    // The server has no answer then, only what was said on the way.
    let mut words = says("m-1", "Half of it")["thought"].clone();
    words["in_progress"] = json!(false);
    let stored = json!({"message": "", "status": "interrupted", "thoughts": [words]});
    w.store("c-1", stored);
    let now = w.get("c-1").await;
    let last = items(&now["turns"][0]["answers"]).last().unwrap();
    assert_eq!(
        (&last["state"], &last["text"], &last["steps"]),
        (&json!("stopped"), &json!("Half of it"), &json!([]))
    );
}

#[tokio::test]
async fn an_answer_that_is_over_never_waits_again() {
    let w = World::new().await;
    let (s, feed) = w.opens().await;
    let own = {
        let held = w.env.services.codemie.held();
        held.chats.streams.going_in("c-1").remove(0)
    };
    let breaks = |_: &Stream| -> bool { panic!("this belongs to the test") };
    own.ends(usize::MAX, breaks).await;
    // What follows it goes on, and finds that calls wait.
    let step = waiting_step("t-1", "Send Mail", "{}");
    w.store("c-1", json!({"inProgress": false, "thoughts": [step]}));
    let before = w.server.heard("/v1/conversations/c-1");
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    soon(async {
        while w.server.heard("/v1/conversations/c-1") < before + 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(w.hears(&s, |_| true).await["state"], "error");
}
