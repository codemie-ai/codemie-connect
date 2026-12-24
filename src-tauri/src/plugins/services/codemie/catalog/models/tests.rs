//! On which models tools wait, from the server's list alone.
use super::super::super::testing::{call, signed_in, Answer, Server};
use super::*;

fn list(models: Value) -> List {
    List::of(&models).unwrap_or_else(|_| panic!("no list"))
}

fn plain(name: &str) -> Value {
    json!({"base_name": name, "enabled": true})
}

#[test]
fn only_a_known_model_with_a_clear_no_waits() {
    for (flag, waits) in [
        (json!(null), true),
        (json!(false), true),
        (json!(true), false),
        (json!("false"), false),
        (json!(0), false),
        (json!({}), false),
    ] {
        let mut m = plain("m");
        m["react_agent"] = flag.clone();
        assert_eq!(list(json!([m])).waits("m"), waits, "{flag}");
    }
    let all = list(json!([{"base_name": "m", "deployment_name": "d"}, {"label": "l"}, 7]));
    // By either of its names, and by nothing like them.
    for (name, waits) in [
        ("m", true),
        ("d", true),
        ("M", false),
        ("m ", false),
        ("l", false),
        ("", false),
    ] {
        assert_eq!(all.waits(name), waits, "{name}");
    }
    // Two of one name: one without a gate is enough.
    let two = json!([plain("m"), {"base_name": "x", "deployment_name": "m", "react_agent": true}]);
    assert!(!list(two).waits("m"));
    for odd in [json!({}), json!(null), json!("m")] {
        assert_eq!(List::of(&odd).err().unwrap().code, "server");
    }
}

#[test]
fn a_router_waits_when_all_it_picks_from_do() {
    let bare = |kind: &str, tiers: Value| json!({"base_name": "r", "is_router": true, "router_type": kind, "tiers": tiers});
    let to = |models: &[&str]| {
        let tiers = models.iter().enumerate();
        json!(tiers
            .map(|(i, m)| (i.to_string(), json!({"model": m})))
            .collect::<HashMap<_, _>>())
    };
    let waits = |router: Value| {
        let mut small = plain("small");
        small["react_agent"] = json!(true);
        let other = json!({"base_name": "r2", "is_router": true, "router_type": "switchyard", "tiers": to(&["large"])});
        list(json!([
            router,
            plain("large"),
            small,
            plain("other"),
            other
        ]))
        .waits("r")
    };
    assert!(waits(bare("switchyard", to(&["large", "other"]))));
    for tiers in [
        to(&["large", "small"]),
        to(&["large", "gone"]),
        // It isn't followed into another router.
        to(&["large", "r2"]),
        json!({"simple": {"model": "large"}, "complex": {"label": "L"}}),
        json!({"simple": {"model": "large"}, "complex": null}),
        json!({}),
        json!(null),
        json!("large"),
    ] {
        assert!(!waits(bare("switchyard", tiers.clone())), "{tiers}");
    }
    // A router that is a model for the server itself has the flag of one under another name.
    for (calls, yes) in [
        (json!(true), true),
        (json!(false), false),
        (json!(null), false),
    ] {
        for kind in ["litellm_auto", "next_kind"] {
            let mut router = bare(kind, to(&["large"]));
            router["supports_tools"] = calls.clone();
            assert_eq!(waits(router), yes, "{kind} {calls}");
        }
    }
}

#[test]
fn the_default_is_the_marked_one_or_the_first() {
    let mut second = plain("b");
    assert_eq!(list(json!([plain("a"), second])).defaults, ["a"]);
    second["default_for_categories"] = json!(["chat", "global"]);
    assert_eq!(list(json!([plain("a"), second])).defaults, ["b"]);
    second["default_for_categories"] = json!(["chat"]);
    second["default"] = json!(true);
    assert_eq!(list(json!([plain("a"), second])).defaults, ["b"]);
    let off = json!({"base_name": "off", "enabled": false});
    assert_eq!(list(json!([off, plain("a")])).defaults, ["a"]);
    assert!(list(json!([])).defaults.is_empty());
}

/// A server with projects of their own models.
async fn with_projects() -> Server {
    let whole = json!([
        {"base_name": "large", "deployment_name": "large-1", "default": true},
        {"base_name": "small", "react_agent": true}, {"base_name": "other"},
        {"base_name": "old", "react_agent": true, "status": "deprecated"},
        {"base_name": "off", "react_agent": true, "status": "disabled"},
    ]);
    let of_pier = json!([{"base_name": "large"}, {"base_name": "small", "default": true}]);
    // Its own default is one that nobody can pick any more, so another one is marked.
    let of_quay = json!([
        {"base_name": "large", "default": true, "status": "enabled"},
        {"base_name": "old", "react_agent": true, "status": "deprecated"},
        {"base_name": "off", "react_agent": true, "status": "disabled"},
    ]);
    let of_cove = json!([{"base_name": "other", "default": true}]);
    let fresh = json!([{"base_name": "large", "default": true}, {"base_name": "small"}]);
    Server::codemie_with(move |r| match r.asked("project_id").as_deref() {
        None => Answer::json(whole.clone()),
        Some("pier") => Answer::json(of_pier.clone()),
        Some("quay") => Answer::json(of_quay.clone()),
        Some("cove") => Answer::json(of_cove.clone()),
        Some("closed") => Answer::error(403, "No access"),
        Some("broken") => Answer::error(500, "no"),
        // The usual answer of a test server to a 404 about models is a list.
        Some(_) => Answer::json(fresh.clone()),
    })
    .await
}

/// An assistant of a project runs on the project's default when it has no model of its own.
#[tokio::test]
async fn one_without_a_model_brings_the_default_of_its_project() {
    let server = with_projects().await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let (time, under) = (Duration::from_secs(10), c.generation());
    let all = c.models(None, under, time).await;
    let all = all.unwrap_or_else(|_| panic!("no list"));
    let found = async |project: &str, more: Value| {
        let mut a = json!({"project": project, "is_global": false});
        let own = a.as_object_mut().unwrap();
        own.extend(more.as_object().unwrap().clone());
        let found = loose(c, under, time, &all, &[&a], &[]).await;
        found.map(|l| l.into_iter().map(|l| l.id).collect::<Vec<_>>())
    };
    let small = [Some("small".to_string())];
    // Nobody picked one, and the server doesn't say which will run.
    for none in [
        json!({}),
        json!({"effective_llm_model": null, "llm_model_type": null}),
        json!({"effective_llm_model": "", "llm_model_type": ""}),
        // What its author wrote down can't be used there.
        json!({"effective_llm_model": null, "llm_model_type": "large"}),
    ] {
        assert_eq!(found("pier", none.clone()).await.unwrap(), small, "{none}");
        assert_eq!(found("harbor", none.clone()).await.unwrap(), [], "{none}");
        // One for everybody goes by the server's default.
        let mut shared = none.clone();
        shared["is_global"] = json!(true);
        assert_eq!(found("pier", shared).await.unwrap(), [], "{none}");
    }
    // A default nobody can pick any more runs all the same, and no list marks it. One that is turned
    // off doesn't: the server takes another one.
    let old = [Some("old".to_string())];
    assert_eq!(found("quay", json!({})).await.unwrap(), old);
    let known = json!({"effective_llm_model": "large"});
    assert_eq!(found("quay", known.clone()).await.unwrap(), []);
    // Settings the account may not see could name any.
    assert_eq!(found("closed", json!({})).await.unwrap(), [None]);
    assert_eq!(found("broken", json!({})).await.unwrap_err().code, "server");
    // Where the server says which one runs, no project is read.
    assert_eq!(found("broken", known).await.unwrap(), []);
}

/// Where a pick isn't allowed, a project's default can take its place.
#[tokio::test]
async fn a_pick_brings_the_defaults_of_the_projects() {
    let server = with_projects().await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let time = Duration::from_secs(10);
    let under = c.generation();
    let all = c
        .models(None, under, time)
        .await
        .unwrap_or_else(|_| panic!("no list"));
    let found = async |projects: &[Value], picks: &[&str]| {
        let assistants: Vec<Value> = projects
            .iter()
            .map(|p| json!({"project": p[0], "is_global": p[1], "effective_llm_model": "large"}))
            .collect();
        let assistants: Vec<&Value> = assistants.iter().collect();
        let found = loose(c, under, time, &all, &assistants, picks).await;
        found.map(|l| l.into_iter().map(|l| l.id).collect::<Vec<_>>())
    };
    let small = vec![Some("small".to_string())];
    let pier = json!(["pier", false]);
    let harbor = json!(["harbor", false]);
    assert_eq!(
        found(&[harbor.clone(), pier.clone()], &["large"])
            .await
            .unwrap(),
        small
    );
    // Nothing takes the place of a pick nobody made, or of one in an assistant for everybody.
    assert_eq!(found(std::slice::from_ref(&pier), &[]).await.unwrap(), []);
    assert_eq!(
        found(&[json!(["pier", true])], &["large"]).await.unwrap(),
        []
    );
    assert_eq!(found(&[harbor], &["large"]).await.unwrap(), []);
    // One whose settings the account may not see could have any.
    assert_eq!(
        found(&[json!(["closed", false])], &["large"])
            .await
            .unwrap(),
        [None]
    );
    let failed = found(&[json!(["broken", false])], &["large"]).await;
    assert_eq!(failed.unwrap_err().code, "server");
    // One that a project doesn't offer is replaced there, and its list needn't mark with which.
    let cove = [json!(["cove", false])];
    assert_eq!(found(&cove, &["large"]).await.unwrap(), [None]);
    assert_eq!(found(&cove, &["other"]).await.unwrap(), []);
    let everywhere = [json!(["cove", true])];
    assert_eq!(found(&everywhere, &["large"]).await.unwrap(), []);
}

#[tokio::test]
async fn a_model_that_isnt_a_name_is_unknown() {
    let env = signed_in(&Server::codemie().await, "mira");
    let c = &env.services.codemie;
    let all = list(json!([plain("large")]));
    for (own, want) in [
        (
            json!({"effective_llm_model": "large", "llm_model_type": "gone"}),
            vec![],
        ),
        (
            json!({"effective_llm_model": null, "llm_model_type": "gone"}),
            vec![Some("gone".into())],
        ),
        (
            json!({"effective_llm_model": {"name": "large"}}),
            vec![None],
        ),
        (json!({}), vec![]),
    ] {
        let found = loose(c, 0, Duration::ZERO, &all, &[&own], &[])
            .await
            .unwrap();
        let ids: Vec<Option<String>> = found.into_iter().map(|l| l.id).collect();
        assert_eq!(ids, want, "{own}");
    }
}

#[tokio::test]
async fn a_router_that_is_offered_counts_by_the_whole_list() {
    let route = json!({"base_name": "r", "is_router": true, "router_type": "switchyard",
        "tiers": {"simple": {"model": "hidden"}}});
    let offered = json!([plain("large"), route]);
    let whole = json!([plain("large"), plain("hidden"), route]);
    let server = Server::codemie_with(move |r| match r.asked("include_all").as_deref() {
        Some("false") => Answer::json(offered.clone()),
        _ => Answer::json(whole.clone()),
    })
    .await;
    let env = signed_in(&server, "mira");
    let got = call(&env, "models.list", json!({})).await.unwrap();
    let got: Vec<_> = items(&got)
        .map(|m| (m["id"].clone(), m["waits"].clone()))
        .collect();
    assert_eq!(
        got,
        [(json!("large"), json!(true)), (json!("r"), json!(true))]
    );
}
