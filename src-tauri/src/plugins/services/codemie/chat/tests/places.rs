//! Which stored entry is Connect's own, while somebody else writes in the same chat, and how it
//! ends when no body of Connect's own says so any more.
//!
//! The server knows an answer by its turn alone: when one ends, the last question and the last
//! answer of that turn go, whoever's they are, and the finished pair comes to the end of the list.
//! Its question keeps its date, and that is how Connect knows it.
use super::*;

fn it() -> Value {
    json!({"chat": "c-1"})
}

const STREAM: &str = "/v1/conversations/c-1/stream";
const ABORT: &str = "/v1/conversations/c-1/abort";

const LOOKS: &str = "/v1/conversations/c-1";

fn looks(w: &World) -> usize {
    w.server.heard(LOOKS)
}

impl World {
    /// Connect's own message in turn 2, and the date of its question.
    async fn asks_x(&self) -> (String, Feed, String) {
        let (says, feed) = feeding();
        self.next(says);
        let args = json!({"chat": "c-1", "assistant": "a-1", "text": "x"});
        let s = self.send(args).await;
        (s, feed, self.asked_last("c-1"))
    }

    /// The same with its first word heard.
    async fn begins_x(&self) -> (String, Feed, String) {
        let (s, feed, own) = self.asks_x().await;
        feed.chunks(&[says("m-1", "Mine")]);
        self.hears(&s, |now| now["text"] == "Mine").await;
        (s, feed, own)
    }

    fn history(&self, change: impl FnOnce(&mut Vec<Value>)) {
        self.set(|k| {
            let history = &mut k.chats.get_mut("c-1").unwrap()["history"];
            change(history.as_array_mut().unwrap());
        });
    }

    /// Somebody asks in CodeMie's own window: a pair that isn't done yet, and its date.
    fn begins_elsewhere(&self, index: usize, text: &str) -> String {
        let mut answer = answers(index, "");
        answer["inProgress"] = json!(true);
        self.history(|all| all.extend([asks(index, text), answer]));
        self.asked_last("c-1")
    }

    /// The answer to this question ends, or comes to a pause, as at the real server.
    fn ends(&self, date: &str, entry: Value) {
        self.history(|all| {
            let asked = all.iter().find(|e| e["date"] == date);
            let asked = asked.expect("it began").clone();
            let index = asked["historyIndex"].as_u64().unwrap() as usize;
            for role in ["User", "Assistant"] {
                let is = |e: &Value| e["historyIndex"] == json!(index) && e["role"] == role;
                if let Some(at) = all.iter().rposition(is) {
                    all.remove(at);
                }
            }
            let mut answer = answers(index, "");
            let entry = entry.as_object().unwrap().clone();
            answer.as_object_mut().unwrap().extend(entry);
            all.extend([asked, answer]);
        });
    }

    /// The user allows the calls of the last answer in CodeMie's own window, and it goes on.
    fn allows_elsewhere(&self) -> String {
        self.history(|all| {
            goes_on(all);
            let last = all.last_mut().unwrap();
            last["inProgress"] = json!(true);
            last["thoughts"] = json!([]);
        });
        self.asked_last("c-1")
    }

    /// Whether this pause is known to be of the message Connect sent.
    async fn is_known(&self) -> bool {
        let (token, facts) = asked(self.ask("chat.review", it()).await, "tools");
        let _ = self.choose(&token, Value::Null).await;
        if facts["whole"] == true {
            return true;
        }
        let (token, facts) = asked(self.ask("chat.deny", it()).await, "tools_unasked");
        let _ = self.choose(&token, Value::Null).await;
        assert_eq!(facts["why"], "elsewhere");
        false
    }
}

/// The turn 2 of a chat.
fn second(chat: &Value) -> Value {
    let mut turns = items(&chat["turns"]);
    turns.find(|t| t["index"] == 2).unwrap().clone()
}

/// The last answer of the turn a stream ended with.
fn last(end: &Value) -> Value {
    items(&end["turn"]["answers"]).last().unwrap().clone()
}

// ------------------------------------------------------------------ whose entry it is

#[tokio::test]
async fn two_answers_at_once_in_one_chat_dont_mix() {
    let w = World::new().await;
    let (s, feed, own) = w.asks_x().await;
    w.begins_elsewhere(3, "y");
    // Connect's own was seen, and is on its way though another message was stored after it.
    let now = w.get("c-1").await;
    let turn = second(&now);
    assert_eq!((&now["running"], &turn["stream"]), (&json!(s), &json!(s)));
    let all: Vec<_> = items(&turn["answers"]).map(|a| &a["state"]).collect();
    assert_eq!(all, ["running"]);
    let before = looks(&w);
    w.ends(&own, json!({"message": "ok"}));
    feed.chunks(&[closing("ok")]);
    drop(feed);
    let end = soon(w.over(&s)).await;
    let all: Vec<_> = items(&end["turn"]["answers"]).map(|a| &a["text"]).collect();
    assert_eq!((&end["state"], all), (&json!("done"), vec![&json!("ok")]));
    assert!(looks(&w) <= before + 3, "{}", looks(&w) - before);

    // The other one begins just after the end of Connect's own.
    let w = World::new().await;
    let (s, feed, own) = w.asks_x().await;
    w.ends(&own, json!({"message": "ok"}));
    w.begins_elsewhere(3, "y");
    let before = looks(&w);
    feed.chunks(&[closing("ok")]);
    drop(feed);
    assert_eq!(soon(w.over(&s)).await["state"], "done");
    assert!(looks(&w) <= before + 3, "{}", looks(&w) - before);
}

#[tokio::test]
async fn an_answer_is_found_again_where_the_server_puts_it() {
    // The same turn is answered again elsewhere, with the same words or others: Connect's old
    // entry stays behind without an end, and the finished one comes to the end of the list.
    for words in ["x", "z"] {
        let w = World::new().await;
        let (s, feed, own) = w.asks_x().await;
        w.get("c-1").await;
        w.begins_elsewhere(2, words);
        assert_eq!(w.get("c-1").await["running"], json!(s), "{words}");
        w.ends(&own, json!({"message": "ok"}));
        let before = looks(&w);
        feed.chunks(&[closing("ok")]);
        drop(feed);
        let end = soon(w.over(&s)).await;
        let said = (end["state"].clone(), last(&end)["text"].clone());
        assert_eq!(said, (json!("done"), json!("ok")), "{words}");
        // It is seen there at once, not looked for in its old place.
        assert!(looks(&w) <= before + 3, "{}", looks(&w) - before);

        // A pause of it is Connect's own there, too.
        let w = World::new().await;
        let (s, feed, own) = w.asks_x().await;
        w.get("c-1").await;
        w.begins_elsewhere(2, words);
        let step = waiting_step("t-1", "Send Mail", "{}");
        w.ends(&own, json!({ "thoughts": [step] }));
        feed.chunks(&[json!({"thought": step, "last": true})]);
        drop(feed);
        assert_eq!(soon(w.follow(&s, &OVER)).await["state"], "waiting");
        assert!(w.is_known().await, "{words}");
    }
}

#[tokio::test]
async fn a_strangers_entry_is_never_connects_own() {
    let w = World::new().await;
    let (s, feed, _) = w.asks_x().await;
    // What the server has of this turn is somebody else's so far.
    w.history(|all| {
        all[6] = asks(2, "z");
        all[7] = answers(2, "theirs");
    });
    let turn = second(&w.get("c-1").await);
    let all: Vec<_> = items(&turn["answers"])
        .map(|a| (a["text"].clone(), a["state"].clone()))
        .collect();
    let own = (json!(""), json!("running"));
    assert_eq!(all, [(json!("theirs"), json!("done")), own]);
    w.history(|all| all.extend([asks(2, "x"), answers(2, "ok")]));
    feed.chunks(&[closing("ok")]);
    drop(feed);
    let end = soon(w.over(&s)).await;
    let said = (end["state"].clone(), last(&end)["text"].clone());
    assert_eq!(said, (json!("done"), json!("ok")));
}

#[tokio::test]
async fn the_same_question_asked_twice_isnt_mixed_up() {
    // Theirs ends first, and Connect's connection breaks while its own is still on its way.
    for (seen, numberless) in [(true, false), (true, true), (false, false)] {
        let w = World::new().await;
        w.set(|k| k.numberless = numberless);
        let (s, feed, own) = w.begins_x().await;
        if seen {
            w.get("c-1").await;
        }
        let theirs = w.begins_elsewhere(2, "x");
        w.ends(&theirs, json!({"message": "Theirs"}));
        drop(feed);
        if seen {
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert_eq!(w.hears(&s, |_| true).await["state"], "running");
            w.ends(&own, json!({"message": "Mine, all of it"}));
        }
        let end = soon(w.over(&s)).await;
        // Nobody can say whose is whose, when Connect never saw its own: what was heard is left.
        let (state, text) = match seen {
            true => ("done", "Mine, all of it"),
            false => ("error", "Mine"),
        };
        let said = (end["state"].clone(), last(&end)["text"].clone());
        assert_eq!(said, (json!(state), json!(text)), "{seen}");
    }
}

#[tokio::test]
async fn a_pause_is_trusted_when_its_question_is_connects_own() {
    let step = waiting_step("t-1", "Send Mail", "{}");
    // Before Connect looked, the same was asked elsewhere: nobody can say whose is whose.
    let w = World::new().await;
    let (s, feed, _) = w.asks_x().await;
    w.history(|all| {
        all[7] = answers(2, "theirs");
        let mut second = answers(2, "");
        second["thoughts"] = json!([step]);
        all.extend([asks(2, "x"), second]);
    });
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    assert_eq!(soon(w.follow(&s, &OVER)).await["state"], "waiting");
    assert!(!w.is_known().await);

    // The connection broke before the call was heard of. The date says whose it is.
    let w = World::new().await;
    let (s, feed, _) = w.asks_x().await;
    feed.chunks(&[says("m-1", "a")]);
    w.store("c-1", json!({"inProgress": false, "thoughts": [step]}));
    drop(feed);
    assert_eq!(soon(w.follow(&s, &OVER)).await["state"], "waiting");
    assert!(w.is_known().await);
}

#[tokio::test]
async fn a_chat_cleared_during_an_answer_still_has_it_in_the_end() {
    let w = World::new().await;
    let (s, feed, own) = w.asks_x().await;
    w.get("c-1").await;
    let asked = w.set(|k| k.chats["c-1"]["history"][6].clone());
    assert_eq!(asked["date"], json!(own));
    // Cleared in CodeMie's own window, and then the server stores what it finished.
    w.history(|all| *all = vec![asked, answers(2, "ok")]);
    feed.chunks(&[closing("ok")]);
    drop(feed);
    let end = soon(w.over(&s)).await;
    assert_eq!(
        (&end["state"], &last(&end)["text"], &end["error"]),
        (&json!("done"), &json!("ok"), &json!(null))
    );
    assert_eq!(w.get("c-1").await["running"], json!(null));
}

// ------------------------------------------------------------------ after a lost connection

#[tokio::test]
async fn an_answer_on_its_way_isnt_ended_by_a_later_message() {
    let w = World::new().await;
    let (s, feed, own) = w.asks_x().await;
    w.begins_elsewhere(3, "y");
    w.store("c-1", json!({"inProgress": false, "message": "other"}));
    w.get("c-1").await;
    // The connection breaks. Connect's own has no end yet, whatever came after it.
    drop(feed);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let now = w.hears(&s, |_| true).await;
    assert_eq!(now["state"], "running", "{now}");
    assert_eq!(w.get("c-1").await["running"], json!(s));
    w.ends(&own, json!({"message": "ok"}));
    let end = soon(w.over(&s)).await;
    let said = (end["state"].clone(), last(&end)["text"].clone());
    assert_eq!(said, (json!("done"), json!("ok")));
}

#[tokio::test]
async fn an_answer_is_joined_only_where_nothing_else_is_on_its_way() {
    // Whoever joins hears the first one that is open, whoever's.
    let w = World::new().await;
    let first = w.begins_elsewhere(3, "y");
    let theirs = w.joins(&first);
    theirs.chunks(&[says("m-1", "Theirs"), closing("Theirs")]);
    let own = w.begins_elsewhere(2, "x");
    let joined = call(&w.env, "chat.join", it()).await.unwrap();
    let s = joined["stream"].as_str().unwrap().to_string();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(w.hears(&s, |_| true).await["text"], "");
    assert_eq!(w.server.heard(STREAM), 0);
    // The one in front of it ends, and goes behind it.
    w.ends(&first, json!({"message": "Theirs"}));
    let now = w.get("c-1").await;
    let all = second(&now)["answers"].as_array().unwrap().len();
    assert_eq!((&now["running"], all), (&json!(s), 1));
    w.ends(&own, json!({"message": "ok"}));
    let end = soon(w.over(&s)).await;
    let said = (end["state"].clone(), last(&end)["text"].clone());
    assert_eq!(said, (json!("done"), json!("ok")));
    assert_eq!(w.server.heard(STREAM), 0);

    // Alone it is heard, and its end is what the server stores.
    let w = World::new().await;
    let own = w.begins_elsewhere(2, "x");
    let feed = w.joins(&own);
    let joined = call(&w.env, "chat.join", it()).await.unwrap();
    let s = joined["stream"].as_str().unwrap().to_string();
    feed.chunks(&[says("m-1", "a")]);
    w.hears(&s, |now| now["text"] == "a").await;
    w.begins_elsewhere(3, "y");
    w.store("c-1", json!({"inProgress": false, "message": "other"}));
    w.ends(&own, json!({"message": "ab"}));
    feed.chunks(&[closing("a")]);
    drop(feed);
    let end = soon(w.over(&s)).await;
    assert_eq!(
        (&end["state"], &end["text"], &last(&end)["text"]),
        (&json!("done"), &json!("ab"), &json!("ab"))
    );
}

#[tokio::test]
async fn a_strangers_words_never_become_connects_own() {
    // Another process of the server gives Connect's answer, or none any more; theirs, in the next
    // turn, is the one that somebody hears who joins.
    let w = World::new().await;
    let (s, feed, _) = w.begins_x().await;
    let theirs = w.begins_elsewhere(3, "y");
    w.joins(&theirs)
        .chunks(&[says("m-1", "Theirs"), closing("Theirs")]);
    drop(feed);
    let end = soon(w.over(&s)).await;
    assert!(!end.to_string().contains("Theirs"), "{end}");
    assert_eq!(
        (&end["state"], &end["text"], &last(&end)["text"]),
        (&json!("error"), &json!("Mine"), &json!("Mine"))
    );
    assert_eq!(end["error"]["code"], "offline");

    // What was joined was Connect's own as far as anybody knew, and its end is never stored: what
    // Connect heard before that is left.
    let w = World::new().await;
    let (s, feed, own) = w.begins_x().await;
    let joined = w.joins(&own);
    drop(feed);
    joined.chunks(&[says("m-1", "Theirs"), closing("Theirs")]);
    w.hears(&s, |now| now["text"] == "Theirs").await;
    w.set(|k| k.chats.get_mut("c-1").unwrap()["history"] = some_turns());
    drop(joined);
    let end = soon(w.over(&s)).await;
    assert!(!end.to_string().contains("Theirs"), "{end}");
    assert_eq!(
        (&end["state"], &last(&end)["text"]),
        (&json!("error"), &json!("Mine"))
    );
}

#[tokio::test]
async fn what_ran_is_judged_only_where_connect_asked() {
    // The connection breaks before the pause, and the user allows the call in CodeMie's window.
    let w = World::new().await;
    w.chat_wants(json!("ask_for_approval"));
    let (s, feed, _) = w.begins_x().await;
    let own = w.allows_elsewhere();
    let joined = w.joins(&own);
    drop(feed);
    let ran = json!({"id": "t-1", "author_name": "Create Issue", "author_type": "Tool",
        "event_type": "tool_end", "in_progress": false, "message": "Created.", "children": []});
    joined.chunks(&[json!({ "thought": ran }), says("m-2", "Done.")]);
    let heard = |now: &Value| now["text"] == "Done." || now["error"] != json!(null);
    let now = soon(w.hears(&s, heard)).await;
    assert_eq!(
        (&now["state"], &now["error"]),
        (&json!("running"), &json!(null))
    );
    w.ends(&own, json!({"message": "Done.", "thoughts": [ran]}));
    joined.chunks(&[closing("Done.")]);
    drop(joined);
    assert_eq!(soon(w.over(&s)).await["state"], "done");
    assert_eq!(w.server.heard(ABORT), 0);
    // And the server is trusted as before.
    assert_eq!(w.get("c-1").await["assistants"][0]["policy"], "ask");
}

#[tokio::test]
async fn an_answer_that_never_ends_can_be_stopped() {
    // The server was restarted: Connect's entry stays without an end, and the user asked again in
    // CodeMie's own window. A stop marks only the last entry.
    let w = World::new().await;
    let (s, feed, _) = w.begins_x().await;
    w.begins_elsewhere(3, "y");
    drop(feed);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let began = std::time::Instant::now();
    call(&w.env, "chat.stop", it()).await.unwrap();
    let end = soon(w.over(&s)).await;
    assert!(began.elapsed() < Duration::from_millis(1200), "{end}");
    let why = end["error"]["message"].as_str().unwrap();
    assert!(why.contains("didn't stop"), "{why}");
    assert_eq!(last(&end)["text"], "Mine");
}

#[tokio::test]
async fn an_answer_that_was_left_behind_is_given_up() {
    let w = World::new().await;
    let (s, feed, _) = w.begins_x().await;
    // The user goes on in CodeMie's own window, and soon Connect's entry isn't at the end any more.
    for turn in [3, 4, 5] {
        let theirs = w.begins_elsewhere(turn, "y");
        w.ends(&theirs, json!({"message": "Theirs"}));
    }
    let whole = |w: &World| {
        let seen = w.server.seen();
        let reads = seen.iter().filter(|r| r.path().ends_with("/c-1"));
        reads.filter(|r| r.asked("per_page").is_none()).count()
    };
    let (before, began) = (whole(&w), std::time::Instant::now());
    drop(feed);
    let end = soon(w.over(&s)).await;
    let took = began.elapsed();
    assert!(took > Duration::from_secs(1), "{took:?}");
    assert_eq!(
        (&end["state"], &end["error"]["code"], &last(&end)["text"]),
        (&json!("error"), &json!("offline"), &json!("Mine"))
    );
    // The whole chat was read now and then only.
    let reads = whole(&w) - before;
    assert!(reads <= 12, "{reads}");
    // And the chat is free.
    let now = w.get("c-1").await;
    assert_eq!(
        (&now["running"], &now["busy"]),
        (&json!(null), &json!(false))
    );
    asked(w.ask("chat.clear", it()).await, "chat_clear");
}

#[tokio::test]
async fn an_answer_is_joined_though_nothing_of_it_was_heard() {
    // Connect's own body ends with nothing said, or the connection breaks; and so does the first one
    // that is joined.
    let breaks = || {
        let (answer, feed) = Answer::streamed();
        (answer.with("content-length", "999"), feed)
    };
    for is_broken in [false, true] {
        let w = World::new().await;
        let (answer, feed) = if is_broken {
            breaks()
        } else {
            Answer::streamed()
        };
        w.next((answer, json!({"inProgress": true})));
        let s = w
            .send(json!({"chat": "c-1", "assistant": "a-1", "text": "x"}))
            .await;
        let own = w.asked_last("c-1");
        let first = breaks().0;
        w.set(|k| k.joins.entry(own.clone()).or_default().push_back(first));
        let joined = w.joins(&own);
        drop(feed);
        joined.chunks(&[says("m-1", "Mine")]);
        let now = w.hears(&s, |now| now["text"] == "Mine").await;
        assert_eq!(now["state"], "running");
        assert_eq!(w.server.heard(STREAM), 2);
        w.ends(&own, json!({"message": "Mine."}));
        drop(joined);
        let end = soon(w.over(&s)).await;
        assert_eq!(
            (&end["state"], &end["text"]),
            (&json!("done"), &json!("Mine."))
        );
    }
}

#[tokio::test]
async fn an_answer_is_joined_again_after_a_longer_loss() {
    let w = World::new().await;
    let (s, feed, own) = w.begins_x().await;
    let first = w.joins(&own);
    drop(feed);
    first.chunks(&[says("m-1", "Mine, one")]);
    w.hears(&s, |now| now["text"] == "Mine, one").await;
    // The network goes, for longer than it is looked at often.
    let second = w.joins(&own);
    w.set(|k| k.broken = vec!["/c-1", "/c-1/stream"]);
    drop(first);
    w.server.hears(LOOKS, looks(&w) + 8).await;
    // What is on its way there now can be another answer: it is looked at before it is joined.
    assert_eq!(w.server.heard(STREAM), 1);
    w.set(|k| k.broken.clear());
    second.chunks(&[says("m-1", "Mine, two")]);
    let now = w.hears(&s, |now| now["text"] == "Mine, two").await;
    assert_eq!(now["state"], "running");
    assert_eq!(w.server.heard(STREAM), 2);
}

#[tokio::test]
async fn an_entry_left_behind_long_ago_keeps_nobody_from_joining() {
    // It has no end since the server was restarted. A younger one can still be on its way.
    for (date, is_old) in [
        ("2026-12-20T01:00:00", true),
        ("2026-12-20T08:30:00", false),
    ] {
        let w = World::new().await;
        w.history(|all| {
            all[1]["inProgress"] = json!(true);
            all[1]["date"] = json!(date);
        });
        let (s, feed, own) = w.begins_x().await;
        let joined = w.joins(&own);
        drop(feed);
        joined.chunks(&[says("m-1", "Mine, more")]);
        if is_old {
            w.hears(&s, |now| now["text"] == "Mine, more").await;
        } else {
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(w.server.heard(STREAM), 0);
        }
    }
}

#[tokio::test]
async fn an_answer_is_known_after_a_decision_whatever_became_of_its_words() {
    // Typed in CodeMie's own window and answered again here; or a guardrail took something out.
    for is_masked in [false, true] {
        let w = World::new().await;
        let mut args = json!({"chat": "c-1", "assistant": "a-1"});
        if is_masked {
            w.set(|k| k.masks = Some("12345"));
            args["text"] = json!("My \"key\" is 12345");
        } else {
            w.history(|all| all.extend([asks(2, "if a < \"b\"\n\nx"), answers(2, "short")]));
            args["turn"] = json!(2);
        }
        w.next(pausing(&[("t-1", "Send Mail", "{}")]));
        let s = w.send(args).await;
        soon(w.follow(&s, &["waiting"])).await;
        // The yes is for all later ones, so the next call goes on without the user.
        w.next(pausing(&[("t-2", "Send Mail", "{}")]));
        let (says_, feed) = feeding();
        w.next(says_);
        w.allow_all(true).await;
        feed.chunks(&[says("m-1", "Mine")]);
        w.hears(&s, |now| now["text"] == "Mine").await;
        assert_eq!(w.decisions().len(), 2, "{is_masked}");
        // It is shown once while it runs, and its end is seen at once.
        let turn = second(&w.get("c-1").await);
        let all = items(&turn["answers"]).count();
        assert_eq!(all, if is_masked { 1 } else { 2 });
        let before = looks(&w);
        w.store("c-1", json!({"inProgress": false, "message": "Mine."}));
        feed.chunks(&[closing("Mine.")]);
        drop(feed);
        let end = soon(w.over(&s)).await;
        assert_eq!(
            (&end["state"], &last(&end)["text"]),
            (&json!("done"), &json!("Mine."))
        );
        assert!(looks(&w) <= before + 3, "{}", looks(&w) - before);
    }
}

#[tokio::test]
async fn an_answer_nobody_can_tell_is_not_decided_on_here() {
    // It has neither a number nor a date.
    let w = World::new().await;
    w.set(|k| k.numberless = true);
    w.history(|all| {
        let mut answer = answers(2, "");
        answer["thoughts"] = json!([waiting_step("t-1", "Send Mail", "{}")]);
        all.extend([asks(2, "x"), answer]);
        all.iter_mut().for_each(|e| e["date"] = json!(null));
    });
    let e = w.ask("chat.review", it()).await.unwrap_err();
    assert_eq!(e.code, "not_found");
    assert!(e.message.contains("Decide in CodeMie"), "{}", e.message);
    // Where nothing waits, that is what it says.
    w.store("c-1", json!({"thoughts": []}));
    let e = w.ask("chat.review", it()).await.unwrap_err();
    assert!(e.message.contains("Nothing waits"), "{}", e.message);
}
