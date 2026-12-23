//! Whoever can write into a project, a container that has nothing else for one, puts a link in the
//! place of one of its folders while Connect changes a skill: at any moment, and any folder. Where
//! the link leads to, nothing comes, changes or goes.
use super::super::held::{Held, BEFORE};
use super::*;
use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::AtomicUsize;

const SECRET: &str = "nobody in the project knows this";
const OWN: &str = "my own words";
const EDITED: &str = "my words in the author's page";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    Install,
    Update,
    /// The step of an update with this number fails, so all goes back.
    GoBack(usize),
    /// Connect was ended after that step, and looks at the list again.
    Settle(usize),
    Remove,
}

impl Does {
    /// What is the user's in the skill's folder before.
    fn words(self) -> &'static [&'static str] {
        match self {
            Does::Install => &[],
            Does::Remove => &[OWN],
            _ => &[OWN, EDITED],
        }
    }
}

/// Rights and words, by the path.
type All = BTreeMap<PathBuf, (u32, Vec<u8>)>;

fn all_in(at: &Path) -> All {
    fn walk(at: &Path, all: &mut All) {
        let seen = at.symlink_metadata().unwrap();
        let mut holds = Vec::new();
        if seen.is_dir() {
            for entry in fs::read_dir(at).unwrap() {
                walk(&entry.unwrap().path(), all);
            }
        } else if seen.is_file() {
            holds = fs::read(at).unwrap();
        }
        all.insert(at.into(), (seen.permissions().mode(), holds));
    }
    let mut all = All::new();
    walk(at, &mut all);
    all
}

/// All folders below this one, always in one order.
fn folders(at: &Path) -> Vec<PathBuf> {
    let inside = fs::read_dir(at).unwrap().map(|e| e.unwrap().path());
    let mut inside: Vec<PathBuf> = inside.filter(|at| disk::is_folder(at)).collect();
    inside.sort();
    let with = |at: PathBuf| {
        let deeper = folders(&at);
        [at].into_iter().chain(deeper)
    };
    inside.into_iter().flat_map(with).collect()
}

/// Puts a link in the place of `folder`. It leads to `outside`, where the very same files are, so
/// that Connect would know them for its own, and one more.
fn swap(folder: &Path, outside: &Path) {
    fn copy(from: &Path, to: &Path) {
        fs::create_dir(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let at = entry.unwrap().path();
            let to = to.join(at.file_name().unwrap());
            if disk::is_folder(&at) {
                copy(&at, &to);
            } else if at.is_file() {
                fs::write(&to, fs::read(&at).unwrap()).unwrap();
                fs::set_permissions(&to, fs::Permissions::from_mode(0o640)).unwrap();
            }
        }
        fs::set_permissions(to, fs::Permissions::from_mode(0o750)).unwrap();
    }
    copy(folder, outside);
    fs::write(outside.join("secret.md"), SECRET).unwrap();
    let mut moved = folder.as_os_str().to_owned();
    moved.push(".moved");
    fs::rename(folder, moved).unwrap();
    std::os::unix::fs::symlink(outside, folder).unwrap();
}

/// Does that when Connect is about to do the thing with this number. What is outside then comes
/// into the answer.
fn swap_at(
    moment: usize,
    folder: impl Fn() -> PathBuf + 'static,
    outside: &Path,
) -> Rc<RefCell<All>> {
    let was: Rc<RefCell<All>> = Rc::default();
    let (seen, outside, mut now) = (was.clone(), outside.to_path_buf(), 0);
    BEFORE.set(Some(Box::new(move || {
        if now == moment {
            swap(&folder(), &outside);
            *seen.borrow_mut() = all_in(&outside);
        }
        now += 1;
    })));
    was
}

fn package(text: &str) -> Package {
    let about = json!({"name": "Tides", "description": text});
    let files = [("docs/guide.md", text), ("docs/more.md", text)];
    Package::asking("s-1", &about).with(&files)
}

/// A project with the skill in it, and a list that has it.
struct Set {
    project: PathBuf,
    outside: PathBuf,
    shelf: Shelf,
    _dir: tempfile::TempDir,
}

impl Set {
    /// Right before Connect does it.
    fn before(does: Does) -> Set {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let shelf = Shelf::open(root.join("installed.json"), root.join("home"));
        let mut set = Set {
            project: root.join("harbor"),
            outside: root.join("outside"),
            shelf: shelf.unwrap(),
            _dir: dir,
        };
        set.shelf.is_unsaved = true;
        fs::create_dir(&set.project).unwrap();
        if does == Does::Install {
            return set;
        }
        set.installs().unwrap();
        let docs = set.project.join(".claude/skills/tides/docs");
        fs::write(docs.join("own.md"), OWN).unwrap();
        if does.words().contains(&EDITED) {
            fs::write(docs.join("guide.md"), EDITED).unwrap();
        }
        if let Does::Settle(step) = does {
            set.after(step, || resume_unwind(Box::new(())));
            assert!(catch_unwind(AssertUnwindSafe(|| set.updates().is_ok())).is_err());
            set.shelf.steps = None;
        }
        set
    }

    /// `end` says how the step with this number ends.
    fn after(&mut self, step: usize, end: fn() -> bool) {
        let count = AtomicUsize::new(0);
        let step = move || count.fetch_add(1, Ordering::SeqCst) != step || end();
        self.shelf.steps = Some(Arc::new(step));
    }

    fn installs(&mut self) -> Result<Value, Fail> {
        let folder = self.project.join(".claude/skills/tides");
        let choice = Choice {
            name: "tides".into(),
            agent: Agent::Claude,
            scope: Scope::Project,
            folders: vec![folder.display().to_string()],
        };
        let (from, project) = ("https://codemie.example.com", self.project.clone());
        put(
            &mut self.shelf,
            &package("Old"),
            from,
            choice,
            Some(project),
        )
    }

    fn updates(&mut self) -> Result<Value, Fail> {
        let (record, new) = (self.shelf.items[0].clone(), package("New"));
        let stand = record.stand(&self.shelf.home, Some(&new.prints("tides")));
        renew(&mut self.shelf, &new, &record, &stand)
    }

    fn removes(&mut self) -> Result<Value, Fail> {
        let record = self.shelf.items[0].clone();
        let (facts, stand) = record.leaving(&self.shelf.home, "harbor")?;
        let done = remove(&mut self.shelf, &record.key, "harbor", (&facts, &stand))?;
        done.map_err(|_| Fail::of("cancelled"))
    }

    fn does(&mut self, does: Does) -> Result<Value, Fail> {
        match does {
            Does::Install => self.installs(),
            Does::Update => self.updates(),
            Does::GoBack(step) => {
                self.after(step, || false);
                self.updates()
            }
            Does::Settle(_) => {
                self.shelf.settle();
                Ok(self.shelf.listed())
            }
            Does::Remove => self.removes(),
        }
    }
}

/// Does it again and again, with a link in the place of another folder, or from another moment on.
fn nothing_goes_outside(does: Does) {
    let mut calm = Set::before(does);
    let counts: Rc<RefCell<Vec<usize>>> = Rc::default();
    let (seen, project) = (counts.clone(), calm.project.clone());
    BEFORE.set(Some(Box::new(move || {
        seen.borrow_mut().push(folders(&project).len());
    })));
    let done = calm.does(does);
    BEFORE.set(None);
    assert_eq!(done.is_err(), matches!(does, Does::GoBack(_)), "{does:?}");
    let counts = counts.take();
    // A folder is opened, looked into, and changed.
    assert!(counts.len() > 20, "{does:?}: {}", counts.len());
    for (moment, count) in counts.into_iter().enumerate() {
        for which in 0..count {
            let at = format!("{does:?}, folder {which} at {moment}");
            let mut set = Set::before(does);
            let project = set.project.clone();
            let folder = move || folders(&project).swap_remove(which);
            let was = swap_at(moment, folder, &set.outside);
            let _ = set.does(does);
            // And the next look at the list.
            set.shelf.settle();
            BEFORE.set(None);
            assert!(!was.borrow().is_empty(), "{at}: too late");
            assert_eq!(all_in(&set.outside), *was.borrow(), "{at}");
            let inside = all_in(&set.project);
            let has = |words: &str| inside.values().any(|(_, holds)| holds == words.as_bytes());
            assert!(!has(SECRET), "{at}");
            for words in does.words() {
                assert!(has(words), "{at}: {words}");
            }
        }
    }
}

#[test]
fn an_install_never_leaves_the_project() {
    nothing_goes_outside(Does::Install);
}

#[test]
fn an_update_never_leaves_the_project() {
    nothing_goes_outside(Does::Update);
}

/// While the new copy is written, and when the old one has made room.
#[test]
fn an_update_that_goes_back_never_leaves_the_project() {
    nothing_goes_outside(Does::GoBack(2));
    nothing_goes_outside(Does::GoBack(4));
}

/// The new copy was half written, or the old one had made room, or the new one was in its place.
#[test]
fn a_look_after_the_end_never_leaves_the_project() {
    for step in [1, 4, 5] {
        nothing_goes_outside(Does::Settle(step));
    }
}

#[test]
fn a_removal_never_leaves_the_project() {
    nothing_goes_outside(Does::Remove);
}

/// Where a disk has no second names for a file, it is copied, and a long one gives somebody time.
#[test]
fn a_copy_never_leaves_its_folder() {
    // The folder is opened, the file is made, and it gets its mark and its rights.
    for moment in 0..3 {
        let dir = tempfile::tempdir().unwrap();
        let (own, new) = (dir.path().join("own.md"), dir.path().join("new"));
        fs::write(&own, OWN).unwrap();
        fs::set_permissions(&own, fs::Permissions::from_mode(0o600)).unwrap();
        fs::create_dir_all(new.join("docs")).unwrap();
        fs::write(new.join("docs/own.md.yours"), "x").unwrap();
        let held = Held::open(&new).unwrap();
        let (docs, outside) = (new.join("docs"), dir.path().join("outside"));
        let was = swap_at(moment, move || docs.clone(), &outside);
        let _ = held.copy(Path::new("docs/own.md"), &fs::File::open(&own).unwrap());
        BEFORE.set(None);
        assert!(!was.borrow().is_empty(), "{moment}");
        assert_eq!(all_in(&outside), *was.borrow(), "{moment}");
    }
}
