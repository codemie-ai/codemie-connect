//! How a skill's folder gets there, changes, and goes again.
//!
//! The new copy is written to a folder beside the skill's own, whole, and with everything in it that
//! is the user's: as the same files under a second name, so that the folder in place keeps all of
//! it. Then two folders change their names, and what is left over goes. The list says before each
//! part what Connect is about to do (`Stage`), so when Connect is ended in between, the next look
//! at the list (`settle`) finishes the change or takes it back, just as after a failure.
//!
//! Nothing is deleted but what Connect wrote and what stands in the skill's folder as well, and that
//! is compared right before. All of it happens in the folders that were opened when the change began
//! (`held`).
use super::disk::told;
use super::held::{Held, Id, Thing, What};
use super::package::{folded, Package, MAIN};
use super::place::{clear, holds, is_note, others, plain, print, prints, words_of};
use super::place::{Beside, Place, Reader};
use super::*;
use crate::plugins::services::hidden::skill_md_problem;
use std::cell::OnceCell;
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
    let mut places: Vec<Place> = Vec::new();
    let files = package.files(&record.name);
    shelf.save().map_err(|f| {
        let why = format!("{}. Nothing was changed", f.message);
        Fail::new(f.code, why)
    })?;
    let change = || {
        shelf.did()?;
        let mut fresh = Vec::new();
        for spot in spots {
            places.push(Place::made(spot)?);
            let place = &places[places.len() - 1];
            let new = write(place, id, &files)?;
            shelf.did()?;
            bring(place, &new, &record.files, &next.files)?;
            shelf.did()?;
            fresh.push(new);
        }
        shelf.reach(at, Stage::Ready)?;
        shelf.did()?;
        for (place, new) in places.iter().zip(&fresh) {
            if let Some(folder) = place.folder()? {
                // One may be there, Connect's own.
                if record.files.is_empty() {
                    return Err(taken());
                }
                let left = place.leaves(&folder, Beside::Old, id);
                left.map_err(|e| unwritten(&e))?;
            }
            shelf.did()?;
            let took = place.takes(new, Beside::New, id);
            took.map_err(|e| unwritten(&e))?;
            shelf.did()?;
        }
        Ok(())
    };
    let changed = change();
    match changed {
        Ok(()) => shelf.adopt(at, &places),
        Err(_) => shelf.undo(at, &places),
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
            let all = spots.len();
            let places = spots.into_iter().filter_map(|spot| Place::open(spot).ok());
            let places: Vec<Place> = places.collect();
            let is_waiting = places.iter().any(|place| place.has(Beside::New, &id));
            let is_in = places
                .iter()
                .any(|place| matches!(place.folder(), Ok(Some(_))));
            let has_old = places.iter().any(|place| place.has(Beside::Old, &id));
            match stage {
                // A disk that isn't there now, for one: what is on it can't be told.
                Stage::Ready if !is_waiting && !is_in && !has_old => {}
                Stage::Ready if !is_waiting && is_in => self.adopt(at, &places),
                Stage::Ready if places.len() < all => unmoved(),
                _ => self.undo(at, &places),
            }
        }
    }

    /// All places are taken: the list says so, and what is left of the old copies goes.
    fn adopt(&mut self, at: usize, places: &[Place]) {
        let record = &mut self.items[at];
        let Some(next) = record.next.take() else {
            return;
        };
        let before = std::mem::replace(&mut record.files, next.files);
        (record.title, record.seen, record.newer) = (next.title, next.seen, false);
        let record = record.clone();
        let written = before.values().chain(record.files.values());
        let written: HashSet<&str> = written.map(String::as_str).collect();
        for place in places {
            sweep(self, place, Beside::Old, &next.id, &written);
            let _ = self.did();
        }
        // Those whose folders were gone have lost their place to this one.
        let (home, spots) = (self.home.clone(), record.spots(&self.home));
        self.items.retain(|r| {
            r.key == record.key || !spots.iter().any(|spot| r.owns(&spot.taken(), &home))
        });
        // When this fails, the next look does it again.
        let _ = self.save();
        let _ = self.did();
    }

    /// Takes a change back. What fails is tried again by the next look.
    fn undo(&mut self, at: usize, places: &[Place]) {
        let record = self.items[at].clone();
        let Some(next) = record.next else { return };
        if next.stage == Stage::Ready {
            if !places.iter().all(|place| back(place, &next)) {
                return unmoved();
            }
            let _ = self.did();
            if self.reach(at, Stage::Back).is_err() {
                return;
            }
            let _ = self.did();
        }
        let written = record.files.values().chain(next.files.values());
        let written: HashSet<&str> = written.map(String::as_str).collect();
        for place in places {
            match next.stage {
                // Nobody had it in its place yet: all in it was made just now, some of it not to
                // the end.
                Stage::Writing => {
                    if let Ok(new) = place.other(Beside::New, &next.id) {
                        wipe(&new);
                        let _ = place.drops(Beside::New, &next.id);
                    }
                }
                _ => sweep(self, place, Beside::New, &next.id, &written),
            }
            // A copy that was in its place already can have something of the user's in it by now.
            // Where no old one came back, nobody would find that in a hidden folder.
            if next.stage != Stage::Writing {
                if let Ok(theirs) = place.other(Beside::New, &next.id) {
                    let _ = place.takes(&theirs, Beside::New, &next.id);
                }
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

fn unmoved() {
    log::warn!("[codemie] a skill's old folder couldn't be put back");
}

/// Deletes all that is in a folder.
fn wipe(folder: &Held) {
    for name in folder.names().unwrap_or_default() {
        let name = Path::new(&name);
        let _ = match folder.look(name) {
            Ok(Thing {
                what: What::Folder(inside),
                ..
            }) => {
                inside.iter().for_each(wipe);
                folder.remove_folder(name)
            }
            Ok(it) => folder.remove(name, it.id),
            Err(e) => Err(e),
        };
    }
}

// ------------------------------------------------------------------ the new copy

/// Writes `files` into the new folder, `SKILL.md` first, each where nothing is yet: two names that
/// this disk holds for one end it. Then reads `SKILL.md` back: that is what an agent will find
/// under this very name.
fn write(place: &Place, id: &str, files: &[(&str, Cow<'_, [u8]>)]) -> Result<Held, Fail> {
    let fresh = place.make(Beside::New, id).map_err(|e| unwritten(&e))?;
    for (path, bytes) in files {
        let at = Path::new(path);
        let written = fresh.room_for(at).and_then(|()| fresh.write(at, bytes));
        written.map_err(|e| match e.kind() {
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
    let names = fresh.names().map_err(|e| unwritten(&e))?;
    let is_there = names.iter().any(|name| name == MAIN);
    let read = holds(&fresh, MAIN).filter(|_| is_there);
    let same = written.is_some_and(|(_, bytes)| read.as_deref() == Some(bytes));
    let safe = read
        .as_deref()
        .and_then(|bytes| std::str::from_utf8(bytes).ok())
        .is_some_and(|text| skill_md_problem(text).is_none());
    match same && safe {
        true => Ok(fresh),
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
        folder: &Held,
        old: &BTreeMap<String, String>,
        new: &BTreeMap<String, String>,
    ) -> Own {
        let is_new = |path: &str| {
            let file = plain(folder, path);
            file.is_some_and(|it| new.get(path) == Some(&print(&it)))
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
fn yours(root: &Held, path: &str) -> io::Result<String> {
    let mut name = format!("{path}.yours");
    for n in 2.. {
        if root.is_free(Path::new(&name))? {
            break;
        }
        name = format!("{path}.yours.{n}");
    }
    Ok(name)
}

/// Gives the new folder what is the user's in the old one, which keeps it: what they changed as
/// `<file>.yours`, and all that Connect didn't write.
fn bring(
    place: &Place,
    fresh: &Held,
    old: &BTreeMap<String, String>,
    new: &BTreeMap<String, String>,
) -> Result<(), Fail> {
    let Some(folder) = place.folder()? else {
        return Ok(());
    };
    if old.is_empty() {
        return Err(taken());
    }
    let own = Own::of(&folder, old, new);
    let give = |from: &Path, to: &Path| {
        fresh.room_for(to)?;
        fresh.also(to, &folder, from)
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
    let mut name_of = |path: &PathBuf, clash| {
        let Some(part) = clash else {
            // The disk has the last word on which names are one.
            return match fresh.is_free(path)? {
                true => Ok(path.clone()),
                false => yours(fresh, &words_of(path)).map(PathBuf::from),
            };
        };
        if !names.contains_key(part) {
            names.insert(part, yours(fresh, part)?);
        }
        let rest = path.iter().skip(Path::new(part).iter().count());
        Ok(Path::new(&names[part]).iter().chain(rest).collect())
    };
    for (path, clash) in free.into_iter().chain(clash) {
        let to: io::Result<PathBuf> = name_of(path, clash.as_ref());
        let given = to.and_then(|to| give(path, &to));
        given.map_err(|e| failed(path, &e))?;
    }
    for path in &own.edited {
        let blocked = |e: &io::Error| e.kind() == ErrorKind::NotADirectory;
        let from = Path::new(path);
        let as_yours = |path: &str| give(from, Path::new(&yours(fresh, path)?));
        let given = match as_yours(path) {
            // A file has the name of its folder now.
            Err(e) if blocked(&e) => as_yours(&path.replace('/', "-")),
            given => given,
        };
        given.map_err(|e| failed(from, &e))?;
    }
    Ok(())
}

// ------------------------------------------------------------------ places

/// The old folder is in its place again, and the new one beside it. `false`: that can't be done now.
fn back(place: &Place, next: &Next) -> bool {
    let id = next.id.as_str();
    let Ok(folder) = place.folder() else {
        return false;
    };
    let has_old = place.has(Beside::Old, id);
    // The new one isn't beside its place any more. It is in it, or somebody deleted it: then the old
    // one is where it always was, or it made room already and something else has come there. That
    // stays, and the old one waits.
    let is_next = |folder: &Held| {
        let now = prints(folder, next.files.keys());
        let mut same = now
            .iter()
            .filter(|(path, now)| next.files.get(*path) == Some(now));
        match has_old {
            // Some of its files can have been changed since.
            true => same.next().is_some(),
            false => same.count() == next.files.len(),
        }
    };
    let is_new = |folder: &Held| !place.has(Beside::New, id) && is_next(folder);
    if let Some(new) = folder.filter(is_new) {
        if place.leaves(&new, Beside::New, id).is_err() {
            return false;
        }
    }
    let old = place.other(Beside::Old, id);
    !has_old || old.is_ok_and(|old| place.takes(&old, Beside::Old, id).is_ok())
}

/// Why nothing can be changed in a skill whose last change is neither made nor taken back.
pub(super) fn unsettled(spots: Vec<Spot>, next: &Next) -> Fail {
    let places = spots.into_iter().filter_map(|spot| Place::open(spot).ok());
    let mut hidden = places.filter(|place| place.has(Beside::Old, &next.id));
    let Some(place) = hidden.next() else {
        return Fail::new(
            "server",
            "Connect was ended in an update of this skill and can't take it back now. Nothing was changed. Try again later",
        );
    };
    Fail::new(
        "bad",
        format!(
            "Connect was ended in an update of this skill, and another folder has come to its place since. What was there before is in “{}”. Move one of the two somewhere else, then try again",
            told(&place.spot.named_beside(Beside::Old, &next.id, Reader::Plugin))
        ),
    )
}

/// What stands in the skill's folder, to tell whether something beside it is there too.
struct Kept<'a> {
    folder: &'a Held,
    files: Vec<PathBuf>,
    links: HashSet<PathBuf>,
    ids: HashSet<Id>,
    shas: OnceCell<HashSet<String>>,
}

impl Kept<'_> {
    fn of(folder: &Held) -> Kept<'_> {
        let mut kept = Kept {
            folder,
            files: Vec::new(),
            links: HashSet::new(),
            ids: HashSet::new(),
            shas: OnceCell::new(),
        };
        kept.add(folder, Path::new(""));
        kept
    }

    fn add(&mut self, folder: &Held, at: &Path) {
        for name in folder.names().unwrap_or_default() {
            let path = at.join(&name);
            let Ok(it) = folder.look(Path::new(&name)) else {
                continue;
            };
            match it.what {
                What::Folder(inside) => inside.iter().for_each(|inside| self.add(inside, &path)),
                What::Link(leads) => {
                    self.links.insert(leads);
                }
                _ => {
                    self.ids.insert(it.id);
                    self.files.push(path);
                }
            }
        }
    }

    fn has(&self, it: &Thing) -> bool {
        if let What::Link(leads) = &it.what {
            return self.links.contains(leads);
        }
        if it.id.is_some() && self.ids.contains(&it.id) {
            return true;
        }
        let shas = self.shas.get_or_init(|| {
            let files = self.files.iter().map(|path| self.folder.look(path));
            let shas = files.flatten().map(|it| print(&it));
            // One that can't be read is like no other.
            shas.filter(|sha| !sha.is_empty()).collect()
        });
        shas.contains(&print(it))
    }
}

/// Clears the folder of a change that is over. What Connect wrote (`written`: the fingerprints), or
/// what the skill's folder has too, goes. Anything else is the user's, from the very moment of the
/// change, and moves to the skill's folder. What can't be moved stays, and is named when the skill is
/// removed (`Spot::left_behind`).
fn sweep(shelf: &Shelf, place: &Place, which: Beside, id: &str, written: &HashSet<&str>) {
    let (Ok(left), Ok(folder)) = (place.other(which, id), place.folder()) else {
        return;
    };
    let kept = folder.as_ref().map(Kept::of);
    let is_ours = |path: &Path, it: &Thing| {
        is_note(path, it)
            || kept.as_ref().is_some_and(|kept| kept.has(it))
            || written.contains(print(it).as_str())
    };
    empty(shelf, (&left, Path::new("")), folder.as_ref(), &is_ours);
    let _ = place.drops(which, id);
}

/// The same for one of its folders, which is at `inside`.
fn empty(
    shelf: &Shelf,
    (left, inside): (&Held, &Path),
    folder: Option<&Held>,
    is_ours: &dyn Fn(&Path, &Thing) -> bool,
) {
    for name in left.names().unwrap_or_default() {
        let (name, path) = (Path::new(&name), inside.join(&name));
        let Ok(it) = left.look(name) else {
            continue;
        };
        if let What::Folder(deeper) = &it.what {
            if let Some(deeper) = deeper {
                empty(shelf, (deeper, path.as_path()), folder, is_ours);
            }
            let _ = left.remove_folder(name);
        } else if is_ours(&path, &it) {
            let _ = left.remove(name, it.id);
        } else if let Some(folder) = folder {
            // Without that folder it stays: it would be a skill without `SKILL.md`.
            let go = |to: &Path| {
                folder.room_for(to)?;
                left.rename(name, it.id, folder, to)
            };
            let gone = match go(&path) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    yours(folder, &words_of(&path)).and_then(|to| go(Path::new(&to)))
                }
                gone => gone,
            };
            if gone.is_err() {
                log::warn!("[codemie] something of the user's stays beside a skill's folder");
            }
        }
        let _ = shelf.did();
    }
}

/// Deletes the files Connect wrote, each only when it is still the one with this fingerprint, and
/// then the folders that are empty. What isn't Connect's stays, with the folders around it.
/// `false`: something was another by now, or couldn't be deleted.
pub(super) fn take_out(spot: Spot, files: &BTreeMap<String, String>) -> bool {
    let place = Place::open(spot).ok();
    let folder = place.as_ref().and_then(|place| place.folder().ok()?);
    let (Some(place), Some(folder)) = (&place, folder) else {
        return files.is_empty();
    };
    let mut all = true;
    let mut folders = BTreeSet::new();
    for (path, shown) in files {
        let it = plain(&folder, path).filter(|it| print(it) == *shown);
        all &= it.is_some_and(|it| folder.remove(Path::new(path), it.id).is_ok());
        folders.extend(path.match_indices('/').map(|(end, _)| &path[..end]));
    }
    // A folder comes after the one it is in, so the last ones go first.
    for inside in folders.iter().rev() {
        clear(&folder, Path::new(inside));
    }
    place.clears();
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// Where a disk has no second names for a file, a copy does, and it is told by what it holds.
    #[test]
    fn a_copy_is_the_same_to_kept() {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let (a, b) = (root.join("a"), root.join("b"));
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        fs::write(a.join("own.md"), "own").unwrap();
        fs::write(b.join("other.md"), "other").unwrap();
        let (kept, beside) = (Held::open(&a).unwrap(), Held::open(&b).unwrap());
        let copied = |from: &str, to: &str| {
            let file = fs::File::open(a.join(from)).unwrap();
            beside.copy(Path::new(to), &file).unwrap();
        };
        let has = |name: &str| Kept::of(&kept).has(&beside.look(Path::new(name)).unwrap());
        copied("own.md", "copy.md");
        assert!(has("copy.md") && !has("other.md"));
        // Nobody reads a long one to its end.
        let long = fs::File::create(a.join("long.bin")).unwrap();
        long.set_len(skills_read::LIMIT as u64 + 1).unwrap();
        copied("long.bin", "long.bin");
        assert!(has("long.bin"));
        long.set_len(skills_read::LIMIT as u64 + 2).unwrap();
        assert!(!has("long.bin"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink("x", a.join("way")).unwrap();
            symlink("x", b.join("same")).unwrap();
            symlink("y", b.join("another")).unwrap();
            assert!(has("same") && !has("another"));
        }
    }
}
