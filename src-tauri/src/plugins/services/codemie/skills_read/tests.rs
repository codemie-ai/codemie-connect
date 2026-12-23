//! What plugins get of skills, and what the installer gets, on canned answers in the server's
//! shapes.
use super::super::testing::{call, refused, signed_in, Answer, Seen, Server, MARK};
use super::*;
use base64::engine::general_purpose::STANDARD;

const CONTENT: &str = "\n# Release notes\r\n\r\nOne line for each.  \n";

/// A skill as a list has it, with a marker wherever a plugin must not look.
fn listed(id: &str) -> Value {
    json!({
        "id": id, "name": "release-notes", "description": "Writes release notes", "project": "harbor",
        "visibility": "public", "created_by": {"id": MARK, "username": MARK, "name": "Mira Holt"},
        "categories": ["documentation", "gone"], "createdDate": "2026-10-02T08:15:00",
        "updatedDate": "2026-11-20T14:02:11.120000", "is_attached": false, "assistants_count": 4,
        "user_abilities": [MARK], "unique_likes_count": 7, "unique_dislikes_count": 777, "more": MARK,
    })
}

/// The same skill as `skills.get` reads it.
fn detailed() -> Value {
    let mut s = listed("s-1");
    let secret = json!({"credential_values": [{"key": MARK, "value": MARK}]});
    let more = json!({
        "content": CONTENT, "display_name": MARK,
        "toolkits": [
            {"toolkit": "Git", "label": MARK, "settings": secret,
             "tools": [{"name": "list_branches", "label": MARK, "settings": secret}]},
            {"toolkit": {"name": MARK}, "settings": secret}, {"label": MARK},
        ],
        "mcp_servers": [
            {"name": "docs", "description": MARK, "enabled": true, "arguments": MARK, "settings": secret,
             "config": {"command": MARK, "args": [MARK], "env": {MARK: MARK}, "url": MARK, "headers": {"a": MARK}}},
            {"name": {"x": MARK}, "config": {"url": MARK}},
        ],
        "companion_files": [
            {"path": "templates/notes.md", "mime_type": MARK, "encoding": MARK, "size_bytes": 812},
            {"path": " a.sh", "size_bytes": "12"},
        ],
        "enabled_builtin_subagents": [MARK], "bundle_warning": MARK,
    });
    for (key, v) in more.as_object().unwrap() {
        s[key] = v.clone();
    }
    s
}

/// A server with one skill, and these companion files (path → answer).
async fn server(files: Vec<(&'static str, Value)>) -> Server {
    Server::codemie_with(move |r| match r.path() {
        "/v1/skills" => Answer::json(json!({
            "skills": [listed("s-1"), {"id": "s-2", "categories": null}, {"id": "../x"}],
            "page": 0, "perPage": 24, "total": 26, "pages": 2, "more": MARK,
        })),
        "/v1/skills/categories" => Answer::json(json!([
            {"value": "documentation", "label": "Documentation", "more": MARK}, {"value": "testing"},
        ])),
        "/v1/preferences/u-mira" => Answer::json(json!({"favorites": {"assistants": ["s-2"], "skills": ["s-1"]}})),
        "/v1/preferences/u-mira/favorites/skills" => Answer::json(json!({
            "data": [{"id": "s-1", "name": "release-notes", "project": null}], "page": 0, "total": 1, "pages": 1,
        })),
        "/v1/skills/s-1" => Answer::json(detailed()),
        "/v1/skills/s-1/assistants" => Answer::json(json!([
            {"id": "a-1", "name": "Release Writer", "description": MARK}, {"name": MARK},
        ])),
        "/v1/skills/s-1/companion-files/content" => {
            let path = r.asked("path").unwrap();
            let file = files.iter().find(|(p, _)| *p == path);
            file.map_or(Answer::error(404, "Companion file not found"), |(_, v)| Answer::json(v.clone()))
        }
        _ => Answer::error(404, "Not found"),
    })
    .await
}

fn last(server: &Server, path: &str) -> Seen {
    let seen = server.seen().into_iter().rfind(|r| r.path() == path);
    seen.unwrap_or_else(|| panic!("nobody asked {path}"))
}

#[tokio::test]
async fn a_skill_card_has_only_its_fields() {
    let server = server(vec![]).await;
    let env = signed_in(&server, "mira");
    let args = json!({"scope": "marketplace", "search": " a&\"b ", "project": "harbor", "category": "documentation", "page": 1});
    let got = call(&env, "skills.list", args).await.unwrap();
    assert_eq!(
        got,
        json!({"items": [{
            "id": "s-1", "name": "release-notes", "about": "Writes release notes", "project": "harbor",
            "visibility": "public", "by": "Mira Holt", "likes": 7, "usedBy": 4,
            "categories": ["Documentation"], "updated": "2026-11-20T14:02:11.120Z", "favorite": true,
        }, {
            "id": "s-2", "name": null, "about": null, "project": null, "visibility": null, "by": null,
            "likes": null, "usedBy": null, "categories": [], "updated": null, "favorite": false,
        }], "page": 1, "pages": 2, "total": 26})
    );
    let asked = last(&server, "/v1/skills");
    assert_eq!(
        asked.filters(),
        json!({"scope": "marketplace", "search": "a&\"b", "project": ["harbor"], "categories": ["documentation"]})
    );
    assert_eq!(asked.asked("page").as_deref(), Some("1"));
    assert_eq!(asked.asked("per_page").as_deref(), Some("24"));

    // Text of the user stays text: the server would take an unknown scope for “everything”.
    let args =
        json!({"scope": "project", "search": "x\",\"scope\":\"all", "project": "marketplace"});
    call(&env, "skills.list", args).await.unwrap();
    assert_eq!(
        last(&server, "/v1/skills").filters(),
        json!({"scope": "project", "search": "x\",\"scope\":\"all", "project": ["marketplace"]})
    );
    let got = call(&env, "skills.list", json!({"scope": "favorites"}))
        .await
        .unwrap();
    assert_eq!(got["items"][0]["favorite"], true);
    assert_eq!(got["items"][0]["project"], Value::Null);
    for args in [
        json!({}),
        json!({"scope": "mine"}),
        json!({"scope": "all"}),
        json!({"scope": "project", "sort": "name"}),
        json!({"scope": "project", "category": "a b"}),
    ] {
        assert_eq!(refused(&env, "skills.list", args).await, "bad");
    }
    assert_eq!(
        call(&env, "skills.categories", json!({})).await.unwrap(),
        json!([{"id": "documentation", "name": "Documentation"}, {"id": "testing", "name": null}])
    );
}

#[tokio::test]
async fn a_skills_details_drop_every_setting() {
    let server = server(vec![]).await;
    let env = signed_in(&server, "mira");
    let got = call(&env, "skills.get", json!({"id": "s-1"}))
        .await
        .unwrap();
    assert!(!got.to_string().contains(MARK), "{got}");
    assert_eq!(
        got,
        json!({
            "id": "s-1", "name": "release-notes", "about": "Writes release notes", "project": "harbor",
            "visibility": "public", "by": "Mira Holt", "likes": 7, "usedBy": 4,
            "categories": ["Documentation"], "favorite": true, "content": CONTENT,
            "kits": ["Git"], "mcp": ["docs"],
            "files": [
                {"path": "templates/notes.md", "size": 812, "script": false},
                {"path": " a.sh", "size": null, "script": true},
            ],
            "assistants": [{"id": "a-1", "name": "Release Writer", "icon": false}],
            "created": "2026-10-02T08:15:00Z", "updated": "2026-11-20T14:02:11.120Z",
        })
    );
    assert_eq!(
        refused(&env, "skills.get", json!({"id": "s-9"})).await,
        "not_found"
    );
    assert_eq!(
        refused(&env, "skills.get", json!({"id": "s-1/export"})).await,
        "bad"
    );
}

#[tokio::test]
async fn a_skill_is_fetched_as_it_is() {
    let server = server(vec![]).await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let got = fetch(c, "s-1").await.unwrap();
    assert_eq!(
        got,
        SkillBody {
            id: "s-1".into(),
            name: "release-notes".into(),
            about: Some("Writes release notes".into()),
            by: Some("Mira Holt".into()),
            content: CONTENT.into(),
            files: vec![
                FileInfo {
                    path: "templates/notes.md".into(),
                    size: Some(812),
                },
                FileInfo {
                    path: " a.sh".into(),
                    size: None,
                },
            ],
            kits: vec!["Git".into()],
            mcp: vec!["docs".into()],
            updated: Some("2026-11-20T14:02:11.120Z".into()),
        }
    );
    assert_eq!(fetch(c, "s/1").await.unwrap_err().code, "bad");
    // One that can't be written as it is isn't guessed at.
    let changes: [fn(&mut Value); 5] = [
        |s| s["content"] = Value::Null,
        |s| s["name"] = json!(["x"]),
        |s| s["companion_files"][1]["path"] = json!(7),
        |s| s["companion_files"] = json!({"path": "a"}),
        |s| *s = json!([]),
    ];
    for change in changes {
        let mut s = detailed();
        change(&mut s);
        let server = Server::codemie_with(move |_| Answer::json(s.clone())).await;
        let env = signed_in(&server, "mira");
        let got = fetch(&env.services.codemie, "s-1").await;
        assert_eq!(got.unwrap_err().code, "server");
    }
    // No files at all is no fault.
    let mut s = detailed();
    s["companion_files"] = Value::Null;
    let server = Server::codemie_with(move |_| Answer::json(s.clone())).await;
    let env = signed_in(&server, "mira");
    assert_eq!(fetch(&env.services.codemie, "s-1").await.unwrap().files, []);
}

#[tokio::test]
async fn a_file_comes_byte_for_byte() {
    let bytes: Vec<u8> = (0..=255).collect();
    // The server's own words about a file count for nothing.
    let file = |encoding: Value, content: Value| json!({"path": "elsewhere", "mime_type": MARK, "encoding": encoding, "size_bytes": 1, "content": content});
    let big = "a".repeat(LIMIT);
    let server = server(vec![
        (
            "a b/ü&.md",
            file(json!("text"), json!("\u{feff}a\r\n\0 \n")),
        ),
        (
            "pic.png",
            file(json!("base64"), json!(STANDARD.encode(&bytes))),
        ),
        (
            "text.txt",
            file(json!("base64"), json!(STANDARD.encode("plain ü"))),
        ),
        ("empty", file(json!("text"), json!(""))),
        ("broken", file(json!("base64"), json!("a$b="))),
        ("other", file(json!("hex"), json!("00"))),
        ("unsaid", file(Value::Null, json!("x"))),
        ("none", file(json!("text"), Value::Null)),
        ("full", file(json!("text"), json!(big))),
        ("over", file(json!("text"), json!(format!("{big}a")))),
        (
            "over64",
            file(json!("base64"), json!(STANDARD.encode(format!("{big}a")))),
        ),
    ])
    .await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let text = "\u{feff}a\r\n\0 \n";
    assert_eq!(
        super::file(c, "s-1", "a b/ü&.md").await.unwrap(),
        text.as_bytes()
    );
    assert_eq!(super::file(c, "s-1", "pic.png").await.unwrap(), bytes);
    assert_eq!(super::file(c, "s-1", "empty").await.unwrap(), b"");
    assert_eq!(super::file(c, "s-1", "full").await.unwrap().len(), LIMIT);
    for (path, code) in [
        ("broken", "server"),
        ("other", "server"),
        ("unsaid", "server"),
        ("none", "server"),
        ("over", "limit"),
        ("over64", "limit"),
        ("gone", "not_found"),
        ("", "bad"),
        ("a\u{0}b", "bad"),
    ] {
        assert_eq!(
            super::file(c, "s-1", path).await.unwrap_err().code,
            code,
            "{path}"
        );
    }
    assert_eq!(super::file(c, "s-1/..", "a").await.unwrap_err().code, "bad");

    // On the page, only what is probably no text isn't shown as one.
    let show = |path: &'static str| call(&env, "skills.file", json!({"id": "s-1", "path": path}));
    assert_eq!(show("text.txt").await.unwrap(), json!({"text": "plain ü"}));
    assert_eq!(show("empty").await.unwrap(), json!({"text": ""}));
    assert_eq!(show("pic.png").await.unwrap(), json!({"binary": true}));
    let odd = json!({"text": "\u{feff}a\r\n\0 \n"});
    assert_eq!(show("a b/ü&.md").await.unwrap(), odd);
}

#[tokio::test]
async fn who_uses_a_skill_is_said_when_it_is_known() {
    for (answer, want) in [
        (
            Answer::json(json!({"data": [{"id": "a-1", "name": null}]})),
            json!([{"id": "a-1", "name": null, "icon": false}]),
        ),
        (
            Answer::json(json!({"assistants": [{"id": "a-1", "name": "A"}]})),
            json!([{"id": "a-1", "name": "A", "icon": false}]),
        ),
        (Answer::json(json!("x")), json!([])),
        (Answer::error(403, "Permission denied"), json!([])),
    ] {
        let server = Server::codemie_with(move |r| match r.path() {
            "/v1/skills/s-1" => Answer::json(detailed()),
            "/v1/skills/s-1/assistants" => answer.clone(),
            _ => Answer::error(500, "no"),
        })
        .await;
        let env = signed_in(&server, "mira");
        let got = call(&env, "skills.get", json!({"id": "s-1"}))
            .await
            .unwrap();
        assert_eq!(got["assistants"], want);
        assert_eq!(got["favorite"], Value::Null);
    }
}

#[test]
fn a_script_is_known_by_its_name() {
    for yes in [
        "a.sh",
        "x/run.PY",
        "tool.mjs",
        "Makefile",
        "bin/setup.command",
        "a.ps1",
        "a.csh",
        "a.tsx",
        "a.swift",
        "cmd/main.go",
        "note.ipynb",
        // What the system or a shell doesn't mind is no other ending.
        "a.sh ",
        "a.sh.",
        "a.sh\u{a0}",
        "a.sh\u{200b}",
        "a.sh~",
        // Without an ending it can be anything.
        "run",
        "bin/setup",
        ".envrc",
        "x.md/run",
        "",
    ] {
        assert!(is_script(yes), "{yes}");
    }
    for no in [
        "a.md",
        "x.sh/notes.txt",
        "data.json",
        "pic.png",
        "sh.txt",
        "a.sh.md",
    ] {
        assert!(!is_script(no), "{no}");
    }
}

/// The usual papers of a project, by the names everybody gives them.
#[test]
fn a_licence_is_not_a_script() {
    for no in [
        "LICENSE",
        "docs/README",
        "NOTICE",
        "CHANGELOG",
        "COPYING",
        "AUTHORS",
        "VERSION",
    ] {
        assert!(!is_script(no), "{no}");
    }
    for yes in [
        "license",
        "LICENSE.",
        "LICENSE.sh",
        "LICENSE ",
        "LICENSE\u{200b}",
        "LICENSE2",
        "README/run",
        "Makefile",
    ] {
        assert!(is_script(yes), "{yes}");
    }
}

#[test]
fn a_script_is_known_by_its_first_bytes() {
    for yes in [&b"#!/bin/sh\nls"[..], b"#!", b"#! /usr/bin/env python3"] {
        assert!(is_script_text(yes));
    }
    for no in [
        &b""[..],
        b"#",
        b"# Notes",
        b" #!/bin/sh",
        b"text\n#!/bin/sh",
    ] {
        assert!(!is_script_text(no));
    }
}
