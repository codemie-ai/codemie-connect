//! Whether the tools of an assistant and its helpers wait for a yes.
use super::super::tests::listed;
use super::*;
use crate::plugins::services::codemie::testing::{account, all, call, signed_in, Answer, Server};
use crate::plugins::services::testing::Env;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// What applies, whether that is locked, and the floor.
type Known = (Policy, bool, Policy);

/// Reads all of it, for a message that asks for nothing stricter than usual.
pub(in super::super) async fn policy_of(c: &Codemie, assistant: &str) -> Result<Known, Fail> {
    let crew = Crew::read(c, assistant, c.generation()).await?;
    let tree = crew.with(c, [None, None]).await?;
    let applied = tree.applied(tree.own().max(Policy::Smart));
    Ok((applied.policy, applied.locked, applied.floor))
}

/// `/v1/config` with this about tool approvals; `Null`: the server doesn't have them.
fn config(settings: &Value) -> Answer {
    Answer::json(match settings {
        Value::Null => json!([{"id": "features:favorites", "settings": {"enabled": true}}]),
        settings => json!([{"id": "features:tool_permissions", "settings": settings}]),
    })
}

/// A server with these settings for tool approvals and these answers for assistants, by id.
async fn serving(settings: Value, all: Vec<(&str, Answer)>) -> Server {
    let all: HashMap<_, _> = all
        .into_iter()
        .map(|(id, answer)| (format!("/v1/assistants/id/{id}"), answer))
        .collect();
    Server::start(move |r| match r.path() {
        "/v1/config" => config(&settings),
        "/v1/user" => Answer::json(json!({"user_id": "u-mira", "name": "Mira Holt"})),
        path => match all.get(path) {
            Some(answer) => answer.clone(),
            None => Answer::error(404, "Not found"),
        },
    })
    .await
}

fn on() -> Value {
    json!({"enabled": true})
}

fn floor(word: &str) -> Value {
    json!({"enabled": true, "min_tool_call_policy": word})
}

fn own(word: &str, open: impl Into<Value>) -> Value {
    let open: Value = open.into();
    json!({"tool_call_policy": word, "allow_override": open})
}

/// An assistant with this policy of its own and these helpers.
fn with(id: &str, permissions: Value, helpers: &[&str]) -> Value {
    let mut a = listed(id);
    a["name"] = json!(format!("Name of {id}"));
    a["tool_permissions"] = permissions;
    a["assistant_ids"] = json!(helpers);
    let short = |id: &&str| json!({"id": id, "name": format!("Name of {id}"), "type": "codemie"});
    a["nested_assistants"] = helpers.iter().map(short).collect();
    a
}

/// The same as the server's answer.
fn said(id: &'static str, permissions: Value, helpers: &[&str]) -> (&'static str, Answer) {
    (id, Answer::json(with(id, permissions, helpers)))
}

/// Nobody is signed in yet. A test uses one for all its servers: each new one takes a while.
fn env() -> Env {
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    env
}

/// What `server` lets be known of `a-1`, and whether `assistants.get` says the same.
async fn known(env: &Env, server: &Server) -> Known {
    env.services.codemie.save(account(server, "mira")).unwrap();
    let got = policy_of(&env.services.codemie, "a-1").await.unwrap();
    assert_eq!(page(env).await, (Some(got.0.word().into()), got.1));
    got
}

/// `policy` and `policyLocked` of `assistants.get`.
async fn page(env: &Env) -> (Option<String>, bool) {
    let details = call(env, "assistants.get", json!({"id": "a-1"}));
    let details = details.await.unwrap();
    let policy = details["policy"].as_str().map(String::from);
    (policy, details["policyLocked"].as_bool().unwrap())
}

const NOTHING: Known = (Policy::Auto, true, Policy::Auto);
/// Nothing is held back, yet somebody else may want a look at whatever does wait.
const ODD: Known = (Policy::Auto, true, Policy::Ask);

#[tokio::test]
async fn the_policy_is_what_really_applies() {
    let env = env();
    use Policy::{Ask, Auto, Smart};
    let no_word = json!({"tool_call_policy": null, "allow_override": false});
    for (settings, permissions, policy, locked) in [
        // Connect sends `smart`, or what the author wants when that is stricter.
        (on(), Value::Null, Smart, false),
        (on(), own("auto_approve", true), Smart, false),
        (on(), own("approve_for_me", Value::Null), Smart, false),
        (on(), own("ask_for_approval", true), Ask, false),
        (on(), own("ask_twice", true), Ask, false),
        (on(), json!({"allow_override": true}), Smart, false),
        // Locked: the author's own. A word Connect doesn't know promises nothing.
        (on(), own("auto_approve", false), Auto, true),
        (on(), no_word, Auto, true),
        (on(), own("approve_for_me", false), Smart, true),
        (on(), own("ask_for_approval", false), Ask, true),
        (on(), own("ask_twice", false), Auto, true),
        // Whether it is locked can't be read: it may be.
        (on(), own("auto_approve", "false"), Auto, true),
        (on(), own("auto_approve", 0), Auto, true),
        (on(), json!("ask_for_approval"), Auto, true),
        // The server's own floor holds for every assistant.
        (floor("ask_for_approval"), Value::Null, Ask, false),
        (
            floor("approve_for_me"),
            own("auto_approve", false),
            Smart,
            true,
        ),
        (floor("ask_twice"), own("auto_approve", false), Auto, true),
        // Without the feature every tool runs, and only a clear yes says that it is there.
        (Value::Null, own("ask_for_approval", true), Auto, false),
        (json!({"enabled": false}), Value::Null, Auto, false),
        (json!({"enabled": null}), Value::Null, Auto, false),
        (json!({"enabled": "false"}), Value::Null, Auto, false),
        (json!({}), Value::Null, Auto, false),
    ] {
        let words = format!("{settings} {permissions}");
        let server = serving(settings, vec![said("a-1", permissions, &[])]).await;
        let got = known(&env, &server).await;
        assert_eq!((got.0, got.1), (policy, locked), "{words}");
    }
    let server = serving(floor("approve_for_me"), vec![said("a-1", Value::Null, &[])]).await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    assert_eq!(policy_of(c, "a-1").await.unwrap().2, Smart);
    // Read afresh each time.
    policy_of(c, "a-1").await.unwrap();
    assert_eq!(server.heard("/v1/assistants/id/a-1"), 2);
    assert_eq!(server.heard("/v1/config"), 2);
    assert_eq!(policy_of(c, "a/1").await.unwrap_err().code, "bad");
    // Whether tools wait isn't known: no answer rather than a guess.
    let server = Server::start(|r| match r.path() {
        "/v1/config" => Answer::error(503, "no"),
        _ => Answer::json(listed("a-1")),
    })
    .await;
    let env = signed_in(&server, "mira");
    let got = policy_of(&env.services.codemie, "a-1").await;
    assert_eq!(got.err().unwrap().code, "server");
}

#[tokio::test]
async fn an_assistant_outside_codemie_never_waits() {
    let env = env();
    for kind in [
        json!("A2A"),
        json!("bedrock_agent"),
        json!("bedrock_agentcore_runtime"),
        json!("next_kind"),
        json!("Codemie"),
        Value::Null,
        json!({"type": "codemie"}),
    ] {
        // The assistant itself: no floor and no policy of its own reaches it.
        let mut a = with("a-1", own("ask_for_approval", false), &[]);
        a["type"] = kind.clone();
        let server = serving(floor("ask_for_approval"), vec![("a-1", Answer::json(a))]).await;
        let got = known(&env, &server).await;
        assert_eq!(got, ODD, "{kind}");
        // A helper of it, whatever the list beside the assistant says.
        let mut helper = with("a-2", own("ask_for_approval", false), &[]);
        helper["type"] = kind.clone();
        let all = vec![
            said("a-1", own("ask_for_approval", true), &["a-2"]),
            ("a-2", Answer::json(helper)),
        ];
        let server = serving(floor("ask_for_approval"), all).await;
        let got = known(&env, &server).await;
        assert_eq!(got, ODD, "{kind}");
    }
}

#[tokio::test]
async fn the_weakest_helper_decides() {
    let env = env();
    use Policy::{Ask, Auto, Smart};
    let no_word = json!({"tool_call_policy": null, "allow_override": false});
    for (settings, root, helper, want) in [
        // The policy Connect sends reaches the helper.
        (on(), Value::Null, Value::Null, (Smart, false, Auto)),
        (
            on(),
            own("ask_for_approval", true),
            own("auto_approve", true),
            (Ask, false, Auto),
        ),
        // It doesn't: the helper keeps its author's.
        (on(), Value::Null, own("auto_approve", false), NOTHING),
        (on(), Value::Null, own("ask_twice", false), ODD),
        (on(), Value::Null, own("auto_approve", "no"), NOTHING),
        (on(), Value::Null, no_word, NOTHING),
        (
            on(),
            own("ask_for_approval", false),
            own("auto_approve", false),
            ODD,
        ),
        // No message makes all of them stricter than this.
        (
            on(),
            own("ask_for_approval", true),
            own("approve_for_me", false),
            (Smart, true, Smart),
        ),
        // One that always asks holds nobody back, and its author wants each of its calls looked at.
        (
            on(),
            Value::Null,
            own("ask_for_approval", false),
            (Smart, false, Ask),
        ),
        (
            on(),
            own("auto_approve", false),
            own("ask_for_approval", false),
            ODD,
        ),
        // The floor reaches a locked helper too.
        (
            floor("approve_for_me"),
            own("ask_for_approval", true),
            own("auto_approve", false),
            (Smart, true, Smart),
        ),
        (
            floor("ask_for_approval"),
            Value::Null,
            own("auto_approve", false),
            (Ask, false, Ask),
        ),
        // The strictest of them all.
        (
            floor("approve_for_me"),
            own("approve_for_me", false),
            own("ask_for_approval", false),
            (Smart, true, Ask),
        ),
        // One that Connect doesn't know may be stricter than all it knows.
        (
            floor("ask_twice"),
            Value::Null,
            Value::Null,
            (Smart, false, Ask),
        ),
        (
            Value::Null,
            Value::Null,
            own("ask_for_approval", false),
            (Auto, false, Auto),
        ),
    ] {
        let words = format!("{settings} {root} {helper}");
        // The helper stands one, two and three levels down.
        let direct = vec![
            said("a-1", root.clone(), &["a-9"]),
            said("a-9", helper.clone(), &[]),
        ];
        let second = vec![
            said("a-1", root.clone(), &["a-2", "a-3"]),
            said("a-2", Value::Null, &["a-9"]),
            said("a-3", Value::Null, &[]),
            said("a-9", helper.clone(), &[]),
        ];
        let third = vec![
            said("a-1", root, &["a-2"]),
            said("a-2", Value::Null, &["a-3"]),
            said("a-3", Value::Null, &["a-9"]),
            said("a-9", helper, &[]),
        ];
        for all in [direct, second, third] {
            let server = serving(settings.clone(), all).await;
            let got = known(&env, &server).await;
            assert_eq!(got, want, "{words}");
        }
    }
}

#[tokio::test]
async fn a_helper_nobody_can_see_may_do_anything() {
    let env = env();
    let strict = || own("ask_for_approval", false);
    // Refused, though the assistant's own answer names it.
    for (status, why) in [
        (401, "Access denied"),
        // Something else than the user's sign-in.
        (401, "The tool server said no"),
        (403, "Not for you"),
        (404, "Not found"),
    ] {
        let all = vec![
            said("a-1", strict(), &["a-2"]),
            said("a-2", strict(), &["a-3"]),
            ("a-3", Answer::error(status, why)),
        ];
        let got = known(&env, &serving(on(), all).await).await;
        assert_eq!(got, ODD, "{status}");
    }
    // Only its id is there, or not even that.
    for ids in [
        json!(["a-3"]),
        json!([null]),
        json!(["a/3"]),
        json!([7]),
        json!("a-3"),
    ] {
        let mut a = with("a-1", strict(), &[]);
        a["assistant_ids"] = ids.clone();
        let server = serving(on(), vec![("a-1", Answer::json(a))]).await;
        let got = known(&env, &server).await;
        assert_eq!(got, ODD, "{ids}");
    }
    let mut a = with("a-1", strict(), &[]);
    a["nested_assistants"] = json!([{"name": "Ticket Reader", "type": "codemie"}]);
    let server = serving(floor("ask_for_approval"), vec![("a-1", Answer::json(a))]).await;
    assert_eq!(known(&env, &server).await, ODD);
    // One the assistant's answer leaves out can still be read: then it is known.
    let mut a = with("a-1", Value::Null, &[]);
    a["assistant_ids"] = json!(["a-3"]);
    let all = vec![("a-1", Answer::json(a)), said("a-3", Value::Null, &[])];
    let got = known(&env, &serving(on(), all).await).await;
    assert_eq!(got, (Policy::Smart, false, Policy::Auto));
}

#[tokio::test]
async fn a_helper_that_cannot_be_read_now_is_no_answer() {
    for (answer, code) in [
        (Answer::error(500, "no"), "server"),
        (Answer::error(504, "no"), "slow"),
        (Answer::error(429, "no"), "limit"),
        (Answer::raw(200, ""), "server"),
        (Answer::json(json!([])), "server"),
        // Something between Connect and CodeMie doesn't know what CodeMie has.
        (Answer::raw(404, "no route"), "server"),
        (
            Answer::raw(404, "<html>").with("content-type", "text/html"),
            "server",
        ),
    ] {
        let all = vec![
            said("a-1", Value::Null, &["a-2"]),
            said("a-2", Value::Null, &["a-3"]),
            ("a-3", answer),
        ];
        let server = serving(on(), all).await;
        let env = signed_in(&server, "mira");
        let got = policy_of(&env.services.codemie, "a-1").await;
        assert_eq!(got.unwrap_err().code, code);
        // The page still gets the rest, and that nobody knows.
        assert_eq!(page(&env).await, (None, false));
    }
}

/// Then nobody read what the helper may do, and it isn't one that the account can't see.
#[tokio::test]
async fn a_session_that_ends_meanwhile_hides_no_helper() {
    let (a, has_ended) = (with("a-1", Value::Null, &["a-2"]), AtomicBool::new(false));
    let server = Server::start(move |r| {
        has_ended.fetch_or(r.path().ends_with("/a-2"), Ordering::SeqCst);
        match r.path() {
            _ if has_ended.load(Ordering::SeqCst) => Answer::error(401, "Who is this?"),
            "/v1/config" => config(&on()),
            "/v1/assistants/id/a-1" => Answer::json(a.clone()),
            _ => Answer::error(404, "Not found"),
        }
    })
    .await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let got = policy_of(c, "a-1").await;
    assert_eq!(got.unwrap_err().code, "expired");
    assert!(c.held().expired);
}

#[tokio::test]
async fn helpers_in_a_circle_end() {
    let all = vec![
        said("a-1", Value::Null, &["a-2", "a-3", "a-2"]),
        said("a-2", Value::Null, &["a-3", "a-1"]),
        said("a-3", Value::Null, &["a-3", "a-2", "a-1"]),
    ];
    let server = serving(on(), all).await;
    let env = signed_in(&server, "mira");
    let got = policy_of(&env.services.codemie, "a-1").await.unwrap();
    assert_eq!(got, (Policy::Smart, false, Policy::Auto));
    for id in ["a-1", "a-2", "a-3"] {
        assert_eq!(server.heard(&format!("/v1/assistants/id/{id}")), 1, "{id}");
    }
}

#[tokio::test]
async fn more_helpers_than_connect_checks_may_do_anything() {
    let env = env();
    let ids: Vec<String> = (0..10_000).map(|i| format!("h-{i}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    for (n, held, asked) in [(20, true, 20), (21, false, 0), (10_000, false, 0)] {
        let root = with("a-1", Value::Null, &ids[..n]);
        let server = Server::start(move |r| match r.path() {
            "/v1/config" => config(&on()),
            "/v1/assistants/id/a-1" => Answer::json(root.clone()),
            path => {
                let id = path.strip_prefix("/v1/assistants/id/");
                let one = |id| Answer::json(with(id, Value::Null, &[]));
                id.map_or(Answer::error(404, "Not found"), one)
            }
        })
        .await;
        let env = signed_in(&server, "mira");
        let got = policy_of(&env.services.codemie, "a-1").await.unwrap();
        if held {
            assert_eq!(got, (Policy::Smart, false, Policy::Auto));
        } else {
            assert_eq!(got, ODD);
        }
        // The assistant, the settings, the models (all, and those of the project) and the helpers.
        assert_eq!(server.seen().len(), 4 + asked, "{n}");
    }
    // Three levels are looked at, and a fourth isn't.
    let mut all = vec![
        said("a-1", Value::Null, &["a-2"]),
        said("a-2", Value::Null, &["a-3"]),
        said("a-3", Value::Null, &["a-4"]),
        said("a-4", Value::Null, &[]),
        said("a-5", Value::Null, &[]),
    ];
    let got = known(&env, &serving(on(), all.clone()).await).await;
    assert_eq!(got, (Policy::Smart, false, Policy::Auto));
    all[3] = said("a-4", Value::Null, &["a-5"]);
    let server = serving(on(), all).await;
    let got = known(&env, &server).await;
    assert_eq!(got, ODD);
    assert_eq!(server.heard("/v1/assistants/id/a-5"), 0);
}

/// Asks beside the test.
fn asking(env: &Env) -> tokio::task::JoinHandle<Result<Known, Fail>> {
    let s = env.services.clone();
    tokio::spawn(async move { policy_of(&s.codemie, "a-1").await })
}

/// Lets `seconds` go by for everything that waits.
async fn later(seconds: u64) {
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(seconds)).await;
    tokio::time::resume();
    tokio::time::sleep(Duration::from_millis(50)).await;
}

#[tokio::test]
async fn helpers_are_read_at_once_and_in_one_time() {
    let at = |id: &str| format!("/v1/assistants/id/{id}");
    let all = vec![
        said("a-1", Value::Null, &["a-2", "a-3"]),
        said("a-2", Value::Null, &[]),
        said("a-3", Value::Null, &[]),
    ];
    let server = serving(on(), all).await;
    let env = signed_in(&server, "mira");
    // The second doesn't wait for the first.
    let go = server.hold(&at("a-2"));
    let asked = asking(&env);
    server.hears(&at("a-3"), 0).await;
    go.notify_one();
    assert!(asked.await.unwrap().is_ok());
    // What the assistant took, its helpers don't have.
    let go = server.hold(&at("a-1"));
    let asked = asking(&env);
    server.hears(&at("a-1"), 1).await;
    later(20).await;
    let _held = server.hold(&at("a-2"));
    go.notify_one();
    server.hears(&at("a-2"), 1).await;
    later(9).await;
    assert!(!asked.is_finished());
    later(2).await;
    let at_once = tokio::time::timeout(Duration::from_secs(5), asked).await;
    let asked = at_once.expect("the helpers have a time of their own");
    assert_eq!(asked.unwrap().unwrap_err().code, "slow");
}

/// Details of one account are never an answer for another.
#[tokio::test]
async fn an_answer_for_another_account_is_dropped() {
    let all = vec![
        said("a-1", Value::Null, &["a-2"]),
        said("a-2", Value::Null, &[]),
    ];
    let server = serving(on(), all).await;
    let env = signed_in(&server, "mira");
    let go = server.hold("/v1/assistants/id/a-2");
    let s = env.services.clone();
    let page = tokio::spawn(async move {
        let ask = serde_json::from_value(json!({"id": "a-1"})).unwrap();
        super::super::get(&s.codemie, ask).await
    });
    server.hears("/v1/assistants/id/a-2", 0).await;
    let noor = account(&server, "noor");
    env.services.codemie.save(noor).unwrap();
    go.notify_one();
    assert_eq!(page.await.unwrap().unwrap_err().code, "cancelled");
}
