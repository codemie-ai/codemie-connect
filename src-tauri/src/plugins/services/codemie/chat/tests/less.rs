//! A yes to tools that run unasked is one to every message that brings the same or less, and to
//! nothing else.
use super::super::super::caller;
use super::super::super::testing::token;

use super::super::tools::{unheld, Adds, Sent, Where};
use super::*;
use std::slice::from_ref;

/// A message to `a-1` in `c-1`; `more` adds fields, or replaces them.
fn with(more: Value) -> Value {
    let mut args = json!({"chat": "c-1", "assistant": "a-1", "text": "x"});
    args.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    args
}

fn text(name: &str) -> String {
    token("text/plain", name)
}

fn pdf() -> String {
    token("application/pdf", "a.pdf")
}

impl World {
    /// Where nobody can hold back the tools of `a-1`.
    async fn unheld() -> World {
        let w = World::new().await;
        w.assistant("a-1", "Release Writer", locked("auto_approve"));
        let skill = |id: &str| {
            json!({"id": id, "name": id, "mcp_servers": [],
                "toolkits": [{"toolkit": "Mail", "tools": [{"name": "send_mail"}]}]})
        };
        w.set(|k| {
            for id in ["s-1", "s-2"] {
                k.skills.insert(id.into(), skill(id));
            }
            k.chats.insert("c-2".into(), chat("c-2", some_turns()));
        });
        w
    }

    /// The user lets all tools run in this chat.
    async fn lets_all_run(&self, chat: &str) {
        let args = json!({"chat": chat, "assistant": "a-1", "policy": "auto"});
        let (token, _) = asked(self.ask("chat.policy", args).await, "policy");
        value(self.choose(&token, json!(true)).await);
    }

    /// Sends this message with a yes to the question about it.
    async fn agrees(&self, more: Value) {
        let (token, _) = asked(self.ask("chat.send", with(more)).await, "tools_unasked");
        self.next(saying("ok"));
        let done = value(self.choose(&token, json!(true)).await);
        self.over(done["stream"].as_str().unwrap()).await;
    }

    /// Whether the user is asked about this message. They say no then, and else it is sent.
    async fn is_asked(&self, more: Value) -> bool {
        self.next(saying("ok"));
        let reply = self.ask("chat.send", with(more)).await;
        if let Ok(Reply::Value(sent)) = &reply {
            self.over(sent["stream"].as_str().unwrap()).await;
            return false;
        }
        self.set(|k| k.says.clear());
        let (token, _) = asked(reply, "tools_unasked");
        let _ = self.choose(&token, Value::Null).await;
        true
    }
}

#[tokio::test]
async fn a_yes_covers_a_message_that_brings_less() {
    let files = |all: &[String]| json!({ "files": all });
    let sources = |all: &[&str]| json!({ "sources": all });
    let skills = |all: &[&str]| json!({ "skills": all });
    let (a, b) = (text("a.txt"), text("b.txt"));
    let much = || json!({"files": [a, pdf()], "sources": ["d-1", "d-2"], "web": true, "code": true, "images": true});
    // What the yes was about, the next message, and whether it is asked about.
    let cases = [
        (files(&[a.clone(), b.clone()]), json!({}), false),
        (files(&[a.clone(), pdf()]), files(&[pdf()]), false),
        // Of files only the types count, not how many there are.
        (files(from_ref(&a)), files(&[b.clone(), a.clone()]), false),
        (files(from_ref(&a)), files(&[pdf()]), true),
        (files(from_ref(&a)), files(&[a.clone(), pdf()]), true),
        (json!({}), files(from_ref(&a)), true),
        (sources(&["d-1", "d-2"]), sources(&["d-2"]), false),
        (sources(&["d-1", "d-2"]), sources(&["d-2", "d-1"]), false),
        (sources(&["d-1"]), sources(&["d-1", "d-2"]), true),
        (sources(&["d-1"]), sources(&["d-2"]), true),
        (json!({}), sources(&["d-1"]), true),
        // Without any the assistant's own come in their place.
        (sources(&["d-1"]), json!({}), true),
        // What the skills bring is in the list of tools, and that is another one.
        (skills(&["s-1", "s-2"]), skills(&["s-1"]), true),
        (skills(&["s-1"]), json!({}), true),
        (skills(&["s-1", "s-2"]), skills(&["s-2", "s-1"]), false),
        (much(), much(), false),
        (much(), json!({"sources": ["d-1"], "code": true}), false),
        (much(), json!({"sources": ["d-3"], "code": true}), true),
        // One thing less doesn't make up for another one more.
        (
            json!({"web": true, "files": [a]}),
            json!({"code": true}),
            true,
        ),
    ];
    for (yes, now, is_asked) in cases {
        let w = World::unheld().await;
        w.agrees(yes.clone()).await;
        assert_eq!(w.is_asked(now.clone()).await, is_asked, "{yes} {now}");
    }
}

#[tokio::test]
async fn what_isnt_said_is_less_than_on_and_not_less_than_off() {
    let (on, off, unsaid) = (json!(true), json!(false), json!(null));
    for part in ["web", "code", "images"] {
        // Unsaid is as the chat or the assistant has it: on at most, and maybe on.
        for (yes, now, is_asked) in [
            (&on, &on, false),
            (&on, &off, false),
            (&on, &unsaid, false),
            (&off, &on, true),
            (&off, &off, false),
            (&off, &unsaid, true),
            (&unsaid, &on, true),
            (&unsaid, &off, false),
            (&unsaid, &unsaid, false),
        ] {
            let w = World::unheld().await;
            w.agrees(json!({ part: yes })).await;
            let is = w.is_asked(json!({ part: now })).await;
            assert_eq!(is, is_asked, "{part}: {yes}, then {now}");
        }
    }
}

#[tokio::test]
async fn a_yes_covers_less_only_where_all_else_is_the_same() {
    let much = || json!({"files": [text("a.txt"), pdf()], "web": true});
    let less = || json!({"files": [pdf()]});
    let mail = |tools: Value| json!([{"toolkit": "Mail", "tools": tools}]);
    let own = |more: Value| {
        let mut own = locked("auto_approve");
        own["toolkits"] = mail(json!([{"name": "send_mail"}, {"name": "read_mail"}]));
        own.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        own
    };
    let begun = async || {
        let w = World::unheld().await;
        w.assistant("a-1", "Release Writer", own(json!({})));
        w.agrees(much()).await;
        assert!(!w.is_asked(less()).await);
        w
    };
    // In another chat it is the same.
    let w = begun().await;
    let mut there = less();
    there["chat"] = json!("c-2");
    assert!(!w.is_asked(there).await);
    // Another assistant with the same tools.
    w.assistant("a-2", "Release Writer", own(json!({})));
    let mut other = less();
    other["assistant"] = json!("a-2");
    assert!(w.is_asked(other).await);
    // Another plugin.
    w.env.plugin("other", all(), json!([]));
    let other = request(&w.env.services, "other", "chat.send", with(less()), true).await;
    asked(other, "tools_unasked");
    // Another reason.
    let w = begun().await;
    w.env.services.codemie.held().chats.unguarded = true;
    assert!(w.is_asked(less()).await);
    // More tools, others, and fewer: the list is another one. So it is with what else brings some.
    let tools = |all: Value| json!({ "toolkits": mail(all) });
    for now in [
        tools(json!([{"name": "send_mail"}, {"name": "read_mail"}, {"name": "burn_mail"}])),
        tools(json!([{"name": "send_mail"}, {"name": "burn_mail"}])),
        tools(json!([{"name": "send_mail"}])),
        json!({"context": [{"context_type": "provider", "name": "tides"}]}),
        json!({"enable_image_generation": true}),
        json!({"smart_tool_selection_enabled": true}),
    ] {
        let w = begun().await;
        w.assistant("a-1", "Release Writer", own(now.clone()));
        assert!(w.is_asked(less()).await, "{now}");
    }
    // Another policy: fewer tools wait now.
    let w = World::unheld().await;
    w.chat_wants(json!("ask_for_approval"));
    w.assistant("a-1", "Release Writer", locked("approve_for_me"));
    w.agrees(much()).await;
    assert!(!w.is_asked(less()).await);
    w.assistant("a-1", "Release Writer", locked("auto_approve"));
    assert!(w.is_asked(less()).await);
}

/// What the assistant has of its own is in the list too, beside what the message brings.
#[tokio::test]
async fn pictures_are_said_once_and_data_sources_by_whose_they_are() {
    let w = World::unheld().await;
    let mut own = locked("auto_approve");
    own["toolkits"] = json!([]);
    own["context"] = json!([{"context_type": "code", "name": "harbor-code"}]);
    own["enable_image_generation"] = json!(true);
    w.assistant("a-1", "Release Writer", own);
    let more = json!({"images": true, "web": true, "sources": ["d-1"]});
    let (_, facts) = asked(w.ask("chat.send", with(more)).await, "tools_unasked");
    let line = |kind: &str| json!({"kind": kind, "name": null});
    let one = json!({"kind": "sources", "name": null, "count": 1});
    let all = json!([one, line("web"), line("images"), one]);
    assert_eq!(facts["tools"], all);
}

#[tokio::test]
async fn in_an_auto_chat_a_yes_covers_less_of_that_chat() {
    let w = World::unheld().await;
    w.assistant("a-1", "Release Writer", json!({}));
    w.lets_all_run("c-1").await;
    w.lets_all_run("c-2").await;
    let much = || json!({"files": [text("a.txt")], "web": true});
    w.agrees(much()).await;
    assert!(!w.is_asked(json!({"web": true})).await);
    assert!(w.is_asked(json!({"code": true})).await);
    assert!(w.is_asked(json!({"web": true, "chat": "c-2"})).await);
    // What another chat loses is nothing to this one, and it goes with its own.
    w.agrees(json!({"web": true, "chat": "c-2"})).await;
    let cleared = async |chat: &str| {
        let args = json!({ "chat": chat });
        let (token, _) = asked(w.ask("chat.clear", args).await, "chat_clear");
        value(w.choose(&token, json!(true)).await);
        w.lets_all_run(chat).await;
    };
    cleared("c-2").await;
    assert!(w.is_asked(json!({"web": true, "chat": "c-2"})).await);
    assert!(!w.is_asked(json!({"web": true})).await);
    cleared("c-1").await;
    assert!(w.is_asked(json!({"web": true})).await);
}

#[tokio::test]
async fn two_yeses_dont_add_up() {
    let w = World::unheld().await;
    let (web, code) = (json!({"web": true}), json!({"code": true}));
    let both = json!({"web": true, "code": true});
    w.agrees(web.clone()).await;
    w.agrees(code.clone()).await;
    // Each holds beside the other, and none of them is about both.
    assert!(!w.is_asked(web.clone()).await);
    assert!(!w.is_asked(code.clone()).await);
    assert!(w.is_asked(both.clone()).await);
    w.agrees(json!({"files": [text("a.txt")]})).await;
    w.agrees(json!({"files": [pdf()]})).await;
    let files = json!({"files": [text("a.txt"), pdf()]});
    assert!(w.is_asked(files).await);
    w.agrees(both.clone()).await;
    assert!(!w.is_asked(both).await);
}

#[tokio::test]
async fn a_yes_to_more_ends_as_every_other() {
    let much = || json!({"files": [text("a.txt")], "web": true});
    let w = World::unheld().await;
    // The plugin goes, with all of its yeses.
    w.agrees(json!({"code": true})).await;
    w.agrees(much()).await;
    w.env.services.codemie.forget("other");
    assert!(!w.is_asked(json!({"web": true})).await);
    w.env.services.codemie.forget("codemie");
    for less in [json!({"code": true}), json!({"web": true}), much()] {
        assert!(w.is_asked(less).await);
    }
    // The account signs out.
    w.agrees(much()).await;
    assert!(!w.is_asked(json!({"web": true})).await);
    w.env
        .services
        .codemie
        .save(account(&w.server, "mira"))
        .unwrap();
    assert!(w.is_asked(json!({"web": true})).await);
    assert!(w.is_asked(much()).await);
}

#[tokio::test]
async fn a_thousand_yeses_are_remembered_at_most() {
    let w = World::unheld().await;
    let c = &w.env.services.codemie;
    let who = &caller(&w.env.services, "codemie").unwrap();
    let under = c.session().unwrap().generation;
    let crew = Crew::read(c, "a-1", under).await.unwrap();
    let tree = &crew.with(c, [None, None]).await.unwrap();
    let question = async |n: usize| {
        let at = Where {
            who,
            assistant: "a-1",
            tree,
            chat: None,
            under,
        };
        let adds = Adds {
            sources: vec![format!("d-{n}")],
            ..Adds::default()
        };
        let sent = Sent {
            policy: Policy::Smart,
            adds,
            model: None,
            strict: false,
        };
        unheld(c, at, &sent).await.unwrap()
    };
    let agrees = async |n| question(n).await.unwrap().agreed(c, who).unwrap();
    for n in 0..1000 {
        agrees(n).await;
    }
    assert!(question(0).await.is_none() && question(999).await.is_none());
    // One more, and it is the only one.
    agrees(1000).await;
    assert!(question(1000).await.is_none());
    assert!(question(0).await.is_some() && question(999).await.is_some());
}
