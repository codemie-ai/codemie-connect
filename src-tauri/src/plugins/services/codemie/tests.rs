//! The service's calls, dialogs and account answers, over a server of the test's own.
use super::testing::{all, asked, coming_back, say, signed_in, value, waiting, Answer, Server};
use super::*;
use crate::plugins::host::{ErrorCode, HostError};
use crate::plugins::install;
use crate::plugins::registry::Registry;
use crate::plugins::services::testing::Env;
use crate::plugins::testkit;
use crate::workspace::models::WorkspaceError;
use std::sync::atomic::{AtomicU16, Ordering};

async fn code(env: &Env, id: &str, op: &str, args: Value, on_screen: bool) -> &'static str {
    match request(&env.services, id, op, args, on_screen).await {
        Ok(_) => "ok",
        Err(e) => e.code,
    }
}

#[tokio::test]
async fn each_op_needs_its_grant() {
    let env = Env::new();
    env.plugin(
        "none",
        json!({"network": {"hosts": ["a.example.com"]}}),
        json!([]),
    );
    env.plugin("off", json!({"codemie": {"chat": false}}), json!([]));
    for part in ["chat", "files", "skills", "analytics"] {
        env.plugin(part, json!({"codemie": {part: true}}), json!([]));
    }
    for op in OPS {
        for id in ["none", "off"] {
            assert_eq!(
                code(&env, id, op.name, json!({}), true).await,
                "permission",
                "{}",
                op.name
            );
        }
        for part in ["chat", "files", "skills", "analytics"] {
            let refused = op.part.is_some_and(|p| p != part);
            // An argument nobody knows, so nothing runs: `bad` says that the grant was enough.
            let got = code(&env, part, op.name, json!({"nobody": 1}), true).await;
            assert_eq!(
                got,
                if refused { "permission" } else { "bad" },
                "{part} {}",
                op.name
            );
        }
    }
    assert_eq!(
        code(&env, "chat", "account.password", json!({}), true).await,
        "bad"
    );
    assert_eq!(
        code(&env, "none", "account.password", json!({}), true).await,
        "permission"
    );
    assert_eq!(
        code(&env, "gone", "account.get", json!({}), true).await,
        "not_found"
    );
    for step in [
        answer(&env.services, "none", "x", json!(true)).await,
        peek(&env.services, "none", "x", json!({})).await,
    ] {
        assert_eq!(step.unwrap_err().code, "permission");
    }
}

#[tokio::test]
async fn changing_ops_need_the_page_on_screen() {
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    assert_eq!(
        OPS.iter()
            .filter(|o| o.on_screen)
            .map(|o| o.name)
            .collect::<Vec<_>>(),
        [
            "account.signIn",
            "account.signOut",
            "assistants.favorite",
            "chat.newFolder",
            "chat.send",
            "chat.review",
            "chat.deny",
            "chat.policy",
            "chat.rename",
            "chat.pin",
            "chat.move",
            "chat.rate",
            "chat.clear",
            "chat.remove",
            "chat.share",
            "chat.export",
            "files.pick",
            "files.upload",
            "files.paste",
            "files.save",
            "skills.favorite",
            "skills.install",
            "skills.update",
            "skills.remove",
            "skills.reveal"
        ]
    );
    for op in OPS {
        let got = code(&env, "codemie", op.name, json!({"nobody": 1}), false).await;
        assert_eq!(
            got,
            if op.on_screen { "permission" } else { "bad" },
            "{}",
            op.name
        );
    }
    assert_eq!(
        code(&env, "codemie", "account.get", json!({}), false).await,
        "ok"
    );
}

#[tokio::test]
async fn the_host_half_makes_four_calls_and_no_other() {
    let server = Server::codemie().await;
    let env = signed_in(&server, "mira");
    let four = ["account.get", "chat.list", "chat.running", "analytics.get"];
    let refused = |id: &'static str, op: &'static str, args: Value| {
        let made = env.call_async(id, "codemie.call", json!([op, args]));
        async move { made.await.unwrap_err().code }
    };
    let others = OPS.iter().map(|o| o.name).filter(|op| !four.contains(op));
    for op in others.chain(["account.password"]) {
        let code = refused("codemie", op, json!({})).await;
        assert_eq!(code, ErrorCode::Permission, "{op}");
    }
    // The four need the same part of the grant as from the plugin's page. An argument nobody
    // knows, so nothing runs: `plugin_error` says that the grant was enough.
    let parts = ["chat", "files", "skills", "analytics"];
    env.plugin("none", json!({}), json!([]));
    for part in parts {
        env.plugin(part, json!({"codemie": {part: true}}), json!([]));
    }
    for (op, part) in four
        .into_iter()
        .zip([None, Some("chat"), Some("chat"), Some("analytics")])
    {
        for id in parts.into_iter().chain(["none"]) {
            let enough = id != "none" && part.is_none_or(|part| part == id);
            let code = refused(id, op, json!({"nobody": 1})).await;
            let wanted = if enough {
                ErrorCode::PluginError
            } else {
                ErrorCode::Permission
            };
            assert_eq!(code, wanted, "{id} {op}");
        }
    }
    assert!(server.seen().is_empty(), "nothing left Connect");
}

#[tokio::test]
async fn unknown_arguments_are_refused() {
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    for args in [
        json!({"x": 1}),
        json!([]),
        json!("x"),
        json!(1),
        json!({"origin": null}),
    ] {
        for op in OPS {
            assert_eq!(
                code(&env, "codemie", op.name, args.clone(), true).await,
                "bad",
                "{args}"
            );
        }
    }
    for args in [json!({}), Value::Null] {
        assert_eq!(code(&env, "codemie", "account.get", args, true).await, "ok");
    }
    // What a plugin wrote comes back to it cut short.
    let long = json!({"a".repeat(5000): 1});
    let e = request(&env.services, "codemie", "account.get", long, true)
        .await
        .unwrap_err();
    assert!(e.message.len() < 400, "{}", e.message.len());
}

#[tokio::test]
async fn sign_in_asks_who_you_are_before_it_saves() {
    let server = Server::codemie().await;
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    let s = &env.services;
    let file = s.paths.codemie_account();
    let (token, port) = waiting(&env, &server).await;
    assert_eq!(
        env.opened.all(),
        [format!("{}/v1/auth/login/{port}", server.origin)]
    );
    say(port, &coming_back(port, "mira")).await;
    let (token, facts) = asked(
        peek(s, "codemie", &token, json!({"wait": true})).await,
        "identity",
    );
    assert_eq!(
        facts,
        json!({"name": "Mira Holt", "email": "mira@example.com", "server": server.origin, "other": false})
    );
    // Shown, not saved; and another answer that comes meanwhile isn't the one a yes is for.
    assert!(!file.exists());
    assert_eq!(
        code(&env, "codemie", "account.get", json!({}), true).await,
        "ok"
    );
    assert!(say(port, &coming_back(port, "noor"))
        .await
        .starts_with("HTTP/1.1 302"));
    let now = value(answer(s, "codemie", &token, json!(true)).await);
    assert_eq!(
        now,
        json!({
            "state": "in", "origin": server.origin, "name": "Mira Holt", "username": "mira.h",
            "role": "member",
            "projects": [
                {"name": "harbor", "title": "Harbor", "admin": false},
                {"name": "lighthouse", "title": null, "admin": false},
            ],
            "features": {
                "approvals": true, "webSearch": false, "codeInterpreter": false,
                "favorites": true, "insights": false, "cliInsights": false,
                "attribution": false, "people": false, "routing": false, "headroom": false,
            },
        })
    );
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains("mira") && !saved.contains("noor"));
    // The window and the plugin never see the session.
    assert!(!now.to_string().contains("_oauth2"));
}

#[tokio::test]
async fn account_get_says_what_it_knows() {
    let status = Arc::new(AtomicU16::new(200));
    let now = status.clone();
    let server = Server::start(move |r| {
        let mode = now.load(Ordering::SeqCst);
        match (r.path(), mode) {
            ("/v1/config", 503) => Answer::error(503, "no"),
            ("/v1/config", _) => Answer::json(json!([])),
            (_, 200) => Answer::json(json!({
                "user_id": "u-noor", "name": "Noor Vale", "username": "", "is_admin": null,
                "projects": [{"name": "harbor", "is_project_admin": true}, {"name": null}],
            })),
            (_, code) => Answer::error(code, "no"),
        }
    })
    .await;
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    let s = &env.services;
    let get = || async { request(s, "codemie", "account.get", Value::Null, false).await };
    let out = json!({
        "state": "out", "origin": null, "name": null, "username": null, "role": null,
        "projects": [], "features": {},
    });
    assert_eq!(value(get().await), out);

    // Nothing known yet: a server in trouble is an error, not an empty account.
    s.codemie.save(testing::account(&server, "noor")).unwrap();
    status.store(503, Ordering::SeqCst);
    assert_eq!(get().await.unwrap_err().code, "server");
    status.store(200, Ordering::SeqCst);
    let known = value(get().await);
    assert_eq!(known["role"], "project_admin");
    assert_eq!(known["username"], Value::Null);
    assert_eq!(
        known["projects"],
        json!([{"name": "harbor", "title": null, "admin": true}])
    );
    // Now it answers what it knew last.
    status.store(503, Ordering::SeqCst);
    assert_eq!(value(get().await), known);
    status.store(401, Ordering::SeqCst);
    let ended = value(get().await);
    assert_eq!(ended["state"], "expired");
    assert_eq!(ended["projects"], known["projects"]);
    // And signed in again, it is in.
    status.store(200, Ordering::SeqCst);
    assert_eq!(value(get().await), known);
}

#[tokio::test]
async fn the_strongest_role_is_the_accounts() {
    let person = Arc::new(Mutex::new(Value::Null));
    let now = person.clone();
    let server = Server::start(move |r| match r.path() {
        "/v1/config" => Answer::json(json!([])),
        "/v1/user" => Answer::json(lock(&now).clone()),
        _ => Answer::error(404, "no"),
    })
    .await;
    let env = signed_in(&server, "mira");
    let project = json!([{"name": "harbor", "is_project_admin": true}]);
    for (user, role) in [
        (json!({"is_auditor": false}), "member"),
        (json!({"projects": project}), "project_admin"),
        // An auditor sees what an administrator sees, also with a project of their own.
        (json!({"is_auditor": true, "projects": project}), "auditor"),
        (json!({"is_auditor": true, "is_admin": true}), "admin"),
        (json!({"is_auditor": true, "is_maintainer": true}), "admin"),
        // Only a clear yes counts.
        (json!({"is_auditor": "true"}), "member"),
    ] {
        *lock(&person) = user.clone();
        let get = request(&env.services, "codemie", "account.get", json!({}), false);
        assert_eq!(value(get.await)["role"], role, "{user}");
    }
}

#[tokio::test]
async fn an_auditor_searches_projects() {
    let server = Server::codemie_with(|r| match r.path() {
        "/v1/projects" => Answer::json(json!({"data": [{"name": "harbor"}]})),
        _ => Answer::error(404, "no"),
    })
    .await;
    let env = signed_in(&server, "otto");
    let args = json!({"search": "har"});
    let found = request(&env.services, "codemie", "projects.search", args, false);
    let harbor = json!([{"name": "harbor", "title": null}]);
    assert_eq!(value(found.await), harbor);
}

#[tokio::test]
async fn sign_out_forgets_the_account_and_what_was_read() {
    let server = Server::codemie().await;
    let env = signed_in(&server, "mira");
    let s = &env.services;
    assert_eq!(
        value(request(s, "codemie", "account.get", json!({}), false).await)["name"],
        "Mira Holt"
    );
    let ask = || async { request(s, "codemie", "account.signOut", json!({}), true).await };
    let (token, facts) = asked(ask().await, "sign_out");
    assert_eq!(
        facts,
        json!({"plugin": "codemie plugin", "name": "Mira Holt", "server": server.origin})
    );
    // A no keeps it.
    assert_eq!(
        answer(s, "codemie", &token, Value::Null)
            .await
            .unwrap_err()
            .code,
        "cancelled"
    );
    assert!(s.paths.codemie_account().exists());
    let (token, _) = asked(ask().await, "sign_out");
    let heard = server.seen().len();
    let now = value(answer(s, "codemie", &token, json!(true)).await);
    assert_eq!(now["state"], "out");
    assert_eq!(now["name"], Value::Null);
    assert!(!s.paths.codemie_account().exists());
    assert_eq!(
        value(request(s, "codemie", "account.get", json!({}), false).await),
        now
    );
    let call = api::Call::new(reqwest::Method::GET, &["v1", "user"]);
    assert_eq!(s.codemie.json(call).await.unwrap_err().code, "signed_out");
    assert_eq!(server.seen().len(), heard);
    // Nothing left to ask about.
    assert_eq!(value(ask().await)["state"], "out");
}

#[tokio::test]
async fn a_plugin_turned_off_loses_its_tokens() {
    let server = Server::codemie().await;
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    env.plugin("other", all(), json!([]));
    let s = &env.services;
    let (token, port) = waiting(&env, &server).await;
    // Another plugin going away changes nothing here.
    s.forget("other");
    assert!(say(port, "GET / HTTP/1.1\r\n\r\n")
        .await
        .starts_with("HTTP/1.1 4"));
    let waiter = tokio::spawn({
        let (s, token) = (s.clone(), token.clone());
        async move { peek(&s, "codemie", &token, json!({"wait": true})).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    s.forget("codemie");
    assert_eq!(waiter.await.unwrap().unwrap_err().code, "cancelled");
    assert_eq!(
        answer(s, "codemie", &token, json!(true))
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
    // Turned on again, the old token is still worth nothing, and the listener is gone.
    env.plugin("codemie", all(), json!([]));
    assert_eq!(
        answer(s, "codemie", &token, json!(true))
            .await
            .unwrap_err()
            .code,
        "not_found"
    );
    asked(
        request(s, "codemie", "account.signIn", json!({}), true).await,
        "sign_in",
    );
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_err());
}

/// `Env::plugin` again is what a reload does for every plugin that stays loaded.
#[tokio::test]
async fn another_plugins_change_ends_nothing() {
    let server = Server::codemie().await;
    let env = Env::new();
    let reload = || env.plugin("codemie", all(), json!([]));
    reload();
    let s = env.services.clone();
    let get = || {
        let s = s.clone();
        tokio::spawn(async move { request(&s, "codemie", "account.get", json!({}), false).await })
    };

    // A dialog that waits.
    let (token, port) = waiting(&env, &server).await;
    let waiter = tokio::spawn({
        let s = s.clone();
        async move { peek(&s, "codemie", &token, json!({"wait": true})).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    reload();
    say(port, &coming_back(port, "mira")).await;
    let (token, _) = asked(waiter.await.unwrap(), "identity");

    // A yes that is being carried out.
    let go = server.hold("/v1/user");
    let before = server.heard("/v1/user");
    let yes = tokio::spawn({
        let s = s.clone();
        async move { answer(&s, "codemie", &token, json!(true)).await }
    });
    server.hears("/v1/user", before).await;
    reload();
    go.notify_one();
    assert_eq!(value(yes.await.unwrap())["name"], "Mira Holt");

    // A call.
    let before = server.heard("/v1/user");
    let call = get();
    server.hears("/v1/user", before).await;
    reload();
    go.notify_one();
    assert_eq!(value(call.await.unwrap())["state"], "in");

    // Unloaded meanwhile, though loaded again: the answer is nobody's.
    let before = server.heard("/v1/user");
    let call = get();
    server.hears("/v1/user", before).await;
    s.forget("codemie");
    reload();
    go.notify_one();
    assert_eq!(call.await.unwrap().unwrap_err().code, "cancelled");
}

/// The window was loaded again: nobody can answer the dialog it showed.
#[tokio::test]
async fn a_window_that_starts_again_closes_the_open_dialog() {
    let server = Server::codemie().await;
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    env.plugin("other", all(), json!([]));
    let s = env.services.clone();
    let (token, port) = waiting(&env, &server).await;
    let waiter = tokio::spawn({
        let (s, token) = (s.clone(), token.clone());
        async move { peek(&s, "codemie", &token, json!({"wait": true})).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    s.codemie.window_started();
    assert_eq!(waiter.await.unwrap().unwrap_err().code, "cancelled");
    let e = answer(&s, "codemie", &token, Value::Null)
        .await
        .unwrap_err();
    assert_eq!(e.code, "not_found");
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .is_err());

    // A call of the old window that comes to its dialog only now: closed again.
    let who = caller(&s, "codemie").unwrap();
    s.codemie.window_started();
    let late = s
        .codemie
        .ask("codemie", "sign_out", json!({}), Then::SignOut);
    assert_eq!(current(&s, &who, late).unwrap_err().code, "cancelled");
    // An answer without a dialog hurts nobody (the host half has no window at all).
    let late = Ok(Reply::Value(json!(1)));
    assert_eq!(value(current(&s, &who, late)), json!(1));
    asked(
        request(&s, "other", "account.signIn", json!({}), true).await,
        "sign_in",
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_sign_out_that_failed_can_be_tried_again() {
    use std::os::unix::fs::PermissionsExt;
    let server = Server::codemie().await;
    let env = signed_in(&server, "mira");
    let s = &env.services;
    let file = s.paths.codemie_account();
    let folder = file.parent().unwrap();
    let mode = |mode| {
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let ask = || async { request(s, "codemie", "account.signOut", json!({}), true).await };
    let (token, _) = asked(ask().await, "sign_out");
    mode(0o500);
    let first = answer(s, "codemie", &token, json!(true)).await;
    let again = ask().await;
    mode(0o700);
    assert_eq!(first.unwrap_err().code, "server");
    assert!(file.exists());
    // Out in memory, but the file would sign in again after a restart: that is said, not hidden.
    assert_eq!(again.unwrap_err().code, "server");
    assert_eq!(value(ask().await)["state"], "out");
    assert!(!file.exists());
}

/// Signing out with nobody signed in deletes what an earlier try left. It asks nobody, so it must
/// never end a sign-in that is saved at the same moment.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn a_sign_out_of_nobody_never_ends_a_sign_in_beside_it() {
    let server = Server::codemie().await;
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    let s = env.services.clone();
    for _ in 0..20 {
        s.codemie.sign_out().unwrap();
        let outs: Vec<_> = (0..6)
            .map(|_| {
                let s = s.clone();
                tokio::spawn(async move {
                    for _ in 0..20 {
                        let _ = request(&s, "codemie", "account.signOut", json!({}), true).await;
                    }
                })
            })
            .collect();
        let account = testing::account(&server, "mira");
        let c = s.clone();
        tokio::spawn(async move { c.codemie.save(account).unwrap() })
            .await
            .unwrap();
        for out in outs {
            out.await.unwrap();
        }
        assert!(s.codemie.session().is_ok());
        assert!(s.paths.codemie_account().exists());
    }
}

#[tokio::test]
async fn a_sign_in_that_worked_is_not_said_to_have_failed() {
    let server = Server::start(|r| match r.path() {
        "/v1/user" => Answer::json(json!({
            "user_id": "u-mira", "name": "Mira Holt", "username": "mira.h",
        })),
        _ => Answer::error(503, "no"),
    })
    .await;
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    let s = &env.services;
    let (token, port) = waiting(&env, &server).await;
    say(port, &coming_back(port, "mira")).await;
    let wait = json!({"wait": true});
    let (token, _) = asked(peek(s, "codemie", &token, wait).await, "identity");
    assert_eq!(
        value(answer(s, "codemie", &token, json!(true)).await),
        json!({
            "state": "in", "origin": server.origin, "name": "Mira Holt", "username": "mira.h",
            "role": null, "projects": [], "features": {},
        })
    );
    assert!(s.paths.codemie_account().exists());
    // A page needs more than the name, so asking for the account still says what is wrong.
    assert_eq!(
        code(&env, "codemie", "account.get", json!({}), true).await,
        "server"
    );
}

#[tokio::test]
async fn no_account_is_kept_for_a_plugin_that_is_gone() {
    let server = Server::codemie().await;
    let kit = testkit::env();
    let mut m = testkit::manifest("codemie", "1.0.0");
    m["uses"] = all();
    testkit::local_market(&kit, &[m]);
    testkit::install_agreed(&kit, "codemie");
    let env = Env::at(kit.paths.clone());
    env.plugin("codemie", all(), json!([]));
    let s = &env.services;
    let (token, port) = waiting(&env, &server).await;
    say(port, &coming_back(port, "mira")).await;
    let wait = json!({"wait": true});
    let (token, _) = asked(peek(s, "codemie", &token, wait).await, "identity");
    // Removed while the dialog is open, and not unloaded yet.
    install::remove(&kit.paths, "codemie", false).unwrap();
    let e = answer(s, "codemie", &token, json!(true)).await.unwrap_err();
    assert_eq!(e.code, "cancelled");
    assert!(!kit.paths.codemie_account().exists());
    assert!(s.codemie.session().is_err());
}

#[tokio::test]
async fn removing_the_last_plugin_with_the_grant_signs_out() {
    let server = Server::codemie().await;
    let kit = testkit::env();
    let manifests = ["one", "two", "three"].map(|id| {
        let mut m = testkit::manifest(id, "1.0.0");
        m["uses"] = all();
        m
    });
    testkit::local_market(&kit, &manifests);
    testkit::install_agreed(&kit, "one");
    testkit::install_agreed(&kit, "two");
    let env = Env::at(kit.paths.clone());
    for id in ["one", "two"] {
        env.plugin(id, all(), json!([]));
    }
    let s = &env.services;
    s.codemie.save(testing::account(&server, "mira")).unwrap();
    let file = kit.paths.codemie_account();

    install::remove(&kit.paths, "one", false).unwrap();
    s.forget("one");
    assert!(file.exists());
    assert!(s.codemie.session().is_ok());
    // Turned off: the account stays.
    install::set_enabled(&kit.paths, "two", false).unwrap();
    s.forget("two");
    assert!(s.codemie.session().is_ok());
    // So it does while the data folder, and the list of plugins in it, is away.
    let away = kit.paths.registry().with_extension("away");
    std::fs::rename(kit.paths.registry(), &away).unwrap();
    s.forget("two");
    assert!(s.codemie.session().is_ok());
    std::fs::rename(&away, kit.paths.registry()).unwrap();
    // Removed while it was off, so nothing unloads it.
    install::remove(&kit.paths, "two", false).unwrap();
    assert!(!file.exists());
    assert!(Registry::load(&kit.paths).unwrap().installed.is_empty());

    // Removed while it runs: what is in memory goes too, and is not written again.
    testkit::install_agreed(&kit, "three");
    env.plugin("three", all(), json!([]));
    s.codemie.save(testing::account(&server, "mira")).unwrap();
    install::remove(&kit.paths, "three", false).unwrap();
    s.forget("three");
    assert!(s.codemie.session().is_err());
    assert!(!file.exists());
}

#[test]
fn the_host_half_hears_its_own_six_codes() {
    for (code, host) in [
        ("permission", ErrorCode::Permission),
        ("not_found", ErrorCode::NotFound),
        ("limit", ErrorCode::Limit),
        ("signed_out", ErrorCode::Permission),
        ("expired", ErrorCode::Permission),
        ("unavailable", ErrorCode::Permission),
        ("offline", ErrorCode::Timeout),
        ("slow", ErrorCode::Timeout),
        ("busy", ErrorCode::Limit),
        ("cancelled", ErrorCode::PluginError),
        ("bad", ErrorCode::PluginError),
        ("server", ErrorCode::PluginError),
    ] {
        let fail = Fail::of(code);
        assert_eq!(fail.code, code);
        assert!(!fail.message.is_empty());
        let e = HostError::from(fail.clone());
        assert_eq!(
            (e.code, e.message.as_str()),
            (host, fail.message.as_str()),
            "{code}"
        );
        // The window hears the code itself.
        assert_eq!(WorkspaceError::from(fail).code, code);
    }
}
