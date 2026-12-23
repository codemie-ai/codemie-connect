//! How a skill's folder gets there, changes, and goes again.
//!
//! The new copy is written to a folder beside the skill's own, whole, and with everything in it that
//! is the user's: as the same files under a second name, so that the folder in place keeps all of
//! it. Then two folders change their names, and what is left over goes. The list says before each
//! part what Connect is about to do (`Stage`), so when Connect is ended in between, the next look
//! at the list (`settle`) finishes the change or takes it back, just as after a failure.
//!
//! Nothing is deleted but what Connect wrote and what stands in the skill's folder as well, and that
//! is compared right before.
use super::disk::{is_folder, mark, told, write_new};
use super::package::{folded, Package, MAIN};
use super::place::{is_note, others, plain, print, prints, words_of, Beside, Found};
use super::*;
use crate::plugins::services::hidden::skill_md_problem;
use crate::plugins::tree::open_plain;
use std::cell::OnceCell;
use std::fs;
use std::io::{self, ErrorKind};

/// How far a change is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    /// The new copies are written beside their places. Nothing else is another.
    Writing,
    /// They are whole. One that isn't beside its place any more has taken it.
    Ready,
    /// It is taken back: the old folders are in their places again.
    Back,
}

/// The copy that is about to take the place of the one on the list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Next {
    /// The id of this change, which is in the names of its folders.
    pub id: String,
    pub stage: Stage,
    pub title: String,
    pub seen: Option<String>,
    pub files: BTreeMap<String, String>,
}

impl Next {
    pub(super) fn of(package: &Package, name: &str) -> Next {
        Next {
            id: uuid::Uuid::new_v4().simple().to_string(),
            stage: Stage::Writing,
            title: package.title.clone(),
            seen: package.updated.clone(),
            files: package.prints(name),
        }
    }
}

fn unwritten(e: &io::Error) -> Fail {
    log::info!("[codemie] a skill's folder: {:?}", e.kind());
    Fail::new(
        "server",
        "Connect can't write into the folder of the skills. Nothing was changed",
    )
}

// ------------------------------------------------------------------ the whole of it

/// Puts `package` into the folders of the record at `at`, whose `next` tells of it. When anything
/// fails, all is as it was.
pub(super) fn written(shelf: &mut Shelf, at: usize, package: &Package) -> Result<(), Fail> {
    let record = shelf.items[at].clone();
    let Some(next) = &record.next else {
        return Err(Fail::of("server"));
    };
    let (id, spots) = (next.id.as_str(), record.spots(&shelf.home));
    let files = package.files(&record.name);
    shelf.save().map_err(|f| {
        let why = format!("{}. Nothing was changed", f.message);
        Fail::new(f.code, why)
    })?;
    let mut change = || {
        shelf.did()?;
        for spot in &spots {
            write(spot, id, &files)?;
            shelf.did()?;
            bring(spot, id, &record.files, &next.files)?;
            shelf.did()?;
        }
        shelf.reach(at, Stage::Ready)?;
        shelf.did()?;
        for spot in &spots {
            leave(spot, id, !record.files.is_empty())?;
            shelf.did()?;
            let (new, folder) = (spot.beside(Beside::New, id), spot.folder());
            fs::rename(new, folder).map_err(|e| unwritten(&e))?;
            shelf.did()?;
        }
        Ok(())
    };
    let changed = change();
    match changed {
        Ok(()) => shelf.adopt(at),
        Err(_) => shelf.undo(at),
    }
    changed
}

impl Shelf {
    fn reach(&mut self, at: usize, stage: Stage) -> Result<(), Fail> {
        if let Some(next) = &mut self.items[at].next {
            next.stage = stage;
        }
        self.save()
    }

    /// Ends what Connect was ended in: a change that took all its places stays, any other goes back.
    pub(super) fn settle(&mut self) {
        for at in (0..self.items.len()).rev() {
            let Some(next) = &self.items[at].next else {
                continue;
            };
            let (id, stage) = (next.id.clone(), next.stage);
            let spots = self.items[at].spots(&self.home);
            let is_there = |spot: &Spot, which| is_folder(&spot.beside(which, &id));
            let is_waiting = spots.iter().any(|spot| is_there(spot, Beside::New));
            let is_in = spots.iter().any(|spot| spot.found() == Found::Folder);
            let has_old = spots.iter().any(|spot| is_there(spot, Beside::Old));
            match stage {
                // A disk that isn't there now, for one: what is on it can't be told.
                Stage::Ready if !is_waiting && !is_in && !has_old => {}
                Stage::Ready if !is_waiting && is_in => self.adopt(at),
                _ => self.undo(at),
            }
        }
    }

    /// All places are taken: the list says so, and what is left of the old copies goes.
    fn adopt(&mut self, at: usize) {
        let record = &mut self.items[at];
        let Some(next) = record.next.take() else {
            return;
        };
        let before = std::mem::replace(&mut record.files, next.files);
        (record.title, record.seen, record.newer) = (next.title, next.seen, false);
        let record = record.clone();
        let written = before.values().chain(record.files.values());
        let written: HashSet<&str> = written.map(String::as_str).collect();
        let spots = record.spots(&self.home);
        for spot in &spots {
            sweep(self, spot, Beside::Old, &next.id, &written);
            let _ = self.did();
        }
        // Those whose folders were gone have lost their place to this one.
        let home = self.home.clone();
        self.items.retain(|r| {
            r.key == record.key || !spots.iter().any(|spot| r.owns(&spot.real(), &home))
        });
        // When this fails, the next look does it again.
        let _ = self.save();
        let _ = self.did();
    }

    /// Takes a change back. What fails is tried again by the next look.
    fn undo(&mut self, at: usize) {
        let record = self.items[at].clone();
        let Some(next) = record.next else { return };
        let spots = self.items[at].spots(&self.home);
        if next.stage == Stage::Ready {
            if !spots.iter().all(|spot| back(spot, &next)) {
                log::warn!("[codemie] a skill's old folder couldn't be put back");
                return;
            }
            let _ = self.did();
            if self.reach(at, Stage::Back).is_err() {
                return;
            }
            let _ = self.did();
        }
        let written = record.files.values().chain(next.files.values());
        let written: HashSet<&str> = written.map(String::as_str).collect();
        for spot in &spots {
            match next.stage {
                // Nobody had it in its place yet: all in it was made just now, some of it not to
                // the end.
                Stage::Writing if spot.is_open() => {
                    let _ = fs::remove_dir_all(spot.beside(Beside::New, &next.id));
                }
                Stage::Writing => {}
                _ => sweep(self, spot, Beside::New, &next.id, &written),
            }
            let _ = self.did();
        }
        self.items[at].next = None;
        if self.items[at].files.is_empty() {
            self.items.remove(at);
        }
        let _ = self.save();
        let _ = self.did();
    }
}

// ------------------------------------------------------------------ the new copy

/// Writes `files` into the new folder, `SKILL.md` first, each where nothing is yet: two names that
/// this disk holds for one end it. Then reads `SKILL.md` back: that is what an agent will find
/// under this very name.
fn write(spot: &Spot, id: &str, files: &[(&str, Cow<'_, [u8]>)]) -> Result<(), Fail> {
    spot.made()?;
    let fresh = spot.beside(Beside::New, id);
    fs::create_dir(&fresh).map_err(|e| unwritten(&e))?;
    for (path, bytes) in files {
        if !spot.is_open() {
            return Err(spot.in_the_way());
        }
        let folder = folder_of(&fresh, Path::new(path)).map_err(|e| unwritten(&e))?;
        let name = path.rsplit('/').next().unwrap_or_default();
        write_new(&folder.join(name), bytes).map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists => Fail::new(
                "bad",
                format!(
                    "“{}” of this skill has the name of another of its files on your computer. Nothing was changed",
                    told(path)
                ),
            ),
            _ => unwritten(&e),
        })?;
    }
    let written = files.iter().find(|(path, _)| *path == MAIN);
    let mut there = fs::read_dir(&fresh).map_err(|e| unwritten(&e))?;
    let is_there = there.any(|e| e.is_ok_and(|e| e.file_name() == MAIN));
    let read = place::holds(&fresh, MAIN).filter(|_| is_there);
    let same = written.is_some_and(|(_, bytes)| read.as_deref() == Some(bytes));
    let safe = read
        .as_deref()
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .is_some_and(|text| skill_md_problem(text).is_none());
    match same && safe {
        true => Ok(()),
        false => Err(Fail::new(
            "server",
            "SKILL.md isn't what Connect wrote. Nothing was changed",
        )),
    }
}

/// Something came where a new skill was to go.
fn taken() -> Fail {
    Fail::new(
        "bad",
        "A folder with this name came there meanwhile, and Connect didn't make it. Choose another name",
    )
}

/// The real folder that the file or folder at this path of `root` stands in, made when it isn't
/// there.
fn folder_of(root: &Path, path: &Path) -> io::Result<PathBuf> {
    let mut at = root.to_path_buf();
    for part in path.parent().into_iter().flatten() {
        at.push(part);
        let _ = fs::create_dir(&at);
        if !is_folder(&at) {
            return Err(ErrorKind::NotADirectory.into());
        }
    }
    Ok(at)
}

/// What is the user's in a skill's folder, seen from a copy that is to take its place.
#[derive(Default)]
pub(super) struct Own {
    /// Files of Connect's with other words in them now.
    pub edited: BTreeSet<String>,
    /// What Connect didn't write, and the part of its path that the new copy uses for something
    /// else.
    others: Vec<(PathBuf, Option<String>)>,
}

impl Own {
    /// `old`: what Connect wrote there; `new`: the files of the new copy. One that is the new file
    /// already is nobody's own: somebody else brought the update, with the project.
    pub(super) fn of(
        folder: &Path,
        old: &BTreeMap<String, String>,
        new: &BTreeMap<String, String>,
    ) -> Own {
        let is_new = |path: &str| {
            let file = plain(folder, path);
            file.is_some_and(|file| new.get(path) == Some(&print(&file)))
        };
        let now = prints(folder, old.keys());
        let edited = now.into_iter().filter(|(path, now)| {
            let is_same = old.get(path) == Some(now) || new.get(path) == Some(now);
            !is_same
        });
        // The files and folders of the new copy as a disk may see them.
        let mut taken: HashMap<String, bool> = HashMap::new();
        for path in new.keys() {
            taken.insert(folded(path), true);
            for (end, _) in path.match_indices('/') {
                taken.insert(folded(&path[..end]), false);
            }
        }
        let clash = |path: &str| {
            let inside = path.match_indices('/').map(|(end, _)| &path[..end]);
            let mut inside = inside.filter(|part| taken.get(&folded(part)) == Some(&true));
            let whole = Some(path).filter(|path| taken.contains_key(&folded(path)));
            inside.next().or(whole).map(str::to_string)
        };
        let known = old.keys().chain(new.keys()).map(String::as_str).collect();
        let others = others(folder, old, &known).into_iter();
        let others = others.filter(|path| !is_new(&words_of(path)));
        Own {
            edited: edited.map(|(path, _)| path).collect(),
            others: others
                .map(|path| {
                    let clash = clash(&words_of(&path));
                    (path, clash)
                })
                .collect(),
        }
    }

    /// What gets another name because the author uses the one it has.
    pub(super) fn aside(&self) -> BTreeSet<String> {
        let aside = self.others.iter().filter_map(|(_, clash)| clash.clone());
        aside.collect()
    }
}

/// `path` with `.yours` behind it, or with a number too: a name nothing has in `root`.
fn yours(root: &Path, path: &str) -> String {
    let names = (1..).map(|n| match n {
        1 => format!("{path}.yours"),
        _ => format!("{path}.yours.{n}"),
    });
    let mut free = names.filter(|name| root.join(name).symlink_metadata().is_err());
    free.next().unwrap_or_default()
}

/// Gives the new folder what is the user's in the old one, which keeps it: what they changed as
/// `<file>.yours`, and all that Connect didn't write.
fn bring(
    spot: &Spot,
    id: &str,
    old: &BTreeMap<String, String>,
    new: &BTreeMap<String, String>,
) -> Result<(), Fail> {
    let (folder, fresh) = (spot.folder(), spot.beside(Beside::New, id));
    match spot.found() {
        Found::Folder if old.is_empty() => return Err(taken()),
        Found::Folder => {}
        Found::Nothing => return Ok(()),
        Found::Denied => return Err(spot.denied()),
        Found::Other => return Err(spot.in_the_way()),
    }
    let own = Own::of(&folder, old, new);
    let give = |from: &Path, to: &Path| {
        folder_of(&fresh, to)?;
        also(spot, (&folder, from), (&fresh, to))
    };
    let failed = |path: &Path, e: &io::Error| {
        log::info!(
            "[codemie] the user's own in a skill's folder: {:?}",
            e.kind()
        );
        let words = told(&words_of(path));
        let why =
            format!("Connect can't bring “{words}” along to the new copy. Nothing was changed");
        Fail::new("server", why)
    };
    // Those that keep their names go first, so that no other gets one of them.
    let (free, clash): (Vec<_>, Vec<_>) = own.others.iter().partition(|(_, clash)| clash.is_none());
    let mut names: BTreeMap<&String, String> = BTreeMap::new();
    for (path, clash) in free.into_iter().chain(clash) {
        let to = match clash {
            // The disk has the last word on which names are one.
            None if fresh.join(path).symlink_metadata().is_err() => path.clone(),
            None => yours(&fresh, &words_of(path)).into(),
            Some(part) => {
                let name = names.entry(part).or_insert_with(|| yours(&fresh, part));
                let rest = path.iter().skip(Path::new(part).iter().count());
                Path::new(name).iter().chain(rest).collect()
            }
        };
        give(path, &to).map_err(|e| failed(path, &e))?;
    }
    for path in &own.edited {
        let blocked = |e: &io::Error| e.kind() == ErrorKind::NotADirectory;
        let from = Path::new(path);
        let to = yours(&fresh, path);
        let given = match give(from, Path::new(&to)) {
            // A file has the name of its folder now.
            Err(e) if blocked(&e) => give(from, Path::new(&yours(&fresh, &path.replace('/', "-")))),
            given => given,
        };
        given.map_err(|e| failed(from, &e))?;
    }
    Ok(())
}

/// Whether `root` and each folder between it and what is at `path` below it is a real one, just now.
/// Whoever can write into a project can put a link in the place of one at any moment.
fn is_real(root: &Path, path: &Path) -> bool {
    let mut up = path.ancestors().skip(1);
    is_folder(root) && up.all(|inside| is_folder(&root.join(inside)))
}

/// Makes the path `to` of one folder the same as the path `from` of another, which stays. A file is
/// the same one under a second name, so that not even a word is lost that goes into it while the
/// folders change; where a disk can't do that, a copy. The way is looked at again for each.
fn also(
    spot: &Spot,
    (folder, from): (&Path, &Path),
    (fresh, to): (&Path, &Path),
) -> io::Result<()> {
    if !(spot.is_open() && is_real(folder, from) && is_real(fresh, to)) {
        return Err(ErrorKind::NotADirectory.into());
    }
    let (there, here) = (folder.join(from), fresh.join(to));
    let seen = there.symlink_metadata()?;
    if seen.is_dir() {
        fs::create_dir(&here)?;
        for entry in fs::read_dir(&there)? {
            let name = entry?.file_name();
            also(spot, (folder, &from.join(&name)), (fresh, &to.join(&name)))?;
        }
        return fs::set_permissions(here, seen.permissions());
    }
    if seen.is_symlink() {
        return link_like(&there, &here);
    }
    if fs::hard_link(&there, &here).is_ok() {
        return Ok(());
    }
    copied(&there, &here)
}

fn copied(from: &Path, to: &Path) -> io::Result<()> {
    let mut file = open_plain(from)?;
    let seen = file.metadata()?;
    let mut copy = super::disk::create(to)?;
    io::copy(&mut file, &mut copy)?;
    // A long file is told by its size and its date (`print`).
    let _ = seen.modified().and_then(|date| copy.set_modified(date));
    drop(copy);
    mark(to)?;
    fs::set_permissions(to, seen.permissions())
}

#[cfg(unix)]
fn link_like(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

#[cfg(windows)]
fn link_like(from: &Path, to: &Path) -> io::Result<()> {
    let leads = fs::read_link(from)?;
    match from.metadata().is_ok_and(|m| m.is_dir()) {
        true => std::os::windows::fs::symlink_dir(leads, to),
        false => std::os::windows::fs::symlink_file(leads, to),
    }
}

// ------------------------------------------------------------------ places

/// The folder in place steps aside. `over`: one may be there, Connect's own.
fn leave(spot: &Spot, id: &str, over: bool) -> Result<(), Fail> {
    match spot.found() {
        Found::Nothing => Ok(()),
        Found::Folder if over => {
            let aside = spot.beside(Beside::Old, id);
            fs::rename(spot.folder(), aside).map_err(|e| unwritten(&e))
        }
        Found::Folder => Err(taken()),
        Found::Denied => Err(spot.denied()),
        Found::Other => Err(spot.in_the_way()),
    }
}

/// The old folder is in its place again, and the new one beside it. `false`: that can't be done now.
fn back(spot: &Spot, next: &Next) -> bool {
    let beside = |which| spot.beside(which, &next.id);
    let (new, old) = (beside(Beside::New), beside(Beside::Old));
    let folder = spot.folder();
    if !spot.is_open() {
        return false;
    }
    // The new one isn't beside its place any more. It is in it, or somebody deleted it: then the old
    // one is where it always was, or it made room already and something else has come there. That
    // stays, and the old one waits.
    let is_next = || {
        let now = prints(&folder, next.files.keys());
        let mut same = now
            .iter()
            .filter(|(path, now)| next.files.get(*path) == Some(now));
        match is_folder(&old) {
            // Some of its files can have been changed since.
            true => same.next().is_some(),
            false => same.count() == next.files.len(),
        }
    };
    let is_in = !is_folder(&new) && is_folder(&folder) && is_next();
    if is_in && fs::rename(&folder, &new).is_err() {
        return false;
    }
    !is_folder(&old) || fs::rename(&old, &folder).is_ok()
}

/// Why nothing can be changed in a skill whose last change is neither made nor taken back.
pub(super) fn unsettled(spots: &[Spot], next: &Next) -> Fail {
    let mut hidden = spots
        .iter()
        .filter(|spot| is_folder(&spot.beside(Beside::Old, &next.id)));
    let Some(spot) = hidden.next() else {
        return Fail::new(
            "server",
            "Connect was ended in an update of this skill and can't take it back now. Nothing was changed. Try again later",
        );
    };
    Fail::new(
        "bad",
        format!(
            "Connect was ended in an update of this skill, and another folder has come to its place since. What was there before is in “{}”. Move one of the two somewhere else, then try again",
            told(&spot.shown_beside(Beside::Old, &next.id))
        ),
    )
}

/// What stands in the skill's folder, to tell whether something beside it is there too.
struct Kept {
    root: PathBuf,
    files: Vec<PathBuf>,
    links: HashSet<PathBuf>,
    #[cfg(unix)]
    ids: HashSet<(u64, u64)>,
    shas: OnceCell<HashSet<String>>,
}

impl Kept {
    fn of(root: PathBuf) -> Kept {
        let (files, _) = below(&root);
        let links = files
            .iter()
            .filter_map(|f| fs::read_link(root.join(f)).ok());
        Kept {
            links: links.collect(),
            #[cfg(unix)]
            ids: files.iter().filter_map(|f| id_of(&root.join(f))).collect(),
            shas: OnceCell::new(),
            files,
            root,
        }
    }

    fn has(&self, at: &Path) -> bool {
        if let Ok(leads) = fs::read_link(at) {
            return self.links.contains(&leads);
        }
        #[cfg(unix)]
        if id_of(at).is_some_and(|id| self.ids.contains(&id)) {
            return true;
        }
        let shas = self.shas.get_or_init(|| {
            let shas = self.files.iter().map(|f| print(&self.root.join(f)));
            // One that can't be read is like no other.
            shas.filter(|sha| !sha.is_empty()).collect()
        });
        shas.contains(&print(at))
    }
}

#[cfg(unix)]
fn id_of(file: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let seen = file.symlink_metadata().ok()?;
    Some((seen.dev(), seen.ino()))
}

/// Every file and link below a folder, and every folder after those in it; no link is followed.
fn below(root: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut all = Default::default();
    walk(root, Path::new(""), &mut all);
    all
}

fn walk(root: &Path, inside: &Path, all: &mut (Vec<PathBuf>, Vec<PathBuf>)) {
    let entries = fs::read_dir(root.join(inside)).into_iter().flatten();
    for entry in entries.flatten() {
        let path = inside.join(entry.file_name());
        // A folder that became a link just now can lead to all of the disk.
        if !is_real(root, &path) {
            return;
        }
        match is_folder(&root.join(&path)) {
            true => {
                walk(root, &path, all);
                all.1.push(path);
            }
            false => all.0.push(path),
        }
    }
}

/// Clears the folder of a change that is over. What Connect wrote (`written`: the fingerprints), or
/// what the skill's folder has too, goes. Anything else is the user's, from the very moment of the
/// change, and moves to the skill's folder. What can't be moved stays, and is named when the skill is
/// removed (`Spot::left_behind`).
fn sweep(shelf: &Shelf, spot: &Spot, which: Beside, id: &str, written: &HashSet<&str>) {
    let (left, folder) = (spot.beside(which, id), spot.folder());
    // Asked right before each change: looking at the files takes a while.
    let is_there = |path: &Path| spot.is_open() && is_real(&left, path);
    if !(spot.is_open() && is_folder(&left)) {
        return;
    }
    let kept = Kept::of(folder.clone());
    let (files, folders) = below(&left);
    let _ = shelf.did();
    for path in files {
        let at = left.join(&path);
        let is_ours = is_note(&at) || kept.has(&at) || written.contains(print(&at).as_str());
        let _ = shelf.did();
        if is_ours {
            if is_there(&path) {
                let _ = fs::remove_file(at);
            }
            continue;
        }
        // Without its folder it would be a skill without `SKILL.md`.
        if !is_folder(&folder) {
            continue;
        }
        let words = words_of(&path);
        let to = match folder.join(&path).symlink_metadata() {
            Err(_) => path.clone(),
            Ok(_) => yours(&folder, &words).into(),
        };
        let moved = folder_of(&folder, &to).and_then(|holder| match is_there(&path) {
            true => fs::rename(at, holder.join(to.file_name().unwrap_or_default())),
            false => Err(ErrorKind::NotADirectory.into()),
        });
        if moved.is_err() {
            log::warn!("[codemie] something of the user's stays beside a skill's folder");
        }
    }
    for inside in folders {
        if is_there(&inside) {
            let _ = fs::remove_dir(left.join(inside));
        }
    }
    if spot.is_open() {
        let _ = fs::remove_dir(left);
    }
}

/// Deletes the files Connect wrote, each only when it is still the one with this fingerprint, and
/// then the folders that are empty. What isn't Connect's stays, with the folders around it.
/// `false`: something was another by now, or couldn't be deleted.
pub(super) fn take_out(spot: &Spot, files: &BTreeMap<String, String>) -> bool {
    let folder = spot.folder();
    let mut all = true;
    let mut folders = BTreeSet::new();
    for (path, shown) in files {
        let is_it = |file: &PathBuf| print(file) == *shown && spot.found() == Found::Folder;
        let file = plain(&folder, path).filter(is_it);
        all &= file.is_some_and(|file| fs::remove_file(file).is_ok());
        folders.extend(path.match_indices('/').map(|(end, _)| &path[..end]));
    }
    // A folder comes after the one it is in, so the last ones go first.
    for inside in folders.iter().rev() {
        let parts: Vec<&str> = inside.split('/').collect();
        let up = |n: usize| folder.join(parts[..n].join("/"));
        if spot.found() == Found::Folder && (1..=parts.len()).all(|n| is_folder(&up(n))) {
            clear(&up(parts.len()));
        }
    }
    if spot.found() == Found::Folder {
        clear(&folder);
    }
    all
}

/// Removes a folder in which nothing is, or nothing but what a system leaves behind.
fn clear(folder: &Path) {
    let inside = fs::read_dir(folder).into_iter().flatten().flatten();
    let inside: Vec<PathBuf> = inside.map(|e| e.path()).collect();
    if !inside.iter().all(|at| is_note(at)) {
        return;
    }
    for note in inside {
        if is_folder(&note) {
            for cached in fs::read_dir(&note).into_iter().flatten().flatten() {
                let _ = fs::remove_file(cached.path());
            }
            let _ = fs::remove_dir(note);
        } else {
            let _ = fs::remove_file(note);
        }
    }
    let _ = fs::remove_dir(folder);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where a disk has no second names for a file, a copy does, and it is told by what it holds.
    #[test]
    fn a_copy_is_the_same_to_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(a.join("own.md"), "own").unwrap();
        copied(&a.join("own.md"), &b.join("copy.md")).unwrap();
        fs::write(b.join("other.md"), "other").unwrap();
        let kept = Kept::of(a.clone());
        assert!(kept.has(&b.join("copy.md")));
        assert!(!kept.has(&b.join("other.md")));
        // Never over another one.
        assert!(copied(&b.join("other.md"), &a.join("own.md")).is_err());
        // Nobody reads a long one to its end.
        let long = fs::File::create(a.join("long.bin")).unwrap();
        long.set_len(skills_read::LIMIT as u64 + 1).unwrap();
        copied(&a.join("long.bin"), &b.join("long.bin")).unwrap();
        assert!(Kept::of(a.clone()).has(&b.join("long.bin")));
        long.set_len(skills_read::LIMIT as u64 + 2).unwrap();
        assert!(!Kept::of(a.clone()).has(&b.join("long.bin")));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("x", a.join("way")).unwrap();
            std::os::unix::fs::symlink("x", b.join("same")).unwrap();
            std::os::unix::fs::symlink("y", b.join("another")).unwrap();
            let kept = Kept::of(a.clone());
            assert!(kept.has(&b.join("same")) && !kept.has(&b.join("another")));
            assert!(copied(&a.join("way"), &b.join("no")).is_err());
        }
    }

    /// Of a folder that is a link nothing is listed, however far it leads.
    #[cfg(unix)]
    #[test]
    fn nothing_is_listed_behind_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let (root, away) = (dir.path().join("root"), dir.path().join("away"));
        fs::create_dir_all(root.join("docs/deep")).unwrap();
        fs::create_dir_all(away.join("deep")).unwrap();
        fs::write(root.join("docs/deep/a.md"), "a").unwrap();
        assert!(is_real(&root, Path::new("docs/deep/a.md")));
        assert_eq!(below(&root).0, [PathBuf::from("docs/deep/a.md")]);
        fs::rename(root.join("docs"), dir.path().join("docs")).unwrap();
        std::os::unix::fs::symlink(&away, root.join("docs")).unwrap();
        assert!(!is_real(&root, Path::new("docs/deep/a.md")));
        assert!(!is_real(&root, Path::new("docs/deep")));
        assert!(is_real(&root, Path::new("docs")));
        // The link itself is one thing in the folder.
        assert_eq!(below(&root).0, [PathBuf::from("docs")]);
        // It became one after it was seen as a folder.
        let mut all = Default::default();
        walk(&root, Path::new("docs"), &mut all);
        assert_eq!(all, Default::default());
    }
}
