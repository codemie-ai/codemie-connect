//! Connect's own dialogs for the CodeMie calls that need a yes. A call answers `Reply::Confirm`
//! with a token; the window shows the dialog with Rust's facts and sends the choice back with that
//! token (`answer`), or asks for more to show (`peek`). The plugin sees none of it.
//!
//! What a yes will do is kept here with its checked arguments (`Then`), so a token is worth
//! exactly that. It works once, for the plugin that asked, for ten minutes; whoever reads a skill in
//! its dialog gets ten more with each look, for an hour in all. One dialog is open at a time,
//! whichever plugin asked, and its place stays taken while an answer is carried out (`Place`), so
//! that the next step of a dialog can't lose it to another call.
use super::session::{Account, Attempt};
use super::{chat, install, Codemie, Fail, Reply};
use crate::plugins::services::lock;
use rand::RngCore;
use serde_json::Value;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// How long a dialog may stay open.
const LIFE: Duration = Duration::from_secs(10 * 60);
/// How long it can stay open in all when somebody reads in it.
const READING: Duration = Duration::from_secs(60 * 60);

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
    /// Something in a chat.
    Chat(chat::Then),
    /// A skill on this computer.
    Skill(install::Then),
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
    pub token: String,
    pub plugin: String,
    /// `None` while its answer is carried out.
    then: Option<Then>,
    until: Instant,
    began: Instant,
}

/// The place of a dialog whose answer is carried out. The next dialog may take it (`ask`); else it
/// is free again when this is dropped.
pub(super) struct Place<'a> {
    codemie: &'a Codemie,
    plugin: String,
    token: String,
}

impl Place<'_> {
    /// Asks with the dialog that follows this one, unless the plugin was unloaded or the window
    /// loaded again meanwhile.
    pub(super) fn ask(&self, kind: &'static str, facts: Value, then: Then) -> Result<Reply, Fail> {
        self.codemie
            .ask_next(&self.plugin, &self.token, kind, facts, then)
    }

    /// No other dialog follows: what is left to do can take a while, and holds nobody up.
    pub(super) fn free(&self) {
        self.codemie.close(|a| a.token == self.token);
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.free();
    }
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
        free(open.as_ref())?;
        if matches!(then, Then::Skill(_)) {
            self.windows.none_open()?;
        }
        Ok(opened(&mut open, plugin, kind, facts, then))
    }

    /// Fails while a dialog is open: what a next one would need isn't worth fetching.
    pub(in super::super) fn may_ask(&self) -> Result<(), Fail> {
        free(lock(&self.asked).as_ref())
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

    /// Uses a token up: what its dialog was about, and its place.
    pub(super) fn take(&self, plugin: &str, token: &str) -> Result<(Then, Place<'_>), Fail> {
        let mut open = lock(&self.asked);
        if !is_open(open.as_ref(), plugin, token) {
            return Err(gone());
        }
        let ask = open.as_mut().ok_or_else(gone)?;
        let then = ask.then.take().ok_or_else(gone)?;
        ask.token = fresh();
        ask.until = Instant::now() + LIFE;
        let place = Place {
            codemie: self,
            plugin: plugin.into(),
            token: ask.token.clone(),
        };
        Ok((then, place))
    }

    /// Looks at an open dialog's business; its token stays good, and that of a skill's longer: it
    /// can be a long text.
    pub(super) fn look<T>(
        &self,
        plugin: &str,
        token: &str,
        see: impl FnOnce(&Then) -> T,
    ) -> Result<T, Fail> {
        let mut open = lock(&self.asked);
        if !is_open(open.as_ref(), plugin, token) {
            return Err(gone());
        }
        let ask = open.as_mut().ok_or_else(gone)?;
        let then = ask.then.as_ref().ok_or_else(gone)?;
        if matches!(then, Then::Skill(_)) {
            ask.until = (Instant::now() + LIFE).min(ask.began + READING);
        }
        Ok(see(then))
    }

    /// Closes the dialog this reply asks with, when nobody will show it.
    pub(super) fn close_asked(&self, reply: &Reply) {
        if let Reply::Confirm { token, .. } = reply {
            self.close(|a| a.token == *token);
        }
    }

    /// Closes the open dialog if it is this one: its token is worth nothing any more.
    pub(super) fn close(&self, which: impl FnOnce(&Ask) -> bool) {
        let mut open = lock(&self.asked);
        if open.as_ref().is_some_and(which) {
            if let Some(then) = open.take().and_then(|a| a.then) {
                then.end();
            }
        }
    }
}

fn free(open: Option<&Ask>) -> Result<(), Fail> {
    match open.is_some_and(|a| a.until > Instant::now()) {
        false => Ok(()),
        true => Err(Fail::new(
            "busy",
            "Connect is already asking you something about CodeMie. Answer that first",
        )),
    }
}

fn is_open(open: Option<&Ask>, plugin: &str, token: &str) -> bool {
    open.is_some_and(|a| a.plugin == plugin && a.token == token && a.until > Instant::now())
}

fn fresh() -> String {
    let mut random = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut random);
    random.iter().map(|b| format!("{b:02x}")).collect()
}

fn opened(
    open: &mut Option<Ask>,
    plugin: &str,
    kind: &'static str,
    facts: Value,
    then: Then,
) -> Reply {
    let (token, began) = (fresh(), Instant::now());
    *open = Some(Ask {
        token: token.clone(),
        plugin: plugin.into(),
        then: Some(then),
        until: began + LIFE,
        began,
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
    async fn the_place_is_kept_between_two_dialogs() {
        let env = env();
        let c = &env.services.codemie;
        let (token, _) = asked(sign_in(&env, "codemie").await, "sign_in");
        let (_, place) = c.take("codemie", &token).unwrap();
        // While the answer is carried out nobody else gets in, and the token is used up.
        assert_eq!(sign_in(&env, "other").await.unwrap_err().code, "busy");
        assert!(c.take("codemie", &token).is_err());
        assert!(c.look("codemie", &token, |_| ()).is_err());
        let facts = json!({"plugin": "CodeMie", "name": "Mira Holt", "server": "x"});
        let next = place.ask("sign_out", facts, Then::SignOut);
        let (token, _) = asked(next, "sign_out");
        drop(place);
        // The next dialog has it now.
        assert_eq!(sign_in(&env, "other").await.unwrap_err().code, "busy");
        // Without a next one it is free again.
        drop(c.take("codemie", &token).unwrap());
        let (token, _) = asked(sign_in(&env, "other").await, "sign_in");
        // Unloaded while its answer is carried out: there is no next dialog.
        let (_, place) = c.take("other", &token).unwrap();
        env.services.codemie.forget("other");
        let next = place.ask("sign_out", json!({}), Then::SignOut);
        assert_eq!(next.unwrap_err().code, "cancelled");
        asked(sign_in(&env, "codemie").await, "sign_in");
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
