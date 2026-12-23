use super::super::super::testing::{account, call, signed_in, Answer, Server};
use super::super::super::PLACES;
use super::*;
use futures_util::future::join_all;
use serde_json::json;

const THING: &str = "/v1/thing";
const USER: &str = "/v1/user";

fn thing() -> Call<'static> {
    Call::new(Method::GET, &["v1", "thing"])
}

/// A server that refuses every call as if the session had ended, and knows whose it is all the same.
async fn refusing() -> Server {
    Server::codemie_with(|_| Answer::error(401, "The tool server said no")).await
}

#[tokio::test]
async fn ten_calls_that_are_refused_ask_once() {
    let server = refusing().await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    // They have every place there is, so the question must not need one.
    let calls = (0..10).map(|i| async move {
        match i < PLACES {
            true => c.json(thing()).await.map(drop),
            false => c.open(thing()).await.map(drop),
        }
    });
    let go = server.hold(USER);
    let asking = async {
        server.hears(THING, 9).await;
        server.hears(USER, 0).await;
        go.notify_one();
    };
    let (said, ()) = tokio::join!(join_all(calls), asking);
    for said in said {
        assert_eq!(said.unwrap_err().code, "permission");
    }
    assert_eq!((server.heard(THING), server.heard(USER)), (10, 1));
    assert!(!c.held().expired);
}

#[tokio::test]
async fn a_session_that_has_ended_ends_at_once() {
    let page = "<!DOCTYPE html><title>Sign in</title>";
    for ended in [
        Answer::error(401, "Authentication failed"),
        // From a sign-in proxy in front of the server.
        Answer::raw(302, "").with("location", "https://sign-in.example.com/start"),
        Answer::raw(403, page).with("content-type", "text/html"),
        // It is known to be a page only once it was read.
        Answer::raw(200, page),
    ] {
        let server = Server::start(move |_| ended.clone()).await;
        let env = signed_in(&server, "mira");
        let c = &env.services.codemie;
        assert_eq!(c.json(thing()).await.unwrap_err().code, "expired");
        assert!(c.held().expired);
        assert_eq!((server.heard(THING), server.heard(USER)), (1, 1));
        let known = call(&env, "account.get", json!({})).await.unwrap();
        assert_eq!(known["state"], "expired");
    }
}

/// Whoever reads the code of a call must not take it for one about the thing it asked for.
#[tokio::test]
async fn a_question_that_is_refused_says_nothing_of_the_call() {
    for (status, said) in [
        (401, "Access denied"),
        (403, "No"),
        (404, "Not found"),
        (429, "Later"),
        (500, "No"),
    ] {
        let server = Server::start(move |r| match r.path() {
            USER => Answer::error(status, said),
            _ => Answer::error(401, "The tool server said no"),
        })
        .await;
        let env = signed_in(&server, "mira");
        let c = &env.services.codemie;
        assert_eq!(c.json(thing()).await.unwrap_err().code, "server", "{said}");
        assert!(!c.held().expired);
    }
}

#[tokio::test]
async fn what_was_said_is_good_for_a_few_seconds() {
    let server = refusing().await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    for (after, asked) in [(Duration::ZERO, 1), (Duration::ZERO, 1), (FRESH, 2)] {
        tokio::time::pause();
        tokio::time::advance(after).await;
        tokio::time::resume();
        assert_eq!(c.open(thing()).await.unwrap_err().code, "permission");
        assert_eq!(server.heard(USER), asked);
    }
}

/// Nobody knows then whether it has ended, so the call only failed.
#[tokio::test]
async fn a_question_without_an_answer_ends_in_time() {
    let server = refusing().await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let _never = server.hold(USER);
    let waiting = async {
        server.hears(USER, 0).await;
        tokio::time::pause();
        tokio::time::advance(TIME).await;
        tokio::time::resume();
    };
    let (said, ()) = tokio::join!(c.open(thing()), waiting);
    assert_eq!(said.unwrap_err().code, "slow");
    assert!(!c.held().expired);
}

#[tokio::test]
async fn an_answer_for_an_older_account_says_nothing_of_the_next() {
    let server = refusing().await;
    let env = signed_in(&server, "nobody");
    let c = &env.services.codemie;
    let go = server.hold(USER);
    let changing = async {
        server.hears(USER, 0).await;
        c.save(account(&server, "noor")).unwrap();
        go.notify_one();
    };
    let (said, ()) = tokio::join!(c.open(thing()), changing);
    assert_eq!(said.unwrap_err().code, "cancelled");
    assert!(!c.held().expired);
}

/// Only a message can have been stopped by what an assistant uses, or for its words.
#[tokio::test]
async fn a_refusal_says_what_it_can_be_about() {
    let server = refusing().await;
    let env = signed_in(&server, "mira");
    let model = ["v1", "assistants", "a-1", "model", "tool-call", "resume"];
    for (path, is_message) in [
        (&model[..4], true),
        (&model[..], true),
        (&model[..3], false),
    ] {
        let call = Call::new(Method::POST, path);
        let f = env.services.codemie.open(call).await.unwrap_err();
        assert_eq!((f.code, f.refused), ("permission", true));
        assert!(f.message.contains("still signed in"), "{}", f.message);
        assert_eq!(f.message.contains("filter"), is_message, "{}", f.message);
    }
}
