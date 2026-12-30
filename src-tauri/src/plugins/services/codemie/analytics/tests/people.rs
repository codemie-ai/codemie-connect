//! People to choose from: who searches for them, and how often the server is asked.
use super::*;

/// People as the server knows them: it searches for those who see everybody, and by username too.
async fn directory() -> Server {
    Server::codemie_with(|r| {
        if r.path() == "/v1/analytics/summaries" {
            return Answer::json(json!({"data": {"n": 1}}));
        }
        let mut users = vec![
            json!({"id": "u-1", "name": "Mira Holt", "email": "mira.holt@example.com", "more": MARK}),
            json!({"id": "u-2", "name": null, "email": "NOOR@example.com"}),
            json!({"id": null, "name": "Nobody at example"}),
        ];
        users.extend((0..80).map(|i| json!({"id": format!("x-{i}"), "name": "Many", "email": null})));
        let session = r.header("cookie").unwrap();
        let everybody = session.ends_with("vera") || session.ends_with("otto");
        if everybody && r.asked("search").as_deref() == Some("mh-77") {
            users.truncate(1);
        }
        Answer::json(json!({"data": {"users": users, "total_count": 83}, "metadata": {}}))
    })
    .await
}

const PEOPLE: &str = "/v1/analytics/users";

#[tokio::test]
async fn people_are_found_by_name_or_address() {
    let server = directory().await;
    let env = signed_in(&server, "mira");
    let people = |args: Value| call(&env, "analytics.people", args);
    let args = json!({"search": " noor@EX ", "projects": ["harbor"], "period": WEEK});
    assert_eq!(
        people(args).await.unwrap(),
        json!([{"id": "u-2", "name": null, "email": "NOOR@example.com"}])
    );
    let seen = server.seen().pop().unwrap();
    assert_eq!(seen.path(), PEOPLE);
    assert_eq!(seen.asked("projects").as_deref(), Some("harbor"));
    assert_eq!(seen.asked("time_period").as_deref(), Some(WEEK));
    // The server doesn't search for most accounts, so their typing asks it once.
    assert_eq!(seen.asked("search"), None);
    for (search, found) in [("holt", 1), ("many", 50), ("zz", 0), ("mh-77", 0)] {
        let got = people(json!({ "search": search })).await.unwrap();
        assert_eq!(got.as_array().unwrap().len(), found, "{search}");
        assert!(!got.to_string().contains(MARK));
    }
    assert_eq!(server.heard(PEOPLE), 2);
    for args in [
        json!({}),
        json!({"search": "a", "period": "x"}),
        json!({"search": "a", "people": []}),
    ] {
        assert_eq!(refused(&env, "analytics.people", args).await, "bad");
    }
}

/// An administrator (Vera) and an auditor (Otto) see everybody. The server searches for them, also
/// by the username it doesn't show.
#[tokio::test]
async fn the_server_searches_for_those_who_see_everybody() {
    let server = directory().await;
    for who in ["vera", "otto"] {
        for known in [true, false] {
            let env = signed_in(&server, who);
            if known {
                env.services.codemie.account().await.unwrap();
            }
            let got = call(&env, "analytics.people", json!({"search": "mh-77"})).await;
            assert_eq!(
                got.unwrap(),
                json!([{"id": "u-1", "name": "Mira Holt", "email": "mira.holt@example.com"}]),
                "{who}"
            );
            let seen = server.seen().pop().unwrap();
            assert_eq!(seen.asked("search").as_deref(), Some("mh-77"));
        }
    }
}

#[tokio::test]
async fn people_do_not_wait_for_reports() {
    let server = directory().await;
    let env = signed_in(&server, "mira");
    let path = "/v1/analytics/summaries";
    let _go = server.hold(path);
    let _asked = many(&env, "summary", 6);
    server.hears(path, 3).await;
    let people = call(&env, "analytics.people", json!({"search": "holt"}));
    let people = tokio::time::timeout(Duration::from_secs(5), people).await;
    assert_eq!(people.unwrap().unwrap().as_array().unwrap().len(), 1);
}

/// Without its user management the server doesn't search, whoever asks: it answers everybody.
#[tokio::test]
async fn a_server_without_user_management_does_not_search() {
    let config = json!([{"id": "features:userManagement", "settings": {"enabled": false}}]);
    let server = Server::with_config(config, |_| {
        let users = json!([{"id": "u-1", "name": "Mira Holt"}, {"id": "u-2", "name": "Noor Vale"}]);
        Answer::json(json!({"data": {"users": users}, "metadata": {}}))
    })
    .await;
    let env = signed_in(&server, "vera");
    let got = call(&env, "analytics.people", json!({"search": "noor"})).await;
    assert_eq!(
        got.unwrap(),
        json!([{"id": "u-2", "name": "Noor Vale", "email": null}])
    );
    let seen = server.seen().pop().unwrap();
    assert_eq!((seen.path(), seen.asked("search")), (PEOPLE, None));
}
