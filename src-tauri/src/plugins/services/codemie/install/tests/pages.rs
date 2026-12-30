//! What a dialog shows of a skill's files: all of each, page by page, and the same copy to its end.
use super::*;

const MB: usize = 1024 * 1024;

/// All of a file, joined from its pages as the window does it, with the last page.
async fn whole(w: &World, token: &str, path: &str, side: Option<&str>) -> (String, Value) {
    let (mut text, mut from) = (String::new(), 0);
    loop {
        let ask = match from {
            0 => json!({ "file": path }),
            _ => json!({"file": path, "from": from}),
        };
        let mut page = w.peeks(token, ask).await.unwrap();
        if let Some(side) = side {
            page = page[side].take();
        }
        assert_eq!(page["from"], from, "{path}");
        text.push_str(page["text"].as_str().unwrap());
        match page["next"].as_u64() {
            None => return (text, page),
            Some(next) => {
                assert!(next > from, "{path}");
                from = next;
            }
        }
    }
}

/// A shell runs a script with an odd byte in it, and an agent reads such a page: so the dialog shows
/// them too, and says that they are odd.
#[tokio::test]
async fn every_file_can_be_read_to_its_end() {
    let w = world().await;
    let long = "ü€𝄞\r\n".repeat(250 * 1024);
    let half = [b"x".repeat(MB - 1), "€".into(), b"\xff y".to_vec()].concat();
    let many = [b"\x89PNG\0\x01\x02\xff".repeat(100), b"word".to_vec()].concat();
    let files: Vec<(Piece, &str, [bool; 2])> = vec![
        (
            ("a.md", b"plain \xc3\xbc\t\r\n"),
            "plain ü\t\r\n",
            [false, false],
        ),
        (
            ("cr.py", b"# a\rprint(1)\n"),
            "# a\rprint(1)\n",
            [true, false],
        ),
        (("empty.md", b""), "", [false, false]),
        (
            ("zero.sh", b"#!/bin/sh\n\0rm -rf x\n"),
            "#!/bin/sh\n\0rm -rf x\n",
            [true, false],
        ),
        (
            ("odd.md", b"# Guide\xff\n@now\n"),
            "# Guide\u{fffd}\n@now\n",
            [true, false],
        ),
        (
            ("wide.txt", b"\xff\xfeh\0i\0"),
            "\u{fffd}\u{fffd}h\0i\0",
            [true, true],
        ),
        (("long.md", long.as_bytes()), &long, [false, false]),
    ];
    let mut pieces: Vec<Piece> = files.iter().map(|(piece, ..)| *piece).collect();
    pieces.extend([("half.md", half.as_slice()), ("many.png", &many)]);
    w.has("s-1", "tides", "x", &pieces);
    let (token, facts) = w.opened(json!({"id": "s-1"})).await;
    for ((path, bytes), text, [odd, binary]) in &files {
        let (shown, last) = whole(&w, &token, path, None).await;
        assert_eq!(shown.len(), text.len(), "{path}");
        assert!(shown == *text, "{path}");
        assert_eq!(last["size"], bytes.len(), "{path}");
        assert_eq!(
            (&last["odd"], &last["binary"]),
            (&json!(odd), &json!(binary)),
            "{path}"
        );
    }
    // One odd byte at the end is said on the first page.
    let first = w.peeks(&token, json!({"file": "half.md"})).await.unwrap();
    assert_eq!(first["odd"], true);
    assert_eq!(first["next"], MB - 1);
    let (text, _) = whole(&w, &token, "half.md", None).await;
    assert!(text.ends_with("x€\u{fffd} y"));
    let (text, last) = whole(&w, &token, "many.png", None).await;
    assert!(text.ends_with("word") && last["binary"] == true);
    let script = |path: &str| {
        let mut files = facts["files"].as_array().unwrap().iter();
        files.find(|f| f["path"] == path).unwrap()["script"] == true
    };
    assert!(script("zero.sh") && !script("odd.md"));

    // Behind the end is nothing.
    for from in [11, 12, 5_000_000_000_u64] {
        let page = w.peeks(&token, json!({"file": "a.md", "from": from})).await;
        assert_eq!(
            page.unwrap(),
            json!({"text": "", "from": from, "next": null, "size": 11, "odd": false, "binary": false})
        );
    }
    for odd in [json!(-1), json!("0"), json!(1.5)] {
        let ask = json!({"file": "a.md", "from": odd});
        assert_eq!(w.peeks(&token, ask).await.unwrap_err().code, "bad", "{odd}");
    }
}

/// Programs go by what they begin with, whatever they are called.
#[tokio::test]
async fn a_program_is_marked_by_its_first_bytes() {
    let w = world().await;
    let programs: [Piece; 6] = [
        ("a.txt", b"\xcf\xfa\xed\xfe\x07\0\0\x01"),
        ("b.md", b"\xca\xfe\xba\xbe\0\0\0\x02"),
        ("c.json", b"\x7fELF\x02\x01"),
        ("d.png", b"MZ\x90\0\x03"),
        ("e.csv", b"\xfe\xed\xfa\xce\0"),
        ("f.md", b"#!/bin/sh\n"),
    ];
    let others: [Piece; 3] = [("g.png", b"\x89PNG\r\n"), ("h.md", b"ELF"), ("i.md", b"M")];
    w.has("s-1", "tides", "x", &[&programs[..], &others].concat());
    let (_, facts) = w.opened(json!({"id": "s-1"})).await;
    let files = facts["files"].as_array().unwrap();
    let marked: Vec<bool> = files.iter().map(|f| f["script"] == true).collect();
    assert_eq!(
        marked,
        [false, true, true, true, true, true, true, false, false, false]
    );
}

/// An installed skill whose long file the user changed, with an update of it; and that file.
async fn to_update(w: &World, long: &str) -> PathBuf {
    w.has("s-1", "tides", "Read.\n", &[("long.md", b"first"), GUIDE]);
    w.puts("s-1", "tides", "both", "user").await.unwrap();
    let mine = w.copilot("tides").join("long.md");
    write(&mine, long);
    w.has(
        "s-1",
        "tides",
        "Read.\n",
        &[("long.md", b"a short one"), GUIDE],
    );
    mine
}

/// Both sides of an update are read in the same steps, and one is over before the other.
#[tokio::test]
async fn one_side_can_be_longer_than_the_other() {
    let w = world().await;
    let long = "my words ".repeat(300 * 1024);
    to_update(&w, &long).await;
    let (token, _) = asked(w.asks("skills.update", w.key().await).await, "skill_update");
    let (text, _) = whole(&w, &token, "long.md", Some("was")).await;
    assert!(text == long);
    let ask = json!({"file": "long.md", "from": MB});
    let page = w.peeks(&token, ask).await.unwrap();
    assert_eq!(
        page["now"],
        json!({"text": "", "from": MB, "next": null, "size": 11, "odd": false, "binary": false})
    );
    assert_eq!(page["was"]["from"], MB);
    w.says(&token, json!(true)).await.unwrap();
}

/// One the user made longer than any file of a skill is read piece by piece.
#[tokio::test]
async fn a_file_over_the_limit_is_shown_too() {
    let w = world().await;
    let long = "my longer words ".repeat(700 * 1024);
    assert!(long.len() > skills_read::LIMIT);
    let mine = to_update(&w, &long).await;
    let (token, _) = asked(w.asks("skills.update", w.key().await).await, "skill_update");
    let (text, last) = whole(&w, &token, "long.md", Some("was")).await;
    assert!(text == long);
    assert_eq!(last["size"], long.len());
    write(&mine, &long.to_uppercase());
    let f = w.peeks(&token, json!({"file": "long.md"})).await;
    assert!(f.unwrap_err().message.contains("were changed"));
}

/// The beginning of one copy with the end of another would be a text nobody has.
#[tokio::test]
async fn the_pages_of_a_file_are_of_one_copy() {
    let w = world().await;
    let long = "my words ".repeat(300 * 1024);
    let mine = to_update(&w, &long).await;
    let (token, _) = asked(w.asks("skills.update", w.key().await).await, "skill_update");
    let first = w.peeks(&token, json!({"file": "long.md"})).await.unwrap();
    assert_eq!(first["was"]["next"], MB);
    // As long as before, and changed behind what was shown.
    let sly = format!("{}{}", &long[..2 * MB], &long[2 * MB..].to_uppercase());
    assert_eq!(sly.len(), long.len());
    for changed in [Some(sly.as_str()), None] {
        match changed {
            Some(text) => write(&mine, text),
            None => std::fs::remove_file(&mine).unwrap(),
        }
        for from in [0, MB] {
            let look = w.peeks(&token, json!({"file": "long.md", "from": from}));
            let f = look.await.unwrap_err();
            assert_eq!(f.code, "cancelled");
            assert!(f.message.contains("were changed"), "{}", f.message);
        }
    }
    // Others can still be read, and the way back is one.
    w.peeks(&token, json!({"file": "docs/guide.md"}))
        .await
        .unwrap();
    write(&mine, &long);
    let next = w
        .peeks(&token, json!({"file": "long.md", "from": MB}))
        .await;
    assert_eq!(
        next.unwrap()["was"]["text"].as_str().unwrap(),
        &long[MB..2 * MB]
    );
    // A yes was for what was shown.
    write(&mine, &sly);
    let before = tree(&w.home);
    let f = w.says(&token, json!(true)).await.unwrap_err();
    assert_eq!(f.code, "cancelled");
    assert!(f.message.contains("were changed"), "{}", f.message);
    assert_eq!(tree(&w.home), before);
    assert!(text_of(&mine) == sly);
}
