//! What plugins get of assistants, models, data sources and projects, on canned answers in the
//! server's shapes.
use super::super::date;
use super::super::testing::{account, call, refused, signed_in, Answer, Seen, Server, MARK};
use super::*;
use std::sync::Mutex;

/// An assistant as a list has it, with a marker wherever a plugin must not look.
pub(super) fn listed(id: &str) -> Value {
    json!({
        "id": id, "name": "Release Writer", "slug": MARK, "project": "harbor", "type": "codemie",
        "description": "Writes release notes", "icon_url": MARK,
        "created_by": {"id": MARK, "username": MARK, "name": "Mira Holt"},
        "user_abilities": [MARK], "unique_users_count": 12, "unique_likes_count": 3,
        "unique_dislikes_count": 777, "clone_count": 1, "categories": ["engineering", "gone"],
        "is_global": false, "shared": true, "origin": MARK, "marketplace_status": MARK,
        "marketplace_decision_reason": MARK, "is_verified": false, "system_prompt": MARK,
    })
}

/// The same assistant as `assistants.get` reads it.
pub(super) fn detailed() -> Value {
    let secret = json!({"credential_values": [{"key": MARK, "value": MARK}], "url": MARK});
    let mut a = listed("a-1");
    let more = json!({
        "system_prompt": "  You write release notes.\n", "system_prompt_history": [{"system_prompt": MARK}],
        "created_date": null, "updated_date": null,
        "date": "2026-11-02T08:00:00", "update_date": "2026-12-01T10:00:00.120000",
        "llm_model_type": MARK, "effective_llm_model": "model-large", "effective_llm_model_source": MARK,
        "toolkits": [
            {"toolkit": "Git", "label": MARK, "settings_config": true, "settings": secret,
             "is_external": false, "tools": [
                {"name": "list_branches", "label": MARK, "settings": secret, "user_description": MARK},
                {"name": {"value": MARK}, "settings": secret},
                {"label": MARK},
            ]},
            {"toolkit": {"name": MARK}, "settings": secret, "tools": [{"name": "read_page"}]},
            {"settings": secret, "tools": null},
        ],
        "mcp_servers": [
            {"name": "docs", "description": MARK, "enabled": true, "arguments": MARK, "command": MARK,
             "mcp_connect_url": MARK, "mcp_connect_auth_token": MARK, "settings": secret,
             "config": {"command": MARK, "args": [MARK], "env": {MARK: MARK}, "url": MARK,
                        "headers": {"authorization": MARK}, "auth_token": MARK}},
            {"name": [MARK], "config": {"url": MARK}},
            {"name": "old", "enabled": false},
        ],
        "context": [{"context_type": "knowledge_base", "name": "harbor-docs", "id": MARK}, {"name": null}],
        "skill_ids": ["s-1"], "skills": [{"id": "s-1", "name": "Changelog", "description": MARK}],
        "assistant_ids": ["a-2"],
        "nested_assistants": [{"id": "a-2", "name": "Ticket Reader", "slug": MARK, "description": MARK,
            "type": "codemie",
            "toolkits": [{"toolkit": "Tracker", "settings": secret, "tools": [{"name": "create_issue", "settings": secret}]}],
            "mcp_servers": [{"name": "far", "config": {"url": MARK}}]}],
        "conversation_starters": ["Draft the notes", "", null],
        "prompt_variables": [{"key": "team", "description": "Team name", "default_value": MARK, "is_sensitive": true}],
        "tool_permissions": {"tool_call_policy": "ask_for_approval", "allow_override": true},
        "hide_tool_outputs": false, "file_attachment_enabled": null,
        "categories": [{"id": MARK, "name": "Engineering", "description": MARK}],
        "guardrail_assignments": [MARK], "custom_metadata": {MARK: MARK}, "agent_card": {"url": MARK},
    });
    for (key, v) in more.as_object().unwrap() {
        a[key] = v.clone();
    }
    a
}

fn categories() -> Answer {
    Answer::json(json!([
        {"id": "engineering", "name": "Engineering", "description": MARK, "date": MARK},
        {"id": "support", "name": null},
    ]))
}

fn preferences() -> Value {
    json!({
        "user_id": "u-mira", "pinned_assistants": ["a-7"],
        "favorites": {"assistants": ["a-1"], "workflows": ["w-1"], "skills": ["s-1"], "boards": ["b-1"]},
    })
}

/// A server with these assistants in every list.
async fn server(items: Value) -> Server {
    let count = items.as_array().unwrap().len();
    Server::codemie_with(move |r| match r.path() {
        "/v1/assistants/categories" => categories(),
        "/v1/preferences/u-mira" => Answer::json(preferences()),
        "/v1/assistants" => Answer::json(json!({
            "data": items, "pagination": {"page": 1, "per_page": 24, "total": 24 + count, "pages": 2, "more": MARK},
        })),
        "/v1/preferences/u-mira/favorites/assistants" => Answer::json(json!({
            "data": items, "page": 0, "per_page": 24, "total": count, "pages": 1,
        })),
        "/v1/assistants/id/a-1" => Answer::json(detailed()),
        "/v1/assistants/id/a-2" => Answer::json(listed("a-2")),
        "/v1/assistants/id/a-9" => Answer::error(401, "Access denied"),
        _ => Answer::error(404, "Not found"),
    })
    .await
}

fn last(server: &Server, path: &str) -> Seen {
    let seen = server.seen().into_iter().rfind(|r| r.path() == path);
    seen.unwrap_or_else(|| panic!("nobody asked {path}"))
}

#[tokio::test]
async fn an_assistant_card_has_only_its_fields() {
    let bare = json!({
        "id": "a-2", "name": "", "description": null, "project": {"name": MARK}, "created_by": null,
        "unique_users_count": null, "unique_likes_count": MARK, "categories": null, "shared": null,
    });
    let server = server(json!([listed("a-1"), bare, {"name": "nobody"}])).await;
    let env = signed_in(&server, "mira");
    let got = call(
        &env,
        "assistants.list",
        json!({"scope": "project", "page": 1}),
    )
    .await;
    let first = json!({
        "id": "a-1", "name": "Release Writer", "about": "Writes release notes", "project": "harbor",
        "type": "codemie", "by": "Mira Holt", "users": 12, "likes": 3, "copies": 1, "shared": true,
        "global": false, "categories": ["Engineering"], "favorite": true, "icon": false,
    });
    assert_eq!(
        got.unwrap(),
        json!({"items": [first, {
            "id": "a-2", "name": null, "about": null, "project": null, "type": null, "by": null,
            "users": null, "likes": null, "copies": null, "shared": null, "global": null,
            "categories": [], "favorite": false, "icon": false,
        }], "page": 1, "pages": 2, "total": 27})
    );
    let asked = last(&server, "/v1/assistants");
    for (name, value) in [
        ("scope", "visible_to_user"),
        ("minimal_response", "true"),
        ("page", "1"),
        ("per_page", "24"),
    ] {
        assert_eq!(asked.asked(name).as_deref(), Some(value), "{name}");
    }

    // The favourites have another address and flat paging.
    let args = json!({"scope": "favorites", "search": "a&b", "project": "harbor", "category": "engineering"});
    let got = call(&env, "assistants.list", args).await.unwrap();
    assert_eq!(got["items"][0], first);
    assert_eq!(got["items"][1]["favorite"], true);
    assert_eq!(
        (&got["page"], &got["pages"], &got["total"]),
        (&json!(0), &json!(1), &json!(3))
    );
    let asked = last(&server, "/v1/preferences/u-mira/favorites/assistants").query();
    let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
    assert_eq!(
        asked,
        [
            pair("search", "a&b"),
            pair("project", "harbor"),
            pair("categories", "engineering"),
            pair("page", "0"),
            pair("per_page", "24"),
        ]
    );
    assert_eq!(
        call(&env, "assistants.categories", json!({}))
            .await
            .unwrap(),
        json!([{"id": "engineering", "name": "Engineering"}, {"id": "support", "name": null}])
    );
}

#[tokio::test]
async fn a_list_comes_without_what_only_adds_to_it() {
    let server = Server::codemie_with(|r| match r.path() {
        "/v1/assistants" => {
            Answer::json(json!({"data": [listed("a-1")], "pagination": {"page": 0}}))
        }
        _ => Answer::error(500, "no"),
    })
    .await;
    let env = signed_in(&server, "mira");
    let got = call(&env, "assistants.list", json!({"scope": "mine"}))
        .await
        .unwrap();
    // Not known is `null`, not a no.
    assert_eq!(got["items"][0]["favorite"], Value::Null);
    assert_eq!(got["items"][0]["categories"], json!([]));
    assert_eq!((&got["pages"], &got["total"]), (&Value::Null, &Value::Null));
}

#[tokio::test]
async fn the_marketplace_list_always_sends_filters() {
    let server = server(json!([])).await;
    let env = signed_in(&server, "mira");
    for (args, filters, sort) in [
        (json!({}), json!({}), None),
        (
            json!({"search": "  ", "project": null, "sort": null}),
            json!({}),
            None,
        ),
        (json!({"sort": "usage"}), json!({}), Some(("usage", "desc"))),
        (
            json!({"search": " \"},{ü&", "project": "harbor", "category": "engineering", "sort": "name"}),
            json!({"search": "\"},{ü&", "project": ["harbor"], "categories": ["engineering"]}),
            Some(("name", "asc")),
        ),
    ] {
        let mut args = args;
        args["scope"] = json!("marketplace");
        call(&env, "assistants.list", args).await.unwrap();
        let asked = last(&server, "/v1/assistants");
        assert_eq!(asked.asked("scope").as_deref(), Some("marketplace"));
        assert_eq!(asked.filters(), filters);
        assert_eq!(asked.asked("sort_by").as_deref(), sort.map(|s| s.0));
        assert_eq!(asked.asked("sort_order").as_deref(), sort.map(|s| s.1));
    }
}

#[tokio::test]
async fn scope_words_are_fixed() {
    let server = server(json!([])).await;
    let env = signed_in(&server, "mira");
    for (word, scope) in [
        ("project", "visible_to_user"),
        ("marketplace", "marketplace"),
        ("mine", "created_by_user"),
    ] {
        // Whatever a user types stays text in the filters.
        let args =
            json!({"scope": word, "search": "all\",\"scope\":\"all", "project": "all&scope=all"});
        call(&env, "assistants.list", args).await.unwrap();
        let asked = last(&server, "/v1/assistants");
        let scopes: Vec<_> = asked
            .query()
            .into_iter()
            .filter(|(k, _)| k == "scope")
            .collect();
        assert_eq!(scopes, [("scope".to_string(), scope.to_string())]);
        assert_eq!(
            asked.filters(),
            json!({"search": "all\",\"scope\":\"all", "project": ["all&scope=all"]})
        );
    }
    let before = server.seen().len();
    let long = "a".repeat(400);
    for args in [
        json!({}),
        json!({"scope": "all"}),
        json!({"scope": "visible_to_user"}),
        json!({"scope": "Marketplace"}),
        json!({"scope": ["project"]}),
        json!({"scope": "project", "ids": ["a-1"]}),
        json!({"scope": "project", "sort": "name"}),
        json!({"scope": "marketplace", "sort": "likes"}),
        json!({"scope": "project", "project": " "}),
        json!({"scope": "project", "category": "a/b"}),
        json!({"scope": "project", "page": -1}),
        json!({"scope": "project", "page": 1.5}),
        json!({"scope": "project", "search": long}),
        json!({"scope": "project", "per_page": 5}),
        json!({"ids": ["a-1"], "page": 0}),
        json!({"ids": ["../a"]}),
        json!({"ids": vec!["a"; 51]}),
    ] {
        assert_eq!(refused(&env, "assistants.list", args).await, "bad");
    }
    assert_eq!(server.seen().len(), before);
}

#[tokio::test]
async fn assistants_by_id_come_in_the_order_asked() {
    let server = server(json!([listed("a-3"), listed("a-1"), listed("other")])).await;
    let env = signed_in(&server, "mira");
    let args = json!({"ids": ["a-1", "gone", "a-3", "a-1"]});
    let got = call(&env, "assistants.list", args).await.unwrap();
    let ids: Vec<_> = got["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].clone())
        .collect();
    assert_eq!(ids, ["a-1", "a-3"]);
    assert_eq!(
        (&got["page"], &got["pages"], &got["total"]),
        (&json!(0), &json!(1), &json!(2))
    );
    let asked = last(&server, "/v1/assistants");
    assert_eq!(asked.asked("scope").as_deref(), Some("all"));
    assert_eq!(asked.asked("minimal_response").as_deref(), Some("true"));
    assert_eq!(asked.asked("per_page").as_deref(), Some("3"));
    assert_eq!(asked.filters(), json!({"id": ["a-1", "gone", "a-3"]}));
    // No ids would be no filter: everything.
    let before = server.heard("/v1/assistants");
    let got = call(&env, "assistants.list", json!({"ids": []}))
        .await
        .unwrap();
    assert_eq!(got, json!({"items": [], "page": 0, "pages": 0, "total": 0}));
    assert_eq!(server.heard("/v1/assistants"), before);
}

#[tokio::test]
async fn details_drop_every_setting() {
    let server = server(json!([])).await;
    let env = signed_in(&server, "mira");
    let got = call(&env, "assistants.get", json!({"id": "a-1"}))
        .await
        .unwrap();
    assert!(!got.to_string().contains(MARK), "{got}");
    assert_eq!(
        got,
        json!({
            "id": "a-1", "name": "Release Writer", "about": "Writes release notes", "project": "harbor",
            "type": "codemie", "by": "Mira Holt", "users": 12, "likes": 3, "copies": 1, "shared": true,
            "global": false, "categories": ["Engineering"], "favorite": true, "icon": false,
            "instructions": "  You write release notes.\n", "model": "model-large",
            "starters": ["Draft the notes"],
            "tools": [{"kit": "Git", "tools": ["list_branches"]}, {"kit": null, "tools": ["read_page"]}],
            "mcp": ["docs"], "sources": [{"name": "harbor-docs", "kind": "knowledge_base"}],
            "skills": [{"id": "s-1", "name": "Changelog"}], "helpers": [{"id": "a-2", "name": "Ticket Reader", "icon": false}],
            "variables": [{"key": "team", "about": "Team name"}],
            "policy": "ask", "policyLocked": false, "hidesSteps": false, "takesFiles": true,
            "created": "2026-11-02T08:00:00Z", "updated": "2026-12-01T10:00:00.120Z",
        })
    );
    assert_eq!(
        refused(&env, "assistants.get", json!({"id": "a-9"})).await,
        "permission"
    );
    assert_eq!(
        refused(&env, "assistants.get", json!({"id": "a-0"})).await,
        "not_found"
    );
    for args in [json!({}), json!({"id": "../user"}), json!({"id": 1})] {
        assert_eq!(refused(&env, "assistants.get", args).await, "bad");
    }
}

/// A server that keeps the preferences it is given, `null` before the first; and those.
async fn keeping(now: Value) -> (Server, Arc<Mutex<Value>>) {
    let kept = Arc::new(Mutex::new(now));
    let held = kept.clone();
    let server = Server::codemie_with(move |r| {
        assert_eq!(r.path(), "/v1/preferences/u-mira");
        let mut held = held.lock().unwrap();
        if r.method == "PUT" {
            let body: Value = serde_json::from_slice(&r.body).unwrap();
            if held.is_null() {
                *held = json!({"user_id": "u-mira"});
            }
            for (key, v) in body.as_object().unwrap() {
                held[key] = v.clone();
            }
        } else if held.is_null() {
            return Answer::error(404, "Nothing is kept yet");
        }
        Answer::json(held.clone())
    })
    .await;
    (server, kept)
}

#[tokio::test]
async fn favourites_are_read_changed_and_written_back() {
    let (server, kept) = keeping(preferences()).await;
    let env = signed_in(&server, "mira");
    let mark = |id: &str, on: bool| json!({"id": id, "on": on});
    let got = call(&env, "assistants.favorite", mark("a-2", true)).await;
    assert_eq!(got.unwrap(), json!({"on": true}));
    let mut want = preferences();
    want["favorites"]["assistants"] = json!(["a-1", "a-2"]);
    assert_eq!(*kept.lock().unwrap(), want);
    // Only the lists that change are sent.
    let sent: Value = serde_json::from_slice(&server.seen().last().unwrap().body).unwrap();
    assert_eq!(sent, json!({"favorites": want["favorites"]}));
    let got = call(&env, "assistants.favorite", mark("a-1", false)).await;
    assert_eq!(got.unwrap(), json!({"on": false}));
    let got = call(&env, "skills.favorite", mark("s-2", true)).await;
    assert_eq!(got.unwrap(), json!({"on": true}));
    want["favorites"]["assistants"] = json!(["a-2"]);
    want["favorites"]["skills"] = json!(["s-1", "s-2"]);
    assert_eq!(*kept.lock().unwrap(), want);
    // As it is already: nothing to write.
    let before = server.seen().len();
    call(&env, "assistants.favorite", mark("a-2", true))
        .await
        .unwrap();
    assert_eq!(server.seen().len(), before + 1);
    assert_eq!(
        refused(&env, "assistants.favorite", mark("a/2", true)).await,
        "bad"
    );
    assert_eq!(
        refused(&env, "assistants.favorite", json!({"id": "a-2"})).await,
        "bad"
    );

    // Nobody's preferences yet.
    let (server, kept) = keeping(Value::Null).await;
    let env = signed_in(&server, "mira");
    call(&env, "assistants.favorite", mark("a-1", true))
        .await
        .unwrap();
    assert_eq!(
        kept.lock().unwrap()["favorites"],
        json!({"assistants": ["a-1"], "workflows": [], "skills": []})
    );
}

/// The sign-in provider says how a user is called, often by an e-mail address.
#[tokio::test]
async fn favourites_go_to_whatever_id_the_user_has() {
    let server = Server::codemie_with(|_| Answer::json(preferences())).await;
    let env = signed_in(&server, "mira");
    let long = "ü".repeat(200);
    let part = "%C3%BC".repeat(200);
    for (id, path) in [
        ("mira.holt@example.com", Some("mira.holt%40example.com")),
        ("idp|mira/holt", Some("idp%7Cmira%2Fholt")),
        (long.as_str(), Some(part.as_str())),
        (format!("{long}ü").as_str(), None),
        ("mira\nholt", None),
    ] {
        let user = json!({"user_id": id, "name": "Mira Holt"});
        let cookies = [("_oauth2_proxy", "mira")];
        let account = Account::sample(&server.origin, &cookies, None, &user);
        env.services.codemie.save(account).unwrap();
        let before = server.seen().len();
        let args = json!({"id": "a-2", "on": true});
        let marked = call(&env, "assistants.favorite", args).await;
        assert_eq!(
            marked.map_err(|f| f.code).err(),
            path.map_or(Some("server"), |_| None)
        );
        let seen: Vec<_> = server.seen().split_off(before);
        let paths: Vec<_> = seen.iter().map(|r| (r.method.as_str(), r.path())).collect();
        let path = path.map(|part| format!("/v1/preferences/{part}"));
        let wanted = path
            .iter()
            .flat_map(|path| ["GET", "PUT"].map(|m| (m, path.as_str())));
        assert_eq!(paths, wanted.collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn two_quick_favourites_both_stay() {
    let (server, kept) = keeping(preferences()).await;
    let env = signed_in(&server, "mira");
    let all = ["a-2", "a-3", "a-4", "a-5"].map(|id| {
        let args = json!({"id": id, "on": true});
        call(&env, "assistants.favorite", args)
    });
    let skill = call(&env, "skills.favorite", json!({"id": "s-2", "on": true}));
    let (all, skill) = tokio::join!(futures_util::future::join_all(all), skill);
    assert!(all.iter().chain([&skill]).all(Result::is_ok));
    let kept = kept.lock().unwrap();
    assert_eq!(kept["favorites"]["assistants"].as_array().unwrap().len(), 5);
    assert_eq!(kept["favorites"]["skills"], json!(["s-1", "s-2"]));
}

#[tokio::test]
async fn preferences_connect_cannot_read_are_not_overwritten() {
    for (answer, code) in [
        (Answer::error(500, "no"), "server"),
        (
            Answer::error(403, "This feature is not available"),
            "unavailable",
        ),
        (Answer::raw(200, ""), "server"),
        (Answer::json(json!([])), "server"),
        // Only CodeMie itself can say that there are none yet.
        (Answer::raw(404, ""), "server"),
        (Answer::raw(404, "no route"), "server"),
        (
            Answer::raw(404, "<html>").with("content-type", "text/html"),
            "server",
        ),
        (Answer::json(json!({})), "server"),
        (Answer::json(json!({"user_id": "u-mira"})), "server"),
        (Answer::json(json!({"favorites": null})), "server"),
        (Answer::json(json!({"favorites": "a-1"})), "server"),
        (
            Answer::json(json!({"favorites": {"assistants": {"a-1": true}}})),
            "server",
        ),
    ] {
        let server = Server::codemie_with(move |_| answer.clone()).await;
        let env = signed_in(&server, "mira");
        let args = json!({"id": "a-2", "on": true});
        assert_eq!(refused(&env, "assistants.favorite", args).await, code);
        assert!(server.seen().iter().all(|r| r.method == "GET"));
    }
}

/// A list nobody wrote yet is empty, whatever the server says about that.
#[tokio::test]
async fn no_favourites_yet_is_an_empty_page() {
    let server = Server::codemie().await;
    let env = signed_in(&server, "mira");
    let args = json!({"scope": "favorites"});
    let empty = json!({"items": [], "page": 0, "pages": 0, "total": 0});
    for op in ["assistants.list", "skills.list"] {
        assert_eq!(call(&env, op, args.clone()).await.unwrap(), empty, "{op}");
        let mut next = args.clone();
        next["page"] = json!(1);
        assert_eq!(call(&env, op, next).await.unwrap()["page"], 1);
    }
    let server = Server::codemie_with(|_| Answer::error(503, "no")).await;
    let env = signed_in(&server, "mira");
    assert_eq!(refused(&env, "assistants.list", args).await, "server");
}

/// What an account's preferences say goes back to that account only.
#[tokio::test]
async fn a_favourite_is_never_written_to_another_account() {
    let (server, _) = keeping(preferences()).await;
    let env = signed_in(&server, "mira");
    let go = server.hold("/v1/preferences/u-mira");
    let s = env.services.clone();
    let marking = tokio::spawn(async move { mark(&s.codemie, "assistants", "a-2", true).await });
    server.hears("/v1/preferences/u-mira", 0).await;
    // Signed in anew as the same person, on another server for all Connect knows.
    env.services.codemie.save(account(&server, "mira")).unwrap();
    go.notify_one();
    assert_eq!(marking.await.unwrap().unwrap_err().code, "cancelled");
    assert!(server.seen().iter().all(|r| r.method == "GET"));
}

/// One that still waits for its turn belongs to the account it was asked for.
#[tokio::test]
async fn a_waiting_favourite_stays_with_its_account() {
    let server = Server::codemie_with(|r| match r.method.as_str() {
        "GET" => Answer::json(preferences()),
        _ => Answer::json(json!({})),
    })
    .await;
    let env = signed_in(&server, "mira");
    let go = server.hold("/v1/preferences/u-mira");
    let mark = |id: &'static str| {
        let s = env.services.clone();
        tokio::spawn(async move { mark(&s.codemie, "assistants", id, true).await })
    };
    let first = mark("a-2");
    server.hears("/v1/preferences/u-mira", 0).await;
    let second = mark("a-3");
    tokio::time::sleep(Duration::from_millis(50)).await;
    env.services.codemie.save(account(&server, "noor")).unwrap();
    go.notify_one();
    for marking in [first, second] {
        assert_eq!(marking.await.unwrap().unwrap_err().code, "cancelled");
    }
    assert_eq!(server.heard("/v1/preferences/u-noor"), 0);
    assert!(server.seen().iter().all(|r| r.method == "GET"));
}

/// The lists of an answer can be long, and nothing here looks through one for each thing of another.
#[tokio::test]
async fn long_lists_take_a_moment() {
    const MANY: usize = 30_000;
    let id = |i: usize| format!("{i}");
    let ids: Vec<String> = (0..MANY).map(id).collect();
    let mut card = listed("a-1");
    card["categories"] = json!(ids);
    let named: Vec<Value> = (0..MANY)
        .map(|i| json!({"id": id(MANY - i), "name": "One"}))
        .collect();
    let mut long = listed("a-2");
    long["assistant_ids"] = json!(ids);
    long["nested_assistants"] = json!(named);
    let server = Server::codemie_with(move |r| match r.path() {
        "/v1/assistants" => Answer::json(json!({"data": [card]})),
        "/v1/assistants/categories" => Answer::json(json!(named)),
        "/v1/assistants/id/a-2" => Answer::json(long.clone()),
        _ => Answer::error(404, "Not found"),
    })
    .await;
    let env = signed_in(&server, "mira");
    let before = std::time::Instant::now();
    let got = call(&env, "assistants.list", json!({"scope": "mine"})).await;
    let categories = got.unwrap()["items"][0]["categories"].clone();
    assert_eq!(categories.as_array().unwrap().len(), MANY - 1);
    policy::tests::policy_of(&env.services.codemie, "a-2")
        .await
        .unwrap();
    let took = before.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");
}

#[tokio::test]
async fn models_that_make_pictures_are_another_list() {
    let server = Server::codemie_with(|r| match r.path() {
        "/v1/llm_models/image_generation" => Answer::json(json!([
            {"base_name": "painter", "label": "Painter", "enabled": true, "default": true,
             "deployment_name": MARK, "supports_image_generation": true, "cost": {"input": 777}},
            {"base_name": "sketcher", "multimodal": true}, {"base_name": "off", "enabled": false},
        ])),
        "/v1/llm_models" => Answer::json(json!([])),
        _ => Answer::error(404, "Not found"),
    })
    .await;
    let env = signed_in(&server, "mira");
    let makes = json!({"makes": "images", "project": "harbor"});
    assert_eq!(
        call(&env, "models.list", makes).await.unwrap(),
        json!([
            {"id": "painter", "name": "Painter", "default": true, "images": false, "waits": true},
            {"id": "sketcher", "name": "sketcher", "default": false, "images": true, "waits": true},
        ])
    );
    let asked = last(&server, "/v1/llm_models/image_generation");
    assert_eq!(asked.asked("project_id").as_deref(), Some("harbor"));
    assert_eq!(server.heard("/v1/llm_models"), 0);
    // The chat models, as ever.
    call(&env, "models.list", json!({"makes": null}))
        .await
        .unwrap();
    assert_eq!(server.heard("/v1/llm_models"), 1);
    for makes in [json!("sounds"), json!(true), json!("")] {
        let args = json!({ "makes": makes });
        assert_eq!(refused(&env, "models.list", args).await, "bad");
    }
    // A server that has none, or doesn't know the question.
    for (answer, want) in [
        (Answer::json(json!([])), Ok(json!([]))),
        (Answer::error(404, "Not found"), Ok(json!([]))),
        (Answer::error(500, "no"), Err("server")),
        (Answer::json(json!({})), Err("server")),
    ] {
        let server = Server::codemie_with(move |_| answer.clone()).await;
        let env = signed_in(&server, "mira");
        let got = call(&env, "models.list", json!({"makes": "images"})).await;
        assert_eq!(got.map_err(|f| f.code), want);
    }
}

#[tokio::test]
async fn models_sources_and_projects_have_only_their_fields() {
    let server = Server::codemie_with(|r| match r.path() {
        "/v1/llm_models" => Answer::json(json!([
            {"base_name": "model-large", "deployment_name": MARK, "label": "Model Large", "multimodal": true,
             "enabled": true, "default": true, "cost": {"input": 777}, "features": {MARK: true}},
            {"base_name": "model-auto", "is_router": true, "enabled": true, "tiers": {"simple": {"model": MARK}}},
            {"base_name": "model-off", "enabled": false}, {"label": MARK},
        ])),
        "/v1/assistants/context" => Answer::json(json!([
            {"id": "ds-1", "name": "harbor-docs", "context_type": "knowledge_base", "more": MARK},
            {"id": "ds-2", "name": null, "context_type": {"x": MARK}},
        ])),
        "/v1/projects" => Answer::json(json!({
            "data": (0..30).map(|i| json!({
                "name": format!("p{i}"), "display_name": if i == 0 { json!("Harbor") } else { Value::Null },
                "description": MARK, "created_by": MARK, "user_count": 777, "counters": {MARK: 1},
            })).collect::<Vec<_>>(),
            "pagination": {"total": 30},
        })),
        _ => Answer::error(404, "Not found"),
    })
    .await;
    let env = signed_in(&server, "mira");
    assert_eq!(
        call(&env, "models.list", json!({"project": "har&bor"}))
            .await
            .unwrap(),
        json!([
            {"id": "model-large", "name": "Model Large", "default": true, "images": true, "waits": true},
            {"id": "model-auto", "name": "model-auto", "default": false, "images": false, "waits": false},
        ])
    );
    // First those to offer; the whole list only tells what a router picks from.
    let seen = server.seen();
    let asked = seen.iter().filter(|r| r.path() == "/v1/llm_models");
    let asked: Vec<_> = asked
        .map(|r| (r.asked("project_id"), r.asked("include_all")))
        .collect();
    let said = |word: &str| Some(word.to_string());
    let want = [(said("har&bor"), said("false")), (None, said("true"))];
    assert_eq!(asked, want);
    call(&env, "models.list", json!({"project": null}))
        .await
        .unwrap();
    assert_eq!(last(&server, "/v1/llm_models").asked("project_id"), None);

    assert_eq!(
        call(&env, "sources.list", json!({"project": "harbor"}))
            .await
            .unwrap(),
        json!([
            {"id": "ds-1", "name": "harbor-docs", "kind": "knowledge_base"},
            {"id": "ds-2", "name": null, "kind": null},
        ])
    );
    let asked = last(&server, "/v1/assistants/context");
    assert_eq!(asked.asked("project_name").as_deref(), Some("harbor"));
    assert_eq!(asked.asked("completed_only").as_deref(), Some("true"));
    for args in [json!({}), json!({"project": null}), json!({"project": ""})] {
        assert_eq!(refused(&env, "sources.list", args).await, "bad");
    }

    let got = call(&env, "projects.search", json!({"search": "p"}))
        .await
        .unwrap();
    assert_eq!(got.as_array().unwrap().len(), 20);
    assert_eq!(got[0], json!({"name": "p0", "title": "Harbor"}));
    assert_eq!(got[1], json!({"name": "p1", "title": null}));
    assert_eq!(
        last(&server, "/v1/projects").asked("search").as_deref(),
        Some("p")
    );
    assert_eq!(refused(&env, "projects.search", json!({})).await, "bad");
}

/// A server without user management has no list of projects, but the user's own.
#[tokio::test]
async fn projects_are_found_without_user_management() {
    let server = Server::codemie_with(|r| match r.path() {
        "/v1/projects" => Answer::error(400, "It isn't managed here"),
        _ => Answer::error(404, "Not found"),
    })
    .await;
    let env = signed_in(&server, "mira");
    let harbor = json!({"name": "harbor", "title": "Harbor"});
    let house = json!({"name": "lighthouse", "title": null});
    for (search, want) in [
        ("", json!([harbor, house])),
        ("HARB", json!([harbor])),
        (" house ", json!([house])),
        ("pier", json!([])),
    ] {
        let got = call(&env, "projects.search", json!({"search": search})).await;
        assert_eq!(got.unwrap(), want, "{search}");
    }
    // Any other failure stays one.
    let server = Server::codemie_with(|_| Answer::error(500, "no")).await;
    let env = signed_in(&server, "mira");
    let args = json!({"search": "h"});
    assert_eq!(refused(&env, "projects.search", args).await, "server");
}

#[test]
fn dates_without_a_zone_are_utc() {
    for (said, want) in [
        ("2026-10-02T08:15:00", Some("2026-10-02T08:15:00Z")),
        (
            "2026-11-20T14:02:11.120000",
            Some("2026-11-20T14:02:11.120Z"),
        ),
        ("2026-11-20 14:02:11", Some("2026-11-20T14:02:11Z")),
        ("2026-12-06T09:00:00+02:00", Some("2026-12-06T07:00:00Z")),
        ("2026-12-06T09:00:00Z", Some("2026-12-06T09:00:00Z")),
        ("2026-12-06", Some("2026-12-06T00:00:00Z")),
        ("", None),
        ("yesterday", None),
    ] {
        assert_eq!(date(&json!(said)).as_deref(), want, "{said}");
    }
    assert_eq!(date(&Value::Null), None);
    assert_eq!(date(&json!(1_700_000_000)), None);
}
