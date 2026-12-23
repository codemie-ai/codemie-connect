//! What Connect installed: `<private>/codemie/installed.json`, with a fingerprint of every file it
//! wrote. Only the folders on this list are ever changed or removed, and in them only the files on
//! it. It stays when a plugin goes or the user signs out: the skills are the user's.
//!
//! The list says which files to delete, so it is checked like anything else that is read, and one
//! that can't be read is never taken for an empty one, nor written over.
use super::package::{check_name, is_safe, Kind, Package, MAIN};
use super::place::{changes, in_the_way, others, words_of, Agent, Changes, Found, Scope, Spot};
use super::*;
use crate::plugins::services::settings::write_private;
use std::io::{ErrorKind, Read};

/// The longest list that is read: thousands of skills.
const LONGEST: u64 = 32 * 1024 * 1024;
const VERSION: u32 = 1;

/// One installed skill. `Both` has two folders, and one record.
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
    /// When it was installed.
    pub installed: String,
    /// The date the server gave the copy that was compared last.
    pub seen: Option<String>,
    /// That copy was another one than this.
    pub newer: bool,
    /// The files Connect wrote, with their fingerprints.
    pub files: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
struct List {
    version: u32,
    items: Vec<Record>,
}

/// The list, read just now, and where its skills are.
pub(super) struct Shelf {
    file: PathBuf,
    pub home: PathBuf,
    pub items: Vec<Record>,
}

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
        let items = match std::fs::symlink_metadata(&file) {
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            Ok(m) if m.is_file() && m.len() <= LONGEST => {
                let mut bytes = Vec::new();
                let read = std::fs::File::open(&file).map(|f| f.take(LONGEST));
                let read = read.and_then(|mut f| f.read_to_end(&mut bytes));
                read.map_err(|_| unread())?;
                let list: List = serde_json::from_slice(&bytes).map_err(|_| unread())?;
                if list.version != VERSION || !list.items.iter().all(Record::is_sound) {
                    return Err(unread());
                }
                list.items
            }
            _ => return Err(unread()),
        };
        Ok(Shelf { file, home, items })
    }

    pub(super) fn save(&self) -> Result<(), Fail> {
        let list = List {
            version: VERSION,
            items: self.items.clone(),
        };
        let list = serde_json::to_value(list).map_err(|_| Fail::of("server"))?;
        write_private(&self.file, &list).map_err(|_| {
            Fail::new(
                "server",
                "Connect can't write its list of installed skills. Nothing was changed",
            )
        })
    }

    /// The place on the list of the skill with this key.
    pub(super) fn at(&self, key: &str) -> Result<usize, Fail> {
        let at = self.items.iter().position(|r| r.key == key);
        at.ok_or_else(unlisted)
    }

    pub(super) fn get(&self, key: &str) -> Result<&Record, Fail> {
        Ok(&self.items[self.at(key)?])
    }

    /// `[Installed]` of the design.
    pub(super) fn listed(&self) -> Value {
        let all = self.items.iter().map(|r| r.json(&self.home));
        Value::Array(all.collect())
    }

    /// Fails when one of these places isn't free for the skill `kind`, `id` of `origin`: something
    /// is there, or belongs there.
    pub(super) fn vacant(
        &self,
        spots: &[Spot],
        (kind, id, origin): (Kind, &str, &str),
    ) -> Result<(), Fail> {
        for spot in spots {
            let found = spot.found();
            if found == Found::Other {
                return Err(in_the_way());
            }
            let owner = self.items.iter().find(|r| {
                r.owns(&spot.real(), &self.home)
                    && (found == Found::Folder || r.is_there(&self.home))
            });
            let words = match owner {
                Some(r) if (r.kind, r.id.as_str(), r.origin.as_str()) == (kind, id, origin) => {
                    "This skill is there already. Update it instead"
                }
                Some(_) => "Another skill from CodeMie has this name there. Choose another name",
                None if found == Found::Folder => {
                    "A folder with this name is there, and Connect didn't make it. Choose another name"
                }
                None => continue,
            };
            return Err(Fail::new("bad", words));
        }
        Ok(())
    }

    /// Takes those off the list whose folders are gone and whose place one of these is now.
    pub(super) fn give_up(&mut self, spots: &[Spot]) {
        let home = self.home.clone();
        self.items.retain(|r| {
            let owns = spots.iter().any(|spot| r.owns(&spot.real(), &home));
            !owns || r.is_there(&home)
        });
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
        let mut files = self.files.iter();
        project
            && api::id(&self.key).is_ok()
            && api::id(&self.id).is_ok()
            && check_name(&self.name).is_ok()
            && self.files.contains_key(MAIN)
            && files.all(|(path, print)| (path == MAIN || is_safe(path)) && is_print(print))
    }

    pub(super) fn spots(&self, home: &Path) -> Vec<Spot> {
        let base = self.project.as_deref().unwrap_or(home);
        Spot::all(self.agent, self.scope, base, &self.name)
    }

    /// Its folders that are there, each a real one.
    pub(super) fn there(&self, home: &Path) -> Vec<PathBuf> {
        let spots = self.spots(home).into_iter();
        let there = spots.filter(|spot| spot.found() == Found::Folder);
        there.map(|spot| spot.folder()).collect()
    }

    fn is_there(&self, home: &Path) -> bool {
        !self.there(home).is_empty()
    }

    fn owns(&self, folder: &Path, home: &Path) -> bool {
        self.spots(home).iter().any(|spot| spot.real() == folder)
    }

    /// What became of its files, in all its folders.
    pub(super) fn changed(&self, there: &[PathBuf]) -> Changes {
        let mut all = Changes::default();
        for folder in there {
            let one = changes(folder, &self.files);
            all.edited.extend(one.edited);
            all.gone.extend(one.gone);
        }
        all
    }

    fn state(&self, home: &Path) -> &'static str {
        let there = self.there(home);
        if there.is_empty() {
            return "missing";
        }
        if self.newer {
            return "update";
        }
        let changed = self.changed(&there);
        let whole = changed.edited.is_empty() && changed.gone.is_empty();
        match whole && there.len() == self.spots(home).len() {
            true => "ok",
            false => "edited",
        }
    }

    /// `Installed` of the design.
    fn json(&self, home: &Path) -> Value {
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
            "state": self.state(home),
        })
    }

    /// The facts of the dialog that removes it.
    pub(super) fn leaving(&self, home: &Path, plugin: &str) -> Value {
        /// The most of the user's own things that are named.
        const NAMED: usize = 50;
        let there = self.there(home);
        let known: BTreeSet<&str> = self.files.keys().map(String::as_str).collect();
        let theirs = there
            .iter()
            .flat_map(|folder| others(folder, &self.files, &known));
        let theirs: BTreeSet<String> = theirs.map(|path| words_of(&path)).collect();
        let named: Vec<&String> = theirs.iter().take(NAMED).collect();
        json!({
            "plugin": plugin,
            "kind": self.kind,
            "title": self.title,
            "name": self.name,
            "folders": self.shown(home),
            "files": self.files.len(),
            "edited": self.changed(&there).edited,
            "more": theirs.len() - named.len(),
            "others": named,
            "missing": there.is_empty(),
        })
    }

    /// Its folders, as a dialog names them.
    pub(super) fn shown(&self, home: &Path) -> Vec<String> {
        self.spots(home).iter().map(Spot::shown).collect()
    }

    /// The new copy is on the disk.
    pub(super) fn renew(&mut self, package: &Package) {
        self.title = package.title.clone();
        self.files = package.prints(&self.name);
        self.seen = package.updated.clone();
        self.newer = false;
    }
}
