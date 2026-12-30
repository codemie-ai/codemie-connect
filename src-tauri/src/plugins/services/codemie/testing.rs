//! For the CodeMie tests: a small server on this computer that knows some invented people, the
//! browser's side of a sign-in, and an account that is already signed in. Nothing here reaches
//! the network.
use super::session::Account;
use super::*;
use crate::plugins::services::lock;
use crate::plugins::services::testing::Env;
use base64::Engine;
use std::collections::{BTreeMap, BTreeSet};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Notify};

/// A request the server heard.
#[derive(Clone, Debug)]
pub(crate) struct Seen {
    pub method: String,
    /// The path with its query, as it arrived.
    pub target: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Seen {
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or("")
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// The query, decoded, in its order.
    pub fn query(&self) -> Vec<(String, String)> {
        let query = self.target.split_once('?').map_or("", |(_, q)| q);
        url::form_urlencoded::parse(query.as_bytes())
            .into_owned()
            .collect()
    }

    /// The query's first `name`.
    pub fn asked(&self, name: &str) -> Option<String> {
        let mut all = self.query().into_iter();
        all.find(|(k, _)| k == name).map(|(_, v)| v)
    }

    /// The JSON object in the query's `filters`.
    pub fn filters(&self) -> Value {
        serde_json::from_str(&self.asked("filters").expect("filters are always sent")).unwrap()
    }
}

/// What the server answers.
#[derive(Clone)]
pub(crate) struct Answer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    sized: bool,
    after: Option<Arc<Notify>>,
    /// What follows the body, as the test sends it.
    more: Option<Pieces>,
}

type Pieces = Arc<Mutex<Option<mpsc::UnboundedReceiver<Vec<u8>>>>>;

/// The rest of a streamed answer: what is said arrives at once, and when this is dropped the
/// connection closes.
pub(crate) struct Feed(mpsc::UnboundedSender<Vec<u8>>);

impl Feed {
    pub fn say(&self, bytes: impl Into<Vec<u8>>) {
        let _ = self.0.send(bytes.into());
    }

    /// JSON objects back to back, as the server writes them.
    pub fn chunks(&self, chunks: &[Value]) {
        self.say(chunks.iter().map(Value::to_string).collect::<String>());
    }

    /// Whether the client still listens, as far as the last piece showed.
    pub fn is_heard(&self) -> bool {
        !self.0.is_closed()
    }
}

impl Answer {
    pub fn raw(status: u16, body: impl Into<Vec<u8>>) -> Answer {
        Answer {
            status,
            headers: Vec::new(),
            body: body.into(),
            sized: true,
            after: None,
            more: None,
        }
    }

    /// An answer that comes piece by piece. For one request: a second one gets nothing more.
    pub fn streamed() -> (Answer, Feed) {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut answer = Answer::raw(200, "").with("content-type", "application/x-ndjson");
        answer.sized = false;
        answer.more = Some(Arc::new(Mutex::new(Some(rx))));
        (answer, Feed(tx))
    }

    /// The same with all its pieces at hand.
    pub fn pieces(pieces: impl IntoIterator<Item = Vec<u8>>) -> Answer {
        let (answer, feed) = Answer::streamed();
        pieces.into_iter().for_each(|piece| feed.say(piece));
        answer
    }

    pub fn json(value: Value) -> Answer {
        Answer::refused(200, value)
    }

    pub fn refused(status: u16, value: Value) -> Answer {
        Answer::raw(status, value.to_string()).with("content-type", "application/json")
    }

    /// The backend's way of saying no.
    pub fn error(status: u16, message: &str) -> Answer {
        Answer::refused(status, json!({"error": {"message": message}}))
    }

    pub fn with(mut self, name: &str, value: &str) -> Answer {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Its length isn't said: the body ends when the connection closes.
    pub fn unsized_body(mut self) -> Answer {
        self.sized = false;
        self
    }

    /// Answers only once `go` is told.
    pub fn after(mut self, go: &Arc<Notify>) -> Answer {
        self.after = Some(go.clone());
        self
    }
}

/// The path whose answers wait, each for a `notify_one` of its own.
type Holds = Arc<Mutex<Option<(String, Arc<Notify>)>>>;

/// A server on this computer, one request per connection.
pub(crate) struct Server {
    pub origin: String,
    seen: Arc<Mutex<Vec<Seen>>>,
    held: Holds,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Server {
    pub async fn start(answer: impl Fn(&Seen) -> Answer + Send + Sync + 'static) -> Server {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let origin = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let heard = seen.clone();
        let held = Holds::default();
        let holds = held.clone();
        let answer = Arc::new(answer);
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let (answer, heard, holds) = (answer.clone(), heard.clone(), holds.clone());
                tokio::spawn(async move {
                    let Some(request) = read_request(&mut stream).await else {
                        return;
                    };
                    // Noted first, so that one nobody expects is seen too.
                    lock(&heard).push(request.clone());
                    let mut a = answer(&request);
                    if request.path() == "/v1/llm_models" && a.status == 404 {
                        a = Answer::json(models());
                    }
                    if let Some((path, go)) = &*lock(&holds) {
                        if path == request.path() {
                            a = a.after(go);
                        }
                    }
                    if let Some(go) = &a.after {
                        go.notified().await;
                    }
                    let mut head = format!("HTTP/1.1 {} Said\r\nconnection: close\r\n", a.status);
                    for (name, value) in &a.headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    if a.sized {
                        head.push_str(&format!("content-length: {}\r\n", a.body.len()));
                    }
                    head.push_str("\r\n");
                    let _ = stream.write_all(head.as_bytes()).await;
                    let _ = stream.write_all(&a.body).await;
                    let more = a.more.and_then(|more| lock(&more).take());
                    if let Some(mut more) = more {
                        while let Some(piece) = more.recv().await {
                            if stream.write_all(&piece).await.is_err() {
                                break;
                            }
                            let _ = stream.flush().await;
                        }
                    }
                    let _ = stream.shutdown().await;
                });
            }
        });
        Server {
            origin,
            seen,
            held,
            task,
        }
    }

    /// A CodeMie server where the sessions `mira`, `noor`, `vera` (an administrator) and `otto` (an
    /// auditor) are good, as a cookie or a token;
    /// `more` answers what isn't `/v1/user` or `/v1/config`.
    pub async fn codemie_with(more: impl Fn(&Seen) -> Answer + Send + Sync + 'static) -> Server {
        let config = json!([
            {"id": "features:tool_permissions", "settings": {"enabled": true}},
            {"id": "features:favorites", "settings": {"enabled": true}},
            {"id": "features:userManagement", "settings": {"enabled": true}},
            {"id": "features:headroom", "settings": {"enabled": false}},
            {"id": "idpProvider", "settings": {"enabled": true, "value": "local"}},
        ]);
        Server::with_config(config, more).await
    }

    /// The same with another `/v1/config`.
    pub async fn with_config(
        config: Value,
        more: impl Fn(&Seen) -> Answer + Send + Sync + 'static,
    ) -> Server {
        Server::start(move |r| {
            if r.path() == "/v1/config" {
                return Answer::json(config.clone());
            }
            let who = r
                .header("cookie")
                .and_then(|c| c.strip_prefix("_oauth2_proxy="))
                .or_else(|| {
                    r.header("authorization")
                        .and_then(|a| a.strip_prefix("Bearer "))
                })
                .unwrap_or("");
            match (person(who), r.path()) {
                (None, _) => Answer::error(401, "Who is this?"),
                (Some(user), "/v1/user") => Answer::json(user),
                (Some(_), _) => more(r),
            }
        })
        .await
    }

    pub async fn codemie() -> Server {
        Server::codemie_with(|_| Answer::error(404, "Not found")).await
    }

    /// The address of a server nobody runs any more.
    pub async fn gone() -> String {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port())
    }

    pub fn seen(&self) -> Vec<Seen> {
        lock(&self.seen).clone()
    }

    /// From now on, each answer to `path` waits for a `notify_one` of its own.
    pub fn hold(&self, path: &str) -> Arc<Notify> {
        let go = Arc::new(Notify::new());
        *lock(&self.held) = Some((path.into(), go.clone()));
        go
    }

    /// Waits until the server heard one more request to `path` than `before`.
    pub async fn hears(&self, path: &str, before: usize) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while self.heard(path) <= before {
            assert!(std::time::Instant::now() < until, "nobody asked {path}");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    pub fn heard(&self, path: &str) -> usize {
        self.seen().iter().filter(|r| r.path() == path).count()
    }
}

async fn read_request(stream: &mut TcpStream) -> Option<Seen> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let end = loop {
        let n = stream.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break end;
        }
    };
    let head = String::from_utf8(buf[..end].to_vec()).ok()?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.to_string(), v.trim().to_string()))
        .collect();
    let mut seen = Seen {
        method,
        target,
        headers,
        body: buf[end + 4..].to_vec(),
    };
    let length: usize = seen
        .header("content-length")
        .and_then(|n| n.parse().ok())
        .unwrap_or(0);
    while seen.body.len() < length {
        let n = stream.read(&mut chunk).await.ok().filter(|n| *n > 0)?;
        seen.body.extend_from_slice(&chunk[..n]);
    }
    Some(seen)
}

/// `/v1/user` of the invented people.
fn person(session: &str) -> Option<Value> {
    let (id, name) = match session {
        "mira" => ("u-mira", "Mira Holt"),
        "noor" => ("u-noor", "Noor Vale"),
        "vera" => ("u-vera", "Vera Lind"),
        "otto" => ("u-otto", "Otto Berg"),
        _ => return None,
    };
    Some(json!({
        "user_id": id, "name": name, "username": format!("{session}.h"),
        "email": format!("{session}@example.com"), "picture": "",
        "projects": [
            {"name": "harbor", "display_name": "Harbor", "is_project_admin": session == "noor", "is_default": true},
            {"name": "lighthouse", "display_name": null, "is_project_admin": false},
        ],
        "is_admin": session == "vera", "is_maintainer": false, "is_auditor": session == "otto",
    }))
}

/// The models of a server whose test says nothing about them. Tools can wait on both.
fn models() -> Value {
    json!([
        {"base_name": "model-large", "label": "Model Large", "enabled": true, "default": true},
        {"base_name": "m-1", "label": "Model One", "enabled": true},
    ])
}

/// What the server puts into the browser's address for these cookies and this `authorization`.
pub(crate) fn login(cookies: Value, authorization: &str) -> String {
    let answer = json!({"provider": "oidc", "cookies": cookies, "authorization": authorization});
    base64::engine::general_purpose::STANDARD.encode(answer.to_string())
}

/// The browser coming back with `session`, as its request looks on the wire.
pub(crate) fn coming_back(port: u16, session: &str) -> String {
    let token = login(json!({"_oauth2_proxy": session}), "");
    navigation(port, &format!("/auth?token={token}"), "")
}

/// A page a browser opens at this port; `more` is further header lines, each with its `\r\n`.
pub(crate) fn navigation(port: u16, target: &str, more: &str) -> String {
    format!(
        "GET {target} HTTP/1.1\r\nHost: localhost:{port}\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-Dest: document\r\n{more}\r\n"
    )
}

/// Sends these bytes to a port of this computer and reads the whole answer (empty when the
/// connection just ends).
pub(crate) async fn say(port: u16, text: impl AsRef<[u8]>) -> String {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let _ = stream.write_all(text.as_ref()).await;
    let mut out = Vec::new();
    let _ = stream.read_to_end(&mut out).await;
    String::from_utf8_lossy(&out).into_owned()
}

/// An account of this server that signed in with the cookie `session`.
pub(super) fn account(server: &Server, session: &str) -> Account {
    let user = person(session).unwrap_or(json!({"user_id": session, "name": session}));
    Account::sample(&server.origin, &[("_oauth2_proxy", session)], None, &user)
}

/// Every part of the grant.
pub(crate) fn all() -> Value {
    json!({"codemie": {"chat": true, "files": true, "skills": true, "analytics": true}})
}

/// A services environment with the plugin `codemie` loaded and `session` signed in at `server`.
pub(crate) fn signed_in(server: &Server, session: &str) -> Env {
    let env = Env::new();
    env.plugin("codemie", all(), json!([]));
    env.services.codemie.save(account(server, session)).unwrap();
    env
}

/// What stands in a contract fixture for the address of the test's own server.
pub(crate) const SERVER: &str = "https://codemie.example.com";

/// Stands in every field of the canned answers that a plugin must not get.
pub(crate) const MARK: &str = "m4rker";

/// What plugin `codemie` hears when it calls `op` from its page on screen.
pub(crate) async fn call(env: &Env, op: &str, args: Value) -> Result<Value, Fail> {
    match request(&env.services, "codemie", op, args, true).await? {
        Reply::Value(v) => Ok(v),
        Reply::Confirm { kind, .. } => panic!("asked {kind} instead of answering"),
    }
}

/// The code `op` fails with.
pub(crate) async fn refused(env: &Env, op: &str, args: Value) -> &'static str {
    match call(env, op, args.clone()).await {
        Ok(v) => panic!("{op} {args} answered {v}"),
        Err(f) => f.code,
    }
}

/// The value of a reply; anything else fails the test.
pub(crate) fn value(reply: Result<Reply, Fail>) -> Value {
    match reply.unwrap() {
        Reply::Value(v) => v,
        Reply::Confirm { kind, .. } => panic!("asked {kind} instead of answering"),
    }
}

/// What is right inside the first object of this JavaScript, by name, and the lists it takes in.
fn names_in(object: &str) -> (BTreeMap<String, String>, Vec<String>) {
    let (mut names, mut others) = (BTreeMap::new(), Vec::new());
    let (mut depth, mut part, mut quoted) = (0, String::new(), false);
    for c in object.chars() {
        match c {
            '\'' => quoted = !quoted,
            _ if quoted => {}
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            _ => {}
        }
        if quoted || depth > 1 || (depth == 1 && c != ',') {
            part.push(c);
            continue;
        }
        let said = std::mem::take(&mut part);
        let said = said.trim_start_matches('{').trim();
        if let Some(other) = said.strip_prefix("...") {
            others.push(other.into());
        } else if let Some((name, check)) = said.split_once(':') {
            names.insert(name.trim().into(), check.trim().into());
        }
        if depth == 0 {
            break;
        }
    }
    (names, others)
}

/// The window's list of what each dialog needs.
fn list_of_the_window() -> String {
    let file = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ui/plugins/codemie-facts.js"
    );
    std::fs::read_to_string(file).expect("the window's list of facts")
}

/// The kinds of dialogs the window can show.
pub(crate) fn wanted_kinds() -> BTreeSet<String> {
    let text = list_of_the_window();
    let begins = "\nconst FACTS = ";
    let at = text.find(begins).expect("the kinds") + begins.len();
    names_in(&text[at..]).0.into_keys().collect()
}

/// The facts the window wants for a dialog, and how it checks each: with one missing or a word it
/// doesn't know, it shows no dialog at all.
fn wanted_by_the_window(kind: &str) -> BTreeMap<String, String> {
    let text = list_of_the_window();
    let object = |begins: &str| {
        let at = text.find(begins).unwrap_or_else(|| panic!("{begins}"));
        names_in(&text[at + begins.len()..])
    };
    let (mut names, others) = object(&format!("\n  {kind}: "));
    for other in others {
        names.extend(object(&format!("\nconst {other} = ")).0);
    }
    names
}

/// The token and facts of a reply that asks `kind`, which are the ones the window knows.
pub(crate) fn asked(reply: Result<Reply, Fail>, kind: &str) -> (String, Value) {
    match reply.unwrap() {
        Reply::Confirm {
            token,
            kind: k,
            facts,
        } => {
            assert_eq!(k, kind);
            let wanted = wanted_by_the_window(kind);
            let names: BTreeSet<_> = facts.as_object().unwrap().keys().collect();
            assert_eq!(names, wanted.keys().collect(), "{kind} in the window");
            for (name, check) in &wanted {
                let Some(words) = check.strip_prefix("word(") else {
                    continue;
                };
                let mut words = words.split('\'').skip(1).step_by(2);
                let fact = facts[name].as_str();
                assert!(words.any(|w| Some(w) == fact), "{kind}.{name}: {fact:?}");
            }
            (token, facts)
        }
        Reply::Value(v) => panic!("answered {v} instead of asking {kind}"),
    }
}

/// Takes a sign-in of plugin `codemie` to its waiting dialog: that dialog's token, and the port
/// the browser was sent to come back to.
pub(crate) async fn waiting(env: &Env, server: &Server) -> (String, u16) {
    let s = &env.services;
    let (token, _) = asked(
        request(s, "codemie", "account.signIn", json!({}), true).await,
        "sign_in",
    );
    let (token, _) = asked(
        answer(s, "codemie", &token, json!({"address": server.origin})).await,
        "sign_in_wait",
    );
    (token, env.opened.port())
}

/// A session that is brought to this port is thrown away, and the browser hears why.
pub(crate) async fn is_over(port: u16) {
    let said = say(port, &coming_back(port, "vera")).await;
    assert!(said.contains("\r\nLocation: /over\r\n"), "{said}");
    let page = say(port, &navigation(port, "/over", "")).await;
    assert!(page.contains("This sign-in is over"), "{page}");
    assert!(page.contains("start again"), "{page}");
    assert!(!page.contains("token"), "{page}");
}

/// A file's token as the server makes it: base64 of its type, its owner and its name, each behind
/// its length.
pub(crate) fn token(kind: &str, name: &str) -> String {
    let part = |text: &str| format!("{}~{text}", text.chars().count());
    let whole = [part(kind), part("u-mira"), part(name)].concat();
    base64::engine::general_purpose::STANDARD.encode(whole)
}

/// Whether the system knows this file as one from the internet.
#[cfg(target_os = "macos")]
pub(crate) fn is_marked(file: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(file.as_os_str().as_bytes()).unwrap();
    let mut value = [0u8; 256];
    let name = c"com.apple.quarantine";
    let options = libc::XATTR_NOFOLLOW;
    // SAFETY: both strings end with a zero, and `value` is as long as the call is told.
    let n = unsafe {
        let into = value.as_mut_ptr().cast();
        libc::getxattr(path.as_ptr(), name.as_ptr(), into, value.len(), 0, options)
    };
    // The first field says how it came: 1 is a download.
    let said = std::str::from_utf8(&value[..n.max(0) as usize]).unwrap();
    let flags = said.split(';').next().unwrap();
    u32::from_str_radix(flags, 16).is_ok_and(|flags| flags & 1 == 1)
}

#[cfg(windows)]
pub(crate) fn is_marked(file: &Path) -> bool {
    let mut stream = file.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    std::fs::read_to_string(stream).is_ok_and(|said| said.contains("ZoneId=3"))
}
