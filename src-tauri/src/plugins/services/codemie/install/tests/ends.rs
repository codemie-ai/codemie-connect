//! Connect ends in the middle of a change, or a step of it fails: nothing of the user's is lost or
//! hidden, and the next look at the list finds a whole skill.
use super::*;

/// Every file and link in the user's folders, and the list, with what each one holds.
type Disk = BTreeMap<String, Vec<u8>>;

const LIST: &str = "private/codemie/installed.json";

fn disk(w: &World) -> Disk {
    let root = w.env.dir.path();
    let mut all = Disk::new();
    for top in ["home", "harbor", "private/codemie"] {
        for file in tree(&root.join(top)) {
            let at = root.join(top).join(&file);
            let holds = match std::fs::read_link(&at) {
                Ok(to) => format!("-> {}", to.display()).into_bytes(),
                Err(_) => std::fs::read(&at).unwrap(),
            };
            all.insert(format!("{top}/{file}"), holds);
        }
    }
    all
}

/// What is on the disk at one moment, and which of the names are one file.
#[derive(Clone)]
struct Moment {
    disk: Disk,
    numbers: BTreeMap<String, u64>,
}

impl std::ops::Deref for Moment {
    type Target = Disk;

    fn deref(&self) -> &Disk {
        &self.disk
    }
}

/// What the system calls a file, whatever names it has.
#[cfg(unix)]
fn number_of(file: &Path) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    file.symlink_metadata().ok().map(|m| m.ino())
}

#[cfg(not(unix))]
fn number_of(_: &Path) -> Option<u64> {
    None
}

/// The disk is as it was then.
fn put_back(w: &World, then: &Moment) {
    let root = w.env.dir.path();
    for top in ["home", "harbor", "private/codemie"] {
        std::fs::remove_dir_all(root.join(top)).unwrap();
        std::fs::create_dir_all(root.join(top)).unwrap();
    }
    let mut made: HashMap<u64, PathBuf> = HashMap::new();
    for (path, holds) in &then.disk {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        let number = then.numbers.get(path);
        if let Some(same) = number.and_then(|number| made.get(number)) {
            std::fs::hard_link(same, at).unwrap();
            continue;
        }
        std::fs::write(&at, holds).unwrap();
        made.extend(number.map(|number| (*number, at)));
    }
}

#[cfg(unix)]
fn has_twins(then: &Moment) -> bool {
    let all: BTreeSet<&u64> = then.numbers.values().collect();
    all.len() < then.numbers.len()
}

/// Without what is Connect's own.
fn folders(disk: &Disk) -> Disk {
    let mut all = disk.clone();
    all.retain(|path, _| !path.starts_with("private/"));
    all
}

fn list_of(disk: &Disk) -> Value {
    serde_json::from_slice(&disk[LIST]).unwrap()
}

/// Calls `each` after every step with its number, until the world ends; `false` lets it fail.
fn steps(w: &World, each: impl Fn(usize) -> bool + Send + Sync + 'static) {
    let count = std::sync::atomic::AtomicUsize::new(0);
    let each = move || each(count.fetch_add(1, Ordering::SeqCst));
    *lock(&w.env.services.codemie.install.steps) = Some(Arc::new(each));
}

fn no_steps(w: &World) {
    *lock(&w.env.services.codemie.install.steps) = None;
}

/// Goes on after each step, and keeps what is on the disk then.
fn watched(w: &World) -> Arc<Mutex<Vec<Moment>>> {
    watched_but(w, usize::MAX)
}

/// The same, but the step with this number fails.
fn watched_but(w: &World, fails: usize) -> Arc<Mutex<Vec<Moment>>> {
    let all: Arc<Mutex<Vec<Moment>>> = Arc::default();
    let (kept, root) = (all.clone(), w.env.dir.path().to_path_buf());
    let project = w.project.clone();
    steps(w, move |step| {
        let (mut disk, mut numbers) = (Disk::new(), BTreeMap::new());
        let tops = [
            ("home", root.join("home")),
            ("harbor", project.clone()),
            ("private/codemie", root.join("private/codemie")),
        ];
        for (top, at) in tops {
            for file in tree(&at) {
                let (path, at) = (format!("{top}/{file}"), at.join(&file));
                numbers.extend(number_of(&at).map(|number| (path.clone(), number)));
                disk.insert(path, std::fs::read(at).unwrap());
            }
        }
        lock(&kept).push(Moment { disk, numbers });
        step != fails
    });
    all
}

/// A skill the user changed, with an update that takes one of their names; or one nobody changed.
async fn to_update(agent: &str, edited: bool) -> World {
    let w = world().await;
    let old = ("old.md", b"old words".as_slice());
    w.has("s-1", "tides", "Read the table.\n", &[GUIDE, RUN, old]);
    w.puts("s-1", "tides", agent, "user").await.unwrap();
    if edited {
        write(w.claude("tides").join("SKILL.md"), "my words");
        write(w.claude("tides").join("docs/own.md"), "my own");
        write(w.claude("tides").join("new.md"), "my new");
        write(w.claude("tides").join("data/deep/a.csv"), "1,2");
    }
    let new = ("new.md", b"their new".as_slice());
    w.has("s-1", "tides", "New words.\n", &[GUIDE, new]);
    let list = call(&w.env, "skills.installed", json!({"check": true})).await;
    assert_eq!(list.unwrap()[0]["state"], "update");
    w
}

async fn updates(w: &World) -> Result<Value, Fail> {
    let (token, _) = asked(w.asks("skills.update", w.key().await).await, "skill_update");
    w.says(&token, json!(true)).await
}

#[tokio::test]
async fn connect_can_end_after_each_step_of_an_update() {
    for (agent, edited) in [("claude", true), ("both", true), ("both", false)] {
        let w = to_update(agent, edited).await;
        let before = folders(&disk(&w));
        let seen = watched(&w);
        updates(&w).await.unwrap();
        no_steps(&w);
        let after = folders(&disk(&w));
        assert!(!after.keys().any(|path| path.contains(".connect")));
        let seen = std::mem::take(&mut *lock(&seen));
        assert!(seen.len() >= 8, "{}", seen.len());
        // Files of the user are in both copies under one number, or, on some disks, as two.
        #[cfg(unix)]
        assert_eq!(edited, seen.iter().any(has_twins));
        let copies = seen.iter().cloned().map(|then| Moment {
            numbers: BTreeMap::new(),
            ..then
        });
        let mut met = BTreeSet::new();
        for (n, then) in seen.iter().cloned().chain(copies).enumerate() {
            put_back(&w, &then);
            let state = w.state().await;
            let whole = match state.as_str() {
                "update" => &before,
                "ok" => &after,
                other => panic!("{agent} {edited}: {other} after step {n}"),
            };
            let now = folders(&disk(&w));
            assert_eq!(&now, whole, "{agent} {edited}: after step {n}");
            met.insert(state);
            // Whatever it was, the update can be made, and ends the same way.
            if folders(&disk(&w)) == before {
                updates(&w).await.unwrap();
                assert_eq!(folders(&disk(&w)), after, "{agent} {edited}: again {n}");
            }
        }
        assert_eq!(met.len(), 2, "both ends were met");
    }
}

/// Also while it takes a change back that failed.
#[tokio::test]
async fn connect_can_end_while_a_change_is_taken_back() {
    /// More steps than any change has.
    const MANY: usize = 40;
    let mut stages = BTreeSet::new();
    let mut fails = 0;
    loop {
        let w = to_update("both", true).await;
        let before = folders(&disk(&w));
        let seen = watched_but(&w, fails);
        let done = updates(&w).await;
        no_steps(&w);
        if done.is_ok() {
            break;
        }
        let seen = std::mem::take(&mut *lock(&seen));
        // Those until then are the ones of a change that goes well.
        for (n, then) in seen.iter().enumerate().skip(fails + 1) {
            let stage = &list_of(then)["items"][0]["next"]["stage"];
            stages.extend(stage.as_str().map(str::to_string));
            put_back(&w, then);
            assert_eq!(w.state().await, "update", "{fails}: after step {n}");
            assert_eq!(folders(&disk(&w)), before, "{fails}: after step {n}");
        }
        fails += 1;
        assert!(fails < MANY);
    }
    assert_eq!(
        stages.iter().collect::<Vec<_>>(),
        ["back", "ready", "writing"]
    );
}

/// Or in a removal: the skill stays on the list, and can be removed again.
#[tokio::test]
async fn connect_can_end_in_a_removal() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    write(w.claude("tides").join("docs/own.md"), "my own");
    let removes = async || {
        let (token, _) = asked(w.asks("skills.remove", w.key().await).await, "skill_remove");
        w.says(&token, json!(true)).await
    };
    let seen = watched(&w);
    removes().await.unwrap();
    no_steps(&w);
    let after = folders(&disk(&w));
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        ["home/.claude/skills/tides/docs/own.md"]
    );
    let seen = std::mem::take(&mut *lock(&seen));
    let [first, last] = &seen[..] else {
        panic!("{}", seen.len());
    };
    // Between the two, some of the files are deleted.
    let mut some = first.clone();
    let is_gone = |path: &str| path.contains(".copilot/") || path.ends_with("tides/SKILL.md");
    some.disk.retain(|path, _| !is_gone(path));
    for then in [first, &some, last] {
        put_back(&w, then);
        assert_eq!(w.installed().await.len(), 1);
        assert_eq!(removes().await.unwrap(), json!([]));
        assert_eq!(folders(&disk(&w)), after);
        assert!(w.installed().await.is_empty());
    }
}

/// Each of the calls that looks at the place tidies it up first.
#[tokio::test]
async fn every_call_finds_a_whole_skill() {
    let w = to_update("claude", true).await;
    let seen = watched(&w);
    updates(&w).await.unwrap();
    no_steps(&w);
    let beside = |disk: &Disk| disk.keys().any(|path| path.contains(".connect"));
    let seen = std::mem::take(&mut *lock(&seen));
    for then in seen.iter().filter(|then| beside(then)) {
        let key = json!({"key": list_of(then)["items"][0]["key"]});
        for op in ["skills.update", "skills.remove", "skills.reveal"] {
            put_back(&w, then);
            // One that went through already has nothing to ask.
            if let Ok(Reply::Confirm { token, .. }) = w.asks(op, key.clone()).await {
                let _ = w.says(&token, Value::Null).await;
            }
            assert!(!beside(&disk(&w)), "{op}");
        }
    }
}

#[tokio::test]
async fn connect_can_end_after_each_step_of_an_install() {
    let w = world().await;
    w.tides();
    let seen = watched(&w);
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    no_steps(&w);
    let after = folders(&disk(&w));
    assert_eq!(after.len(), 6);
    let seen = std::mem::take(&mut *lock(&seen));
    let mut met = BTreeSet::new();
    for (n, then) in seen.iter().enumerate() {
        put_back(&w, then);
        let list = w.installed().await;
        let now = folders(&disk(&w));
        match list.is_empty() {
            true => assert!(now.is_empty(), "after step {n}: {:?}", now.keys()),
            false => {
                assert_eq!(list[0]["state"], "ok", "after step {n}");
                assert_eq!(now, after, "after step {n}");
            }
        }
        met.insert(list.is_empty());
        // The name is free, or it is there.
        let again = w.puts("s-1", "tides", "both", "user").await;
        assert_eq!(again.is_ok(), list.is_empty(), "after step {n}");
    }
    assert_eq!(met.len(), 2, "both ends were met");
}

/// The list too: nothing on it is another when it didn't work.
#[tokio::test]
async fn a_step_that_fails_leaves_everything_as_it_was() {
    /// More steps than any change has.
    const MANY: usize = 40;
    let mut failed = 0;
    for n in 0..MANY {
        let w = to_update("both", true).await;
        let before = disk(&w);
        steps(&w, move |step| step != n);
        let done = updates(&w).await;
        no_steps(&w);
        let now = disk(&w);
        if done.is_ok() {
            assert_eq!(w.state().await, "ok");
            assert!(!now.keys().any(|path| path.contains(".connect")));
            break;
        }
        failed += 1;
        assert_eq!(folders(&now), folders(&before), "step {n}");
        assert_eq!(list_of(&now), list_of(&before), "step {n}");
    }
    assert!(failed >= 4 && failed < MANY, "{failed}");
    // And an install.
    let mut done = Err(Fail::of("server"));
    for n in 0..MANY {
        let w = world().await;
        w.tides();
        steps(&w, move |step| step != n);
        done = w.puts("s-1", "tides", "both", "user").await;
        no_steps(&w);
        if done.is_ok() {
            break;
        }
        assert!(folders(&disk(&w)).is_empty(), "step {n}");
        assert!(w.installed().await.is_empty(), "step {n}");
    }
    done.unwrap();
}

/// An editor saves a file while the folders change places.
#[tokio::test]
async fn words_of_the_last_moment_are_kept() {
    for n in 0..16 {
        let w = to_update("claude", true).await;
        let folder = w.claude("tides");
        steps(&w, move |step| {
            // It writes a new file and gives it the name, as many do.
            let own = folder.join("docs/own.md");
            if step == n && own.exists() {
                std::fs::write(own.with_extension("tmp"), "the very last").unwrap();
                std::fs::rename(own.with_extension("tmp"), own).unwrap();
            }
            true
        });
        let done = updates(&w).await;
        no_steps(&w);
        let all = disk(&w);
        let kept = |words: &str| all.values().any(|holds| holds == words.as_bytes());
        assert!(done.is_ok(), "step {n}");
        for words in ["my words", "my new", "1,2"] {
            assert!(kept(words), "step {n}: {words}");
        }
        assert!(kept("the very last") || kept("my own"), "step {n}");
        assert!(
            !all.keys().any(|path| path.contains(".connect")),
            "step {n}"
        );
    }
}

/// Somebody clears a hidden folder that was left when Connect ended: nothing else goes with it.
#[tokio::test]
async fn a_copy_that_somebody_deleted_takes_nothing_along() {
    let w = to_update("both", true).await;
    let seen = watched(&w);
    updates(&w).await.unwrap();
    no_steps(&w);
    let seen = std::mem::take(&mut *lock(&seen));
    for (n, mut then) in seen.into_iter().enumerate() {
        let all = then.len();
        let is_new = |path: &str| path.starts_with("home/.claude/skills/.connect-new-");
        then.disk.retain(|path, _| !is_new(path));
        if then.len() == all {
            continue;
        }
        put_back(&w, &then);
        w.installed().await;
        let folder = w.claude("tides");
        let files = tree(&folder);
        assert!(files.contains(&"SKILL.md".into()), "step {n}");
        let words: Vec<String> = files.iter().map(|f| text_of(folder.join(f))).collect();
        for own in ["my words", "my own", "my new", "1,2"] {
            assert!(words.contains(&own.into()), "step {n}: {own}");
        }
    }
}

/// Connect ends when the old folder has made room, and something else comes there before it looks
/// again: that isn't Connect's, also when somebody cleared its new copy. The old folder is named.
#[tokio::test]
async fn what_comes_to_an_empty_place_is_not_connects() {
    let w = to_update("both", true).await;
    let before = folders(&disk(&w));
    let seen = watched(&w);
    updates(&w).await.unwrap();
    no_steps(&w);
    let seen = std::mem::take(&mut *lock(&seen));
    let is_in = |disk: &Disk, name: &str| {
        let at = format!("home/.claude/skills/{name}");
        disk.keys().any(|path| path.starts_with(&at))
    };
    let mut met = 0;
    for then in seen {
        if !is_in(&then, ".connect-old-") || is_in(&then, "tides/") {
            continue;
        }
        met += 1;
        for is_cleared in [false, true] {
            let mut then = then.clone();
            let is_new = |path: &str| path.contains(".claude/skills/.connect-new-");
            then.disk.retain(|path, _| !(is_cleared && is_new(path)));
            put_back(&w, &then);
            let folder = w.claude("tides");
            write(folder.join("notes.md"), "something else");
            for _ in 0..2 {
                assert_eq!(w.installed().await.len(), 1);
                assert_eq!(tree(&folder), ["notes.md"], "{is_cleared}");
            }
            let mut hidden = std::fs::read_dir(w.claude("")).unwrap();
            let hidden = hidden.find_map(|e| {
                let name = e.unwrap().file_name().to_string_lossy().into_owned();
                name.starts_with(".connect-old-").then_some(name)
            });
            let hidden = hidden.unwrap();
            let f = updates(&w).await.unwrap_err();
            assert_eq!(f.code, "bad");
            assert!(f.message.contains(&hidden), "{}", f.message);
            assert_eq!(tree(&folder), ["notes.md"], "{is_cleared}");
            let (token, facts) =
                asked(w.asks("skills.remove", w.key().await).await, "skill_remove");
            assert!(facts["others"].to_string().contains(&hidden), "{facts}");
            let _ = w.says(&token, Value::Null).await;
            // As the message says.
            std::fs::remove_dir_all(&folder).unwrap();
            assert_eq!(w.state().await, "update");
            assert_eq!(folders(&disk(&w)), before, "{is_cleared}");
        }
    }
    assert!(met > 0);
}

/// Something that takes the place of a new skill at the last moment stays.
#[tokio::test]
async fn a_place_that_is_taken_meanwhile_is_left_alone() {
    let mut refused = 0;
    for n in 0..12 {
        let w = world().await;
        w.tides();
        let folder = w.claude("tides");
        let at = folder.clone();
        steps(&w, move |step| {
            if step == n && !at.exists() {
                write(at.join("own.md"), "own");
            }
            true
        });
        let done = w.puts("s-1", "tides", "both", "user").await;
        no_steps(&w);
        if let Err(f) = done {
            refused += 1;
            assert_eq!(tree(&w.home), [".claude/skills/tides/own.md"], "step {n}");
            assert!(w.installed().await.is_empty(), "step {n}");
            assert!(!f.message.is_empty());
        } else {
            assert_eq!(tree(&folder).len(), 3, "step {n}");
        }
    }
    assert!(refused >= 4, "{refused}");
}

/// A folder of Connect's that isn't on its list may hold somebody's words.
#[tokio::test]
async fn a_folder_beside_that_connect_does_not_know_stays_and_is_named() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let id = "0123456789abcdef0123456789abcdef";
    let holder = w.home.join(".claude/skills");
    let left = holder.join(format!(".connect-old-{id}-tides"));
    write(left.join("SKILL.md"), "my words");
    write(holder.join(format!(".connect-old-{id}-waves/a.md")), "x");
    assert_eq!(w.state().await, "ok");
    let (token, facts) = asked(w.asks("skills.remove", w.key().await).await, "skill_remove");
    let named = format!("~/.claude/skills/.connect-old-{id}-tides");
    #[cfg(unix)]
    assert_eq!(facts["others"], json!([named]));
    let _ = (facts, named);
    w.says(&token, json!(true)).await.unwrap();
    assert_eq!(text_of(left.join("SKILL.md")), "my words");
    assert!(!w.claude("tides").exists());
}

/// Somebody changes the project between Connect's look and its deletion: a container, for one, that
/// has nothing but the project.
#[tokio::test]
async fn a_deletion_looks_again_right_before() {
    let away = |w: &World| w.env.dir.path().join("away");
    for changed in ["link", "words"] {
        let w = world().await;
        w.tides();
        w.puts("s-1", "tides", "claude", "project").await.unwrap();
        let (token, _) = asked(w.asks("skills.remove", w.key().await).await, "skill_remove");
        let (spot, to) = (w.project.join(".claude"), away(&w));
        steps(&w, move |step| {
            match (step, changed) {
                (0, "link") => {
                    std::fs::rename(&spot, &to).unwrap();
                    spots::link(&to, &spot);
                }
                (0, _) => write(spot.join("skills/tides/docs/guide.md"), "mine now"),
                _ => {}
            }
            true
        });
        let f = w.says(&token, json!(true)).await.unwrap_err();
        no_steps(&w);
        assert_eq!(f.code, "server");
        assert!(!f.message.contains("Nothing"), "{}", f.message);
        match changed {
            "link" => assert_eq!(tree(&away(&w)).len(), 3),
            _ => {
                let guide = w.project.join(".claude/skills/tides/docs/guide.md");
                assert_eq!(text_of(guide), "mine now");
            }
        }
        // It is still on the list, so the user can go on.
        assert_eq!(w.installed().await.len(), 1);
    }
}

/// Whoever can write into the project alone, a container for one, puts a link in the place of a folder
/// while Connect tidies up after an update: what that leads to is neither deleted nor brought along.
#[tokio::test]
async fn tidying_up_follows_no_link() {
    let mut met = 0;
    for n in 0..16 {
        let w = world().await;
        w.tides();
        w.puts("s-1", "tides", "claude", "project").await.unwrap();
        write(w.project.join(".claude/skills/tides/docs/own.md"), "my own");
        w.has("s-1", "tides", "New.\n", &[GUIDE]);
        // One that isn't Connect's, and one that looks like its own.
        let away = w.env.dir.path().join("away");
        write(away.join("own.md"), "a secret");
        write(away.join("guide.md"), "# Guide\n");
        let (holder, to) = (w.project.join(".claude/skills"), away.clone());
        let swapped = Arc::new(AtomicBool::new(false));
        let done = swapped.clone();
        steps(&w, move |step| {
            let all = std::fs::read_dir(&holder).unwrap().flatten();
            let mut old = all.filter(|e| e.file_name().to_string_lossy().contains("-old-"));
            let docs = old.next().map(|e| e.path().join("docs"));
            let docs = docs.filter(|at| step == n && disk::is_folder(at));
            if let Some(docs) = docs {
                std::fs::remove_dir_all(&docs).unwrap();
                spots::link(&to, &docs);
                done.store(true, Ordering::SeqCst);
            }
            true
        });
        updates(&w).await.unwrap();
        no_steps(&w);
        assert_eq!(tree(&away), ["guide.md", "own.md"], "step {n}");
        assert_eq!(text_of(away.join("own.md")), "a secret");
        // The link may have come along; what it leads to didn't.
        let folder = w.project.join(".claude/skills/tides");
        let all = tree(&folder).into_iter();
        let all = all.filter_map(|f| std::fs::read_to_string(folder.join(f)).ok());
        let all: Vec<String> = all.collect();
        assert!(!all.contains(&"a secret".into()), "step {n}");
        assert!(all.contains(&"my own".into()), "step {n}");
        met += usize::from(swapped.load(Ordering::SeqCst));
    }
    assert!(met >= 4, "{met}");
}

/// What is said after a failure is true.
#[cfg(unix)]
#[tokio::test]
async fn nobody_says_nothing_changed_when_the_files_are_gone() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let (token, _) = asked(w.asks("skills.remove", w.key().await).await, "skill_remove");
    // The list can't be written any more once the files are deleted.
    let own = w.env.dir.path().join("private/codemie");
    let folder = w.claude("tides");
    let at = own.clone();
    steps(&w, move |_| {
        if !folder.exists() && at.is_dir() && !at.is_symlink() {
            std::fs::rename(&at, at.with_extension("away")).unwrap();
            spots::link(&at.with_extension("away"), &at);
        }
        true
    });
    let f = w.says(&token, json!(true)).await.unwrap_err();
    no_steps(&w);
    assert!(!f.message.contains("Nothing"), "{}", f.message);
    assert!(f.message.contains("deleted"), "{}", f.message);
    assert!(!w.claude("tides").exists());
}

/// Somebody else brought the update already, with the project: that is no change of the user's.
#[tokio::test]
async fn a_file_that_is_the_new_one_already_is_not_yours() {
    let w = world().await;
    w.has("s-1", "tides", "Read.\n", &[GUIDE]);
    w.puts("s-1", "tides", "claude", "project").await.unwrap();
    let new = ("docs/guide.md", b"# New\n".as_slice());
    w.has("s-1", "tides", "Read.\n", &[new, RUN]);
    let folder = w.project.join(".claude/skills/tides");
    write(folder.join("docs/guide.md"), "# New\n");
    write(folder.join("scripts/run.sh"), "#!/bin/sh\necho hi\n");
    let (token, facts) = asked(w.asks("skills.update", w.key().await).await, "skill_update");
    assert_eq!(facts["edited"], json!([]));
    assert_eq!(facts["aside"], json!([]));
    w.says(&token, json!(true)).await.unwrap();
    assert_eq!(
        tree(&folder),
        ["SKILL.md", "docs/guide.md", "scripts/run.sh"]
    );
}
