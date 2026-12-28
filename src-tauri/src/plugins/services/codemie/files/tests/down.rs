//! What comes from CodeMie: pictures, saved files and exported chats.
use super::*;

/// A server that has this file under every token.
async fn having(answer: Answer) -> Server {
    Server::codemie_with(move |_| answer.clone()).await
}

/// The beginning of a picture of this size.
fn png(wide: u32, high: u32) -> Vec<u8> {
    let head = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    [&head[..], &wide.to_be_bytes(), &high.to_be_bytes(), b"rest"].concat()
}

#[tokio::test]
async fn a_token_stays_one_part_of_the_address() {
    let server = having(Answer::raw(200, png(9, 7))).await;
    let env = signed_in(&server, "mira");
    let folder = env.dir.path().join("saved");
    std::fs::create_dir_all(&folder).unwrap();
    for op in ["files.picture", "files.save"] {
        for bad in [
            "../user",
            "a/../../user",
            "/v1/user",
            "%2e%2e/user",
            "%2e%2e",
            "..",
            "a/.",
            "a?b",
            "a#b",
            "a\\b",
            "",
        ] {
            env.picker.next_save(&folder);
            assert_eq!(
                refused(&env, op, json!({"file": bad})).await,
                "bad",
                "{op} {bad}"
            );
        }
        assert!(server.seen().is_empty(), "{op}");
    }
    assert!(names_in(&folder).is_empty());
    env.picker.next_save(&folder.join("x"));
    for op in ["files.picture", "files.save"] {
        call(&env, op, json!({"file": "a/b+c=="})).await.unwrap();
        let last = server.seen().pop().unwrap();
        assert_eq!(last.target, "/v1/files/a%2Fb%2Bc%3D%3D", "{op}");
        assert_eq!(last.method, "GET");
    }
}

#[tokio::test]
async fn a_picture_is_known_by_its_bytes() {
    let picture = |bytes: &[u8], said: &str| {
        let answer = Answer::raw(200, bytes).with("content-type", said);
        async move {
            let server = having(answer).await;
            let env = signed_in(&server, "mira");
            let file = token("image/png", "tides.png");
            call(&env, "files.picture", json!({"file": file})).await
        }
    };
    let png = png(9, 7);
    let good: [(&[u8], &str); 5] = [
        (&png, "image/png"),
        (
            b"\xff\xd8\xff\xc0\0\x0b\x08\0\x07\0\x09\x01\x01\x11\0\xff\xda\0\x02rest",
            "image/jpeg",
        ),
        (
            b"GIF87a\x09\0\x07\0\0\0\0,\0\0\0\0\x09\0\x07\0rest",
            "image/gif",
        ),
        (
            b"GIF89a\x09\0\x07\0\0\0\0,\0\0\0\0\x09\0\x07\0rest",
            "image/gif",
        ),
        (
            b"RIFF\x04\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x08\0\0\x06\0\0",
            "image/webp",
        ),
    ];
    for (bytes, kind) in good {
        // What the server says of its type counts for nothing.
        let answer = picture(bytes, "text/plain").await.unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        assert_eq!(
            answer,
            json!({ "data": format!("data:{kind};base64,{data}") })
        );
    }
    let none = "This isn't a picture that Connect can show";
    // One it is, but it doesn't say how large, or not clearly.
    let unsure = "Connect can't show this picture. Save it instead";
    let bad: [(&[u8], &str); 8] = [
        (
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"/>",
            none,
        ),
        (b"<!DOCTYPE html><script>alert(1)</script>", none),
        (b"RIFF\x04\0\0\0WAVErest", none),
        (b"\x89PNG", none),
        (b"GIF88a", none),
        (b"", none),
        (b"\x89PNG\r\n\x1a\nrest", unsure),
        (b"\xff\xd8\xff\xd9", unsure),
    ];
    for (bytes, why) in bad {
        let refused = picture(bytes, "image/png").await.unwrap_err();
        assert_eq!(
            (refused.code, &refused.message[..]),
            ("bad", why),
            "{bytes:?}"
        );
    }
    let mut long = png.clone();
    long.resize(8 * 1024 * 1024 + 1, 0);
    assert_eq!(picture(&long, "image/png").await.unwrap_err().code, "limit");
    long.pop();
    assert!(picture(&long, "image/png").await.is_ok());
}

/// A photo can have another one in its file, for bright screens, or a video. Only the photo is shown,
/// since only that was measured, and a saved file has all of it.
#[tokio::test]
async fn what_else_is_in_a_photo_is_saved_and_not_shown() {
    let photo = |name: &[u8]| {
        let begins = b"\xff\xd8\xff\xe2\0\x06";
        let rest = b"\xff\xc0\0\x0b\x08\0\x07\0\x09\x01\x01\x11\0\xff\xda\0\x02data\xff\xd9";
        [&begins[..], name, rest].concat()
    };
    let came = [photo(b"MPF\0"), photo(b"more"), b"and a video".to_vec()].concat();
    let server = having(Answer::raw(200, came.clone())).await;
    let env = signed_in(&server, "mira");
    let file = json!({"file": token("image/jpeg", "tides.jpg")});
    let shown = call(&env, "files.picture", file.clone()).await.unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(photo(b"\0\0\0\0"));
    assert_eq!(shown["data"], format!("data:image/jpeg;base64,{data}"));
    let to = env.dir.path().join("tides.jpg");
    env.picker.next_save(&to);
    call(&env, "files.save", file).await.unwrap();
    assert_eq!(std::fs::read(to).unwrap(), came);
}

/// A small file can hold more points than a window can draw.
#[tokio::test]
async fn a_picture_with_too_many_points_is_not_shown() {
    let jpeg = |passes| {
        let begins = b"\xff\xd8\xff\xc2\0\x0b\x08\0\x07\0\x09\x01\x01\x11\0";
        [&begins[..], &b"\xff\xda\0\x02".repeat(passes)].concat()
    };
    for (picture, code) in [
        (png(8192, 8192), None),
        (png(16_384, 4096), None),
        (png(4096, 16_384), None),
        (png(16_384, 4097), Some("limit")),
        (png(16_385, 1), Some("limit")),
        (png(1, 16_385), Some("limit")),
        (png(u32::MAX, u32::MAX), Some("limit")),
        (png(0, 9), Some("bad")),
        (jpeg(32), None),
        // It is drawn again and again.
        (jpeg(33), Some("bad")),
    ] {
        let is_png = picture[0] == 0x89;
        let head = picture[..24.min(picture.len())].to_vec();
        let server = having(Answer::raw(200, picture)).await;
        let env = signed_in(&server, "mira");
        let file = json!({"file": token("image/png", "tides.png")});
        let shown = call(&env, "files.picture", file).await;
        let failed = shown.as_ref().err();
        assert_eq!(failed.map(|f| f.code), code, "{head:x?}");
        if code == Some("limit") {
            let why = &failed.unwrap().message;
            assert!(why.contains("Save it instead"), "{why}");
        }
        if is_png {
            let drawn = call(&env, "files.diagram", json!({"code": "graph TD; A-->B"})).await;
            let want = code.map(|code| if code == "bad" { "server" } else { code });
            assert_eq!(drawn.err().map(|f| f.code), want, "{head:x?}");
        }
    }
}

#[tokio::test]
async fn a_diagram_is_drawn_by_the_server() {
    let png = png(9, 7);
    let code = "graph TD\n  A[\"Звіт\"]-->B";
    let server = having(Answer::raw(200, png.clone())).await;
    let env = signed_in(&server, "mira");
    let got = call(&env, "files.diagram", json!({ "code": code })).await;
    let data = base64::engine::general_purpose::STANDARD.encode(png);
    let want = json!({ "data": format!("data:image/png;base64,{data}") });
    assert_eq!(got.unwrap(), want);
    let asked = server.seen().pop().unwrap();
    assert_eq!(
        (&asked.method[..], &asked.target[..]),
        (
            "POST",
            "/v1/files/diagram/mermaid?content_type=png&response_type=raw"
        )
    );
    let body: Value = serde_json::from_slice(&asked.body).unwrap();
    assert_eq!(body, json!({ "code": code }));

    // Counted as a page counts it: a picture sign is two.
    let sail = "\u{26f5}\u{1f6a2}";
    let longest = format!("{sail}{}", "a".repeat(20_000 - 3));
    let fits = call(&env, "files.diagram", json!({ "code": longest })).await;
    assert_eq!(fits.unwrap(), want);
    let before = server.seen().len();
    let long = json!({ "code": format!("{longest}a") });
    assert_eq!(refused(&env, "files.diagram", long).await, "limit");
    for bad in [
        json!({}),
        json!({"code": ""}),
        json!({"code": " \n"}),
        json!({"code": 1}),
        json!({"code": code, "url": "https://icons.example.net/"}),
        json!(code),
    ] {
        assert_eq!(refused(&env, "files.diagram", bad).await, "bad");
    }
    assert_eq!(server.seen().len(), before);
}

#[tokio::test]
async fn a_diagram_that_is_none_is_not_shown() {
    let mut long = b"\x89PNG\r\n\x1a\n".to_vec();
    long.resize(8 * 1024 * 1024 + 1, 0);
    for (answer, code) in [
        (Answer::error(400, "This is no diagram"), "bad"),
        (Answer::error(503, "Nobody draws here"), "server"),
        // An older server, and one with another idea of a picture.
        (
            Answer::refused(404, json!({"detail": "Not Found"})),
            "server",
        ),
        (
            Answer::raw(200, "<svg/>").with("content-type", "image/png"),
            "server",
        ),
        (Answer::raw(200, b"GIF89arest"), "server"),
        (Answer::json(json!({"file_url": "abc"})), "server"),
        (Answer::raw(200, ""), "server"),
        (Answer::raw(200, long).unsized_body(), "limit"),
    ] {
        let server = having(answer).await;
        let env = signed_in(&server, "mira");
        let args = json!({"code": "graph TD; A-->B"});
        assert_eq!(refused(&env, "files.diagram", args).await, code);
    }
}

/// One that waits for its turn isn't sent to the server of whoever signs in meanwhile.
#[tokio::test]
async fn a_diagram_goes_to_no_other_account() {
    let server = having(Answer::raw(200, png(9, 7))).await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let all = c
        .places
        .acquire_many(super::super::super::PLACES as u32)
        .await
        .unwrap();
    let args = json!({"code": "graph TD; A-->B"});
    let (got, ()) = tokio::join!(call(&env, "files.diagram", args), async {
        tokio::task::yield_now().await;
        c.save(account(&server, "noor")).unwrap();
        drop(all);
    });
    assert_eq!(got.unwrap_err().code, "cancelled");
    assert_eq!(server.heard("/v1/files/diagram/mermaid"), 0);
}

#[tokio::test]
async fn a_saved_name_has_no_path() {
    let server = having(Answer::raw(200, "text")).await;
    let env = signed_in(&server, "mira");
    let folder = env.dir.path().join("saved");
    std::fs::create_dir_all(&folder).unwrap();
    let pushed = format!("report.pdf{}x.command", " ".repeat(120));
    for (name, offered) in [
        ("notes.md", "notes.md"),
        ("../../x", "x"),
        ("a/b", "b"),
        ("a\\b.txt", "b.txt"),
        ("..", "File"),
        ("", "File"),
        (".zshrc", "zshrc"),
        ("a\u{0}\u{7}\r\nb.txt", "ab.txt"),
        ("tides\u{202e}gpj.exe", "tidesgpj.exe"),
        ("C:evil.txt", "C_evil.txt"),
        ("nul.txt", "_nul.txt"),
        ("COM1", "_COM1"),
        ("report. . ", "report"),
        ("7d0a8f6e-1c2b-4d3e-8f90-a1b2c3d4e5f6_notes.md", "notes.md"),
        ("Звіт.pdf", "Звіт.pdf"),
        // Nothing pushes its ending out of sight.
        (&pushed, "report.pdf x.command"),
        ("report.pdf   .command", "report.pdf.command"),
        ("a\u{a0}\u{3000}\u{200b} \u{2003}b.txt", "a b.txt"),
        ("a\u{3164}\u{3164}.txt", "a.txt"),
        ("a\u{2800}\u{2800}.txt", "a.txt"),
    ] {
        env.picker.next_save(&folder);
        let answer = call(
            &env,
            "files.save",
            json!({"file": token("text/plain", name)}),
        )
        .await
        .unwrap();
        assert_eq!(
            env.picker.offered().pop().as_deref(),
            Some(offered),
            "{name:?}"
        );
        assert_eq!(answer, json!({ "saved": offered }));
        assert_eq!(names_in(&folder), [offered], "{name:?}");
        std::fs::remove_file(folder.join(offered)).unwrap();
    }
    let long = format!("{}.markdown", "ü".repeat(400));
    let short = disk::clean_name(&long);
    assert!(
        short.len() <= 200 && short.ends_with(".markdown"),
        "{short}"
    );
    // Whatever the plugin's token says, the user chooses where it goes.
    assert!(names_in(env.dir.path()).contains(&"saved".to_string()));
    assert!(!env.dir.path().join("x").exists());
}

#[cfg(any(target_os = "macos", windows))]
#[tokio::test]
async fn a_saved_file_is_marked_as_downloaded() {
    let server = Server::codemie_with(|r| match r.path() {
        "/v1/conversations/c-1" => Answer::json(a_chat(json!([]))),
        _ => Answer::raw(200, "#!/bin/sh\necho hi\n"),
    })
    .await;
    let env = signed_in(&server, "mira");
    let folder = env.dir.path().join("saved");
    std::fs::create_dir_all(&folder).unwrap();
    let plain = write(&env, "own.txt", "the user's");
    assert!(!is_marked(&plain));
    env.picker.next_save(&folder.join("run.sh"));
    let file = token("text/x-sh", "run.sh");
    call(&env, "files.save", json!({ "file": file }))
        .await
        .unwrap();
    env.picker.next_save(&folder.join("chat.pdf"));
    call(&env, "chat.export", json!({"chat": "c-1", "format": "pdf"}))
        .await
        .unwrap();
    for name in ["run.sh", "chat.pdf"] {
        assert!(is_marked(&folder.join(name)), "{name}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(folder.join("run.sh")).unwrap();
        assert_eq!(mode.permissions().mode() & 0o111, 0);
    }
}

#[tokio::test]
async fn a_half_download_leaves_nothing() {
    let save = |answer: Answer| async move {
        let server = having(answer).await;
        let env = signed_in(&server, "mira");
        let folder = env.dir.path().join("saved");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("tides.csv"), "what was there").unwrap();
        env.picker.next_save(&folder.join("tides.csv"));
        let file = token("text/csv", "tides.csv");
        let done = call(&env, "files.save", json!({ "file": file })).await;
        assert_eq!(names_in(&folder), ["tides.csv"]);
        let now = std::fs::read_to_string(folder.join("tides.csv")).unwrap();
        (done.map_err(|f| f.code), now)
    };
    let cut = Answer::raw(200, "half of it")
        .unsized_body()
        .with("content-length", "1000");
    let endless = Answer::raw(200, vec![b'x'; MOST_SAVED as usize + 1]);
    for (answer, code) in [
        (cut, "offline"),
        (endless.clone(), "limit"),
        (endless.unsized_body(), "limit"),
        (Answer::error(404, "No such file"), "not_found"),
    ] {
        let (done, now) = save(answer).await;
        assert_eq!(done, Err(code));
        assert_eq!(now, "what was there");
    }
    let (done, now) = save(Answer::raw(200, "all of it")).await;
    assert_eq!(
        (done, now.as_str()),
        (Ok(json!({"saved": "tides.csv"})), "all of it")
    );
}

/// macOS can let Connect write the file the user chose, and make none beside it. A folder that takes
/// no new files is like that.
#[cfg(unix)]
#[tokio::test]
async fn a_file_is_saved_where_none_can_be_made_beside_it() {
    use std::os::unix::fs::PermissionsExt;
    let may = |at: &Path, mode| {
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let words = format!("tides {}", uuid::Uuid::new_v4());
    let left = || {
        let all = std::fs::read_dir(std::env::temp_dir()).unwrap().flatten();
        let mut parts = all.filter(|e| e.file_name().to_string_lossy().ends_with(".part"));
        parts.any(|e| std::fs::read_to_string(e.path()).is_ok_and(|t| t.starts_with(&words)))
    };
    let whole = Answer::raw(200, words.clone());
    let cut = Answer::raw(200, words.clone())
        .unsized_body()
        .with("content-length", "1000");
    for (what, answer, code) in [
        ("a file", whole.clone(), None),
        ("a file", cut, Some("offline")),
        ("a link", whole.clone(), Some("server")),
        ("nothing", whole, Some("server")),
    ] {
        let server = having(answer).await;
        let env = signed_in(&server, "mira");
        let folder = env.dir.path().join("saved");
        std::fs::create_dir_all(&folder).unwrap();
        let (to, other) = (
            folder.join("tides.csv"),
            write(&env, "own.txt", "the user's"),
        );
        match what {
            "a file" => {
                std::fs::write(&to, "what was there, and it was longer than what comes now")
                    .unwrap();
                may(&to, 0o755);
            }
            "a link" => std::os::unix::fs::symlink(&other, &to).unwrap(),
            _ => {}
        }
        may(&folder, 0o555);
        // Among the files of others it is the user's alone.
        let (partial, _file) = Partial::of(&to).unwrap();
        let own = std::fs::metadata(&partial.at).unwrap().permissions();
        assert_eq!((partial.is_beside, own.mode() & 0o777), (false, 0o600));
        drop(partial);
        env.picker.next_save(&to);
        let file = json!({"file": token("text/csv", "tides.csv")});
        let done = call(&env, "files.save", file).await;
        may(&folder, 0o755);
        assert_eq!(
            done.as_ref().err().map(|f| f.code),
            code,
            "{what}: {done:?}"
        );
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "the user's");
        assert!(!left(), "{what}");
        if what == "a file" {
            let now = std::fs::read_to_string(&to).unwrap();
            assert_eq!(now == words, code.is_none(), "{now}");
            assert_eq!(now.starts_with("what was there"), code.is_some(), "{now}");
        }
        if code.is_none() {
            // Nobody may run it, though the one before could be run.
            let mode = std::fs::metadata(&to).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0);
            #[cfg(target_os = "macos")]
            assert!(is_marked(&to));
        }
    }
}

/// Nobody learns what is in a private file because it was saved again, not on its way there either.
#[cfg(unix)]
#[tokio::test]
async fn a_file_is_open_to_those_who_could_open_the_one_before() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |at: &Path| std::fs::metadata(at).unwrap().permissions().mode() & 0o777;
    for (before, after) in [
        (Some(0o600), Some(0o600)),
        (Some(0o640), Some(0o640)),
        (Some(0o666), Some(0o666)),
        // Nobody may run it, though the one before could be run.
        (Some(0o755), Some(0o644)),
        // The user has shut it, against Connect too.
        (Some(0o400), None),
        // As any other file.
        (None, None),
    ] {
        let server = having(Answer::raw(200, "tides")).await;
        let env = signed_in(&server, "mira");
        let folder = env.dir.path().join("saved");
        std::fs::create_dir_all(&folder).unwrap();
        let own = mode(&write(&env, "own.txt", ""));
        let to = folder.join("tides.csv");
        if let Some(before) = before {
            std::fs::write(&to, "the user's").unwrap();
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(before)).unwrap();
        }
        let (partial, _file) = Partial::of(&to).unwrap();
        let meanwhile = before.map_or(own, |_| 0o600);
        assert_eq!(mode(&partial.at), meanwhile, "{before:?}");
        drop(partial);
        env.picker.next_save(&to);
        let file = json!({"file": token("text/csv", "tides.csv")});
        let done = call(&env, "files.save", file).await.map_err(|f| f.code);
        let now = std::fs::read_to_string(&to).unwrap();
        if before == Some(0o400) {
            let shut = (done, now.as_str(), mode(&to));
            assert_eq!(shut, (Err("server"), "the user's", 0o400));
            continue;
        }
        assert_eq!((done.is_ok(), now.as_str()), (true, "tides"), "{before:?}");
        assert_eq!(mode(&to), after.unwrap_or(own), "{before:?}");
    }
}

/// It is the same file afterwards: with its access list, under its other names, and open where it
/// was open.
#[tokio::test]
async fn a_file_that_is_there_is_written_into() {
    // Only macOS can be asked about its list with what every computer has.
    let list = |at: &Path| -> Vec<String> {
        if !cfg!(target_os = "macos") {
            return Vec::new();
        }
        let mut ls = std::process::Command::new("/bin/ls");
        let all = ls.arg("-le").arg(at).output().unwrap().stdout;
        let all = String::from_utf8(all).unwrap();
        all.lines().skip(1).map(|l| l.trim().into()).collect()
    };
    let server = having(Answer::raw(200, "tides")).await;
    let env = signed_in(&server, "mira");
    let folder = env.dir.path().join("saved");
    std::fs::create_dir_all(&folder).unwrap();
    let (to, other) = (folder.join("tides.csv"), env.dir.path().join("other.csv"));
    std::fs::write(&to, "the user's, and longer than what comes").unwrap();
    std::fs::hard_link(&to, &other).unwrap();
    if cfg!(target_os = "macos") {
        let mut shut = std::process::Command::new("/bin/chmod");
        let shut = shut.args(["+a", "user:nobody deny read"]).arg(&to);
        assert!(shut.status().unwrap().success());
        assert_eq!(list(&to), ["0: user:nobody deny read"]);
    }
    let before = list(&to);
    env.picker.next_save(&to);
    let file = json!({"file": token("text/csv", "tides.csv")});
    call(&env, "files.save", file).await.unwrap();
    assert_eq!(list(&to), before);
    let read = |at: &Path| std::fs::read_to_string(at).unwrap();
    assert_eq!((read(&to), read(&other)), ("tides".into(), "tides".into()));
    assert_eq!(names_in(&folder), ["tides.csv"]);
    #[cfg(any(target_os = "macos", windows))]
    assert!(is_marked(&to));

    // Also one that wasn't there when the download began.
    let to = folder.join("late.csv");
    let (partial, file) = Partial::of(&to).unwrap();
    std::fs::write(&partial.at, "late").unwrap();
    std::fs::hard_link(&other, &to).unwrap();
    partial.place(file.into_std().await, &to).unwrap();
    drop(partial);
    assert_eq!((read(&to), read(&other)), ("late".into(), "late".into()));
    assert_eq!(names_in(&folder), ["late.csv", "tides.csv"]);
}

#[cfg(unix)]
#[tokio::test]
async fn a_file_takes_its_place_only_when_it_is_on_the_disk() {
    use crate::storage::FLUSH_FAILURE;
    for before in [Some("the user's"), None] {
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("tides.csv");
        if let Some(before) = before {
            std::fs::write(&to, before).unwrap();
        }
        let mut said = Vec::new();
        for lost in [Some((0, libc::EIO)), None] {
            let (partial, file) = Partial::of(&to).unwrap();
            let file = file.into_std().await;
            FLUSH_FAILURE.with(|f| f.set(lost));
            let done = partial.place(file, &to);
            FLUSH_FAILURE.with(|f| f.set(None));
            drop(partial);
            said.push((done.is_ok(), std::fs::read_to_string(&to).ok()));
            // Nothing but the user's file is left there.
            let left = std::fs::read_dir(dir.path()).unwrap().count();
            assert_eq!(left, usize::from(to.exists()));
        }
        let had = before.map(String::from);
        assert_eq!(said, [(false, had), (true, Some(String::new()))]);
    }
}

/// The user learns where the only copy of their file is, and the plugin doesn't.
#[tokio::test]
async fn a_copy_that_stays_is_shown_to_the_user() {
    let env = Env::new();
    let c = &env.services.codemie;
    let none = unwritten(c, disk::Unwritten::default(), "tides.csv").await;
    assert_eq!((none.code, none.message), ("server", unsaved().message));
    assert!(env.opened.all().is_empty());
    let at = env.dir.path().join("CodeMie Connect 1/tides.csv");
    let kept = Some(at.clone());
    let f = unwritten(c, disk::Unwritten { kept }, "tides.csv").await;
    assert_eq!(f.code, "server");
    assert!(f.message.contains("“tides.csv”"), "{}", f.message);
    assert!(!f.message.contains('/'), "{}", f.message);
    assert_eq!(env.opened.all(), [at.display().to_string()]);
}

/// The sign-in and the file both stay with the server Connect is signed in to.
#[tokio::test]
async fn a_download_never_goes_to_another_server() {
    let other = having(Answer::raw(200, b"\x89PNG\r\n\x1a\n".to_vec())).await;
    for status in [301, 302, 307, 308] {
        let to = format!("{}/v1/files/x", other.origin);
        let server = having(Answer::raw(status, "").with("location", &to)).await;
        let env = signed_in(&server, "mira");
        let folder = env.dir.path().join("saved");
        std::fs::create_dir_all(&folder).unwrap();
        env.picker.next_save(&folder.join("x"));
        for op in ["files.picture", "files.save"] {
            let file = json!({"file": token("image/png", "tide.png")});
            let code = refused(&env, op, file).await;
            assert!(matches!(code, "permission" | "server"), "{status} {code}");
        }
        assert!(names_in(&folder).is_empty());
    }
    assert!(other.seen().is_empty());
}

#[tokio::test]
async fn a_download_ends_with_its_account_and_a_no_is_cancelled() {
    let (answer, feed) = Answer::streamed();
    let server = having(answer).await;
    let env = signed_in(&server, "mira");
    let folder = env.dir.path().join("saved");
    std::fs::create_dir_all(&folder).unwrap();
    let file = token("text/csv", "tides.csv");
    // The user closed the system's dialog.
    assert_eq!(
        refused(&env, "files.save", json!({ "file": file })).await,
        "cancelled"
    );
    assert!(server.seen().is_empty());
    env.picker.next_save(&folder);
    let services = env.services.clone();
    let args = json!({ "file": file });
    let saving = tokio::spawn(async move {
        super::super::request(&services, "codemie", "files.save", args, true).await
    });
    feed.say("one");
    while names_in(&folder).is_empty() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    env.services.codemie.save(account(&server, "noor")).unwrap();
    feed.say("two");
    assert_eq!(saving.await.unwrap().unwrap_err().code, "cancelled");
    assert!(names_in(&folder).is_empty());
}

/// The server sends a page that somebody uploaded as a page. It is a file and no sign-in.
#[tokio::test]
async fn a_page_that_is_a_file_is_saved() {
    let page = "<!DOCTYPE html><title>Tides</title>";
    let html = Answer::raw(200, page).with("content-type", "text/html; charset=utf-8");
    let file = json!({"file": token("text/html", "tides.html")});
    let named = html
        .clone()
        .with("content-disposition", "attachment; filename=\"tides.html\"");
    let server = having(named).await;
    let env = signed_in(&server, "mira");
    let folder = env.dir.path().join("saved");
    std::fs::create_dir_all(&folder).unwrap();
    env.picker.next_save(&folder);
    call(&env, "files.save", file.clone()).await.unwrap();
    let saved = std::fs::read_to_string(folder.join("tides.html")).unwrap();
    assert_eq!(saved, page);
    // Without a name it is a page of something in between.
    let server = having(html).await;
    env.services.codemie.save(account(&server, "mira")).unwrap();
    env.picker.next_save(&folder);
    assert_eq!(refused(&env, "files.save", file).await, "permission");
}

// ------------------------------------------------------------------ chats

fn a_chat(history: Value) -> Value {
    json!({
        "id": "c-1", "conversation_name": "Tides / plan: \u{202e}v2", "assistant_ids": ["a-1"],
        "initial_assistant_id": "a-1", "history": history,
    })
}

#[tokio::test]
async fn a_chat_is_exported_whole_or_one_answer() {
    let asks = |turn: usize| json!({"role": "User", "message": "q", "historyIndex": turn});
    let says = |turn: usize| json!({"role": "Assistant", "message": "a", "historyIndex": turn, "assistantId": "a-1"});
    // Turn 1 was answered twice; turn 2 has a question that nobody answered before the second one.
    let history = json!([
        asks(0),
        says(0),
        asks(1),
        says(1),
        asks(1),
        says(1),
        asks(2),
        asks(2),
        says(2),
    ]);
    let server = Server::codemie_with(move |r| match r.path() {
        "/v1/conversations/c-1" => Answer::json(a_chat(history.clone())),
        path if path.ends_with("/export") => Answer::raw(200, "a document"),
        _ => Answer::error(404, "No such chat"),
    })
    .await;
    let env = signed_in(&server, "mira");
    let folder = env.dir.path().join("saved");
    std::fs::create_dir_all(&folder).unwrap();
    let export = async |args: Value| {
        env.picker.next_save(&folder);
        let mut whole = json!({"chat": "c-1"});
        whole
            .as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        call(&env, "chat.export", whole).await.map_err(|f| f.code)
    };
    for format in ["docx", "pdf", "json"] {
        let name = format!("Tides - plan_ v2.{format}");
        assert_eq!(
            export(json!({ "format": format })).await,
            Ok(json!({ "saved": name }))
        );
        assert_eq!(
            std::fs::read_to_string(folder.join(&name)).unwrap(),
            "a document"
        );
        assert_eq!(
            server.seen().pop().unwrap().target,
            format!("/v1/conversations/c-1/export?export_format={format}")
        );
    }
    call(&env, "chat.get", json!({"chat": "c-1"}))
        .await
        .unwrap();
    // The server counts the answers of a turn, not the lines of the chat.
    for (turn, answer, place) in [(0, 0, 0), (1, 0, 0), (1, 1, 1)] {
        let args = json!({"format": "pdf", "turn": turn, "answer": answer});
        assert!(export(args).await.is_ok());
        assert_eq!(
            server.seen().pop().unwrap().target,
            format!("/v1/conversations/c-1/history/{turn}/{place}/export?export_format=pdf")
        );
    }
    let before = server.seen().len();
    for (args, code) in [
        // The server would give another line of the chat.
        (
            json!({"format": "pdf", "turn": 2, "answer": 0}),
            "not_found",
        ),
        (
            json!({"format": "pdf", "turn": 1, "answer": 2}),
            "not_found",
        ),
        (json!({"format": "json", "turn": 0, "answer": 0}), "bad"),
        (json!({"format": "pdf", "turn": 0}), "bad"),
        (json!({"format": "pdf", "answer": 0}), "bad"),
        (json!({"format": "pptx"}), "bad"),
        (json!({"format": "pdf", "path": "/tmp/x"}), "bad"),
    ] {
        assert_eq!(export(args.clone()).await, Err(code), "{args}");
    }
    let exports = |r: &Seen| r.path().ends_with("/export");
    assert!(!server.seen()[before..].iter().any(exports));
}

#[tokio::test]
async fn the_answer_that_is_exported_is_the_one_that_was_seen() {
    let of = |id: &str| {
        json!([
            {"role": "User", "message": "q", "historyIndex": 0},
            {"role": "Assistant", "message": "a", "historyIndex": 0, "assistantId": "a-1", "requestId": id},
        ])
    };
    let history = Arc::new(Mutex::new(of("r-1")));
    let now = history.clone();
    let server = Server::codemie_with(move |r| match r.path() {
        "/v1/conversations/c-1" => Answer::json(a_chat(lock(&now).clone())),
        path if path.ends_with("/export") => Answer::raw(200, "a document"),
        _ => Answer::error(404, "No such chat"),
    })
    .await;
    let env = signed_in(&server, "mira");
    let folder = env.dir.path().join("saved");
    std::fs::create_dir_all(&folder).unwrap();
    let export = async |args: Value| {
        env.picker.next_save(&folder);
        call(&env, "chat.export", args).await.map_err(|f| f.code)
    };
    let one = json!({"chat": "c-1", "format": "pdf", "turn": 0, "answer": 0});
    let read = async || {
        call(&env, "chat.get", json!({"chat": "c-1"}))
            .await
            .unwrap()
    };
    read().await;
    assert!(export(one.clone()).await.is_ok());
    // It is given again in CodeMie's own window.
    *lock(&history) = of("r-2");
    let exports = |r: &Seen| r.path().ends_with("/0/export");
    let count = || server.seen().iter().filter(|r| exports(r)).count();
    assert_eq!(export(one.clone()).await, Err("not_found"));
    assert_eq!(count(), 1);
    // The whole chat is exported as it is there now, whatever that is.
    let whole = json!({"chat": "c-1", "format": "pdf"});
    assert!(export(whole).await.is_ok());
    read().await;
    assert!(export(one).await.is_ok());
    assert_eq!(count(), 2);
}

/// A picture for a message doesn't wait until three long files are saved.
#[tokio::test]
async fn a_file_is_sent_while_others_are_saved() {
    let server = Server::codemie_with(|r| match r.path() {
        BULK => taking(r, &[]),
        _ => Answer::raw(200, "it"),
    })
    .await;
    let env = signed_in(&server, "mira");
    let folder = env.dir.path().join("saved");
    std::fs::create_dir_all(&folder).unwrap();
    let go = server.hold("/v1/files/abc");
    let mut saving = Vec::new();
    for n in 0..PLACES {
        env.picker.next_save(&folder.join(format!("{n}.csv")));
        let services = env.services.clone();
        saving.push(tokio::spawn(async move {
            let args = json!({"file": "abc"});
            super::super::super::request(&services, "codemie", "files.save", args, true).await
        }));
        server.hears("/v1/files/abc", n).await;
    }
    pick(&env, &[write(&env, "pier.png", png(9, 7))]);
    let sent = call(&env, "files.pick", json!({}));
    let sent = tokio::time::timeout(Duration::from_secs(10), sent).await;
    let sent = sent.expect("it waits for the others").unwrap();
    assert_eq!(sent["files"][0]["name"], "pier.png");
    for one in saving {
        go.notify_one();
        one.await.unwrap().unwrap();
    }
    assert_eq!(names_in(&folder), ["0.csv", "1.csv", "2.csv"]);
}
