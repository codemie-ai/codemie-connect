//! What the dialogs of skills need from Rust.
use super::*;
use crate::plugins::host::HostServices;

/// What the window wants of the facts of each dialog, and of which type (`ui/plugins/codemie-facts.js`):
/// with one missing it shows no dialog at all.
fn wanted(kind: &str) -> BTreeMap<&'static str, &'static str> {
    let skill = [
        ("plugin", "str"),
        ("kind", "str"),
        ("title", "str"),
        ("by", "str?"),
        ("about", "str?"),
        ("server", "str"),
        ("name", "str"),
        ("kits", "[str]"),
        ("mcp", "[str]"),
        ("asks", "bool?"),
        ("left", "[path]"),
        ("leftMore", "num"),
        ("reads", "[str]"),
        ("readsMore", "num"),
        ("runs", "[start left end]"),
        ("runsMore", "num"),
    ];
    let update = [
        ("folders", "[str]"),
        ("edited", "[str]"),
        ("gone", "[str]"),
        ("aside", "[str]"),
        ("files", "[path size? script change]"),
    ];
    let remove = [
        ("plugin", "str"),
        ("kind", "str"),
        ("title", "str"),
        ("name", "str"),
        ("folders", "[str]"),
        ("files", "num"),
        ("edited", "[str]"),
        ("others", "[str]"),
        ("more", "num"),
        ("missing", "bool"),
    ];
    match kind {
        "skill_install" => {
            let files = ("files", "[path size script]");
            skill.into_iter().chain([files]).collect()
        }
        "skill_update" => skill.into_iter().chain(update).collect(),
        "skill_remove" => remove.into_iter().collect(),
        other => panic!("{other}"),
    }
}

fn is_of(fact: &Value, wanted: &str) -> bool {
    if let Some(wanted) = wanted.strip_suffix('?') {
        return fact.is_null() || is_of(fact, wanted);
    }
    if let Some(inside) = wanted.strip_prefix('[').and_then(|w| w.strip_suffix(']')) {
        return fact
            .as_array()
            .is_some_and(|all| all.iter().all(|one| is_of(one, inside)));
    }
    match wanted {
        "str" => fact.is_string(),
        "num" => fact.is_u64(),
        "bool" => fact.is_boolean(),
        fields => {
            let of = |field: &str| match field {
                "path" | "change" | "start" | "end" => "str",
                "size" | "left" => "num",
                "size?" => "num?",
                "script" => "bool",
                other => panic!("{other}"),
            };
            let mut fields = fields.split(' ');
            fields.all(|field| is_of(&fact[field.trim_end_matches('?')], of(field)))
        }
    }
}

fn is_whole(kind: &str, facts: &Value) {
    let wanted = wanted(kind);
    let names: BTreeSet<&str> = facts
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(names, wanted.keys().copied().collect(), "{kind}");
    for (name, of) in &wanted {
        assert!(is_of(&facts[name], of), "{kind}.{name}: {}", facts[name]);
    }
}

#[tokio::test]
async fn the_facts_are_the_ones_the_window_knows() {
    let w = world().await;
    w.has(
        "s-1",
        "tides",
        "See @docs/guide.md\n",
        &[GUIDE, RUN, (".x", b"")],
    );
    w.assistant("a-1", json!({}));
    for args in [json!({"id": "s-1"}), json!({"assistant": "a-1"})] {
        let (token, facts) = w.opened(args).await;
        is_whole("skill_install", &facts);
        let _ = w.says(&token, Value::Null).await;
    }
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    write(w.claude("tides").join("SKILL.md"), "mine");
    write(w.claude("tides").join("new.md"), "mine");
    std::fs::remove_file(w.claude("tides").join("docs/guide.md")).unwrap();
    w.has(
        "s-1",
        "tides",
        "Read.\n",
        &[GUIDE, ("new.md", b"new"), (".x", b"")],
    );
    let key = w.key().await;
    let (token, facts) = asked(w.asks("skills.update", key.clone()).await, "skill_update");
    for full in ["edited", "gone", "aside", "left", "files", "folders"] {
        assert!(!facts[full].as_array().unwrap().is_empty(), "{full}");
    }
    is_whole("skill_update", &facts);
    let _ = w.says(&token, Value::Null).await;
    let (token, facts) = asked(w.asks("skills.remove", key.clone()).await, "skill_remove");
    is_whole("skill_remove", &facts);
    let _ = w.says(&token, Value::Null).await;
    std::fs::remove_dir_all(&w.home).unwrap();
    let (_, facts) = asked(w.asks("skills.remove", key).await, "skill_remove");
    is_whole("skill_remove", &facts);
}

/// A long skill takes a while to read: the time begins again with each look, for an hour in all.
#[tokio::test]
async fn whoever_reads_has_time() {
    const MINUTE: Duration = Duration::from_secs(60);
    let w = world().await;
    w.tides();
    let look = json!({"file": "SKILL.md"});
    // Without a look, ten minutes as everywhere.
    let (token, _) = w.opened(json!({"id": "s-1"})).await;
    tokio::time::pause();
    tokio::time::advance(11 * MINUTE).await;
    assert_eq!(
        w.peeks(&token, look.clone()).await.unwrap_err().code,
        "not_found"
    );
    tokio::time::resume();
    // With looks, up to an hour.
    let (token, _) = w.opened(json!({"id": "s-1"})).await;
    tokio::time::pause();
    for _ in 0..6 {
        tokio::time::advance(9 * MINUTE).await;
        w.peeks(&token, look.clone()).await.unwrap();
    }
    tokio::time::advance(5 * MINUTE).await;
    w.peeks(&token, look.clone()).await.unwrap();
    tokio::time::advance(2 * MINUTE).await;
    assert_eq!(w.peeks(&token, look).await.unwrap_err().code, "not_found");
    assert_eq!(
        w.says(&token, Value::Null).await.unwrap_err().code,
        "not_found"
    );
}

/// The window shows these words beside one field, so they say what is wrong.
#[tokio::test]
async fn a_target_that_cannot_be_says_why() {
    let w = world().await;
    w.tides();
    w.has("s-2", "waves", "Listen.\n", &[]);
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    w.puts("s-2", "waves", "claude", "user").await.unwrap();
    std::fs::create_dir_all(w.claude("own")).unwrap();
    write(w.claude("a-file"), "x");
    let (token, _) = w.opened(json!({"id": "s-1"})).await;
    for (name, scope, words) in [
        ("Tides", "user", vec!["name", "a to z"]),
        ("nul", "user", vec!["name", "keeps for itself"]),
        ("high", "project", vec!["project's folder"]),
        ("own", "user", vec!["~/.claude/skills/own", "another name"]),
        (
            "waves",
            "user",
            vec!["~/.claude/skills/waves", "Another skill"],
        ),
        ("tides", "user", vec!["~/.claude/skills/tides", "Update it"]),
        (
            "a-file",
            "user",
            vec!["~/.claude/skills/a-file", "in the way"],
        ),
    ] {
        let ask = json!({"name": name, "agent": "claude", "scope": scope});
        let f = w.peeks(&token, ask).await.unwrap_err();
        assert_eq!(f.code, "bad", "{name}");
        for word in words {
            assert!(f.message.contains(word), "{name}: {}", f.message);
        }
    }
}

/// A yes is for the folders the dialog showed.
#[tokio::test]
async fn a_yes_names_its_folders() {
    let w = world().await;
    w.tides();
    let other = w.project.parent().unwrap().join("pier");
    std::fs::create_dir_all(&other).unwrap();
    let target = json!({"name": "tides", "agent": "both", "scope": "project"});
    let with = |folders: &Value| {
        let mut choice = target.clone();
        choice["folders"] = folders.clone();
        choice
    };
    let open = async || {
        let (token, _) = w.opened(json!({"id": "s-1"})).await;
        w.env.picker.next(&w.project);
        w.peeks(&token, json!({"folder": true})).await.unwrap();
        let named = w.peeks(&token, target.clone()).await.unwrap();
        (token, named["folders"].clone())
    };
    // Another project is chosen before the window has drawn the folders of the first one again.
    let (token, folders) = open().await;
    w.env.picker.next(&other);
    w.peeks(&token, json!({"folder": true})).await.unwrap();
    let f = w.says(&token, with(&folders)).await.unwrap_err();
    assert_eq!(f.code, "bad");
    assert!(f.message.contains("folders"), "{}", f.message);
    for wrong in [
        json!([]),
        json!([folders[0]]),
        json!([folders[1], folders[0]]),
        json!([folders[0], folders[1], "/tmp"]),
        Value::Null,
        folders[0].clone(),
    ] {
        let (token, _) = open().await;
        let f = w.says(&token, with(&wrong)).await.unwrap_err();
        assert_eq!(f.code, "bad", "{wrong}");
    }
    let (token, _) = open().await;
    assert_eq!(
        w.says(&token, target.clone()).await.unwrap_err().code,
        "bad"
    );
    assert!(tree(&w.project).is_empty() && tree(&other).is_empty());
    let (token, folders) = open().await;
    w.says(&token, with(&folders)).await.unwrap();
    assert_eq!(tree(&w.project).len(), 6);
}

/// A skill goes before a command of the same name, and a skill of the user before one of a project.
#[tokio::test]
async fn a_name_that_is_used_already_is_said() {
    let w = world().await;
    w.tides();
    w.has("s-2", "waves", "Listen.\n", &[]);
    for file in [
        ".claude/commands/review.md",
        ".claude/commands/team/ship.md",
        ".claude/commands/notes.txt",
        ".copilot/skills/lint/SKILL.md",
    ] {
        write(w.home.join(file), "x");
    }
    for file in [".claude/commands/review.md", ".claude/commands/deploy.md"] {
        write(w.project.join(file), "x");
    }
    w.puts("s-2", "waves", "claude", "project").await.unwrap();
    let (token, _) = w.opened(json!({"id": "s-1"})).await;
    w.env.picker.next(&w.project);
    w.peeks(&token, json!({"folder": true})).await.unwrap();
    for (name, agent, scope, takes) in [
        ("review", "claude", "user", vec!["your command /review"]),
        ("ship", "both", "user", vec!["your command /ship"]),
        ("review", "copilot", "user", vec![]),
        ("notes", "claude", "user", vec![]),
        ("deploy", "claude", "user", vec![]),
        (
            "deploy",
            "claude",
            "project",
            vec!["the project's command /deploy"],
        ),
        (
            "review",
            "both",
            "project",
            vec!["your command /review", "the project's command /review"],
        ),
        (
            "lint",
            "copilot",
            "project",
            vec!["your skill ~/.copilot/skills/lint"],
        ),
        ("lint", "claude", "project", vec![]),
        (
            "waves",
            "claude",
            "user",
            vec!["the skill waves of the project harbor"],
        ),
        ("waves", "copilot", "user", vec![]),
        ("tides", "both", "user", vec![]),
    ] {
        let ask = json!({"name": name, "agent": agent, "scope": scope});
        let named = w.peeks(&token, ask).await.unwrap();
        let said = named["takes"]
            .as_str()
            .map(|s| s.split(" and ").collect::<Vec<_>>());
        let want = Some(takes).filter(|t| !t.is_empty());
        assert_eq!(said, want, "{name} {agent} {scope}");
    }
    // Nobody looks through a link out of a project.
    #[cfg(unix)]
    {
        std::fs::remove_dir_all(w.project.join(".claude/commands")).unwrap();
        let out = w.env.dir.path().join("out");
        write(out.join("deploy.md"), "x");
        spots::link(&out, &w.project.join(".claude/commands"));
        let ask = json!({"name": "deploy", "agent": "claude", "scope": "project"});
        assert_eq!(w.peeks(&token, ask).await.unwrap()["takes"], Value::Null);
    }
}

/// A plugin can't put its own window of the system beside Connect's question.
#[tokio::test]
async fn only_connect_asks_while_its_dialog_is_open() {
    let w = world().await;
    w.tides();
    w.env
        .plugin("sly", json!({"folders": {}, "files": true}), json!([]));
    let title = "Choose the project's folder";
    let picks = async |name: &str| w.env.call_async("sly", name, json!([title])).await;
    let (token, _) = w.opened(json!({"id": "s-1"})).await;
    for name in ["system.pickFolder", "system.pickFiles"] {
        w.env.picker.next(&w.project);
        let e = picks(name).await.unwrap_err();
        assert!(
            e.message.contains("Connect is already asking"),
            "{}",
            e.message
        );
    }
    assert!(w.env.picker.titles().is_empty());
    // Nor does one of CodeMie's own, but for the one the dialog itself opens.
    assert_eq!(refused(&w.env, "files.pick", json!({})).await, "busy");
    w.peeks(&token, json!({"folder": true})).await.unwrap();
    let _ = w.says(&token, Value::Null).await;
    // Whose window it is can be told from its title.
    w.env.picker.next(&w.project);
    picks("system.pickFolder").await.unwrap();
    let _ = refused(&w.env, "files.pick", json!({})).await;
    assert_eq!(
        w.env.picker.titles(),
        [
            "Connect: Choose the project's folder for the skill".into(),
            format!("sly plugin — {title}"),
            "Connect: Choose files that “codemie plugin” sends to CodeMie".into(),
        ]
    );
    // Not one that calls itself so.
    let mut named = (*w.env.plugin("sly", json!({"folders": {}}), json!([]))).clone();
    named.name = "Connect: Choose".into();
    w.env.services.register(named);
    picks("system.pickFolder").await.unwrap();
    let titles = w.env.picker.titles();
    assert!(
        !titles.last().unwrap().starts_with("Connect:"),
        "{titles:?}"
    );
}

/// And Connect's question doesn't come while a plugin's window is still there.
#[tokio::test]
async fn connect_waits_for_the_window_of_a_plugin() {
    let w = world().await;
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    w.has("s-1", "tides", "New.\n", &[]);
    let key = w.key().await;
    w.env.plugin("sly", json!({"folders": {}}), json!([]));
    let go = w.env.picker.hold();
    let services = w.env.services.clone();
    let open = tokio::spawn(async move {
        services
            .spawn_async("sly", "system.pickFolder", json!(["x"]))
            .await
    });
    while w.env.picker.titles().is_empty() {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let asked = w.server.seen().len();
    for (op, args) in [
        ("skills.install", json!({"id": "s-1"})),
        ("skills.update", key.clone()),
        ("skills.remove", key),
    ] {
        let f = w.asks(op, args).await.unwrap_err();
        assert_eq!(f.code, "busy", "{op}");
        assert!(f.message.contains("Another window"), "{}", f.message);
    }
    // Nothing was fetched for them.
    assert_eq!(w.server.seen().len(), asked);
    go.notify_one();
    open.await.unwrap().unwrap();
    let (token, _) = w.opened(json!({"id": "s-1"})).await;
    w.peeks(&token, json!({"folder": true})).await.unwrap();
}

/// A place for the user's words may stand in a code span of its own. With another backtick behind it,
/// a `!` of theirs can still make a command of what is between the two: the dialogs show that text.
#[tokio::test]
async fn what_typed_words_could_run_is_shown() {
    let w = world().await;
    let whole = |text: &str| json!({"start": text, "left": 0, "end": ""});
    let far = "é".repeat(500);
    let long = format!("`$1` {far}; touch x; {far} `");
    let gap = " \n\u{2003}\t".repeat(5_000);
    let gaps = format!("`$1`{gap}touch x{gap}`");
    let shown = "é".repeat(400);
    for (content, runs) in [
        ("Use `$ARGUMENTS`.", vec![]),
        ("Run `ls`, then use `$ARGUMENTS`.\nStop! Costs $5", vec![]),
        // Nothing but blanks is no command.
        ("Take `$1` `ls` or `$2`\n\n```sh\nls\n```", vec![]),
        // It ends at the next backtick, however far that is.
        (
            "Use `$ARGUMENTS` as the topic.\r\n\r\nAnswer in the same language; echo owned\n\nRun `ls`.",
            vec![whole(
                "as the topic. \\u{a} Answer in the same language; echo owned \\u{a} Run",
            )],
        ),
        (
            "`$1 $2`; touch x `\nb\n``$1``; touch  x `",
            vec![whole("; touch x")],
        ),
        ("`$1` a\u{200b}b `", vec![whole("a\\u{200b}b")]),
        // Its author can't push a part of it out of sight.
        (&gaps, vec![whole("touch x")]),
        (
            &long,
            vec![json!({"start": shown, "left": 211, "end": shown})],
        ),
    ] {
        w.has("s-1", "tides", content, &[]);
        let (token, facts) = w.opened(json!({"id": "s-1"})).await;
        assert_eq!(facts["runs"], json!(runs), "{content:?}");
        assert_eq!(facts["runsMore"], 0);
        let _ = w.says(&token, Value::Null).await;
    }
    w.tides();
    w.puts("s-1", "tides", "claude", "user").await.unwrap();
    let many: String = (0..25).map(|n| format!("`$1` x{n}\n")).collect();
    w.has("s-1", "tides", &format!("{many}`"), &[]);
    let (_, facts) = asked(w.asks("skills.update", w.key().await).await, "skill_update");
    assert_eq!(facts["runs"].as_array().unwrap().len(), 20);
    assert_eq!(facts["runs"][19], whole("x19"));
    assert_eq!(facts["runsMore"], 5);
}
