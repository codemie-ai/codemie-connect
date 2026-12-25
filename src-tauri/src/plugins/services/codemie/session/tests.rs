//! The sign-in and the account file, against a server on this computer.
use super::super::testing::{
    account, all, asked, coming_back, is_over, login, navigation, say, signed_in, value, waiting,
    Answer, Server,
};
use super::super::{answer, peek, request, Reply};
use super::*;
use crate::plugins::services::testing::Env;
use base64::Engine;
use reqwest::header::SET_COOKIE;
use serde_json::json;
use tokio::sync::Notify;

fn b64(text: &str) -> String {
    base64::engine::general_purpose::STANDARD.encode(text)
}

#[test]
fn the_login_answer_is_read_with_plus_and_slash() {
    // `>>>` and `???` give `+` and `/`; the length gives `=`.
    let text =
        r#"{"provider":"oidc","cookies":{"_oauth2_proxy":"a>>>?b???>>~|1"},"authorization":""}"#;
    let raw = b64(text);
    assert!(
        raw.contains('+') && raw.contains('/') && raw.ends_with('='),
        "{raw}"
    );
    let encoded = raw
        .replace('+', "%2B")
        .replace('/', "%2f")
        .replace('=', "%3D");
    for query in [
        format!("token={raw}"),
        format!("token={encoded}"),
        format!("a=1&token={raw}&b=2"),
    ] {
        let got = Login::read(&query).unwrap();
        assert_eq!(
            got.cookies["_oauth2_proxy"],
            Secret::new("a>>>?b???>>~|1"),
            "{query}"
        );
        assert_eq!(got.token, None);
    }
    for bad in [
        "",
        "token=",
        "token=%%%",
        "token=bm90IGpzb24=",
        &format!("other={raw}"),
        &format!("token={}", b64("[]")),
        &format!("token={}", b64(r#"{"cookies":{},"authorization":""}"#)),
    ] {
        assert!(Login::read(bad).is_none(), "{bad}");
    }
    let got = |authorization: &str| {
        Login::read(&format!("token={}", login(json!({}), authorization))).and_then(|l| l.token)
    };
    assert_eq!(got("bEaReR  a.b.c"), Some(Secret::new("a.b.c")));
    assert_eq!(got("a.b.c"), Some(Secret::new("a.b.c")));
    for bad in ["", "Bearer ", "Basic abc", "Bearer a\r\nx: y", "Bearer ü"] {
        assert_eq!(got(bad), None, "{bad}");
    }
}

#[test]
fn only_the_expected_cookies_are_kept() {
    let read = |cookies: Value| Login::read(&format!("token={}", login(cookies, "")));
    let got = read(json!({
        "_oauth2_proxy_0": "a=", "_oauth2_proxy_1": "b", "codemie_access_token": "c",
        "session": "x", "codemie_access_token2": "x", "a_oauth2_proxy": "x",
    }))
    .unwrap();
    assert_eq!(
        got.cookies.keys().collect::<Vec<_>>(),
        ["_oauth2_proxy_0", "_oauth2_proxy_1", "codemie_access_token"]
    );
    // One bad cookie spoils the answer: nobody honest sends it.
    for bad in ["a;b", "a\r\nx: y", "a\u{0}", "a b", "ü", ""] {
        assert!(
            read(json!({"_oauth2_proxy": "good", "_oauth2_proxy_1": bad})).is_none(),
            "{bad:?}"
        );
    }
    // A name with other signs isn't the session's. Proxies have some for each sign-in.
    let odd = json!({"_oauth2_proxy;x": "y", "_oauth2_proxy=": "y", "_oauth2_proxyü": 1});
    assert!(read(odd.clone()).is_none());
    let mut all = odd;
    let names = ["", "-1", "_csrf.x"].map(|end| format!("_oauth2_proxy{end}"));
    for name in &names {
        all[name] = json!("good");
    }
    let got = read(all).unwrap();
    assert_eq!(got.cookies.into_keys().collect::<Vec<_>>(), names);
    assert!(read(json!({"_oauth2_proxy": 1})).is_none());
    assert!(read(json!({"session": "x"})).is_none());
}

async fn attempt(server: &Server) -> Attempt {
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let over = Arc::default();
    Attempt::start(client, &server.origin, &over).await.unwrap()
}

/// Nothing came back yet, and nothing ended it.
async fn waits(attempt: &Attempt) -> bool {
    tokio::time::timeout(Duration::from_millis(30), attempt.next())
        .await
        .is_err()
}

#[tokio::test]
async fn the_listener_takes_a_good_answer_only() {
    let server = Server::codemie().await;
    let attempt = attempt(&server).await;
    let port = attempt.port();
    let good = coming_back(port, "mira");
    let path = good.split(' ').nth(1).unwrap().to_string();
    let plain = |lines: &str| format!("GET {path} HTTP/1.1\r\n{lines}\r\n");
    let whole = format!("http://localhost:{port}{path}");
    let refused = [
        ("a wrong path", good.replace("/auth?", "/login?")),
        ("a whole address", navigation(port, &whole, "")),
        ("a longer path", good.replace("/auth?", "/auth/x?")),
        (
            "a foreign host",
            good.replace("localhost", "codemie.example.com"),
        ),
        (
            "another port",
            good.replace(&format!("localhost:{port}"), "localhost:1"),
        ),
        ("no host", plain("")),
        (
            "two hosts",
            plain(&format!(
                "Host: localhost:{port}\r\nHost: a.example.com\r\n"
            )),
        ),
        ("a fetch", good.replace("Mode: navigate", "Mode: no-cors")),
        ("a frame", good.replace("Dest: document", "Dest: iframe")),
        ("a post", good.replacen("GET", "POST", 1)),
        ("no answer", navigation(port, "/auth", "")),
        ("not base64", navigation(port, "/auth?token=%00", "")),
        (
            "300 KB of headers",
            navigation(port, &path, &format!("X-Big: {}\r\n", "a".repeat(300_000))),
        ),
        ("a session the server refuses", coming_back(port, "nobody")),
        ("not HTTP", "\u{16}\u{3}\u{1}\r\n\r\n".to_string()),
        ("cut off", good[..good.len() - 2].to_string()),
    ];
    for (what, text) in refused {
        // The last one never ends its request, so it gets no answer. The others get one, however busy
        // this computer is.
        let long = if what == "cut off" { 500 } else { 10_000 };
        let said = tokio::time::timeout(Duration::from_millis(long), say(port, &text))
            .await
            .unwrap_or_default();
        // Refused or not, no session stays in the browser's address.
        match what {
            "not HTTP" => assert!(said.starts_with("HTTP/1.1 404"), "{what}: {said}"),
            "cut off" => assert_eq!(said, "", "{what}"),
            _ => assert_eq!(leads(&said), Some("/failed"), "{what}: {said}"),
        }
        assert!(!said.contains("mira"), "{what}: {said}");
        assert!(waits(&attempt).await, "{what}");
    }
    let mut idle = Vec::new();
    for _ in 0..PLACES - 2 {
        idle.push(TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    let said = say(port, &good).await;
    assert!(said.starts_with("HTTP/1.1 302 Found\r\n"), "{said}");
    assert_eq!(leads(&said), Some("/done"), "{said}");
    let came = attempt.next().await.unwrap();
    assert_eq!(came.user.name.as_deref(), Some("Mira Holt"));
    assert_eq!(came.origin, server.origin);

    // Without the Sec-Fetch lines, as an older browser sends it, and over 127.0.0.1.
    let old = plain(&format!("host: 127.0.0.1:{port}\r\n"));
    assert_eq!(leads(&say(port, &old).await), Some("/done"));
    attempt.next().await.unwrap();

    // With what other programs on this computer have put into the browser for `localhost`.
    let cookies = b"Cookie: theirs=\xe9".iter().chain(&[b'a'; 100_000]);
    let mut full: Vec<u8> = good[..good.len() - 2].into();
    full.extend(cookies.chain(b"\r\n\r\n"));
    assert_eq!(leads(&say(port, &full).await), Some("/done"));
    attempt.next().await.unwrap();
}

/// Where the browser is sent on to.
fn leads(said: &str) -> Option<&str> {
    let lines = said.strip_prefix("HTTP/1.1 302 Found\r\n")?;
    let mut lines = lines.split("\r\n");
    lines.find_map(|line| line.strip_prefix("Location: "))
}

/// The session is in the address, so none of them may stay there: the browser would show it and
/// keep it.
#[tokio::test]
async fn a_sign_in_that_fails_leaves_no_session_in_the_address() {
    // The server has trouble.
    let server = Server::start(|_| Answer::error(500, "No")).await;
    let started = attempt(&server).await;
    let port = started.port();
    let good = coming_back(port, "mira");
    assert_eq!(leads(&say(port, &good).await), Some("/failed"));
    assert_eq!(server.heard("/v1/user"), 1);
    assert!(waits(&started).await);

    // It never says whose session it is.
    let server = Server::codemie().await;
    let _held = server.hold("/v1/user");
    let started = attempt(&server).await;
    let port = started.port();
    let good = coming_back(port, "mira");
    let (said, ()) = tokio::join!(say(port, &good), async {
        server.hears("/v1/user", 0).await;
        // The clock goes on before anybody waits for a socket again.
        tokio::time::pause();
        tokio::time::advance(USER_TIME).await;
        tokio::time::resume();
    });
    assert_eq!(leads(&said), Some("/failed"));
    assert!(waits(&started).await);

    // As many good ones as Connect keeps wait already.
    let server = Server::codemie().await;
    let started = attempt(&server).await;
    let port = started.port();
    let good = coming_back(port, "mira");
    for n in 0..=WAITING {
        let to = if n < WAITING { "/done" } else { "/failed" };
        assert_eq!(leads(&say(port, &good).await), Some(to), "{n}");
    }

    // What makes a request too long comes along to the next page too.
    let more = format!("X-Big: {}\r\n", "a".repeat(300_000));
    let page = say(port, &navigation(port, "/failed", &more)).await;
    assert!(page.contains("Sign-in didn&#39;t complete"), "{page}");
}

/// Every page is static, has no script and loads nothing. None says that the user is signed in:
/// they have to confirm in Connect who they are.
#[tokio::test]
async fn the_pages_say_what_to_do_next_and_load_nothing() {
    let server = Server::codemie().await;
    let attempt = attempt(&server).await;
    let port = attempt.port();
    let mut pages = Vec::new();
    for target in ["/done", "/failed", "/over", "/"] {
        pages.push(say(port, &navigation(port, target, "")).await);
    }
    let says = [
        (
            "200 OK",
            "success",
            "Almost done",
            "Go back to CodeMie Connect and confirm that this is your account. You can close this tab.",
            Some("One step left in the app"),
        ),
        (
            "200 OK",
            "error",
            "Sign-in didn&#39;t complete",
            "Go back to CodeMie Connect and try again.",
            Some("Nothing was changed in your account"),
        ),
        (
            "200 OK",
            "neutral",
            "This sign-in is over",
            "Go back to CodeMie Connect. If you aren&#39;t signed in there yet, start again.",
            None,
        ),
        (
            "404 Not Found",
            "neutral",
            "Nothing here",
            "You can close this tab.",
            None,
        ),
    ];
    for (page, (status, state, title, message, hint)) in pages.iter().zip(says) {
        let (head, body) = page.split_once("\r\n\r\n").unwrap();
        let lines = [
            &format!("HTTP/1.1 {status}"),
            "Content-Type: text/html; charset=utf-8",
            "Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
            "X-Content-Type-Options: nosniff",
            "Referrer-Policy: no-referrer",
            "Cache-Control: no-store",
            "Connection: close",
            &format!("Content-Length: {}", body.len()),
        ];
        assert_eq!(head.split("\r\n").collect::<Vec<_>>(), lines, "{title}");
        assert!(body.contains(&format!("data-state=\"{state}\"")), "{title}");
        assert!(body.contains(&format!("<h1>{title}</h1>")), "{title}");
        assert!(body.contains(&format!("<p>{message}</p>")), "{title}");
        let hints: Vec<_> = body.split("<div class=\"hint ").skip(1).collect();
        assert_eq!(hints.len(), usize::from(hint.is_some()), "{title}");
        assert!(hint.is_none_or(|hint| hints[0].contains(hint)), "{title}");
        let footer =
            "<footer>Your sign-in stays on this computer, and plugins never see it.</footer>";
        assert!(body.replace('\u{a0}', " ").contains(footer), "{title}");
        assert!(!body.contains("{{"), "{title}");
        // Parts of its own picture aside.
        let body = body.replace("url(#", "");
        for loads in [
            "<script", "nonce", "src=", "href=", "url(", "@import", "http",
        ] {
            assert!(!body.contains(loads), "{title}: {loads}");
        }
    }
}

#[tokio::test]
async fn a_no_to_the_name_keeps_it_waiting() {
    let server = Server::codemie().await;
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    let s = &env.services;
    let (token, port) = waiting(&env, &server).await;
    say(port, &coming_back(port, "noor")).await;
    let wait = json!({"wait": true});
    let (token, facts) = asked(peek(s, "codemie", &token, wait.clone()).await, "identity");
    assert_eq!(facts["name"], "Noor Vale");
    let (token, _) = asked(
        answer(s, "codemie", &token, Value::Null).await,
        "sign_in_wait",
    );
    assert!(!s.paths.codemie_account().exists());
    say(port, &coming_back(port, "mira")).await;
    let (token, facts) = asked(peek(s, "codemie", &token, wait).await, "identity");
    assert_eq!(facts["name"], "Mira Holt");
    assert_eq!(facts["email"], "mira@example.com");
    assert_eq!(facts["server"], json!(server.origin));
    let now = value(answer(s, "codemie", &token, json!(true)).await);
    assert_eq!(now["name"], "Mira Holt");
    // Signed in: nobody can bring another one.
    let before = server.seen().len();
    is_over(port).await;
    assert_eq!(server.seen().len(), before);
}

/// Nobody else on this computer can have the port.
fn is_held(port: u16) -> bool {
    let taken = |at| std::net::TcpListener::bind(at).is_err();
    let v6 = std::net::TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok();
    taken(std::net::SocketAddr::from((Ipv4Addr::LOCALHOST, port)))
        && (!v6 || taken((Ipv6Addr::LOCALHOST, port).into()))
}

/// Nobody listens at this port any more.
async fn gone(port: u16) -> bool {
    for _ in 0..100 {
        if TcpStream::connect(("127.0.0.1", port)).await.is_err() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    false
}

#[tokio::test]
async fn a_taken_ipv6_port_is_not_used() {
    // A port somebody has at ::1 and nobody at 127.0.0.1.
    let Ok(taken) = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).await else {
        return; // no ::1 on this computer
    };
    let port = taken.local_addr().unwrap().port();
    if let Ok(v4) = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
        assert!(pair(v4).await.is_none());
    }
    let (v4, v6) = bind().await.unwrap();
    let at = v4.local_addr().unwrap().port();
    assert_ne!(at, port);
    assert_eq!(v6.unwrap().local_addr().unwrap().port(), at);
}

#[tokio::test]
async fn a_sign_in_ends_when_cancelled_and_after_two_minutes() {
    let server = Server::codemie().await;
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    let s = env.services.clone();
    let (token, port) = waiting(&env, &server).await;
    let waiter = tokio::spawn({
        let (s, token) = (s.clone(), token.clone());
        async move { peek(&s, "codemie", &token, json!({"wait": true})).await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    let e = answer(&s, "codemie", &token, Value::Null)
        .await
        .unwrap_err();
    assert_eq!(e.code, "cancelled");
    assert_eq!(waiter.await.unwrap().unwrap_err().code, "cancelled");
    let before = server.seen().len();
    is_over(port).await;

    let (token, port) = waiting(&env, &server).await;
    tokio::time::pause();
    tokio::time::advance(LIFE - Duration::from_secs(1)).await;
    // Not awaited: a runtime that waits for a socket lets the paused clock run on.
    assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_ok());
    let e = peek(&s, "codemie", &token, json!({"wait": true}))
        .await
        .unwrap_err();
    assert_eq!(e.code, "slow");
    tokio::time::resume();
    is_over(port).await;
    assert_eq!(server.seen().len(), before);
    assert_eq!(s.codemie.generation(), 0);
    // Its dialog went with it.
    asked(
        request(&s, "codemie", "account.signIn", json!({}), true).await,
        "sign_in",
    );
}

/// The page of a login can still be open when its sign-in is over, and the server then sends the
/// session to the port: to somebody else on this computer, if they had it by then.
#[tokio::test]
async fn a_port_is_kept_from_others_for_a_while() {
    let server = Server::codemie().await;
    let over = Arc::default();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let start = async || {
        let attempt = Attempt::start(client.clone(), &server.origin, &over);
        attempt.await.unwrap()
    };
    // Four of them, and the oldest goes for one more. None of them is another's port.
    let mut ports = Vec::new();
    for _ in 0..HELD + 1 {
        let attempt = start().await;
        assert!(!ports.contains(&attempt.port()));
        assert!(ports.iter().all(|port| is_held(*port)));
        ports.push(attempt.port());
    }
    assert!(gone(ports[0]).await);
    for port in &ports[1..] {
        is_over(*port).await;
        assert!(is_held(*port));
    }
    assert!(server.seen().is_empty());

    // The time counts from the start, whenever the sign-in ended.
    let attempt = start().await;
    let (port, door) = (attempt.port(), attempt.door.clone());
    say(port, &coming_back(port, "mira")).await;
    assert_eq!(lock(&door.came).accounts.len(), 1);
    tokio::time::pause();
    tokio::time::advance(LIFE).await;
    drop(attempt);
    // No session stays with it.
    assert!(lock(&door.came).accounts.is_empty());
    tokio::time::advance(HOLD - LIFE - Duration::from_secs(1)).await;
    assert!(is_held(port));
    tokio::time::advance(Duration::from_secs(2)).await;
    tokio::time::resume();
    assert!(gone(port).await);
}

#[tokio::test]
async fn another_account_than_last_time_is_said() {
    let server = Server::codemie().await;
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    let s = &env.services;
    // The first time there is nothing to compare with.
    for (session, other) in [
        ("mira", false),
        ("mira", false),
        ("noor", true),
        ("noor", false),
    ] {
        let (token, port) = waiting(&env, &server).await;
        say(port, &coming_back(port, session)).await;
        let wait = json!({"wait": true});
        let (token, facts) = asked(peek(s, "codemie", &token, wait).await, "identity");
        assert_eq!(facts["other"], json!(other), "{session}");
        value(answer(s, "codemie", &token, json!(true)).await);
        // Signing out in between forgets the account, not that it was this one.
        s.codemie.sign_out().unwrap();
    }
    // What is kept to compare with names nobody.
    let kept = std::fs::read_to_string(s.paths.codemie_state().join("last.json")).unwrap();
    for said in ["Noor", "noor", "u-noor", "example.com"] {
        assert!(!kept.contains(said), "{kept}");
    }
    // The next sign-in starts from that address.
    let (_, facts) = asked(
        request(s, "codemie", "account.signIn", json!({}), true).await,
        "sign_in",
    );
    assert_eq!(facts["address"], json!(server.origin));
}

#[tokio::test]
async fn the_account_file_is_private_and_atomic() {
    let server = Server::codemie().await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let file = env.services.paths.codemie_account();
    assert_eq!(
        file,
        env.dir
            .path()
            .join("private/credentials/codemie/account.json")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| p.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
    }
    c.save(account(&server, "noor")).unwrap();
    // Replaced, with nothing half-written beside it.
    assert_eq!(
        std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
        1
    );
    assert!(std::fs::read_to_string(&file).unwrap().contains("noor"));
    // Another run of Connect reads it back.
    assert_eq!(stored(&file).unwrap(), account(&server, "noor"));

    // Nothing is written or read through a link.
    #[cfg(unix)]
    {
        let elsewhere = env.dir.path().join("elsewhere.json");
        std::fs::rename(&file, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        let before = std::fs::read(&elsewhere).unwrap();
        assert!(stored(&file).is_none());
        assert_eq!(c.save(account(&server, "mira")).unwrap_err().code, "server");
        assert_eq!(std::fs::read(&elsewhere).unwrap(), before);
        std::fs::remove_file(&file).unwrap();
    }
    // A file that isn't an account, or names a server Connect wouldn't sign in to.
    for text in [
        "{}".to_string(),
        "not json".to_string(),
        json!({"origin": "http://codemie.example.com", "cookies": {"_oauth2_proxy": "a"}, "user": {"id": "u"}})
            .to_string(),
    ] {
        std::fs::write(&file, &text).unwrap();
        assert!(stored(&file).is_none(), "{text}");
    }
}

#[test]
fn a_deleted_cookie_does_not_replace_a_good_one() {
    let user = json!({"user_id": "u-mira"});
    let origin = "https://codemie.example.com";
    let account = Account::sample(origin, &[("_oauth2_proxy", "good")], None, &user);
    let after = |line: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(SET_COOKIE, HeaderValue::from_str(line).unwrap());
        account
            .renewed(&headers)
            .map(|a| a.cookies["_oauth2_proxy"].0.clone())
    };
    for line in [
        "_oauth2_proxy=; Path=/",
        "_oauth2_proxy=\"\"; Path=/",
        "_oauth2_proxy=\"\"; Max-Age=0",
        "_oauth2_proxy=x; Path=/; Max-Age=0",
        "_oauth2_proxy=x; max-age=-1",
        "_oauth2_proxy=x; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Path=/",
        "_oauth2_proxy=x; expires=Thu, 01-Jan-1970 00:00:10 GMT",
        "_oauth2_proxy=x; Expires=Fri, 01 Jan 2100 00:00:00 GMT; Max-Age=0",
    ] {
        assert_eq!(after(line), None, "{line}");
    }
    for line in [
        "_oauth2_proxy=x",
        "_oauth2_proxy=x; Max-Age=3600; HttpOnly",
        "_oauth2_proxy=x; Expires=Fri, 01 Jan 2100 00:00:00 GMT",
        // `Max-Age` wins, as in a browser.
        "_oauth2_proxy=x; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Max-Age=60",
        "_oauth2_proxy=x; Expires=soon; Max-Age=later",
    ] {
        assert_eq!(after(line).as_deref(), Some("x"), "{line}");
    }
}

/// A proxy cuts a long session into numbered cookies, and the next one into as many as it needs.
#[test]
fn a_session_is_renewed_in_another_number_of_cookies() {
    let user = json!({"user_id": "u-mira"});
    let after = |had: &[(&str, &str)], lines: &[String]| {
        let mut headers = HeaderMap::new();
        for line in lines {
            headers.append(SET_COOKIE, HeaderValue::from_str(line).unwrap());
        }
        let account = Account::sample("https://codemie.example.com", had, None, &user);
        let now = account.renewed(&headers)?.cookies;
        let now = now
            .iter()
            .map(|(name, value)| format!("{name}={}", value.0));
        Some(now.collect::<Vec<_>>().join(" "))
    };
    let one = [("_oauth2_proxy", "a"), ("codemie_access_token", "t")];
    let two = [
        ("_oauth2_proxy_0", "a"),
        ("_oauth2_proxy_1", "b"),
        ("codemie_access_token", "t"),
    ];
    for (what, had, lines, now) in [
        (
            "longer",
            &two[..],
            "_oauth2_proxy_0=c; Path=/|_oauth2_proxy_1=d|_oauth2_proxy_2=e",
            "_oauth2_proxy_0=c _oauth2_proxy_1=d _oauth2_proxy_2=e codemie_access_token=t",
        ),
        (
            "shorter",
            &two,
            "_oauth2_proxy_0=c",
            "_oauth2_proxy_0=c codemie_access_token=t",
        ),
        (
            "shorter, and the rest is deleted",
            &two,
            "_oauth2_proxy_1=x; Max-Age=0|_oauth2_proxy_0=c",
            "_oauth2_proxy_0=c codemie_access_token=t",
        ),
        (
            "in one again",
            &two,
            "_oauth2_proxy=c|_oauth2_proxy_0=; Path=/|_oauth2_proxy_1=x; Max-Age=0",
            "_oauth2_proxy=c codemie_access_token=t",
        ),
        (
            "too long for one",
            &one,
            "_oauth2_proxy_0=c|_oauth2_proxy_1=d",
            "_oauth2_proxy_0=c _oauth2_proxy_1=d codemie_access_token=t",
        ),
        (
            "said twice",
            &one,
            "_oauth2_proxy=x|_oauth2_proxy=c",
            "_oauth2_proxy=c codemie_access_token=t",
        ),
        (
            "another cookie",
            &one,
            "codemie_access_token=u",
            "_oauth2_proxy=a codemie_access_token=u",
        ),
        ("deleted", &two, "_oauth2_proxy_0=; Max-Age=0|_oauth2_proxy_1=; Max-Age=0", ""),
        ("deleted in part", &two, "_oauth2_proxy_1=; Max-Age=0", ""),
        ("one part can't be sent", &two, "_oauth2_proxy_0=c|_oauth2_proxy_1=d e", ""),
        (
            "others",
            &two,
            "other=x|_oauth2_proxy_csrf=x|_oauth2_proxy_=x|_oauth2_proxy_1a=x|_oauth2=x|oauth2_proxy_0=x",
            "",
        ),
    ] {
        let lines: Vec<String> = lines.split('|').map(String::from).collect();
        let now = Some(now.to_string()).filter(|now| !now.is_empty());
        assert_eq!(after(had, &lines), now, "{what}");
    }
    // No more, and no longer, than a sign-in can bring.
    let parts =
        |n: usize| -> Vec<String> { (0..n).map(|n| format!("_oauth2_proxy_{n}=c")).collect() };
    assert!(after(&one, &parts(cookies::MOST - 1)).is_some());
    assert_eq!(after(&one, &parts(cookies::MOST)), None);
    let long = |n: usize| vec![format!("_oauth2_proxy={}", "c".repeat(n))];
    assert!(after(&one, &long(cookies::SIZE - 100)).is_some());
    assert_eq!(after(&one, &long(cookies::SIZE)), None);
    let many: serde_json::Map<_, _> = (0..=cookies::MOST)
        .map(|n| (format!("_oauth2_proxy_{n}"), json!("c")))
        .collect();
    assert!(Login::read(&format!("token={}", login(Value::Object(many), ""))).is_none());
}

/// A proxy renews the session when a request comes, and says so with the answer, which can be
/// minutes later.
#[tokio::test]
async fn an_older_sign_in_does_not_replace_a_newer_one() {
    use super::super::api::Call;
    let server = Server::codemie_with(|r| {
        let cookie = match r.path() {
            "/v1/late" => "_oauth2_proxy=older; Path=/",
            "/v1/soon" => "_oauth2_proxy=newer; Path=/",
            "/v1/same" => "_oauth2_proxy=mira; Path=/",
            _ => "_oauth2_proxy=; Max-Age=0",
        };
        Answer::json(json!("ok")).with("set-cookie", cookie)
    })
    .await;
    let env = signed_in(&server, "mira");
    let s = env.services.clone();
    let file = s.paths.codemie_account();
    let go = server.hold("/v1/late");
    let get = |path: &'static str| {
        let s = s.clone();
        async move {
            s.codemie
                .json(Call::new(reqwest::Method::GET, &["v1", path]))
                .await
        }
    };
    let late = async |meanwhile: &[&'static str], is_gone: bool| {
        s.codemie.save(account(&server, "mira")).unwrap();
        let before = server.heard("/v1/late");
        let (late, ()) = tokio::join!(get("late"), async {
            server.hears("/v1/late", before).await;
            for path in meanwhile {
                get(path).await.unwrap();
            }
            if is_gone {
                std::fs::remove_file(&file).unwrap();
            }
            go.notify_one();
        });
        late
    };
    for (meanwhile, now) in [
        (vec!["soon"], "newer"),
        // A session can be renewed only once, say, and then the late answer alone has the new one.
        (vec![], "older"),
        (vec!["same", "other"], "older"),
    ] {
        assert_eq!(late(&meanwhile, false).await.unwrap(), json!("ok"));
        let only = BTreeMap::from([("_oauth2_proxy".to_string(), Secret::new(now))]);
        assert!(stored(&file).unwrap().cookies == only, "{meanwhile:?}");
        let session = s.codemie.session().unwrap();
        assert!(session.account.cookies == only, "{meanwhile:?}");
    }
    // One that comes when the file was taken away signs out, whatever cookies it has.
    let late = late(&["soon"], true).await;
    assert_eq!(late.unwrap_err().code, "signed_out");
    assert!(!file.exists() && s.codemie.session().is_err());
}

#[tokio::test]
async fn a_late_cookie_does_not_bring_back_an_account() {
    let go = Arc::new(Notify::new());
    let held = go.clone();
    let server = Server::codemie_with(move |r| {
        let renewed = Answer::json(json!("ok"))
            .with("set-cookie", "_oauth2_proxy=mira2; Path=/; HttpOnly")
            .with("set-cookie", "_oauth2_proxy_csrf=x; Path=/")
            .with("set-cookie", "other=x");
        if r.path() == "/v1/late" {
            renewed.after(&held)
        } else {
            renewed
        }
    })
    .await;
    let env = signed_in(&server, "mira");
    let s = env.services.clone();
    let file = s.paths.codemie_account();
    let call = |s: &Arc<crate::plugins::services::Services>, path: &'static str| {
        let s = s.clone();
        tokio::spawn(async move {
            let call = super::super::api::Call::new(reqwest::Method::GET, &["v1", path]);
            s.codemie.json(call).await
        })
    };
    let cookie = |file: &std::path::Path| stored(file).unwrap().cookies;
    let only = |value: &str| BTreeMap::from([("_oauth2_proxy".to_string(), Secret::new(value))]);

    // In time: the renewed value replaces the old one, and no other cookie joins it.
    call(&s, "now").await.unwrap().unwrap();
    assert_eq!(cookie(&file), only("mira2"));

    // After a sign-out, and after another account signed in.
    for then in [None, Some("noor")] {
        s.codemie.save(account(&server, "mira")).unwrap();
        let before = server.seen().len();
        let late = call(&s, "late");
        while !server.seen()[before..]
            .iter()
            .any(|r| r.path() == "/v1/late")
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        match then {
            None => s.codemie.sign_out().unwrap(),
            Some(session) => s.codemie.save(account(&server, session)).unwrap(),
        }
        go.notify_one();
        let e = late.await.unwrap().unwrap_err();
        match then {
            None => {
                assert_eq!(e.code, "signed_out");
                assert!(!file.exists());
                assert!(s.codemie.session().is_err());
            }
            Some(session) => {
                assert_eq!(e.code, "cancelled");
                assert_eq!(cookie(&file), only(session));
            }
        }
    }

    // The file was taken away under it (its last plugin was removed): it isn't written again.
    s.codemie.save(account(&server, "mira")).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert_eq!(
        call(&s, "now").await.unwrap().unwrap_err().code,
        "signed_out"
    );
    assert!(!file.exists());
    assert!(s.codemie.session().is_err());
    assert!(matches!(
        request(&s, "codemie", "account.get", Value::Null, false).await,
        Ok(Reply::Value(v)) if v["state"] == "out"
    ));
}
