//! `ctx.codemie.call` of a plugin's host half (`main.js`), which has no page: a few calls that only
//! read, with the same check of the grant as from the page. It hears the host half's own six codes
//! (`From<Fail>`).
use super::*;

/// The calls it may make.
const HOST_HALF: [&str; 4] = ["account.get", "chat.list", "chat.running", "analytics.get"];

/// How many of one plugin run at once: half of the places at the server (`PLACES`), so that its own
/// page and the others keep some.
const AT_ONCE: usize = 4;

/// The places of each plugin's host half: a call has one until it is answered or dropped.
#[derive(Default)]
pub(super) struct Places(Mutex<HashMap<String, Arc<Semaphore>>>);

impl Places {
    fn of(&self, id: &str) -> Arc<Semaphore> {
        let mut all = lock(&self.0);
        let new = || Arc::new(Semaphore::new(AT_ONCE));
        all.entry(id.into()).or_insert_with(new).clone()
    }
}

/// Runs `op` for plugin `p`. Any call but those of `HOST_HALF` is `permission`, also one Connect
/// doesn't have.
pub async fn call(s: &Arc<Services>, p: &Granted, op: &str, args: Value) -> Result<Value, Fail> {
    if !HOST_HALF.contains(&op) {
        let (name, op) = (&p.name, cut(op, 40));
        let why = format!("{name} can't make the CodeMie call “{op}” in the background");
        return Err(Fail::new("permission", why));
    }
    let places = s.codemie.background.of(&p.id);
    let _place = places
        .try_acquire()
        .map_err(|_| Fail::new("limit", "Too many CodeMie calls at once"))?;
    let reply = request(s, &p.id, op, args, false).await?;
    // Only calls that need the page on screen ask. If one ever did here, nobody could answer.
    s.codemie.close_asked(&reply);
    match reply {
        Reply::Value(value) => Ok(value),
        Reply::Confirm { .. } => Err(Fail::of("permission")),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{self, all, signed_in, Answer, Server};
    use super::*;
    use crate::plugins::host::{ErrorCode, HostServices};
    use futures_util::FutureExt;

    #[tokio::test]
    async fn the_host_half_makes_four_calls_and_no_other() {
        let server = Server::codemie().await;
        let env = signed_in(&server, "mira");
        let four = ["account.get", "chat.list", "chat.running", "analytics.get"];
        let refused = |id: &'static str, op: &'static str, args: Value| {
            let made = env.call_async(id, "codemie.call", json!([op, args]));
            async move { made.await.unwrap_err().code }
        };
        let others = OPS.iter().map(|o| o.name).filter(|op| !four.contains(op));
        for op in others.chain(["account.password"]) {
            let code = refused("codemie", op, json!({})).await;
            assert_eq!(code, ErrorCode::Permission, "{op}");
        }
        // The four need the same part of the grant as from the plugin's page. An argument nobody
        // knows, so nothing runs: `plugin_error` says that the grant was enough.
        let parts = ["chat", "files", "skills", "analytics"];
        env.plugin("none", json!({}), json!([]));
        for part in parts {
            env.plugin(part, json!({"codemie": {part: true}}), json!([]));
        }
        for (op, part) in
            four.into_iter()
                .zip([None, Some("chat"), Some("chat"), Some("analytics")])
        {
            for id in parts.into_iter().chain(["none"]) {
                let enough = id != "none" && part.is_none_or(|part| part == id);
                let code = refused(id, op, json!({"nobody": 1})).await;
                let wanted = if enough {
                    ErrorCode::PluginError
                } else {
                    ErrorCode::Permission
                };
                assert_eq!(code, wanted, "{id} {op}");
            }
        }
        assert!(server.seen().is_empty(), "nothing left Connect");
    }

    #[tokio::test]
    async fn four_calls_of_one_plugin_run_at_once() {
        let server = Server::codemie_with(|_| Answer::json(json!([]))).await;
        let env = signed_in(&server, "mira");
        env.plugin("other", all(), json!([]));
        let running = |id: &'static str| {
            let args = json!(["chat.running"]);
            env.call_async(id, "codemie.call", args)
        };
        // The server doesn't answer them.
        let lists = "/v1/conversations";
        let _never = server.hold(lists);
        let mut open = Vec::new();
        for page in 0..4 {
            let args = json!(["chat.list", { "page": page }]);
            let mut call = env.services.spawn_async("codemie", "codemie.call", args);
            assert!(call.as_mut().now_or_never().is_none());
            open.push(call);
        }
        let mut open: Vec<_> = open.into_iter().map(tokio::spawn).collect();
        server.hears(lists, 3).await;
        let e = running("codemie").await.unwrap_err();
        assert_eq!(e.code, ErrorCode::Limit);
        // Neither another plugin nor the plugin's own page is held by them, at the server too.
        assert_eq!(running("other").await, Ok(json!([])));
        let page = testing::call(&env, "chat.folders", json!({}));
        let page = tokio::time::timeout(std::time::Duration::from_secs(10), page).await;
        assert_eq!(page.expect("it has no place"), Ok(json!([])));
        // A dropped call frees its place, and so does each that is answered.
        let dropped = open.pop().unwrap();
        dropped.abort();
        assert!(dropped.await.is_err());
        for _ in 0..2 {
            assert_eq!(running("codemie").await, Ok(json!([])));
        }
    }
}
