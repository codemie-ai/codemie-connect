//! Which stored entry is Connect's own, while somebody else writes in the same chat. The server
//! knows an answer by its turn alone: when one ends, the last question and the last answer of that
//! turn go, whoever's they are, and the finished pair comes to the end of the list.
use super::*;

fn it() -> Value {
    json!({"chat": "c-1"})
}

fn looks(w: &World) -> usize {
    w.server.heard("/v1/conversations/c-1")
}

impl World {
    /// Connect's own message, in turn 2. Its entries are at 6 and 7.
    async fn asks_x(&self) -> (String, Feed) {
        let (says, feed) = feeding();
        self.next(says);
        let args = json!({"chat": "c-1", "assistant": "a-1", "text": "x"});
        (self.send(args).await, feed)
    }

    fn history(&self, change: impl FnOnce(&mut Vec<Value>)) {
        self.set(|k| {
            let history = &mut k.chats.get_mut("c-1").unwrap()["history"];
            change(history.as_array_mut().unwrap());
        });
    }

    /// Somebody asks in CodeMie's own window: a pair that isn't done yet.
    fn begins_elsewhere(&self, index: usize, text: &str) {
        let mut answer = answers(index, "");
        answer["inProgress"] = json!(true);
        self.history(|all| all.extend([asks(index, text), answer]));
    }

    /// An answer ends, or comes to a pause, as at the real server.
    fn ends(&self, index: usize, text: &str, entry: Value) {
        self.history(|all| {
            for role in ["User", "Assistant"] {
                let is = |e: &Value| e["historyIndex"] == json!(index) && e["role"] == role;
                let at = all.iter().rposition(is).expect("it began");
                all.remove(at);
            }
            let mut answer = answers(index, "");
            let entry = entry.as_object().unwrap().clone();
            answer.as_object_mut().unwrap().extend(entry);
            all.extend([asks(index, text), answer]);
        });
    }

    /// Nobody says that this pause is of the message Connect sent.
    async fn is_nobodys(&self) {
        let (token, facts) = asked(self.ask("chat.review", it()).await, "tools");
        let _ = self.choose(&token, Value::Null).await;
        assert_eq!(facts["whole"], false, "{facts}");
        let (token, facts) = asked(self.ask("chat.deny", it()).await, "tools_unasked");
        let _ = self.choose(&token, Value::Null).await;
        assert_eq!(facts["why"], "elsewhere");
    }
}

/// The turn 2 of a chat.
fn second(chat: &Value) -> Value {
    let mut turns = items(&chat["turns"]);
    turns.find(|t| t["index"] == 2).unwrap().clone()
}

#[tokio::test]
async fn two_answers_at_once_in_one_chat_dont_mix() {
    let w = World::new().await;
    let (s, feed) = w.asks_x().await;
    w.begins_elsewhere(3, "y");
    // Connect's own was seen, and is on its way though another message was stored after it.
    let now = w.get("c-1").await;
    let turn = second(&now);
    assert_eq!((&now["running"], &turn["stream"]), (&json!(s), &json!(s)));
    let all: Vec<_> = items(&turn["answers"]).map(|a| &a["state"]).collect();
    assert_eq!(all, ["running"]);
    let before = looks(&w);
    w.ends(2, "x", json!({"message": "ok"}));
    feed.chunks(&[closing("ok")]);
    drop(feed);
    let end = soon(w.over(&s)).await;
    let all: Vec<_> = items(&end["turn"]["answers"]).map(|a| &a["text"]).collect();
    assert_eq!((&end["state"], all), (&json!("done"), vec![&json!("ok")]));
    assert!(looks(&w) <= before + 3, "{}", looks(&w) - before);

    // The other one begins just after the end of Connect's own.
    let w = World::new().await;
    let (s, feed) = w.asks_x().await;
    w.ends(2, "x", json!({"message": "ok"}));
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
        let (s, feed) = w.asks_x().await;
        w.get("c-1").await;
        w.begins_elsewhere(2, words);
        assert_eq!(w.get("c-1").await["running"], json!(s), "{words}");
        w.ends(2, "x", json!({"message": "ok"}));
        let before = looks(&w);
        feed.chunks(&[closing("ok")]);
        drop(feed);
        let end = soon(w.over(&s)).await;
        let last = &items(&end["turn"]["answers"]).last().unwrap()["text"];
        assert_eq!(
            (&end["state"], last),
            (&json!("done"), &json!("ok")),
            "{words}"
        );
        // It is seen there at once, not looked for in its old place.
        assert!(looks(&w) <= before + 3, "{}", looks(&w) - before);

        // The text is the right one, but trust only gets stricter.
        let w = World::new().await;
        let (s, feed) = w.asks_x().await;
        w.get("c-1").await;
        w.begins_elsewhere(2, words);
        let step = waiting_step("t-1", "Send Mail", "{}");
        w.ends(2, "x", json!({ "thoughts": [step] }));
        feed.chunks(&[json!({"thought": step, "last": true})]);
        drop(feed);
        assert_eq!(soon(w.follow(&s, &OVER)).await["state"], "waiting");
        w.is_nobodys().await;
    }
}

#[tokio::test]
async fn an_answer_on_its_way_isnt_ended_by_a_later_message() {
    let w = World::new().await;
    let (s, feed) = w.asks_x().await;
    w.begins_elsewhere(3, "y");
    w.store("c-1", json!({"inProgress": false, "message": "other"}));
    w.get("c-1").await;
    // The connection breaks. Connect's own has no end yet, whatever came after it.
    drop(feed);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let now = w.hears(&s, |_| true).await;
    assert_eq!(now["state"], "running", "{now}");
    assert_eq!(w.get("c-1").await["running"], json!(s));
    w.ends(2, "x", json!({"message": "ok"}));
    let end = soon(w.over(&s)).await;
    let last = &end["turn"]["answers"][0]["text"];
    assert_eq!((&end["state"], last), (&json!("done"), &json!("ok")));
}

#[tokio::test]
async fn an_answer_that_was_joined_can_move_forward() {
    let w = World::new().await;
    w.begins_elsewhere(3, "y");
    w.begins_elsewhere(2, "x");
    let (joins, feed) = Answer::streamed();
    w.set(|k| k.joins.push_back(joins));
    let joined = call(&w.env, "chat.join", it()).await.unwrap();
    let s = joined["stream"].as_str().unwrap();
    feed.chunks(&[says("m-1", "a")]);
    w.hears(s, |now| now["text"] == "a").await;
    // The one in front of it ends, and goes behind it.
    w.ends(3, "y", json!({"message": "other"}));
    let now = w.get("c-1").await;
    let all = second(&now)["answers"].as_array().unwrap().len();
    assert_eq!((&now["running"], all), (&json!(s), 1));
    w.ends(2, "x", json!({"message": "ok"}));
    feed.chunks(&[closing("ok")]);
    drop(feed);
    let end = soon(w.over(s)).await;
    assert_eq!(
        (&end["state"], &end["text"]),
        (&json!("done"), &json!("ok"))
    );
}

#[tokio::test]
async fn a_strangers_entry_is_never_connects_own() {
    let w = World::new().await;
    let (s, feed) = w.asks_x().await;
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
    let last = &items(&end["turn"]["answers"]).last().unwrap()["text"];
    assert_eq!((&end["state"], last), (&json!("done"), &json!("ok")));
}

#[tokio::test]
async fn an_answer_that_may_be_another_one_isnt_trusted() {
    let step = waiting_step("t-1", "Send Mail", "{}");
    // Before Connect looked, the same was asked elsewhere: nobody can say whose is whose.
    let w = World::new().await;
    let (s, feed) = w.asks_x().await;
    w.history(|all| {
        all[7] = answers(2, "theirs");
        let mut second = answers(2, "");
        second["thoughts"] = json!([step]);
        all.extend([asks(2, "x"), second]);
    });
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    assert_eq!(soon(w.follow(&s, &OVER)).await["state"], "waiting");
    w.is_nobodys().await;

    // The connection broke before a call was heard of, and another one waits there.
    let w = World::new().await;
    let (s, feed) = w.asks_x().await;
    feed.chunks(&[says("m-1", "a")]);
    w.store("c-1", json!({"inProgress": false, "thoughts": [step]}));
    drop(feed);
    assert_eq!(soon(w.follow(&s, &OVER)).await["state"], "waiting");
    w.is_nobodys().await;
}
