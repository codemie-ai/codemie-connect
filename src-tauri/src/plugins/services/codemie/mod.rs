//! CodeMie for plugins: `ctx.codemie.call(op, args)`. Connect holds the sign-in and offers a fixed
//! list of named calls; a plugin never sees an address, a header or the session.
//!
//! A call comes from the plugin's page through Connect's window (`plugins_request`'s
//! `frame_codemie`), which names the plugin itself and says whether that page is on screen. Here
//! it is checked in this order: the grant the user agreed to (`uses.codemie.<part>`), on screen
//! (for calls that change something), the arguments, and for some a yes in Connect's own dialog
//! (`confirm`). Its answer holds only the fields the design lists.
//!
//! A plugin's host half (`main.js`) has the same call for the ops of `HOST_HALF`, which only read,
//! with the same check of the grant. It hears the host half's own six codes (`From<Fail>`).
//!
//! - `session`: the account, its file, and the browser sign-in.
//! - `api`: requests to the server, and what its refusals mean.
//! - `confirm`: dialogs and their tokens.
//! - `catalog`: assistants, models, data sources, projects and favourites.
//! - `skills_read`: skills and their files.
//! - `analytics`: reports, kept for a while.
//! - `chat`: chats, their answers while they come, and which tools may run; with `history` (a
//!   stored chat, read into turns) and `stream` (an answer on its way).
//! - `files`: files of chats, up and down, and chats saved as documents.
//! - `install`: skills on this computer, for coding agents; `disk`: what both keep to when they
//!   write files by somebody else.
//!
//! | op | needs | answer |
//! |---|---|---|
//! | `account.get` | any part | the account, its projects and what the server has turned on |
//! | `account.signIn` | any part, on screen, a yes | the same, after the browser signed in |
//! | `account.signOut` | any part, on screen, a yes | the same, signed out |
//! | `projects.search` | any part | projects by name |
//! | `assistants.list`, `.categories`, `.get` | `chat` | cards, a page at a time, and one with its details |
//! | `assistants.favorite` | `chat`, on screen | whether it is one now |
//! | `models.list`, `sources.list` | `chat` | what a chat can use |
//! | `chat.list`, `.search`, `.folders` | `chat` | chats, and the folders they are in |
//! | `chat.get`, `.step` | `chat` | one chat with its last turns, and a step in full |
//! | `chat.send` | `chat`, on screen, a yes when tools can't be held back | the chat and the stream of the answer |
//! | `chat.next`, `.join`, `.running` | `chat` | what is new in a stream, one for an answer on its way, and all of the plugin's |
//! | `chat.stop` | `chat` | nothing; the answer ends |
//! | `chat.review` | `chat`, on screen, a yes | the stream that goes on with the allowed calls |
//! | `chat.deny` | `chat`, on screen, a yes like `chat.send` | the stream that goes on without them |
//! | `chat.policy` | `chat`, on screen, a yes to fewer questions | what applies now |
//! | `chat.newFolder`, `.rename`, `.pin`, `.move`, `.rate` | `chat`, on screen | nothing |
//! | `chat.clear`, `.remove`, `.share` | `chat`, on screen, a yes | nothing, or the address of the shared chat |
//! | `chat.export` | `chat`, on screen | the name the chat, or one answer, was saved by |
//! | `files.pick`, `.upload`, `.paste` | `files`, on screen | CodeMie's tokens of the files, and which didn't go |
//! | `files.picture` | `files` | a picture as a `data:` address |
//! | `files.save` | `files`, on screen | the name it was saved by |
//! | `skills.list`, `.categories`, `.get`, `.file` | `skills` | cards, one with its text, and one of its files |
//! | `skills.favorite` | `skills`, on screen | whether it is one now |
//! | `skills.installed` | `skills` | the skills Connect installed here, and their state |
//! | `skills.install`, `.update`, `.remove` | `skills`, on screen, a yes | the same after it |
//! | `skills.reveal` | `skills`, on screen | nothing; the file manager shows the folder |
//! | `analytics.get` | `analytics` | one report, as the server sent it |
//! | `analytics.people` | `analytics` | people to choose from |
//!
//! To add one: a row in `OPS` and an arm in `read` (`chat::run` for chats); for one with a dialog
//! the arm is in `run`, with a `confirm::Then` and its arm in `answer` (and in `peek`, when the
//! dialog asks for more).
//!
//! A call belongs to one load of its plugin, and its dialog to one load of Connect's window
//! (`Caller`): when either ends first, the answer is dropped and the dialog closed. Another plugin
//! that comes, goes or changes ends nothing.
pub mod analytics;
pub mod api;
pub mod catalog;
mod chat;
mod confirm;
mod disk;
mod files;
mod history;
mod install;
mod session;
pub mod skills_read;
mod stream;
#[cfg(test)]
pub(crate) mod testing;

pub use api::{Call, Fail};

use super::{lock, Granted, Services};
use crate::commands::codemie_server::{api_base, codemie_org_defaults, valid_origin};
use crate::plugins::registry::PluginPaths;
use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat};
use confirm::{Place, Then};
use reqwest::{Client, Method};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use session::{Account, Attempt};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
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

const fn op(name: &'static str, part: Option<&'static str>, on_screen: bool) -> Op {
    Op {
        name,
        part,
        on_screen,
    }
}

const OPS: &[Op] = &[
    op("account.get", None, false),
    op("account.signIn", None, true),
    op("account.signOut", None, true),
    op("projects.search", None, false),
    op("assistants.list", Some("chat"), false),
    op("assistants.categories", Some("chat"), false),
    op("assistants.get", Some("chat"), false),
    op("assistants.favorite", Some("chat"), true),
    op("models.list", Some("chat"), false),
    op("sources.list", Some("chat"), false),
    op("chat.list", Some("chat"), false),
    op("chat.search", Some("chat"), false),
    op("chat.folders", Some("chat"), false),
    op("chat.newFolder", Some("chat"), true),
    op("chat.get", Some("chat"), false),
    op("chat.step", Some("chat"), false),
    op("chat.send", Some("chat"), true),
    op("chat.next", Some("chat"), false),
    op("chat.join", Some("chat"), false),
    op("chat.running", Some("chat"), false),
    op("chat.stop", Some("chat"), false),
    op("chat.review", Some("chat"), true),
    op("chat.deny", Some("chat"), true),
    op("chat.policy", Some("chat"), true),
    op("chat.rename", Some("chat"), true),
    op("chat.pin", Some("chat"), true),
    op("chat.move", Some("chat"), true),
    op("chat.rate", Some("chat"), true),
    op("chat.clear", Some("chat"), true),
    op("chat.remove", Some("chat"), true),
    op("chat.share", Some("chat"), true),
    op("chat.export", Some("chat"), true),
    op("files.pick", Some("files"), true),
    op("files.upload", Some("files"), true),
    op("files.paste", Some("files"), true),
    op("files.picture", Some("files"), false),
    op("files.save", Some("files"), true),
    op("skills.list", Some("skills"), false),
    op("skills.categories", Some("skills"), false),
    op("skills.get", Some("skills"), false),
    op("skills.file", Some("skills"), false),
    op("skills.favorite", Some("skills"), true),
    op("skills.installed", Some("skills"), false),
    op("skills.install", Some("skills"), true),
    op("skills.update", Some("skills"), true),
    op("skills.remove", Some("skills"), true),
    op("skills.reveal", Some("skills"), true),
    op("analytics.get", Some("analytics"), false),
    op("analytics.people", Some("analytics"), false),
];

/// The calls a plugin's host half may make too.
const HOST_HALF: [&str; 4] = ["account.get", "chat.list", "chat.running", "analytics.get"];

/// Opens an address in the user's browser, or says why it can't.
pub type OpenBrowser = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Shows a folder in the file manager.
pub type Reveal = Arc<dyn Fn(&Path) -> std::io::Result<()> + Send + Sync>;

/// What CodeMie reaches on this computer: the user's own in the app, stand-ins in tests.
#[derive(Clone)]
pub struct Wire {
    /// The user's home folder.
    pub home: PathBuf,
    pub open_browser: OpenBrowser,
    /// The CodeMie address the organisation preset for this computer.
    pub preset: fn() -> Option<String>,
    pub reveal: Reveal,
}

impl Default for Wire {
    fn default() -> Wire {
        Wire {
            home: crate::ai::discover::home_dir(),
            open_browser: Arc::new(|url| {
                crate::workspace::graph::launch_url(url).map_err(|e| e.message)
            }),
            preset: || codemie_org_defaults().map(|d| d.codemie_url),
            reveal: Arc::new(super::window::open_in_finder),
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
    /// Reports that run at once.
    reports: Semaphore,
    desk: files::Desk,
    install: install::Turns,
    /// Held while favourites are read, changed and written back.
    marking: tokio::sync::Mutex<()>,
    held: Mutex<session::Held>,
    asked: Mutex<Option<confirm::Ask>>,
    ends: Mutex<Ends>,
}

/// What a call can outlive, counted: Connect's window and each plugin. (A plugin that stays loaded
/// is registered anew whenever another one changes, so its `Granted` tells nothing.)
#[derive(Default)]
struct Ends {
    windows: u64,
    unloads: HashMap<String, u64>,
}

/// Who makes a call: the plugin, and the counts of `Ends` when it began.
#[derive(Clone)]
struct Caller {
    p: Arc<Granted>,
    windows: u64,
    unloads: u64,
}

impl Codemie {
    pub fn new(paths: PluginPaths, wire: Wire) -> Codemie {
        Codemie {
            wire,
            paths,
            near: OnceLock::new(),
            far: OnceLock::new(),
            places: Semaphore::new(PLACES),
            reports: Semaphore::new(analytics::PLACES),
            desk: files::Desk::default(),
            install: install::Turns::default(),
            marking: tokio::sync::Mutex::default(),
            held: Mutex::default(),
            asked: Mutex::default(),
            ends: Mutex::default(),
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

    /// The plugin was unloaded (turned off, updated or removed): its dialog and streams go, and what
    /// the user allowed it. When no installed plugin has the grant any more, so does the account.
    pub fn forget(&self, id: &str) {
        *lock(&self.ends).unloads.entry(id.into()).or_default() += 1;
        lock(&self.held).chats.streams.end_plugin(id);
        self.forget_plugin(id);
        self.close(|a| a.plugin == id);
        self.sign_out_unused();
    }

    /// Whether the plugin was unloaded since it made this call.
    fn has_unloaded(&self, who: &Caller) -> bool {
        let unloads = lock(&self.ends).unloads.get(&who.p.id).copied();
        unloads.unwrap_or(0) != who.unloads
    }

    /// Connect's window was loaded (again): nobody sees the dialog of before any more.
    pub fn window_started(&self) {
        lock(&self.ends).windows += 1;
        self.close(|_| true);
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
                Ok(user) => {
                    held.expired = false;
                    // Only for those who see everybody, and only with its user management on.
                    let roles = ["is_admin", "is_maintainer", "is_auditor"];
                    let everybody = roles.iter().any(|role| user[role] == json!(true));
                    held.searches = config.as_ref().ok().map(|config| {
                        everybody && turned_on(config, "features:userManagement").is_some()
                    });
                }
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
                    None if held.expired => Ok(by_name("expired", &session.account)),
                    None => Err(f),
                },
            };
        }
        Err(Fail::of("busy"))
    }

    /// Whether the server searches people for the account; no while it doesn't say.
    async fn searches_people(&self) -> bool {
        let known = self.held().searches;
        if known.is_none() {
            // Why it fails, the call this is for says too.
            let _ = self.account().await;
        }
        known.or(self.held().searches) == Some(true)
    }
}

/// Whether `op` changes something, so that it works only while the plugin's page is on screen.
pub fn changes(op: &str) -> bool {
    OPS.iter().any(|o| o.name == op && o.on_screen)
}

/// Runs `op` for plugin `id`, or asks the user first. `on_screen` is the window's own knowledge.
pub async fn request(
    s: &Arc<Services>,
    id: &str,
    op: &str,
    args: Value,
    on_screen: bool,
) -> Result<Reply, Fail> {
    let who = caller(s, id)?;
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
            format!("{} can do this only while its page is open", who.p.name),
        ));
    }
    let reply = run(s, &who, known.name, args).await;
    current(s, &who, reply)
}

/// Runs `op` for the host half of plugin `p`, which has no page. Any call but those of `HOST_HALF`
/// is `permission`, also one Connect doesn't have.
pub async fn host_half(
    s: &Arc<Services>,
    p: &Granted,
    op: &str,
    args: Value,
) -> Result<Value, Fail> {
    if !HOST_HALF.contains(&op) {
        let (name, op) = (&p.name, cut(op, 40));
        let why = format!("{name} can't make the CodeMie call “{op}” in the background");
        return Err(Fail::new("permission", why));
    }
    match request(s, &p.id, op, args, false).await? {
        Reply::Value(value) => Ok(value),
        // Only calls that need the page on screen ask.
        Reply::Confirm { .. } => Err(Fail::of("permission")),
    }
}

async fn run(
    s: &Arc<Services>,
    who: &Caller,
    op: &'static str,
    args: Value,
) -> Result<Reply, Fail> {
    let (c, p) = (&s.codemie, &who.p);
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
            let Some(account) = c.account_or_none_left()? else {
                return Ok(Reply::Value(signed_out()));
            };
            let facts = json!({
                "plugin": p.name,
                "name": account.user.shown(),
                "server": account.origin,
            });
            c.ask(&p.id, "sign_out", facts, Then::SignOut)
        }
        "chat.export" => files::export(s, who, args).await.map(Reply::Value),
        _ if op.starts_with("chat.") => chat::run(s, who, op, args).await,
        _ if op.starts_with("files.") => files::run(s, who, op, args).await.map(Reply::Value),
        "skills.installed" | "skills.install" | "skills.update" | "skills.remove"
        | "skills.reveal" => install::run(s, who, op, args).await,
        _ => Ok(Reply::Value(read(s, op, args).await?)),
    }
}

/// The calls that ask nothing.
async fn read(s: &Arc<Services>, op: &'static str, args: Value) -> Result<Value, Fail> {
    let c = &s.codemie;
    match op {
        "projects.search" => catalog::projects(c, arguments(op, args)?).await,
        "assistants.list" => catalog::list(c, arguments(op, args)?).await,
        "assistants.categories" => {
            let NoArgs {} = arguments(op, args)?;
            Ok(json!(*catalog::categories(c, catalog::ASSISTANTS).await?))
        }
        "assistants.get" => catalog::get(c, arguments(op, args)?).await,
        "assistants.favorite" => {
            let Mark { id, on } = arguments(op, args)?;
            catalog::mark(c, catalog::ASSISTANTS, &id, on).await
        }
        "models.list" => catalog::models::offered(c, arguments(op, args)?).await,
        "sources.list" => catalog::sources(c, arguments(op, args)?).await,
        "skills.list" => skills_read::list(c, arguments(op, args)?).await,
        "skills.categories" => {
            let NoArgs {} = arguments(op, args)?;
            Ok(json!(*catalog::categories(c, catalog::SKILLS).await?))
        }
        "skills.get" => skills_read::get(c, arguments(op, args)?).await,
        "skills.file" => skills_read::show(c, arguments(op, args)?).await,
        "skills.favorite" => {
            let Mark { id, on } = arguments(op, args)?;
            catalog::mark(c, catalog::SKILLS, &id, on).await
        }
        "analytics.get" => analytics::get(s, arguments(op, args)?).await,
        "analytics.people" => analytics::people(s, arguments(op, args)?).await,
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
    let who = caller(s, id)?;
    let c = &s.codemie;
    // The place is kept until the next dialog has it, or this is done.
    let (then, place) = c.take(id, token)?;
    let reply = match then {
        Then::SignIn => {
            if choice.is_null() {
                return Err(Fail::of("cancelled"));
            }
            let Address { address } = arguments("sign_in", choice)?;
            browser(c, &place, &origin_of(&address)?).await
        }
        // The browser answers this one; the user can only end it.
        Then::Wait(attempt) => {
            attempt.end();
            Err(Fail::of("cancelled"))
        }
        // Not them: the browser may still bring the right one.
        Then::Identity { attempt, .. } if choice.is_null() && attempt.is_open() => {
            wait(&place, attempt)
        }
        Then::Identity { attempt, found } => {
            attempt.end();
            said_yes(&choice)?;
            let known = by_name("in", &found);
            c.save(*found)?;
            // The last plugin that may use it was removed while the dialog was open.
            if c.sign_out_unused() {
                return Err(Fail::of("cancelled"));
            }
            drop(place);
            // The sign-in worked, whatever the server says now.
            Ok(Reply::Value(c.account().await.unwrap_or(known)))
        }
        Then::SignOut => {
            said_yes(&choice)?;
            c.sign_out()?;
            Ok(Reply::Value(signed_out()))
        }
        Then::Chat(then) => chat::answer(s, &who, &place, then, choice).await,
        Then::Skill(then) => install::answer(s, &who, &place, then, choice).await,
    };
    current(s, &who, reply)
}

/// More for the open dialog of `token` to show, or the dialog that follows it by itself.
pub async fn peek(s: &Arc<Services>, id: &str, token: &str, ask: Value) -> Result<Reply, Fail> {
    let who = caller(s, id)?;
    let c = &s.codemie;
    let more = c.look(id, token, |then| match then {
        Then::Chat(then) => Some(chat::peek(then, ask.clone())),
        _ => None,
    })?;
    if let Some(more) = more {
        return current(s, &who, more.map(Reply::Value));
    }
    let skill = c.look(id, token, |then| match then {
        Then::Skill(then) => Some(then.clone()),
        _ => None,
    })?;
    if let Some(then) = skill {
        let more = install::peek(s, then, ask).await?;
        // Answered or closed while the user looked for a folder.
        c.look(id, token, |_| ())?;
        return current(s, &who, Ok(Reply::Value(more)));
    }
    let attempt = c.look(id, token, |then| match then {
        Then::SignIn => Ok(None),
        Then::Wait(attempt) => Ok(Some(attempt.clone())),
        _ => Err(Fail::of("bad")),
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
            c.close(|a| a.token == token);
            Err(f)
        }
    };
    current(s, &who, reply)
}

/// Sends the user's browser to sign in at `origin`, and waits for it in a dialog.
async fn browser(c: &Codemie, place: &Place<'_>, origin: &str) -> Result<Reply, Fail> {
    let attempt = Arc::new(Attempt::start(c.client(origin)?, origin).await?);
    let url = format!("{}/v1/auth/login/{}", api_base(origin), attempt.port());
    let reply = wait(place, attempt)?;
    let open = c.wire.open_browser.clone();
    let opened = tokio::task::spawn_blocking(move || open(&url)).await;
    if !matches!(opened, Ok(Ok(()))) {
        c.close_asked(&reply);
        return Err(Fail::new("server", "Connect can't open your browser"));
    }
    Ok(reply)
}

fn wait(place: &Place, attempt: Arc<Attempt>) -> Result<Reply, Fail> {
    let facts = json!({"server": attempt.origin()});
    place.ask("sign_in_wait", facts, Then::Wait(attempt))
}

fn caller(s: &Services, id: &str) -> Result<Caller, Fail> {
    // Counted first, so an unload right after this is noticed.
    let (windows, unloads) = {
        let ends = lock(&s.codemie.ends);
        (ends.windows, ends.unloads.get(id).copied().unwrap_or(0))
    };
    Ok(Caller {
        p: allowed(s, id, None)?,
        windows,
        unloads,
    })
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

/// The reply, unless the plugin was unloaded while it was made (turned off, updated, given other
/// grants), or it is a dialog for a window that was loaded again. Such a dialog is closed.
fn current(s: &Services, who: &Caller, reply: Result<Reply, Fail>) -> Result<Reply, Fail> {
    let windows = lock(&s.codemie.ends).windows;
    let asks = matches!(reply, Ok(Reply::Confirm { .. }));
    let is_unseen = asks && windows != who.windows;
    if !(is_unseen || s.codemie.has_unloaded(who)) {
        return reply;
    }
    if let Ok(reply) = &reply {
        s.codemie.close_asked(reply);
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ById {
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mark {
    id: String,
    on: bool,
}

/// Exactly the arguments `op` knows, as an object (`null`: none). A refusal names the call only:
/// `serde`'s own words would quote what stood there, somebody's e-mail for example.
fn arguments<T: DeserializeOwned>(op: &str, args: Value) -> Result<T, Fail> {
    let args = match args {
        Value::Null => json!({}),
        Value::Object(_) => args,
        _ => return Err(Fail::new("bad", format!("{op} takes an object"))),
    };
    serde_json::from_value(args)
        .map_err(|_| Fail::new("bad", format!("{op} doesn't take these arguments")))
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

/// What somebody typed to search for; blank is nothing.
fn typed(text: Option<String>) -> Result<Option<String>, Fail> {
    match text.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(text) => named(text.into()).map(Some),
    }
}

/// A name of the server that a plugin gives back: as it is, but not blank and not endless.
fn named(text: String) -> Result<String, Fail> {
    if text.trim().is_empty() || cut(&text, 300) != text {
        return Err(Fail::new("bad", "A name or a search is empty or too long"));
    }
    Ok(text)
}

/// The first `max` characters.
fn cut(text: &str, max: usize) -> &str {
    text.char_indices()
        .nth(max)
        .map_or(text, |(end, _)| &text[..end])
}

// ------------------------------------------------------------------ answers

/// A name of the server; an empty one is missing, and one that is cut says so.
fn text(v: &Value) -> Option<String> {
    let text = v.as_str()?.trim();
    let short = cut(text, 300);
    let more = if short.len() < text.len() { "…" } else { "" };
    (!text.is_empty()).then(|| format!("{short}{more}"))
}

/// A description of the server, or another text of more than a line.
fn prose(v: &Value) -> Option<String> {
    let text = v.as_str()?.trim();
    (!text.is_empty()).then(|| cut(text, 10_000).to_string())
}

/// A figure; `None` when there is none, never 0.
fn figure(v: &Value) -> Option<&Value> {
    Some(v).filter(|v| v.is_number())
}

/// The things of a list; none when it isn't one.
fn items(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

/// The id of a thing, when it can be asked for again.
fn id_of(v: &Value) -> Option<&str> {
    api::id(v["id"].as_str()?).ok()
}

/// The names under `field`, without the things that have none.
fn names(list: &Value, field: &str) -> Vec<String> {
    items(list).filter_map(|v| text(&v[field])).collect()
}

/// Ids with their names.
fn refs(list: &Value) -> Vec<Value> {
    items(list)
        .filter_map(|v| Some(json!({"id": id_of(v)?, "name": text(&v["name"])})))
        .collect()
}

/// The names of the MCP servers that are on. What else stands with them (an address, arguments,
/// headers) can hold somebody's key.
fn mcp_servers(v: &Value) -> Vec<String> {
    items(&v["mcp_servers"])
        .filter(|m| m["enabled"] != json!(false))
        .filter_map(|m| text(&m["name"]))
        .collect()
}

/// A date of the server, in UTC.
fn date(v: &Value) -> Option<String> {
    let at = moment(v)?.and_utc();
    Some(at.to_rfc3339_opts(SecondsFormat::AutoSi, true))
}

/// The same to compare. One without a zone is UTC already.
fn moment(v: &Value) -> Option<NaiveDateTime> {
    let said = v.as_str()?.trim();
    let bare = |format| NaiveDateTime::parse_from_str(said, format).ok();
    let day = || {
        let day = NaiveDate::parse_from_str(said, "%Y-%m-%d").ok()?;
        day.and_hms_opt(0, 0, 0)
    };
    DateTime::parse_from_rfc3339(said)
        .map(|at| at.naive_utc())
        .ok()
        .or_else(|| bare("%Y-%m-%dT%H:%M:%S%.f"))
        .or_else(|| bare("%Y-%m-%d %H:%M:%S%.f"))
        .or_else(day)
}

/// What `/v1/config` says about the part `id` of the server; `None`: it is off.
fn turned_on<'a>(config: &'a Value, id: &str) -> Option<&'a Value> {
    // Only what is on is listed, as a rule. Anything but a clear yes is a no.
    items(config).find(|c| c["id"] == id && c["settings"]["enabled"] == json!(true))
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
    if !config.is_array() {
        return Err(Fail::of("server"));
    }
    let features: Map<String, Value> = FEATURES
        .iter()
        .map(|(name, id)| (name.to_string(), json!(turned_on(config, id).is_some())))
        .collect();
    let yes = |v: &Value| v == &json!(true);
    let projects: Vec<Value> = items(&user["projects"])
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
    } else if yes(&user["is_auditor"]) {
        "auditor"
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

/// An account the server said no more about than its name.
fn by_name(state: &str, account: &Account) -> Value {
    json!({
        "state": state, "origin": account.origin,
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
