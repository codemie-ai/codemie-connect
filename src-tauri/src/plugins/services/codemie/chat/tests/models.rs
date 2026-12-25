//! Models on which nothing waits: the server runs their tools at once, whatever policy a message, an
//! author or the server itself wants.
use super::*;

fn models() -> Value {
    json!([
        {"base_name": "model-large", "label": "Model Large", "enabled": true, "default": true},
        {"base_name": "model-other", "label": "Model Other", "enabled": true, "react_agent": false},
        {"base_name": "model-small", "label": "Model Small", "enabled": true, "react_agent": true,
         "deployment_name": "small-1"},
        {"base_name": "routes-well", "label": "Routes Well", "is_router": true,
         "router_type": "switchyard", "tiers": tiers("model-large", "model-other")},
        {"base_name": "routes-badly", "label": "Routes Badly", "is_router": true,
         "router_type": "switchyard", "tiers": tiers("model-large", "model-small")},
    ])
}

fn tiers(simple: &str, complex: &str) -> Value {
    json!({"simple": {"model": simple, "label": "S"}, "medium": {"model": simple},
        "complex": {"model": complex}, "reasoning": {"model": complex}})
}

fn text(chat: &str) -> Value {
    json!({"chat": chat, "assistant": "a-1", "text": "x"})
}

/// `text` with one more field.
fn with(field: &str, v: impl Into<Value>) -> Value {
    let mut args = text("c-1");
    args[field] = v.into();
    args
}

async fn a_minute_later() {
    tokio::time::pause();
    tokio::time::advance(std::time::Duration::from_secs(61)).await;
    tokio::time::resume();
}

impl World {
    async fn of_models() -> World {
        World::of_models_with(json!({"enabled": true})).await
    }

    async fn of_models_with(approvals: Value) -> World {
        let w = World::with(config(approvals)).await;
        w.set(|k| k.models = Some(Answer::json(models())));
        w
    }

    /// `a-1` works with this model.
    fn works_with(&self, model: &str) {
        let model = json!({ "effective_llm_model": model });
        self.assistant("a-1", "Release Writer", model);
    }

    fn chat_has(&self, model: &str) {
        self.set(|k| k.chats.get_mut("c-1").unwrap()["llm_model"] = json!(model));
    }

    /// Whether every tool waits in an answer to this, as far as Connect knows, in a chat that wants
    /// so: only then it stops one of which a tool ran. Good once for each world with a yes.
    async fn waits(&self, args: Value) -> bool {
        self.chat_wants(json!("ask_for_approval"));
        self.is_stopped(args).await
    }
}

#[tokio::test]
async fn nothing_waits_on_a_model_without_a_gate_wherever_it_comes_from() {
    // The assistant's own, whatever its author and the server demand.
    let floor = json!({"enabled": true, "min_tool_call_policy": "ask_for_approval"});
    let w = World::of_models_with(floor).await;
    let mut own = locked("ask_for_approval");
    own["effective_llm_model"] = json!("model-small");
    w.assistant("a-1", "Release Writer", own);
    assert!(!w.waits(text("c-1")).await);
    // The one its author wrote down, when the server doesn't say which runs.
    let w = World::of_models().await;
    w.assistant(
        "a-1",
        "Release Writer",
        json!({"llm_model_type": "small-1"}),
    );
    assert!(!w.waits(text("c-1")).await);
    // A helper's, two levels down.
    let w = World::of_models().await;
    w.assistant(
        "a-3",
        "Courier",
        json!({"effective_llm_model": "model-small"}),
    );
    w.assistant("a-2", "Editor", json!({"assistant_ids": ["a-3"]}));
    w.assistant("a-1", "Release Writer", json!({"assistant_ids": ["a-2"]}));
    assert!(!w.waits(text("c-1")).await);
    // The server's default, which takes the place of one that was turned off.
    let w = World::of_models().await;
    w.set(|k| {
        let mut all = models();
        all[0]["default"] = json!(false);
        all[2]["default"] = json!(true);
        k.models = Some(Answer::json(all));
    });
    w.works_with("model-large");
    assert!(!w.waits(text("c-1")).await);
    // One of those a router picks from.
    let w = World::of_models().await;
    w.works_with("routes-badly");
    assert!(!w.waits(text("c-1")).await);
    // One the server's list doesn't have.
    let w = World::of_models().await;
    w.works_with("model-elsewhere");
    assert!(!w.waits(text("c-1")).await);
    // On all others they do. The chat's isn't used where the message names one.
    for (args, chat) in [
        (text("c-1"), "model-large"),
        (with("model", "routes-well"), "model-large"),
        (with("model", "model-other"), "model-small"),
    ] {
        let w = World::of_models().await;
        w.works_with("model-other");
        w.chat_has(chat);
        assert!(w.waits(args).await, "{chat}");
    }
}

/// The user said that every tool is asked about. The plugin names the model of a message, or the
/// chat has one.
#[tokio::test]
async fn a_chat_that_asks_before_every_tool_uses_no_model_that_cant() {
    const WHY: &str = "This chat asks before every tool, and that can't be kept with this model. Choose another, or the assistant's own";
    let refuses = async |w: &World, args: Value| {
        let did = |w: &World| {
            let seen = w.server.seen();
            seen.iter().filter(|r| r.method != "GET").count()
        };
        let before = did(w);
        let e = w.ask("chat.send", args.clone()).await.unwrap_err();
        assert_eq!((e.code, e.message.as_str()), ("bad", WHY), "{args}");
        // No chat was made for it either.
        assert_eq!(did(w), before, "{args}");
    };
    let anew = |model: &str| json!({"assistant": "a-1", "text": "x", "ask": true, "model": model});
    // Such a model, a router that may pick one, and one that nobody knows.
    for model in ["model-small", "small-1", "routes-badly", "model-gone"] {
        let w = World::of_models().await;
        refuses(&w, anew(model)).await;
        // A chat that doesn't ask before every tool takes it.
        w.sends(with("model", model)).await;
        w.chat_wants(json!("ask_for_approval"));
        refuses(&w, with("model", model)).await;
        w.sends(with("model", "model-other")).await;
        w.sends(text("c-1")).await;
        // Also when that is what the chat has, until a message names another one.
        w.chat_has(model);
        refuses(&w, with("model", model)).await;
        refuses(&w, text("c-1")).await;
        w.sends(with("model", "model-other")).await;
        w.chat_wants(json!("approve_for_me"));
        w.sends(text("c-1")).await;
    }

    let w = World::of_models().await;
    w.chat_wants(json!("ask_for_approval"));
    // The server takes the default of the assistant's project for one that isn't allowed there.
    let of = json!({"project": "harbor", "effective_llm_model": "model-large"});
    w.assistant("a-1", "Release Writer", of);
    w.set(|k| {
        let mut all = models();
        all[0]["default"] = json!(false);
        all[2]["default"] = json!(true);
        k.offers = Some(Answer::json(all));
    });
    refuses(&w, with("model", "model-other")).await;
    w.sends(text("c-1")).await;
    // A helper asks before fewer tools, and with this model before none.
    w.assistant("a-2", "Courier", locked("approve_for_me"));
    w.assistant("a-1", "Release Writer", json!({"assistant_ids": ["a-2"]}));
    refuses(&w, with("model", "model-small")).await;
    w.chat_has("model-small");
    refuses(&w, text("c-1")).await;
    // Where the assistant's tools wait with no model, this one changes nothing.
    w.works_with("model-small");
    w.sends(with("model", "model-small")).await;
    w.sends(text("c-1")).await;
    // Nor where the user let all of them run.
    w.works_with("model-large");
    refuses(&w, with("model", "model-small")).await;
    let args = json!({"chat": "c-1", "assistant": "a-1", "policy": "auto"});
    let (token, _) = asked(w.ask("chat.policy", args).await, "policy");
    value(w.choose(&token, json!(true)).await);
    w.sends(with("model", "model-small")).await;
    w.sends(text("c-1")).await;
}

#[tokio::test]
async fn an_assistant_without_a_model_is_known_by_its_project() {
    let w = World::of_models().await;
    let of = json!({"project": "harbor", "effective_llm_model": null, "llm_model_type": null});
    w.assistant("a-1", "Release Writer", of.clone());
    w.sends(text("c-1")).await;
    // The project gets a default on which nothing waits.
    w.set(|k| {
        let mut all = models();
        all[0]["default"] = json!(false);
        all[2]["default"] = json!(true);
        k.offers = Some(Answer::json(all));
    });
    a_minute_later().await;
    assert!(!w.waits(text("c-1")).await);
    let page = call(&w.env, "assistants.get", json!({"id": "a-1"}));
    assert_eq!(page.await.unwrap()["policy"], "auto");
    // Also when it is a helper that has none.
    w.assistant("a-2", "Courier", of);
    let writer = json!({"assistant_ids": ["a-2"], "effective_llm_model": "model-large"});
    w.assistant("a-1", "Release Writer", writer);
    assert!(!w.waits(text("c-1")).await);
}

#[tokio::test]
async fn without_the_list_of_models_nothing_is_sent() {
    for (answer, code) in [
        (Answer::error(500, "no"), "server"),
        (Answer::error(429, "no"), "limit"),
        (Answer::json(json!({"models": []})), "server"),
    ] {
        let w = World::of_models().await;
        w.set(|k| k.models = Some(answer));
        assert_eq!(refused(&w.env, "chat.send", text("c-1")).await, code);
        assert_eq!(w.messages().len(), 0);
        // The pages still get the rest, and that nobody knows.
        let now = w.get("c-1").await;
        let a = &now["assistants"][0];
        assert_eq!(
            (&a["policy"], &a["policyLocked"]),
            (&json!(null), &json!(false))
        );
        let a = call(&w.env, "assistants.get", json!({"id": "a-1"}))
            .await
            .unwrap();
        assert_eq!(
            (&a["policy"], &a["policyLocked"]),
            (&json!(null), &json!(false))
        );
    }
}

#[tokio::test]
async fn the_pages_say_that_nothing_waits_on_such_a_model() {
    let w = World::of_models().await;
    let policy = async |w: &World| {
        let chat = w.get("c-1").await["assistants"][0].clone();
        let page = call(&w.env, "assistants.get", json!({"id": "a-1"}))
            .await
            .unwrap();
        [chat["policy"].clone(), page["policy"].clone()]
    };
    assert_eq!(policy(&w).await, ["smart", "smart"]);
    // The page of an assistant knows nothing of a chat's model.
    w.chat_has("model-small");
    assert_eq!(policy(&w).await, ["auto", "smart"]);
    w.chat_has("model-large");
    w.works_with("model-small");
    assert_eq!(policy(&w).await, ["auto", "auto"]);
}

#[tokio::test]
async fn a_pause_goes_on_with_the_model_of_its_message_or_its_chat() {
    let review = || json!({"chat": "c-1"});
    let pause = || pausing(&[("t-1", "Create Issue", "{}")]);
    // The chat got another model while the call waits: the answer goes on with that one.
    let w = World::of_models().await;
    w.next(pause());
    let s = w.send(text("c-1")).await;
    w.follow(&s, &["waiting"]).await;
    let (token, facts) = asked(w.ask("chat.review", review()).await, "tools");
    assert_eq!(facts["whole"], true);
    w.chat_has("model-small");
    let (_, facts) = asked(w.choose(&token, json!({"allow": [0]})).await, "tools");
    assert_eq!(facts["whole"], false);
    assert_eq!(w.decisions().len(), 0);

    // The server keeps the message's with the pause, and doesn't look at the chat's then.
    let w = World::of_models().await;
    w.chat_has("model-small");
    w.next(pause());
    let s = w.send(with("model", "model-other")).await;
    w.follow(&s, &["waiting"]).await;
    let mut said = Vec::new();
    for chat in [json!(null), json!("ask_for_approval")] {
        w.chat_wants(chat);
        let (token, facts) = asked(w.ask("chat.review", review()).await, "tools");
        said.push([facts["whole"].clone(), facts["later"].clone()]);
        let _ = w.choose(&token, Value::Null).await;
    }
    assert_eq!(json!(said), json!([[true, null], [false, "before"]]));

    // The user let all later calls run; those of another model weren't meant.
    let w = World::of_models().await;
    w.next(pause());
    let s = w.send(with("model", "model-other")).await;
    w.follow(&s, &["waiting"]).await;
    let (says, feed) = feeding();
    w.next(says);
    w.allow_all(true).await;
    w.set(|k| {
        let mut all = models();
        all[1]["react_agent"] = json!(true);
        k.models = Some(Answer::json(all));
    });
    a_minute_later().await;
    let step = waiting_step("t-2", "Send Mail", "{}");
    w.store("c-1", json!({"inProgress": false, "thoughts": [step]}));
    feed.chunks(&[json!({"thought": step, "last": true})]);
    drop(feed);
    let now = w.follow(&s, &OVER).await;
    assert_eq!((&now["state"], w.decisions().len()), (&json!("waiting"), 1));
}

#[tokio::test]
async fn the_list_is_kept_for_a_minute_and_for_one_account() {
    let w = World::of_models().await;
    let read = || w.server.heard("/v1/llm_models");
    w.sends(text("c-1")).await;
    w.sends(text("c-1")).await;
    assert_eq!(read(), 1);
    a_minute_later().await;
    w.sends(text("c-1")).await;
    assert_eq!(read(), 2);
    let noor = account(&w.server, "noor");
    w.env.services.codemie.save(noor).unwrap();
    w.sends(text("c-1")).await;
    assert_eq!(read(), 3);
    // All of them, those a page doesn't offer too: an assistant can have one.
    let seen = w.server.seen();
    let asks = seen.iter().filter(|r| r.path() == "/v1/llm_models");
    let all: Vec<_> = asks
        .map(|r| (r.asked("include_all"), r.asked("project_id")))
        .collect();
    assert!(
        all.iter().all(|q| *q == (Some("true".into()), None)),
        "{all:?}"
    );
}

#[tokio::test]
async fn a_tool_that_starts_with_the_message_waits_for_nobody() {
    let config = |on: Value| {
        json!([
            {"id": "features:tool_permissions", "settings": {"enabled": true}},
            {"id": "features:requestHedging", "settings": {"enabled": on}},
        ])
    };
    let quick = json!({"hedging_config": {"provider_tool": {"tool_name": "tide_lookup"}}});
    for (on, waits) in [
        (json!(true), false),
        (json!("?"), false),
        (json!(false), true),
    ] {
        let w = World::with(config(on)).await;
        w.assistant("a-1", "Release Writer", quick.clone());
        assert_eq!(w.waits(text("c-1")).await, waits);
        if waits {
            continue;
        }
        // Only the one a message goes to starts one, not its helpers.
        w.assistant("a-2", "Courier", quick.clone());
        w.assistant("a-1", "Release Writer", json!({"assistant_ids": ["a-2"]}));
        assert!(w.waits(text("c-1")).await);
    }
}

#[tokio::test]
async fn an_assistant_that_runs_elsewhere_isnt_known_by_its_type_alone() {
    for more in [
        json!({"bedrock": {"bedrock_agent_id": "b-1"}}),
        json!({"bedrock_agentcore_runtime": {"runtime_arn": "r-1"}}),
        json!({"bedrock": "?"}),
    ] {
        let w = World::new().await;
        w.assistant("a-1", "Release Writer", more);
        assert!(!w.waits(text("c-1")).await);
    }
    // Empty ones say nothing.
    let w = World::new().await;
    let none = json!({"bedrock": null, "bedrock_agentcore_runtime": {"runtime_arn": null}});
    w.assistant("a-1", "Release Writer", none);
    assert!(w.waits(text("c-1")).await);
}

#[tokio::test]
async fn the_list_of_models_says_on_which_tools_wait() {
    let w = World::of_models().await;
    let waits = async |w: &World| {
        let all = call(&w.env, "models.list", json!({"project": "harbor"}))
            .await
            .unwrap();
        items(&all)
            .map(|m| (m["id"].as_str().unwrap().to_string(), m["waits"].as_bool()))
            .collect::<HashMap<_, _>>()
    };
    let got = waits(&w).await;
    for (id, yes) in [
        ("model-large", true),
        ("model-other", true),
        ("model-small", false),
        ("routes-well", true),
        ("routes-badly", false),
    ] {
        assert_eq!(got[id], Some(yes), "{id}");
    }
}
