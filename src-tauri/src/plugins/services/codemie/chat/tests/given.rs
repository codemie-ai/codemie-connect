//! What is done with one answer at the server is done with the one the user saw.
use super::*;

const RATED: &str = "/v1/feedback";

fn rate(turn: usize, answer: usize) -> Value {
    json!({"chat": "c-1", "turn": turn, "answer": answer, "mark": "up"})
}

impl World {
    /// The last answer is given again there: the new one takes the place of the old one.
    fn another_last(&self, text: &str) {
        self.history(|all| {
            all.truncate(all.len() - 2);
            all.extend([asks(0, "one again"), answers(0, text)]);
        });
    }

    /// The places and words of what was rated.
    fn rated(&self) -> Vec<(Value, Value)> {
        let all = self.posts(RATED).into_iter();
        all.map(|r| (r["messageIndex"].clone(), r["response"].clone()))
            .collect()
    }
}

#[tokio::test]
async fn a_rating_is_only_for_the_answer_that_was_seen() {
    let w = World::new().await;
    // Nobody saw any yet.
    assert_eq!(refused(&w.env, "chat.rate", rate(0, 1)).await, "not_found");
    w.get("c-1").await;
    w.another_last("third");
    // Also when it is pressed again: what Connect read since isn't what the page has.
    for _ in 0..2 {
        let e = call(&w.env, "chat.rate", rate(0, 1)).await.unwrap_err();
        assert_eq!(e.code, "not_found");
        assert!(e.message.ends_with("Open the chat again"), "{e:?}");
    }
    assert!(w.rated().is_empty());
    // The others stand where they stood.
    call(&w.env, "chat.rate", rate(1, 0)).await.unwrap();
    w.get("c-1").await;
    call(&w.env, "chat.rate", rate(0, 1)).await.unwrap();
    // The same answer at another place in the list.
    w.history(|all| drop(all.drain(2..4)));
    call(&w.env, "chat.rate", rate(0, 1)).await.unwrap();
    let at = |at: usize, text: &str| (json!(at), json!(text));
    assert_eq!(w.rated(), [at(3, "other"), at(5, "third"), at(3, "third")]);
    // One that is gone.
    w.history(|all| all.truncate(2));
    assert_eq!(refused(&w.env, "chat.rate", rate(0, 1)).await, "not_found");
    assert_eq!(w.rated().len(), 3);
}

#[tokio::test]
async fn what_another_plugin_was_given_counts_for_that_one() {
    let w = World::new().await;
    w.env.plugin("other", all(), json!([]));
    let other = async |op: &'static str, args: Value| {
        value(request(&w.env.services, "other", op, args, true).await)
    };
    w.get("c-1").await;
    w.another_last("third");
    other("chat.get", json!({"chat": "c-1"})).await;
    assert_eq!(refused(&w.env, "chat.rate", rate(0, 1)).await, "not_found");
    assert!(w.rated().is_empty());
    other("chat.rate", rate(0, 1)).await;
    assert_eq!(w.rated(), [(json!(5), json!("third"))]);
}

/// One whose words somebody changes is a new answer to the old question, with its date.
#[tokio::test]
async fn an_older_server_tells_answers_to_one_question_apart() {
    let w = World::new().await;
    w.set(|k| k.numberless = true);
    let step = |id: &str| {
        json!([{"id": id, "author_name": "Search", "author_type": "Tool", "input_text": "tide",
            "message": "low at noon", "in_progress": false}])
    };
    w.store("c-1", json!({"thoughts": step("t-1")}));
    for other in [
        json!({"message": "third"}),
        json!({"assistantId": "a-2"}),
        json!({"thoughts": step("t-2")}),
    ] {
        w.get("c-1").await;
        call(&w.env, "chat.rate", rate(0, 1)).await.unwrap();
        w.store("c-1", other.clone());
        let e = call(&w.env, "chat.rate", rate(0, 1)).await;
        assert_eq!(e.map_err(|f| f.code), Err("not_found"), "{other}");
    }
    assert_eq!(w.rated().len(), 3);
}

/// What an answer is told by is what the server stored, not what the page shows of it.
#[tokio::test]
async fn an_answer_that_is_shown_in_another_way_is_the_same() {
    for numberless in [false, true] {
        let w = World::new().await;
        w.set(|k| k.numberless = numberless);
        // It waits for the user only while it is the last one.
        let remark = json!({"id": "m-1", "author_name": "Codemie Thoughts", "author_type": "Tool",
            "message": "Shall I?", "in_progress": false});
        let steps = json!([waiting_step("t-1", "Send Mail", "{}"), remark]);
        w.store("c-1", json!({"message": "", "thoughts": steps}));
        let of = |now: &Value| now["turns"][0]["answers"][1]["state"].clone();
        assert_eq!(of(&w.get("c-1").await), "waiting");
        w.history(|all| all.extend([asks(2, "x"), answers(2, "ok")]));
        call(&w.env, "chat.rate", rate(0, 1)).await.unwrap();
        assert_eq!(of(&w.get("c-1").await), "done");
        // Stored without the words that were heard of it.
        let (says_so, feed) = feeding();
        w.next(says_so);
        let send = json!({"chat": "c-1", "assistant": "a-1", "text": "x"});
        let s = w.send(send).await;
        feed.chunks(&[says("m-1", "So far")]);
        w.hears(&s, |now| now["text"] == "So far").await;
        call(&w.env, "chat.stop", json!({"chat": "c-1"}))
            .await
            .unwrap();
        drop(feed);
        let end = w.over(&s).await;
        assert_eq!(end["turn"]["answers"][0]["text"], "So far");
        call(&w.env, "chat.rate", rate(3, 0)).await.unwrap();
        assert_eq!(w.rated().len(), 2, "{numberless}");
    }
}

#[tokio::test]
async fn an_answer_that_was_followed_to_its_end_is_known() {
    for numberless in [false, true] {
        followed_to_its_end(numberless).await;
    }
}

async fn followed_to_its_end(numberless: bool) {
    let w = World::new().await;
    w.set(|k| k.numberless = numberless);
    let send = json!({"chat": "c-1", "assistant": "a-1", "text": "x"});
    // As it is, with its blanks and a picture's address.
    let words = "  Here:\n\n![tides](https://files.example.com/tides.png?until=1)\n ";
    w.next(saying(words));
    let s = w.send(send.clone()).await;
    w.over(&s).await;
    call(&w.env, "chat.rate", rate(2, 0)).await.unwrap();
    assert_eq!(w.rated(), [(json!(7), json!(words))]);
    // With the others of its turn, and of no other turn.
    let mut again = send.clone();
    again["turn"] = json!(1);
    w.sends(again).await;
    for answer in [0, 1] {
        call(&w.env, "chat.rate", rate(1, answer)).await.unwrap();
    }
    assert_eq!(refused(&w.env, "chat.rate", rate(0, 0)).await, "not_found");
    // One that waited for the user until they stopped it.
    w.next(pausing(&[("t-1", "Create Issue", "{}")]));
    let s = w.send(send).await;
    w.follow(&s, &["waiting"]).await;
    call(&w.env, "chat.stop", json!({"chat": "c-1"}))
        .await
        .unwrap();
    assert_eq!(w.over(&s).await["state"], "stopped");
    call(&w.env, "chat.rate", rate(3, 0)).await.unwrap();
    assert_eq!(w.rated().len(), 4);
}

#[tokio::test]
async fn earlier_turns_are_known_once_they_were_given() {
    let w = World::new().await;
    w.history(|all| {
        let turns = (0..40).flat_map(|n| [asks(n, "?"), answers(n, &format!("no. {n}"))]);
        *all = turns.collect();
    });
    let earlier = w.get("c-1").await["earlier"].clone();
    assert_eq!(earlier, 10);
    call(&w.env, "chat.rate", rate(10, 0)).await.unwrap();
    assert_eq!(refused(&w.env, "chat.rate", rate(9, 0)).await, "not_found");
    let before = json!({"chat": "c-1", "before": earlier});
    call(&w.env, "chat.get", before).await.unwrap();
    for turn in [9, 10] {
        call(&w.env, "chat.rate", rate(turn, 0)).await.unwrap();
    }
    assert_eq!(w.rated().len(), 3);
}

#[tokio::test]
async fn an_older_server_tells_answers_apart_by_less() {
    let w = World::new().await;
    w.set(|k| k.numberless = true);
    // By the date of the question; and where there is none, by the words.
    for dated in [true, false] {
        let undated = || {
            w.history(|all| {
                let all = all.iter_mut().filter(|_| !dated);
                all.for_each(|e| e["date"] = json!(null));
            });
        };
        undated();
        w.get("c-1").await;
        call(&w.env, "chat.rate", rate(0, 1)).await.unwrap();
        w.another_last(&format!("third {dated}"));
        undated();
        assert_eq!(refused(&w.env, "chat.rate", rate(0, 1)).await, "not_found");
    }
    assert_eq!(w.rated().len(), 2);
}
