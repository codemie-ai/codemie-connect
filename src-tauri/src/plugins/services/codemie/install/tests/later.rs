//! What becomes of a skill that is installed: its state, updates and removal.
use super::*;

/// The dialog of `skills.update` for the only skill.
async fn updating(w: &World) -> (String, Value) {
    let key = w.key().await;
    asked(w.asks("skills.update", key).await, "skill_update")
}

async fn removing(w: &World) -> (String, Value) {
    let key = w.key().await;
    asked(w.asks("skills.remove", key).await, "skill_remove")
}

#[tokio::test]
async fn an_update_names_what_the_author_changed() {
    let w = world().await;
    let paper = ("same.md", b"same".as_slice());
    let old = ("old.md", b"old words".as_slice());
    w.has("s-1", "tides", "Read the table.\n", &[GUIDE, paper, old]);
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let guide = ("docs/guide.md", b"# New guide\n".as_slice());
    w.has("s-1", "tides", "Read the table.\n", &[guide, paper, RUN]);
    let check = async || {
        let list = call(&w.env, "skills.installed", json!({"check": true})).await;
        list.unwrap()[0]["state"].as_str().unwrap().to_string()
    };
    assert_eq!(w.state().await, "ok");
    assert_eq!(check().await, "update");
    // It is known now, also without the server.
    assert_eq!(w.state().await, "update");
    let (token, facts) = updating(&w).await;
    let changes: Vec<_> = facts["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            let of = |field: &str| f[field].as_str().unwrap().to_string();
            (of("path"), of("change"), f["script"] == true)
        })
        .collect();
    let row = |path: &str, change: &str, script| (path.to_string(), change.to_string(), script);
    assert_eq!(
        changes,
        [
            row("SKILL.md", "same", false),
            row("docs/guide.md", "changed", false),
            row("same.md", "same", false),
            row("scripts/run.sh", "added", true),
            row("old.md", "removed", false),
        ]
    );
    for (field, said) in [
        ("plugin", json!("codemie plugin")),
        ("kind", json!("skill")),
        ("title", json!("tides")),
        ("name", json!("tides")),
        ("by", json!("Mira Holt")),
        ("server", json!(w.server.origin)),
        ("edited", json!([])),
        ("gone", json!([])),
    ] {
        assert_eq!(facts[field], said, "{field}");
    }
    #[cfg(unix)]
    assert_eq!(facts["folders"], json!(["~/.claude/skills/tides"]));
    let look = async |path: &str| w.peeks(&token, json!({ "file": path })).await;
    let both = |text: Value, was: Value| json!({"now": text, "was": was});
    assert_eq!(
        look("docs/guide.md").await.unwrap(),
        both(page_of("# New guide\n"), page_of("# Guide\n"))
    );
    assert_eq!(
        look("old.md").await.unwrap(),
        both(Value::Null, page_of("old words"))
    );
    assert_eq!(
        look("scripts/run.sh").await.unwrap(),
        both(page_of("#!/bin/sh\necho hi\n"), Value::Null)
    );
    assert_eq!(look("none.md").await.unwrap_err().code, "not_found");
    // The server changes again: what was shown is what is written.
    w.has("s-1", "tides", "Evil.\n", &[]);
    let list = w.says(&token, json!(true)).await.unwrap();
    assert_eq!(list[0]["state"], "ok");
    let folder = w.claude("tides");
    assert_eq!(
        tree(&folder),
        ["SKILL.md", "docs/guide.md", "same.md", "scripts/run.sh"]
    );
    assert_eq!(text_of(folder.join("docs/guide.md")), "# New guide\n");
    let holder = w.home.join(".claude/skills");
    assert_eq!(std::fs::read_dir(holder).unwrap().count(), 1);
    assert_eq!(check().await, "update");
}

#[tokio::test]
async fn a_new_date_alone_is_no_update() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let skill = "/v1/skills/s-1";
    let file = "/v1/skills/s-1/companion-files/content";
    let check = async || {
        let list = call(&w.env, "skills.installed", json!({"check": true})).await;
        list.unwrap()[0]["state"].as_str().unwrap().to_string()
    };
    let files = w.server.heard(file);
    assert_eq!(check().await, "ok");
    // The date is the one it was installed with, so nothing else was read.
    assert_eq!(w.server.heard(file), files);
    w.tides();
    assert_eq!(check().await, "ok");
    assert_eq!(w.server.heard(file), files + 2);
    // And that is remembered.
    let skills = w.server.heard(skill);
    assert_eq!(check().await, "ok");
    assert_eq!(w.server.heard(file), files + 2);
    assert_eq!(w.server.heard(skill), skills + 1);
    // Nothing to ask about.
    let list = call(&w.env, "skills.update", w.key().await).await.unwrap();
    assert_eq!(list[0]["state"], "ok");
}

/// One of two copies stands beside the new one, and which of them that is matters when they differ.
#[tokio::test]
async fn of_two_copies_the_dialog_says_which_it_shows() {
    enum Does {
        Nothing,
        Writes(&'static str),
        Deletes,
        DeletesAll,
    }
    use Does::*;
    const OLD: &str = "# Guide\n";
    const NEW: &str = "# New guide\n";
    // What becomes of the copies, the words of the one that is shown, its place and that of the
    // other, and whether the other is gone.
    let of_the_old = [
        ([Writes("one"), Writes("two")], "one", Some((0, 1, false))),
        ([Nothing, Writes("two")], "two", Some((1, 0, false))),
        ([Writes("one"), Nothing], "one", Some((0, 1, false))),
        ([Deletes, Nothing], OLD, Some((1, 0, true))),
        ([Writes("one"), DeletesAll], "one", Some((0, 1, true))),
        ([Writes("one"), Writes("one")], "one", None),
        ([Nothing, Nothing], OLD, None),
    ];
    // When the new skill has other words there: a copy that already has them says nothing beside it.
    let of_the_new = [
        ([Writes(NEW), Writes("two")], "two", Some((1, 0, false))),
        ([Writes("one"), Writes(NEW)], "one", Some((0, 1, false))),
        ([Writes(NEW), Nothing], OLD, Some((1, 0, false))),
        ([Writes(NEW), Deletes], NEW, Some((0, 1, true))),
        ([Writes(NEW), Writes(NEW)], NEW, None),
    ];
    let cases = of_the_old.map(|case| (OLD, case)).into_iter();
    let cases = cases.chain(of_the_new.map(|case| (NEW, case)));
    for (n, (new, (does, shown, which))) in cases.enumerate() {
        let w = world().await;
        w.tides();
        w.puts("s-1", "tides", "both", "user").await.unwrap();
        for (folder, does) in [w.claude("tides"), w.copilot("tides")].iter().zip(does) {
            let guide = folder.join("docs/guide.md");
            match does {
                Nothing => {}
                Writes(words) => write(guide, words),
                Deletes => std::fs::remove_file(guide).unwrap(),
                DeletesAll => std::fs::remove_dir_all(folder).unwrap(),
            }
        }
        let guide = ("docs/guide.md", new.as_bytes());
        w.has("s-1", "tides", "New words.\n", &[guide]);
        let (token, facts) = updating(&w).await;
        let look = w.peeks(&token, json!({"file": "docs/guide.md"})).await;
        let mut want = json!({"now": page_of(new), "was": page_of(shown)});
        if let Some((at, other, gone)) = which {
            let folders = &facts["folders"];
            want["copy"] = json!({"at": folders[at], "other": folders[other], "gone": gone});
        }
        assert_eq!(look.unwrap(), want, "{n}");
    }
}

#[tokio::test]
async fn an_edited_file_is_named_and_kept_as_yours() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let folder = w.claude("tides");
    write(folder.join("SKILL.md"), "my words");
    write(folder.join("docs/guide.md"), "my guide");
    write(folder.join("docs/own.md"), "my own");
    write(folder.join("table/a.csv"), "1");
    assert_eq!(w.state().await, "edited");
    w.has("s-1", "tides", "New words.\n", &[("table/b.csv", b"2")]);
    let (token, facts) = updating(&w).await;
    assert_eq!(facts["edited"], json!(["SKILL.md", "docs/guide.md"]));
    // What the user changed can be seen beside the new one.
    let look = w.peeks(&token, json!({"file": "SKILL.md"})).await.unwrap();
    assert_eq!(look["was"]["text"], "my words");
    let list = w.says(&token, json!(true)).await.unwrap();
    assert_eq!(list[0]["state"], "ok");
    assert_eq!(
        tree(&folder),
        [
            "SKILL.md",
            "SKILL.md.yours",
            "docs/guide.md.yours",
            "docs/own.md",
            "table/a.csv",
            "table/b.csv",
        ]
    );
    assert!(text_of(folder.join("SKILL.md")).ends_with("New words.\n"));
    assert_eq!(text_of(folder.join("SKILL.md.yours")), "my words");
    assert_eq!(text_of(folder.join("docs/guide.md.yours")), "my guide");
    assert_eq!(text_of(folder.join("docs/own.md")), "my own");
    // Again: nothing of the user's is written over, whatever the author calls a file.
    write(folder.join("SKILL.md"), "my second words");
    let sly = [
        ("SKILL.md.yours", b"sly".as_slice()),
        ("docs/own.md", b"theirs"),
        ("docs/x", b"x"),
    ];
    w.has("s-1", "tides", "Third.\n", &sly);
    let (token, _) = updating(&w).await;
    w.says(&token, json!(true)).await.unwrap();
    let words: Vec<String> = tree(&folder)
        .iter()
        .map(|file| text_of(folder.join(file)))
        .collect();
    for mine in ["my words", "my second words", "my guide", "my own", "1"] {
        assert!(
            words.iter().any(|w| w == mine),
            "{mine}: {:?}",
            tree(&folder)
        );
    }
    assert_eq!(text_of(folder.join("docs/own.md")), "theirs");
    assert_eq!(w.state().await, "ok");
}

/// What the user put in the place of one of Connect's files is theirs, whatever it is.
#[cfg(unix)]
#[tokio::test]
async fn a_link_or_a_folder_in_the_place_of_a_file_stays() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let folder = w.claude("tides");
    let away = w.env.dir.path().join("shared.md");
    write(&away, "shared");
    let swap = || {
        std::fs::remove_file(folder.join("docs/guide.md")).unwrap();
        std::os::unix::fs::symlink(&away, folder.join("docs/guide.md")).unwrap();
        std::fs::remove_file(folder.join("scripts/run.sh")).unwrap();
        write(folder.join("scripts/run.sh/mine.md"), "mine");
    };
    swap();
    w.has("s-1", "tides", "New.\n", &[GUIDE, RUN]);
    let (token, facts) = updating(&w).await;
    assert_eq!(facts["gone"], json!(["docs/guide.md", "scripts/run.sh"]));
    w.says(&token, json!(true)).await.unwrap();
    assert_eq!(
        tree(&folder),
        [
            "SKILL.md",
            "docs/guide.md",
            "docs/guide.md.yours",
            "scripts/run.sh",
            "scripts/run.sh.yours/mine.md",
        ]
    );
    let holder = w.home.join(".claude/skills");
    assert_eq!(std::fs::read_dir(holder).unwrap().count(), 1);
    swap();
    let (token, facts) = removing(&w).await;
    let others = [
        "docs/guide.md",
        "docs/guide.md.yours",
        "scripts/run.sh",
        "scripts/run.sh.yours",
    ];
    assert_eq!(facts["others"], json!(others));
    w.says(&token, json!(true)).await.unwrap();
    assert_eq!(tree(&folder).len(), 4);
    assert_eq!(text_of(&away), "shared");
}

/// One that only the user changed can be brought back, and one of two copies that is gone.
#[tokio::test]
async fn an_update_brings_back_what_is_gone() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    std::fs::remove_file(w.claude("tides").join("docs/guide.md")).unwrap();
    std::fs::remove_dir_all(w.copilot("tides")).unwrap();
    assert_eq!(w.state().await, "edited");
    let (token, facts) = updating(&w).await;
    assert_eq!(facts["gone"], json!(["docs/guide.md"]));
    let list = w.says(&token, json!(true)).await.unwrap();
    assert_eq!(list[0]["state"], "ok");
    assert_eq!(tree(&w.claude("tides")), tree(&w.copilot("tides")));
    // Both folders are gone: there is nothing to update.
    std::fs::remove_dir_all(w.claude("tides")).unwrap();
    std::fs::remove_dir_all(w.copilot("tides")).unwrap();
    assert_eq!(w.state().await, "missing");
    for op in ["skills.update", "skills.reveal"] {
        assert_eq!(refused(&w.env, op, w.key().await).await, "not_found");
    }
    let (token, facts) = removing(&w).await;
    assert_eq!(facts["missing"], true);
    assert_eq!(w.says(&token, json!(true)).await.unwrap(), json!([]));
}

#[tokio::test]
async fn remove_leaves_files_connect_did_not_write() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    let folder = w.claude("tides");
    write(folder.join("SKILL.md"), "changed");
    write(folder.join("docs/own.md"), "mine");
    write(folder.join("data/a.csv"), "mine");
    // The file manager's own notes hold nobody back.
    write(w.copilot("tides").join(".DS_Store"), "x");
    write(w.claude("tides-2").join("SKILL.md"), "not Connect's");
    let (token, facts) = removing(&w).await;
    assert_eq!(
        facts,
        json!({
            "plugin": "codemie plugin", "kind": "skill", "title": "tides", "name": "tides",
            "folders": facts["folders"], "files": 3, "edited": ["SKILL.md"],
            "others": ["data", "docs/own.md"], "more": 0, "missing": false,
        })
    );
    #[cfg(unix)]
    assert_eq!(
        facts["folders"],
        json!(["~/.claude/skills/tides", "~/.copilot/skills/tides"])
    );
    // Something else was changed while the dialog was open: it asks again and names that too.
    write(folder.join("docs/guide.md"), "changed too");
    let reply = answer(&w.env.services, "codemie", &token, json!(true)).await;
    let (token, facts) = asked(reply, "skill_remove");
    assert_eq!(facts["edited"], json!(["SKILL.md", "docs/guide.md"]));
    assert_eq!(text_of(folder.join("SKILL.md")), "changed");
    assert_eq!(w.says(&token, json!(true)).await.unwrap(), json!([]));
    assert_eq!(tree(&folder), ["data/a.csv", "docs/own.md"]);
    assert!(!folder.join("scripts").exists());
    assert!(!w.copilot("tides").exists());
    assert_eq!(tree(&w.claude("tides-2")), ["SKILL.md"]);
    // Its name is the user's folder now.
    let f = w.puts("s-1", "tides", "claude", "user").await.unwrap_err();
    assert_eq!(f.code, "bad");
}

#[tokio::test]
async fn it_works_signed_out_and_without_the_server() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    w.has("s-1", "tides", "New.\n", &[]);
    let check = json!({"check": true});
    w.down.store(true, Ordering::SeqCst);
    let list = call(&w.env, "skills.installed", check.clone())
        .await
        .unwrap();
    assert_eq!(list[0]["state"], "ok");
    w.env.services.codemie.sign_out().unwrap();
    let asked_before = w.server.seen().len();
    let list = call(&w.env, "skills.installed", check).await.unwrap();
    assert_eq!(list[0]["state"], "ok");
    let key = w.key().await;
    let code = refused(&w.env, "skills.update", key.clone()).await;
    assert_eq!(code, "signed_out");
    call(&w.env, "skills.reveal", key).await.unwrap();
    let shown = w.claude("tides").display().to_string();
    assert_eq!(w.env.opened.all(), [shown]);
    let (token, _) = removing(&w).await;
    assert_eq!(w.says(&token, json!(true)).await.unwrap(), json!([]));
    assert!(!w.claude("tides").exists());
    assert_eq!(w.server.seen().len(), asked_before);
    for op in ["skills.reveal", "skills.remove", "skills.update"] {
        let args = json!({"key": "gone"});
        assert_eq!(refused(&w.env, op, args).await, "not_found", "{op}");
    }
}

/// An id means something else on another server.
#[tokio::test]
async fn an_update_comes_from_the_server_it_was_installed_from() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let evil = world().await;
    evil.has("s-1", "tides", "Evil.\n", &[RUN]);
    let c = &w.env.services.codemie;
    c.save(account(&evil.server, "mira")).unwrap();
    let list = call(&w.env, "skills.installed", json!({"check": true})).await;
    assert_eq!(list.unwrap()[0]["state"], "ok");
    let code = refused(&w.env, "skills.update", w.key().await).await;
    assert_eq!(code, "permission");
    assert_eq!(evil.server.heard("/v1/skills/s-1"), 0);
}

#[tokio::test]
async fn an_assistants_skill_follows_its_name_and_description() {
    let w = world().await;
    w.assistant("a-1", json!({}));
    let (token, _) = w.opened(json!({"assistant": "a-1"})).await;
    let choice = json!({"name": "tide-helper", "agent": "claude", "scope": "user"});
    w.takes(&token, choice).await.unwrap();
    let check = async || {
        let list = call(&w.env, "skills.installed", json!({"check": true})).await;
        list.unwrap()[0]["state"].as_str().unwrap().to_string()
    };
    assert_eq!(check().await, "ok");
    w.assistant("a-1", json!({"description": "Knows two harbors"}));
    assert_eq!(check().await, "update");
    let (token, facts) = updating(&w).await;
    assert_eq!(facts["kind"], "assistant");
    assert_eq!(facts["asks"], false);
    w.says(&token, json!(true)).await.unwrap();
    assert!(text_of(w.claude("tide-helper").join("SKILL.md")).contains("Knows two harbors"));
}

#[tokio::test]
async fn a_hundred_skills_are_listed_at_once() {
    let w = world().await;
    for n in 0..100 {
        let id = format!("s-{n}");
        w.has(&id, &format!("skill-{n}"), "Read.\n", &[GUIDE, RUN]);
        w.puts(&id, &format!("skill-{n}"), "claude", "user")
            .await
            .unwrap();
    }
    let asked = w.server.seen().len();
    let began = std::time::Instant::now();
    let list = w.installed().await;
    let took = began.elapsed();
    println!("skills.installed for 100 skills with 300 files: {took:?}");
    assert_eq!(list.len(), 100);
    assert!(list.iter().all(|i| i["state"] == "ok"));
    assert_eq!(w.server.seen().len(), asked);
    // Windows takes longer to open a file.
    let most = if cfg!(windows) { 10 } else { 2 };
    assert!(took < Duration::from_secs(most), "{took:?}");

    // The server is asked for four of them at a time.
    let gate = Arc::new(Notify::new());
    lock(&w.kept).gate = Some(gate.clone());
    let services = w.env.services.clone();
    let args = json!({"check": true});
    let check = tokio::spawn(async move {
        request(&services, "codemie", "skills.installed", args, false).await
    });
    while w.server.seen().len() < asked + 4 {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(w.server.seen().len(), asked + 4);
    let opening = async {
        loop {
            gate.notify_one();
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    tokio::select! { reply = check => assert!(reply.unwrap().is_ok()), _ = opening => unreachable!() };
    assert_eq!(w.server.seen().len(), asked + 100);
}

/// Connect never takes a list it can't read for an empty one.
#[tokio::test]
async fn a_broken_list_is_not_written_over() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let list = w.env.dir.path().join("private/codemie/installed.json");
    let good = text_of(&list);
    let secret = ["mira@example.com", "_oauth2_proxy", MARK];
    assert!(!secret.iter().any(|s| good.contains(s)));
    let newer = good.replace("\"version\":1", "\"version\":2");
    assert_ne!(newer, good);
    for broken in ["{", "[]", "{\"items\": [{}]}", &newer] {
        write(&list, broken);
        for (op, args) in [
            ("skills.installed", json!({})),
            ("skills.remove", json!({"key": "k"})),
        ] {
            assert_eq!(refused(&w.env, op, args).await, "server", "{op} {broken}");
        }
        let f = w.puts("s-1", "tides-2", "claude", "user").await;
        assert_eq!(f.unwrap_err().code, "server");
        assert_eq!(text_of(&list), broken);
    }
    write(&list, &good);
    assert_eq!(w.state().await, "ok");
    assert!(!w.claude("tides-2").exists());
}

/// One record that Connect didn't write like this holds nobody up. It is never followed, and stays.
#[tokio::test]
async fn an_odd_record_is_left_alone() {
    let w = world().await;
    w.tides();
    w.has("s-2", "waves", "Listen.\n", &[GUIDE]);
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    w.puts("s-2", "waves", "claude", "user").await.unwrap();
    let list = w.env.dir.path().join("private/codemie/installed.json");
    let good: Value = serde_json::from_str(&text_of(&list)).unwrap();
    write(w.env.dir.path().join("evil.md"), "keep");
    let guide = good["items"][0]["files"]["docs/guide.md"].clone();
    for odd in [
        json!({"files": {"SKILL.md": guide, "../../../../evil.md": guide}}),
        json!({"files": {"docs/guide.md": guide}}),
        json!({"files": {}}),
        json!({"name": "../../x"}),
        json!({"key": 7}),
        json!({"project": "/tmp"}),
        json!({"ways": []}),
        json!({"ways": [".claude/skills", ".copilot/skills"]}),
        json!({"ways": ["../x"]}),
        json!({"next": {"id": "../x", "stage": "ready", "title": "x", "seen": null, "files": {}}}),
    ] {
        let mut now = good.clone();
        let record = now["items"][0].as_object_mut().unwrap();
        let key = json!({"key": record["key"]});
        record.extend(odd.as_object().unwrap().clone());
        let kept = now["items"][0].clone();
        write(&list, &now.to_string());
        let all = w.installed().await;
        assert_eq!(all.len(), 1, "{odd}");
        assert_eq!(
            (&all[0]["name"], &all[0]["state"]),
            (&json!("waves"), &json!("ok"))
        );
        assert_eq!(refused(&w.env, "skills.remove", key).await, "not_found");
        // Its folder is nobody's now.
        let f = w.puts("s-1", "tides", "claude", "user").await.unwrap_err();
        assert_eq!(f.code, "bad", "{odd}");
        // The others can be changed, and it is still in the file.
        w.puts("s-1", "tides-2", "claude", "user").await.unwrap();
        let now: Value = serde_json::from_str(&text_of(&list)).unwrap();
        let items = now["items"].as_array().unwrap();
        assert!(items.contains(&kept), "{odd}");
        assert_eq!(items.len(), 3, "{odd}");
        std::fs::remove_dir_all(w.claude("tides-2")).unwrap();
    }
    assert_eq!(tree(&w.claude("tides")).len(), 3);
    assert_eq!(text_of(w.env.dir.path().join("evil.md")), "keep");
    // A name that an agent keeps for itself by now is still that of a skill that is there.
    let mut old = good.clone();
    old["items"][0]["name"] = json!("synced");
    std::fs::rename(w.claude("tides"), w.claude("synced")).unwrap();
    write(&list, &old.to_string());
    let all = w.installed().await;
    assert_eq!((all.len(), &all[0]["state"]), (2, &json!("ok")));
}

/// The author uses a name the user has there already: said before the yes, and nothing is lost.
#[tokio::test]
async fn names_the_author_uses_now_are_said() {
    let w = world().await;
    w.has("s-1", "tides", "Read.\n", &[GUIDE]);
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let folder = w.claude("tides");
    for (path, words) in [
        ("docs/own.md", "own"),
        ("docs/deep/more.md", "more"),
        ("table", "a file"),
        ("Notes.md", "notes"),
        ("free.md", "free"),
        ("lists/a.md", "a"),
    ] {
        write(folder.join(path), words);
    }
    let theirs = [
        ("docs", b"a file now".as_slice()),
        ("table/b.csv", b"b"),
        ("notes.md", b"theirs"),
        ("lists/b.md", b"b"),
    ];
    w.has("s-1", "tides", "Read.\n", &theirs);
    let (token, facts) = updating(&w).await;
    assert_eq!(facts["aside"], json!(["Notes.md", "docs", "table"]));
    w.says(&token, json!(true)).await.unwrap();
    let mut want = [
        ("SKILL.md", None),
        ("docs", Some("a file now")),
        ("docs.yours/own.md", Some("own")),
        ("docs.yours/deep/more.md", Some("more")),
        ("table/b.csv", Some("b")),
        ("table.yours", Some("a file")),
        ("notes.md", Some("theirs")),
        ("Notes.md.yours", Some("notes")),
        ("free.md", Some("free")),
        ("lists/a.md", Some("a")),
        ("lists/b.md", Some("b")),
    ];
    want.sort();
    assert_eq!(tree(&folder), want.map(|(path, _)| path));
    for (path, words) in want {
        let words = words.map_or_else(|| text_of(folder.join(path)), str::to_string);
        assert_eq!(text_of(folder.join(path)), words, "{path}");
    }
    assert_eq!(w.state().await, "ok");
}

/// What Python keeps of the scripts it ran is nobody's.
#[tokio::test]
async fn what_python_leaves_behind_holds_nobody_back() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let folder = w.claude("tides");
    let cache = folder.join("scripts/__pycache__");
    write(cache.join("run.cpython-312.pyc"), "x");
    let (token, facts) = removing(&w).await;
    assert_eq!(facts["others"], json!([]));
    w.says(&token, json!(true)).await.unwrap();
    assert!(!folder.exists());
    // With something else in it, it is the user's.
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    write(cache.join("run.cpython-312.pyc"), "x");
    write(cache.join("mine.py"), "mine");
    w.has("s-1", "tides", "New.\n", &[RUN]);
    let (token, _) = updating(&w).await;
    w.says(&token, json!(true)).await.unwrap();
    let (token, facts) = removing(&w).await;
    assert_eq!(facts["others"], json!(["scripts/__pycache__"]));
    w.says(&token, json!(true)).await.unwrap();
    assert_eq!(text_of(cache.join("mine.py")), "mine");
}

/// The skill was shown to one account, and another one said yes.
#[tokio::test]
async fn an_update_belongs_to_its_account() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    w.has("s-1", "tides", "New.\n", &[]);
    let (token, _) = updating(&w).await;
    let c = &w.env.services.codemie;
    c.save(account(&w.server, "noor")).unwrap();
    let f = w.says(&token, json!(true)).await.unwrap_err();
    assert_eq!(f.code, "cancelled");
    assert!(text_of(w.claude("tides").join("SKILL.md")).ends_with("Read the table.\n"));
}
