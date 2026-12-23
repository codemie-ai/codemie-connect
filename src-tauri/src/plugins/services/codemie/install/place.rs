//! Where a skill goes on this computer, and how its folder gets there, changes and goes again.
//!
//! In a project everything below the project's folder can be changed by whoever changes the
//! project, so each part of the way has to be a real folder, and that is looked at again each time:
//! a link there, or a junction, and Connect keeps away. Files are written to a fresh folder beside
//! their place, which takes the place when all of them are whole. What was there stands aside until
//! then and comes back when anything fails. Only files Connect wrote are ever deleted.
use super::disk::{is_folder, write_new};
use super::package::MAIN;
use super::*;
use crate::plugins::services::hidden::skill_md_problem;
use crate::plugins::tree::open_plain;
use std::fs;
use std::io::{self, ErrorKind, Read};

/// The coding agents a skill is for.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Copilot,
    Both,
}

/// Every project of the user, or one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    User,
    Project,
}

const CLAUDE: [&str; 2] = [".claude", "skills"];
const COPILOT: [&str; 2] = [".copilot", "skills"];
const GITHUB: [&str; 2] = [".github", "skills"];

/// The place of one skill's folder.
pub(super) struct Spot {
    /// The project's folder, or the user's home.
    base: PathBuf,
    /// The two folders on the way to it.
    way: [&'static str; 2],
    name: String,
    /// Whether it is in a project, where no part of the way may be a link. The user's own
    /// `~/.claude` can be one.
    strict: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Found {
    Nothing,
    Folder,
    /// A link, a file, or something Connect can't look at.
    Other,
}

/// What became of the files Connect wrote into a folder.
#[derive(Default)]
pub(super) struct Changes {
    /// Those with other words in them now.
    pub edited: BTreeSet<String>,
    /// Those that aren't there any more.
    pub gone: BTreeSet<String>,
}

/// The fingerprint of a file.
pub(super) fn sha(bytes: &[u8]) -> String {
    crate::plugins::services::cas::sha_hex(bytes)
}

fn unwritten(e: &io::Error) -> Fail {
    log::info!("[codemie] a skill's folder: {:?}", e.kind());
    match e.kind() {
        ErrorKind::AlreadyExists => Fail::new(
            "bad",
            "Two files of this skill have the same name on your computer. Nothing was changed",
        ),
        _ => Fail::new(
            "server",
            "Connect can't write into the folder of the skills. Nothing was changed",
        ),
    }
}

pub(super) fn in_the_way() -> Fail {
    Fail::new(
        "bad",
        "A link or a file is in the way. Connect puts skills into real folders only",
    )
}

impl Spot {
    /// The places for a skill `name`; `base` is the project's folder, or the user's home. Two that
    /// somebody made one with a link count once, and by the way that has no link.
    pub(super) fn all(agent: Agent, scope: Scope, base: &Path, name: &str) -> Vec<Spot> {
        let ways: &[[&'static str; 2]] = match (agent, scope) {
            (Agent::Both, Scope::User) => &[CLAUDE, COPILOT],
            // Some Copilot apps read the first one of a project too, but not all.
            (Agent::Both, Scope::Project) => &[CLAUDE, GITHUB],
            (Agent::Claude, _) => &[CLAUDE],
            (Agent::Copilot, Scope::User) => &[COPILOT],
            (Agent::Copilot, Scope::Project) => &[GITHUB],
        };
        let mut spots: Vec<Spot> = Vec::new();
        for way in ways {
            let spot = Spot {
                base: base.into(),
                way: *way,
                name: name.into(),
                strict: scope == Scope::Project,
            };
            match spots.iter_mut().find(|same| same.real() == spot.real()) {
                None => spots.push(spot),
                Some(same) if same.found() == Found::Other => *same = spot,
                Some(_) => {}
            }
        }
        spots
    }

    fn holder(&self) -> PathBuf {
        self.base.join(self.way[0]).join(self.way[1])
    }

    pub(super) fn folder(&self) -> PathBuf {
        self.holder().join(&self.name)
    }

    /// The same with the links to its holder followed, to tell whether two are one.
    pub(super) fn real(&self) -> PathBuf {
        let mut at = fs::canonicalize(&self.base).unwrap_or_else(|_| self.base.clone());
        for part in self.way {
            at.push(part);
            // One that isn't there yet leads nowhere else.
            at = fs::canonicalize(&at).unwrap_or(at);
        }
        at.join(&self.name)
    }

    /// The folder as a dialog names it.
    pub(super) fn shown(&self) -> String {
        match self.strict {
            true => self.folder().display().to_string(),
            false => {
                let way = [self.way[0], self.way[1], &self.name];
                format!("~/{}", way.join("/"))
            }
        }
    }

    pub(super) fn found(&self) -> Found {
        let mut at = self.base.clone();
        for part in [None, Some(self.way[0]), Some(self.way[1]), Some(&self.name)] {
            at.extend(part);
            let is_last = part == Some(&self.name);
            let seen = match self.strict || is_last {
                true => fs::symlink_metadata(&at),
                false => fs::metadata(&at),
            };
            match seen {
                Ok(m) if m.is_dir() => {}
                Err(e) if e.kind() == ErrorKind::NotFound => return Found::Nothing,
                _ => return Found::Other,
            }
        }
        Found::Folder
    }

    /// The folder that holds it, made when it isn't there.
    fn made(&self) -> Result<PathBuf, Fail> {
        if !self.strict {
            fs::create_dir_all(self.holder()).map_err(|e| unwritten(&e))?;
            return Ok(self.holder());
        }
        let mut at = self.base.clone();
        for part in [None, Some(self.way[0]), Some(self.way[1])] {
            if let Some(part) = part {
                at.push(part);
                match fs::create_dir(&at) {
                    Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(unwritten(&e)),
                    _ => {}
                }
            }
            if !is_folder(&at) {
                return Err(in_the_way());
            }
        }
        Ok(at)
    }

    /// A name beside the skill's folder that nothing has.
    fn beside(&self) -> PathBuf {
        let name = format!(".connect-{}", uuid::Uuid::new_v4().simple());
        self.holder().join(name)
    }
}

/// A folder with all its files, beside its place and not there for anybody yet. It is gone when
/// this is dropped.
pub(super) struct Fresh {
    at: PathBuf,
}

impl Drop for Fresh {
    fn drop(&mut self) {
        // Nothing but what Connect just wrote is in it; when it took its place, nothing is here.
        let _ = fs::remove_dir_all(&self.at);
    }
}

impl Fresh {
    /// Writes `files`, `SKILL.md` first, each where nothing is yet: two names that this disk holds
    /// for one end it.
    pub(super) fn write(spot: &Spot, files: &[(&str, Cow<'_, [u8]>)]) -> Result<Fresh, Fail> {
        spot.made()?;
        let fresh = Fresh { at: spot.beside() };
        fs::create_dir(&fresh.at).map_err(|e| unwritten(&e))?;
        for (path, bytes) in files {
            let folder = folder_of(&fresh.at, path).ok_or_else(in_the_way)?;
            let name = path.rsplit('/').next().unwrap_or_default();
            write_new(&folder.join(name), bytes).map_err(|e| unwritten(&e))?;
        }
        fresh.checked(files)
    }

    /// Reads `SKILL.md` back: that is what an agent will find under this very name.
    fn checked(self, files: &[(&str, Cow<'_, [u8]>)]) -> Result<Fresh, Fail> {
        let written = files.iter().find(|(path, _)| *path == MAIN);
        let mut there = fs::read_dir(&self.at).map_err(|e| unwritten(&e))?;
        let is_there = there.any(|e| e.is_ok_and(|e| e.file_name() == MAIN));
        let read = content(&self.at.join(MAIN)).filter(|_| is_there);
        let same = written.is_some_and(|(_, bytes)| read.as_deref() == Some(bytes));
        let safe = read
            .as_deref()
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .is_some_and(|text| skill_md_problem(text).is_none());
        match same && safe {
            true => Ok(self),
            false => Err(Fail::new(
                "server",
                "SKILL.md isn't what Connect wrote. Nothing was changed",
            )),
        }
    }
}

/// The real folder a file of `root` stands in, made when it isn't there; `None`: something else is.
fn folder_of(root: &Path, path: &str) -> Option<PathBuf> {
    let mut at = root.to_path_buf();
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    for part in parts {
        at.push(part);
        let _ = fs::create_dir(&at);
        if !is_folder(&at) {
            return None;
        }
    }
    Some(at)
}

/// The file at this path of `root`, when it is one and no part of the way is a link.
fn plain(root: &Path, path: &str) -> Option<PathBuf> {
    let mut at = root.to_path_buf();
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        at.push(part);
        if parts.peek().is_some() && !is_folder(&at) {
            return None;
        }
    }
    at.symlink_metadata()
        .is_ok_and(|m| m.is_file())
        .then_some(at)
}

/// What a file holds. Connect never wrote a longer one, so of such only the beginning.
fn content(file: &Path) -> Option<Vec<u8>> {
    let most = skills_read::LIMIT as u64 + 1;
    let mut bytes = Vec::new();
    let file = open_plain(file).ok()?;
    file.take(most).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// What a file of a skill's folder holds now.
pub(super) fn holds(folder: &Path, path: &str) -> Option<Vec<u8>> {
    content(&plain(folder, path)?)
}

/// What became of the files Connect wrote there, by their fingerprints.
pub(super) fn changes(folder: &Path, prints: &BTreeMap<String, String>) -> Changes {
    let mut changes = Changes::default();
    for (path, print) in prints {
        match plain(folder, path).map(|file| content(&file)) {
            None => changes.gone.insert(path.clone()),
            Some(bytes) if bytes.as_deref().map(sha).as_ref() == Some(print) => continue,
            Some(_) => changes.edited.insert(path.clone()),
        };
    }
    changes
}

/// The file manager's own notes, which are nobody's.
const NOTES: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];

/// What else is in the folder than the files Connect wrote (`ours`), by the paths below it: a file,
/// a link, or a whole folder. One with something of `known` in it, or with a place for that, is
/// looked into instead.
pub(super) fn others(
    folder: &Path,
    ours: &BTreeMap<String, String>,
    known: &BTreeSet<&str>,
) -> Vec<PathBuf> {
    type Known<'a> = BTreeSet<&'a str>;
    fn walk(root: &Path, inside: &Path, known: &Known<'_>, all: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(root.join(inside))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = inside.join(entry.file_name());
            let below = format!("{}/", words_of(&path));
            let first = known.range(below.as_str()..).next();
            let is_known = first.is_some_and(|k| k.starts_with(&below));
            if is_known && is_folder(&root.join(&path)) {
                walk(root, &path, known, all);
            } else if !NOTES.iter().any(|n| entry.file_name() == *n) {
                all.push(path);
            }
        }
    }
    let mut all = Vec::new();
    walk(folder, Path::new(""), known, &mut all);
    // A link or a folder in the place of a file of Connect's is somebody else's.
    let is_ours = |path: &str| ours.contains_key(path) && plain(folder, path).is_some();
    all.retain(|path| !is_ours(&words_of(path)));
    all.sort();
    all
}

/// A path below a skill's folder as the list has it.
pub(super) fn words_of(path: &Path) -> String {
    let parts = path.iter().map(|part| part.to_string_lossy());
    parts.collect::<Vec<_>>().join("/")
}

/// Deletes the files Connect wrote, and then the folders that are empty. What isn't Connect's
/// stays, with the folders around it.
pub(super) fn take_out<'a>(folder: &Path, paths: impl Iterator<Item = &'a str>) -> io::Result<()> {
    let mut done = Ok(());
    let mut folders = BTreeSet::new();
    for path in paths {
        if let Some(file) = plain(folder, path) {
            done = fs::remove_file(file).and(done);
        }
        folders.extend(path.match_indices('/').map(|(end, _)| &path[..end]));
    }
    // A folder comes after the one it is in, so the last ones go first.
    for inside in folders.iter().rev() {
        let parts: Vec<&str> = inside.split('/').collect();
        let up = |n: usize| folder.join(parts[..n].join("/"));
        if (1..=parts.len()).all(|n| is_folder(&up(n))) {
            clear(&up(parts.len()));
        }
    }
    if is_folder(folder) {
        clear(folder);
    }
    done
}

/// Removes a folder in which nothing is, or nothing but the file manager's notes.
fn clear(folder: &Path) {
    let inside: Vec<_> = fs::read_dir(folder).into_iter().flatten().collect();
    let is_note = |e: &io::Result<fs::DirEntry>| {
        let name = e.as_ref().map(|e| e.file_name()).unwrap_or_default();
        NOTES.iter().any(|n| name == *n)
    };
    if inside.iter().all(is_note) {
        for note in inside.into_iter().flatten() {
            let _ = fs::remove_file(note.path());
        }
        let _ = fs::remove_dir(folder);
    }
}

/// A fresh folder in its place, and what was there aside. Unless it is `done`, dropping it brings
/// all of that back.
pub(super) struct Swap {
    spot: Spot,
    aside: Option<PathBuf>,
    placed: bool,
    /// Files of the user that went to the new folder: from where, and to where.
    moved: Vec<(PathBuf, PathBuf)>,
    done: bool,
}

impl Swap {
    /// `over`: Connect's own folder may be there. Looked at now, whatever was so before.
    pub(super) fn put(spot: Spot, fresh: Fresh, over: bool) -> Result<Swap, Fail> {
        let mut swap = Swap {
            aside: None,
            placed: false,
            moved: Vec::new(),
            done: false,
            spot,
        };
        let folder = swap.spot.folder();
        match swap.spot.found() {
            Found::Nothing => {}
            Found::Folder if over => {
                let aside = swap.spot.beside();
                fs::rename(&folder, &aside).map_err(|e| unwritten(&e))?;
                swap.aside = Some(aside);
            }
            _ => return Err(in_the_way()),
        }
        fs::rename(&fresh.at, &folder).map_err(|e| unwritten(&e))?;
        swap.placed = true;
        Ok(swap)
    }

    /// Brings the user's own files along: those they changed as `<file>.yours`, and all that
    /// Connect didn't write. `prints` is what Connect wrote there before, `new` what it wrote now.
    pub(super) fn keep(
        &mut self,
        prints: &BTreeMap<String, String>,
        new: &BTreeMap<String, String>,
    ) -> Result<(), Fail> {
        let Some(aside) = self.aside.clone() else {
            return Ok(());
        };
        for path in changes(&aside, prints).edited {
            self.bring(&aside, Path::new(&path), true)?;
        }
        let known = prints.keys().chain(new.keys()).map(String::as_str);
        for path in others(&aside, prints, &known.collect()) {
            self.bring(&aside, &path, false)?;
        }
        Ok(())
    }

    /// Moves one thing of the user's into the new folder, where nothing has its name.
    fn bring(&mut self, aside: &Path, path: &Path, edited: bool) -> Result<(), Fail> {
        let root = self.spot.folder();
        let words = words_of(path);
        let (folder, name) = match folder_of(&root, &words) {
            Some(folder) => (folder, path.file_name().unwrap_or_default().to_owned()),
            // A file has the name of its folder now.
            None => (root, words.replace('/', "-").into()),
        };
        let called = |n: usize| {
            let mut name = name.clone();
            match n {
                0 => {}
                1 => name.push(".yours"),
                _ => name.push(format!(".yours.{n}")),
            }
            folder.join(name)
        };
        let free = (usize::from(edited)..)
            .map(called)
            .find(|to| to.symlink_metadata().is_err());
        let (from, to) = (aside.join(path), free.unwrap_or_default());
        fs::rename(&from, &to).map_err(|e| unwritten(&e))?;
        self.moved.push((from, to));
        Ok(())
    }

    /// All of it worked: what stood aside goes, as far as Connect wrote it.
    pub(super) fn done(mut self, prints: &BTreeMap<String, String>) {
        self.done = true;
        if let Some(aside) = &self.aside {
            let _ = take_out(aside, prints.keys().map(String::as_str));
        }
    }
}

impl Drop for Swap {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        let back = |(from, to): &(PathBuf, PathBuf)| fs::rename(to, from).is_ok();
        let all_back = self.moved.iter().rev().all(back);
        let folder = self.spot.folder();
        // Only when nothing of the user's is left in it.
        if self.placed && all_back {
            let _ = fs::remove_dir_all(&folder);
        }
        if let Some(aside) = &self.aside {
            if !all_back || fs::rename(aside, &folder).is_err() {
                log::warn!("[codemie] a skill's old folder couldn't be put back");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(folder: &Path) -> BTreeMap<String, String> {
        let nothing = BTreeMap::new();
        let mut all = BTreeMap::new();
        for path in others(folder, &nothing, &BTreeSet::new()) {
            let at = folder.join(&path);
            let name = path.to_string_lossy().into_owned();
            match is_folder(&at) {
                true => all.extend(
                    self::all(&at)
                        .into_iter()
                        .map(|(p, t)| (format!("{name}/{p}"), t)),
                ),
                false => drop(all.insert(name, fs::read_to_string(at).unwrap())),
            }
        }
        all
    }

    fn files<'a>(main: &'a str, more: &[(&'a str, &'a str)]) -> Vec<(&'a str, Cow<'a, [u8]>)> {
        let all = [(MAIN, main)].into_iter().chain(more.iter().copied());
        all.map(|(path, text)| (path, Cow::Borrowed(text.as_bytes())))
            .collect()
    }

    fn prints(files: &[(&str, Cow<'_, [u8]>)]) -> BTreeMap<String, String> {
        files
            .iter()
            .map(|(path, b)| (path.to_string(), sha(b)))
            .collect()
    }

    /// The first of two places was changed already when the second one fails.
    #[test]
    fn what_was_there_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let spot = || Spot::all(Agent::Claude, Scope::User, dir.path(), "tides").remove(0);
        let old = files("old", &[("docs/a.md", "a"), ("b.md", "b")]);
        let new = files("new", &[("docs", "a file now"), ("c.md", "c")]);
        let fresh = Fresh::write(&spot(), &old).unwrap();
        Swap::put(spot(), fresh, false)
            .unwrap()
            .done(&BTreeMap::new());
        let folder = spot().folder();
        fs::write(folder.join("b.md"), "mine").unwrap();
        fs::write(folder.join("docs/own.md"), "own").unwrap();
        fs::write(folder.join("c.md"), "my c").unwrap();
        let before = all(&folder);
        assert_eq!(before.len(), 5);

        let swapped = || {
            let fresh = Fresh::write(&spot(), &new).unwrap();
            let mut swap = Swap::put(spot(), fresh, true).unwrap();
            swap.keep(&prints(&old), &prints(&new)).unwrap();
            swap
        };
        let swap = swapped();
        assert_ne!(all(&folder), before);
        drop(swap);
        assert_eq!(all(&folder), before);
        let beside = || fs::read_dir(folder.parent().unwrap()).unwrap().count();
        assert_eq!(beside(), 1);

        // And when nothing fails, all of the user's is there beside the new files.
        swapped().done(&prints(&old));
        let after = all(&folder);
        for (path, text) in [
            (MAIN, "new"),
            ("docs", "a file now"),
            ("docs-own.md", "own"),
            ("b.md.yours", "mine"),
            ("c.md", "c"),
            ("c.md.yours", "my c"),
        ] {
            assert_eq!(after.get(path).map(String::as_str), Some(text), "{path}");
        }
        assert_eq!((after.len(), beside()), (6, 1));
    }

    /// Whoever made `~/.copilot` a link to `~/.claude` has one place, not two.
    #[cfg(unix)]
    #[test]
    fn two_places_that_are_one_get_one_copy() {
        let dir = tempfile::tempdir().unwrap();
        let both = || Spot::all(Agent::Both, Scope::User, dir.path(), "tides");
        assert_eq!(both().len(), 2);
        fs::create_dir_all(dir.path().join(".claude/skills")).unwrap();
        std::os::unix::fs::symlink(".claude", dir.path().join(".copilot")).unwrap();
        let shown: Vec<String> = both().iter().map(Spot::shown).collect();
        assert_eq!(shown, ["~/.claude/skills/tides"]);
    }

    /// Something that took the place at the last moment stays.
    #[test]
    fn a_place_that_was_taken_meanwhile_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let spot = || Spot::all(Agent::Copilot, Scope::Project, dir.path(), "tides").remove(0);
        let fresh = Fresh::write(&spot(), &files("x", &[])).unwrap();
        fs::create_dir(spot().folder()).unwrap();
        fs::write(spot().folder().join("own.md"), "own").unwrap();
        assert!(Swap::put(spot(), fresh, false).is_err());
        assert_eq!(all(&dir.path().join(".github/skills")).len(), 1);
    }
}
