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
}
