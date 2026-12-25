//! Icons of assistants, with a server, authors and sites that mean no good.
use super::super::request;
use super::super::testing::{account, all, call, refused, signed_in, Answer, Seen, Server, MARK};
use super::*;
use crate::plugins::services::testing::Env;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use tokio::sync::Notify;

/// 96 by 96, as far as its head says.
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0`\0\0\0`rest";
const SITE: &str = "icons.example.net";

fn data(kind: &str, bytes: &[u8]) -> Value {
    json!({ "data": format!("data:{kind};base64,{}", STANDARD.encode(bytes)) })
}

/// A server whose assistants `a-0`, `a-1` and so on have their icons at these addresses, and which
/// answers for its files like this.
async fn server(icons: &[&str], file: impl Fn(&Seen) -> Answer + Send + Sync + 'static) -> Server {
    let card = |(n, at): (usize, &&str)| json!({"id": format!("a-{n}"), "name": "Compass", "icon_url": at});
    let cards: Vec<Value> = icons.iter().enumerate().map(card).collect();
    Server::codemie_with(move |r| match r.path() {
        "/v1/assistants" => Answer::json(json!({"data": cards, "pagination": {}})),
        path if path.starts_with("/v1/files/") => file(r),
        _ => Answer::error(404, "Not found"),
    })
    .await
}

/// Which of the assistants in the list have an icon.
async fn listed(env: &Env) -> Vec<bool> {
    let list = call(env, "assistants.list", json!({"scope": "project"})).await;
    let list = list.unwrap();
    assert!(!list.to_string().contains("://"), "{list}");
    let icons = items(&list["items"]).map(|a| a["icon"].as_bool().unwrap());
    icons.collect()
}

async fn icon(env: &Env, id: &str) -> Value {
    let args = json!({ "assistant": id });
    call(env, "assistants.icon", args).await.unwrap()
}

/// What the plugin hears of an icon at `at`, with sites that answer like this.
async fn elsewhere(
    at: &str,
    names: &[(&str, &[&str])],
    site: impl Fn(&Seen) -> Answer + Send + Sync + 'static,
) -> (Value, Vec<Seen>, Vec<String>) {
    let server = server(&[at], |_| Answer::raw(200, PNG)).await;
    let env = signed_in(&server, "mira");
    let played = Server::start(site).await;
    let sites = &env.opened.sites;
    sites.play(played.origin.rsplit(':').next().unwrap().parse().unwrap());
    for (name, to) in names {
        sites.lead(name, to);
    }
    assert_eq!(listed(&env).await, [true], "{at}");
    let got = icon(&env, "a-0").await;
    assert!(server.seen().iter().all(|r| !r.path().contains("/files")));
    (got, played.seen(), sites.asked())
}

#[tokio::test]
async fn a_file_of_the_server_is_asked_for_by_its_token_alone() {
    // Whatever stands in front of it, and whether it was encoded.
    let icons = [
        "http://backend.internal:8080/v1/files/a/b+c==",
        "https://codemie.example.com/code-assistant-api/v1/files/a%2Fb%2bc%3D%3d",
        "/v1/files/a/b+c==",
        "https://icons.example.net/v1/files/x/v1/files/a/b+c==",
    ];
    let server = server(&icons, |_| Answer::raw(200, PNG)).await;
    let env = signed_in(&server, "mira");
    assert_eq!(listed(&env).await, [true; 4]);
    for (n, at) in icons.iter().enumerate() {
        let got = icon(&env, &format!("a-{n}")).await;
        assert_eq!(got, data("image/png", PNG), "{at}");
    }
    // It is one file, so it was asked for once.
    let files = server.seen();
    let mut files = files.iter().filter(|r| r.path().contains("/files"));
    let asked = files.next().unwrap();
    assert_eq!(asked.target, "/v1/files/a%2Fb%2Bc%3D%3D");
    assert_eq!(asked.header("cookie"), Some("_oauth2_proxy=mira"));
    assert!(files.next().is_none());
    assert!(env.opened.sites.asked().is_empty());
}

#[tokio::test]
async fn a_token_leads_to_no_other_address() {
    let icons = [
        "https://codemie.example.com/v1/files/../user",
        "https://codemie.example.com/v1/files/..%2f..%2fuser",
        "https://codemie.example.com/v1/files/%2e%2e%2Fuser",
        "https://codemie.example.com/v1/files/a%2f..%2f..%2fuser",
        "https://codemie.example.com/v1/files/%252e%252e%252fuser",
        "https://codemie.example.com/v1/files/a?b",
        "https://codemie.example.com/v1/files/a%3Fb",
        "https://codemie.example.com/v1/files/a%23b",
        "https://codemie.example.com/v1/files/a%5cb",
        "https://codemie.example.com/v1/files/a%0d%0ab",
        "https://codemie.example.com/v1/files/a%zz",
        "https://codemie.example.com/v1/files/%2Fuser",
        "https://codemie.example.com/v1/files/",
    ];
    let server = server(&icons, |_| Answer::raw(200, PNG)).await;
    let env = signed_in(&server, "mira");
    assert_eq!(listed(&env).await, [false; 13]);
    let before = server.seen().len();
    for (n, at) in icons.iter().enumerate() {
        let id = format!("a-{n}");
        assert_eq!(icon(&env, &id).await, Value::Null, "{at}");
    }
    assert_eq!(server.seen().len(), before);
}

#[tokio::test]
async fn another_site_learns_nothing_of_who_asks() {
    let at = "https://icons.example.net/set/compass.png?size=2#mira";
    let names: [(&str, &[&str]); 1] = [(SITE, &["93.184.216.34"])];
    let (got, asked, _) = elsewhere(at, &names, |_| Answer::raw(200, PNG)).await;
    assert_eq!(got, data("image/png", PNG));
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].method, "GET");
    assert_eq!(asked[0].target, "/set/compass.png?size=2");
    let mut headers = asked[0].headers.clone();
    headers.sort();
    let headers: Vec<_> = headers.iter().map(|(k, v)| (&k[..], &v[..])).collect();
    assert_eq!(
        headers,
        [
            ("accept", "image/png, image/jpeg, image/webp, image/gif"),
            ("host", SITE),
            ("user-agent", "CodeMie-Connect"),
        ]
    );
}

#[tokio::test]
async fn an_address_that_may_not_be_asked_is_no_icon() {
    let icons = [
        "https://127.0.0.1/compass.png",
        "https://mira:secret@icons.example.net/compass.png",
        "http://icons.example.net/compass.png",
        "https://printer.local/compass.png",
        "",
    ];
    let server = server(&icons, |_| Answer::raw(200, PNG)).await;
    let env = signed_in(&server, "mira");
    assert_eq!(listed(&env).await, [false; 5]);
    for n in 0..icons.len() {
        assert_eq!(icon(&env, &format!("a-{n}")).await, Value::Null);
    }
    assert!(env.opened.sites.asked().is_empty());
}

#[tokio::test]
async fn a_name_must_lead_to_the_public_network() {
    let at = "https://icons.example.net/compass.png";
    let private: [&[&str]; 6] = [
        &["127.0.0.1"],
        &["10.0.0.5"],
        &["93.184.216.34", "192.168.1.1"],
        &["::ffff:93.184.216.34"],
        &["64:ff9b::a9fe:a9fe"],
        &[],
    ];
    for to in private {
        let (got, asked, looked) = elsewhere(at, &[(SITE, to)], |_| Answer::raw(200, PNG)).await;
        assert_eq!((got, asked.len()), (Value::Null, 0), "{to:?}");
        assert_eq!(looked, [SITE]);
    }
    // What it leads to later doesn't count: it is looked up once.
    let names: [(&str, &[&str]); 2] = [(SITE, &["93.184.216.34"]), (SITE, &["127.0.0.1"])];
    let (got, asked, looked) = elsewhere(at, &names, |_| Answer::raw(200, PNG)).await;
    assert_eq!((got, asked.len()), (data("image/png", PNG), 1));
    assert_eq!(looked, [SITE]);
}

#[tokio::test]
async fn a_redirect_is_an_address_like_the_first() {
    let to = |at: &str| {
        let at = at.to_string();
        move |r: &Seen| match r.path() {
            "/start" => Answer::raw(302, "").with("location", &at),
            path => match path.strip_prefix("/left/").and_then(|n| n.parse().ok()) {
                Some(0) | None => Answer::raw(200, PNG),
                Some(n) => Answer::raw(307, "").with("location", &format!("{}", n - 1)),
            },
        }
    };
    let at = "https://icons.example.net/start";
    let public: &[&str] = &["93.184.216.34"];
    let names = [
        (SITE, public),
        ("cdn.example.org", public),
        ("inner.example.org", &["10.0.0.5"] as &[&str]),
    ];
    for (next, asked, found) in [
        ("/compass.png", 2, true),
        ("https://cdn.example.org/compass.png", 2, true),
        ("//cdn.example.org/compass.png", 2, true),
        // Three of them, and one more.
        ("/left/2", 4, true),
        ("/left/3", 4, false),
        ("/start", 4, false),
        ("http://cdn.example.org/compass.png", 1, false),
        ("https://cdn.example.org:8443/compass.png", 1, false),
        ("https://mira:secret@cdn.example.org/compass.png", 1, false),
        ("https://10.0.0.5/compass.png", 1, false),
        ("https://[::1]/compass.png", 1, false),
        ("https://localhost/compass.png", 1, false),
        ("https://inner.example.org/compass.png", 1, false),
        ("https://127.0.0.1/v1/files/abc", 1, false),
        ("file:///etc/passwd", 1, false),
        ("data:image/png;base64,iVBORw0KGgo=", 1, false),
    ] {
        let (got, seen, _) = elsewhere(at, &names, to(next)).await;
        let want = if found {
            data("image/png", PNG)
        } else {
            Value::Null
        };
        assert_eq!((got, seen.len()), (want, asked), "{next}");
        for r in seen {
            assert!(r.header("referer").is_none() && r.header("cookie").is_none());
        }
    }
    for answer in [Answer::raw(302, ""), Answer::raw(304, "")] {
        let (got, seen, _) = elsewhere(at, &names, move |_| answer.clone()).await;
        assert_eq!((got, seen.len()), (Value::Null, 1));
    }
}

#[tokio::test]
async fn only_a_picture_of_a_fair_size_is_one() {
    let mut fits = PNG.to_vec();
    fits.resize(LARGEST, 0);
    let long = [&fits[..], b"0"].concat();
    // Few bytes, and 4,097 points wide.
    let mut wide = PNG.to_vec();
    wide[16..20].copy_from_slice(&[0, 0, 0x10, 1]);
    let gif = b"GIF89a`\0`\0\0\0\0,\0\0\0\0`\0`\0\0rest";
    let jpeg = b"\xff\xd8\xff\xc0\0\x0b\x08\0`\0`\x01\x01\x11\0\xff\xda\0\x02rest";
    // With another picture behind it, which is no part of the icon.
    let (first, whole) = (
        [&jpeg[..], b"\xff\xe2\0\x06MPF\0\xff\xd9"].concat(),
        [&jpeg[..], b"\xff\xe2\0\x06\0\0\0\0\xff\xd9"].concat(),
    );
    let answers = [
        (Answer::raw(200, jpeg), Some(("image/jpeg", jpeg.to_vec()))),
        (
            Answer::raw(200, [&first[..], jpeg].concat()),
            Some(("image/jpeg", whole)),
        ),
        (Answer::raw(200, gif), Some(("image/gif", gif.to_vec()))),
        (
            Answer::raw(200, fits.clone()).unsized_body(),
            Some(("image/png", fits)),
        ),
        (
            Answer::raw(200, "<!DOCTYPE html><script>1</script>").with("content-type", "image/png"),
            None,
        ),
        (
            Answer::raw(200, b"\0\0\x01\0rest").with("content-type", "image/x-icon"),
            None,
        ),
        // It can take a browser hours to draw.
        (
            Answer::raw(200, "<svg xmlns=\"http://www.w3.org/2000/svg\"/>")
                .with("content-type", "image/svg+xml"),
            None,
        ),
        (Answer::raw(200, wide), None),
        (Answer::raw(200, &PNG[..20]), None),
        (Answer::raw(200, ""), None),
        (Answer::raw(200, long.clone()), None),
        // It doesn't say how long it is.
        (Answer::raw(200, long).unsized_body(), None),
        (Answer::raw(404, PNG), None),
        (Answer::raw(500, PNG), None),
    ];
    for (n, (answer, want)) in answers.into_iter().enumerate() {
        let want = want.map_or(Value::Null, |(kind, bytes)| data(kind, &bytes));
        // From a site, and from the server.
        let site = answer.clone();
        let names: [(&str, &[&str]); 1] = [(SITE, &["93.184.216.34"])];
        let at = "https://icons.example.net/compass.png";
        let (got, ..) = elsewhere(at, &names, move |_| site.clone()).await;
        assert!(got == want, "{n}");
        let server = server(&["/v1/files/abc"], move |_| answer.clone()).await;
        let env = signed_in(&server, "mira");
        listed(&env).await;
        assert!(icon(&env, "a-0").await == want, "{n}");
    }
}

#[tokio::test]
async fn an_icon_is_fetched_once() {
    let path = "/v1/files/abc";
    let server = server(&[path, path, "/v1/files/gone"], |r| match r.path() {
        "/v1/files/abc" => Answer::raw(200, PNG),
        _ => Answer::error(404, "Not found"),
    })
    .await;
    let env = signed_in(&server, "mira");
    listed(&env).await;
    let go = server.hold(path);
    let both = async { tokio::join!(icon(&env, "a-0"), icon(&env, "a-1"), icon(&env, "a-0")) };
    let (got, ()) = tokio::join!(both, async {
        server.hears(path, 0).await;
        go.notify_one();
    });
    let want = data("image/png", PNG);
    assert_eq!(got, (want.clone(), want.clone(), want.clone()));
    assert_eq!(icon(&env, "a-1").await, want);
    assert_eq!(server.heard(path), 1);

    // That there is none is known for a while.
    let gone = "/v1/files/gone";
    for _ in 0..2 {
        assert_eq!(icon(&env, "a-2").await, Value::Null);
    }
    assert_eq!(server.heard(gone), 1);
    tokio::time::pause();
    tokio::time::advance(NONE).await;
    tokio::time::resume();
    assert_eq!(icon(&env, "a-2").await, Value::Null);
    assert_eq!(icon(&env, "a-0").await, want);
    assert_eq!((server.heard(gone), server.heard(path)), (2, 1));
}

/// Which of them a plugin asks for again could be a message to who has the site.
#[tokio::test]
async fn an_author_is_asked_twice_when_nothing_comes() {
    let (own, theirs) = ("/v1/files/gone", "https://icons.example.net/gone.png");
    let server = server(&[own, theirs], |_| Answer::error(404, "Not found")).await;
    let played = Server::start(|_| Answer::raw(404, "")).await;
    let env = signed_in(&server, "mira");
    let sites = &env.opened.sites;
    sites.play(played.origin.rsplit(':').next().unwrap().parse().unwrap());
    sites.lead(SITE, &["93.184.216.34"]);
    listed(&env).await;
    for (minutes, asked) in [(0, 1), (4, 1), (2, 2), (6, 2), (600, 2)] {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(minutes * 60)).await;
        tokio::time::resume();
        assert_eq!(icon(&env, "a-1").await, Value::Null);
        assert_eq!(played.seen().len(), asked, "{minutes}");
        // Read again, it is the same one.
        listed(&env).await;
    }
    // The user's own server is asked again and again.
    for times in 1..4 {
        assert_eq!(icon(&env, "a-0").await, Value::Null);
        assert_eq!(server.heard(own), times);
        tokio::time::pause();
        tokio::time::advance(NONE).await;
        tokio::time::resume();
    }
    // With the account goes what is known.
    env.services.codemie.save(account(&server, "mira")).unwrap();
    listed(&env).await;
    assert_eq!(icon(&env, "a-1").await, Value::Null);
    assert_eq!(played.seen().len(), 3);
}

/// One that asks and goes away leaves the turn to the next.
#[tokio::test]
async fn an_ask_that_ends_early_spoils_nothing() {
    let path = "/v1/files/abc";
    let server = server(&[path], |_| Answer::raw(200, PNG)).await;
    let env = signed_in(&server, "mira");
    listed(&env).await;
    let go = server.hold(path);
    tokio::select! {
        _ = icon(&env, "a-0") => panic!("nothing was answered yet"),
        () = server.hears(path, 0) => {}
    }
    go.notify_one();
    let (got, ()) = tokio::join!(icon(&env, "a-0"), async {
        server.hears(path, 1).await;
        go.notify_one();
    });
    assert_eq!(got, data("image/png", PNG));
}

#[tokio::test]
async fn slow_icons_keep_nobody_else_waiting() {
    let icons: Vec<String> = (0..12).map(|n| format!("/v1/files/{n}")).collect();
    let icons: Vec<&str> = icons.iter().map(String::as_str).collect();
    let go = Arc::new(Notify::new());
    let holds = go.clone();
    let server = server(&icons, move |_| Answer::raw(200, PNG).after(&holds)).await;
    let env = signed_in(&server, "mira");
    listed(&env).await;
    let files = || {
        server
            .seen()
            .iter()
            .filter(|r| r.path().contains("/files"))
            .count()
    };
    let asks = futures_util::future::join_all((0..12).map(|n| {
        let id = format!("a-{n}");
        let env = &env;
        async move { icon(env, &id).await }
    }));
    let (got, ()) = tokio::join!(asks, async {
        server.hears("/v1/files/3", 0).await;
        // More than all other calls may take at once would wait.
        assert_eq!(listed(&env).await.len(), 12);
        assert_eq!(files(), PLACES);
        while files() < 12 {
            go.notify_waiters();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        for _ in 0..200 {
            go.notify_waiters();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    assert!(got.iter().all(|got| *got == data("image/png", PNG)));
    // Nobody waits for ever.
    let stuck = Arc::new(Notify::new());
    let server = self::server(&["/v1/files/abc"], move |_| {
        Answer::raw(200, PNG).after(&stuck)
    })
    .await;
    let env = signed_in(&server, "mira");
    listed(&env).await;
    tokio::time::pause();
    let began = Instant::now();
    assert_eq!(icon(&env, "a-0").await, Value::Null);
    assert!(began.elapsed() >= TIME && began.elapsed() < TIME * 2);
}

#[tokio::test]
async fn icons_belong_to_one_account() {
    let path = "/v1/files/abc";
    let server = server(&[path], |_| Answer::raw(200, PNG)).await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    listed(&env).await;
    let go = server.hold(path);
    let args = json!({"assistant": "a-0"});
    let (got, ()) = tokio::join!(call(&env, "assistants.icon", args.clone()), async {
        server.hears(path, 0).await;
        c.save(account(&server, "noor")).unwrap();
        go.notify_one();
    });
    assert_eq!(got.unwrap_err().code, "cancelled");
    // What the one read is nothing to the other.
    assert_eq!(icon(&env, "a-0").await, Value::Null);
    assert_eq!(server.heard(path), 1);
    assert!(!c.icon(c.generation() - 1, "a-0", Some(&json!(path))));
    assert_eq!(icon(&env, "a-0").await, Value::Null);
    listed(&env).await;
    go.notify_one();
    assert_eq!(icon(&env, "a-0").await, data("image/png", PNG));
    let asked = server.seen();
    let asked = asked.iter().rfind(|r| r.path() == path).unwrap();
    assert_eq!(asked.header("cookie"), Some("_oauth2_proxy=noor"));
    c.sign_out().unwrap();
    assert_eq!(refused(&env, "assistants.icon", args).await, "signed_out");
}

/// A site is asked nothing more for an account that is gone.
#[tokio::test]
async fn one_that_waits_for_its_turn_ends_with_the_account() {
    let icons: Vec<String> = (0..5).map(|n| format!("/v1/files/{n}")).collect();
    let icons: Vec<&str> = icons.iter().map(String::as_str).collect();
    let go = Arc::new(Notify::new());
    let holds = go.clone();
    let server = server(&icons, move |_| Answer::raw(200, PNG).after(&holds)).await;
    let env = signed_in(&server, "mira");
    listed(&env).await;
    let asks = futures_util::future::join_all((0..5).map(|n| {
        let args = json!({ "assistant": format!("a-{n}") });
        call(&env, "assistants.icon", args)
    }));
    let (got, ()) = tokio::join!(asks, async {
        server.hears("/v1/files/3", 0).await;
        env.services.codemie.sign_out().unwrap();
        go.notify_waiters();
    });
    assert!(got
        .into_iter()
        .all(|got| got.unwrap_err().code == "signed_out"));
    assert_eq!(server.heard("/v1/files/4"), 0);
}

#[tokio::test]
async fn an_icon_needs_the_chat_part_and_an_id() {
    let server = server(&["/v1/files/abc"], |_| Answer::raw(200, PNG)).await;
    let env = signed_in(&server, "mira");
    env.plugin(
        "reports",
        json!({"codemie": {"analytics": true, "files": true, "skills": true}}),
        json!([]),
    );
    listed(&env).await;
    let s = &env.services;
    let args = json!({"assistant": "a-0"});
    let no = request(s, "reports", "assistants.icon", args.clone(), true).await;
    assert_eq!(no.unwrap_err().code, "permission");
    // Asking for one can tell something to who has the site.
    let away = request(s, "codemie", "assistants.icon", args, false).await;
    assert_eq!(away.unwrap_err().code, "permission");
    for args in [
        json!({}),
        json!({"assistant": "../user"}),
        json!({"assistant": ""}),
        json!({"assistant": 1}),
        json!({"assistant": "a-0", "url": "https://icons.example.net/"}),
    ] {
        assert_eq!(refused(&env, "assistants.icon", args).await, "bad");
    }
    // One that nobody read.
    let before = server.seen().len();
    assert_eq!(icon(&env, "a-77").await, Value::Null);
    assert_eq!(server.seen().len(), before);
}

#[test]
fn what_is_kept_has_an_end() {
    let place = |n: usize| Place::Here(format!("t-{n}"));
    let mut icons = Icons::default();
    for n in 0..KNOWN + 2 {
        icons.note(&format!("a-{n}"), Some(place(n)));
        // Read again, it is a new one.
        icons.note("a-0", Some(place(0)));
    }
    assert_eq!(icons.places.len(), KNOWN);
    let has = |n: usize| icons.places.contains_key(&format!("a-{n}"));
    assert!(has(0) && !has(1) && !has(2) && has(4) && has(KNOWN + 1));

    let came = |size: usize| {
        let mut bytes = PNG.to_vec();
        bytes.resize(size, 0);
        Came {
            picture: Picture::of("image/png", bytes).map(Arc::new),
            at: Instant::now(),
        }
    };
    for n in 0..4 {
        let _ = icons.cell(&place(n)).set(came(KEPT / 4));
    }
    icons.trim();
    assert_eq!(icons.kept.len(), 4);
    // Wanted again, the first is the last to go.
    icons.cell(&place(0));
    let _ = icons.cell(&place(4)).set(came(KEPT / 4));
    // One that is still on its way takes no room and stays.
    icons.cell(&place(5));
    icons.trim();
    let kept: Vec<_> = icons.kept.iter().map(|one| one.place.clone()).collect();
    assert!(kept == [2, 3, 0, 4, 5].map(place));
    for n in 0..KNOWN + 9 {
        icons.cell(&place(n));
    }
    icons.trim();
    assert_eq!(icons.kept.len(), KNOWN);
}

/// Wherever an answer names an assistant, it says whether there is an icon.
#[tokio::test]
async fn answers_say_whether_there_is_an_icon() {
    let one = "https://icons.example.net/one.png";
    let server = Server::codemie_with(move |r| match r.path() {
        "/v1/assistants/id/a-1" => Answer::json(json!({
            "id": "a-1", "name": "Compass", "icon_url": one,
            "nested_assistants": [
                {"id": "a-2", "name": "Chart", "icon_url": "/v1/files/abc"},
                {"id": "a-3", "name": "Anchor", "icon_url": null},
                {"id": "a-4", "name": "Bell"},
            ],
        })),
        "/v1/skills/s-1" => Answer::json(json!({"id": "s-1", "name": "Tides", "content": "x"})),
        "/v1/skills/s-1/assistants" => Answer::json(json!([
            {"id": "a-5", "name": "Lamp", "icon_url": one}, {"id": "a-6", "name": "Rope", "icon_url": MARK},
        ])),
        "/v1/conversations" => Answer::json(json!([
            {"id": "c-1", "assistant_ids": ["a-7"], "initial_assistant_id": "a-7", "assistant_icon": one},
            // The icon of the one it began with.
            {"id": "c-2", "assistant_ids": ["a-8"], "initial_assistant_id": "a-7", "assistant_icon": one},
            // It says none, and Connect knows better.
            {"id": "c-3", "assistant_ids": ["a-1"], "initial_assistant_id": "a-1", "assistant_icon": null},
        ])),
        "/v1/conversations/c-1" => Answer::json(json!({
            "conversation_id": "c-1", "assistant_ids": ["a-1", "a-9", "a-3"], "history": [],
            "assistant_data": [
                {"assistant_id": "a-9", "assistant_name": "Sail", "assistant_icon": "/v1/files/sail"},
                {"assistant_id": "a-3", "assistant_name": "Anchor", "assistant_icon": ""},
            ],
        })),
        _ => Answer::error(404, "Not found"),
    })
    .await;
    let env = signed_in(&server, "mira");
    env.plugin("codemie", all(), json!([]));
    let of = |list: &Value| -> Vec<(String, bool)> {
        let one = |a: &Value| {
            (
                a["id"].as_str().unwrap().into(),
                a["icon"].as_bool().unwrap(),
            )
        };
        items(list).map(one).collect()
    };
    let is = |want: &[(&str, bool)]| -> Vec<(String, bool)> {
        want.iter()
            .map(|(id, icon)| (id.to_string(), *icon))
            .collect()
    };
    let got = call(&env, "assistants.get", json!({"id": "a-1"}))
        .await
        .unwrap();
    assert_eq!(got["icon"], true);
    assert_eq!(
        of(&got["helpers"]),
        is(&[("a-2", true), ("a-3", false), ("a-4", false)])
    );
    assert!(!got.to_string().contains("one.png"), "{got}");
    let got = call(&env, "skills.get", json!({"id": "s-1"}))
        .await
        .unwrap();
    assert_eq!(of(&got["assistants"]), is(&[("a-5", true), ("a-6", false)]));
    assert!(!got.to_string().contains("one.png"), "{got}");
    let got = call(&env, "chat.list", json!({})).await.unwrap();
    let rows = items(&got["items"])
        .map(|c| c["assistant"].clone())
        .collect();
    assert_eq!(
        of(&rows),
        is(&[("a-7", true), ("a-8", false), ("a-1", true)])
    );
    assert!(!got.to_string().contains("one.png"), "{got}");
    let got = call(&env, "chat.get", json!({"chat": "c-1"}))
        .await
        .unwrap();
    assert_eq!(
        of(&got["assistants"]),
        is(&[("a-1", true), ("a-9", true), ("a-3", false)])
    );
    assert!(!got.to_string().contains("sail"), "{got}");
}

/// A newer reading counts, also when it has none any more.
#[tokio::test]
async fn an_icon_that_was_taken_away_is_gone() {
    let server = server(&["/v1/files/abc"], |_| Answer::raw(200, PNG)).await;
    let env = signed_in(&server, "mira");
    listed(&env).await;
    let c = &env.services.codemie;
    let under = c.generation();
    assert!(c.icon(under, "a-0", None));
    assert!(!c.icon(under, "a-0", Some(&Value::Null)));
    assert_eq!(icon(&env, "a-0").await, Value::Null);
    assert_eq!(server.heard("/v1/files/abc"), 0);
}

/// Not where one is, nor what stood there.
#[tokio::test]
async fn no_address_is_logged() {
    crate::plugins::host::tests::capture_logs();
    let names: [(&str, &[&str]); 1] = [("s3cret-site.example.net", &["93.184.216.34"])];
    let at = "https://s3cret-site.example.net/s3cret-path?s3cret-query";
    let to = "https://s3cret-next.example.net/s3cret-path";
    for answer in [
        Answer::raw(200, "s3cret-page"),
        Answer::raw(404, "s3cret-page"),
        Answer::raw(302, "").with("location", to),
    ] {
        let (got, ..) = elsewhere(at, &names, move |_| answer.clone()).await;
        assert_eq!(got, Value::Null);
    }
    let server = server(&["/v1/files/s3cret-token"], |_| {
        Answer::error(500, "s3cret-words")
    })
    .await;
    let env = signed_in(&server, "mira");
    listed(&env).await;
    assert_eq!(icon(&env, "a-0").await, Value::Null);
    let lines = crate::plugins::host::tests::logged("[codemie]");
    for code in ["bad", "not_found", "offline", "server"] {
        let line = format!("[codemie] an assistant's icon didn't come: {code}");
        assert!(lines.contains(&line), "{code}");
    }
    let is_told = |line: &&String| {
        line.contains("s3cret-site")
            || line.contains("s3cret-next")
            || ["path", "query", "page", "token", "words"]
                .iter()
                .any(|w| line.contains(&format!("s3cret-{w}")))
    };
    assert_eq!(lines.iter().find(is_told), None);
}
