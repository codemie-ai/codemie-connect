//! Chats that ask before every tool, whoever answers. The server keeps that, so nobody else has to
//! remember it.
use super::*;

const NEW: &str = "/v1/conversations/c-new";

fn new() -> Value {
    json!({"assistant": "a-1", "text": "x", "ask": true})
}

fn set(policy: &str) -> Value {
    json!({"chat": "c-1", "assistant": "a-1", "policy": policy})
}

impl World {
    /// The chat `c-1` has this policy on the server.
    pub(super) fn chat_wants(&self, policy: Value) {
        self.set(|k| k.chats.get_mut("c-1").unwrap()["tool_call_policy"] = policy);
    }

    /// What was changed on the server, or made, sent or deleted there.
    fn changes(&self) -> Vec<String> {
        let seen = self.server.seen();
        let all = seen.iter().filter(|r| r.method != "GET");
        all.map(|r| format!("{} {}", r.method, r.path())).collect()
    }

    /// The policies the server was told to keep.
    fn kept_policies(&self) -> Vec<Value> {
        let seen = self.server.seen();
        let puts = seen.iter().filter(|r| r.method == "PUT").map(body);
        puts.map(|p| p["toolCallPolicy"].clone()).collect()
    }
}

#[tokio::test]
async fn a_new_chat_asks_before_anything_is_said_in_it() {
    let w = World::new().await;
    w.assistant("a-2", "Courier", json!({}));
    w.next(saying("ok"));
    let s = w.send(new()).await;
    w.over(&s).await;
    let first = [
        "POST /v1/conversations",
        "PUT /v1/conversations/c-new",
        "POST /v1/assistants/a-1/model",
    ];
    assert_eq!(w.changes(), first);
    assert_eq!(w.messages()[0]["tool_call_policy"], "ask_for_approval");
    let chat = w.get("c-new").await;
    assert_eq!(
        (&chat["asks"], &chat["assistants"][0]["policy"]),
        (&json!(true), &json!("ask"))
    );
    // Whoever answers there later, and nobody has to say it again.
    w.next(saying("ok"));
    let args = json!({"chat": "c-new", "assistant": "a-2", "text": "x"});
    let s = w.send(args).await;
    w.over(&s).await;
    let message = &w.posts("/v1/assistants/a-2/model")[0];
    assert_eq!(message["tool_call_policy"], "ask_for_approval");
    // In a chat that is there `chat.policy` says it.
    let mut args = new();
    args["chat"] = json!("c-1");
    assert_eq!(refused(&w.env, "chat.send", args).await, "bad");
    assert_eq!(w.messages().len(), 1);
}

#[tokio::test]
async fn nothing_is_said_in_a_new_chat_that_doesnt_keep_to_ask() {
    const PUT: &str = "PUT /v1/conversations/c-new";
    const GONE: &str = "DELETE /v1/conversations/c-new";
    // The server fails; it takes it with a yes and forgets it, as an older one; it can't even
    // delete the chat again.
    for (broken, forgets, gone) in [
        (vec![PUT], false, true),
        (vec![], true, true),
        (vec![PUT, GONE], false, false),
    ] {
        let w = World::new().await;
        w.set(|k| (k.broken, k.forgets) = (broken, forgets));
        assert_eq!(refused(&w.env, "chat.send", new()).await, "server");
        assert!(w.messages().is_empty());
        assert_eq!(w.changes(), ["POST /v1/conversations", PUT, GONE]);
        assert_eq!(w.set(|k| !k.chats.contains_key("c-new")), gone);
    }
    // Another account signs in meanwhile: nothing more is done, for nobody.
    let w = World::new().await;
    let hold = w.server.hold(NEW);
    let changing = async {
        w.server.hears(NEW, 0).await;
        let noah = account(&w.server, "noah");
        w.env.services.codemie.save(noah).unwrap();
        hold.notify_one();
    };
    let (sent, ()) = tokio::join!(refused(&w.env, "chat.send", new()), changing);
    assert_eq!(sent, "cancelled");
    assert_eq!(w.changes(), ["POST /v1/conversations", PUT]);
}

#[tokio::test]
async fn a_new_chat_is_made_only_after_the_yes_to_tools_that_dont_wait() {
    let w = World::new().await;
    w.assistant("a-1", "Release Writer", locked("auto_approve"));
    let (token, facts) = asked(w.ask("chat.send", new()).await, "tools_unasked");
    assert_eq!(facts["policy"], "auto");
    assert!(w.changes().is_empty());
    w.next(saying("ok"));
    let done = value(w.choose(&token, json!(true)).await);
    w.over(done["stream"].as_str().unwrap()).await;
    assert_eq!(w.kept_policies(), ["ask_for_approval"]);
    assert_eq!(w.messages().len(), 1);
}

#[tokio::test]
async fn a_stricter_policy_is_kept_for_all_who_answer_there() {
    // An assistant that asks by itself is one of several.
    let w = World::new().await;
    w.assistant("a-1", "Release Writer", locked("ask_for_approval"));
    w.assistant("a-2", "Courier", json!({}));
    let done = value(w.ask("chat.policy", set("ask")).await);
    assert_eq!(done["policy"], "ask");
    assert_eq!(w.kept_policies(), ["ask_for_approval"]);
    w.next(saying("ok"));
    let args = json!({"chat": "c-1", "assistant": "a-2", "text": "x"});
    let s = w.send(args).await;
    w.over(&s).await;
    let message = &w.posts("/v1/assistants/a-2/model")[0];
    assert_eq!(message["tool_call_policy"], "ask_for_approval");

    // Its owner lets all tools run there: “ask me for unknown tools” is more than that.
    let w = World::new().await;
    w.chat_wants(json!("auto_approve"));
    value(w.ask("chat.policy", set("smart")).await);
    assert_eq!(w.kept_policies(), ["approve_for_me"]);
    // A chat without a policy leaves it to its assistants, and one of them may want more: the
    // server would take the chat's word instead of theirs.
    let w = World::new().await;
    value(w.ask("chat.policy", set("smart")).await);
    assert!(w.kept_policies().is_empty());
    // Fewer questions than now are never for others.
    let w = World::new().await;
    w.chat_wants(json!("auto_approve"));
    let open = json!({"tool_permissions": {"tool_call_policy": "ask_for_approval", "allow_override": true}});
    w.assistant("a-1", "Release Writer", open);
    let (token, _) = asked(w.ask("chat.policy", set("smart")).await, "policy");
    let done = value(w.choose(&token, json!(true)).await);
    assert_eq!(done["policy"], "smart");
    assert!(w.kept_policies().is_empty());
    assert_eq!(w.get("c-1").await["assistants"][0]["policy"], "smart");

    // What the server took with a yes and forgot isn't said to hold.
    let w = World::new().await;
    w.set(|k| k.forgets = true);
    assert_eq!(refused(&w.env, "chat.policy", set("ask")).await, "server");
}

#[tokio::test]
async fn a_chat_says_whether_it_asks_by_itself() {
    let w = World::new().await;
    // An assistant that asks isn't the chat.
    w.assistant("a-1", "Release Writer", locked("ask_for_approval"));
    for (policy, asks) in [
        (json!(null), false),
        (json!("auto_approve"), false),
        (json!("approve_for_me"), false),
        (json!("ask_for_approval"), true),
        // It may be the strictest, and counts as that.
        (json!("ask_twice"), true),
    ] {
        w.chat_wants(policy.clone());
        assert_eq!(w.get("c-1").await["asks"], asks, "{policy}");
    }
}

#[tokio::test]
async fn a_chat_whose_first_message_was_refused_goes_again() {
    let nothing = Value::Null;
    let failed = json!({"message": "", "status": "error"});
    for (status, stored, stays) in [
        (400, &nothing, false),
        (403, &nothing, false),
        (422, &nothing, false),
        (429, &nothing, false),
        // The server can have it all the same.
        (500, &nothing, true),
        (504, &nothing, true),
        (400, &failed, true),
    ] {
        let w = World::new().await;
        w.next((Answer::error(status, MARK), stored.clone()));
        let args = json!({"assistant": "a-1", "text": "x"});
        assert!(w.ask("chat.send", args).await.is_err());
        let is_there = w.set(|k| k.chats.contains_key("c-new"));
        assert_eq!(is_there, stays, "{status} {stored}");
    }
}
