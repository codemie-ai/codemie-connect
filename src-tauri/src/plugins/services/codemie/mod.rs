//! CodeMie for plugins: `ctx.codemie.call(op, args)`. Connect holds the sign-in and offers a fixed
//! list of named calls; a plugin never sees an address, a header or the session.
//!
//! A call comes from the plugin's page through Connect's window (`plugins_request`'s
//! `frame_codemie`), which names the plugin itself and says whether that page is on screen. Here
//! it is checked in this order: the grant the user agreed to (`uses.codemie.<part>`), on screen
//! (for a call that changes something, or tells somebody something), the arguments, and for some a
//! yes in Connect's own dialog (`confirm`). Its answer holds only the fields the design lists.
//!
//! - `session`: the account, its file, and the browser sign-in; `account`: what plugins hear of it.
//! - `api`: requests to the server, and what its refusals mean.
//! - `confirm`: dialogs and their tokens.
//! - `catalog`: assistants, models, data sources, projects and favourites.
//! - `icons`: the pictures of assistants; `icons::outside`: those on other sites, the only requests
//!   that go anywhere but to the CodeMie server.
//! - `skills_read`: skills and their files.
//! - `analytics`: reports, kept for a while.
//! - `chat`: chats, their answers while they come, and which tools may run; with `history` (a
//!   stored chat, read into turns) and `stream` (an answer on its way).
//! - `files`: files of chats, up and down, and chats saved as documents.
//! - `install`: skills on this computer, for coding agents; `disk`: what both keep to when they
//!   write files by somebody else.
//! - `host_half`: the few of these calls that a plugin's `main.js` may make too.
//!
//! | op | needs | answer |
//! |---|---|---|
//! | `account.get` | any part | the account, its projects and what the server has turned on |
//! | `account.signIn` | any part, on screen, a yes | the same, after the browser signed in |
//! | `account.signOut` | any part, on screen, a yes | the same, signed out |
//! | `projects.search` | any part | projects by name |
//! | `assistants.list`, `.categories`, `.get` | `chat` | cards, a page at a time, and one with its details |
//! | `assistants.icon` | `chat`, on screen | its picture as a `data:` address, or `null` |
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
//! | `files.diagram` | `chat`, on screen | the same, of a diagram CodeMie draws |
//! | `files.save` | `files`, on screen | the name it was saved by |
//! | `skills.list`, `.categories`, `.get`, `.file` | `skills` | cards, one with its text, and one of its files |
//! | `skills.favorite` | `skills`, on screen | whether it is one now |
//! | `skills.installed` | `skills` | the skills Connect installed here, and their state |
//! | `skills.install`, `.update`, `.remove` | `skills`, on screen, a yes | the same after it |
//! | `skills.reveal` | `skills`, on screen | nothing; the file manager shows the folder |
//! | `analytics.get` | `analytics` | one report, as the server sent it |
//! | `analytics.people` | `analytics` | people to choose from |
//!
//! `main.js` may make `account.get`, `chat.list`, `chat.running` and `analytics.get` (`HOST_HALF`).
//!
//! To add one: a row in `OPS` and an arm in `read` (`chat::run` for chats); for one with a dialog
//! the arm is in `run`, with a `confirm::Then` and its arm in `answer` (and in `peek`, when the
//! dialog asks for more). One that only reads goes into `HOST_HALF` too, if `main.js` needs it.
//!
//! A call belongs to one load of its plugin, and its dialog to one load of Connect's window
//! (`Caller`): when either ends first, the answer is dropped and the dialog closed. Another plugin
//! that comes, goes or changes ends nothing.
mod account;
pub mod analytics;
pub mod api;
pub mod catalog;
mod chat;
mod confirm;
mod disk;
mod files;
mod history;
pub mod host_half;
mod icons;
mod install;
mod session;
pub mod skills_read;
mod stream;
#[cfg(test)]
pub(crate) mod testing;

pub use api::{Call, Fail};
pub use icons::outside::Web;
pub use session::forget_account;

use super::system_windows::SystemWindows;
use super::{lock, Granted, Services};
use crate::commands::codemie_server::{api_base, codemie_org_defaults, valid_origin};
use crate::plugins::registry::PluginPaths;
use account::{by_name, signed_out, turned_on};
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
/// The parts of `uses.codemie`.
const PARTS: [&str; 4] = ["chat", "files", "skills", "analytics"];

struct Op {
    name: &'static str,
    /// The part of the grant it needs; `None`: any.
    part: Option<&'static str>,
    /// It changes something, or tells somebody something, so it works only while the plugin's page is
    /// on screen.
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
    // Which one is asked for can tell its author something.
    op("assistants.icon", Some("chat"), true),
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
    // Off screen too: a Stop pressed while the message was on its way is carried out when its answer
    // begins, and the user can be on another page by then.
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
    // The server keeps the picture.
    op("files.diagram", Some("chat"), true),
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
    /// The way to other sites, for the icons that lie there.
    pub web: Web,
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
            web: Web::default(),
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
    /// Reports that run at once, and those that can take minutes.
    reports: Semaphore,
    long_reports: Semaphore,
    background: host_half::Places,
    icons: icons::Fetch,
    /// Files on their way up, and those on their way down.
    sending: Semaphore,
    saving: Semaphore,
    windows: Arc<SystemWindows>,
    install: install::Turns,
    /// Held while favourites are read, changed and written back.
    marking: tokio::sync::Mutex<()>,
    held: Mutex<session::Held>,
    /// Sign-ins that are over, and still have their port.
    over: Arc<session::Over>,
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
    pub(super) fn new(paths: PluginPaths, wire: Wire, windows: Arc<SystemWindows>) -> Codemie {
        Codemie {
            icons: icons::Fetch::new(wire.web.clone()),
            wire,
            paths,
            near: OnceLock::new(),
            far: OnceLock::new(),
            places: Semaphore::new(PLACES),
            reports: Semaphore::new(analytics::PLACES),
            long_reports: Semaphore::new(analytics::LONG_PLACES),
            background: host_half::Places::default(),
            sending: Semaphore::new(files::PLACES),
            saving: Semaphore::new(files::PLACES),
            windows,
            install: install::Turns::default(),
            marking: tokio::sync::Mutex::default(),
            held: Mutex::default(),
            over: Arc::default(),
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
}

/// Whether `op` works only while the plugin's page is on screen.
pub fn needs_page(op: &str) -> bool {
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
        "assistants.icon" => icons::get(c, arguments(op, args)?).await,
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
    let attempt = Arc::new(Attempt::start(c.client(origin)?, origin, &c.over).await?);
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

#[cfg(test)]
mod tests;
