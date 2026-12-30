//! Whether a call that was refused means that the user's session has ended.
//!
//! A 401 is also what the server says when something an assistant uses refused a sign-in of its own,
//! and a page in place of an answer can be a filter's in front of the server. So only `/v1/user` ends
//! the session: before another call does, the server is asked whose session it is. One question is
//! for all calls that are refused at that time, and its answer for those just after it. It takes no
//! place among the calls, since those that wait for it can have them all; it is never asked about
//! itself; and it ends in time.
use super::super::api::{self, Call, Fail, Sent};
use super::super::Codemie;
use super::{Account, Session, User};
use reqwest::{Client, Method, Response};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::Instant;

/// How long an answer is good for the next calls.
const FRESH: Duration = Duration::from_secs(3);
/// How long the server may take for it.
const TIME: Duration = Duration::from_secs(10);
/// The longest answer that is read, in bytes.
const LONGEST: usize = 4 * 1024 * 1024;

/// The last answer, and when it came. Who holds the lock is asking, and the others wait.
pub(in super::super) type Asked = Arc<Mutex<Option<(Instant, Result<(), Fail>)>>>;

/// Asks the server whose session it is: with the cookies, and when those are refused and there is a
/// token too, once more with that alone. `by_token`: the cookies are known to be refused.
pub(super) async fn whose(
    client: &Client,
    account: &Account,
    by_token: bool,
) -> Result<Sent, Fail> {
    let call = Call::new(Method::GET, &["v1", "user"]);
    let by_token = by_token || account.cookies.is_empty();
    match api::send(client, account, by_token, &call).await {
        Err(f) if f.code == "expired" && !by_token && account.token.is_some() => {
            api::send(client, account, true, &call).await
        }
        sent => sent,
    }
}

/// Who that is.
pub(super) async fn user_of(sent: Sent) -> Result<User, Fail> {
    let user = api::parsed(&api::read(sent.response, LONGEST).await?)?;
    User::of(&user).ok_or_else(|| Fail::of("server"))
}

fn is_question(call: &Call<'_>) -> bool {
    call.path == ["v1", "user"]
}

/// What a refused call says while the session holds.
fn told(call: &Call<'_>, fail: Fail) -> Fail {
    if fail.code != "expired" {
        return fail;
    }
    let why = match call.path[..] {
        ["v1", "assistants", _, "model", ..] => {
            "This message was refused, though you are still signed in. Something this assistant uses refused its own sign-in, or a filter in front of CodeMie stopped the message"
        }
        _ => "CodeMie refused this, though you are still signed in",
    };
    Fail {
        code: "permission",
        message: why.into(),
        ..fail
    }
}

impl Codemie {
    /// Sends a call as the account in use, and once more only when the server doesn't take the
    /// account's cookies any more and does take its token.
    pub(in super::super) async fn sent(
        &self,
        session: &Session,
        call: &Call<'_>,
    ) -> Result<Response, Fail> {
        let account = &session.account;
        let client = self.client(&account.origin)?;
        let sent = match is_question(call) {
            true => whose(&client, account, session.by_token).await,
            false => api::send(&client, account, session.by_token, call).await,
        };
        self.still(session)?;
        let sent = match sent {
            Err(f) if f.code == "expired" && !is_question(call) => {
                let by_token = self.holds(session).await?;
                let sent = match by_token && !session.by_token {
                    true => api::send(&client, account, true, call).await,
                    false => Err(f),
                };
                self.still(session)?;
                sent.map_err(|f| told(call, f))
            }
            sent => sent,
        };
        self.heard(session, sent.as_ref().err());
        let sent = sent?;
        self.renewed(session, &sent);
        Ok(sent.response)
    }

    /// Why a call failed whose answer was read. `expired` is that only when the session has ended.
    pub(in super::super) async fn truly(
        &self,
        session: &Session,
        call: &Call<'_>,
        fail: Fail,
    ) -> Fail {
        let fail = match fail.code {
            "expired" if !is_question(call) => match self.holds(session).await {
                Ok(_) => told(call, fail),
                Err(f) => f,
            },
            _ => fail,
        };
        self.heard(session, Some(&fail));
        fail
    }

    /// Whether the session holds, and if so, whether by its token alone; else why not.
    async fn holds(&self, session: &Session) -> Result<bool, Fail> {
        let mut last = session.ended.lock().await;
        let fresh = last.as_ref().filter(|(at, _)| at.elapsed() < FRESH);
        let known = fresh.map(|(_, said)| said.clone());
        let said = match known {
            Some(said) => said,
            None => {
                let said = tokio::time::timeout(TIME, self.question(session)).await;
                let said = said.unwrap_or_else(|_| Err(Fail::of("slow")));
                self.heard(session, said.as_ref().err());
                *last = Some((Instant::now(), said.clone()));
                said
            }
        };
        drop(last);
        self.still(session)?;
        said?;
        Ok(self.session()?.by_token)
    }

    async fn question(&self, session: &Session) -> Result<(), Fail> {
        // Its cookies can have been renewed since the call began.
        let now = self.session()?;
        self.still(session)?;
        let client = self.client(&now.account.origin)?;
        let asked = async {
            let sent = whose(&client, &now.account, now.by_token).await?;
            self.renewed(&now, &sent);
            user_of(sent).await.map(drop)
        };
        // Any other refusal says nothing of what the call was about.
        asked.await.map_err(|f| match f.code {
            "expired" | "offline" | "slow" => f,
            _ => Fail::of("server"),
        })
    }
}

#[cfg(test)]
mod tests;
