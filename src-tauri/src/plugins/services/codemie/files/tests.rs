//! Files on their way to CodeMie and back, on a server in this computer and temporary folders.
#[cfg(any(target_os = "macos", windows))]
use super::super::testing::is_marked;
use super::super::testing::{
    account, all, call, refused, signed_in, token, Answer, Seen, Server, MARK,
};
use super::*;
use crate::plugins::services::lock;
use crate::plugins::services::testing::Env;
use base64::Engine;
use std::path::Path;

const BULK: &str = "/v1/files/bulk";

fn position(all: &[u8], what: &[u8]) -> Option<usize> {
    all.windows(what.len()).position(|w| w == what)
}

/// The files of an upload as they stand on the wire: the name, untouched, and the bytes.
fn parts(r: &Seen) -> Vec<(String, Vec<u8>)> {
    let kind = r.header("content-type").unwrap();
    let mark = kind
        .strip_prefix("multipart/form-data; boundary=")
        .expect("a form with files");
    let (first, between) = (format!("--{mark}\r\n"), format!("\r\n--{mark}"));
    let mut rest = r
        .body
        .strip_prefix(first.as_bytes())
        .expect("begins with a part");
    let mut found = Vec::new();
    loop {
        let head = position(rest, b"\r\n\r\n").unwrap();
        let head_text = std::str::from_utf8(&rest[..head]).unwrap();
        let mut lines = head_text.split("\r\n");
        let name = lines
            .next()
            .and_then(|l| {
                l.strip_prefix("Content-Disposition: form-data; name=\"files\"; filename=\"")
            })
            .and_then(|l| l.strip_suffix('"'))
            .unwrap_or_else(|| panic!("{head_text}"));
        assert_eq!(
            lines.collect::<Vec<_>>(),
            ["Content-Type: application/octet-stream"]
        );
        rest = &rest[head + 4..];
        let end = position(rest, between.as_bytes()).unwrap();
        found.push((name.to_string(), rest[..end].to_vec()));
        rest = &rest[end + between.len()..];
        if rest == b"--\r\n" {
            return found;
        }
        rest = rest.strip_prefix(b"\r\n").unwrap();
    }
}

/// A name on the wire without the id in front of it, which makes it nobody else's.
fn bare(wire: &str) -> &str {
    let (id, name) = wire.split_once('_').expect("an id first");
    assert_eq!(id.len(), 36, "{wire}");
    uuid::Uuid::parse_str(id).expect("an id first");
    name
}

/// Takes every file but those in `bad`, which it names as the real one does; `#2`: the second one
/// of that name.
fn taking(r: &Seen, bad: &[&str]) -> Answer {
    let (mut files, mut failed) = (Vec::new(), Vec::new());
    let mut met: Vec<String> = Vec::new();
    for (name, _) in parts(r) {
        met.push(bare(&name).into());
        let nth = match met.iter().filter(|m| **m == *bare(&name)).count() {
            1 => String::new(),
            n => format!("#{n}"),
        };
        match bad.contains(&format!("{}{nth}", bare(&name)).as_str()) {
            true => failed.push(json!({"filename": name, "error": MARK})),
            false => files.push(json!({"file_url": token("text/plain", &name), "more": MARK})),
        }
    }
    let failed = match failed.is_empty() {
        true => Value::Null,
        false => json!(failed),
    };
    Answer::json(json!({"files": files, "failed_files": failed}))
}

async fn uploads(bad: &'static [&'static str]) -> Server {
    Server::codemie_with(move |r| match (r.method.as_str(), r.path()) {
        ("POST", BULK) => taking(r, bad),
        _ => Answer::error(404, "File not found"),
    })
    .await
}

fn write(env: &Env, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let folder = env.dir.path().join("mine");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(name), bytes).unwrap();
    folder.join(name)
}

fn pick(env: &Env, files: &[PathBuf]) {
    env.picker
        .next_files(&files.iter().map(PathBuf::as_path).collect::<Vec<_>>());
}

/// The plugin `codemie`, with whoever is signed in.
fn owner(env: &Env) -> Owner {
    let who = super::super::caller(&env.services, "codemie").unwrap();
    Owner::now(&env.services, &who).unwrap()
}

/// The names in a folder.
fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

// ------------------------------------------------------------------ to CodeMie

#[cfg(unix)]
#[tokio::test]
async fn an_upload_streams_the_file_with_its_name_quoted() {
    let server = uploads(&[]).await;
    let env = signed_in(&server, "mira");
    let long: Vec<u8> = (0..1_500_000u32).flat_map(|n| n.to_le_bytes()).collect();
    let files = [
        (
            "say \"hi\".txt",
            "say %22hi%22.txt",
            b"\r\n--x\r\n".to_vec(),
        ),
        ("a\r\nX-Evil: 1.md", "a%0D%0AX-Evil: 1.md", b"two".to_vec()),
        ("Звіт №3.pdf", "Звіт №3.pdf", long),
        ("empty.csv", "empty.csv", Vec::new()),
    ];
    let paths: Vec<PathBuf> = files.iter().map(|(n, _, b)| write(&env, n, b)).collect();
    pick(&env, &paths);
    let answer = call(&env, "files.pick", json!({})).await.unwrap();

    let seen: Vec<Seen> = server.seen();
    let posts: Vec<&Seen> = seen.iter().filter(|r| r.path() == BULK).collect();
    assert_eq!(posts.len(), 1);
    // Its length is said before, so nothing had to be held to find it out.
    assert_eq!(
        posts[0].header("content-length"),
        Some(posts[0].body.len().to_string().as_str())
    );
    assert_eq!(posts[0].header("transfer-encoding"), None);
    let sent = parts(posts[0]);
    assert_eq!(sent.len(), files.len());
    for ((_, wire, bytes), (name, body)) in files.iter().zip(&sent) {
        assert_eq!(bare(name), *wire);
        assert!(body == bytes, "{name:?} arrived changed");
    }
    assert_eq!(answer["failed"], json!([]));
    let given = answer["files"].as_array().unwrap();
    for (((name, _, bytes), (wire, _)), file) in files.iter().zip(&sent).zip(given) {
        assert_eq!(
            *file,
            json!({"file": token("text/plain", wire), "name": name, "type": "text/plain",
                "picture": false, "size": bytes.len()})
        );
    }
    let said = answer.to_string();
    assert!(!said.contains(env.dir.path().to_str().unwrap()) && !said.contains(MARK));
}

/// No piece of a file is longer than what is read at once.
#[tokio::test]
async fn an_upload_is_read_piece_by_piece() {
    let env = signed_in(&uploads(&[]).await, "mira");
    let file = write(&env, "long.bin", vec![7u8; 1_000_000]);
    let (upload, failed) = Upload::of_disk(vec![file.clone()], owner(&env)).await;
    assert!(failed.is_empty());
    let mut going = upload.going();
    let mut total = 0;
    while let Some(piece) = going.next().await.unwrap() {
        assert!(piece.len() <= 64 * 1024, "{}", piece.len());
        total += piece.len() as u64;
    }
    assert_eq!(total, upload.length());
    // One that got shorter meanwhile isn't filled up with something else.
    std::fs::write(&file, "short").unwrap();
    let mut going = upload.going();
    let ended = loop {
        match going.next().await {
            Ok(Some(_)) => {}
            Ok(None) => break Ok(()),
            Err(_) => break Err(()),
        }
    };
    assert_eq!(ended, Err(()));
}

#[tokio::test]
async fn twenty_files_and_a_hundred_megabytes() {
    let server = uploads(&[]).await;
    let env = signed_in(&server, "mira");
    let many: Vec<PathBuf> = (1..=21)
        .map(|n| write(&env, &format!("f{n:02}.txt"), "x"))
        .collect();
    pick(&env, &many);
    let answer = call(&env, "files.pick", json!({})).await.unwrap();
    assert_eq!(answer["files"].as_array().unwrap().len(), 20);
    assert_eq!(answer["failed"].as_array().unwrap().len(), 1);
    assert_eq!(answer["failed"][0]["name"], "f21.txt");
    assert!(answer["failed"][0]["message"].is_string());

    let handles = vec!["h1"; 21];
    assert_eq!(
        refused(&env, "files.upload", json!({"handles": handles})).await,
        "limit"
    );
    assert_eq!(
        refused(&env, "files.upload", json!({"handles": []})).await,
        "bad"
    );

    // Files without content on the disk, so that they take no place.
    let sized = |name: &str, size: u64| {
        let path = write(&env, name, "");
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_len(size).unwrap();
        path
    };
    let most = 100 * 1024 * 1024;
    let (just, over) = (sized("just.bin", most), sized("over.bin", most + 1));
    let (upload, failed) = Upload::of_disk(vec![just, over.clone()], owner(&env)).await;
    assert!(upload.length() > most && upload.length() < most + 1000);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].0, "over.bin");
    // Only one that is too long: nobody is asked.
    let before = server.heard(BULK);
    pick(&env, &[over]);
    let answer = call(&env, "files.pick", json!({})).await.unwrap();
    assert_eq!(answer["files"], json!([]));
    assert_eq!(answer["failed"][0]["name"], "over.bin");
    assert_eq!(server.heard(BULK), before);

    // A pasted one has 8 MB.
    let paste = |size: usize| {
        let data = base64::engine::general_purpose::STANDARD.encode(vec![1u8; size]);
        json!({"name": "Picture.png", "type": "image/png", "data": data})
    };
    let most = 8 * 1024 * 1024;
    assert_eq!(refused(&env, "files.paste", paste(most + 1)).await, "limit");
    let answer = call(&env, "files.paste", paste(most)).await.unwrap();
    assert_eq!(answer["files"][0]["size"], most);
    assert_eq!(answer["files"][0]["name"], "Picture.png");
    for bad in [
        json!({"name": "a.txt", "type": "text/plain", "data": "no base64!"}),
        json!({"name": "a.txt", "type": "text/plain"}),
        json!({"name": "a.txt", "type": "text/plain", "data": "", "path": "/etc/hosts"}),
    ] {
        assert_eq!(refused(&env, "files.paste", bad).await, "bad");
    }
}

#[tokio::test]
async fn a_failed_file_is_named() {
    // Two files with one name: the server hears two, so that it can say which one it means.
    let server = uploads(&["b.txt", "notes.md#2"]).await;
    let env = signed_in(&server, "mira");
    std::fs::create_dir_all(env.dir.path().join("other")).unwrap();
    let twin = env.dir.path().join("other/notes.md");
    std::fs::write(&twin, "twin").unwrap();
    let files = [
        write(&env, "a.txt", "1"),
        write(&env, "b.txt", "22"),
        write(&env, "notes.md", "333"),
        twin,
        env.dir.path().join("gone.txt"),
        env.dir.path().join("other"),
        write(&env, "c.txt", "55555"),
    ];
    pick(&env, &files);
    let answer = call(&env, "files.pick", json!({})).await.unwrap();
    let brief = |list: &Value, field: &str| -> Vec<(String, Value)> {
        let all = list.as_array().unwrap().iter();
        all.map(|f| (f["name"].as_str().unwrap().into(), f[field].clone()))
            .collect()
    };
    assert_eq!(
        brief(&answer["files"], "size"),
        [
            ("a.txt".to_string(), json!(1)),
            ("notes.md".into(), json!(3)),
            ("c.txt".into(), json!(5)),
        ]
    );
    let last = history::file(answer["files"][2]["file"].as_str().unwrap());
    assert_eq!(last["name"], "c.txt");
    let mut failed: Vec<String> = brief(&answer["failed"], "message")
        .into_iter()
        .map(|(name, message)| {
            assert!(!message.as_str().unwrap().is_empty());
            name
        })
        .collect();
    failed.sort();
    assert_eq!(failed, ["b.txt", "gone.txt", "notes.md", "other"]);
    // The server's own words stay here.
    assert!(!answer.to_string().contains(MARK));

    // One that loses count is not believed.
    let odd = Server::codemie_with(|_| {
        Answer::json(json!({"files": [{"file_url": "a"}, {"file_url": "b"}], "failed_files": null}))
    });
    let odd = odd.await;
    env.services.codemie.save(account(&odd, "mira")).unwrap();
    pick(&env, &files[..1]);
    assert_eq!(refused(&env, "files.pick", json!({})).await, "server");
}

/// The server keeps one file per user and name, so each one has a name of its own there.
#[tokio::test]
async fn files_with_one_name_stay_two() {
    let server = uploads(&[]).await;
    let env = signed_in(&server, "mira");
    let paste = async |name: &str| {
        let args = json!({"name": name, "type": "image/png", "data": "eA=="});
        let answer = call(&env, "files.paste", args).await.unwrap();
        answer["files"][0].clone()
    };
    let (one, two) = (paste("image.png").await, paste("image.png").await);
    assert_ne!(one["file"], two["file"]);
    std::fs::create_dir_all(env.dir.path().join("other")).unwrap();
    let twin = env.dir.path().join("other/image.png");
    std::fs::write(&twin, "twin").unwrap();
    pick(&env, &[write(&env, "image.png", "1"), twin]);
    let picked = call(&env, "files.pick", json!({})).await.unwrap();
    let files = picked["files"].as_array().unwrap();
    assert_ne!(files[0]["file"], files[1]["file"]);
    // The user sees the name they know, also in a chat that is opened again.
    for file in [&one, &two, &files[0], &files[1]] {
        assert_eq!(file["name"], "image.png");
        let again = history::file(file["file"].as_str().unwrap());
        assert_eq!(again["name"], "image.png");
    }
    // A disk takes names of 255 bytes. Its ending stays, since the server goes by that.
    let wire = |file: &Value| {
        let token = file["file"].as_str().unwrap();
        let whole = base64::engine::general_purpose::STANDARD.decode(token);
        let whole = String::from_utf8(whole.unwrap()).unwrap();
        whole.rsplit_once('~').unwrap().1.to_string()
    };
    for name in [
        "ü".repeat(400) + ".markdown",
        "\"".repeat(200) + ".md",
        "a".repeat(300),
    ] {
        let file = paste(&name).await;
        assert_eq!(file["name"], name);
        let wire = wire(&file);
        assert!(wire.len() < 255 && wire.len() > 240, "{}", wire.len());
        let ending = name.rfind('.').map_or("", |dot| &name[dot..]);
        assert!(bare(&wire).ends_with(ending), "{wire}");
    }
    // Nor does a name lead to another file of the user.
    assert_eq!(bare(&wire(&paste("a/../../x.md").await)), "a_.._.._x.md");
}

/// One file nobody may read doesn't hold up the others.
#[cfg(unix)]
#[tokio::test]
async fn a_file_that_cannot_be_read_is_named() {
    use std::os::unix::fs::PermissionsExt;
    let server = uploads(&[]).await;
    let env = signed_in(&server, "mira");
    let shut = write(&env, "shut.md", "x");
    std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(0o000)).unwrap();
    pick(
        &env,
        &[write(&env, "a.md", "1"), shut, write(&env, "b.md", "2")],
    );
    let answer = call(&env, "files.pick", json!({})).await.unwrap();
    let names = |list: &Value| -> Vec<String> {
        let all = list.as_array().unwrap().iter();
        all.map(|f| f["name"].as_str().unwrap().into()).collect()
    };
    assert_eq!(names(&answer["files"]), ["a.md", "b.md"]);
    assert_eq!(names(&answer["failed"]), ["shut.md"]);

    // One that breaks while it goes ends the upload, and the words name it.
    let long = write(&env, "tides\u{202e}.csv", vec![b'x'; 200_000]);
    pick(&env, &[write(&env, "a.md", "1"), long.clone()]);
    let c = &env.services.codemie;
    let places = c.desk.moving.acquire_many(PLACES as u32).await.unwrap();
    let services = env.services.clone();
    let picking = tokio::spawn(async move {
        super::super::request(&services, "codemie", "files.pick", json!({}), true).await
    });
    while lock(&env.picker.1).len() > 0 || c.desk.dialog.available_permits() == 0 {
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    std::fs::write(&long, "short").unwrap();
    drop(places);
    let f = picking.await.unwrap().unwrap_err();
    assert_eq!(f.code, "bad");
    assert!(f.message.contains("tides\\u{202e}.csv"), "{}", f.message);
}

/// A server that takes nothing any more is given up on after a minute, and one that takes a piece
/// now and then isn't.
#[tokio::test]
async fn an_upload_ends_when_nothing_goes() {
    let env = signed_in(&uploads(&[]).await, "mira");
    let upload = Upload::of(
        vec![("a.md".into(), Source::Memory(vec![1; 10]))],
        owner(&env),
    );
    tokio::time::pause();
    let began = Instant::now();
    let mut going = upload.going();
    let moving = async {
        for _ in 0..3 {
            tokio::time::sleep(NEXT - Duration::from_secs(1)).await;
            going.next().await.unwrap().unwrap();
        }
        std::future::pending::<()>().await
    };
    tokio::select! { _ = moving => {}, _ = upload.stalls() => {} }
    let took = began.elapsed().as_secs();
    let all = 3 * (NEXT.as_secs() - 1);
    // All of it went: now the server puts it away, which may take longer.
    assert!(
        (all + MAKING.as_secs()..all + MAKING.as_secs() + 2).contains(&took),
        "{took}"
    );
    let upload = Upload::of(
        vec![("a.md".into(), Source::Memory(vec![1; 10]))],
        owner(&env),
    );
    let began = Instant::now();
    upload.stalls().await;
    assert_eq!(began.elapsed().as_secs(), NEXT.as_secs());
}

/// What is left of an upload doesn't go when the user signs out or the plugin is unloaded.
#[tokio::test]
async fn an_upload_ends_with_its_account_and_its_plugin() {
    for unload in [false, true] {
        let server = uploads(&[]).await;
        let env = signed_in(&server, "mira");
        let s = &env.services;
        let file = write(&env, "long.bin", vec![7u8; 1_000_000]);
        let (upload, _) = Upload::of_disk(vec![file], owner(&env)).await;
        let mut going = upload.going();
        for _ in 0..3 {
            assert!(going.next().await.unwrap().is_some());
        }
        match unload {
            true => s.codemie.forget("codemie"),
            false => s.codemie.sign_out().unwrap(),
        }
        assert!(going.next().await.is_err());
        assert!(
            lock(&upload.broken).is_none(),
            "that isn't the file's fault"
        );
    }
}

#[tokio::test]
async fn a_handle_of_another_plugin_is_refused() {
    let server = uploads(&[]).await;
    let env = signed_in(&server, "mira");
    env.plugin("other", all(), json!([]));
    let file = write(&env, "a.txt", "mine");
    let hand = |id: &str| {
        let made =
            crate::plugins::services::files::hand(&env.services, id, vec![file.clone()]).unwrap();
        made[0]["file"].as_str().unwrap().to_string()
    };
    let (own, foreign) = (hand("codemie"), hand("other"));
    for wrong in [foreign.as_str(), "h1", "", file.to_str().unwrap()] {
        let args = json!({"handles": [own, wrong]});
        assert_eq!(
            refused(&env, "files.upload", args).await,
            "not_found",
            "{wrong}"
        );
    }
    assert!(server.seen().is_empty());
    let answer = call(&env, "files.upload", json!({"handles": [own]})).await;
    assert_eq!(answer.unwrap()["files"][0]["name"], "a.txt");
}

/// What was picked under one account isn't sent, or said, under another.
#[tokio::test]
async fn files_stay_with_their_account() {
    let server = uploads(&[]).await;
    let env = signed_in(&server, "mira");
    let go = server.hold(BULK);
    pick(&env, &[write(&env, "a.txt", "mine")]);
    let services = env.services.clone();
    let picking = tokio::spawn(async move {
        super::super::request(&services, "codemie", "files.pick", json!({}), true).await
    });
    server.hears(BULK, 0).await;
    env.services.codemie.save(account(&server, "noor")).unwrap();
    go.notify_one();
    assert_eq!(picking.await.unwrap().unwrap_err().code, "cancelled");
    // Signed out: said before any dialog opens.
    env.services.codemie.sign_out().unwrap();
    pick(&env, &[write(&env, "a.txt", "mine")]);
    assert_eq!(refused(&env, "files.pick", json!({})).await, "signed_out");
    assert_eq!(lock(&env.picker.1).len(), 1);
}

// ------------------------------------------------------------------ from CodeMie

/// A server that has this file under every token.
async fn having(answer: Answer) -> Server {
    Server::codemie_with(move |_| answer.clone()).await
}

#[tokio::test]
async fn a_token_stays_one_part_of_the_address() {
    let png = b"\x89PNG\r\n\x1a\n rest".to_vec();
    let server = having(Answer::raw(200, png)).await;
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
    let good: [(&[u8], &str); 5] = [
        (b"\x89PNG\r\n\x1a\nrest", "image/png"),
        (b"\xff\xd8\xff\xe0rest", "image/jpeg"),
        (b"GIF87arest", "image/gif"),
        (b"GIF89arest", "image/gif"),
        (b"RIFF\x04\0\0\0WEBPrest", "image/webp"),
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
    let bad: [&[u8]; 6] = [
        b"<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"alert(1)\"/>",
        b"<!DOCTYPE html><script>alert(1)</script>",
        b"RIFF\x04\0\0\0WAVErest",
        b"\x89PNG",
        b"GIF88a",
        b"",
    ];
    for bytes in bad {
        assert_eq!(
            picture(bytes, "image/png").await.unwrap_err().code,
            "bad",
            "{bytes:?}"
        );
    }
    let mut long = b"\x89PNG\r\n\x1a\n".to_vec();
    long.resize(8 * 1024 * 1024 + 1, 0);
    assert_eq!(picture(&long, "image/png").await.unwrap_err().code, "limit");
    long.pop();
    assert!(picture(&long, "image/png").await.is_ok());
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
        (Answer::error(404, "File not found"), "not_found"),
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
            assert!(matches!(code, "expired" | "server"), "{status} {code}");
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
    // Without a name it is the sign-in page of something in between.
    let server = having(html).await;
    env.services.codemie.save(account(&server, "mira")).unwrap();
    env.picker.next_save(&folder);
    assert_eq!(refused(&env, "files.save", file).await, "expired");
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
        _ => Answer::error(404, "Conversation not found"),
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
async fn files_need_their_part_and_the_page() {
    use super::super::request;
    let server = uploads(&[]).await;
    let env = signed_in(&server, "mira");
    env.plugin("codemie", json!({"codemie": {"chat": true}}), json!([]));
    env.plugin("filer", json!({"codemie": {"files": true}}), json!([]));
    let s = &env.services;
    for op in [
        "files.pick",
        "files.upload",
        "files.paste",
        "files.picture",
        "files.save",
    ] {
        assert_eq!(refused(&env, op, json!({})).await, "permission", "{op}");
        let away = request(s, "filer", op, json!({}), false).await.unwrap_err();
        let code = if op == "files.picture" {
            "bad"
        } else {
            "permission"
        };
        assert_eq!(away.code, code, "{op}");
    }
    let args = json!({"chat": "c-1", "format": "pdf"});
    let e = request(s, "filer", "chat.export", args.clone(), true).await;
    assert_eq!(e.unwrap_err().code, "permission");
    let e = request(s, "codemie", "chat.export", args, false).await;
    assert_eq!(e.unwrap_err().code, "permission");
}
