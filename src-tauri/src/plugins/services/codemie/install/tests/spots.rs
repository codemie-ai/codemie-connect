//! Where a skill goes.
use super::*;

#[cfg(unix)]
pub(super) fn link(to: &Path, at: &Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(to, at).unwrap();
}

/// A junction, which needs no rights. `cmd` takes what follows a `/` in a path for a switch.
#[cfg(windows)]
pub(super) fn link(to: &Path, at: &Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    let [at, to] = [at, to].map(|path| path.components().collect::<PathBuf>());
    let mut run = std::process::Command::new("cmd");
    let run = run.args(["/C", "mklink", "/J"]).arg(at).arg(to);
    assert!(run.output().unwrap().status.success());
}

#[tokio::test]
async fn where_a_skill_goes() {
    let table = [
        ("claude", "user", vec!["home/.claude/skills"]),
        ("copilot", "user", vec!["home/.copilot/skills"]),
        (
            "both",
            "user",
            vec!["home/.claude/skills", "home/.copilot/skills"],
        ),
        ("claude", "project", vec!["harbor/.claude/skills"]),
        ("copilot", "project", vec!["harbor/.github/skills"]),
        (
            "both",
            "project",
            vec!["harbor/.claude/skills", "harbor/.github/skills"],
        ),
    ];
    for (agent, scope, holders) in table {
        let w = world().await;
        w.tides();
        let (token, _) = w.opened(json!({"id": "s-1"})).await;
        if scope == "project" {
            w.env.picker.next(&w.project);
            let picked = w.peeks(&token, json!({"folder": true})).await.unwrap();
            assert_eq!(picked["folder"], w.project.display().to_string());
        }
        let ask = json!({"name": "tides", "agent": agent, "scope": scope});
        // The dialog names the folders exactly.
        let named = w.peeks(&token, ask.clone()).await.unwrap();
        let shown = holders.iter().map(|h| match h.strip_prefix("home/") {
            Some(rest) => format!("~/{rest}/tides"),
            None => {
                let inside = h.strip_prefix("harbor").unwrap();
                format!("{}{inside}/tides", w.project.display())
            }
        });
        let shown: Vec<String> = shown.collect();
        #[cfg(unix)]
        assert_eq!(
            named,
            json!({"folders": shown, "takes": null}),
            "{agent} {scope}"
        );
        let _ = (named, shown);
        assert!(tree(&w.home).is_empty() && tree(&w.project).is_empty());

        let list = w.takes(&token, ask).await.unwrap();
        assert_eq!(list[0]["agent"], agent);
        assert_eq!(list[0]["scope"], scope);
        let folder = match scope {
            "project" => json!("harbor"),
            _ => Value::Null,
        };
        assert_eq!(list[0]["folder"], folder);
        let mut all: Vec<String> = Vec::new();
        for (root, name) in [(&w.home, "home"), (&w.project, "harbor")] {
            all.extend(tree(root).iter().map(|file| format!("{name}/{file}")));
        }
        let mut want: Vec<String> = Vec::new();
        for holder in &holders {
            for file in ["SKILL.md", "docs/guide.md", "scripts/run.sh"] {
                want.push(format!("{holder}/tides/{file}"));
            }
        }
        all.sort();
        want.sort();
        assert_eq!(all, want, "{agent} {scope}");
        // Nothing else stays there, not even an empty folder.
        let holder = w.env.dir.path().join(holders[0]);
        assert_eq!(std::fs::read_dir(holder).unwrap().count(), 1);
    }
}

/// Whoever made one of the two folders a link to the other has one place, not two. Connect goes the
/// way without the link.
#[tokio::test]
async fn one_copy_where_one_folder_of_a_project_leads_to_the_other() {
    for (real, way) in [
        (".claude/skills", ".github/skills"),
        (".github/skills", ".claude/skills"),
        (".claude", ".github"),
        (".github", ".claude"),
    ] {
        let w = world().await;
        w.tides();
        std::fs::create_dir_all(w.project.join(real)).unwrap();
        link(&w.project.join(real), &w.project.join(way));
        w.puts("s-1", "tides", "both", "project").await.unwrap();
        let top = &real[..7];
        assert_eq!(tree(&w.project.join(top)).len(), 3);
        assert_eq!(tree(&w.project.join(top).join("skills/tides")).len(), 3);
        assert_eq!(w.state().await, "ok", "{way}");
    }
    // The same for all projects, before anything stands in either.
    let w = world().await;
    w.tides();
    std::fs::create_dir_all(w.home.join(".claude")).unwrap();
    link(&w.home.join(".claude"), &w.home.join(".copilot"));
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    assert_eq!(tree(&w.claude("tides")).len(), 3);
}

/// The two places were one, and are two by now: only the folder Connect wrote is the skill's.
#[tokio::test]
async fn a_place_that_is_there_since_then_is_not_the_skills() {
    let w = world().await;
    w.tides();
    let way = w.home.join(".copilot");
    std::fs::create_dir_all(w.home.join(".claude")).unwrap();
    link(&w.home.join(".claude"), &way);
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    std::fs::remove_file(&way)
        .or_else(|_| std::fs::remove_dir(&way))
        .unwrap();
    // A copy the user made.
    let own = w.copilot("tides");
    for file in tree(&w.claude("tides")) {
        write(own.join(&file), &text_of(w.claude("tides").join(&file)));
    }
    let before = tree(&own);
    assert_eq!(before.len(), 3);
    assert_eq!(w.state().await, "ok");
    w.has("s-1", "tides", "New.\n", &[]);
    let (token, facts) = asked(w.asks("skills.update", w.key().await).await, "skill_update");
    assert_eq!(facts["folders"], json!(["~/.claude/skills/tides"]));
    w.says(&token, json!(true)).await.unwrap();
    assert_eq!(tree(&w.claude("tides")), ["SKILL.md"]);
    assert_eq!(tree(&own), before);
    let (token, _) = asked(w.asks("skills.remove", w.key().await).await, "skill_remove");
    w.says(&token, json!(true)).await.unwrap();
    assert!(!w.claude("tides").exists());
    assert_eq!(tree(&own), before);
    assert!(text_of(own.join("SKILL.md")).ends_with("Read the table.\n"));
}

#[tokio::test]
async fn a_folder_that_is_there_is_never_replaced() {
    let w = world().await;
    w.tides();
    let own = w.claude("tides").join("SKILL.md");
    write(&own, "the user's");
    let mut ask = json!({"name": "tides", "agent": "both", "scope": "user"});
    let (token, _) = w.opened(json!({"id": "s-1"})).await;
    let f = w.peeks(&token, ask.clone()).await.unwrap_err();
    assert_eq!(f.code, "bad");
    assert!(f.message.contains("Choose another name"), "{}", f.message);
    let other = json!({"name": "tides-2", "agent": "both", "scope": "user"});
    assert!(w.peeks(&token, other).await.is_ok());
    ask["folders"] = json!(["~/.claude/skills/tides", "~/.copilot/skills/tides"]);
    let f = w.says(&token, ask).await.unwrap_err();
    assert_eq!(f.code, "bad");
    assert!(f.message.contains("Choose another name"), "{}", f.message);
    // An empty folder is somebody's too, and a file; and one that comes while the dialog is open.
    std::fs::create_dir_all(w.claude("empty")).unwrap();
    write(w.claude("file"), "x");
    for name in ["empty", "file", "late"] {
        let (token, _) = w.opened(json!({"id": "s-1"})).await;
        let mut ask = json!({"name": name, "agent": "claude", "scope": "user"});
        let free = w.peeks(&token, ask.clone()).await.is_ok();
        assert_eq!(free, name == "late");
        if free {
            write(w.claude("late/mine.md"), "mine");
        }
        let folder = format!("~/.claude/skills/{name}");
        ask["folders"] = json!([folder]);
        let f = w.says(&token, ask).await.unwrap_err();
        assert_eq!(f.code, "bad", "{name}");
        assert!(f.message.contains(&folder), "{}", f.message);
    }
    assert_eq!(
        tree(&w.home.join(".claude")),
        [
            "skills/file",
            "skills/late/mine.md",
            "skills/tides/SKILL.md"
        ]
    );
    assert_eq!(text_of(own), "the user's");
    // Neither of the two places when one of them is taken.
    assert!(!w.copilot("tides").exists());
    assert!(w.installed().await.is_empty());
}

#[tokio::test]
async fn links_in_a_project_are_refused() {
    let away = |w: &World| {
        let away = w.env.dir.path().join("away");
        std::fs::create_dir_all(away.join("skills")).unwrap();
        away
    };
    for (agent, at) in [
        ("claude", ".claude"),
        ("claude", ".claude/skills"),
        ("claude", ".claude/skills/tides"),
        ("both", ".claude/skills"),
        ("copilot", ".github"),
        ("copilot", ".github/skills"),
    ] {
        let w = world().await;
        w.tides();
        let away = away(&w);
        link(&away, &w.project.join(at));
        let f = w.puts("s-1", "tides", agent, "project").await.unwrap_err();
        assert_eq!(f.code, "bad", "{at}");
        assert!(tree(&away).is_empty(), "{at}");
        assert!(w.installed().await.is_empty());
        // One that comes while the dialog is open.
        std::fs::remove_file(w.project.join(at))
            .or_else(|_| std::fs::remove_dir(w.project.join(at)))
            .unwrap();
        let (token, _) = w.opened(json!({"id": "s-1"})).await;
        w.env.picker.next(&w.project);
        w.peeks(&token, json!({"folder": true})).await.unwrap();
        let mut ask = json!({"name": "tides", "agent": agent, "scope": "project"});
        let named = w.peeks(&token, ask.clone()).await.unwrap();
        ask["folders"] = named["folders"].clone();
        link(&away, &w.project.join(at));
        let f = w.says(&token, ask).await.unwrap_err();
        assert_eq!(f.code, "bad", "{at}");
        let words = format!("“harbor/{at}” is in the way");
        assert!(f.message.contains(&words), "{}", f.message);
        assert!(tree(&away).is_empty(), "{at}");
    }
    // The user's own `~/.claude` may be a link: that is how some keep their settings.
    let w = world().await;
    w.tides();
    let away = away(&w);
    link(&away, &w.home.join(".claude"));
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    assert_eq!(tree(&away.join("skills/tides")).len(), 3);
    assert_eq!(w.state().await, "ok");
    // Not the skill's own folder.
    link(&away, &w.copilot("tides"));
    let f = w.puts("s-1", "tides", "copilot", "user").await.unwrap_err();
    assert_eq!(f.code, "bad");
}

#[tokio::test]
async fn update_remove_and_reveal_never_follow_a_link_made_later() {
    for at in [".claude", ".claude/skills", ".claude/skills/tides"] {
        let w = world().await;
        w.tides();
        w.puts("s-1", "tides", "claude", "project").await.unwrap();
        let key = w.key().await;
        // A pull moves the folder away and puts a link to the very same files in its place.
        let (spot, away) = (w.project.join(at), w.env.dir.path().join("away"));
        std::fs::rename(&spot, &away).unwrap();
        link(&away, &spot);
        let before = tree(&away);
        assert_eq!(before.len(), 3);
        assert_eq!(w.state().await, "missing", "{at}");
        w.has("s-1", "tides", "New.\n", &[]);
        for op in ["skills.update", "skills.reveal"] {
            let code = refused(&w.env, op, key.clone()).await;
            assert_eq!(code, "not_found", "{op} {at}");
        }
        assert!(w.env.opened.all().is_empty());
        let (token, facts) = asked(w.asks("skills.remove", key).await, "skill_remove");
        assert_eq!(facts["missing"], true);
        assert_eq!(w.says(&token, json!(true)).await.unwrap(), json!([]));
        assert_eq!(tree(&away), before, "{at}");
        assert!(spot.symlink_metadata().is_ok());
    }
    // A link inside the skill's folder, and one that comes while the dialog is open.
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "project").await.unwrap();
    let key = w.key().await;
    let folder = w.project.join(".claude/skills/tides");
    let away = w.env.dir.path().join("away");
    std::fs::rename(folder.join("docs"), &away).unwrap();
    link(&away, &folder.join("docs"));
    assert_eq!(w.state().await, "edited");
    let (token, _) = asked(w.asks("skills.remove", key.clone()).await, "skill_remove");
    w.says(&token, json!(true)).await.unwrap();
    assert_eq!(text_of(away.join("guide.md")), "# Guide\n");
    assert!(folder.join("docs").symlink_metadata().is_ok());
    assert!(!folder.join("SKILL.md").exists());

    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "project").await.unwrap();
    let key = w.key().await;
    w.has("s-1", "tides", "New.\n", &[]);
    let (token, _) = asked(w.asks("skills.update", key).await, "skill_update");
    let (spot, away) = (w.project.join(".claude"), w.env.dir.path().join("away"));
    std::fs::rename(&spot, &away).unwrap();
    link(&away, &spot);
    let before = tree(&away);
    assert!(w.says(&token, json!(true)).await.is_err());
    assert_eq!(tree(&away), before);
    assert!(text_of(away.join("skills/tides/SKILL.md")).contains("Read the table."));
}

#[tokio::test]
async fn the_same_name_twice_needs_another_name() {
    let w = world().await;
    w.tides();
    w.has("s-2", "tides", "Another one.\n", &[]);
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    // The same skill again, and another one with its name.
    for (id, words) in [("s-1", "there already"), ("s-2", "Choose another name")] {
        let f = w.puts(id, "tides", "claude", "user").await.unwrap_err();
        assert_eq!(f.code, "bad");
        assert!(f.message.contains(words), "{}", f.message);
        // Also as one of two places.
        let f = w.puts(id, "tides", "both", "user").await.unwrap_err();
        assert_eq!(f.code, "bad");
    }
    assert!(!w.copilot("tides").exists());
    w.puts("s-2", "tides-2", "claude", "user").await.unwrap();
    w.puts("s-2", "tides", "copilot", "user").await.unwrap();
    w.puts("s-2", "tides", "claude", "project").await.unwrap();
    assert_eq!(w.installed().await.len(), 4);
    assert!(text_of(w.claude("tides").join("SKILL.md")).contains("Read the table."));
    // One whose folder is gone can be installed there again, and takes its place on the list.
    std::fs::remove_dir_all(w.claude("tides")).unwrap();
    let list = w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 4);
    assert!(list.iter().all(|i| i["state"] == "ok"));
}

/// The same in a project, also in one that spells the folder of the agent in its own way.
#[tokio::test]
async fn a_skill_that_comes_back_to_a_project_is_on_the_list_once() {
    for top in [".claude", ".Claude"] {
        let w = world().await;
        w.tides();
        std::fs::create_dir(w.project.join(top)).unwrap();
        w.puts("s-1", "tides", "claude", "project").await.unwrap();
        std::fs::remove_dir_all(w.project.join(".claude/skills/tides")).unwrap();
        assert_eq!(w.state().await, "missing", "{top}");
        let list = w.puts("s-1", "tides", "claude", "project").await.unwrap();
        assert_eq!(list.as_array().unwrap().len(), 1, "{top}");
        assert_eq!(w.state().await, "ok", "{top}");
    }
}

/// A folder above the project is a link by now, so Connect doesn't go there. The words say the way
/// out, and it is one.
#[tokio::test]
async fn a_project_behind_a_link_has_a_way_out() {
    let mut w = world().await;
    w.tides();
    let root = w.project.parent().unwrap().to_path_buf();
    w.project = root.join("work/harbor");
    std::fs::create_dir_all(&w.project).unwrap();
    w.puts("s-1", "tides", "claude", "project").await.unwrap();
    let key = w.key().await;
    std::fs::rename(root.join("work"), root.join("was")).unwrap();
    link(&root.join("was"), &root.join("work"));
    assert_eq!(w.state().await, "missing");
    let again = async || w.puts("s-1", "tides", "claude", "project").await;
    let f = again().await.unwrap_err();
    assert!(f.message.contains("off the list"), "{}", f.message);
    let (token, facts) = asked(w.asks("skills.remove", key).await, "skill_remove");
    assert_eq!(facts["missing"], true);
    w.says(&token, json!(true)).await.unwrap();
    // Connect did make this one, but doesn't know it any more.
    let f = again().await.unwrap_err();
    assert!(f.message.contains("isn't on Connect's"), "{}", f.message);
    let folder = root.join("was/harbor/.claude/skills/tides");
    assert_eq!(tree(&folder).len(), 3);
    std::fs::rename(&folder, root.join("kept")).unwrap();
    again().await.unwrap();
    assert_eq!(w.state().await, "ok");
    assert_eq!(tree(&folder).len(), 3);
}

/// A project's folder got another name, but only in upper and lower case.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_project_that_is_spelled_in_another_way_is_the_same() {
    let mut w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "project").await.unwrap();
    let now = w.project.with_file_name("Harbor");
    std::fs::rename(&w.project, &now).unwrap();
    if !w.project.exists() {
        // This disk tells the two apart.
        return;
    }
    assert_eq!(w.state().await, "ok");
    let key = w.key().await;
    // The system's dialog gives it as it is now.
    w.project = now;
    let f = w.puts("s-1", "tides", "claude", "project").await;
    let f = f.unwrap_err();
    assert!(f.message.contains("Update it instead"), "{}", f.message);
    w.has("s-1", "tides", "New.\n", &[]);
    let (token, _) = asked(w.asks("skills.update", key).await, "skill_update");
    w.says(&token, json!(true)).await.unwrap();
    let folder = w.project.join(".claude/skills/tides");
    assert!(text_of(folder.join("SKILL.md")).contains("New."));
    assert_eq!(w.state().await, "ok");
}

#[cfg(unix)]
#[tokio::test]
async fn no_execute_permission() {
    use std::os::unix::fs::PermissionsExt;
    let w = world().await;
    w.has("s-1", "tides", "Read.\n", &[RUN, ("bin/tool", b"\x7fELF")]);
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    for folder in [w.claude("tides"), w.copilot("tides")] {
        for file in tree(&folder) {
            let path = folder.join(&file);
            let mode = path.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0, "{file}");
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
#[tokio::test]
async fn skill_files_are_marked_as_downloaded() {
    use super::super::super::testing::is_marked;
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let folder = w.claude("tides");
    for file in tree(&folder) {
        assert!(is_marked(&folder.join(&file)), "{file}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_failed_write_leaves_the_old_copy() {
    use std::os::unix::fs::PermissionsExt;
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    let key = w.key().await;
    write(w.claude("tides").join("SKILL.md"), "mine");
    write(w.copilot("tides").join("own.md"), "mine too");
    let before = (tree(&w.home), w.installed().await);
    // The second of the two places can't be written; nor can a name that is too long for a disk.
    let holder = w.home.join(".copilot/skills");
    let set =
        |mode| std::fs::set_permissions(&holder, std::fs::Permissions::from_mode(mode)).unwrap();
    let long = format!("{}.md", "a".repeat(300));
    for (mode, files) in [
        (0o555, vec![GUIDE]),
        (0o755, vec![(long.as_str(), b"x".as_slice())]),
    ] {
        w.has("s-1", "tides", "New.\n", &files);
        let (token, _) = asked(w.asks("skills.update", key.clone()).await, "skill_update");
        set(mode);
        let f = w.says(&token, json!(true)).await;
        set(0o755);
        assert!(f.is_err(), "{mode:o}");
        assert_eq!((tree(&w.home), w.installed().await), before, "{mode:o}");
        assert_eq!(text_of(w.claude("tides").join("SKILL.md")), "mine");
    }
    // An install that fails leaves nothing, on the disk and on the list.
    w.has("s-2", "waves", "x\n", &[(&long, b"x")]);
    assert!(w.puts("s-2", "waves", "both", "user").await.is_err());
    w.has("s-2", "waves", "x\n", &[]);
    set(0o555);
    assert!(w.puts("s-2", "waves", "both", "user").await.is_err());
    set(0o755);
    assert_eq!((tree(&w.home), w.installed().await), before);
}

/// A refusal is the answer to the plugin's own call: of a project it has the last part of the folder,
/// like the list. Connect's dialog says all of the path.
#[tokio::test]
async fn a_plugin_is_not_told_where_a_project_lies() {
    let w = world().await;
    w.tides();
    w.has("s-2", "waves", "Listen.\n", &[]);
    w.puts("s-1", "tides", "claude", "project").await.unwrap();
    w.puts("s-2", "waves", "claude", "project").await.unwrap();
    let holder = w.project.join(".claude").join("skills");
    write(holder.join("own/own.md"), "own");
    write(holder.join("file"), "x");
    for (name, words) in [
        ("tides", "Update it instead"),
        ("waves", "Another skill"),
        ("own", "isn't on Connect's list"),
        ("file", "is in the way"),
    ] {
        let (token, _) = w.opened(json!({"id": "s-1"})).await;
        w.env.picker.next(&w.project);
        w.peeks(&token, json!({"folder": true})).await.unwrap();
        let mut ask = json!({"name": name, "agent": "claude", "scope": "project"});
        let whole = holder.join(name).display().to_string();
        let shown = w.peeks(&token, ask.clone()).await.unwrap_err();
        ask["folders"] = json!([whole]);
        let told = w.says(&token, ask).await.unwrap_err();
        for (f, place) in [
            (shown, whole),
            (told, format!("harbor/.claude/skills/{name}")),
        ] {
            assert!(f.message.contains(words), "{}", f.message);
            let place = format!("“{place}”");
            assert!(f.message.contains(&place), "{place}: {}", f.message);
        }
    }
    // Connect was ended when the old folder had made room for the new one, and another came there.
    let list = w.env.dir.path().join("private/codemie/installed.json");
    let mut now: Value = serde_json::from_str(&text_of(&list)).unwrap();
    let (id, item) = ("a".repeat(32), &mut now["items"][0]);
    assert_eq!(item["name"], "tides");
    item["next"] =
        json!({"id": id, "stage": "ready", "title": "tides", "seen": null, "files": item["files"]});
    let key = json!({"key": item["key"]});
    write(&list, &now.to_string());
    let old = format!(".connect-old-{id}-tides");
    std::fs::rename(holder.join("tides"), holder.join(&old)).unwrap();
    let new = holder.join(format!(".connect-new-{id}-tides"));
    write(new.join("SKILL.md"), "new");
    write(holder.join("tides/own.md"), "own");
    let (token, _) = asked(w.asks("skills.update", key).await, "skill_update");
    let f = w.says(&token, json!(true)).await.unwrap_err();
    let place = format!("“harbor/.claude/skills/{old}”");
    assert!(f.message.contains(&place), "{}", f.message);
}

/// The dialog goes on with the project the user picked last; a folder that isn't one is refused.
#[tokio::test]
async fn a_project_comes_from_the_systems_dialog() {
    let w = world().await;
    w.tides();
    let (token, _) = w.opened(json!({"id": "s-1"})).await;
    let pick = async |folder: &Path| {
        w.env.picker.next(folder);
        w.peeks(&token, json!({"folder": true})).await
    };
    // The home folder is every project's, and the disk nobody's.
    assert_eq!(pick(&w.home).await.unwrap_err().code, "bad");
    assert_eq!(pick(Path::new("/")).await.unwrap_err().code, "bad");
    assert_eq!(pick(&w.home.join("gone")).await.unwrap_err().code, "bad");
    let none = w.peeks(&token, json!({"folder": true})).await.unwrap();
    assert_eq!(none, json!({"folder": null}));
    // A link to a project is that project.
    let way = w.env.dir.path().join("way");
    link(&w.project, &way);
    let real = json!({"folder": w.project.display().to_string()});
    assert_eq!(pick(&way).await.unwrap(), real);
    // Closing the next one keeps it.
    let kept = w.peeks(&token, json!({"folder": true})).await.unwrap();
    assert_eq!(kept, real);
    for odd in [
        json!({"folder": "/tmp"}),
        json!({"folder": false}),
        json!({"folder": true, "file": "SKILL.md"}),
        json!({}),
    ] {
        assert_eq!(w.peeks(&token, odd).await.unwrap_err().code, "bad");
    }
    let choice = json!({"name": "tides", "agent": "copilot", "scope": "project"});
    w.takes(&token, choice).await.unwrap();
    assert_eq!(tree(&w.project.join(".github/skills/tides")).len(), 3);
}
