//! `ctx.replyContext.provide({sources, contribute, playbooks})`: a plugin registers the sources
//! core may ask for reply context. The functions stay in the plugin's own worker (the prelude
//! keeps them); this side keeps only the declarations, so core can list them.
use super::{at, bad, lock, permission, Granted, Services};
use crate::plugins::host::HostError;
use serde_json::Value;

/// Most sources one plugin may register.
pub const MAX_SOURCES: usize = 8;

/// One source a plugin registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceDecl {
    pub id: String,
    pub name: String,
    pub private: bool,
}

/// What one plugin registered.
#[derive(Debug, Clone, Default)]
pub struct Registration {
    pub sources: Vec<SourceDecl>,
    pub playbooks: bool,
}

pub fn call(s: &Services, p: &Granted, name: &str, args: &Value) -> Result<Value, HostError> {
    match name {
        "replyContext.provide" => {
            if !p.uses.contains_key("replyContext") {
                return Err(permission(format!(
                    "{} didn't ask to give reply context when it was installed (uses.replyContext)",
                    p.id
                )));
            }
            let def = at(args, 0);
            if def["contribute"] != Value::Bool(true) {
                return Err(bad("ctx.replyContext.provide needs a contribute function"));
            }
            let sources = sources_of(p, &def["sources"])?;
            let playbooks = def["playbooks"] == Value::Bool(true);
            let ids: Vec<&str> = sources.iter().map(|d| d.id.as_str()).collect();
            let ids = serde_json::json!(ids);
            lock(&s.reply_context).insert(p.id.clone(), Registration { sources, playbooks });
            Ok(ids)
        }
        "replyContext.sent" => {
            if !p.flag("replyContext", "sent") {
                return Err(permission(format!(
                    "{} can't read messages you sent: that isn't granted (uses.replyContext.sent)",
                    p.id
                )));
            }
            s.core()?.plugin_sent(at(args, 0).clone()).map_err(|e| {
                HostError::new(crate::plugins::host::ErrorCode::PluginError, e.message)
            })
        }
        _ => Err(super::unsupported(name)),
    }
}

fn sources_of(p: &Granted, v: &Value) -> Result<Vec<SourceDecl>, HostError> {
    let Some(list) = v.as_array() else {
        if v.is_null() {
            return Ok(vec![SourceDecl {
                id: p.id.clone(),
                name: p.name.clone(),
                private: false,
            }]);
        }
        return Err(bad("sources must be a list of {id, name, private}"));
    };
    if list.len() > MAX_SOURCES {
        return Err(bad(format!(
            "a plugin may register at most {MAX_SOURCES} reply-context sources"
        )));
    }
    let mut out: Vec<SourceDecl> = Vec::new();
    for item in list {
        let id = item["id"].as_str().unwrap_or("");
        let valid = !id.is_empty()
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !valid {
            return Err(bad(format!(
                "“{id}” isn't a source id: use a-z, 0-9 and “-”"
            )));
        }
        if out.iter().any(|d| d.id == id) {
            return Err(bad(format!("the source id “{id}” is used twice")));
        }
        let name = item["name"].as_str().unwrap_or("").trim();
        out.push(SourceDecl {
            id: id.to_string(),
            name: if name.is_empty() { id } else { name }
                .chars()
                .take(80)
                .collect(),
            private: item["private"] == Value::Bool(true),
        });
    }
    Ok(out)
}

impl Services {
    /// The sources a plugin registered, in the order it gave them.
    pub fn reply_sources(&self, plugin: &str) -> Vec<SourceDecl> {
        lock(&self.reply_context)
            .get(plugin)
            .map(|r| r.sources.clone())
            .unwrap_or_default()
    }

    /// The plugins that registered reply-context sources.
    pub fn reply_plugins(&self) -> Vec<String> {
        lock(&self.reply_context).keys().cloned().collect()
    }

    /// True when the plugin's last registration gave `playbooks`.
    pub fn reply_has_playbooks(&self, plugin: &str) -> bool {
        lock(&self.reply_context)
            .get(plugin)
            .is_some_and(|r| r.playbooks)
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::Env;
    use super::*;
    use crate::plugins::host::ErrorCode;
    use serde_json::json;

    fn env() -> Env {
        let env = Env::with(None, super::super::http::Client::new());
        env.plugin("styler", json!({"replyContext": {"text": true}}), json!([]));
        env
    }

    fn provide(env: &Env, plugin: &str, def: Value) -> Result<Value, HostError> {
        env.call(plugin, "replyContext.provide", json!([def]))
    }

    fn ids(env: &Env) -> Vec<String> {
        env.services
            .reply_sources("styler")
            .into_iter()
            .map(|d| d.id)
            .collect()
    }

    fn good() -> Value {
        json!({"contribute": true, "sources": [{"id": "style", "name": "Style"}]})
    }

    #[test]
    fn provide_rejects_without_agreed_uses() {
        let env = env();
        env.plugin("other", json!({"deliver": {"to": ["today"]}}), json!([]));
        let e = provide(&env, "other", good()).unwrap_err();
        assert_eq!(e.code, ErrorCode::Permission);
        assert!(env.services.reply_sources("other").is_empty());
        assert!(env.services.reply_plugins().is_empty());
    }

    #[test]
    fn invalid_calls_error_and_keep_the_prior_registration() {
        let env = env();
        provide(&env, "styler", good()).unwrap();
        let nine: Vec<Value> = (0..9).map(|i| json!({"id": format!("s{i}")})).collect();
        for bad_def in [
            json!({"contribute": true, "sources": nine}),
            json!({"contribute": true, "sources": [{"id": "Bad_Id"}]}),
            json!({"contribute": true, "sources": [{"id": ""}]}),
            json!({"contribute": true, "sources": [{"id": "a"}, {"id": "a"}]}),
            json!({"sources": [{"id": "other"}]}),
        ] {
            let e = provide(&env, "styler", bad_def).unwrap_err();
            assert_eq!(e.code, ErrorCode::PluginError);
            assert_eq!(ids(&env), vec!["style"]);
        }
    }

    #[test]
    fn a_valid_second_call_replaces_the_registration() {
        let env = env();
        provide(&env, "styler", good()).unwrap();
        provide(
            &env,
            "styler",
            json!({"contribute": true, "sources": [{"id": "a", "private": true}, {"id": "b"}]}),
        )
        .unwrap();
        let got = env.services.reply_sources("styler");
        assert_eq!(
            got.iter()
                .map(|d| (d.id.as_str(), d.private))
                .collect::<Vec<_>>(),
            vec![("a", true), ("b", false)]
        );
        assert_eq!(env.services.reply_plugins(), vec!["styler"]);
    }

    #[test]
    fn omitted_sources_gives_one_source_named_after_the_plugin() {
        let env = env();
        provide(&env, "styler", json!({"contribute": true})).unwrap();
        assert_eq!(
            env.services.reply_sources("styler"),
            vec![SourceDecl {
                id: "styler".into(),
                name: "styler plugin".into(),
                private: false
            }]
        );
    }

    #[test]
    fn forget_empties_the_registration() {
        let env = env();
        provide(&env, "styler", good()).unwrap();
        env.services.forget("styler");
        assert!(env.services.reply_sources("styler").is_empty());
        assert!(env.services.reply_plugins().is_empty());
    }

    mod sent_tests {
        use super::super::super::testing::Env;
        use super::*;
        use crate::ai::fake::FakeRunner;
        use crate::workspace::plugin_data::tests::{seed, source};
        use crate::workspace::test_core;
        use std::sync::Arc;

        fn mail(
            id: &str,
            at: i64,
            mine: bool,
            text: &str,
            to: &str,
        ) -> crate::workspace::models::Record {
            source(
                id,
                "message",
                "mail:inbox",
                at,
                json!({"channel": "mail", "title": format!("Subject {id}"), "text": text,
                    "from": "Taylor Reed", "fromAddress": "taylor@example.test",
                    "to": [{"emailAddress": {"name": to, "address": format!("{}@example.test", to.to_lowercase())}}],
                    "isMine": mine, "at": at, "conversationId": format!("c-{id}")}),
            )
        }

        fn chat(
            id: &str,
            at: i64,
            mine: bool,
            chat_id: &str,
            kind: &str,
        ) -> crate::workspace::models::Record {
            source(
                id,
                "message",
                &format!("chat:{chat_id}"),
                at,
                json!({"channel": "chat", "title": "Ops", "chatType": kind, "chatId": chat_id,
                    "text": "chat <b>text</b>", "from": "Taylor Reed", "isMine": mine, "at": at}),
            )
        }

        /// The chats catalog as sync stores it: `(chat id, chat type, member user ids)`.
        fn catalog(chats: &[(&str, &str, &[&str])]) -> crate::workspace::models::Record {
            let values: Vec<Value> = chats
                .iter()
                .map(|(id, kind, members)| {
                    json!({"id": id, "chatType": kind,
                        "members": members.iter().map(|u| json!({"userId": u, "displayName": u})).collect::<Vec<_>>()})
                })
                .collect();
            source(
                "chats",
                "catalog",
                "catalog",
                now_days(0),
                json!({"values": values}),
            )
        }

        fn world(records: Vec<crate::workspace::models::Record>) -> (tempfile::TempDir, Env) {
            let dir = tempfile::Builder::new()
                .prefix("connect-")
                .tempdir()
                .unwrap();
            let core = test_core(dir.path(), Arc::new(FakeRunner::new(vec![])), vec![]);
            seed(&core);
            {
                let mut r = core.repo().unwrap();
                for rec in records {
                    r.put_record(&rec).unwrap();
                }
            }
            let env = Env::with(Some(core), super::super::super::http::Client::new());
            env.plugin(
                "reader",
                json!({"replyContext": {"text": true, "sent": true}}),
                json!([]),
            );
            env.plugin(
                "textonly",
                json!({"replyContext": {"text": true}}),
                json!([]),
            );
            (dir, env)
        }

        fn sent(env: &Env, filter: Value) -> Result<Value, HostError> {
            env.call("reader", "replyContext.sent", json!([filter]))
        }

        fn now_days(d: i64) -> i64 {
            chrono::Utc::now().timestamp() - d * 86_400 + 60
        }

        #[test]
        fn sent_returns_only_mine_newest_first() {
            let (_d, env) = world(vec![
                mail("a", now_days(3), true, "old mine", "Ann"),
                mail("b", now_days(1), true, "new mine", "Bo"),
                mail("c", now_days(2), false, "not mine", "Cy"),
                chat("d", now_days(2), true, "19:ops", "group"),
                chat("e", now_days(1), false, "19:ops", "group"),
            ]);
            let got = sent(&env, json!({})).unwrap();
            let m = got["messages"].as_array().unwrap();
            let texts: Vec<&str> = m.iter().map(|x| x["text"].as_str().unwrap()).collect();
            assert_eq!(
                texts,
                vec!["new mine", "chat ‹b›text‹/b›", "old mine"],
                "{got}"
            );
            assert_eq!(m[0]["channel"], "mail");
            assert_eq!(m[0]["subject"], "Subject b");
            assert_eq!(m[0]["to"], json!(["Bo"]));
            assert_eq!(m[1]["channel"], "chat");
            assert_eq!(m[1]["chatType"], "group");
            assert_eq!(m[1]["to"], json!(["Ops"]));
            assert!(m[0]["at"].is_string());
        }

        #[test]
        fn filters_narrow_the_result() {
            let (_d, env) = world(vec![
                mail("a", now_days(3), true, "m1", "Ann"),
                mail("b", now_days(2), true, "m2", "Bo"),
                mail("old", now_days(100), true, "m-old", "Ann"),
                chat("c", now_days(1), true, "19:ops", "group"),
                chat("d", now_days(1), true, "19:other", "oneOnOne"),
            ]);
            let texts = |f: Value| -> Vec<String> {
                sent(&env, f).unwrap()["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x["text"].as_str().unwrap().to_string())
                    .collect()
            };
            assert_eq!(
                texts(json!({"channel": "mail"})),
                vec!["m2", "m1", "m-old"][..2]
            );
            assert_eq!(
                texts(json!({"channel": "mail", "days": 200})).len(),
                3,
                "days clamps to 180"
            );
            assert_eq!(
                texts(json!({"channel": "mail", "days": 0})).len(),
                0,
                "days clamps up to 1"
            );
            assert_eq!(texts(json!({"channel": "chat"})).len(), 2);
            assert_eq!(texts(json!({"chatId": "19:other"})).len(), 1);
            assert_eq!(
                texts(json!({"person": {"address": "ANN@example.test"}})),
                vec!["m1"]
            );
            assert_eq!(texts(json!({"limit": 2})).len(), 2);
            assert_eq!(texts(json!({"limit": 0})).len(), 1, "limit clamps up to 1");
            assert_eq!(
                texts(json!({"limit": 1000})).len(),
                4,
                "limit clamps to 200"
            );
        }

        #[test]
        fn teams_id_matches_the_one_on_one_chat_and_adds_to_address() {
            let (_d, env) = world(vec![
                mail("a", now_days(3), true, "m1", "Ann"),
                chat(
                    "c",
                    now_days(2),
                    true,
                    "19:me_u-ann@unq.gbl.spaces",
                    "oneOnOne",
                ),
                chat("d", now_days(1), true, "19:ops", "group"),
                catalog(&[
                    ("19:me_u-ann@unq.gbl.spaces", "oneOnOne", &["me-1", "u-ann"]),
                    ("19:ops", "group", &["me-1", "u-ann"]),
                ]),
            ]);
            let channels = |f: Value| -> Vec<String> {
                sent(&env, f).unwrap()["messages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| x["channel"].as_str().unwrap().to_string())
                    .collect()
            };
            let one = sent(&env, json!({"person": {"teamsId": "u-ann"}})).unwrap();
            let one = one["messages"].as_array().unwrap();
            assert_eq!(one.len(), 1, "{one:?}");
            assert_eq!(one[0]["channel"], "chat");
            assert_eq!(one[0]["chatType"], "oneOnOne");
            assert_eq!(
                channels(json!({"person": {"address": "ann@example.test", "teamsId": "u-ann"}})),
                vec!["chat", "mail"]
            );
            assert!(channels(json!({"person": {"teamsId": "u-nobody"}})).is_empty());
        }

        #[test]
        fn teams_id_matches_one_to_one_members_not_chat_id_substring() {
            let at_b = now_days(2);
            let (_d, env) = world(vec![
                // The id holds the Teams id, but the chat's members do not: no match.
                chat(
                    "a",
                    now_days(3),
                    true,
                    "19:u-ann_x@unq.gbl.spaces",
                    "oneOnOne",
                ),
                // The id does not hold it, the members do: match.
                chat("b", at_b, true, "19:other@unq.gbl.spaces", "oneOnOne"),
                // A group chat with that member: no match.
                chat("c", now_days(1), true, "19:ops", "group"),
                catalog(&[
                    ("19:u-ann_x@unq.gbl.spaces", "oneOnOne", &["me-1", "u-bob"]),
                    ("19:other@unq.gbl.spaces", "oneOnOne", &["me-1", "u-ann"]),
                    ("19:ops", "group", &["me-1", "u-ann", "u-bob"]),
                ]),
            ]);
            let got = sent(&env, json!({"person": {"teamsId": "u-ann"}})).unwrap();
            let m = got["messages"].as_array().unwrap();
            assert_eq!(m.len(), 1, "{got}");
            assert_eq!(m[0]["chatType"], "oneOnOne");
            let want = chrono::DateTime::from_timestamp(at_b, 0)
                .unwrap()
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            assert_eq!(m[0]["at"], want.as_str(), "the member's chat, not the id's");
        }

        #[test]
        fn text_is_cut_and_has_no_addresses_in_to() {
            let long = "x".repeat(5000);
            let (_d, env) = world(vec![mail("a", now_days(1), true, &long, "Ann")]);
            let got = sent(&env, json!({})).unwrap();
            let m = &got["messages"][0];
            assert_eq!(m["text"].as_str().unwrap().chars().count(), 2000);
            assert!(!got.to_string().contains("ann@example.test"), "{got}");
        }

        #[test]
        fn sent_is_refused_without_the_grant_and_when_signed_out() {
            let (_d, env) = world(vec![mail("a", now_days(1), true, "hi", "Ann")]);
            let e = env
                .call("textonly", "replyContext.sent", json!([{}]))
                .unwrap_err();
            assert_eq!(e.code, ErrorCode::Permission);
            let core = env.services.core().unwrap().clone();
            {
                let mut r = core.repo().unwrap();
                let mut c = r
                    .connection(crate::workspace::plugin_data::tests::ACCT)
                    .unwrap();
                c.status = "needs_login".into();
                r.save_connection(&c).unwrap();
            }
            let e = sent(&env, json!({})).unwrap_err();
            assert!(e.message.contains("Microsoft 365 isn't connected"), "{e}");
        }

        #[test]
        fn a_year_of_messages_reads_fast() {
            let mut recs = Vec::new();
            for i in 0..12_000 {
                recs.push(mail(
                    &format!("m{i}"),
                    now_days(1) - i * 1800,
                    i % 2 == 0,
                    "hello there",
                    "Ann",
                ));
            }
            let (_d, env) = world(recs);
            let t = std::time::Instant::now();
            let got = sent(&env, json!({"days": 180, "limit": 200})).unwrap();
            let ms = t.elapsed().as_millis();
            println!("SENT_MS days=180 limit=200: {ms}");
            assert!(ms < 1500, "reading a year of messages took {ms} ms");
            assert_eq!(got["messages"].as_array().unwrap().len(), 200);
        }
    }
}
