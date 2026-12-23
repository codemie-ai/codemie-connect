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

    /// Sends it, and finds that nothing goes before a yes. The names of the models that are why.
    async fn asks_first(&self, args: Value) -> Vec<Value> {
        let before = self.messages().len();
        let (token, facts) = asked(self.ask("chat.send", args).await, "tools_unasked");
        assert_eq!(facts["policy"], "auto", "{facts}");
        let _ = self.choose(&token, Value::Null).await;
        assert_eq!(self.messages().len(), before);
        let why = items(&facts["tools"]).filter(|l| l["kind"] == "model");
        why.map(|l| l["name"].clone()).collect()
    }

    async fn just_sends(&self, args: Value) {
        self.next(saying("ok"));
        let s = self.send(args).await;
        self.over(&s).await;
    }
}

#[tokio::test]
async fn a_model_without_a_gate_is_asked_about_wherever_it_comes_from() {
    let small = json!(["Model Small"]);
    // The message's, also when it asks to wait before every tool.
    let w = World::of_models().await;
    let mut strict = with("model", "model-small");
    strict["ask"] = json!(true);
    for args in [with("model", "model-small"), strict] {
        assert_eq!(json!(w.asks_first(args).await), small);
    }
    // The chat's.
    let w = World::of_models().await;
    w.chat_has("model-small");
    assert_eq!(json!(w.asks_first(text("c-1")).await), small);
    // The assistant's own, whatever its author and the server demand.
    let floor = json!({"enabled": true, "min_tool_call_policy": "ask_for_approval"});
    let w = World::of_models_with(floor).await;
    let mut own = locked("ask_for_approval");
    own["effective_llm_model"] = json!("model-small");
    w.assistant("a-1", "Release Writer", own);
    assert_eq!(json!(w.asks_first(text("c-1")).await), small);
    // The one its author wrote down, when the server doesn't say which runs.
    let w = World::of_models().await;
    w.assistant(
        "a-1",
        "Release Writer",
        json!({"llm_model_type": "small-1"}),
    );
    assert_eq!(json!(w.asks_first(text("c-1")).await), small);
    // A helper's, two levels down.
    let w = World::of_models().await;
    w.assistant(
        "a-3",
        "Courier",
        json!({"effective_llm_model": "model-small"}),
    );
    w.assistant("a-2", "Editor", json!({"assistant_ids": ["a-3"]}));
    w.assistant("a-1", "Release Writer", json!({"assistant_ids": ["a-2"]}));
    assert_eq!(json!(w.asks_first(text("c-1")).await), small);
    // The server's default, which takes the place of one that was turned off.
    let w = World::of_models().await;
    w.set(|k| {
        let mut all = models();
        all[0]["default"] = json!(false);
        all[2]["default"] = json!(true);
        k.models = Some(Answer::json(all));
    });
    w.works_with("model-large");
    assert_eq!(json!(w.asks_first(text("c-1")).await), small);
    // One of those a router picks from.
    let w = World::of_models().await;
    assert_eq!(
        json!(w.asks_first(with("model", "routes-badly")).await),
        json!(["Routes Badly"])
    );
    // One the server's list doesn't have.
    let w = World::of_models().await;
    assert_eq!(
        json!(w.asks_first(with("model", "model-gone")).await),
        json!(["model-gone"])
    );
    w.works_with("model-elsewhere");
    assert_eq!(
        json!(w.asks_first(text("c-1")).await),
        json!(["model-elsewhere"])
    );
    // All others ask nothing.
    let w = World::of_models().await;
    w.works_with("model-other");
    w.chat_has("model-large");
    for args in [text("c-1"), with("model", "routes-well")] {
        w.just_sends(args).await;
    }
    assert_eq!(w.messages().len(), 2);
}

#[tokio::test]
async fn an_assistant_without_a_model_is_known_by_its_project() {
    let w = World::of_models().await;
    let of = json!({"project": "harbor", "effective_llm_model": null, "llm_model_type": null});
    w.assistant("a-1", "Release Writer", of.clone());
    w.just_sends(text("c-1")).await;
    // The project gets a default on which nothing waits.
    w.set(|k| {
        let mut all = models();
        all[0]["default"] = json!(false);
        all[2]["default"] = json!(true);
        k.offers = Some(Answer::json(all));
    });
    a_minute_later().await;
    let small = json!(["Model Small"]);
    assert_eq!(json!(w.asks_first(text("c-1")).await), small);
    let page = call(&w.env, "assistants.get", json!({"id": "a-1"}));
    assert_eq!(page.await.unwrap()["policy"], "auto");
    // Also when it is a helper that has none.
    w.assistant("a-2", "Courier", of);
    let writer = json!({"assistant_ids": ["a-2"], "effective_llm_model": "model-large"});
    w.assistant("a-1", "Release Writer", writer);
    assert_eq!(json!(w.asks_first(text("c-1")).await), small);
}

#[tokio::test]
async fn a_yes_to_one_model_isnt_one_to_another() {
    let w = World::of_models().await;
    let (token, _) = asked(
        w.ask("chat.send", with("model", "model-small")).await,
        "tools_unasked",
    );
    w.next(saying("ok"));
    let done = value(w.choose(&token, json!(true)).await);
    w.over(done["stream"].as_str().unwrap()).await;
    w.just_sends(with("model", "model-small")).await;
    w.asks_first(with("model", "routes-badly")).await;
    w.asks_first(with("model", "model-gone")).await;
    // Nor to an assistant that has it at some other time together with other tools.
    w.assistant("a-2", "Courier", locked("auto_approve"));
    w.assistant("a-1", "Release Writer", json!({"assistant_ids": ["a-2"]}));
    w.asks_first(with("model", "model-small")).await;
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
    assert_eq!(
        (&facts["whole"], &facts["unasked"]),
        (&json!(true), &json!(null))
    );
    w.chat_has("model-small");
    let (token, facts) = asked(w.choose(&token, json!({"allow": [0]})).await, "tools");
    assert_eq!(facts["whole"], false);
    let line = json!({"kind": "model", "name": "Model Small"});
    assert_eq!(facts["unasked"][0], line);
    let _ = w.choose(&token, Value::Null).await;
    asked(w.ask("chat.deny", review()).await, "tools_unasked");
    assert_eq!(w.decisions().len(), 0);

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
    w.just_sends(text("c-1")).await;
    w.just_sends(text("c-1")).await;
    assert_eq!(read(), 1);
    a_minute_later().await;
    w.just_sends(text("c-1")).await;
    assert_eq!(read(), 2);
    let noor = account(&w.server, "noor");
    w.env.services.codemie.save(noor).unwrap();
    w.just_sends(text("c-1")).await;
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
async fn a_tool_that_starts_with_the_message_is_asked_about() {
    let config = |on: Value| {
        json!([
            {"id": "features:tool_permissions", "settings": {"enabled": true}},
            {"id": "features:requestHedging", "settings": {"enabled": on}},
        ])
    };
    let quick = json!({"hedging_config": {"provider_tool": {"tool_name": "tide_lookup"}}});
    for (on, asks) in [
        (json!(true), true),
        (json!("?"), true),
        (json!(false), false),
    ] {
        let w = World::with(config(on)).await;
        w.assistant("a-1", "Release Writer", quick.clone());
        if !asks {
            w.just_sends(text("c-1")).await;
            continue;
        }
        let (token, facts) = asked(w.ask("chat.send", text("c-1")).await, "tools_unasked");
        assert_eq!(
            facts["tools"][0],
            json!({"kind": "quick", "name": "tide_lookup"})
        );
        let _ = w.choose(&token, Value::Null).await;
        // Only the one a message goes to starts one, not its helpers.
        w.assistant("a-2", "Courier", quick.clone());
        w.assistant("a-1", "Release Writer", json!({"assistant_ids": ["a-2"]}));
        w.just_sends(text("c-1")).await;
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
        let (_, facts) = asked(w.ask("chat.send", text("c-1")).await, "tools_unasked");
        let line = json!({"kind": "outside", "name": "Release Writer"});
        assert_eq!(facts["tools"][0], line);
    }
    // Empty ones say nothing.
    let w = World::new().await;
    let none = json!({"bedrock": null, "bedrock_agentcore_runtime": {"runtime_arn": null}});
    w.assistant("a-1", "Release Writer", none);
    w.just_sends(text("c-1")).await;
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
