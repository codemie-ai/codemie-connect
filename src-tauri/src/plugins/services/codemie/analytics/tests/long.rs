//! Reports that take the server minutes: how long they may, and that nothing else waits for them.
use super::*;

/// AI Attribution for everybody and a long period takes the server minutes.
#[tokio::test]
async fn a_report_that_takes_minutes_comes_through() {
    let n = AtomicUsize::new(0);
    let server = Server::codemie_with(move |r| {
        let answer = Answer::json(json!({"data": {"n": n.fetch_add(1, Ordering::SeqCst)}}));
        match r.path().ends_with("/summaries") {
            true => answer.with("set-cookie", "_oauth2_proxy=mira2; Path=/"),
            // Of the time when it was asked for.
            false => answer.with("set-cookie", "_oauth2_proxy=mira1; Path=/"),
        }
    })
    .await;
    let env = signed_in(&server, "mira");
    let one = || of("ai.overview", json!({}));
    let go = server.hold(OVERVIEW);
    let first = ask(&env, one());
    server.hears(OVERVIEW, 0).await;
    later(200).await;
    // Another answer renews the sign-in meanwhile, and the same question is asked once more.
    ask(&env, of("summary", json!({}))).await.unwrap().unwrap();
    let second = ask(&env, one());
    later(100).await;
    assert!(!first.is_finished() && !second.is_finished());
    go.notify_one();
    let first = first.await.unwrap();
    assert!(first.is_ok(), "{first:?}");
    assert_eq!(second.await.unwrap(), first);
    assert_eq!(server.heard(OVERVIEW), 1);
    // The sign-in that was renewed last is the one in use.
    let session = env.services.codemie.session().unwrap();
    let (_, cookie) = session.account.credential(false).unwrap();
    assert_eq!(cookie, "_oauth2_proxy=mira2");
}

#[tokio::test]
async fn an_answer_that_took_minutes_is_kept_when_nobody_waits() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let one = || of("ai.overview", json!({}));
    let go = server.hold(OVERVIEW);
    let gone = ask(&env, one());
    server.hears(OVERVIEW, 0).await;
    gone.abort();
    later(300).await;
    go.notify_one();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let kept = tokio::time::timeout(Duration::from_secs(5), ask(&env, one()));
    assert_eq!(kept.await.unwrap().unwrap(), Ok(json!(0)));
    assert_eq!(server.heard(OVERVIEW), 1);
}

/// What these ask for comes at once.
async fn come(asked: Vec<tokio::task::JoinHandle<Result<Value, &'static str>>>, why: &str) {
    for one in asked {
        let came = tokio::time::timeout(Duration::from_secs(5), one).await;
        let came = came.expect(why).unwrap();
        assert!(came.is_ok(), "{why}: {came:?}");
    }
}

/// The page asks for four at a time. Whoever then takes a shorter period has given those up, but
/// they go on.
#[tokio::test]
async fn reports_that_were_given_up_dont_hold_up_the_next_two() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let _go = server.hold(OVERVIEW);
    let given_up = many(&env, "ai.overview", 4);
    server.hears(OVERVIEW, 3).await;
    let next = ["ai.efficiency", "ai.tools"].map(|report| ask(&env, of(report, json!({}))));
    come(next.into(), "it waits behind those that were given up").await;
    assert!(given_up.iter().all(|one| !one.is_finished()));
}

#[tokio::test]
async fn nothing_else_waits_behind_those_that_take_minutes() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let go = server.hold(OVERVIEW);
    let long = many(&env, "ai.overview", 7);
    server.hears(OVERVIEW, 3).await;
    // The server answers these two quickly.
    let mut quick = vec![
        ask(&env, json!({"report": "ai.session", "session": "s-1"})),
        ask(&env, json!({"report": "ai.frameworks"})),
        ask(&env, json!({"report": "budgets"})),
    ];
    quick.extend(many(&env, "summary", 4));
    come(quick, "it waits behind the long ones").await;
    assert_eq!(server.heard(OVERVIEW), 6);
    // Nor do they take a place of the calls that aren't reports.
    assert_eq!(env.services.codemie.places.available_permits(), 8);
    for _ in 0..7 {
        go.notify_one();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    come(long, "it was let go").await;
    // And they don't wait behind the others.
    let path = "/v1/analytics/cli-summary";
    let _go = server.hold(path);
    let others = many(&env, "cli.summary", 5);
    server.hears(path, 3).await;
    let long = vec![ask(&env, of("ai.tools", json!({})))];
    come(long, "it waits behind the others").await;
    assert_eq!(server.heard(path), 4);
    assert!(others.iter().all(|one| !one.is_finished()));
}

#[tokio::test]
async fn what_the_server_answers_quickly_isnt_waited_for_that_long() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    for (args, path) in [
        (
            json!({"report": "ai.session", "session": "s-1"}),
            "sessions/s-1",
        ),
        (json!({"report": "ai.frameworks"}), "frameworks"),
    ] {
        let path = format!("/v1/analytics/cli-analytics/{path}");
        let _go = server.hold(&path);
        let one = ask(&env, args);
        server.hears(&path, 0).await;
        later(118).await;
        assert!(!one.is_finished(), "{path}");
        later(3).await;
        let over = tokio::time::timeout(Duration::from_secs(5), one).await;
        assert_eq!(over.unwrap().unwrap(), Err("slow"), "{path}");
    }
}

#[tokio::test]
async fn a_sign_out_ends_the_reports_that_take_minutes() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let _go = server.hold(OVERVIEW);
    let long = many(&env, "ai.overview", 8);
    server.hears(OVERVIEW, 5).await;
    later(300).await;
    assert!(long.iter().all(|one| !one.is_finished()));
    c.sign_out().unwrap();
    for one in long {
        let over = tokio::time::timeout(Duration::from_secs(5), one).await;
        assert_eq!(over.unwrap().unwrap(), Err("signed_out"));
    }
    // Those that waited were never sent, and the places are free for the next account.
    assert_eq!(server.heard(OVERVIEW), 6);
    c.save(account(&server, "noor")).unwrap();
    let next = many(&env, "ai.overview", 6);
    server.hears(OVERVIEW, 11).await;
    let last = server.seen().pop().unwrap();
    assert_eq!(last.header("cookie"), Some("_oauth2_proxy=noor"));
    c.sign_out().unwrap();
    for one in next {
        assert_eq!(one.await.unwrap(), Err("signed_out"));
    }
}
