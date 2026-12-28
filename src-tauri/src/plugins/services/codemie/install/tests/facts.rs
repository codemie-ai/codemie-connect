//! What the dialogs about skills say, as the window gets it: for the contract fixtures
//! `codemie-dialogs.json` and `codemie-skill-file.json`.
use super::*;

/// A skill with a script, an empty file that is read when it loads, one that is left out, and words
/// that could run.
const NAME: &str = "harbor-review";
const WORDS: &str = "Read @docs/style.md first.\nUse `$ARGUMENTS`, then run `ls`.\n";
const STYLE: Piece = ("docs/style.md", b"");
const CHECK: Piece = ("scripts/check.sh", b"#!/bin/sh\necho checked\n");
const HIDDEN: Piece = (".DS_Store", b"x");

impl World {
    /// The facts of the dialog that this call opens, which is closed again.
    async fn told(&self, op: &str, args: Value, kind: &str) -> Value {
        let (token, mut facts) = asked(self.asks(op, args).await, kind);
        let _ = self.says(&token, Value::Null).await;
        testkit::pin_paths(&mut facts, &[(Path::new(&self.server.origin), SERVER)]);
        facts
    }
}

pub(in crate::plugins::services::codemie) async fn all() -> Vec<(&'static str, Value)> {
    let w = world().await;
    w.has("s-1", NAME, WORDS, &[STYLE, CHECK, HIDDEN]);
    w.assistant("a-1", json!({}));
    let (op, kind) = ("skills.install", "skill_install");
    let skill = w.told(op, json!({"id": "s-1"}), kind).await;
    let assistant = w.told(op, json!({"assistant": "a-1"}), kind).await;

    // Every change that a file can have, and what the user did there meanwhile.
    let same: Piece = ("notes.md", b"Notes\n");
    let before = [
        STYLE,
        same,
        ("docs/old.md", b"Old\n"),
        ("scripts/check.sh", b"#!/bin/sh\necho old\n"),
        ("scripts/old.sh", b"#!/bin/sh\n"),
    ];
    w.has("s-1", NAME, "Read.\n", &before);
    w.puts("s-1", NAME, "claude", "user").await.unwrap();
    let folder = w.claude(NAME);
    write(folder.join("docs/style.md"), "my style");
    write(folder.join("docs/new.md"), "my own");
    std::fs::remove_file(folder.join("notes.md")).unwrap();
    let after = [
        STYLE,
        same,
        ("docs/new.md", b"New\n"),
        CHECK,
        ("scripts/new.sh", b"#!/bin/sh\necho new\n"),
        HIDDEN,
    ];
    w.has("s-1", NAME, WORDS, &after);
    let key = w.key().await;
    let update = w.told("skills.update", key, "skill_update").await;

    // In two folders, with a changed file and one of the user's own; then both folders are gone.
    let w = world().await;
    w.has("s-1", NAME, WORDS, &[STYLE, CHECK]);
    w.puts("s-1", NAME, "both", "user").await.unwrap();
    write(w.claude(NAME).join("docs/style.md"), "my style");
    write(w.claude(NAME).join("my-notes.md"), "mine");
    let (op, kind, key) = ("skills.remove", "skill_remove", w.key().await);
    let remove = w.told(op, key.clone(), kind).await;
    for folder in [w.claude(NAME), w.copilot(NAME)] {
        std::fs::remove_dir_all(folder).unwrap();
    }
    let missing = w.told(op, key, kind).await;
    vec![
        ("skill_install", skill),
        ("skill_install:assistant", assistant),
        ("skill_update", update),
        ("skill_remove", remove),
        ("skill_remove:missing", missing),
    ]
}

/// The look at one file of an update: with a copy in two folders, which the user made different, and
/// in one.
#[tokio::test]
async fn contract_fixtures_match_the_look_at_a_file() {
    let mut looks = serde_json::Map::new();
    for (name, agent) in [("both", "both"), ("one", "claude")] {
        let w = world().await;
        w.has("s-1", NAME, "Read.\n", &[GUIDE]);
        w.puts("s-1", NAME, agent, "user").await.unwrap();
        write(w.claude(NAME).join("docs/guide.md"), "# Guide\nMine\n");
        if agent == "both" {
            write(w.copilot(NAME).join("docs/guide.md"), "# Guide\nOther\n");
        }
        let guide = ("docs/guide.md", b"# Guide\nTheirs\n".as_slice());
        w.has("s-1", NAME, "Read.\n", &[guide]);
        let key = w.key().await;
        let (token, _) = asked(w.asks("skills.update", key).await, "skill_update");
        let look = w.peeks(&token, json!({"file": "docs/guide.md"})).await;
        looks.insert(name.into(), look.unwrap());
    }
    testkit::contract_fixture("codemie-skill-file.json", &Value::Object(looks));
}
