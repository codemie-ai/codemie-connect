//! Skills of CodeMie on this computer, for Claude Code and GitHub Copilot.
//!
//! Other people wrote them, and a coding agent follows them, so nothing gets on the disk without
//! the user's yes in Connect's own dialog, and that shows all there is: Rust fetches the skill
//! first (`package`), keeps that copy with the dialog's token, shows from it and writes it. What
//! the server says later changes nothing. The folders are Connect's to choose (`place`), the
//! project comes from the system's dialog, and the plugin learns neither.
//!
//! - `package`: what may be installed, and the skill that asks an assistant.
//! - `place`: where it goes, and how a folder gets there, changes and goes.
//! - `record`: what is installed.
//!
//! What only looks at this computer works signed out and offline.
use super::confirm;
use super::*;
use futures_util::StreamExt;
use package::{check_name, Kind, Package};
use place::{holds, take_out, Agent, Found, Fresh, Scope, Spot, Swap};
use record::{Record, Shelf};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

mod package;
mod place;
mod record;

/// Files of one skill that are asked for at once.
const AT_ONCE: usize = 4;
/// Skills that are compared with the server at once, and how long all of them may take.
const CHECKS: usize = 4;
const CHECK_TIME: Duration = Duration::from_secs(60);

/// Whose turn it is.
#[derive(Default)]
pub(super) struct Turns {
    /// A skill is fetched for a dialog.
    fetching: tokio::sync::Mutex<()>,
    /// The installed ones are compared with the server.
    checking: tokio::sync::Mutex<()>,
    /// Held while the list and the folders on it are looked at or changed.
    disk: Mutex<()>,
}

/// What an open dialog is about.
#[derive(Clone)]
pub(super) enum Then {
    Install {
        package: Arc<Package>,
        /// The account and the server it was fetched from.
        under: u64,
        origin: String,
        /// The project the user chose in the system's dialog.
        project: Arc<Mutex<Option<PathBuf>>>,
    },
    Update {
        package: Arc<Package>,
        /// What it was made for: when it is another one now, the dialog showed something else.
        record: Arc<Record>,
    },
    Remove {
        key: String,
        /// What the dialog said.
        facts: Value,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Which {
    id: Option<String>,
    assistant: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listing {
    check: Option<bool>,
}

/// Where the user wants it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    name: String,
    agent: Agent,
    scope: Scope,
}

/// What a dialog asks to be shown.
#[derive(Deserialize)]
#[serde(untagged)]
enum Look {
    Folder(OfFolder),
    File(OfFile),
    Target(Target),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfFolder {
    folder: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfFile {
    file: String,
}

/// Does `work` with the list and the folders, where it holds nobody up and nobody else changes
/// them.
async fn with<T: Send + 'static>(
    s: &Arc<Services>,
    work: impl FnOnce(&mut Shelf) -> Result<T, Fail> + Send + 'static,
) -> Result<T, Fail> {
    let s = s.clone();
    let done = move || {
        let c = &s.codemie;
        let _only = lock(&c.install.disk);
        let file = c.paths.codemie_state().join("installed.json");
        work(&mut Shelf::open(file, c.wire.home.clone())?)
    };
    api::aside(done).await?
}

/// The calls of installed skills.
pub(super) async fn run(
    s: &Arc<Services>,
    who: &Caller,
    op: &'static str,
    args: Value,
) -> Result<Reply, Fail> {
    match op {
        "skills.installed" => {
            let Listing { check } = arguments(op, args)?;
            if check == Some(true) {
                compare(s).await;
            }
            with(s, |shelf| Ok(shelf.listed())).await.map(Reply::Value)
        }
        "skills.install" => install(s, who, arguments(op, args)?).await,
        "skills.update" => update(s, who, arguments(op, args)?).await,
        "skills.remove" => {
            let Key { key } = arguments(op, args)?;
            let (name, of) = (who.p.name.clone(), key.clone());
            let facts = move |shelf: &mut Shelf| Ok(shelf.get(&of)?.leaving(&shelf.home, &name));
            let facts = with(s, facts).await?;
            let then = confirm::Then::Skill(Then::Remove {
                key,
                facts: facts.clone(),
            });
            s.codemie.ask(&who.p.id, "skill_remove", facts, then)
        }
        "skills.reveal" => {
            let Key { key } = arguments(op, args)?;
            let show = s.codemie.wire.reveal.clone();
            let shown = move |shelf: &mut Shelf| {
                let there = shelf.get(&key)?.there(&shelf.home);
                let folder = there.first().ok_or_else(missing)?;
                show(folder).map_err(|_| Fail::new("server", "Connect can't show this folder"))
            };
            with(s, shown).await?;
            Ok(Reply::Value(Value::Null))
        }
        _ => Err(Fail::of("bad")),
    }
}

fn missing() -> Fail {
    Fail::new(
        "not_found",
        "The folder of this skill isn't there any more. Install it again, or take it off the list",
    )
}

/// The turn to fetch something for a dialog, when none is open.
fn turn(c: &Codemie) -> Result<tokio::sync::MutexGuard<'_, ()>, Fail> {
    c.may_ask()?;
    c.install.fetching.try_lock().map_err(|_| {
        Fail::new(
            "busy",
            "Connect is already getting a skill from CodeMie. Wait until it asks you",
        )
    })
}

// ------------------------------------------------------------------ the calls with a dialog

/// `skills.install`: fetches it all, then asks.
async fn install(s: &Arc<Services>, who: &Caller, which: Which) -> Result<Reply, Fail> {
    let c = &s.codemie;
    let of = match &which {
        Which {
            id: Some(id),
            assistant: None,
        } => (Kind::Skill, api::id(id)?),
        Which {
            id: None,
            assistant: Some(id),
        } => (Kind::Assistant, api::id(id)?),
        _ => {
            return Err(Fail::new(
                "bad",
                "skills.install takes a skill or an assistant",
            ))
        }
    };
    let _turn = turn(c)?;
    let session = c.session()?;
    let (under, origin) = (session.generation, session.account.origin.clone());
    let package = Package::fetch(c, of, under, AT_ONCE).await?;
    let name = package.name();
    let mut facts = facts_of(who, &package, &origin);
    facts["name"] = json!(name);
    facts["files"] = json!(package.listed(&name));
    let then = Then::Install {
        package: Arc::new(package),
        under,
        origin,
        project: Arc::default(),
    };
    c.ask(
        &who.p.id,
        "skill_install",
        facts,
        confirm::Then::Skill(then),
    )
}

/// What a dialog says of a skill somebody else wrote.
fn facts_of(who: &Caller, package: &Package, origin: &str) -> Value {
    json!({
        "plugin": who.p.name,
        "kind": package.kind,
        "title": package.title,
        "by": package.by,
        "about": package.about,
        "server": origin,
        "kits": package.kits,
        "mcp": package.mcp,
        "asks": package.asks,
    })
}

/// `skills.update`: shows what is another now, or answers at once when nothing is.
async fn update(s: &Arc<Services>, who: &Caller, Key { key }: Key) -> Result<Reply, Fail> {
    let c = &s.codemie;
    let now = move |shelf: &mut Shelf| {
        let record = shelf.get(&key)?.clone();
        let there = record.there(&shelf.home);
        if there.is_empty() {
            return Err(missing());
        }
        let whole = there.len() == record.spots(&shelf.home).len();
        let changed = record.changed(&there);
        let folders = record.shown(&shelf.home);
        Ok((record, whole, changed, folders))
    };
    let (record, whole, changed, folders) = with(s, now).await?;
    let _turn = turn(c)?;
    let session = c.session()?;
    if session.account.origin != record.origin {
        return Err(Fail::new(
            "permission",
            "This skill came from another CodeMie server. Sign in there to update it",
        ));
    }
    let of = (record.kind, record.id.as_str());
    let package = Package::fetch(c, of, session.generation, AT_ONCE).await?;
    let (package, new) = printed(package, &record.name).await?;
    if new == record.files && whole && changed.edited.is_empty() && changed.gone.is_empty() {
        let same = move |shelf: &mut Shelf| {
            let at = shelf.at(&record.key)?;
            if shelf.items[at].files == new {
                shelf.items[at].renew(&package);
                shelf.save()?;
            }
            Ok(shelf.listed())
        };
        return with(s, same).await.map(Reply::Value);
    }
    let mut files = package.listed(&record.name);
    for file in &mut files {
        let path = file["path"].as_str().unwrap_or_default();
        file["change"] = json!(match record.files.get(path) {
            None => "added",
            before if before == new.get(path) => "same",
            Some(_) => "changed",
        });
    }
    let removed = record.files.keys().filter(|path| !new.contains_key(*path));
    files.extend(removed.map(|path| {
        let script = skills_read::is_script(path);
        json!({"path": path, "size": null, "script": script, "change": "removed"})
    }));
    let mut facts = facts_of(who, &package, &record.origin);
    facts["name"] = json!(record.name);
    facts["files"] = json!(files);
    facts["folders"] = json!(folders);
    facts["edited"] = json!(changed.edited);
    facts["gone"] = json!(changed.gone);
    let then = Then::Update {
        package: Arc::new(package),
        record: Arc::new(record),
    };
    c.ask(&who.p.id, "skill_update", facts, confirm::Then::Skill(then))
}

/// The fingerprints of its files under this name.
async fn printed(
    package: Package,
    name: &str,
) -> Result<(Package, BTreeMap<String, String>), Fail> {
    let name = name.to_string();
    api::aside(move || {
        let prints = package.prints(&name);
        (package, prints)
    })
    .await
}

/// More for an open dialog to show.
pub(super) async fn peek(
    s: &Arc<Services>,
    who: &Caller,
    then: Then,
    ask: Value,
) -> Result<Value, Fail> {
    let look: Look = arguments("this dialog", ask)?;
    let none = || Fail::new("not_found", "This skill has no such file");
    match (then, look) {
        (Then::Install { project, .. }, Look::Folder(OfFolder { folder: true })) => {
            choose(s, who, &project).await
        }
        (Then::Install { package, .. }, Look::File(OfFile { file })) => {
            let page = api::aside(move || package.shows(&package.name(), &file)).await?;
            page.ok_or_else(none)
        }
        (
            Then::Install {
                package,
                origin,
                project,
                ..
            },
            Look::Target(target),
        ) => {
            let project = lock(&project).clone();
            let named = move |shelf: &mut Shelf| {
                let spots = target.spots(project.as_deref(), &shelf.home)?;
                shelf.vacant(&spots, (package.kind, &package.id, &origin))?;
                let folders: Vec<String> = spots.iter().map(Spot::shown).collect();
                Ok(json!({ "folders": folders }))
            };
            with(s, named).await
        }
        (Then::Update { package, record }, Look::File(OfFile { file })) => {
            let both = move |shelf: &mut Shelf| {
                let now = package.shows(&record.name, &file);
                let print = record.files.get(&file);
                if now.is_none() && print.is_none() {
                    return Err(none());
                }
                // What stands there: of two copies the one the user changed.
                let there = record.there(&shelf.home);
                let mut was: Vec<Vec<u8>> = Vec::new();
                if print.is_some() {
                    was.extend(there.iter().filter_map(|folder| holds(folder, &file)));
                }
                let edited = was.iter().find(|bytes| Some(&place::sha(bytes)) != print);
                let was = edited.or(was.first()).map(|bytes| disk::page(bytes));
                Ok(json!({"now": now, "was": was}))
            };
            with(s, both).await
        }
        _ => Err(Fail::of("bad")),
    }
}

/// `peek {folder: true}`: the project, from the system's own dialog. Closing that keeps the one
/// that was chosen before.
async fn choose(
    s: &Arc<Services>,
    who: &Caller,
    project: &Mutex<Option<PathBuf>>,
) -> Result<Value, Fail> {
    let title = format!("{} — Choose the project's folder", who.p.name);
    let picked = files::asking(&s.codemie, s.outside.picker.pick(title)).await?;
    if let Some(picked) = picked {
        let home = s.codemie.wire.home.clone();
        let real = api::aside(move || project_of(&picked, &home)).await??;
        *lock(project) = Some(real);
    }
    let shown = lock(project).as_ref().map(|p| p.display().to_string());
    Ok(json!({ "folder": shown }))
}

/// The real folder of a project; the home folder, and those above it, are none.
fn project_of(picked: &Path, home: &Path) -> Result<PathBuf, Fail> {
    let bad = |why| Fail::new("bad", why);
    let real = dunce::canonicalize(picked).ok().filter(|p| p.is_dir());
    let real = real.ok_or_else(|| bad("Connect can't open this folder"))?;
    let home = dunce::canonicalize(home).unwrap_or_else(|_| home.into());
    if home.starts_with(&real) || real.parent().is_none() {
        return Err(bad(
            "This folder isn't a project. Choose the folder of one, or install the skill for all projects",
        ));
    }
    match real.to_str() {
        Some(_) => Ok(real),
        None => Err(bad("Connect can't work with the name of this folder")),
    }
}

impl Target {
    fn spots(&self, project: Option<&Path>, home: &Path) -> Result<Vec<Spot>, Fail> {
        check_name(&self.name)?;
        let base = match self.scope {
            Scope::User => home,
            Scope::Project => {
                project.ok_or_else(|| Fail::new("bad", "Choose the project's folder first"))?
            }
        };
        Ok(Spot::all(self.agent, self.scope, base, &self.name))
    }
}

/// The user's choice in one of these dialogs.
pub(super) async fn answer(
    s: &Arc<Services>,
    who: &Caller,
    place: &Place<'_>,
    then: Then,
    choice: Value,
) -> Result<Reply, Fail> {
    if choice.is_null() {
        return Err(Fail::of("cancelled"));
    }
    match then {
        Then::Install {
            package,
            under,
            origin,
            project,
        } => {
            let target: Target = arguments("this dialog", choice)?;
            s.codemie.still_under(under)?;
            let project = lock(&project).clone();
            let put = move |shelf: &mut Shelf| put(shelf, &package, &origin, target, project);
            with(s, put).await.map(Reply::Value)
        }
        Then::Update { package, record } => {
            said_yes(&choice)?;
            let renew = move |shelf: &mut Shelf| renew(shelf, &package, &record);
            with(s, renew).await.map(Reply::Value)
        }
        Then::Remove { key, facts } => {
            said_yes(&choice)?;
            let (name, of) = (who.p.name.clone(), key.clone());
            let gone = with(s, move |shelf| remove(shelf, &of, &name, &facts)).await?;
            match gone {
                Ok(list) => Ok(Reply::Value(list)),
                // Something is another since the dialog said it: it says so first.
                Err(facts) => {
                    let then = Then::Remove {
                        key,
                        facts: facts.clone(),
                    };
                    place.ask("skill_remove", facts, confirm::Then::Skill(then))
                }
            }
        }
    }
}

// ------------------------------------------------------------------ on the disk

/// Installs it where nothing is.
fn put(
    shelf: &mut Shelf,
    package: &Package,
    origin: &str,
    target: Target,
    project: Option<PathBuf>,
) -> Result<Value, Fail> {
    let spots = target.spots(project.as_deref(), &shelf.home)?;
    shelf.vacant(&spots, (package.kind, &package.id, origin))?;
    let mut record = Record {
        key: uuid::Uuid::new_v4().simple().to_string(),
        kind: package.kind,
        id: package.id.clone(),
        origin: origin.into(),
        title: String::new(),
        name: target.name,
        agent: target.agent,
        scope: target.scope,
        project: project.filter(|_| target.scope == Scope::Project),
        installed: chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        seen: None,
        newer: false,
        files: BTreeMap::new(),
    };
    record.renew(package);
    let before = shelf.items.clone();
    shelf.give_up(&spots);
    shelf.items.push(record.clone());
    written(shelf, before, package, &record, None)
}

/// Writes the new copy over the old one, and keeps what is the user's.
fn renew(shelf: &mut Shelf, package: &Package, shown: &Record) -> Result<Value, Fail> {
    let at = shelf.at(&shown.key)?;
    if shelf.items[at].files != shown.files {
        return Err(Fail::of("cancelled"));
    }
    if shown.there(&shelf.home).is_empty() {
        return Err(missing());
    }
    let before = shelf.items.clone();
    shelf.items[at].renew(package);
    let record = shelf.items[at].clone();
    written(shelf, before, package, &record, Some(&shown.files))
}

/// Writes the folders of `record`, which is on the list by now; `old`: what Connect wrote there
/// before. The list goes first: a folder that isn't on it would be nobody's when Connect is ended
/// in between. When anything fails, all is as it was, and the list is `before` again.
fn written(
    shelf: &mut Shelf,
    before: Vec<Record>,
    package: &Package,
    record: &Record,
    old: Option<&BTreeMap<String, String>>,
) -> Result<Value, Fail> {
    let spots = record.spots(&shelf.home);
    if spots.iter().any(|spot| spot.found() == Found::Other) {
        return Err(place::in_the_way());
    }
    let files = package.files(&record.name);
    let fresh = spots.iter().map(|spot| Fresh::write(spot, &files));
    let fresh: Vec<Fresh> = fresh.collect::<Result<_, _>>()?;
    shelf.save()?;
    let none = BTreeMap::new();
    let mut swaps = Vec::new();
    let done = spots.into_iter().zip(fresh).try_for_each(|(spot, fresh)| {
        let mut swap = Swap::put(spot, fresh, old.is_some())?;
        let kept = swap.keep(old.unwrap_or(&none), &record.files);
        swaps.push(swap);
        kept
    });
    if let Err(f) = done {
        drop(swaps);
        shelf.items = before;
        shelf.save()?;
        return Err(f);
    }
    for swap in swaps {
        swap.done(old.unwrap_or(&none));
    }
    Ok(shelf.listed())
}

/// Deletes what Connect wrote and takes it off the list, or gives the facts back when they aren't
/// those the user said yes to. A folder that a link leads to now is left alone.
fn remove(
    shelf: &mut Shelf,
    key: &str,
    plugin: &str,
    shown: &Value,
) -> Result<Result<Value, Value>, Fail> {
    let at = shelf.at(key)?;
    let record = &shelf.items[at];
    let facts = record.leaving(&shelf.home, plugin);
    if facts != *shown {
        return Ok(Err(facts));
    }
    for folder in record.there(&shelf.home) {
        let files = record.files.keys().map(String::as_str);
        take_out(&folder, files).map_err(|e| {
            log::info!("[codemie] a skill's files: {:?}", e.kind());
            Fail::new("server", "Connect can't delete all files of this skill")
        })?;
    }
    shelf.items.remove(at);
    shelf.save()?;
    Ok(Ok(shelf.listed()))
}

// ------------------------------------------------------------------ against the server

/// What a comparison found: the date of the copy on the server, and whether it is another one.
struct Verdict {
    key: String,
    files: BTreeMap<String, String>,
    seen: Option<String>,
    newer: bool,
}

/// `skills.installed {check: true}`: notes which of them are another now on the server they came
/// from. It only adds to the list, so whatever fails is left undone.
async fn compare(s: &Arc<Services>) {
    let c = &s.codemie;
    let Ok(_only) = c.install.checking.try_lock() else {
        return;
    };
    let Ok(session) = c.session() else { return };
    let (origin, under) = (session.account.origin.clone(), session.generation);
    let ours = move |shelf: &mut Shelf| {
        let mut ours = shelf.items.clone();
        ours.retain(|r| r.origin == origin && !r.there(&shelf.home).is_empty());
        Ok(ours)
    };
    let Ok(ours) = with(s, ours).await else {
        return;
    };
    let over = AtomicBool::new(false);
    let verdicts = Mutex::new(Vec::new());
    let one = async |record| {
        if over.load(Ordering::SeqCst) {
            return;
        }
        match judge(c, record, under).await {
            Ok(verdict) => lock(&verdicts).extend(verdict),
            // The others would fare no better.
            Err(f) => {
                let codes = ["offline", "expired", "signed_out", "cancelled"];
                over.fetch_or(codes.contains(&f.code), Ordering::SeqCst);
            }
        }
    };
    let each: Vec<_> = ours.into_iter().map(one).collect();
    let mut each = futures_util::stream::iter(each).buffer_unordered(CHECKS);
    let _ = tokio::time::timeout(CHECK_TIME, async { while each.next().await.is_some() {} }).await;
    drop(each);
    let verdicts: Vec<Verdict> = std::mem::take(&mut lock(&verdicts));
    if verdicts.is_empty() {
        return;
    }
    let noted = move |shelf: &mut Shelf| {
        for v in verdicts {
            let same = |r: &&mut Record| r.key == v.key && r.files == v.files;
            if let Some(record) = shelf.items.iter_mut().find(same) {
                (record.seen, record.newer) = (v.seen, v.newer);
            }
        }
        shelf.save()
    };
    let _ = with(s, noted).await;
}

/// Compares one with the server, by one request at a time. `None`: it says what it said last.
async fn judge(c: &Codemie, record: Record, under: u64) -> Result<Option<Verdict>, Fail> {
    let id = record.id.as_str();
    let package = match record.kind {
        Kind::Skill => {
            let body = skills_read::fetch(c, id).await?;
            if body.updated.is_some() && body.updated == record.seen {
                return Ok(None);
            }
            Package::of_skill(c, body, 1).await?
        }
        Kind::Assistant => {
            let call = Call {
                under: Some(under),
                ..Call::new(Method::GET, &["v1", catalog::ASSISTANTS, "id", id])
            };
            Package::asking(id, &c.json(call).await?)
        }
    };
    c.still_under(under)?;
    // One that can't be installed is no update.
    package.check()?;
    let (package, new) = printed(package, &record.name).await?;
    let newer = new != record.files;
    Ok(Some(Verdict {
        key: record.key,
        files: record.files,
        seen: package.updated,
        newer,
    }))
}

#[cfg(test)]
mod tests;
