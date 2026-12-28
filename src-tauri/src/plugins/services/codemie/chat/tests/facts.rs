//! What the dialogs about chats and their tools say, as the window gets it: for the contract
//! fixture `codemie-dialogs.json`.
use super::*;

fn it() -> Value {
    json!({"chat": "c-1"})
}

/// Three calls that wait: one by its real name, one of a helper that the server only labels, and a
/// script, which can use other tools where the server has that on (`bridge`).
async fn waits(bridge: Option<Value>) -> World {
    let w = World::with_scripts(bridge).await;
    let named = |id: &str, name: &str, tool: &str, input: &str| {
        let mut step = waiting_step(id, name, input);
        step["metadata"] = json!({ "tool_name": tool });
        step
    };
    let mail = "{\n  \"to\": \"mira@example.com\",\n  \"text\": \"The release is out.\"\n}";
    let mut helper = json!({"id": "h-1", "author_name": "Courier", "author_type": "Agent",
        "in_progress": false});
    let issue = "{\n  \"project\": \"harbor\"\n}";
    helper["children"] = json!([waiting_step("t-2", "Create Issue", issue)]);
    let script = named("t-3", "Run Script", "execute_workspace_script", "{}");
    let steps = json!([named("t-1", "Send Mail", "send_mail", mail), helper, script]);
    let said: Vec<Value> = items(&steps)
        .map(|s| json!({"thought": s, "last": true}))
        .collect();
    let stored = json!({"message": "", "thoughts": steps});
    w.next((Answer::pieces([joined(&said)]), stored));
    let message = json!({"chat": "c-1", "assistant": "a-1", "text": "Tell everybody"});
    let s = w.send(message).await;
    soon(w.follow(&s, &["waiting"])).await;
    w
}

impl World {
    /// The facts of the dialog that this call opens, which is closed again.
    async fn says(&self, op: &str, args: Value, kind: &str) -> Value {
        let (token, mut facts) = asked(self.ask(op, args).await, kind);
        let _ = self.choose(&token, Value::Null).await;
        testkit::pin_paths(&mut facts, &[(Path::new(&self.server.origin), SERVER)]);
        facts
    }
}

pub(in crate::plugins::services::codemie) async fn all() -> Vec<(&'static str, Value)> {
    let mut all = Vec::new();
    // A yes to all later calls is never offered beside a script that can use other tools.
    let w = waits(None).await;
    all.push(("tools:whole", w.says("chat.review", it(), "tools").await));
    let w = waits(Some(json!(true))).await;
    all.push(("tools", w.says("chat.review", it(), "tools").await));
    w.chat_wants(json!("ask_for_approval"));
    all.push(("tools:before", w.says("chat.review", it(), "tools").await));
    // Nobody knows any more how the message was sent, as after a restart.
    let mira = account(&w.server, "mira");
    w.env.services.codemie.save(mira).unwrap();
    let facts = w.says("chat.review", it(), "tools").await;
    all.push(("tools:elsewhere", facts));

    let w = World::new().await;
    let set = |policy: &str| json!({"chat": "c-1", "assistant": "a-1", "policy": policy});
    all.push(("policy", w.says("chat.policy", set("auto"), "policy").await));
    w.chat_wants(json!("ask_for_approval"));
    let facts = w.says("chat.policy", set("smart"), "policy").await;
    all.push(("policy:smart", facts));
    for (op, kind) in [
        ("chat.clear", "chat_clear"),
        ("chat.remove", "chat_delete"),
        ("chat.share", "chat_share"),
    ] {
        all.push((kind, w.says(op, it(), kind).await));
    }
    all
}
