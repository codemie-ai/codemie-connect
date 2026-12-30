//! Skills of CodeMie on this computer, for Claude Code and GitHub Copilot.
//!
//! Other people wrote them, and a coding agent follows them, so nothing gets on the disk without
//! the user's yes in Connect's own dialog, and that shows all there is: Rust fetches the skill
//! first (`package`), keeps that copy with the dialog's token, shows from it and writes it. What
//! the server says later changes nothing. The folders are Connect's to choose (`place`), the
//! project comes from the system's dialog, and the plugin learns neither.
//!
//! - `package`: what may be installed, and the skill that asks an assistant.
//! - `loads`: what an agent does with a skill's text before it follows it.
//! - `takes`: what its name takes the place of.
//! - `place`: where it goes, and what stands there.
//! - `held`: the only way anything there is changed.
//! - `change`: how a folder gets there, changes and goes.
//! - `record`: what is installed.
//!
//! What only looks at this computer works signed out and offline.
use super::confirm;
use super::*;
use change::{take_out, written, Next};
use futures_util::StreamExt;
use package::{check_name, Kind, Package};
use place::{Agent, Reader, Scope, Spot, Way};
use record::{Record, Shelf, Stand};
use serde::Serialize;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

mod change;
mod held;
mod loads;
mod package;
mod place;
mod record;
mod takes;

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
    /// The keys of those that were compared with their server since Connect started.
    compared: Mutex<HashSet<String>>,
    #[cfg(test)]
    steps: Mutex<record::Steps>,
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
        /// The account it was fetched for.
        under: u64,
        /// What it was made for, and what stood in its folders: when that is another now, the
        /// dialog showed something else.
        record: Arc<Record>,
        stand: Arc<Stand>,
    },
    Remove {
        key: String,
        /// What the dialog said, and what stood in the folders.
        facts: Value,
        stand: Arc<Stand>,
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

/// The same as a yes, with the folders the dialog showed for it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    name: String,
    agent: Agent,
    scope: Scope,
    folders: Vec<String>,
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
    /// The byte its page begins with.
    from: Option<u64>,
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
        let mut shelf = Shelf::open(file, c.wire.home.clone())?;
        #[cfg(test)]
        shelf.steps.clone_from(&lock(&c.install.steps));
        shelf.settle();
        shelf.compared.clone_from(&lock(&c.install.compared));
        let done = work(&mut shelf);
        *lock(&c.install.compared) = shelf.compared;
        done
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
            let facts = move |shelf: &mut Shelf| shelf.get(&of)?.leaving(&shelf.home, &name);
            let (facts, stand) = with(s, facts).await?;
            let then = confirm::Then::Skill(Then::Remove {
                key,
                facts: facts.clone(),
                stand: Arc::new(stand),
            });
            s.codemie.ask(&who.p.id, "skill_remove", facts, then)
        }
        "skills.reveal" => {
            let Key { key } = arguments(op, args)?;
            let show = s.codemie.wire.reveal.clone();
            let shown = move |shelf: &mut Shelf| {
                let there = shelf.get(&key)?.reach(&shelf.home)?;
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

/// The turn to fetch something for a dialog, when none is open, nor a window of the system.
fn turn(c: &Codemie) -> Result<tokio::sync::MutexGuard<'_, ()>, Fail> {
    c.may_ask()?;
    c.windows.none_open()?;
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
    /// So many files that are left out, files that an agent may read, and texts that could become a
    /// command are named.
    const LEFT: usize = 50;
    const READS: usize = 20;
    const RUNS: usize = 20;
    let (left, reads, runs) = (&package.left, package.reads(), package.could_run());
    let named = left.iter().take(LEFT).map(|path| json!({ "path": path }));
    json!({
        "left": named.collect::<Vec<_>>(),
        "leftMore": left.len().saturating_sub(LEFT),
        "reads": reads.iter().take(READS).collect::<Vec<_>>(),
        "readsMore": reads.len().saturating_sub(READS),
        "runs": runs.iter().take(RUNS).collect::<Vec<_>>(),
        "runsMore": runs.len().saturating_sub(RUNS),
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
    let now = move |shelf: &mut Shelf| shelf.present(&key).cloned();
    let record = with(s, now).await?;
    let _turn = turn(c)?;
    let session = c.session()?;
    if session.account.origin != record.origin {
        return Err(Fail::new(
            "permission",
            "This skill came from another CodeMie server. Sign in there to update it",
        ));
    }
    let (of, under) = ((record.kind, record.id.as_str()), session.generation);
    let package = Package::fetch(c, of, under, AT_ONCE).await?;
    let (package, new) = printed(package, &record.name).await?;
    // Looked at now, since getting the skill took a while.
    let (key, files) = (record.key.clone(), new.clone());
    let now = move |shelf: &mut Shelf| {
        let record = shelf.present(&key)?;
        let stand = record.stand(&shelf.home, Some(&files));
        Ok((record.clone(), stand, record.shown(&shelf.home)))
    };
    let (record, stand, folders) = with(s, now).await?;
    let is_same = stand.whole && stand.edited.is_empty() && stand.gone.is_empty();
    if new == record.files && is_same {
        let same = move |shelf: &mut Shelf| {
            let at = shelf.at(&record.key)?;
            if shelf.items[at].files == new {
                shelf.items[at].renew(&package);
                shelf.save()?;
                shelf.compared.insert(record.key);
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
    facts["edited"] = json!(stand.edited);
    facts["gone"] = json!(stand.gone);
    facts["aside"] = json!(stand.aside);
    let then = Then::Update {
        package: Arc::new(package),
        under,
        record: Arc::new(record),
        stand: Arc::new(stand),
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
pub(super) async fn peek(s: &Arc<Services>, then: Then, ask: Value) -> Result<Value, Fail> {
    let look: Look = arguments("this dialog", ask)?;
    let none = || Fail::new("not_found", "This skill has no such file");
    match (then, look) {
        (Then::Install { project, .. }, Look::Folder(OfFolder { folder: true })) => {
            choose(s, &project).await
        }
        (Then::Install { package, .. }, Look::File(OfFile { file, from })) => {
            let from = from.unwrap_or_default();
            let page = api::aside(move || package.shows(&package.name(), &file, from)).await?;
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
                let of = (package.kind, package.id.as_str(), origin.as_str());
                shelf.vacant(Reader::Dialog, &spots, of)?;
                let takes = takes::takes(shelf, &target, project.as_deref());
                Ok(json!({"folders": shown(&spots), "takes": takes}))
            };
            with(s, named).await
        }
        (
            Then::Update {
                package,
                record,
                stand,
                ..
            },
            Look::File(OfFile { file, from }),
        ) => {
            let from = from.unwrap_or_default();
            let both = move |shelf: &mut Shelf| {
                let now = package.shows(&record.name, &file, from);
                let print = record.files.get(&file);
                if now.is_none() && print.is_none() {
                    return Err(none());
                }
                // What stood there when the dialog opened: of two copies the one the user changed,
                // and not one that already is the new one, which says nothing beside it.
                let there = stand.files.iter();
                let there = there.filter_map(|(folder, files)| Some((folder, files.get(&file)?)));
                let there: Vec<(&PathBuf, &String)> = there.collect();
                let new = package.print(&record.name, &file);
                let others = || {
                    there
                        .iter()
                        .filter(|(_, shown)| Some(*shown) != new.as_ref())
                };
                let edited = others().find(|(_, shown)| Some(*shown) != print);
                let own = edited.or(others().next()).or(there.first()).copied();
                let was = match own {
                    None => None,
                    Some((folder, shown)) => {
                        let mut there = record.folders(&shelf.home).into_iter();
                        let held = there.find(|(at, _)| at == folder);
                        let page = held.and_then(|(_, held)| place::page(&held, &file, from));
                        let page = page.filter(|(print, _)| print == shown);
                        Some(page.ok_or_else(moved)?.1)
                    }
                };
                let mut look = json!({"now": now, "was": was});
                // Where that one lies, when the other isn't the same.
                if let Some((folder, shown)) = own {
                    let spots = record.spots(&shelf.home);
                    let print = |spot: &Spot| stand.files.get(&spot.folder())?.get(&file);
                    let at = spots.iter().find(|spot| spot.folder() == *folder);
                    let other = spots.iter().find(|spot| print(spot) != Some(shown));
                    if let (Some(at), Some(other)) = (at, other) {
                        let gone = print(other).is_none();
                        look["copy"] =
                            json!({"at": at.shown(), "other": other.shown(), "gone": gone});
                    }
                }
                Ok(look)
            };
            with(s, both).await
        }
        _ => Err(Fail::of("bad")),
    }
}

/// `peek {folder: true}`: the project, from the system's own dialog. Closing that keeps the one
/// that was chosen before.
async fn choose(s: &Arc<Services>, project: &Mutex<Option<PathBuf>>) -> Result<Value, Fail> {
    let title = "Connect: Choose the project's folder for the skill".to_string();
    let picked = s.windows.asking(s.outside.picker.pick(title)).await?;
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
        let ways = Way::all(self.agent, self.scope);
        Ok(Spot::all(ways, self.scope, base, &self.name))
    }
}

/// These folders, as a dialog names them.
fn shown(spots: &[Spot]) -> Vec<String> {
    spots.iter().map(Spot::shown).collect()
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
            let choice: Choice = arguments("this dialog", choice)?;
            s.codemie.still_under(under)?;
            let project = lock(&project).clone();
            let put = move |shelf: &mut Shelf| put(shelf, &package, &origin, choice, project);
            with(s, put).await.map(Reply::Value)
        }
        Then::Update {
            package,
            under,
            record,
            stand,
        } => {
            said_yes(&choice)?;
            s.codemie.still_under(under)?;
            let renew = move |shelf: &mut Shelf| renew(shelf, &package, &record, &stand);
            with(s, renew).await.map(Reply::Value)
        }
        Then::Remove { key, facts, stand } => {
            said_yes(&choice)?;
            let (name, of) = (who.p.name.clone(), key.clone());
            let gone = with(s, move |shelf| remove(shelf, &of, &name, (&facts, &stand))).await?;
            match gone {
                Ok(list) => Ok(Reply::Value(list)),
                // Something is another since the dialog said it: it says so first.
                Err((facts, stand)) => {
                    let then = Then::Remove {
                        key,
                        facts: facts.clone(),
                        stand: Arc::new(stand),
                    };
                    place.ask("skill_remove", facts, confirm::Then::Skill(then))
                }
            }
        }
    }
}

// ------------------------------------------------------------------ on the disk

/// Installs it where nothing is. It goes on the list first: a folder that isn't there would be
/// nobody's when Connect is ended in between.
fn put(
    shelf: &mut Shelf,
    package: &Package,
    origin: &str,
    choice: Choice,
    project: Option<PathBuf>,
) -> Result<Value, Fail> {
    let target = Target {
        name: choice.name,
        agent: choice.agent,
        scope: choice.scope,
    };
    let spots = target.spots(project.as_deref(), &shelf.home)?;
    if shown(&spots) != choice.folders {
        return Err(Fail::new(
            "bad",
            "The skill would go to other folders by now than the ones that were shown. Nothing was changed. Start again",
        ));
    }
    shelf.vacant(Reader::Plugin, &spots, (package.kind, &package.id, origin))?;
    shelf.items.push(Record {
        key: uuid::Uuid::new_v4().simple().to_string(),
        kind: package.kind,
        id: package.id.clone(),
        origin: origin.into(),
        title: package.title.clone(),
        next: Some(Next::of(package, &target.name)),
        name: target.name,
        agent: target.agent,
        scope: target.scope,
        project: project.filter(|_| target.scope == Scope::Project),
        ways: spots.iter().map(|spot| spot.way).collect(),
        installed: chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        seen: None,
        newer: false,
        files: BTreeMap::new(),
    });
    let key = shelf.items.last().map(|r| r.key.clone());
    written(shelf, shelf.items.len() - 1, package)?;
    // It came from there just now.
    shelf.compared.extend(key);
    Ok(shelf.listed())
}

/// Writes the new copy over the old one, and keeps what is the user's.
fn renew(
    shelf: &mut Shelf,
    package: &Package,
    shown: &Record,
    stand: &Stand,
) -> Result<Value, Fail> {
    let at = shelf.at(&shown.key)?;
    if shelf.items[at].files != shown.files {
        return Err(Fail::of("cancelled"));
    }
    let next = Next::of(package, &shown.name);
    let now = shelf.present(&shown.key)?;
    // Another change would forget where the user's files of this one are.
    if let Some(next) = &now.next {
        return Err(change::unsettled(now.spots(&shelf.home), next));
    }
    if now.stand(&shelf.home, Some(&next.files)) != *stand {
        return Err(moved());
    }
    shelf.items[at].next = Some(next);
    written(shelf, at, package)?;
    shelf.compared.insert(shown.key.clone());
    Ok(shelf.listed())
}

/// The folders of a skill aren't what a dialog said any more.
fn moved() -> Fail {
    Fail::new(
        "cancelled",
        "Files of this skill were changed on your computer while this question was open. Nothing was updated. Start the update again to see them",
    )
}

/// Deletes what Connect wrote and takes it off the list, or gives new facts back when something
/// isn't what the user said yes to. A folder that a link leads to now is left alone.
fn remove(
    shelf: &mut Shelf,
    key: &str,
    plugin: &str,
    (facts, stand): (&Value, &Stand),
) -> Result<Result<Value, (Value, Stand)>, Fail> {
    let at = shelf.at(key)?;
    let now = shelf.items[at].leaving(&shelf.home, plugin)?;
    if (&now.0, &now.1) != (facts, stand) {
        return Ok(Err(now));
    }
    shelf.did()?;
    let mut all = true;
    for spot in shelf.items[at].spots(&shelf.home) {
        if let Some(files) = stand.files.get(&spot.folder()) {
            all &= take_out(spot, files);
        }
    }
    if !all {
        return Err(Fail::new(
            "server",
            "Connect couldn't delete all files of this skill: some were changed at the same moment, or can't be deleted. The skill stays on the list with what is left of it",
        ));
    }
    shelf.did()?;
    shelf.items.remove(at);
    shelf.save().map_err(|f| {
        let why = format!("The files of this skill are deleted, but {}", f.message);
        Fail::new(f.code, why)
    })?;
    Ok(Ok(shelf.listed()))
}

// ------------------------------------------------------------------ against the server

/// What a comparison found: the date of the copy on the server, and whether it is another one.
struct Verdict {
    key: String,
    files: BTreeMap<String, String>,
    seen: Option<String>,
    newer: bool,
    /// `false`: there is nothing to compare it with.
    compared: bool,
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
    let lost = ["offline", "expired", "signed_out", "cancelled"];
    let over = AtomicBool::new(false);
    let verdicts = Mutex::new(Vec::new());
    let one = async |record: Record| {
        if over.load(Ordering::SeqCst) {
            return;
        }
        let unknown = Verdict {
            key: record.key.clone(),
            files: record.files.clone(),
            seen: record.seen.clone(),
            newer: record.newer,
            compared: false,
        };
        let judged = judge(c, record, under).await;
        // Another account may not see what this one did.
        let is_ours = c.still_under(under).is_ok();
        match judged {
            Ok(verdict) => lock(&verdicts).push(verdict),
            // The others would fare no better.
            Err(f) if !is_ours || lost.contains(&f.code) => over.store(true, Ordering::SeqCst),
            // Nobody can have an update of a skill that this account doesn't see any more. Without
            // the date it is compared again when it comes back.
            Err(f) if ["not_found", "permission"].contains(&f.code) => {
                lock(&verdicts).push(Verdict {
                    seen: None,
                    newer: false,
                    ..unknown
                })
            }
            // There is another copy, and it can't be installed. Too many questions, or one the
            // server can't read, have the same codes.
            Err(f) if !f.refused && ["bad", "limit"].contains(&f.code) => {
                lock(&verdicts).push(unknown)
            }
            Err(_) => {}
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
                match v.compared {
                    true => shelf.compared.insert(v.key),
                    false => shelf.compared.remove(&v.key),
                };
            }
        }
        shelf.save()
    };
    let _ = with(s, noted).await;
}

/// Compares one with the server, by one request at a time.
async fn judge(c: &Codemie, record: Record, under: u64) -> Result<Verdict, Fail> {
    let id = record.id.as_str();
    let package = match record.kind {
        Kind::Skill => {
            let body = skills_read::fetch(c, id).await?;
            if body.updated.is_some() && body.updated == record.seen {
                c.still_under(under)?;
                // The copy that was compared last.
                return Ok(Verdict {
                    key: record.key,
                    files: record.files,
                    seen: record.seen,
                    newer: record.newer,
                    compared: true,
                });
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
    Ok(Verdict {
        key: record.key,
        files: record.files,
        seen: package.updated,
        newer,
        compared: true,
    })
}

#[cfg(test)]
pub(super) mod tests;
