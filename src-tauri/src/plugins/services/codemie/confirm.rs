//! Connect's own dialogs for the CodeMie calls that need a yes. A call answers `Reply::Confirm`
//! with a token; the window shows the dialog with Rust's facts and sends the choice back with that
//! token (`answer`), or asks for more to show (`peek`). The plugin sees none of it.
//!
//! What a yes will do is kept here with its checked arguments (`Then`), so a token is worth
//! exactly that. It works once, for the plugin that asked, for ten minutes. One dialog is open at
//! a time, whichever plugin asked.
use super::session::{Account, Attempt};
use super::{Codemie, Fail, Reply};
use crate::plugins::services::lock;
use rand::RngCore;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// How long a dialog may stay open.
const LIFE: Duration = Duration::from_secs(10 * 60);

/// What an open dialog is about, and all that its yes needs.
pub(super) enum Then {
    /// Which server to sign in to.
    SignIn,
    /// The browser is on its way; the next dialog comes by itself (`peek {wait: true}`).
    Wait(Arc<Attempt>),
    /// “Continue as …?”: `found` is the very account whose name is shown.
    Identity {
        attempt: Arc<Attempt>,
        found: Box<Account>,
    },
    SignOut,
}

impl Then {
    /// The dialog went away without an answer: whatever runs for it ends.
    fn end(&self) {
        if let Then::Wait(attempt) | Then::Identity { attempt, .. } = self {
            attempt.end();
        }
    }
}

/// The dialog that is open.
pub(super) struct Ask {
    token: String,
    plugin: String,
    then: Then,
    until: Instant,
}

fn gone() -> Fail {
    Fail::new("not_found", "This question isn't open any more")
}

impl Codemie {
    /// Asks the user with the dialog `kind`: `facts` is what it shows, `then` what a yes does.
    pub(super) fn ask(
        &self,
        plugin: &str,
        kind: &'static str,
        facts: Value,
        then: Then,
    ) -> Result<Reply, Fail> {
        let mut open = lock(&self.asked);
        if open.as_ref().is_some_and(|a| a.until > Instant::now()) {
            return Err(Fail::new(
                "busy",
                "Connect is already asking you something about CodeMie. Answer that first",
            ));
        }
        Ok(opened(&mut open, plugin, kind, facts, then))
    }

    /// The next dialog in place of the open one, unless that one was answered meanwhile.
    pub(super) fn ask_next(
        &self,
        plugin: &str,
        token: &str,
        kind: &'static str,
        facts: Value,
        then: Then,
    ) -> Result<Reply, Fail> {
        let mut open = lock(&self.asked);
        if !is_open(open.as_ref(), plugin, token) {
            return Err(Fail::of("cancelled"));
        }
        Ok(opened(&mut open, plugin, kind, facts, then))
    }

    /// Uses a token up.
    pub(super) fn take(&self, plugin: &str, token: &str) -> Result<Then, Fail> {
        let mut open = lock(&self.asked);
        if !is_open(open.as_ref(), plugin, token) {
            return Err(gone());
        }
        open.take().map(|a| a.then).ok_or_else(gone)
    }

    /// Looks at an open dialog's business; its token stays good.
    pub(super) fn look<T>(
        &self,
        plugin: &str,
        token: &str,
        see: impl FnOnce(&Then) -> T,
    ) -> Result<T, Fail> {
        let open = lock(&self.asked);
        if !is_open(open.as_ref(), plugin, token) {
            return Err(gone());
        }
        open.as_ref().map(|a| see(&a.then)).ok_or_else(gone)
    }

    /// The plugin was unloaded: its open dialog is worth nothing any more.
    pub(super) fn drop_dialog(&self, plugin: &str) {
        let mut open = lock(&self.asked);
        if let Some(ask) = open.take_if(|a| a.plugin == plugin) {
            ask.then.end();
        }
    }
}

fn is_open(open: Option<&Ask>, plugin: &str, token: &str) -> bool {
    open.is_some_and(|a| a.plugin == plugin && a.token == token && a.until > Instant::now())
}

fn opened(
    open: &mut Option<Ask>,
    plugin: &str,
    kind: &'static str,
    facts: Value,
    then: Then,
) -> Reply {
    let mut random = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut random);
    let token: String = random.iter().map(|b| format!("{b:02x}")).collect();
    *open = Some(Ask {
        token: token.clone(),
        plugin: plugin.into(),
        then,
        until: Instant::now() + LIFE,
    });
    Reply::Confirm { token, kind, facts }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{all, asked, value};
    use super::super::{answer, peek, request};
    use super::*;
    use crate::plugins::services::testing::Env;
    use serde_json::json;

    fn env() -> Env {
        let env = Env::new();
        env.plugin("codemie", all(), json!([]));
        env.plugin("other", all(), json!([]));
        env
    }

    async fn sign_in(env: &Env, id: &str) -> Result<Reply, Fail> {
        request(&env.services, id, "account.signIn", json!({}), true).await
    }

    #[tokio::test]
    async fn a_token_works_once_for_its_plugin() {
        let env = env();
        let (token, _) = asked(sign_in(&env, "codemie").await, "sign_in");
        assert!(token.len() >= 32);
        // Another plugin's, or a guess: nothing happens, and the real one still works.
        for (id, t) in [
            ("other", token.as_str()),
            ("codemie", "guess"),
            ("codemie", ""),
        ] {
            let e = answer(&env.services, id, t, Value::Null).await.unwrap_err();
            assert_eq!(e.code, "not_found", "{id} {t}");
        }
        let e = answer(&env.services, "codemie", &token, Value::Null)
            .await
            .unwrap_err();
        assert_eq!(e.code, "cancelled");
        let e = answer(&env.services, "codemie", &token, Value::Null)
            .await
            .unwrap_err();
        assert_eq!(e.code, "not_found");
        // Each dialog has its own.
        let (next, _) = asked(sign_in(&env, "codemie").await, "sign_in");
        assert_ne!(next, token);
    }

    #[tokio::test]
    async fn a_peek_does_not_use_it_up() {
        let env = env();
        let (token, _) = asked(sign_in(&env, "codemie").await, "sign_in");
        for _ in 0..2 {
            let look = json!({"address": "codemie.example.com/"});
            assert_eq!(
                value(peek(&env.services, "codemie", &token, look).await),
                json!({"address": "https://codemie.example.com"})
            );
        }
        for wrong in [
            "http://codemie.example.com",
            "https://codemie.example.com/app",
            "",
        ] {
            let look = json!({"address": wrong});
            let e = peek(&env.services, "codemie", &token, look)
                .await
                .unwrap_err();
            assert_eq!(e.code, "bad", "{wrong}");
        }
        let look = json!({"address": "https://codemie.example.com"});
        let e = peek(&env.services, "other", &token, look)
            .await
            .unwrap_err();
        assert_eq!(e.code, "not_found");
        let e = answer(&env.services, "codemie", &token, Value::Null)
            .await
            .unwrap_err();
        assert_eq!(e.code, "cancelled");
    }

    #[tokio::test(start_paused = true)]
    async fn a_token_ends_after_ten_minutes() {
        let env = env();
        let (token, _) = asked(sign_in(&env, "codemie").await, "sign_in");
        tokio::time::advance(LIFE - std::time::Duration::from_secs(1)).await;
        assert_eq!(sign_in(&env, "codemie").await.unwrap_err().code, "busy");
        tokio::time::advance(std::time::Duration::from_secs(2)).await;
        let e = answer(
            &env.services,
            "codemie",
            &token,
            json!({"address": "https://codemie.example.com"}),
        )
        .await
        .unwrap_err();
        assert_eq!(e.code, "not_found");
        asked(sign_in(&env, "codemie").await, "sign_in");
    }

    #[tokio::test]
    async fn one_dialog_at_a_time() {
        let env = env();
        let (token, _) = asked(sign_in(&env, "codemie").await, "sign_in");
        for id in ["codemie", "other"] {
            assert_eq!(sign_in(&env, id).await.unwrap_err().code, "busy", "{id}");
        }
        let _ = answer(&env.services, "codemie", &token, Value::Null).await;
        asked(sign_in(&env, "other").await, "sign_in");
    }

    #[tokio::test]
    async fn a_no_is_cancelled() {
        let env = env();
        let (token, _) = asked(sign_in(&env, "codemie").await, "sign_in");
        let e = answer(&env.services, "codemie", &token, Value::Null)
            .await
            .unwrap_err();
        assert_eq!(e.code, "cancelled");
        assert!(env.opened.all().is_empty());
        // A yes without what the dialog asks for is a mistake, not a yes.
        let (token, _) = asked(sign_in(&env, "codemie").await, "sign_in");
        let e = answer(
            &env.services,
            "codemie",
            &token,
            json!({"address": "nowhere", "x": 1}),
        )
        .await
        .unwrap_err();
        assert_eq!(e.code, "bad");
        assert!(env.opened.all().is_empty());
    }
}
