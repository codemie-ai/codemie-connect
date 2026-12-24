//! The CodeMie account Connect is signed in to, and the sign-in itself.
//!
//! One account for all plugins, in `<private>/credentials/codemie/account.json` (0600 in a 0700
//! folder, replaced atomically, never through a link). Each sign-in and sign-out raises the
//! *generation*: a request that began under an older one changes nothing any more.
//!
//! A sign-in (`Attempt`) listens on a random port of this computer for two minutes while the
//! user's browser signs in. The server then sends the browser to
//! `http://localhost:<port>/auth?token=<base64 JSON>` with the session itself, and with nothing
//! that ties it to our request, so any page or program here could send one too, and whoever has the
//! port gets it. Hence: the port stays Connect's for as long as the page of the login may still be
//! open (`HOLD`), and what comes after the sign-in is over is thrown away; only a
//! browser's own navigation to that address counts, a wrong one leaves the listener waiting, the
//! server is asked whose session it is, and only the user's yes to that name saves it. The request
//! line is a credential and is never logged.
use super::analytics::Reports;
use super::api::{Fail, Sent};
use super::catalog::{models, Category};
use super::chat;
use super::icons::Icons;
use super::Codemie;
use crate::commands::codemie_server::valid_origin;
use crate::plugins::registry::PluginPaths;
use crate::plugins::services::cas::sha_hex;
use crate::plugins::services::lock;
use crate::plugins::services::settings::write_private;
use crate::plugins::tree::delete_path;
use crate::signin_page::{self, Hint, Page, State, UNCHANGED};
use base64::Engine;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, AUTHORIZATION, COOKIE};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, Semaphore};
use tokio::task::{AbortHandle, JoinSet};
use tokio::time::Instant;

mod cookies;
mod ended;

/// How long the listener waits for the browser.
pub(super) const LIFE: Duration = Duration::from_secs(120);
/// How long it keeps its port in all, from the start.
const HOLD: Duration = Duration::from_secs(15 * 60);
/// Ports that are kept after their sign-in at once.
const HELD: usize = 4;
/// A request to the listener: at most this long, and read (or answered) within this time.
const HEAD_LIMIT: usize = 32 * 1024;
const HEAD_TIME: Duration = Duration::from_secs(5);
/// Requests to the listener at once; more wait for a place.
const PLACES: usize = 16;
/// Good answers that wait while the user looks at an earlier one.
const WAITING: usize = 4;
const USER_TIME: Duration = Duration::from_secs(15);
const FILE_LIMIT: u64 = 256 * 1024;

/// A cookie's value or a token. Its `Debug` doesn't show it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret")
    }
}

impl Secret {
    /// Only what may stand in a header as one cookie's value: visible ASCII without `;`, and not
    /// empty (`""` is).
    fn checked(text: &str) -> Option<Secret> {
        let fits = !text.trim_matches('"').is_empty()
            && text.bytes().all(|b| b.is_ascii_graphic() && b != b';');
        fits.then(|| Secret(text.into()))
    }

    #[cfg(test)]
    pub(super) fn new(text: &str) -> Secret {
        Secret(text.into())
    }
}

/// Whose session it is, as the server says it.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct User {
    id: String,
    pub name: Option<String>,
    /// Some have none. A plugin gets the id then: it has to tell one person from the next.
    pub username: Option<String>,
    pub email: Option<String>,
}

impl User {
    /// From `/v1/user`; `None` when it names nobody.
    fn of(v: &Value) -> Option<User> {
        Some(User {
            id: super::text(&v["user_id"])?,
            name: super::text(&v["name"]),
            username: super::text(&v["username"]),
            email: super::text(&v["email"]),
        })
    }

    /// Their id on the server.
    pub(super) fn id(&self) -> &str {
        &self.id
    }

    /// What to call them.
    pub(super) fn shown(&self) -> &str {
        [&self.name, &self.username, &self.email]
            .into_iter()
            .flatten()
            .next()
            .unwrap_or(&self.id)
    }
}

/// A signed-in account. Its `Debug` shows none of it.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Account {
    pub origin: String,
    #[serde(default)]
    pub cookies: BTreeMap<String, Secret>,
    #[serde(default)]
    pub token: Option<Secret>,
    #[serde(default)]
    pub user: User,
}

impl std::fmt::Debug for Account {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Account")
    }
}

impl Account {
    /// The header that signs a request in: all cookies, or the token.
    pub(super) fn credential(&self, by_token: bool) -> Result<(HeaderName, HeaderValue), Fail> {
        let (name, text) = match &self.token {
            Some(token) if by_token => (AUTHORIZATION, format!("Bearer {}", token.0)),
            _ => {
                let pairs = self.cookies.iter().map(|(k, v)| format!("{k}={}", v.0));
                (COOKIE, pairs.collect::<Vec<_>>().join("; "))
            }
        };
        let mut value = HeaderValue::from_str(&text).map_err(|_| Fail::of("expired"))?;
        value.set_sensitive(true);
        Ok((name, value))
    }

    /// This account with the cookies an answer renews. `None` when there is nothing new.
    fn renewed(&self, headers: &HeaderMap) -> Option<Account> {
        let cookies = cookies::renewed(&self.cookies, headers);
        (cookies != self.cookies).then(|| Account {
            cookies,
            ..self.clone()
        })
    }

    /// What tells this account from another one later, naming neither.
    pub(super) fn mark(&self) -> String {
        sha_hex(format!("{}\n{}", self.origin, self.user.id).as_bytes())
    }

    #[cfg(test)]
    pub(super) fn sample(
        origin: &str,
        cookies: &[(&str, &str)],
        token: Option<&str>,
        user: &Value,
    ) -> Account {
        Account {
            origin: origin.into(),
            cookies: cookies
                .iter()
                .map(|(k, v)| (k.to_string(), Secret::new(v)))
                .collect(),
            token: token.map(Secret::new),
            user: User::of(user).unwrap(),
        }
    }
}

/// Reads a small file of Connect's private folder, never through a link.
pub(super) fn private_file(file: &Path) -> Option<Value> {
    let m = std::fs::symlink_metadata(file).ok()?;
    if !m.is_file() || m.len() > FILE_LIMIT {
        return None;
    }
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// The account a file holds, when it is one Connect could have saved.
pub(super) fn stored(file: &Path) -> Option<Account> {
    let account: Account = serde_json::from_value(private_file(file)?).ok()?;
    let good = valid_origin(&account.origin).as_ref() == Some(&account.origin)
        && !(account.cookies.is_empty() && account.token.is_none())
        && !account.user.id.is_empty();
    good.then_some(account)
}

/// Deletes the sign-in, if there is one.
pub fn forget_account(paths: &PluginPaths) -> std::io::Result<()> {
    let file = paths.codemie_account();
    delete_path(file.parent().unwrap_or(&file))
}

// ------------------------------------------------------------------ the account in use

/// The account in use and what is known under it.
#[derive(Default)]
pub(super) struct Held {
    /// The file was read (at the first call, not at the start of Connect).
    loaded: bool,
    pub generation: u64,
    pub account: Option<Arc<Account>>,
    /// The server refuses the cookies and takes the token.
    by_token: bool,
    /// The last answer said that the session has ended.
    pub expired: bool,
    /// What the server said when it was asked about that.
    ended: ended::Asked,
    /// The last answer of `account.get`.
    pub known: Option<Value>,
    /// Whether the server searches people for the account; `None`: it didn't say yet.
    pub searches: Option<bool>,
    /// The categories of assistants and of skills, and when they were read.
    pub categories: HashMap<&'static str, (Instant, Arc<Vec<Category>>)>,
    pub models: models::Kept,
    pub icons: Icons,
    pub reports: Reports,
    /// Its chats: answers on their way, histories, and which tools may run.
    pub chats: chat::Kept,
}

impl Held {
    pub(super) fn signed_in(&self) -> bool {
        self.account.is_some()
    }

    /// Another account, or none. Everything kept for the old one goes; what a later feature keeps
    /// for an account (streams, allowed tools) must go here too.
    fn change(&mut self, account: Option<Account>) {
        let why = if account.is_some() {
            "cancelled"
        } else {
            "signed_out"
        };
        self.chats.streams.end_all(why);
        *self = Held {
            loaded: true,
            generation: self.generation + 1,
            account: account.map(Arc::new),
            ..Held::default()
        };
    }
}

/// The account a request began with.
pub(super) struct Session {
    pub generation: u64,
    pub account: Arc<Account>,
    pub by_token: bool,
    ended: ended::Asked,
}

impl Codemie {
    /// The account state, read from its file the first time.
    pub(super) fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        let mut held = lock(&self.held);
        if !held.loaded {
            held.loaded = true;
            held.account = stored(&self.paths.codemie_account()).map(Arc::new);
        }
        held
    }

    pub(super) fn session(&self) -> Result<Session, Fail> {
        let held = self.held();
        let account = held.account.clone().ok_or_else(|| Fail::of("signed_out"))?;
        Ok(Session {
            generation: held.generation,
            by_token: held.by_token || account.cookies.is_empty(),
            account,
            ended: held.ended.clone(),
        })
    }

    /// Grows with each sign-in and sign-out: what belongs to an older number is stale.
    pub fn generation(&self) -> u64 {
        self.held().generation
    }

    /// Fails when `session`'s account isn't the one in use any more.
    pub(super) fn still(&self, session: &Session) -> Result<(), Fail> {
        self.still_under(session.generation)
    }

    /// The same for the account that `generation` was read with.
    pub(super) fn still_under(&self, generation: u64) -> Result<(), Fail> {
        let held = self.held();
        if held.generation == generation {
            return Ok(());
        }
        Err(Fail::of(if held.account.is_some() {
            "cancelled"
        } else {
            "signed_out"
        }))
    }

    /// Whether the session still holds, as an answer to it (`fail`: `None` for a good one) shows.
    pub(super) fn heard(&self, session: &Session, fail: Option<&Fail>) {
        let mut held = self.held();
        if held.generation == session.generation {
            match fail.map(|f| f.code) {
                None => held.expired = false,
                Some("expired") => held.expired = true,
                Some(_) => {}
            }
        }
    }

    /// Keeps what a good answer says about the session: cookies it renewed, and that the token
    /// was needed. Nothing of it brings back an account that was changed or removed meanwhile, nor
    /// older cookies: this answer can have taken minutes.
    pub(super) fn renewed(&self, session: &Session, sent: &Sent) {
        let mut held = self.held();
        let Some(account) = held.account.clone() else {
            return;
        };
        if held.generation != session.generation {
            return;
        }
        held.by_token |= sent.by_token;
        if !self.paths.codemie_account().is_file() {
            // Removed with the last plugin that used it.
            held.change(None);
            return;
        }
        // Only a renewal replaces the account of one generation. One since the request was sent has
        // newer cookies than this answer, or as good ones.
        if !Arc::ptr_eq(&account, &session.account) {
            return;
        }
        if let Some(next) = account.renewed(sent.response.headers()) {
            match self.write(&next) {
                Ok(()) => held.account = Some(Arc::new(next)),
                Err(e) => log::warn!("[codemie] a renewed sign-in wasn't kept: {}", e.message),
            }
        }
    }

    fn write(&self, account: &Account) -> Result<(), Fail> {
        let file = self.paths.codemie_account();
        let failed = |why: String| {
            log::warn!("[codemie] the account file wasn't written: {why}");
            Fail::new("server", "Connect can't save your CodeMie sign-in")
        };
        if std::fs::symlink_metadata(&file).is_ok_and(|m| !m.is_file()) {
            return Err(failed("something else is in its place".into()));
        }
        let value = serde_json::to_value(account).map_err(|e| failed(e.to_string()))?;
        write_private(&file, &value).map_err(|e| failed(e.message))
    }

    /// Signs in as this account, in place of the one before.
    pub(super) fn save(&self, account: Account) -> Result<(), Fail> {
        let mut held = self.held();
        // What the user allowed in the chats of before isn't allowed in anybody's now.
        self.forget_tools()?;
        self.write(&account)?;
        let last = json!({"origin": account.origin, "account": account.mark()});
        if let Err(e) = write_private(&self.last_file(), &last) {
            log::warn!("[codemie] the last account wasn't noted: {}", e.message);
        }
        held.change(Some(account));
        Ok(())
    }

    /// Forgets the account, in memory first.
    pub(super) fn sign_out(&self) -> Result<(), Fail> {
        self.remove(&mut self.held())
    }

    /// The account in use. When there is none, its file is deleted again, in case an earlier
    /// sign-out couldn't: under one lock, so that this never ends a sign-in saved just now.
    pub(super) fn account_or_none_left(&self) -> Result<Option<Arc<Account>>, Fail> {
        let mut held = self.held();
        if held.account.is_none() {
            self.remove(&mut held)?;
        }
        Ok(held.account.clone())
    }

    fn remove(&self, held: &mut Held) -> Result<(), Fail> {
        held.change(None);
        let tools = self.forget_tools();
        forget_account(&self.paths).map_err(|e| {
            log::warn!("[codemie] the sign-in stays: {e}");
            Fail::new("server", "Connect can't delete your CodeMie sign-in")
        })?;
        tools
    }

    /// Signs out when no installed plugin may use CodeMie any more, and says whether it did.
    pub(super) fn sign_out_unused(&self) -> bool {
        let there = self.session().is_ok()
            || std::fs::symlink_metadata(self.paths.codemie_account()).is_ok();
        let unused = there && !crate::plugins::install::codemie_in_use(&self.paths);
        if unused {
            let _ = self.sign_out();
        }
        unused
    }

    fn last_file(&self) -> std::path::PathBuf {
        self.paths.codemie_state().join("last.json")
    }

    /// The server signed in to last.
    pub(super) fn last_origin(&self) -> Option<String> {
        valid_origin(private_file(&self.last_file())?["origin"].as_str()?)
    }

    /// Whether another account than this one was used before it.
    pub(super) fn is_another(&self, account: &Account) -> bool {
        private_file(&self.last_file())
            .and_then(|v| v["account"].as_str().map(|last| last != account.mark()))
            .unwrap_or(false)
    }
}

// ------------------------------------------------------------------ the sign-in

/// What the server put into the browser's address.
struct Login {
    cookies: BTreeMap<String, Secret>,
    token: Option<Secret>,
}

impl Login {
    /// Reads `token=<base64 of JSON>`. The server writes `+`, `/` and `=` as they are, so this
    /// reads the raw text: a form parser would make spaces of the `+`. A proxy can have cookies
    /// beside the session's, so one whose name has other signs is left out; a value that can't be
    /// one spoils the whole answer.
    fn read(query: &str) -> Option<Login> {
        let raw = query.split('&').find_map(|p| p.strip_prefix("token="))?;
        // In case a server or a browser encodes the answer after all.
        let text = percent_decoded(raw)?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(text)
            .ok()?;
        let v: Value = serde_json::from_slice(&bytes).ok()?;
        let mut cookies = BTreeMap::new();
        for (name, value) in v["cookies"].as_object().into_iter().flatten() {
            let is_named = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.');
            let is_proxys = name.starts_with("_oauth2_proxy") && name.bytes().all(is_named);
            if !is_proxys && name != "codemie_access_token" {
                continue;
            }
            cookies.insert(name.clone(), Secret::checked(value.as_str()?)?);
        }
        // `Bearer <token>`, or the token alone; nothing of any other scheme.
        let authorization = v["authorization"].as_str().unwrap_or("");
        let words: Vec<&str> = authorization.split_ascii_whitespace().collect();
        let token = match words[..] {
            [scheme, token] if scheme.eq_ignore_ascii_case("bearer") => Secret::checked(token),
            [token] if !token.eq_ignore_ascii_case("bearer") => Secret::checked(token),
            _ => None,
        };
        let is_some = !cookies.is_empty() || token.is_some();
        (is_some && cookies::fit(&cookies)).then_some(Login { cookies, token })
    }
}

/// `%2B` as `+`, once. `None`: a `%` with something else behind it.
pub(super) fn percent_decoded(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        if b == b'%' {
            let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &tail[2..];
        } else {
            out.push(b);
            rest = tail;
        }
    }
    Some(out)
}

/// The listeners of sign-ins that are over, the oldest first. They go with Connect.
#[derive(Default)]
pub(super) struct Over(Mutex<VecDeque<AbortHandle>>);

impl Over {
    fn keep(&self, listener: AbortHandle) {
        let mut all = lock(&self.0);
        all.retain(|one| !one.is_finished());
        all.push_back(listener);
        while all.len() > HELD {
            all.pop_front().iter().for_each(AbortHandle::abort);
        }
    }
}

impl Drop for Over {
    fn drop(&mut self) {
        lock(&self.0).iter().for_each(AbortHandle::abort);
    }
}

/// A sign-in under way. It ends with `end`, when dropped, or after two minutes.
pub(super) struct Attempt {
    door: Arc<Door>,
    listener: AbortHandle,
    over: Arc<Over>,
}

impl Drop for Attempt {
    fn drop(&mut self) {
        self.end();
        self.over.keep(self.listener.clone());
    }
}

impl Attempt {
    /// Starts to listen for a browser that signs in at `origin`.
    pub(super) async fn start(
        client: Client,
        origin: &str,
        over: &Arc<Over>,
    ) -> Result<Attempt, Fail> {
        let (v4, v6) = bind().await.map_err(|e| {
            log::warn!("[codemie] no port for a sign-in: {e}");
            Fail::new(
                "server",
                "Connect can't wait for your browser on this computer",
            )
        })?;
        let port = v4.local_addr().map_err(|_| Fail::of("server"))?.port();
        let door = Arc::new(Door {
            origin: origin.into(),
            port,
            client,
            came: Mutex::default(),
            changed: Notify::new(),
        });
        let began = Instant::now();
        let listener = tokio::spawn({
            let door = door.clone();
            async move {
                let late = async {
                    tokio::time::sleep_until(began + LIFE).await;
                    door.shut("slow");
                    tokio::time::sleep_until(began + HOLD).await;
                };
                tokio::select! {
                    () = listen(v4, v6, &door) => {}
                    () = late => {}
                }
            }
        });
        Ok(Attempt {
            door,
            listener: listener.abort_handle(),
            over: over.clone(),
        })
    }

    pub(super) fn port(&self) -> u16 {
        self.door.port
    }

    pub(super) fn origin(&self) -> &str {
        &self.door.origin
    }

    /// Whether a browser may still come.
    pub(super) fn is_open(&self) -> bool {
        !self.door.is_over()
    }

    pub(super) fn end(&self) {
        self.door.shut("cancelled");
        lock(&self.door.came).accounts.clear();
    }

    /// The next session a browser brings, with its name from the server.
    pub(super) async fn next(&self) -> Result<Account, Fail> {
        loop {
            let changed = self.door.changed.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let mut came = lock(&self.door.came);
                match came.over {
                    Some("cancelled") => return Err(Fail::of("cancelled")),
                    over => {
                        if let Some(account) = came.accounts.pop_front() {
                            return Ok(account);
                        }
                        if over.is_some() {
                            return Err(Fail::new(
                                "slow",
                                "Your browser didn't finish the sign-in in two minutes. Try again",
                            ));
                        }
                    }
                }
            }
            changed.await;
        }
    }
}

#[derive(Default)]
struct Came {
    accounts: VecDeque<Account>,
    /// Why nobody can come any more.
    over: Option<&'static str>,
}

/// Where the browser comes back to.
struct Door {
    origin: String,
    port: u16,
    client: Client,
    came: Mutex<Came>,
    changed: Notify,
}

impl Door {
    fn shut(&self, why: &'static str) {
        lock(&self.came).over.get_or_insert(why);
        self.changed.notify_waiters();
    }

    fn is_over(&self) -> bool {
        lock(&self.came).over.is_some()
    }

    /// Whether this session is good: the server says whose it is, and it is kept for the user to
    /// look at.
    async fn enter(&self, login: Login) -> bool {
        let account = Account {
            origin: self.origin.clone(),
            cookies: login.cookies,
            token: login.token,
            user: User::default(),
        };
        let known = tokio::time::timeout(USER_TIME, named(&self.client, account)).await;
        let Ok(Ok(account)) = known else {
            return false;
        };
        let mut came = lock(&self.came);
        if came.over.is_some() || came.accounts.len() >= WAITING {
            return false;
        }
        came.accounts.push_back(account);
        self.changed.notify_waiters();
        true
    }
}

/// The account with its user, asked from the server.
async fn named(client: &Client, account: Account) -> Result<Account, Fail> {
    let sent = ended::whose(client, &account, false).await?;
    let account = account.renewed(sent.response.headers()).unwrap_or(account);
    let user = ended::user_of(sent).await?;
    Ok(Account { user, ..account })
}

/// A free port, at `127.0.0.1` and at `::1` where this computer has it: a browser may try either
/// for `localhost`, so a port somebody else has at `::1` won't do.
async fn bind() -> std::io::Result<(TcpListener, Option<TcpListener>)> {
    for _ in 0..50 {
        let v4 = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        if let Some(both) = pair(v4).await {
            return Ok(both);
        }
    }
    Err(ErrorKind::AddrInUse.into())
}

async fn pair(v4: TcpListener) -> Option<(TcpListener, Option<TcpListener>)> {
    let port = v4.local_addr().ok()?.port();
    match TcpListener::bind((Ipv6Addr::LOCALHOST, port)).await {
        Ok(v6) => Some((v4, Some(v6))),
        Err(e) if matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied) => None,
        // This computer has no ::1.
        Err(_) => Some((v4, None)),
    }
}

/// Serves the port until it is dropped, and its connections with it.
async fn listen(v4: TcpListener, v6: Option<TcpListener>, door: &Arc<Door>) {
    let places = Arc::new(Semaphore::new(PLACES));
    let mut talks = JoinSet::new();
    loop {
        let Ok(place) = places.clone().acquire_owned().await else {
            return;
        };
        let accepted = tokio::select! {
            a = v4.accept() => a,
            a = async {
                match &v6 {
                    Some(v6) => v6.accept().await,
                    None => std::future::pending().await,
                }
            } => a,
        };
        while talks.try_join_next().is_some() {}
        match accepted {
            Ok((stream, _)) => {
                let door = door.clone();
                talks.spawn(async move {
                    talk(stream, &door).await;
                    drop(place);
                });
            }
            // Too many open files, say: it passes.
            Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    }
}

/// One request and its answer.
async fn talk(mut stream: TcpStream, door: &Door) {
    let Ok(Some(head)) = tokio::time::timeout(HEAD_TIME, head(&mut stream)).await else {
        return;
    };
    let answer = match asked(&head, door.port) {
        // What it brings isn't looked at, and the server never hears of it.
        Asked::SignIn(_) if door.is_over() => moved("/over"),
        Asked::SignIn(query) => {
            let is_good = match Login::read(query) {
                Some(login) => door.enter(login).await,
                None => false,
            };
            match is_good {
                true => moved("/done"),
                false if door.is_over() => moved("/over"),
                false => page(
                    "400 Bad Request",
                    State::Error,
                    "Sign-in didn't complete",
                    "Go back to CodeMie Connect and try again.",
                ),
            }
        }
        Asked::Done => page(
            "200 OK",
            State::Success,
            "Almost done",
            "Go back to CodeMie Connect and confirm that this is your account. You can close this tab.",
        ),
        Asked::Over => page(
            "200 OK",
            State::Neutral,
            "This sign-in is over",
            "Go back to CodeMie Connect. If you aren't signed in there yet, start again.",
        ),
        Asked::Nothing => page(
            "404 Not Found",
            State::Neutral,
            "Nothing here",
            "You can close this tab.",
        ),
    };
    let _ = tokio::time::timeout(HEAD_TIME, async {
        stream.write_all(answer.as_bytes()).await?;
        stream.shutdown().await
    })
    .await;
}

/// A request without its body; `None` when it is too long, isn't text or breaks off.
async fn head(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        let from = head.len().saturating_sub(3);
        head.extend_from_slice(&chunk[..n]);
        if head.len() > HEAD_LIMIT {
            return None;
        }
        if let Some(end) = head[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            head.truncate(from + end);
            return String::from_utf8(head).ok();
        }
    }
}

enum Asked<'a> {
    /// The query, which should hold a session.
    SignIn(&'a str),
    Done,
    Over,
    Nothing,
}

/// What a request asks for. Only a page the browser itself opens at this very address counts: not
/// what a script, a picture or a frame of another page sends, nor another name for this computer.
fn asked(head: &str, port: u16) -> Asked<'_> {
    let mut lines = head.split("\r\n");
    let first: Vec<&str> = lines.next().unwrap_or("").split(' ').collect();
    let ["GET", target, "HTTP/1.1" | "HTTP/1.0"] = first[..] else {
        return Asked::Nothing;
    };
    let mut hosts = 0;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Asked::Nothing;
        };
        let (name, value) = (name.to_ascii_lowercase(), value.trim().to_ascii_lowercase());
        let good = match name.as_str() {
            "host" => {
                hosts += 1;
                value == format!("localhost:{port}") || value == format!("127.0.0.1:{port}")
            }
            "sec-fetch-mode" => value == "navigate",
            "sec-fetch-dest" => value == "document",
            _ => true,
        };
        if !good {
            return Asked::Nothing;
        }
    }
    if hosts != 1 {
        return Asked::Nothing;
    }
    match target.split_once('?') {
        Some(("/auth", query)) => Asked::SignIn(query),
        None if target == "/auth" => Asked::SignIn(""),
        None if target == "/done" => Asked::Done,
        None if target == "/over" => Asked::Over,
        _ => Asked::Nothing,
    }
}

/// Takes the browser off the address that holds the session.
fn moved(to: &str) -> String {
    format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
}

/// The user still has to say in Connect that this is their account.
const ONE_LEFT: Hint = Hint {
    class: "hint-success",
    icon: r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14M13 6l6 6-6 6"/></svg>"#,
    text: "One step left in the app",
};

/// A static page that loads nothing and has no script. It looks like the one of the Microsoft
/// sign-in.
fn page(status: &str, state: State, title: &'static str, message: &'static str) -> String {
    let hints: &[Hint] = match state {
        State::Success => &[ONE_LEFT],
        State::Error => &[UNCHANGED],
        State::Neutral => &[],
    };
    let body = signin_page::html(&Page {
        state,
        title,
        message,
        hints,
        // Its second half stays together, so that no single word stands in the last line.
        footer:
            "Your sign-in stays on this computer, and\u{a0}plugins\u{a0}never\u{a0}see\u{a0}it.",
        script: None,
    });
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}

#[cfg(test)]
mod tests;
