//! What the user chose for a chat ends for good once the chat or the assistant is stricter than it
//! was then: whoever made it so, and also when it is less strict again later.
use super::*;

fn text() -> Value {
    json!({"chat": "c-1", "assistant": "a-1", "text": "x"})
}

/// An assistant whose author wants this, and lets others choose.
fn open(policy: &str) -> Value {
    json!({"tool_permissions": {"tool_call_policy": policy, "allow_override": true}})
}

/// In these chats, with these assistants and by these plugins all tools may run.
const ALL: [[&str; 3]; 4] = [
    ["codemie", "c-1", "a-1"],
    ["codemie", "c-1", "a-2"],
    ["codemie", "c-2", "a-1"],
    ["other", "c-1", "a-1"],
];

impl World {
    /// Two plugins, chats and assistants, and the user's yes for `ALL`.
    async fn of_choices() -> World {
        let w = World::new().await;
        w.env.plugin("other", all(), json!([]));
        w.assistant("a-2", "Courier", json!({}));
        w.set(|k| {
            k.chats.get_mut("c-1").unwrap()["assistant_ids"] = json!(["a-1", "a-2"]);
            k.chats.insert("c-2".into(), chat("c-2", some_turns()));
        });
        for of in ALL {
            w.wants(of, "auto").await;
        }
        assert_eq!(w.noted(), ALL.map(|of| of.join(" ")));
        w
    }

    /// `chat.policy`, with a yes where that is asked for.
    async fn wants(&self, [plugin, chat, assistant]: [&str; 3], policy: &str) {
        let args = json!({"chat": chat, "assistant": assistant, "policy": policy});
        let s = &self.env.services;
        let reply = request(s, plugin, "chat.policy", args, true).await;
        if let Reply::Confirm { token, .. } = reply.unwrap() {
            value(answer(s, plugin, &token, json!(true)).await);
        }
    }

    fn choices(&self) -> std::path::PathBuf {
        self.env.services.paths.codemie_state().join("tools.json")
    }

    /// The choices in their file.
    fn noted(&self) -> Vec<String> {
        let noted: Value = serde_json::from_slice(&std::fs::read(self.choices()).unwrap()).unwrap();
        let of = |c: &Value| {
            ["plugin", "chat", "assistant"]
                .map(|k| c[k].as_str().unwrap())
                .join(" ")
        };
        let mut all: Vec<String> = items(&noted["choices"]).map(of).collect();
        all.sort();
        all
    }

    /// What applies to an assistant of a chat.
    async fn policy_of(&self, chat: &str, assistant: &str) -> Value {
        let now = self.get(chat).await;
        let found = items(&now["assistants"]).find(|a| a["id"] == assistant);
        found.unwrap()["policy"].clone()
    }
}

#[tokio::test]
async fn a_stricter_chat_ends_what_was_chosen_in_it() {
    let w = World::of_choices().await;
    // Somebody does that in CodeMie, and takes it back.
    w.chat_wants(json!("ask_for_approval"));
    assert_eq!(w.policy_of("c-1", "a-1").await, "ask");
    assert_eq!(w.noted(), ["codemie c-2 a-1"]);
    w.chat_wants(json!(null));
    assert_eq!(w.policy_of("c-1", "a-1").await, "smart");
    assert_eq!(w.policy_of("c-1", "a-2").await, "smart");
    assert_eq!(w.policy_of("c-2", "a-1").await, "auto");
    w.sends(text()).await;
    assert_eq!(w.messages()[0]["tool_call_policy"], "approve_for_me");
}

#[tokio::test]
async fn connects_own_stricter_chat_ends_all_choices_in_it() {
    let w = World::of_choices().await;
    w.wants(["codemie", "c-1", "a-2"], "ask").await;
    // Before anybody reads the chat again.
    assert_eq!(w.noted(), ["codemie c-2 a-1"]);
    w.chat_wants(json!(null));
    assert_eq!(w.policy_of("c-1", "a-1").await, "smart");
    // What is chosen while the chat asks is over just that, and holds when it is said once more.
    w.wants(["codemie", "c-1", "a-2"], "ask").await;
    w.wants(["codemie", "c-1", "a-1"], "auto").await;
    w.wants(["codemie", "c-1", "a-2"], "ask").await;
    assert_eq!(w.policy_of("c-1", "a-1").await, "auto");
    assert_eq!(w.noted(), ["codemie c-1 a-1", "codemie c-2 a-1"]);
}

#[tokio::test]
async fn a_stricter_assistant_ends_what_was_chosen_for_it() {
    let w = World::of_choices().await;
    w.assistant("a-1", "Release Writer", open("ask_for_approval"));
    assert_eq!(w.policy_of("c-1", "a-1").await, "ask");
    // In every chat and for every plugin.
    assert_eq!(w.noted(), ["codemie c-1 a-2"]);
    w.assistant("a-1", "Release Writer", json!({}));
    assert_eq!(w.policy_of("c-1", "a-1").await, "smart");
    assert_eq!(w.policy_of("c-2", "a-1").await, "smart");
    assert_eq!(w.policy_of("c-1", "a-2").await, "auto");
}

#[tokio::test]
async fn a_read_that_ends_no_choice_writes_nothing() {
    let w = World::of_choices().await;
    let mut noted = std::fs::read(w.choices()).unwrap();
    noted.extend(b"\n\n");
    std::fs::write(w.choices(), &noted).unwrap();
    // As the choices were made over, and a chat where nothing was chosen that gets stricter.
    w.set(|k| {
        k.chats.insert("c-3".into(), chat("c-3", some_turns()));
        k.chats.get_mut("c-3").unwrap()["tool_call_policy"] = json!("ask_for_approval");
    });
    for chat in ["c-1", "c-2", "c-3"] {
        w.get(chat).await;
    }
    w.sends(text()).await;
    assert_eq!(w.messages()[0]["tool_call_policy"], "auto_approve");
    assert_eq!(std::fs::read(w.choices()).unwrap(), noted);
}
