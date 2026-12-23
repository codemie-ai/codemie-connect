//! Where a skill goes on this computer, and what stands there.
//!
//! In a project everything below the project's folder can be changed by whoever changes the
//! project, so each part of the way has to be a real folder: a link there, or a junction, and Connect
//! keeps away. What it reads and changes there goes through folders that are held (`held`).
use super::disk::{self, told, Looks};
use super::held::{Held, Id, Thing, What};
use super::*;
use sha2::{Digest, Sha256};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};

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

/// Who reads the name of a place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reader {
    /// The user, in a dialog of Connect's: a project's whole path.
    Dialog,
    /// The plugin, in the answer to its call: only the last part of the project's folder.
    Plugin,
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

    /// The folder that a change has just taken. In a project no link was on the way to it, and one that
    /// came since leads to somebody else's.
    pub(super) fn taken(&self) -> PathBuf {
        match self.strict {
            true => self.folder(),
            false => self.real(),
        }
    }

    /// The folder as a dialog names it.
    pub(super) fn shown(&self) -> String {
        self.named(Reader::Dialog)
    }

    /// The folder, in the words for `reader`.
    pub(super) fn named(&self, reader: Reader) -> String {
        self.beside_it(&self.name, reader)
    }

    /// What has this name in the folder that holds it.
    fn beside_it(&self, name: &str, reader: Reader) -> String {
        let [top, skills] = self.way.parts();
        self.words(&[top, skills, name], reader)
    }

    /// A path below the project's folder or the user's home.
    fn words(&self, parts: &[&str], reader: Reader) -> String {
        let below = parts.join("/");
        match (self.strict, reader) {
            (false, _) => format!("~/{below}"),
            (true, Reader::Dialog) => {
                let below: PathBuf = parts.iter().collect();
                self.base.join(below).display().to_string()
            }
            (true, Reader::Plugin) => {
                let folder = self.base.file_name().unwrap_or_default();
                format!("{}/{below}", folder.to_string_lossy())
            }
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
    pub(super) fn in_the_way(&self, reader: Reader) -> Fail {
        let what = self.first_other();
        let what = what.map(|(parts, _)| self.words(&parts, reader));
        let what = what.unwrap_or_else(|| self.named(reader));
        Fail::new(
            "bad",
            format!(
                "“{}” is in the way: it isn't a folder but a link or a file. Connect puts skills into real folders only",
                told(&what)
            ),
        )
    }

    /// What Connect says when it may not look into it.
    pub(super) fn denied(&self, reader: Reader) -> Fail {
        Fail::new(
            "permission",
            format!(
                "Connect may not look into “{}”. Allow it in the privacy settings of your computer, then try again",
                told(&self.named(reader))
            ),
        )
    }

    /// The folder that holds it, opened; `make`: made when it isn't there.
    fn held(&self, make: bool) -> io::Result<Held> {
        let way: PathBuf = self.way.parts().iter().collect();
        if !self.strict {
            return Held::led_to(&self.base.join(way), make);
        }
        let base = Held::open(&self.base)?;
        match make {
            true => base.made(&way),
            false => base.inside(&way),
        }
    }

    /// The folder beside it in the change `id`, in the words for `reader`.
    pub(super) fn named_beside(&self, which: Beside, id: &str, reader: Reader) -> String {
        self.beside_it(&self.called(which, id), reader)
    }

    /// The name of that folder.
    pub(super) fn called(&self, which: Beside, id: &str) -> String {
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
        let names = self.held(false).and_then(|holder| holder.names());
        let names = names.unwrap_or_default().into_iter();
        let ends = format!("-{}", self.name);
        let is_left = |name: &str| {
            let id = [Beside::New, Beside::Old]
                .iter()
                .find_map(|which| name.strip_prefix(self.begins(*which)))
                .and_then(|rest| rest.strip_suffix(&ends));
            id.is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        };
        names
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| is_left(name))
            .map(|name| self.beside_it(&name, Reader::Dialog))
            .collect()
    }
}

/// A place with the folder that holds it, which stays open for all of a change: whatever comes to its
/// path meanwhile, this is the one the change began in.
pub(super) struct Place {
    pub spot: Spot,
    holder: Held,
}

impl Place {
    /// Fails when a part of the way isn't there, or may not be what it is.
    pub(super) fn open(spot: Spot) -> io::Result<Place> {
        let holder = spot.held(false)?;
        Ok(Place { spot, holder })
    }

    /// The same, made when it isn't there.
    pub(super) fn made(spot: Spot) -> Result<Place, Fail> {
        match spot.held(true) {
            Ok(holder) => Ok(Place { spot, holder }),
            Err(e) => Err(match e.kind() {
                ErrorKind::NotADirectory | ErrorKind::NotFound if spot.strict => {
                    spot.in_the_way(Reader::Plugin)
                }
                _ => Fail::new("server", "Connect can't make the folder of the skills"),
            }),
        }
    }

    /// The skill's folder; `None`: nothing is there.
    pub(super) fn folder(&self) -> Result<Option<Held>, Fail> {
        match self.holder.look(Path::new(&self.spot.name)) {
            Ok(Thing {
                what: What::Folder(Some(folder)),
                ..
            }) => Ok(Some(folder)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                Err(self.spot.denied(Reader::Plugin))
            }
            Ok(Thing {
                what: What::Folder(None),
                ..
            }) => Err(self.spot.denied(Reader::Plugin)),
            _ => Err(self.spot.in_the_way(Reader::Plugin)),
        }
    }

    fn beside(&self, which: Beside, id: &str) -> PathBuf {
        self.spot.called(which, id).into()
    }

    pub(super) fn has(&self, which: Beside, id: &str) -> bool {
        self.holder.has_folder(&self.beside(which, id))
    }

    /// The folder beside it in the change `id`.
    pub(super) fn other(&self, which: Beside, id: &str) -> io::Result<Held> {
        self.holder.inside(&self.beside(which, id))
    }

    pub(super) fn make(&self, which: Beside, id: &str) -> io::Result<Held> {
        self.holder.make(&self.beside(which, id))
    }

    /// The skill's folder, which is this one, steps aside.
    pub(super) fn leaves(&self, folder: &Held, which: Beside, id: &str) -> io::Result<()> {
        let to = self.beside(which, id);
        let name = Path::new(&self.spot.name);
        self.holder.rename(name, folder.id(), &self.holder, &to)
    }

    /// This one, which is beside it, takes its place.
    pub(super) fn takes(&self, folder: &Held, which: Beside, id: &str) -> io::Result<()> {
        let from = self.beside(which, id);
        let name = Path::new(&self.spot.name);
        self.holder.rename(&from, folder.id(), &self.holder, name)
    }

    /// Removes the folder beside it when nothing is in it.
    pub(super) fn drops(&self, which: Beside, id: &str) -> io::Result<()> {
        self.holder.remove_folder(&self.beside(which, id))
    }

    /// Removes the skill's own when nothing of anybody's is in it.
    pub(super) fn clears(&self) {
        clear(&self.holder, Path::new(&self.spot.name));
    }
}

/// Removes a folder in which nothing is, or nothing but what a system leaves behind.
pub(super) fn clear(holder: &Held, at: &Path) {
    let Ok(folder) = holder.inside(at) else {
        return;
    };
    // Files by their numbers, and a folder after what is in it.
    let mut notes: Vec<(PathBuf, Option<Id>)> = Vec::new();
    for name in folder.names().unwrap_or_default() {
        match folder.look(Path::new(&name)) {
            Ok(it) if is_note(&at.join(&name), &it) => {
                let What::Folder(Some(cache)) = &it.what else {
                    notes.push((name.into(), Some(it.id)));
                    continue;
                };
                for file in cache.names().unwrap_or_default() {
                    let at = Path::new(&name).join(file);
                    if let Ok(it) = folder.look(&at) {
                        notes.push((at, Some(it.id)));
                    }
                }
                notes.push((name.into(), None));
            }
            _ => return,
        }
    }
    for (note, id) in notes {
        let _ = match id {
            Some(id) => folder.remove(&note, id),
            None => folder.remove_folder(&note),
        };
    }
    let _ = holder.remove_folder(at);
}

/// The fingerprint of these bytes.
pub(super) fn sha(bytes: &[u8]) -> String {
    crate::plugins::services::cas::sha_hex(bytes)
}

/// The fingerprint of a whole file up to the limit. One that gets longer while it is read has none.
fn whole_sha(mut file: &File) -> Option<String> {
    let limit = skills_read::LIMIT as u64;
    file.rewind().ok()?;
    let mut file = file.take(limit + 1);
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
/// can't be read, or is no file, is like no other.
pub(super) fn print(it: &Thing) -> String {
    let What::File(Some(file)) = &it.what else {
        return String::new();
    };
    match file.metadata() {
        Ok(m) if m.len() <= skills_read::LIMIT as u64 => whole_sha(file).unwrap_or_default(),
        Ok(m) => print_of_long(&m),
        Err(_) => String::new(),
    }
}

fn print_of_long(file: &fs::Metadata) -> String {
    format!("{} bytes, {:?}", file.len(), file.modified().ok())
}

/// A page of a file in a skill's folder, with what `print` says of the very bytes it is made of.
pub(super) fn page(folder: &Held, path: &str, from: u64) -> Option<(String, Value)> {
    let mut file = opened(folder, path)?;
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

/// The file at this path of a skill's folder, when it is one.
pub(super) fn plain(folder: &Held, path: &str) -> Option<Thing> {
    let it = folder.look(Path::new(path)).ok()?;
    matches!(it.what, What::File(_)).then_some(it)
}

fn opened(folder: &Held, path: &str) -> Option<File> {
    match plain(folder, path)?.what {
        What::File(file) => file,
        _ => None,
    }
}

/// What a file of a skill's folder holds now. Of one over the limit only the beginning.
pub(super) fn holds(folder: &Held, path: &str) -> Option<Vec<u8>> {
    let most = skills_read::LIMIT as u64 + 1;
    let mut bytes = Vec::new();
    let file = opened(folder, path)?;
    file.take(most).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The fingerprints of these files as they are now, without those that are gone.
pub(super) fn prints<'a>(
    folder: &Held,
    paths: impl Iterator<Item = &'a String>,
) -> BTreeMap<String, String> {
    let there = paths.filter_map(|path| Some((path.clone(), print(&plain(folder, path)?))));
    there.collect()
}

/// The file manager's notes.
const NOTES: [&str; 3] = [".DS_Store", "Thumbs.db", "desktop.ini"];
/// Where Python keeps what it made of the scripts it ran.
const CACHE: &str = "__pycache__";

/// Whether what is at this path of a skill's folder is something a system leaves behind by itself,
/// which nobody misses: the file manager's notes, and Python's cache when nothing else is in it.
pub(super) fn is_note(path: &Path, it: &Thing) -> bool {
    let is_cached = |path: &Path| {
        let inside = path.parent().and_then(Path::file_name);
        inside.is_some_and(|name| name == CACHE) && path.extension().is_some_and(|e| e == "pyc")
    };
    let name = path.file_name().unwrap_or_default();
    match &it.what {
        What::File(_) => is_cached(path) || NOTES.iter().any(|n| name == *n),
        What::Folder(Some(cache)) if name == CACHE => {
            let is_file = |name: &Path| {
                let it = cache.look(name);
                it.is_ok_and(|it| matches!(it.what, What::File(_)))
            };
            let is_ours = |name: &OsString| is_cached(&path.join(name)) && is_file(Path::new(name));
            cache.names().is_ok_and(|names| names.iter().all(is_ours))
        }
        _ => false,
    }
}

/// What else is in the folder than the files Connect wrote (`ours`), by the paths below it: a file,
/// a link, or a whole folder. One with something of `known` in it, or with a place for that, is
/// looked into instead.
pub(super) fn others(
    folder: &Held,
    ours: &BTreeMap<String, String>,
    known: &BTreeSet<&str>,
) -> Vec<PathBuf> {
    type Known<'a> = BTreeSet<&'a str>;
    fn walk(
        holder: &Held,
        inside: &Path,
        (ours, known): (&BTreeMap<String, String>, &Known<'_>),
        all: &mut Vec<PathBuf>,
    ) {
        for name in holder.names().unwrap_or_default() {
            let path = inside.join(&name);
            let words = words_of(&path);
            let below = format!("{words}/");
            let first = known.range(below.as_str()..).next();
            let is_known = first.is_some_and(|k| k.starts_with(&below));
            match holder.look(Path::new(&name)) {
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Ok(it) if is_note(&path, &it) => {}
                Ok(Thing {
                    what: What::Folder(Some(folder)),
                    ..
                }) if is_known => walk(&folder, &path, (ours, known), all),
                // A link or a folder in the place of a file of Connect's is somebody else's.
                Ok(Thing {
                    what: What::File(_),
                    ..
                }) if ours.contains_key(&words) => {}
                _ => all.push(path),
            }
        }
    }
    let mut all = Vec::new();
    walk(folder, Path::new(""), (ours, known), &mut all);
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
