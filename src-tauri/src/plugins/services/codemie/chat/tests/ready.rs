//! What a page hears of an answer holds already: in the same moment it can decide on the calls that
//! wait, and send the next message after one that is over.
use super::*;

fn it() -> Value {
    json!({"chat": "c-1"})
}

fn text() -> Value {
    json!({"chat": "c-1", "assistant": "a-1", "text": "x"})
}

impl World {
    /// Sends a message whose answer waits for this call, as the server says and hasn't stored yet.
    async fn says_first(&self, call: &Value) -> (String, Feed) {
        let (says, feed) = feeding();
        self.next(says);
        let s = self.send(text()).await;
        feed.chunks(&[json!({"thought": call, "last": true})]);
        self.hears(&s, |now| now["steps"][0].is_object()).await;
        (s, feed)
    }
}

/// The server says that a call waits before it has stored that. Nobody can decide on it before.
#[tokio::test]
async fn a_call_waits_when_it_can_be_decided_on() {
    let w = World::new().await;
    let call = waiting_step("t-1", "Create Issue", "{}");
    let (s, feed) = w.says_first(&call).await;
    drop(feed);
    let now = w.hears(&s, |_| true).await;
    let states = (&now["state"], &now["steps"][0]["state"]);
    assert_eq!(states, (&json!("running"), &json!("running")));
    w.store("c-1", json!({"inProgress": false, "thoughts": [call]}));
    w.hears(&s, |now| now["steps"][0]["state"] == "waiting")
        .await;
    w.next(saying("ok"));
    value(w.ask("chat.deny", it()).await);
    assert_eq!(soon(w.over(&s)).await["state"], "done");
}

/// The same for a page that is opened just then: the server has stored it, and Connect hasn't seen
/// that yet.
#[tokio::test]
async fn a_chat_says_that_it_waits_when_it_can_be_decided_on() {
    let w = World::new().await;
    let call = waiting_step("t-1", "Create Issue", "{}");
    let (s, feed) = w.says_first(&call).await;
    w.store("c-1", json!({"inProgress": false, "thoughts": [call]}));
    let last = async || {
        let chat = w.get("c-1").await;
        let last = &items(&chat["turns"]).last().unwrap()["answers"][0];
        [last["state"].clone(), last["steps"][0]["state"].clone()]
    };
    assert_eq!(last().await, ["running", "running"]);
    drop(feed);
    soon(w.follow(&s, &["waiting"])).await;
    assert_eq!(last().await, ["waiting", "waiting"]);
    w.next(saying("ok"));
    value(w.ask("chat.deny", it()).await);
    assert_eq!(soon(w.over(&s)).await["state"], "done");
}

/// The next pause can be heard while the answer to the yes before is still on its way to the page,
/// and an end before those who brought it about are done.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn whoever_hears_of_a_pause_or_an_end_can_go_on_at_once() {
    let w = World::new().await;
    let here = tokio::runtime::Handle::current();
    let waits = |id: &str| w.next(pausing(&[(id, "Send Mail", "{}")]));
    waits("t-0");
    let mut s = w.send(text()).await;
    for _ in 0..10 {
        soon(w.follow(&s, &["waiting"])).await;
        waits("t-1");
        w.next(saying("ok"));
        waits("t-0");
        s = std::thread::scope(|all| {
            let allows = all.spawn(|| here.block_on(w.allow_all(false)));
            let denies = all.spawn(|| {
                here.block_on(async {
                    let is_next = |now: &Value| now["steps"][1]["id"] == "t-1";
                    w.hears(&s, |now| now["state"] == "waiting" && is_next(now))
                        .await;
                    value(w.ask("chat.deny", it()).await)
                })
            });
            let sends = all.spawn(|| {
                here.block_on(async {
                    w.hears(&s, |now| now["state"] == "done").await;
                    w.send(text()).await
                })
            });
            allows.join().unwrap();
            denies.join().unwrap();
            sends.join().unwrap()
        });
    }
}

/// Who ends an answer keeps others from deciding on its calls for as long as it isn't over.
#[tokio::test]
async fn a_place_that_is_taken_to_end_an_answer_is_free_when_it_is_over() {
    let w = World::new().await;
    w.next(pausing(&[("t-1", "Send Mail", "{}")]));
    let s = w.send(text()).await;
    soon(w.follow(&s, &["waiting"])).await;
    let c = &w.env.services.codemie;
    let under = c.generation();
    let stream = c.held().chats.streams.going("codemie", "c-1").unwrap();
    let _ends = c.take_end("c-1", under).unwrap();
    assert!(c.take_place(Some("c-1"), under).is_err());
    stream.finish_as_heard(State::Stopped, None).await;
    assert!(c.take_place(Some("c-1"), under).is_ok());
}
