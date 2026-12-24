//! Whether the tools of an assistant and its helpers wait for a yes, and which tools those are.
use super::super::tests::{detailed, listed};
use super::*;
use crate::plugins::services::codemie::testing::{
    account, all, call, signed_in, Answer, Server, MARK,
};
use crate::plugins::services::testing::Env;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

/// What Connect finds out about an assistant before a message to it.
#[derive(Clone, Debug, PartialEq)]
pub(in super::super) struct AssistantPolicy {
    policy: Policy,
    locked: bool,
    floor: Policy,
    name: String,
    tools: Vec<String>,
    fingerprint: String,
}

/// Reads all of it, for a message that asks for nothing stricter than usual and adds `skills`.
/// Where tools wait nobody asks what brings them; here that is known without what the skills bring.
pub(in super::super) async fn policy_of(
    c: &Codemie,
    assistant: &str,
    skills: &[String],
) -> Result<AssistantPolicy, Fail> {
    let crew = Crew::read(c, assistant, c.generation()).await?;
    let tree = crew.with(c, [None, None]).await?;
    let applied = tree.applied(tree.own().max(Policy::Smart));
    let (tools, fingerprint) = match applied.policy {
        Policy::Auto => tree.brings(c, skills).await?,
        _ => tree.lines(skills, &Skills::default()),
    };
    Ok(AssistantPolicy {
        policy: applied.policy,
        locked: applied.locked,
        floor: applied.floor,
        name: tree.name(),
        tools: tools.iter().map(in_words).collect(),
        fingerprint,
    })
}

/// A line as somebody might read it.
fn in_words(line: &Value) -> String {
    let name = line["name"].as_str();
    let or = |none: &str| name.unwrap_or(none).to_string();
    match line["kind"].as_str().unwrap() {
        "tool" => match line["kit"].as_str() {
            Some(kit) => format!("{kit}: {}", or("a tool without a name")),
            None => or("A tool without a name"),
        },
        "kit" => or("A tool kit without a name"),
        "mcp" => name.map_or("An MCP server without a name".into(), |n| {
            format!("{n} (MCP server)")
        }),
        "skill" => name.map_or("A skill without a name".into(), |n| format!("{n} (skill)")),
        "assistant" => format!("{} (assistant)", name.unwrap()),
        "outside" => format!(
            "{}: runs outside CodeMie, its tools aren’t known",
            name.unwrap()
        ),
        "hidden_assistant" | "hidden_skill" if name.is_some() => {
            format!("{}: your account can’t see its tools", name.unwrap())
        }
        "hidden_assistant" => "An assistant your account can’t see".into(),
        "hidden_skill" => "A skill your account can’t see".into(),
        "sources" => format!("{} data sources", line["count"]),
        "images" => "Makes pictures".into(),
        "more_assistants" => "More helpers than Connect can check".into(),
        "more_skills" => "More skills than Connect can check".into(),
        kind => format!("{kind} {name:?}"),
    }
}

/// `/v1/config` with this about tool approvals; `Null`: the server doesn't have them.
fn config(settings: &Value) -> Answer {
    Answer::json(match settings {
        Value::Null => json!([{"id": "features:favorites", "settings": {"enabled": true}}]),
        settings => json!([{"id": "features:tool_permissions", "settings": settings}]),
    })
}

/// A server with these settings for tool approvals and these answers for assistants, by id, and for
/// skills (`s-…`).
async fn serving(settings: Value, all: Vec<(&str, Answer)>) -> Server {
    let at = |id: &str| match id.starts_with("s-") {
        true => format!("/v1/skills/{id}"),
        false => format!("/v1/assistants/id/{id}"),
    };
    let all: HashMap<_, _> = all
        .into_iter()
        .map(|(id, answer)| (at(id), answer))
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
async fn known(env: &Env, server: &Server) -> AssistantPolicy {
    env.services.codemie.save(account(server, "mira")).unwrap();
    let got = policy_of(&env.services.codemie, "a-1", &[]).await.unwrap();
    assert_eq!(
        page(env).await,
        (Some(got.policy.word().into()), got.locked)
    );
    got
}

/// `policy` and `policyLocked` of `assistants.get`.
async fn page(env: &Env) -> (Option<String>, bool) {
    let details = call(env, "assistants.get", json!({"id": "a-1"}));
    let details = details.await.unwrap();
    let policy = details["policy"].as_str().map(String::from);
    (policy, details["policyLocked"].as_bool().unwrap())
}

const NOTHING: (Policy, bool, Policy) = (Policy::Auto, true, Policy::Auto);
/// Nothing is held back, yet somebody else may want a look at whatever does wait.
const ODD: (Policy, bool, Policy) = (Policy::Auto, true, Policy::Ask);

fn applied(p: &AssistantPolicy) -> (Policy, bool, Policy) {
    (p.policy, p.locked, p.floor)
}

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
        assert_eq!((got.policy, got.locked), (policy, locked), "{words}");
    }
    let server = serving(floor("approve_for_me"), vec![said("a-1", Value::Null, &[])]).await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    assert_eq!(policy_of(c, "a-1", &[]).await.unwrap().floor, Smart);
    // Read afresh each time.
    policy_of(c, "a-1", &[]).await.unwrap();
    assert_eq!(server.heard("/v1/assistants/id/a-1"), 2);
    assert_eq!(server.heard("/v1/config"), 2);
    assert_eq!(policy_of(c, "a/1", &[]).await.unwrap_err().code, "bad");
    // Whether tools wait isn't known: no answer rather than a guess.
    let server = Server::start(|r| match r.path() {
        "/v1/config" => Answer::error(503, "no"),
        _ => Answer::json(listed("a-1")),
    })
    .await;
    let env = signed_in(&server, "mira");
    let got = policy_of(&env.services.codemie, "a-1", &[]).await;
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
        let line = |id: &str| format!("Name of {id}: runs outside CodeMie, its tools aren’t known");
        // The assistant itself: no floor and no policy of its own reaches it.
        let mut a = with("a-1", own("ask_for_approval", false), &[]);
        a["type"] = kind.clone();
        let server = serving(floor("ask_for_approval"), vec![("a-1", Answer::json(a))]).await;
        let got = known(&env, &server).await;
        assert_eq!(applied(&got), ODD, "{kind}");
        assert_eq!(got.tools, [line("a-1")]);
        // A helper of it, whatever the list beside the assistant says.
        let mut helper = with("a-2", own("ask_for_approval", false), &[]);
        helper["type"] = kind.clone();
        let all = vec![
            said("a-1", own("ask_for_approval", true), &["a-2"]),
            ("a-2", Answer::json(helper)),
        ];
        let server = serving(floor("ask_for_approval"), all).await;
        let got = known(&env, &server).await;
        assert_eq!(applied(&got), ODD, "{kind}");
        assert!(got.tools.contains(&line("a-2")), "{:?}", got.tools);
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
            assert_eq!(applied(&got), want, "{words}");
            let named = "Name of a-9 (assistant)".to_string();
            assert!(got.tools.contains(&named), "{:?}", got.tools);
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
        assert_eq!(applied(&got), ODD, "{status}");
        let line = "Name of a-3: your account can’t see its tools";
        assert_eq!(got.tools[0], line, "{status}");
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
        assert_eq!(applied(&got), ODD, "{ids}");
        assert_eq!(got.tools, ["An assistant your account can’t see"], "{ids}");
    }
    let mut a = with("a-1", strict(), &[]);
    a["nested_assistants"] = json!([{"name": "Ticket Reader", "type": "codemie"}]);
    let server = serving(floor("ask_for_approval"), vec![("a-1", Answer::json(a))]).await;
    assert_eq!(applied(&known(&env, &server).await), ODD);
    // One the assistant's answer leaves out can still be read: then it is known.
    let mut a = with("a-1", Value::Null, &[]);
    a["assistant_ids"] = json!(["a-3"]);
    let all = vec![("a-1", Answer::json(a)), said("a-3", Value::Null, &[])];
    let got = known(&env, &serving(on(), all).await).await;
    assert_eq!(
        applied(&got),
        (Policy::Smart, false, Policy::Auto),
        "{:?}",
        got.tools
    );
    assert_eq!(got.tools, ["Name of a-3 (assistant)"]);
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
        let got = policy_of(&env.services.codemie, "a-1", &[]).await;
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
    let got = policy_of(c, "a-1", &[]).await;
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
    let got = policy_of(&env.services.codemie, "a-1", &[]).await.unwrap();
    assert_eq!(applied(&got), (Policy::Smart, false, Policy::Auto));
    assert_eq!(
        got.tools,
        ["Name of a-2 (assistant)", "Name of a-3 (assistant)"]
    );
    for id in ["a-1", "a-2", "a-3"] {
        assert_eq!(server.heard(&format!("/v1/assistants/id/{id}")), 1, "{id}");
    }
}

#[tokio::test]
async fn more_helpers_than_connect_checks_may_do_anything() {
    let env = env();
    const LINE: &str = "More helpers than Connect can check";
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
        let got = policy_of(&env.services.codemie, "a-1", &[]).await.unwrap();
        if held {
            assert_eq!(applied(&got), (Policy::Smart, false, Policy::Auto));
        } else {
            assert_eq!(applied(&got), ODD);
        }
        assert_eq!(got.tools.iter().any(|t| t == LINE), !held, "{n}");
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
    assert_eq!(applied(&got), (Policy::Smart, false, Policy::Auto));
    all[3] = said("a-4", Value::Null, &["a-5"]);
    let server = serving(on(), all).await;
    let got = known(&env, &server).await;
    assert_eq!(applied(&got), ODD);
    assert_eq!(got.tools[0], LINE);
    assert_eq!(server.heard("/v1/assistants/id/a-5"), 0);
}

/// Asks beside the test.
fn asking(env: &Env) -> tokio::task::JoinHandle<Result<AssistantPolicy, Fail>> {
    let s = env.services.clone();
    tokio::spawn(async move { policy_of(&s.codemie, "a-1", &[]).await })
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

/// The helper of `detailed()`, read by itself.
fn helper() -> Value {
    let mut a = listed("a-2");
    a["name"] = json!("Ticket Reader");
    a["toolkits"] = json!([{"toolkit": "Tracker", "settings": {"url": MARK}, "tools": [{"name": "create_issue"}]}]);
    a["mcp_servers"] = json!([{"name": "far", "config": {"url": MARK}}]);
    a["skills"] = json!([{"id": "s-2", "name": "Triage"}]);
    a
}

#[tokio::test]
async fn what_brings_tools_is_named_and_a_change_is_seen() {
    let env = env();
    let read = |a: Value, helper: Value| async move {
        let all = vec![("a-1", Answer::json(a)), ("a-2", Answer::json(helper))];
        let server = serving(on(), all).await;
        let env = signed_in(&server, "mira");
        policy_of(&env.services.codemie, "a-1", &[]).await.unwrap()
    };
    let first = read(detailed(), helper()).await;
    assert_eq!(first.name, "Release Writer");
    assert_eq!(
        first.tools,
        [
            "Git: list_branches",
            "Git: a tool without a name",
            "read_page",
            "A tool kit without a name",
            "docs (MCP server)",
            "An MCP server without a name",
            "Tracker: create_issue",
            "far (MCP server)",
            "2 data sources",
            "Changelog (skill)",
            "Ticket Reader (assistant)",
            "Triage (skill)",
        ]
    );
    assert!(!format!("{first:?}").contains(MARK));
    // Names that aren't about tools, the order, and what no tool comes from change nothing.
    let mut same = detailed();
    same["name"] = json!("Another name");
    same["toolkits"].as_array_mut().unwrap().reverse();
    same["toolkits"][2]["settings"] = json!({"url": "elsewhere"});
    same["mcp_servers"][0]["description"] = json!("Another text");
    same["mcp_servers"][2]["config"] = json!({"url": "off anyway"});
    same["context"].as_array_mut().unwrap().reverse();
    same["enable_image_generation"] = json!(false);
    same["smart_tool_selection_enabled"] = json!(false);
    assert_eq!(read(same, helper()).await.fingerprint, first.fingerprint);
    // Everything that can bring a tool does, and so does where an MCP server is.
    let changes: [fn(&mut Value); 27] = [
        |a| a["toolkits"][0]["tools"][0]["name"] = json!("delete_branch"),
        |a| a["toolkits"][0]["toolkit"] = json!("Other"),
        |a| {
            a["toolkits"][0]["tools"]
                .as_array_mut()
                .unwrap()
                .push(json!({"name": MARK}))
        },
        // Another integration is another account, with other rights.
        |a| a["toolkits"][0]["settings"]["id"] = json!("i-2"),
        |a| a["toolkits"][0]["tools"][0]["settings"]["id"] = json!("i-2"),
        |a| a["mcp_servers"][2]["enabled"] = json!(true),
        |a| a["mcp_servers"][0]["name"] = json!("docs2"),
        |a| a["mcp_servers"][0]["config"]["url"] = json!("https://elsewhere.example.com"),
        |a| a["mcp_servers"][0]["config"]["args"][0] = json!("--all"),
        |a| a["mcp_servers"][0]["mcp_connect_url"] = json!("https://elsewhere.example.com"),
        |a| a["mcp_servers"][0]["mcp_config_id"] = json!("m-2"),
        |a| a["mcp_servers"][0]["command"] = json!("other-server"),
        |a| a["mcp_servers"][0]["use_custom_config"] = json!(true),
        |a| a["mcp_servers"][0]["tools"] = json!(["read_page", "drop"]),
        |a| a["mcp_servers"][0]["settings"]["id"] = json!("i-2"),
        |a| a["mcp_servers"][0]["integration_alias"] = json!("other"),
        |a| a["mcp_servers"][0]["allow_user_context"] = json!(true),
        |a| a["skills"][0]["id"] = json!("s-3"),
        |a| a["type"] = json!("A2A"),
        // One this account can't read is named by its id only.
        |a| a["assistant_ids"] = json!(["a-2", "a-8"]),
        |a| a["skill_ids"] = json!(["s-1", "s-8"]),
        // The server makes tools for its data sources, which go by their names in its project.
        |a| a["context"][0]["name"] = json!("harbor-code"),
        |a| a["context"][0]["context_type"] = json!("provider"),
        |a| a["context"] = json!([]),
        |a| a["project"] = json!("other"),
        |a| a["enable_image_generation"] = json!(true),
        |a| a["smart_tool_selection_enabled"] = json!(true),
    ];
    for (i, change) in changes.into_iter().enumerate() {
        let mut a = detailed();
        change(&mut a);
        let changed = read(a, helper()).await.fingerprint;
        assert_ne!(changed, first.fingerprint, "{i}");
    }
    // A helper's own answer counts, not what stands beside the assistant.
    let changes: [fn(&mut Value); 8] = [
        |a| a["toolkits"][0]["tools"][0]["name"] = json!("drop"),
        |a| a["toolkits"][0]["settings"]["id"] = json!("i-2"),
        |a| a["mcp_servers"][0]["config"]["url"] = json!("https://elsewhere.example.com"),
        |a| a["type"] = json!("bedrock_agent"),
        |a| a["skills"][0]["id"] = json!("s-3"),
        |a| a["context"] = json!([{"context_type": "code", "name": "harbor-code"}]),
        |a| a["enable_image_generation"] = json!(true),
        |a| a["smart_tool_selection_enabled"] = json!(true),
    ];
    for (i, change) in changes.into_iter().enumerate() {
        let mut a = helper();
        change(&mut a);
        let changed = read(detailed(), a).await.fingerprint;
        assert_ne!(changed, first.fingerprint, "{i}");
    }
    // All data sources are in one number, each once, and pictures are said once.
    let docs = json!({"context_type": "knowledge_base", "name": "harbor-docs"});
    let mut mine = detailed();
    mine["enable_image_generation"] = json!(true);
    let mut its = helper();
    its["enable_image_generation"] = json!(true);
    its["project"] = mine["project"].clone();
    its["context"] = json!([docs, {"context_type": "code", "name": "harbor-code"}]);
    let lines = read(mine, its).await.tools;
    let at = lines.iter().position(|l| l == "far (MCP server)").unwrap();
    assert_eq!(
        lines[at + 1..][..3],
        ["3 data sources", "Makes pictures", "Changelog (skill)"]
    );
    // Of one that can't be read, that is all there is.
    let refused = async |kit: &str| {
        let mut a = detailed();
        a["nested_assistants"][0]["toolkits"][0]["toolkit"] = json!(kit);
        let all = vec![
            ("a-1", Answer::json(a)),
            ("a-2", Answer::error(401, "Access denied")),
        ];
        known(&env, &serving(on(), all).await).await
    };
    let (one, other) = (refused("Tracker").await, refused("Mailer").await);
    assert_ne!(one.fingerprint, other.fingerprint);
    assert!(other.tools.contains(&"Mailer: create_issue".to_string()));
    // Nothing at all.
    let none = read(json!({"type": "codemie", "name": null}), helper()).await;
    assert_eq!((none.name.as_str(), none.tools.len()), ("a-1", 0));
}

/// A skill of the server, with these toolkits and MCP servers.
fn skill(id: &'static str, name: Value, kits: Value, mcp: Value) -> (&'static str, Answer) {
    let body = json!({"id": id, "name": name, "description": MARK, "content": MARK, "project": "harbor",
        "toolkits": kits, "mcp_servers": mcp, "companion_files": [{"path": MARK}]});
    (id, Answer::json(body))
}

fn kit(name: &str, tool: &str) -> Value {
    json!([{"toolkit": name, "settings": {"url": MARK}, "tools": [{"name": tool, "label": MARK}]}])
}

/// Only a yes to tools that run unasked rests on them, so only then they are read.
#[tokio::test]
async fn a_skill_brings_its_own_tools() {
    let mut root = with("a-1", own("auto_approve", false), &["a-2"]);
    root["skills"] = json!([{"id": "s-1", "name": "Changelog"}, {"id": "s-2", "name": "Triage"}]);
    root["skill_ids"] = json!(["s-1", "s-2", "s-3", "s/4"]);
    let mut helper = with("a-2", Value::Null, &[]);
    helper["skill_ids"] = json!(["s-1", "s-5"]);
    let far = |url: &str| json!([{"name": "far", "config": {"url": url}}]);
    let serve = |mine: Value, url: &'static str, refused: Answer| {
        let all = vec![
            ("a-1", Answer::json(mine)),
            ("a-2", Answer::json(helper.clone())),
            skill(
                "s-1",
                json!("Changelog"),
                kit("Git", "list_tags"),
                json!([]),
            ),
            ("s-2", refused),
            skill("s-3", json!("Mailer"), json!([]), far(url)),
            skill("s-5", json!("Tides"), json!(null), json!(null)),
            skill("s-6", json!("Added"), kit("Shell", "run"), json!([])),
        ];
        serving(on(), all)
    };
    let here = "https://far.example.com";
    let denied = || Answer::error(403, "Access denied");
    let server = serve(root.clone(), here, denied()).await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let first = policy_of(c, "a-1", &[]).await.unwrap();
    assert_eq!(
        first.tools,
        [
            "Triage: your account can’t see its tools",
            "A skill your account can’t see",
            "Git: list_tags",
            "far (MCP server)",
            "Changelog (skill)",
            "Mailer (skill)",
            "Name of a-2 (assistant)",
            "Tides (skill)",
        ]
    );
    assert!(!format!("{first:?}").contains(MARK));
    // Each is read once, whoever has it.
    assert_eq!(server.heard("/v1/skills/s-1"), 1);
    // Those of the message count too.
    let added = policy_of(c, "a-1", &["s-6".into(), "s-1".into()])
        .await
        .unwrap();
    assert!(added.tools.contains(&"Shell: run".to_string()));
    assert!(added.tools.contains(&"Added (skill)".to_string()));
    assert_ne!(added.fingerprint, first.fingerprint);
    assert_eq!(
        policy_of(c, "a-1", &["s/6".into()]).await.unwrap_err().code,
        "bad"
    );
    // Another tool or another place of an MCP server is a change, the order isn't.
    let again = async |mine: Value, url: &'static str, refused: Answer| {
        let server = serve(mine, url, refused).await;
        let env = signed_in(&server, "mira");
        policy_of(&env.services.codemie, "a-1", &[]).await
    };
    let mut turned = root.clone();
    turned["skill_ids"].as_array_mut().unwrap().reverse();
    turned["skills"].as_array_mut().unwrap().reverse();
    let same = again(turned, here, denied()).await.unwrap();
    assert_eq!(same.fingerprint, first.fingerprint);
    let moved = again(root.clone(), "https://elsewhere.example.com", denied()).await;
    assert_ne!(moved.unwrap().fingerprint, first.fingerprint);
    let (_, seen) = skill("s-2", json!("Triage"), kit("Tracker", "close"), json!([]));
    let seen = again(root.clone(), here, seen).await.unwrap();
    assert!(seen.tools.contains(&"Tracker: close".to_string()));
    assert_ne!(seen.fingerprint, first.fingerprint);
    // One that can't be read just now says nothing about what it brings.
    let broken = again(root.clone(), here, Answer::error(500, "no")).await;
    assert_eq!(broken.unwrap_err().code, "server");
    let odd = again(root.clone(), here, Answer::json(json!([]))).await;
    assert_eq!(odd.unwrap_err().code, "server");
}

#[tokio::test]
async fn more_skills_than_connect_checks_are_said() {
    let ids: Vec<String> = (0..21).map(|i| format!("s-{i}")).collect();
    for n in [20, 21] {
        let mut root = with("a-1", own("auto_approve", false), &[]);
        root["skill_ids"] = json!(ids[..n]);
        let server = Server::start(move |r| match r.path() {
            "/v1/config" => config(&on()),
            "/v1/assistants/id/a-1" => Answer::json(root.clone()),
            path if path.starts_with("/v1/skills/") => {
                Answer::json(json!({"name": path.rsplit('/').next()}))
            }
            _ => Answer::error(404, "Not found"),
        })
        .await;
        let env = signed_in(&server, "mira");
        let got = policy_of(&env.services.codemie, "a-1", &[]).await.unwrap();
        let line = "More skills than Connect can check".to_string();
        assert_eq!(got.tools.contains(&line), n > 20, "{n}");
        assert_eq!(server.seen().len(), 4 + 20, "{n}");
    }
}
