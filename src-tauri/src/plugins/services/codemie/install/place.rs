//! Where a skill goes on this computer, and what stands there.
//!
//! In a project everything below the project's folder can be changed by whoever changes the
//! project, so each part of the way has to be a real folder, and that is looked at again each time:
//! a link there, or a junction, and Connect keeps away.
use super::disk::{self, is_folder, told, Looks};
use super::*;
use crate::plugins::tree::open_plain;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom};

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

/// The two folders on the way to a skill, from the project's folder or the user's home.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Way {
    #[serde(rename = ".claude/skills")]
    Claude,
    #[serde(rename = ".copilot/skills")]
    Copilot,
    #[serde(rename = ".github/skills")]
    Github,
}

impl Way {
    /// All that a skill for this agent can go.
    pub(super) fn all(agent: Agent, scope: Scope) -> &'static [Way] {
        match (agent, scope) {
            (Agent::Both, Scope::User) => &[Way::Claude, Way::Copilot],
            // Some Copilot apps read the first one of a project too, but not all.
            (Agent::Both, Scope::Project) => &[Way::Claude, Way::Github],
            (Agent::Claude, _) => &[Way::Claude],
            (Agent::Copilot, Scope::User) => &[Way::Copilot],
            (Agent::Copilot, Scope::Project) => &[Way::Github],
        }
    }

    fn parts(self) -> [&'static str; 2] {
        match self {
            Way::Claude => [".claude", "skills"],
            Way::Copilot => [".copilot", "skills"],
            Way::Github => [".github", "skills"],
        }
    }
}

/// The place of one skill's folder.
pub(super) struct Spot {
    /// The project's folder, or the user's home.
    base: PathBuf,
    pub way: Way,
    name: String,
    /// Whether it is in a project, where no part of the way may be a link. The user's own
    /// `~/.claude` can be one.
    strict: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Found {
    Nothing,
    Folder,
    /// A link or a file.
    Other,
    /// Connect may not look: macOS asks the user about some folders, and they said no.
    Denied,
}

/// A folder beside a skill's own while that one changes: the copy that takes its place, and the one
/// that had it.
#[derive(Clone, Copy, Debug)]
pub(super) enum Beside {
    New,
    Old,
}

impl Spot {
    /// The places for a skill `name` at the end of these ways; `base` is the project's folder, or the
    /// user's home. Two that somebody made one with a link count once, and by the way that has no
    /// link.
    pub(super) fn all(ways: &[Way], scope: Scope, base: &Path, name: &str) -> Vec<Spot> {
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
        let [top, skills] = self.way.parts();
        self.base.join(top).join(skills)
    }

    pub(super) fn folder(&self) -> PathBuf {
        self.holder().join(&self.name)
    }

    /// The same with the links to its holder followed, to tell whether two are one.
    pub(super) fn real(&self) -> PathBuf {
        let mut at = fs::canonicalize(&self.base).unwrap_or_else(|_| self.base.clone());
        for part in self.way.parts() {
            at.push(part);
            // One that isn't there yet leads nowhere else.
            at = fs::canonicalize(&at).unwrap_or(at);
        }
        at.join(&self.name)
    }

    /// The folder as a dialog names it.
    pub(super) fn shown(&self) -> String {
        self.beside_it(&self.name)
    }

    /// What has this name in the folder that holds it, as a dialog names it.
    fn beside_it(&self, name: &str) -> String {
        let [top, skills] = self.way.parts();
        self.words(&[top, skills, name])
    }

    /// A path below the project's folder or the user's home as a dialog names it.
    fn words(&self, parts: &[&str]) -> String {
        match self.strict {
            true => {
                let below: PathBuf = parts.iter().collect();
                self.base.join(below).display().to_string()
            }
            false => format!("~/{}", parts.join("/")),
        }
    }

    /// The first part of the way where no real folder is, and what is there; `None`: all are.
    fn first_other(&self) -> Option<(Vec<&str>, Found)> {
        let [top, skills] = self.way.parts();
        let parts = [top, skills, self.name.as_str()];
        (0..=parts.len()).find_map(|n| {
            let mut at = self.base.clone();
            at.extend(&parts[..n]);
            let seen = match self.strict || n == parts.len() {
                true => fs::symlink_metadata(&at),
                false => fs::metadata(&at),
            };
            let found = match seen {
                Ok(m) if m.is_dir() => return None,
                Ok(_) => Found::Other,
                Err(e) if e.kind() == ErrorKind::NotFound => Found::Nothing,
                Err(e) if e.kind() == ErrorKind::PermissionDenied => Found::Denied,
                Err(_) => Found::Other,
            };
            Some((parts[..n].to_vec(), found))
        })
    }

    pub(super) fn found(&self) -> Found {
        match self.first_other() {
            Some((_, found)) => found,
            // It may be seen from outside and still be shut.
            None => match fs::read_dir(self.folder()) {
                Err(e) if e.kind() == ErrorKind::PermissionDenied => Found::Denied,
                _ => Found::Folder,
            },
        }
    }

    /// Why nothing can be put there, by the name of what is in the way.
    pub(super) fn in_the_way(&self) -> Fail {
        let what = self.first_other().map(|(parts, _)| self.words(&parts));
        let what = what.unwrap_or_else(|| self.shown());
        Fail::new(
            "bad",
            format!(
                "“{}” is in the way: it isn't a folder but a link or a file. Connect puts skills into real folders only",
                told(&what)
            ),
        )
    }

    /// What Connect says when it may not look into it.
    pub(super) fn denied(&self) -> Fail {
        Fail::new(
            "permission",
            format!(
                "Connect may not look into “{}”. Allow it in the privacy settings of your computer, then try again",
                told(&self.shown())
            ),
        )
    }

    /// The folder that holds it, made when it isn't there.
    pub(super) fn made(&self) -> Result<PathBuf, Fail> {
        let unmade = |_| Fail::new("server", "Connect can't make the folder of the skills");
        if !self.strict {
            fs::create_dir_all(self.holder()).map_err(unmade)?;
            return Ok(self.holder());
        }
        let mut at = self.base.clone();
        let [top, skills] = self.way.parts();
        for part in [None, Some(top), Some(skills)] {
            if let Some(part) = part {
                at.push(part);
                match fs::create_dir(&at) {
                    Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(unmade(e)),
                    _ => {}
                }
            }
            if !is_folder(&at) {
                return Err(self.in_the_way());
            }
        }
        Ok(at)
    }

    /// Whether all folders on the way to it are what they have to be, just now.
    pub(super) fn is_open(&self) -> bool {
        self.first_other()
            .is_none_or(|(parts, found)| parts.len() == 3 && found == Found::Nothing)
    }

    /// The folder beside it in the change `id`.
    pub(super) fn beside(&self, which: Beside, id: &str) -> PathBuf {
        self.holder().join(self.called(which, id))
    }

    /// The same as a dialog names it.
    pub(super) fn shown_beside(&self, which: Beside, id: &str) -> String {
        self.beside_it(&self.called(which, id))
    }

    fn called(&self, which: Beside, id: &str) -> String {
        format!("{}{id}-{}", self.begins(which), self.name)
    }

    fn begins(&self, which: Beside) -> &'static str {
        match which {
            Beside::New => ".connect-new-",
            Beside::Old => ".connect-old-",
        }
    }

    /// Folders beside it from a change that isn't on the list any more, as a dialog names them.
    pub(super) fn left_behind(&self) -> Vec<String> {
        if !self.is_open() {
            return Vec::new();
        }
        let ends = format!("-{}", self.name);
        let is_left = |name: &str| {
            let id = [Beside::New, Beside::Old]
                .iter()
                .find_map(|which| name.strip_prefix(self.begins(*which)))
                .and_then(|rest| rest.strip_suffix(&ends));
            id.is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        };
        let names = fs::read_dir(self.holder()).into_iter().flatten().flatten();
        let names = names.map(|e| e.file_name().to_string_lossy().into_owned());
        names
            .filter(|name| is_left(name))
            .map(|name| self.beside_it(&name))
            .collect()
    }
}

/// The fingerprint of these bytes.
pub(super) fn sha(bytes: &[u8]) -> String {
    crate::plugins::services::cas::sha_hex(bytes)
}

/// The fingerprint of a whole file up to the limit. One that gets longer while it is read has none.
fn whole_sha(file: &Path) -> Option<String> {
    let limit = skills_read::LIMIT as u64;
    let mut file = open_plain(file).ok()?.take(limit + 1);
    let mut hash = Sha256::new();
    let mut piece = vec![0; 64 * 1024];
    let mut size = 0;
    loop {
        match file.read(&mut piece).ok()? {
            0 => break,
            n => {
                hash.update(&piece[..n]);
                size += n as u64;
            }
        }
    }
    let hash = hash.finalize();
    (size <= limit).then(|| hash.iter().map(|b| format!("{b:02x}")).collect())
}

/// What tells a file from another one, and from itself after a change. Connect never wrote one
/// over the limit: such a one goes by its size and its date, so that nobody waits for it. One that
/// can't be read is like no other.
pub(super) fn print(file: &Path) -> String {
    match file.symlink_metadata() {
        Ok(m) if m.len() <= skills_read::LIMIT as u64 => whole_sha(file).unwrap_or_default(),
        Ok(m) => print_of_long(&m),
        Err(_) => String::new(),
    }
}

fn print_of_long(file: &fs::Metadata) -> String {
    format!("{} bytes, {:?}", file.len(), file.modified().ok())
}

/// A page of a file in a skill's folder, with what `print` says of the very bytes it is made of.
pub(super) fn page(folder: &Path, path: &str, from: u64) -> Option<(String, Value)> {
    let mut file = open_plain(&plain(folder, path)?).ok()?;
    let seen = file.metadata().ok()?;
    let mut bytes = Vec::new();
    if seen.len() <= skills_read::LIMIT as u64 {
        file.take(skills_read::LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .ok()?;
        return Some((sha(&bytes), disk::page(&bytes, from)));
    }
    // With the rest of a character that begins at the end of the page.
    file.seek(SeekFrom::Start(from)).ok()?;
    file.take(disk::PAGE as u64 + 4)
        .read_to_end(&mut bytes)
        .ok()?;
    let page = disk::page_of(&bytes, from, seen.len(), Looks::of(&bytes));
    Some((print_of_long(&seen), page))
}

/// The file at this path of `root`, when it is one and no part of the way is a link.
pub(super) fn plain(root: &Path, path: &str) -> Option<PathBuf> {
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

/// What a file of a skill's folder holds now. Of one over the limit only the beginning.
pub(super) fn holds(folder: &Path, path: &str) -> Option<Vec<u8>> {
    let most = skills_read::LIMIT as u64 + 1;
    let mut bytes = Vec::new();
    let file = open_plain(&plain(folder, path)?).ok()?;
    file.take(most).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The fingerprints of these files as they are now, without those that are gone.
pub(super) fn prints<'a>(
    folder: &Path,
    paths: impl Iterator<Item = &'a String>,
) -> BTreeMap<String, String> {
    let there = paths.filter_map(|path| Some((path.clone(), print(&plain(folder, path)?))));
    there.collect()
}

/// The file manager's notes.
const NOTES: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];
/// Where Python keeps what it made of the scripts it ran.
const CACHE: &str = "__pycache__";

/// Whether this is something a system leaves behind by itself, which nobody misses: the file
/// manager's notes, and Python's cache when nothing else is in it.
pub(super) fn is_note(at: &Path) -> bool {
    let is_file = |at: &Path| at.symlink_metadata().is_ok_and(|m| m.is_file());
    let is_cached = |at: &Path| {
        let inside = at.parent().and_then(Path::file_name);
        inside.is_some_and(|name| name == CACHE)
            && at.extension().is_some_and(|e| e == "pyc")
            && is_file(at)
    };
    let name = at.file_name().unwrap_or_default();
    if name == CACHE && is_folder(at) {
        let mut inside = fs::read_dir(at).into_iter().flatten();
        return inside.all(|e| e.is_ok_and(|e| is_cached(&e.path())));
    }
    is_cached(at) || (NOTES.iter().any(|n| name == *n) && is_file(at))
}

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
            } else {
                all.push(path);
            }
        }
    }
    let mut all = Vec::new();
    walk(folder, Path::new(""), known, &mut all);
    // A link or a folder in the place of a file of Connect's is somebody else's.
    let is_ours = |path: &str| ours.contains_key(path) && plain(folder, path).is_some();
    all.retain(|path| !is_ours(&words_of(path)) && !is_note(&folder.join(path)));
    all.sort();
    all
}

/// A path below a skill's folder as the list has it.
pub(super) fn words_of(path: &Path) -> String {
    let parts = path.iter().map(|part| part.to_string_lossy());
    parts.collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whoever made `~/.copilot` a link to `~/.claude` has one place, not two.
    #[cfg(unix)]
    #[test]
    fn two_places_that_are_one_get_one_copy() {
        let dir = tempfile::tempdir().unwrap();
        let ways = Way::all(Agent::Both, Scope::User);
        let both = || Spot::all(ways, Scope::User, dir.path(), "tides");
        assert_eq!(both().len(), 2);
        fs::create_dir_all(dir.path().join(".claude/skills")).unwrap();
        std::os::unix::fs::symlink(".claude", dir.path().join(".copilot")).unwrap();
        let shown: Vec<String> = both().iter().map(Spot::shown).collect();
        assert_eq!(shown, ["~/.claude/skills/tides"]);
    }
}
