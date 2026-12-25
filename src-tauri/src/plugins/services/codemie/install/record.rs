//! What Connect installed: `<private>/codemie/installed.json`, with a fingerprint of every file it
//! wrote. Only the folders on this list are ever changed or removed, and in them only the files on
//! it. It stays when a plugin goes or the user signs out: the skills are the user's.
//!
//! The list says which files to delete, so it is checked like anything else that is read, and one
//! that can't be read is never taken for an empty one, nor written over. A single record that isn't
//! one of Connect's stays in the file, and nothing it says is done.
use super::change::{Next, Own};
use super::disk::{is_reserved, told};
use super::held::Held;
use super::package::{is_safe, Kind, Package, MAIN};
use super::place::{others, prints, words_of, Agent, Found, Place, Reader, Scope, Spot, Way};
use super::*;
use crate::plugins::services::hidden::skill_name;
use crate::plugins::services::settings::write_private;
use std::io::{ErrorKind, Read};

/// The longest list that is read: thousands of skills.
const LONGEST: u64 = 32 * 1024 * 1024;
const VERSION: u32 = 1;

/// One installed skill. `Both` has two folders, or one that a link made of them, and one record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub key: String,
    pub kind: Kind,
    pub id: String,
    /// The server it came from: an id means something else on another one.
    pub origin: String,
    /// Its name there, and here.
    pub title: String,
    pub name: String,
    pub agent: Agent,
    pub scope: Scope,
    /// The project's folder.
    pub project: Option<PathBuf>,
    /// The ways to the folders that Connect wrote. A place that is there only since then isn't one.
    pub ways: Vec<Way>,
    /// When it was installed.
    pub installed: String,
    /// The date the server gave the copy that was compared last.
    pub seen: Option<String>,
    /// That copy was another one than this.
    pub newer: bool,
    /// The files Connect wrote, with their fingerprints. None: the first copy is on its way.
    pub files: BTreeMap<String, String>,
    /// A change Connect is about to make, or was ended in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Next>,
}

#[derive(Serialize, Deserialize)]
struct List {
    version: u32,
    items: Vec<Value>,
}

/// What stands in the folders of a skill at one moment. A yes is for exactly this.
#[derive(Clone, Debug, PartialEq)]
pub struct Stand {
    /// The files Connect wrote, folder by folder, with their fingerprints now, without those that
    /// are gone.
    pub files: BTreeMap<PathBuf, BTreeMap<String, String>>,
    /// Of these, those with other words in them, and those that aren't there any more.
    pub edited: BTreeSet<String>,
    pub gone: BTreeSet<String>,
    /// What gets another name because the new copy uses the one it has.
    pub aside: BTreeSet<String>,
    /// Whether all folders are there.
    pub whole: bool,
}

/// The list, read just now, and where its skills are.
pub(super) struct Shelf {
    file: PathBuf,
    pub home: PathBuf,
    pub items: Vec<Record>,
    /// The keys of those that were compared with their server since Connect started.
    pub compared: HashSet<String>,
    /// Records that Connect didn't write like this.
    odd: Vec<Value>,
    #[cfg(test)]
    pub steps: Steps,
    /// A test with thousands of changes keeps the list to itself: to write it takes longer than all
    /// the rest.
    #[cfg(test)]
    pub is_unsaved: bool,
}

/// Told after each step of a change; `false` lets it fail. A test sees there what Connect finds
/// when it was ended in between.
#[cfg(test)]
pub(super) type Steps = Option<Arc<dyn Fn() -> bool + Send + Sync>>;

fn unread() -> Fail {
    Fail::new(
        "server",
        "Connect can't read its list of installed skills, so it leaves them as they are",
    )
}

fn unlisted() -> Fail {
    Fail::new(
        "not_found",
        "Connect didn't install this skill, or removed it",
    )
}

impl Shelf {
    pub(super) fn open(file: PathBuf, home: PathBuf) -> Result<Shelf, Fail> {
        let (mut items, mut odd) = (Vec::new(), Vec::new());
        match std::fs::symlink_metadata(&file) {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Ok(m) if m.is_file() && m.len() <= LONGEST => {
                let mut bytes = Vec::new();
                let read = std::fs::File::open(&file).map(|f| f.take(LONGEST));
                let read = read.and_then(|mut f| f.read_to_end(&mut bytes));
                read.map_err(|_| unread())?;
                let list: List = serde_json::from_slice(&bytes).map_err(|_| unread())?;
                if list.version != VERSION {
                    return Err(unread());
                }
                for item in list.items {
                    match Record::deserialize(&item) {
                        Ok(record) if record.is_sound() => items.push(record),
                        _ => odd.push(item),
                    }
                }
            }
            _ => return Err(unread()),
        };
        if !odd.is_empty() {
            log::warn!("[codemie] {} odd records of installed skills", odd.len());
        }
        Ok(Shelf {
            file,
            home,
            items,
            compared: HashSet::new(),
            odd,
            #[cfg(test)]
            steps: None,
            #[cfg(test)]
            is_unsaved: false,
        })
    }

    /// One step of a change is over.
    #[cfg(not(test))]
    pub(super) fn did(&self) -> Result<(), Fail> {
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn did(&self) -> Result<(), Fail> {
        match self.steps.as_ref().is_none_or(|step| step()) {
            true => Ok(()),
            false => Err(Fail::new("server", "This step fails")),
        }
    }

    pub(super) fn save(&self) -> Result<(), Fail> {
        #[cfg(test)]
        if self.is_unsaved {
            return Ok(());
        }
        let items = self.items.iter().map(serde_json::to_value);
        let items: Result<Vec<_>, _> = items.chain(self.odd.iter().cloned().map(Ok)).collect();
        let list = List {
            version: VERSION,
            items: items.map_err(|_| Fail::of("server"))?,
        };
        let list = serde_json::to_value(list).map_err(|_| Fail::of("server"))?;
        write_private(&self.file, &list)
            .map_err(|_| Fail::new("server", "Connect can't write its list of installed skills"))
    }

    /// The place on the list of the skill with this key.
    pub(super) fn at(&self, key: &str) -> Result<usize, Fail> {
        let at = self.items.iter().position(|r| r.key == key);
        at.ok_or_else(unlisted)
    }

    pub(super) fn get(&self, key: &str) -> Result<&Record, Fail> {
        Ok(&self.items[self.at(key)?])
    }

    /// The same, when at least one of its folders is there.
    pub(super) fn present(&self, key: &str) -> Result<&Record, Fail> {
        let record = self.get(key)?;
        match record.reach(&self.home)?.is_empty() {
            true => Err(missing()),
            false => Ok(record),
        }
    }

    /// `[Installed]` of the design.
    pub(super) fn listed(&self) -> Value {
        let is_known = |r: &Record| self.compared.contains(&r.key);
        let all = self.items.iter().map(|r| r.json(&self.home, is_known(r)));
        Value::Array(all.collect())
    }

    /// Fails when one of these places isn't free for the skill `kind`, `id` of `origin`: something
    /// is there, or belongs there.
    pub(super) fn vacant(
        &self,
        reader: Reader,
        spots: &[Spot],
        (kind, id, origin): (Kind, &str, &str),
    ) -> Result<(), Fail> {
        for spot in spots {
            let found = spot.found();
            match found {
                Found::Other => return Err(spot.in_the_way(reader)),
                Found::Denied => return Err(Fail::new("bad", spot.denied(reader).message)),
                _ => {}
            }
            let owner = self.items.iter().find(|r| {
                r.owns(&spot.real(), &self.home)
                    && (found == Found::Folder || r.is_there(&self.home))
            });
            let folder = told(&spot.named(reader));
            let words = match owner {
                Some(r) if (r.kind, r.id.as_str(), r.origin.as_str()) == (kind, id, origin) => {
                    match r.is_there(&self.home) {
                        true => format!(
                            "This skill is there already, in “{folder}”. Update it instead"
                        ),
                        // Connect goes there by the old path, and follows no link on it.
                        false => format!(
                            "This skill is in “{folder}”, but a folder on the way there was renamed or is a link now. Take the skill off the list, move its folder away, then install it again"
                        ),
                    }
                }
                Some(_) => format!(
                    "Another skill from CodeMie is in “{folder}” already. Choose another name"
                ),
                None if found == Found::Folder => format!(
                    "The folder “{folder}” is there already, and it isn't on Connect's list. Choose another name, or move that folder away first"
                ),
                None => continue,
            };
            return Err(Fail::new("bad", words));
        }
        Ok(())
    }
}

impl Record {
    /// Whether Connect could have written it: it says which files to delete.
    fn is_sound(&self) -> bool {
        let is_print = |print: &str| {
            let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
            print.len() == 64 && print.bytes().all(hex)
        };
        let project = match (&self.project, self.scope) {
            (None, Scope::User) => true,
            (Some(folder), Scope::Project) => folder.is_absolute(),
            _ => false,
        };
        let are_good = |files: &BTreeMap<String, String>| {
            let mut all = files.iter();
            files.contains_key(MAIN)
                && all.all(|(path, print)| (path == MAIN || is_safe(path)) && is_print(print))
        };
        let ways = Way::all(self.agent, self.scope);
        let ways = !self.ways.is_empty() && self.ways.iter().all(|way| ways.contains(way));
        let next = self.next.as_ref();
        let is_id = |id: &str| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
        project
            && ways
            && api::id(&self.key).is_ok()
            && api::id(&self.id).is_ok()
            // Not `check_name`: a name an agent keeps for itself since then is still this skill's.
            && skill_name(&self.name)
            && !is_reserved(&self.name)
            && next.is_none_or(|next| is_id(&next.id) && are_good(&next.files))
            && (are_good(&self.files) || (self.files.is_empty() && next.is_some()))
    }

    pub(super) fn spots(&self, home: &Path) -> Vec<Spot> {
        let base = self.project.as_deref().unwrap_or(home);
        Spot::all(&self.ways, self.scope, base, &self.name)
    }

    /// Its folders that are there, each a real one, by their paths.
    pub(super) fn folders(&self, home: &Path) -> Vec<(PathBuf, Held)> {
        let folder = |spot: Spot| {
            let at = spot.folder();
            Some((at, Place::open(spot).ok()?.folder().ok()??))
        };
        self.spots(home).into_iter().filter_map(folder).collect()
    }

    pub(super) fn there(&self, home: &Path) -> Vec<PathBuf> {
        let there = self.folders(home).into_iter();
        there.map(|(at, _)| at).collect()
    }

    /// The same, or a failure when Connect may not look into one of them: that one isn't gone.
    pub(super) fn reach(&self, home: &Path) -> Result<Vec<PathBuf>, Fail> {
        let mut spots = self.spots(home).into_iter();
        match spots.find(|spot| spot.found() == Found::Denied) {
            Some(spot) => Err(spot.denied(Reader::Plugin)),
            None => Ok(self.there(home)),
        }
    }

    fn is_there(&self, home: &Path) -> bool {
        !self.there(home).is_empty()
    }

    /// Whether this folder is one of its own, by the path Connect uses or the one the disk gives: a
    /// project can spell `.claude` in another way.
    pub(super) fn owns(&self, folder: &Path, home: &Path) -> bool {
        let spots = self.spots(home);
        spots
            .iter()
            .any(|spot| spot.real() == folder || spot.taken() == folder)
    }

    /// What stands in its folders now, seen from the files of a new copy when there is one.
    pub(super) fn stand(&self, home: &Path, new: Option<&BTreeMap<String, String>>) -> Stand {
        let there = self.folders(home);
        let mut stand = Stand {
            whole: there.len() == self.spots(home).len(),
            files: BTreeMap::new(),
            edited: BTreeSet::new(),
            gone: BTreeSet::new(),
            aside: BTreeSet::new(),
        };
        for (at, folder) in there {
            let now = prints(&folder, self.files.keys());
            let gone = self.files.keys().filter(|path| !now.contains_key(*path));
            stand.gone.extend(gone.cloned());
            match new {
                None => {
                    let edited = now
                        .iter()
                        .filter(|(path, now)| self.files.get(*path) != Some(now));
                    stand.edited.extend(edited.map(|(path, _)| path.clone()));
                }
                Some(new) => {
                    let own = Own::of(&folder, &self.files, new);
                    stand.aside.extend(own.aside());
                    stand.edited.extend(own.edited);
                }
            }
            stand.files.insert(at, now);
        }
        stand
    }

    /// `is_known`: it was compared with its server, so that Connect can say that it is up to date.
    fn state(&self, home: &Path, is_known: bool) -> &'static str {
        let Ok(there) = self.reach(home) else {
            return "unreadable";
        };
        if there.is_empty() {
            return "missing";
        }
        if self.newer {
            return "update";
        }
        let stand = self.stand(home, None);
        match stand.whole && stand.edited.is_empty() && stand.gone.is_empty() {
            true if is_known => "ok",
            true => "unknown",
            false => "edited",
        }
    }

    /// `Installed` of the design.
    fn json(&self, home: &Path, is_known: bool) -> Value {
        let folder = self.project.as_deref().and_then(Path::file_name);
        json!({
            "key": self.key,
            "kind": self.kind,
            "id": self.id,
            "name": self.name,
            "agent": self.agent,
            "scope": self.scope,
            "folder": folder.map(|name| name.to_string_lossy()),
            "installed": self.installed,
            "state": self.state(home, is_known),
        })
    }

    /// The facts of the dialog that removes it, and what they are about.
    pub(super) fn leaving(&self, home: &Path, plugin: &str) -> Result<(Value, Stand), Fail> {
        /// The most of the user's own things that are named.
        const NAMED: usize = 50;
        self.reach(home)?;
        let there = self.folders(home);
        let stand = self.stand(home, None);
        let known: BTreeSet<&str> = self.files.keys().map(String::as_str).collect();
        let theirs = there
            .iter()
            .flat_map(|(_, folder)| others(folder, &self.files, &known));
        let mut theirs: BTreeSet<String> = theirs.map(|path| words_of(&path)).collect();
        // A folder of a change that Connect knows nothing of: somebody's words can be in it.
        theirs.extend(self.spots(home).iter().flat_map(Spot::left_behind));
        let named: Vec<&String> = theirs.iter().take(NAMED).collect();
        let facts = json!({
            "plugin": plugin,
            "kind": self.kind,
            "title": self.title,
            "name": self.name,
            "folders": self.shown(home),
            "files": self.files.len(),
            "edited": stand.edited,
            "more": theirs.len() - named.len(),
            "others": named,
            "missing": there.is_empty(),
        });
        Ok((facts, stand))
    }

    /// Its folders, as a dialog names them.
    pub(super) fn shown(&self, home: &Path) -> Vec<String> {
        super::shown(&self.spots(home))
    }

    /// The copy on the disk is the one on the server, whatever its date and its title.
    pub(super) fn renew(&mut self, package: &Package) {
        self.title = package.title.clone();
        self.seen = package.updated.clone();
        self.newer = false;
    }
}
