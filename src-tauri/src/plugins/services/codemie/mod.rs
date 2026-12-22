//! CodeMie for plugins: `ctx.codemie.call(op, args)`. Connect holds the sign-in and offers a fixed
//! list of named calls; a plugin never sees an address, a header or the session.
//!
//! A call comes from the plugin's page through Connect's window (`plugins_request`'s
//! `frame_codemie`), which names the plugin itself and says whether that page is on screen. Here
//! it is checked in this order: the grant the user agreed to (`uses.codemie.<part>`), on screen
//! (for calls that change something), the arguments, and for some a yes in Connect's own dialog
//! (`confirm`). Its answer holds only the fields the design lists.
//!
//! - `session`: the account, its file, and the browser sign-in.
//! - `api`: requests to the server, and what its refusals mean.
//! - `confirm`: dialogs and their tokens.
//!
//! | op | needs | answer |
//! |---|---|---|
//! | `account.get` | any part | the account, its projects and what the server has turned on |
//! | `account.signIn` | any part, on screen, a yes | the same, after the browser signed in |
//! | `account.signOut` | any part, on screen, a yes | the same, signed out |
//!
//! To add one: a row in `OPS`, an arm in `run`, and for a dialog a `confirm::Then` with its arm in
//! `answer` (and in `peek`, when the dialog asks for more).
pub mod api;
mod confirm;
mod session;
#[cfg(test)]
pub(crate) mod testing;

pub use api::{Call, Fail};

use super::{Granted, Services};
use crate::commands::codemie_server::{api_base, codemie_org_defaults, valid_origin};
use crate::plugins::install;
use crate::plugins::registry::PluginPaths;
use confirm::Then;
use reqwest::{Client, Method};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use session::{Account, Attempt};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::Semaphore;

/// Requests to the server at once, streams aside.
const PLACES: usize = 8;
/// The most projects an account's answer lists.
const PROJECTS: usize = 2000;

/// The parts of `uses.codemie`.
const PARTS: [&str; 4] = ["chat", "files", "skills", "analytics"];

struct Op {
    name: &'static str,
    /// The part of the grant it needs; `None`: any.
    part: Option<&'static str>,
    /// It changes something, so it works only while the plugin's page is on screen.
    on_screen: bool,
}

const OPS: &[Op] = &[
    Op {
        name: "account.get",
        part: None,
        on_screen: false,
    },
    Op {
        name: "account.signIn",
        part: None,
        on_screen: true,
    },
    Op {
        name: "account.signOut",
        part: None,
        on_screen: true,
    },
];

/// Opens an address in the user's browser, or says why it can't.
pub type OpenBrowser = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// What CodeMie reaches on this computer: the user's own in the app, stand-ins in tests.
#[derive(Clone)]
pub struct Wire {
    /// The user's home folder.
    pub home: PathBuf,
    pub open_browser: OpenBrowser,
    /// The CodeMie address the organisation preset for this computer.
    pub preset: fn() -> Option<String>,
}

impl Default for Wire {
    fn default() -> Wire {
        Wire {
            home: crate::ai::discover::home_dir(),
            open_browser: Arc::new(|url| {
                crate::workspace::graph::launch_url(url).map_err(|e| e.message)
            }),
            preset: || codemie_org_defaults().map(|d| d.codemie_url),
        }
    }
}

/// What a call gives the window.
#[derive(Debug, PartialEq)]
pub enum Reply {
    /// Its answer, for the plugin.
    Value(Value),
    /// A dialog to show first: `facts` is what it says, and `token` goes back with the choice.
    /// Neither is for the plugin.
    Confirm {
        token: String,
        kind: &'static str,
        facts: Value,
    },
}

impl Reply {
    pub fn json(self) -> Value {
        match self {
            Reply::Value(value) => json!({ "value": value }),
            Reply::Confirm { token, kind, facts } => {
                json!({"confirm": {"token": token, "kind": kind, "facts": facts}})
            }
        }
    }
}

/// The CodeMie service, one for all plugins.
pub struct Codemie {
    wire: Wire,
    paths: PluginPaths,
    /// The clients for servers on this computer and for all others.
    near: OnceLock<Client>,
    far: OnceLock<Client>,
    places: Semaphore,
    held: Mutex<session::Held>,
    asked: Mutex<Option<confirm::Ask>>,
}

impl Codemie {
    pub fn new(paths: PluginPaths, wire: Wire) -> Codemie {
        Codemie {
            wire,
            paths,
            near: OnceLock::new(),
            far: OnceLock::new(),
            places: Semaphore::new(PLACES),
            held: Mutex::default(),
            asked: Mutex::default(),
        }
    }

    fn client(&self, origin: &str) -> Result<Client, Fail> {
        let local = api::is_here(origin);
        let kept = if local { &self.near } else { &self.far };
        if let Some(client) = kept.get() {
            return Ok(client.clone());
        }
        let client = api::client(Client::builder(), local)?;
        Ok(kept.get_or_init(|| client).clone())
    }

    /// The plugin was unloaded (turned off, updated or removed): its dialog goes. When no installed
    /// plugin has the grant any more, so does the account.
    pub fn forget(&self, id: &str) {
        self.drop_dialog(id);
        if self.session().is_ok() && !install::codemie_in_use(&self.paths) {
            let _ = self.sign_out();
        }
    }

    /// `account.get`. A server that can't be reached now leaves what it said last.
    async fn account(&self) -> Result<Value, Fail> {
        // Again when another account signs in meanwhile.
        for _ in 0..3 {
            let Ok(session) = self.session() else {
                return Ok(signed_out());
            };
            let (user, config) = tokio::join!(
                self.json(Call::new(Method::GET, &["v1", "user"])),
                self.json(Call::new(Method::GET, &["v1", "config"])),
            );
            let mut held = self.held();
            if held.generation != session.generation {
                continue;
            }
            // `/v1/config` answers anybody, so only `/v1/user` tells whether the session holds.
            match &user {
                Ok(_) => held.expired = false,
                Err(f) if f.code == "expired" => held.expired = true,
                Err(_) => {}
            }
            let answer = user.and_then(|user| signed_in(&session.account, &user, &config?));
            return match answer {
                Ok(answer) => {
                    held.known = Some(answer.clone());
                    Ok(answer)
                }
                Err(f) => match held.known.clone() {
                    Some(mut known) => {
                        if held.expired {
                            known["state"] = json!("expired");
                        }
                        Ok(known)
                    }
                    None if held.expired => Ok(ended(&session.account)),
                    None => Err(f),
                },
            };
        }
        Err(Fail::of("busy"))
    }
}

/// Runs `op` for plugin `id`, or asks the user first. `on_screen` is the window's own knowledge.
pub async fn request(
    s: &Arc<Services>,
    id: &str,
    op: &str,
    args: Value,
    on_screen: bool,
) -> Result<Reply, Fail> {
    let p = allowed(s, id, None)?;
    let known = OPS.iter().find(|o| o.name == op).ok_or_else(|| {
        Fail::new(
            "bad",
            format!("Connect has no CodeMie call “{}”", cut(op, 40)),
        )
    })?;
    allowed(s, id, known.part)?;
    if known.on_screen && !on_screen {
        return Err(Fail::new(
            "permission",
            format!("{} can do this only while its page is open", p.name),
        ));
    }
    let reply = run(s, &p, known.name, args).await;
    current(s, &p, reply)
}

async fn run(s: &Arc<Services>, p: &Granted, op: &'static str, args: Value) -> Result<Reply, Fail> {
    let c = &s.codemie;
    match op {
        "account.get" => {
            let NoArgs {} = arguments(op, args)?;
            Ok(Reply::Value(c.account().await?))
        }
        "account.signIn" => {
            let NoArgs {} = arguments(op, args)?;
            let address = c.last_origin().or_else(c.wire.preset);
            let facts = json!({"plugin": p.name, "address": address});
            c.ask(&p.id, "sign_in", facts, Then::SignIn)
        }
        "account.signOut" => {
            let NoArgs {} = arguments(op, args)?;
            let Ok(session) = c.session() else {
                return Ok(Reply::Value(signed_out()));
            };
            let facts = json!({
                "plugin": p.name,
                "name": session.account.user.shown(),
                "server": session.account.origin,
            });
            c.ask(&p.id, "sign_out", facts, Then::SignOut)
        }
        _ => Err(Fail::of("bad")),
    }
}

/// The user's choice in the dialog of `token`, which is used up; `null`: they said no.
pub async fn answer(
    s: &Arc<Services>,
    id: &str,
    token: &str,
    choice: Value,
) -> Result<Reply, Fail> {
    let p = allowed(s, id, None)?;
    let c = &s.codemie;
    let reply = match c.take(id, token)? {
        Then::SignIn => {
            if choice.is_null() {
                return Err(Fail::of("cancelled"));
            }
            let Address { address } = arguments("sign_in", choice)?;
            browser(c, id, &origin_of(&address)?).await
        }
        // The browser answers this one; the user can only end it.
        Then::Wait(attempt) => {
            attempt.end();
            Err(Fail::of("cancelled"))
        }
        // Not them: the browser may still bring the right one.
        Then::Identity { attempt, .. } if choice.is_null() && attempt.is_open() => {
            wait(c, id, attempt)
        }
        Then::Identity { attempt, found } => {
            attempt.end();
            said_yes(&choice)?;
            c.save(*found)?;
            Ok(Reply::Value(c.account().await?))
        }
        Then::SignOut => {
            said_yes(&choice)?;
            c.sign_out()?;
            Ok(Reply::Value(signed_out()))
        }
    };
    current(s, &p, reply)
}

/// More for the open dialog of `token` to show, or the dialog that follows it by itself.
pub async fn peek(s: &Arc<Services>, id: &str, token: &str, ask: Value) -> Result<Reply, Fail> {
    let p = allowed(s, id, None)?;
    let c = &s.codemie;
    let attempt = c.look(id, token, |then| match then {
        Then::SignIn => Ok(None),
        Then::Wait(attempt) => Ok(Some(attempt.clone())),
        Then::Identity { .. } | Then::SignOut => Err(Fail::of("bad")),
    })??;
    let Some(attempt) = attempt else {
        // Is this an address to sign in to? Said while it can still be corrected.
        let Address { address } = arguments("sign_in", ask)?;
        return Ok(Reply::Value(json!({"address": origin_of(&address)?})));
    };
    if ask != json!({"wait": true}) {
        return Err(Fail::of("bad"));
    }
    let reply = match attempt.next().await {
        Ok(found) => {
            let facts = json!({
                "name": found.user.shown(),
                "email": found.user.email,
                "server": found.origin,
                "other": c.is_another(&found),
            });
            let found = Box::new(found);
            c.ask_next(
                id,
                token,
                "identity",
                facts,
                Then::Identity { attempt, found },
            )
        }
        Err(f) => {
            // Nobody comes any more, so there is nothing left to wait for.
            let _ = c.take(id, token);
            Err(f)
        }
    };
    current(s, &p, reply)
}

/// Sends the user's browser to sign in at `origin`, and waits for it in a dialog.
async fn browser(c: &Codemie, id: &str, origin: &str) -> Result<Reply, Fail> {
    let attempt = Arc::new(Attempt::start(c.client(origin)?, origin).await?);
    let url = format!("{}/v1/auth/login/{}", api_base(origin), attempt.port());
    let reply = wait(c, id, attempt)?;
    let open = c.wire.open_browser.clone();
    let opened = tokio::task::spawn_blocking(move || open(&url)).await;
    if !matches!(opened, Ok(Ok(()))) {
        c.drop_dialog(id);
        return Err(Fail::new("server", "Connect can't open your browser"));
    }
    Ok(reply)
}

fn wait(c: &Codemie, id: &str, attempt: Arc<Attempt>) -> Result<Reply, Fail> {
    let facts = json!({"server": attempt.origin()});
    c.ask(id, "sign_in_wait", facts, Then::Wait(attempt))
}

/// The plugin, when it is loaded and the user agreed to this `part` of its CodeMie line (`None`:
/// to any).
fn allowed(s: &Services, id: &str, part: Option<&str>) -> Result<Arc<Granted>, Fail> {
    let p = s
        .granted(id)
        .map_err(|_| Fail::new("not_found", "This plugin isn't loaded in Connect"))?;
    let agreed = match part {
        Some(part) => p.flag("codemie", part),
        None => PARTS.iter().any(|part| p.flag("codemie", part)),
    };
    if !agreed {
        let what = part.map_or("uses.codemie".into(), |p| format!("uses.codemie.{p}"));
        return Err(Fail::new(
            "permission",
            format!(
                "{} didn't ask for this part of CodeMie when it was installed ({what})",
                p.name
            ),
        ));
    }
    Ok(p)
}

/// The reply, unless the plugin was unloaded or updated while it was made: a dialog it asked for
/// is then closed again.
fn current(s: &Services, p: &Arc<Granted>, reply: Result<Reply, Fail>) -> Result<Reply, Fail> {
    if s.granted(&p.id).is_ok_and(|now| Arc::ptr_eq(&now, p)) {
        return reply;
    }
    if matches!(reply, Ok(Reply::Confirm { .. })) {
        s.codemie.drop_dialog(&p.id);
    }
    Err(Fail::of("cancelled"))
}

// ------------------------------------------------------------------ arguments

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Address {
    address: String,
}

/// Exactly the arguments `op` knows, as an object (`null`: none).
fn arguments<T: DeserializeOwned>(op: &str, args: Value) -> Result<T, Fail> {
    let args = match args {
        Value::Null => json!({}),
        Value::Object(_) => args,
        _ => return Err(Fail::new("bad", format!("{op} takes an object"))),
    };
    serde_json::from_value(args)
        .map_err(|e| Fail::new("bad", format!("{op}: {}", cut(&e.to_string(), 200))))
}

/// A yes to a dialog that asks nothing else is `true`.
fn said_yes(choice: &Value) -> Result<(), Fail> {
    match choice {
        Value::Bool(true) => Ok(()),
        Value::Null => Err(Fail::of("cancelled")),
        _ => Err(Fail::of("bad")),
    }
}

/// The server a typed address names; `https://` may be left out.
fn origin_of(typed: &str) -> Result<String, Fail> {
    let typed = typed.trim();
    let whole = if typed.contains("://") {
        typed.to_string()
    } else {
        format!("https://{typed}")
    };
    valid_origin(&whole).ok_or_else(|| {
        Fail::new(
            "bad",
            "Type the server's address only, like https://codemie.example.com",
        )
    })
}

/// The first `max` characters.
fn cut(text: &str, max: usize) -> &str {
    text.char_indices()
        .nth(max)
        .map_or(text, |(end, _)| &text[..end])
}

// ------------------------------------------------------------------ answers

/// A name of the server; an empty one is missing.
fn text(v: &Value) -> Option<String> {
    let text = v.as_str()?.trim();
    (!text.is_empty()).then(|| cut(text, 300).to_string())
}

/// What the server can have turned on: the service's name for it and the server's.
const FEATURES: [(&str, &str); 10] = [
    ("approvals", "features:tool_permissions"),
    ("webSearch", "features:webSearch"),
    ("codeInterpreter", "features:dynamicCodeInterpreter"),
    ("favorites", "features:favorites"),
    ("insights", "features:analyticsInsights"),
    ("cliInsights", "features:analyticsCLIInsights"),
    ("attribution", "features:cliAnalytics"),
    ("people", "features:userEnrichmentEnabled"),
    ("routing", "features:routingAnalytics"),
    ("headroom", "features:headroom"),
];

fn signed_in(account: &Account, user: &Value, config: &Value) -> Result<Value, Fail> {
    let config = config.as_array().ok_or_else(|| Fail::of("server"))?;
    // Only what is on is listed.
    let on = |id: &str| {
        config
            .iter()
            .any(|c| c["id"] == id && c["settings"]["enabled"] != json!(false))
    };
    let features: Map<String, Value> = FEATURES
        .iter()
        .map(|(name, id)| (name.to_string(), json!(on(id))))
        .collect();
    let yes = |v: &Value| v == &json!(true);
    let projects: Vec<Value> = user["projects"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            Some(json!({
                "name": text(&p["name"])?,
                "title": text(&p["display_name"]),
                "admin": yes(&p["is_project_admin"]),
            }))
        })
        .take(PROJECTS)
        .collect();
    let role = if yes(&user["is_admin"]) || yes(&user["is_maintainer"]) {
        "admin"
    } else if projects.iter().any(|p| yes(&p["admin"])) {
        "project_admin"
    } else {
        "member"
    };
    Ok(json!({
        "state": "in", "origin": account.origin,
        "name": text(&user["name"]), "username": text(&user["username"]),
        "role": role, "projects": projects, "features": features,
    }))
}

/// The session ended before the server said more about the account than its name.
fn ended(account: &Account) -> Value {
    json!({
        "state": "expired", "origin": account.origin,
        "name": account.user.name, "username": account.user.username,
        "role": null, "projects": [], "features": {},
    })
}

fn signed_out() -> Value {
    json!({
        "state": "out", "origin": null, "name": null, "username": null, "role": null,
        "projects": [], "features": {},
    })
}

#[cfg(test)]
mod tests;
