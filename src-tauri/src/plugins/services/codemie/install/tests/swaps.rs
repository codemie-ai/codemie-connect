//! Whoever can write into a project, a container that has nothing else for one, puts a link in the
//! place of a folder or a file while Connect changes a skill: right before anything it does, and on
//! the way to that. Where the link leads to, nothing comes, changes or goes.
use super::super::held::{Held, BEFORE};
use super::*;
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::atomic::AtomicUsize;

const SECRET: &str = "nobody in the project knows this";
const OWN: &str = "my own words";
const EDITED: &str = "my words in the author's page";
/// The place of the second agent.
const SECOND: &str = ".github/skills/tides";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Does {
    Install,
    Update,
    /// Connect was ended after the step of an update with this number, and looks at the list again. A
    /// step that fails is taken back in the same way.
    Settle(usize),
    /// An update for both agents. The old folder of the second place has made room when it fails, so
    /// both go back.
    GoBack,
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

/// A folder without a link on the way to it.
fn temporary() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(dir.path()).unwrap();
    (dir, root)
}

/// Rights and words, by the path.
type All = BTreeMap<PathBuf, (u32, Vec<u8>)>;
/// What a yes does.
type Yes = Box<dyn FnOnce(&mut Set) -> Result<Value, Fail>>;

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

/// The folders from the one that is held up to the project, without the project.
fn way(project: &Path, held: &Held) -> Vec<PathBuf> {
    let is_it = |at: &PathBuf| {
        let seen = at.symlink_metadata().unwrap();
        held.id() == Some((seen.dev(), seen.ino()))
    };
    let folder = folders(project).into_iter().find(is_it);
    let up = folder.iter().flat_map(|at| at.ancestors());
    let up = up.take_while(|at| *at != project);
    up.map(PathBuf::from).collect()
}

fn moved(at: &Path) {
    let mut moved = at.as_os_str().to_owned();
    moved.push(".moved");
    fs::rename(at, moved).unwrap();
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
    moved(folder);
    symlink(outside, folder).unwrap();
}

/// The same for a file: its link leads to the secret.
fn swap_file(file: &Path, outside: &Path) {
    fs::create_dir(outside).unwrap();
    fs::write(outside.join("secret.md"), SECRET).unwrap();
    moved(file);
    symlink(outside.join("secret.md"), file).unwrap();
}

#[derive(Clone, Copy, Debug)]
enum What {
    /// One on the way to where Connect is about to do something. For what it does then it is the same
    /// which one, so it is another each time.
    Folder,
    /// The very file it is about, when the last thing was about it too: before that, a link there is
    /// one that was there all the time.
    File,
}

/// Swaps it when Connect is about to do the thing with this number. What is outside then comes into
/// the answer.
fn swap_at(moment: usize, what: What, project: &Path, outside: &Path) -> Rc<RefCell<All>> {
    let was: Rc<RefCell<All>> = Rc::default();
    let (project, outside) = (project.to_path_buf(), outside.to_path_buf());
    let (seen, mut now) = (was.clone(), 0);
    BEFORE.set(Some(Box::new(move |held: &Held, name: &OsStr| {
        if now == moment {
            let way = way(&project, held);
            match what {
                What::Folder => swap(&way[moment % way.len()], &outside),
                What::File => swap_file(&way[0].join(name), &outside),
            }
            *seen.borrow_mut() = all_in(&outside);
        }
        now += 1;
    })));
    was
}

/// What can be swapped before each thing that `work` does. With two places it is only from when the
/// second one is empty until the old folder is back there: the rest is as with one.
fn moments(project: &Path, work: impl FnOnce()) -> Vec<Vec<What>> {
    let all: Rc<RefCell<Vec<Vec<What>>>> = Rc::default();
    let (seen, project, mut last) = (all.clone(), project.to_path_buf(), None);
    BEFORE.set(Some(Box::new(move |held: &Held, name: &OsStr| {
        let way = way(&project, held);
        if project.join(SECOND).exists() {
            return seen.borrow_mut().push(Vec::new());
        }
        let folder = way.first().map(|_| What::Folder);
        let file = way.first().map(|at| at.join(name));
        let file = file.filter(|at| at.symlink_metadata().is_ok_and(|m| m.is_file()));
        let again = file.is_some() && file == last;
        last = file;
        let both = folder.into_iter().chain(again.then_some(What::File));
        seen.borrow_mut().push(both.collect());
    })));
    work();
    BEFORE.set(None);
    all.take()
}

fn package(text: &str) -> Package {
    let about = json!({"name": "Tides", "description": text});
    Package::asking("s-1", &about).with(&[("docs/guide.md", text)])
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
        let (dir, root) = temporary();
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
        let agent = match does {
            Does::GoBack => Agent::Both,
            _ => Agent::Claude,
        };
        set.installs(agent, Scope::Project).unwrap();
        let docs = set.project.join(".claude/skills/tides/docs");
        fs::write(docs.join("own.md"), OWN).unwrap();
        if does.words().contains(&EDITED) {
            fs::write(docs.join("guide.md"), EDITED).unwrap();
        }
        if let Does::Settle(step) = does {
            let count = AtomicUsize::new(0);
            set.shelf.steps = Some(Arc::new(move || {
                match count.fetch_add(1, Ordering::SeqCst) == step {
                    true => resume_unwind(Box::new(())),
                    false => true,
                }
            }));
            let update = set.asked(Does::Update);
            assert!(catch_unwind(AssertUnwindSafe(|| update(&mut set).is_ok())).is_err());
            set.shelf.steps = None;
        }
        set
    }

    /// For both agents only in the project.
    fn installs(&mut self, agent: Agent, scope: Scope) -> Result<Value, Fail> {
        let folder = |way: &str| match scope {
            Scope::User => format!("~/{way}/skills/tides"),
            Scope::Project => {
                let folder = self.project.join(way).join("skills/tides");
                folder.display().to_string()
            }
        };
        let folders = match agent {
            Agent::Both => vec![folder(".claude"), folder(".github")],
            _ => vec![folder(".claude")],
        };
        let choice = Choice {
            name: "tides".into(),
            agent,
            scope,
            folders,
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

    /// What is done when the user says yes to what stands there now.
    fn asked(&self, does: Does) -> Yes {
        let (home, record) = (&self.shelf.home, self.shelf.items.first().cloned());
        match (does, record) {
            (Does::Update, Some(record)) => {
                let new = package("New");
                let stand = record.stand(home, Some(&new.prints("tides")));
                Box::new(move |set| renew(&mut set.shelf, &new, &record, &stand))
            }
            (Does::GoBack, _) => {
                let update = self.asked(Does::Update);
                let second = self.project.join(SECOND);
                Box::new(move |set| {
                    set.shelf.steps = Some(Arc::new(move || second.exists()));
                    let done = update(set);
                    set.shelf.steps = None;
                    done
                })
            }
            (Does::Remove, Some(record)) => {
                let (facts, stand) = record.leaving(home, "harbor").unwrap();
                Box::new(move |set| {
                    let shown = (&facts, &stand);
                    let done = remove(&mut set.shelf, &record.key, "harbor", shown)?;
                    done.map_err(|_| Fail::of("cancelled"))
                })
            }
            (Does::Settle(_), _) => Box::new(|set| {
                set.shelf.settle();
                Ok(Value::Null)
            }),
            _ => Box::new(|set| set.installs(Agent::Claude, Scope::Project)),
        }
    }
}

fn has(all: &All, words: &str) -> bool {
    all.values().any(|(_, holds)| holds == words.as_bytes())
}

/// Does it again and again, each time with a link in the way of the next thing.
fn nothing_goes_outside(does: Does) {
    let mut calm = Set::before(does);
    let (project, asked) = (calm.project.clone(), calm.asked(does));
    let mut moments = moments(&project, || {
        let done = asked(&mut calm);
        assert_eq!(done.is_err(), does == Does::GoBack, "{does:?}");
    });
    // A folder is opened, looked into, and changed.
    assert!(moments.len() > 20, "{does:?}: {}", moments.len());
    if !matches!(does, Does::Update | Does::Remove) {
        // These two do all that is done with a file.
        let only = |what: &What| matches!(what, What::Folder);
        moments.iter_mut().for_each(|all| all.retain(only));
    }
    let runs = moments.iter().flatten().count();
    println!("RUNS {does:?}: {runs}");
    assert!(runs > 10, "{does:?}: {runs}");
    for (moment, what) in moments.into_iter().enumerate() {
        for what in what {
            let at = format!("{does:?}, {what:?} at {moment}");
            let mut set = Set::before(does);
            let asked = set.asked(does);
            let was = swap_at(moment, what, &set.project, &set.outside);
            let _ = asked(&mut set);
            // And the next look at the list.
            set.shelf.settle();
            BEFORE.set(None);
            assert!(!was.borrow().is_empty(), "{at}: too late");
            assert_eq!(all_in(&set.outside), *was.borrow(), "{at}");
            let inside = all_in(&set.project);
            assert!(!has(&inside, SECRET), "{at}");
            for words in does.words() {
                assert!(has(&inside, words), "{at}: {words}");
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

/// The new copy was half written, or the old one had made room. An update that ends has the rest.
#[test]
fn a_look_after_the_end_never_leaves_the_project() {
    nothing_goes_outside(Does::Settle(1));
    nothing_goes_outside(Does::Settle(4));
}

/// The first of two places was taken already when the second one fails.
#[test]
fn an_update_that_goes_back_never_leaves_the_project() {
    nothing_goes_outside(Does::GoBack);
}

#[test]
fn a_removal_never_leaves_the_project() {
    nothing_goes_outside(Does::Remove);
}

/// Where a disk has no second names for a file, it is copied, and a long one gives somebody time.
#[test]
fn a_copy_never_leaves_its_folder() {
    let set = || {
        let (dir, root) = temporary();
        let (own, new) = (root.join("own.md"), root.join("new"));
        fs::write(&own, OWN).unwrap();
        fs::set_permissions(&own, fs::Permissions::from_mode(0o600)).unwrap();
        fs::create_dir_all(new.join("docs")).unwrap();
        fs::write(new.join("docs/own.md.yours"), "x").unwrap();
        (dir, own, new)
    };
    let copies = |own: &Path, new: &Path| {
        let (held, own) = (Held::open(new).unwrap(), fs::File::open(own).unwrap());
        let _ = held.copy(Path::new("docs/own.md"), &own);
    };
    let (_dir, own, new) = set();
    let all = moments(&new, || copies(&own, &new));
    // The folder is opened, the file is made, and it gets its mark and its rights.
    assert_eq!(all.len(), 3);
    for (moment, what) in all.into_iter().enumerate() {
        for what in what {
            let (dir, own, new) = set();
            let outside = dir.path().join("outside");
            let was = swap_at(moment, what, &new, &outside);
            copies(&own, &new);
            BEFORE.set(None);
            assert!(!was.borrow().is_empty(), "{what:?} at {moment}");
            assert_eq!(all_in(&outside), *was.borrow(), "{what:?} at {moment}");
        }
    }
}

/// An editor saves a file in the new copy just when Connect moves one of that name there.
#[test]
fn a_move_never_takes_the_place_of_a_file() {
    for moment in 0.. {
        let mut set = Set::before(Does::Settle(5));
        let skills = set.project.join(".claude/skills");
        let late = skills.join("tides/docs/late.md");
        let old = folders(&skills).swap_remove(0);
        assert!(old.to_str().unwrap().contains(".connect-old-"));
        fs::write(old.join("docs/late.md"), "late").unwrap();
        let wrote: Rc<Cell<Option<bool>>> = Rc::default();
        let (seen, mut now) = (wrote.clone(), 0);
        BEFORE.set(Some(Box::new(move |_: &Held, name: &OsStr| {
            if name != "late.md" {
                return;
            }
            if now == moment {
                seen.set(Some(!late.exists()));
                if !late.exists() {
                    fs::write(&late, "later").unwrap();
                }
            }
            now += 1;
        })));
        set.shelf.settle();
        BEFORE.set(None);
        let Some(wrote) = wrote.get() else {
            println!("RUNS of an editor: {moment}");
            // It is looked at, and moved.
            assert!(moment > 3, "{moment}");
            break;
        };
        let inside = all_in(&set.project);
        assert!(has(&inside, "late"), "{moment}");
        assert_eq!(has(&inside, "later"), wrote, "{moment}");
    }
}

/// While an update ends, the project's folder becomes a link to the user's own, where a skill of the
/// same name is. That one stays on the list.
#[test]
fn a_link_takes_no_other_skill_off_the_list() {
    let mut calm = Set::before(Does::Settle(5));
    let project = calm.project.clone();
    let last = moments(&project, || calm.shelf.settle()).len() - 1;
    let mut set = Set::before(Does::Settle(5));
    set.installs(Agent::Claude, Scope::User).unwrap();
    let (own, theirs) = (set.shelf.home.join(".claude"), set.project.join(".claude"));
    let mut now = 0;
    BEFORE.set(Some(Box::new(move |_: &Held, _: &OsStr| {
        if now == last {
            moved(&theirs);
            symlink(&own, &theirs).unwrap();
        }
        now += 1;
    })));
    set.shelf.settle();
    BEFORE.set(None);
    assert!(set.project.join(".claude").is_symlink());
    assert!(set.shelf.items.iter().all(|r| r.next.is_none()));
    assert_eq!(set.shelf.items.len(), 2);
}
