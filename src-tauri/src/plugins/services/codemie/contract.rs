//! What the window is asked to show: every kind of dialog, from real calls. The window's tests and
//! its stand-in in the browser read the same file.
use super::testing::{all, asked, coming_back, say, waiting, wanted_kinds, Server, SERVER};
use super::*;
use crate::plugins::services::testing::Env;
use crate::plugins::testkit;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The dialogs about the account, from the first sign-in to the sign-out.
async fn of_the_account() -> Vec<(&'static str, Value)> {
    let server = Server::codemie().await;
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    let s = &env.services;
    let asks = async |op: &'static str, kind: &str| {
        let (token, facts) = asked(request(s, "codemie", op, json!({}), true).await, kind);
        let _ = answer(s, "codemie", &token, Value::Null).await;
        facts
    };
    let mut all = vec![("sign_in", asks("account.signIn", "sign_in").await)];
    let (token, _) = asked(
        request(s, "codemie", "account.signIn", json!({}), true).await,
        "sign_in",
    );
    let there = json!({"address": server.origin});
    let (token, facts) = asked(answer(s, "codemie", &token, there).await, "sign_in_wait");
    all.push(("sign_in_wait", facts));
    say(env.opened.port(), &coming_back(env.opened.port(), "mira")).await;
    let wait = json!({"wait": true});
    let (token, facts) = asked(peek(s, "codemie", &token, wait.clone()).await, "identity");
    all.push(("identity", facts));
    answer(s, "codemie", &token, json!(true)).await.unwrap();
    all.push(("sign_out", asks("account.signOut", "sign_out").await));
    // Once more, as somebody else.
    s.codemie.sign_out().unwrap();
    all.push(("sign_in:again", asks("account.signIn", "sign_in").await));
    let (token, port) = waiting(&env, &server).await;
    say(port, &coming_back(port, "noor")).await;
    let (_, facts) = asked(peek(s, "codemie", &token, wait).await, "identity");
    all.push(("identity:other", facts));
    for (_, facts) in &mut all {
        testkit::pin_paths(facts, &[(Path::new(&server.origin), SERVER)]);
    }
    all
}

#[tokio::test]
async fn contract_fixtures_match_the_real_dialogs() {
    let mut all: BTreeMap<&str, Value> = BTreeMap::new();
    for part in [
        of_the_account().await,
        chat::tests::facts::all().await,
        install::tests::facts::all().await,
    ] {
        for (name, facts) in part {
            assert!(all.insert(name, facts).is_none(), "{name} twice");
        }
    }
    // One of each kind that the window can show (`<kind>`), beside other forms (`<kind>:<form>`).
    let kinds: BTreeSet<&str> = all.keys().copied().filter(|n| !n.contains(':')).collect();
    let forms = all.keys().map(|name| name.split(':').next().unwrap());
    assert_eq!(forms.collect::<BTreeSet<_>>(), kinds);
    let known = wanted_kinds();
    assert_eq!(kinds, known.iter().map(String::as_str).collect());
    testkit::contract_fixture("codemie-dialogs.json", &json!(all));
}
