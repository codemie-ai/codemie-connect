//! Requests to the CodeMie server Connect is signed in to. The one place that puts an address
//! together and attaches the sign-in, so that:
//!
//! - a request goes to the signed-in origin, whatever its parts hold, and no redirect is
//!   followed;
//! - it carries the cookies or the token, never both;
//! - a failure is one of the service's codes with Connect's own words: never the server's text,
//!   the address (a file's token holds its owner's id) or the credential.
use super::session::{Account, Session};
use super::{files, Codemie};
use crate::commands::codemie_server::{api_base, is_loopback};
use crate::plugins::host::{ErrorCode, HostError};
use crate::workspace::models::WorkspaceError;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use reqwest::{Client, ClientBuilder, Method, Response, StatusCode};
use serde_json::Value;
use std::time::Duration;
use url::Url;

/// The most of a refusal's body that is read, to tell one refusal from another.
const REFUSAL_LIMIT: usize = 64 * 1024;
const CONNECT_TIME: Duration = Duration::from_secs(15);
/// A longer JSON answer is read by a thread that may take its time.
pub(super) const LONG: usize = 256 * 1024;

/// Why a call failed. `code` is one of `signed_out`, `expired`, `offline`, `permission`,
/// `not_found`, `unavailable`, `slow`, `limit`, `busy`, `cancelled`, `bad`, `server`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fail {
    pub code: &'static str,
    /// For the user: Connect's own words.
    pub message: String,
    /// The server refused the request itself: that says nothing of what is there.
    pub refused: bool,
}

impl Fail {
    pub fn new(code: &'static str, message: impl Into<String>) -> Fail {
        Fail {
            code,
            message: message.into(),
            refused: false,
        }
    }

    /// The code with its usual words.
    pub fn of(code: &'static str) -> Fail {
        Fail::new(
            code,
            match code {
                "signed_out" => "Sign in to CodeMie first",
                "expired" => "Your CodeMie sign-in has ended. Sign in again",
                "offline" => "Connect can't reach your CodeMie server",
                "permission" => "Your CodeMie account isn't allowed to do this",
                "not_found" => "CodeMie doesn't have this, or has it no more",
                "unavailable" => "This is turned off on your CodeMie server",
                "slow" => "CodeMie took too long to answer",
                "limit" => "This is more than Connect or CodeMie takes at once",
                "busy" => "CodeMie is still busy with this",
                "cancelled" => "Cancelled",
                "bad" => "CodeMie can't read this request",
                _ => "CodeMie had a problem. Try again",
            },
        )
    }
}

/// The host half knows only its own six codes.
impl From<Fail> for HostError {
    fn from(f: Fail) -> HostError {
        let code = match f.code {
            "permission" | "signed_out" | "expired" | "unavailable" => ErrorCode::Permission,
            "not_found" => ErrorCode::NotFound,
            "limit" | "busy" => ErrorCode::Limit,
            "offline" | "slow" => ErrorCode::Timeout,
            _ => ErrorCode::PluginError,
        };
        HostError::new(code, f.message)
    }
}

impl From<Fail> for WorkspaceError {
    fn from(f: Fail) -> WorkspaceError {
        WorkspaceError::new(f.code, f.message)
    }
}

/// One request, under the server's API root.
pub struct Call<'a> {
    pub method: Method,
    /// The address, part by part (`["v1", "assistants", id]`). Each is encoded on its own, so what
    /// it holds can't lead to another address.
    pub path: Vec<&'a str>,
    pub query: Vec<(&'a str, String)>,
    /// Sent as JSON.
    pub body: Option<Value>,
    /// Sent instead of it: files, read while they go.
    pub(super) upload: Option<&'a files::Upload>,
    /// The `generation()` this call belongs to, when it uses what an earlier one brought: under any
    /// other account it isn't sent. `None`: whichever account is in use.
    pub under: Option<u64>,
    /// The longest answer `json` reads, in bytes. `open` leaves the reading, and the limit, to
    /// its caller.
    pub limit: usize,
    /// For `json`, until the answer is read (waiting for a free place included); for `open`,
    /// until the answer begins.
    pub timeout: Duration,
}

impl<'a> Call<'a> {
    /// No query and no body, 4 MB and 30 seconds; change what differs with `..Call::new(…)`.
    pub fn new(method: Method, path: &[&'a str]) -> Call<'a> {
        Call {
            method,
            path: path.to_vec(),
            query: Vec::new(),
            body: None,
            upload: None,
            under: None,
            limit: 4 * 1024 * 1024,
            timeout: Duration::from_secs(30),
        }
    }
}

/// An id of the server, before it enters an address.
pub fn id(text: &str) -> Result<&str, Fail> {
    let fits = (1..=128).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    fits.then_some(text)
        .ok_or_else(|| Fail::new("bad", "That isn't an id of CodeMie"))
}

/// A file's token: the server's base64-like name for it. It goes into an address as one part.
pub fn file_token(text: &str) -> Result<&str, Fail> {
    let fits = (1..=4096).contains(&text.len())
        && text.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'.' | b'_' | b'~' | b'-')
        })
        && !text.starts_with('/')
        && !text.split('/').any(|part| matches!(part, "." | ".."));
    fits.then_some(text)
        .ok_or_else(|| Fail::new("bad", "That isn't a file of CodeMie"))
}

/// The address of `path` under the API root of `origin`.
fn address(origin: &str, path: &[&str], query: &[(&str, String)]) -> Result<Url, Fail> {
    let mut text = api_base(origin);
    for part in path {
        // Encoded or not, a dot part would be read as “this folder” or “the one above”.
        if matches!(*part, "" | "." | "..") {
            return Err(Fail::of("bad"));
        }
        text.push('/');
        for b in part.bytes() {
            if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                text.push(char::from(b));
            } else {
                text.push_str(&format!("%{b:02X}"));
            }
        }
    }
    let mut url = Url::parse(&text).map_err(|_| Fail::of("bad"))?;
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    Ok(url)
}

/// Whether this origin is a server on this computer.
pub(super) fn is_here(origin: &str) -> bool {
    Url::parse(origin).is_ok_and(|u| u.host_str().is_some_and(is_loopback))
}

/// The client for a server on this computer (`local`: straight to it, whatever proxy the system
/// has) or for any other. It follows no redirect: one would carry the sign-in along.
pub(super) fn client(base: ClientBuilder, local: bool) -> Result<Client, Fail> {
    let base = base
        .redirect(reqwest::redirect::Policy::none())
        .referer(false)
        .connect_timeout(CONNECT_TIME)
        .user_agent(concat!("CodeMie-Connect/", env!("CARGO_PKG_VERSION")));
    let base = if local { base.no_proxy() } else { base };
    base.build().map_err(|e| unreached(&e))
}

/// What `reqwest` couldn't do, without the address.
pub(super) fn unreached(e: &reqwest::Error) -> Fail {
    let code = if e.is_timeout() { "slow" } else { "offline" };
    log::info!("[codemie] a request got no answer: {code}");
    Fail::of(code)
}

/// An answer with a good status, its body unread, and whether the token brought it.
pub(super) struct Sent {
    pub response: Response,
    pub by_token: bool,
}

/// Sends `call` as `account`: with its cookies, and when those are refused and it has a token
/// too, once more with that alone. `by_token`: the cookies are known to be refused.
pub(super) async fn send(
    client: &Client,
    account: &Account,
    by_token: bool,
    call: &Call<'_>,
) -> Result<Sent, Fail> {
    let first = by_token || account.cookies.is_empty();
    let sent = |by_token| async move {
        let (name, value) = account.credential(by_token)?;
        let url = address(&account.origin, &call.path, &call.query)?;
        let mut request = client
            .request(call.method.clone(), url)
            .header(name, value)
            .header("x-codemie-client", "codemie-connect");
        if let Some(body) = &call.body {
            request = request.json(body);
        }
        if let Some(upload) = call.upload {
            request = request
                .header(CONTENT_TYPE, upload.kind())
                .header(CONTENT_LENGTH, upload.length())
                .body(upload.body());
        }
        let response = request.send().await.map_err(|e| unreached(&e))?;
        Ok::<_, Fail>(Sent {
            response: judged(response).await?,
            by_token,
        })
    };
    match sent(first).await {
        Err(f) if f.code == "expired" && !first && account.token.is_some() => sent(true).await,
        result => result,
    }
}

/// The answer when it is one, else what the server's refusal means.
async fn judged(response: Response) -> Result<Response, Fail> {
    let status = response.status();
    let says = |header, word: &str| {
        let said = response.headers().get(header).map(|h| h.as_bytes());
        let said = said.unwrap_or_default().trim_ascii_start();
        said.get(..word.len())
            .is_some_and(|said| said.eq_ignore_ascii_case(word.as_bytes()))
    };
    let html = says(CONTENT_TYPE, "text/html");
    // Somebody's file can be a page; the sign-in page is never handed out as a file.
    if status.is_success() && (!html || says(CONTENT_DISPOSITION, "attachment")) {
        return Ok(response);
    }
    let elsewhere = response.headers().contains_key("x-user-mcp-auth-location");
    let body = if status.is_success() || status.is_redirection() {
        Vec::new()
    } else {
        read(response, REFUSAL_LIMIT).await.unwrap_or_default()
    };
    if status == StatusCode::UNAUTHORIZED && !html && (elsewhere || wants_integration(&body)) {
        log::info!("[codemie] an integration needs a sign-in of its own");
        return Err(Fail::new(
            "permission",
            "This needs an integration you aren't signed in to. Sign in to it in CodeMie, then try again",
        ));
    }
    let said = said(&body);
    let code = refusal(status.as_u16(), html, said.as_deref());
    log::info!("[codemie] the server answered {status}: {code}");
    let known = said.and_then(|said| about(code, &said));
    let fail = known.map_or_else(|| Fail::of(code), |words| Fail::new(code, words));
    Err(Fail {
        refused: true,
        ..fail
    })
}

/// What a refusal is about, where that can be told: the code alone says less.
fn about(code: &str, said: &str) -> Option<&'static str> {
    let is = |words: &str| said.contains(words);
    Some(match code {
        "bad" if is("blocked by guardrails") => {
            "The safety rules of your CodeMie server blocked this message. Change it and send it again"
        }
        "bad" | "permission" if is("file attachment") || is("file uploads") => {
            "This assistant doesn't take files. Send the message without them"
        }
        "bad" if is("changing models") => {
            "This assistant answers with its own model only. Send the message without another one"
        }
        _ => return None,
    })
}

/// Whether a 401 is about an integration (an MCP server, a tracker) and not about the user's
/// session: `{"error": "…_required"}`, or the address to sign in to it at.
fn wants_integration(body: &[u8]) -> bool {
    let v: Value = serde_json::from_slice(body).unwrap_or_default();
    let what = v["error"].as_str().unwrap_or_default();
    what.ends_with("_required") || v["error"]["login_url"].is_string()
}

/// A refusal's message: `{"error": {"message"}}` or `{"detail"}`. `None`: these aren't CodeMie's
/// words, but those of something in between.
fn said(body: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(body).ok()?;
    let said = v["error"]["message"]
        .as_str()
        .or_else(|| v["detail"].as_str())
        .unwrap_or_default();
    v.is_object().then(|| said.trim().to_ascii_lowercase())
}

/// The code of an answer that isn't one. An ended session shows as a redirect to a sign-in page,
/// that page itself, or a 401 that isn't “Access denied”.
fn refusal(status: u16, html: bool, said: Option<&str>) -> &'static str {
    let ours = said.is_some();
    let said = said.unwrap_or_default();
    let off = said.contains("feature") && said.contains("not available")
        || said.contains("not enabled for this");
    match status {
        200..=299 | 301..=303 => "expired",
        401 | 403 if html => "expired",
        401 | 403 if said == "access denied" => "permission",
        401 => "expired",
        403 | 404 if off => "unavailable",
        403 => "permission",
        404 | 410 if ours => "not_found",
        408 | 504 => "slow",
        409 => "busy",
        413 | 429 => "limit",
        400 | 422 => "bad",
        _ => "server",
    }
}

/// An answer's body, `limit` bytes at most.
pub(super) async fn read(mut response: Response, limit: usize) -> Result<Vec<u8>, Fail> {
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(Fail::of("limit"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| unreached(&e))? {
        if body.len() + chunk.len() > limit {
            return Err(Fail::of("limit"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A body as JSON; an empty one is `null`. A page instead is the sign-in page.
pub(super) fn parsed(body: &[u8]) -> Result<Value, Fail> {
    let text = body.trim_ascii_start();
    if text.is_empty() {
        return Ok(Value::Null);
    }
    serde_json::from_slice(text).map_err(|_| {
        Fail::of(if text.starts_with(b"<") {
            "expired"
        } else {
            "server"
        })
    })
}

/// Does long work where it holds nobody up.
pub(super) async fn aside<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Fail> {
    let done = tokio::task::spawn_blocking(work).await;
    done.map_err(|_| Fail::of("server"))
}

impl Codemie {
    /// Sends a call as the signed-in account and reads its JSON answer. At most 8 run at once.
    /// When the account changes meanwhile, whatever came is dropped: `signed_out`, or `cancelled`
    /// when another one signed in.
    pub async fn json(&self, call: Call<'_>) -> Result<Value, Fail> {
        let work = async {
            let _place = self.places.acquire().await;
            let session = self.session_for(&call)?;
            let response = self.sent(&session, &call).await?;
            let body = read(response, call.limit).await;
            self.still(&session)?;
            let body = body?;
            let answer = match body.len() > LONG {
                true => aside(move || parsed(&body)).await?,
                false => parsed(&body),
            };
            self.heard(&session, answer.as_ref().err());
            answer
        };
        tokio::time::timeout(call.timeout, work)
            .await
            .unwrap_or_else(|_| Err(Fail::of("slow")))
    }

    /// Sends a call and hands back its answer as soon as that begins, for streams and files: the
    /// caller reads the body, with a limit and a time of its own, and stops when `generation()`
    /// is no longer what it was before the call.
    pub async fn open(&self, call: Call<'_>) -> Result<Response, Fail> {
        let session = self.session_for(&call)?;
        tokio::time::timeout(call.timeout, self.sent(&session, &call))
            .await
            .unwrap_or_else(|_| Err(Fail::of("slow")))
    }

    /// The account in use, when `call` may be sent as it.
    fn session_for(&self, call: &Call<'_>) -> Result<Session, Fail> {
        let session = self.session()?;
        match call.under {
            Some(under) if under != session.generation => Err(Fail::of("cancelled")),
            _ => Ok(session),
        }
    }

    async fn sent(&self, session: &Session, call: &Call<'_>) -> Result<Response, Fail> {
        let client = self.client(&session.account.origin)?;
        let sent = send(&client, &session.account, session.by_token, call).await;
        self.still(session)?;
        self.heard(session, sent.as_ref().err());
        let sent = sent?;
        self.renewed(session, &sent);
        Ok(sent.response)
    }
}

#[cfg(test)]
mod tests {
    use super::super::session::Account;
    use super::super::testing::{signed_in, Answer, Server};
    use super::super::{answer, peek, request};
    use super::*;
    use crate::plugins::services::testing::Env;
    use serde_json::json;

    fn get<'a>(path: &[&'a str]) -> Call<'a> {
        Call::new(Method::GET, path)
    }

    /// The code of a call to `/v1/thing` when the server answers it like this.
    async fn code_of(answer: Answer) -> &'static str {
        let server = Server::codemie_with(move |_| answer.clone()).await;
        let env = signed_in(&server, "mira");
        match env.services.codemie.json(get(&["v1", "thing"])).await {
            Ok(v) => panic!("answered {v}"),
            Err(e) => e.code,
        }
    }

    #[test]
    fn a_path_part_is_encoded() {
        let at = |part: &str| {
            address("https://codemie.example.com", &["v1", "files", part], &[])
                .map(|u| u.to_string())
        };
        let root = "https://codemie.example.com/code-assistant-api/v1/files/";
        for (part, encoded) in [
            ("a/../b", "a%2F..%2Fb"),
            ("%2e", "%252e"),
            ("%2e%2e", "%252e%252e"),
            ("a?b#c", "a%3Fb%23c"),
            ("a\\b", "a%5Cb"),
            ("ü ", "%C3%BC%20"),
            ("x-1_2.~", "x-1_2.~"),
        ] {
            assert_eq!(at(part).unwrap(), format!("{root}{encoded}"), "{part}");
        }
        for bad in ["", ".", ".."] {
            assert_eq!(at(bad).unwrap_err().code, "bad", "{bad:?}");
        }
        let url = address(
            "http://127.0.0.1:8080",
            &["v1", "assistants"],
            &[("search", "a&b=c d".into()), ("page", "0".into())],
        )
        .unwrap();
        assert_eq!(
            url.as_str(),
            "http://127.0.0.1:8080/v1/assistants?search=a%26b%3Dc+d&page=0"
        );
    }

    #[test]
    fn ids_are_checked() {
        let long = "a".repeat(129);
        for good in ["a", "3f2b-77_Z", &long[..128]] {
            assert_eq!(id(good).unwrap(), good);
        }
        for bad in ["", "a/b", "..", "a b", "ü", "a%2e", &long] {
            assert_eq!(id(bad).unwrap_err().code, "bad", "{bad}");
        }
        let long = "a".repeat(4097);
        for good in ["a+b/c==", "u-1/notes.v2~x", &long[..4096]] {
            assert_eq!(file_token(good).unwrap(), good);
        }
        for bad in [
            "", "/a", "a/../b", "a/.", "..", "a\\b", "a?b", "a%2f", "ü", &long,
        ] {
            assert_eq!(file_token(bad).unwrap_err().code, "bad", "{bad}");
        }
    }

    #[tokio::test]
    async fn redirects_are_never_followed() {
        let other = Server::codemie().await;
        for status in [301, 302, 303, 307, 308] {
            let to = format!("{}/v1/user", other.origin);
            let code = code_of(Answer::raw(status, "").with("location", &to)).await;
            assert!(matches!(code, "expired" | "server"), "{status} {code}");
            if status == 302 {
                assert_eq!(code, "expired");
            }
        }
        assert!(other.seen().is_empty());
    }

    #[tokio::test]
    async fn access_denied_is_not_expired() {
        let server = Server::codemie_with(|r| match r.path() {
            "/v1/denied" => Answer::error(401, "Access denied"),
            _ => Answer::error(401, "Authentication failed"),
        })
        .await;
        let env = signed_in(&server, "mira");
        let c = &env.services.codemie;
        assert_eq!(
            c.json(get(&["v1", "denied"])).await.unwrap_err().code,
            "permission"
        );
        assert_eq!(c.account().await.unwrap()["state"], "in");
        assert_eq!(
            c.json(get(&["v1", "ended"])).await.unwrap_err().code,
            "expired"
        );

        for (status, said, code) in [
            (403, "Access denied", "permission"),
            (403, "Feature not available", "unavailable"),
            (
                403,
                "User enrichment analytics is not enabled for this instance.",
                "unavailable",
            ),
            (404, "Headroom feature is not available", "unavailable"),
            (404, "Conversation not found", "not_found"),
            (422, "wrong", "bad"),
            (429, "slow down", "limit"),
            (504, "took too long", "slow"),
            (500, "Analytics storage is not available", "server"),
        ] {
            assert_eq!(
                code_of(Answer::error(status, said)).await,
                code,
                "{status} {said}"
            );
        }
        // The other shape the backend uses.
        let detail = Answer::refused(403, json!({"detail": "Access denied"}));
        assert_eq!(code_of(detail).await, "permission");
    }

    #[tokio::test]
    async fn html_is_expired() {
        let page = "<!DOCTYPE html><title>Sign in</title>";
        let typed =
            |status| Answer::raw(status, page).with("content-type", "text/html; charset=utf-8");
        assert_eq!(code_of(typed(200)).await, "expired");
        assert_eq!(code_of(typed(403)).await, "expired");
        assert_eq!(code_of(typed(502)).await, "server");
        assert_eq!(
            code_of(Answer::raw(200, format!("\n {page}"))).await,
            "expired"
        );
        assert_eq!(code_of(Answer::raw(200, "not json")).await, "server");
        // Only CodeMie knows what it doesn't have; a proxy's 404 is a problem.
        for proxy in [typed(404), Answer::raw(404, ""), Answer::raw(410, "null")] {
            assert_eq!(code_of(proxy).await, "server");
        }
        let detail = Answer::refused(404, json!({"detail": "Not Found"}));
        assert_eq!(code_of(detail).await, "not_found");
    }

    #[tokio::test]
    async fn a_body_over_the_limit_stops() {
        let server = Server::codemie_with(|r| {
            let body = Answer::raw(200, format!("\"{}\"", "a".repeat(998)));
            if r.path() == "/v1/unsaid" {
                body.unsized_body()
            } else {
                body
            }
        })
        .await;
        let env = signed_in(&server, "mira");
        for path in ["said", "unsaid"] {
            let call = |limit| Call {
                limit,
                ..get(&["v1", path])
            };
            let c = &env.services.codemie;
            assert_eq!(
                c.json(call(1000)).await.unwrap().as_str().unwrap().len(),
                998
            );
            assert_eq!(c.json(call(999)).await.unwrap_err().code, "limit", "{path}");
        }
    }

    #[tokio::test]
    async fn the_sign_in_goes_to_its_origin_only() {
        let other = Server::codemie().await;
        let host = other.origin.trim_start_matches("http://").to_string();
        let to = other.origin.clone();
        let server =
            Server::codemie_with(move |_| Answer::raw(302, "").with("location", &to)).await;
        let env = signed_in(&server, "mira");
        for part in [
            format!("//{host}/v1"),
            format!("@{host}"),
            format!("..//{host}"),
            other.origin.clone(),
        ] {
            let call = get(&["v1", &part]);
            assert_eq!(
                env.services.codemie.json(call).await.unwrap_err().code,
                "expired"
            );
        }
        assert!(other.seen().is_empty());
        let seen = server.seen();
        assert_eq!(seen.len(), 4);
        assert!(seen.iter().all(|r| r.method == "GET"
            && r.path().starts_with("/v1/")
            && r.header("cookie") == Some("_oauth2_proxy=mira")));
    }

    #[tokio::test]
    async fn cookies_and_the_token_are_never_sent_together() {
        let server = Server::start(|r| match r.header("authorization") {
            Some("Bearer jwt.good") => Answer::json(json!({"ok": true})),
            _ => Answer::error(401, "Authentication failed"),
        })
        .await;
        let env = signed_in(&server, "mira");
        let c = &env.services.codemie;
        let both = |token: &str| {
            Account::sample(
                &server.origin,
                &[("_oauth2_proxy", "ended"), ("_oauth2_proxy_1", "b")],
                Some(token),
                &json!({"user_id": "u-mira", "name": "Mira Holt"}),
            )
        };
        c.save(both("jwt.good")).unwrap();
        for _ in 0..2 {
            assert_eq!(
                c.json(get(&["v1", "thing"])).await.unwrap(),
                json!({"ok": true})
            );
        }
        // The cookies first, the token once they are refused, and then the token only.
        let sent: Vec<(Option<String>, Option<String>)> = server
            .seen()
            .iter()
            .map(|r| {
                (
                    r.header("cookie").map(str::to_string),
                    r.header("authorization").map(str::to_string),
                )
            })
            .collect();
        let token = (None, Some("Bearer jwt.good".to_string()));
        assert_eq!(
            sent,
            [
                (
                    Some("_oauth2_proxy=ended; _oauth2_proxy_1=b".to_string()),
                    None
                ),
                token.clone(),
                token
            ]
        );
        // Refused both ways: one try each.
        c.save(both("jwt.bad")).unwrap();
        assert_eq!(
            c.json(get(&["v1", "thing"])).await.unwrap_err().code,
            "expired"
        );
        assert_eq!(server.seen().len(), 5);
    }

    /// What one account's answer said isn't sent as another one.
    #[tokio::test]
    async fn a_call_for_another_account_is_not_sent() {
        let server = Server::codemie_with(|_| Answer::json(json!({"ok": true}))).await;
        let env = signed_in(&server, "mira");
        let c = &env.services.codemie;
        let call = |under| Call {
            under: Some(under),
            ..get(&["v1", "thing"])
        };
        let mira = c.generation();
        assert!(c.json(call(mira)).await.is_ok());
        assert!(c.open(call(mira)).await.is_ok());
        let sent = server.seen().len();
        c.save(super::super::testing::account(&server, "noor"))
            .unwrap();
        assert_eq!(c.json(call(mira)).await.unwrap_err().code, "cancelled");
        assert_eq!(c.open(call(mira)).await.unwrap_err().code, "cancelled");
        c.sign_out().unwrap();
        assert_eq!(c.json(call(mira)).await.unwrap_err().code, "signed_out");
        assert_eq!(server.seen().len(), sent);
    }

    #[tokio::test]
    async fn a_server_on_this_computer_needs_no_proxy() {
        let proxy = Server::start(|_| Answer::json(json!("the proxy"))).await;
        let server = Server::start(|_| Answer::json(json!("the server"))).await;
        let through = || {
            reqwest::Client::builder().proxy(reqwest::Proxy::all(proxy.origin.as_str()).unwrap())
        };
        for (local, said) in [(true, "the server"), (false, "the proxy")] {
            let client = client(through(), local).unwrap();
            let answer = client.get(&server.origin).send().await.unwrap();
            assert_eq!(answer.json::<Value>().await.unwrap(), json!(said));
        }
        assert!(is_here("http://127.0.0.1:8080"));
        assert!(is_here("http://localhost:8080"));
        assert!(is_here("http://[::1]:8080"));
        assert!(!is_here("https://codemie.example.com"));
        assert!(!is_here("https://localhost.example.com"));
    }

    /// Everything of an account that must stay inside Connect.
    const SECRETS: [&str; 2] = ["c00kie-value", "jwt.secret-value"];
    /// Of a report and its filters: whose it is, and what they asked an agent.
    const PRIVATE: [&str; 3] = ["ada.quill@example.com", "pr0mpt-text", "s3cret-project"];

    /// Of a file on its way up: where it was, what it is called, and what is in it.
    const UPLOAD: [&str; 3] = ["my-taxes", "salary-2026", "file-content"];

    fn secretive(origin: &str) -> Account {
        Account::sample(
            origin,
            &[("_oauth2_proxy", SECRETS[0])],
            Some(SECRETS[1]),
            &json!({"user_id": "u-mira", "name": "Mira Holt"}),
        )
    }

    #[tokio::test]
    async fn an_error_never_holds_the_credential_or_the_address() {
        let env = Env::new();
        let c = &env.services.codemie;
        // Nothing listens here any more.
        let gone = Server::gone().await;
        c.save(secretive(&gone)).unwrap();
        let offline = c.json(get(&["v1", "files", "owner-id"])).await.unwrap_err();
        assert_eq!(offline.code, "offline");
        let server =
            Server::start(|r| Answer::error(500, &format!("{} {:?}", r.target, r.headers))).await;
        c.save(secretive(&server.origin)).unwrap();
        let broken = c.json(get(&["v1", "files", "owner-id"])).await.unwrap_err();
        assert_eq!(broken.code, "server");
        let held = secretive(&server.origin);
        for text in [
            format!("{offline:?} {}", offline.message),
            format!("{broken:?} {}", broken.message),
            format!("{held:?} {:?}", held.credential(false)),
            format!("{:?}", held.credential(true)),
        ] {
            for secret in SECRETS.iter().chain(&["127.0.0.1", "owner-id"]) {
                assert!(!text.contains(secret), "{text}");
            }
        }
    }

    #[tokio::test]
    async fn nothing_secret_is_logged() {
        use super::super::testing::{asked, coming_back, login, navigation, say, waiting};
        crate::plugins::host::tests::capture_logs();
        log::set_max_level(log::LevelFilter::Trace);
        log::info!("[codemie-test] the logger listens");
        let server = Server::codemie_with(|r| match r.path() {
            "/v1/analytics/cli-analytics/projects" => {
                Answer::json(json!({"data": PRIVATE, "metadata": {}}))
            }
            path if path.starts_with("/v1/analytics") => Answer::error(500, &PRIVATE.join(" ")),
            "/v1/files/bulk" => Answer::error(500, &UPLOAD.join(" ")),
            _ => Answer::error(500, "c00kie-value"),
        })
        .await;
        let env = signed_in(&server, "mira");
        let s = &env.services;
        let c = &s.codemie;

        // A sign-in: a wrong answer, a good one, and a yes.
        let (token, port) = waiting(&env, &server).await;
        let wrong = login(
            json!({"_oauth2_proxy": SECRETS[0]}),
            &format!("Bearer {}", SECRETS[1]),
        );
        say(port, &navigation(port, &format!("/auth?token={wrong}"), "")).await;
        let good = coming_back(port, "noor");
        say(port, &good).await;
        let (token, _) = asked(
            peek(s, "codemie", &token, json!({"wait": true})).await,
            "identity",
        );
        answer(s, "codemie", &token, json!(true)).await.unwrap();

        // Reports, failed and good: they hold people's addresses and what they asked, and so do the
        // filters.
        let report = |name: &str| {
            let args = json!({
                "report": name, "search": "pr0mpt-text",
                "filters": {"people": ["ada.quill@example.com"], "projects": ["s3cret-project"]},
            });
            request(s, "codemie", "analytics.get", args, true)
        };
        let failed = report("ai.sessions").await.unwrap_err();
        assert_eq!(failed.code, "server");
        report("ai.projects").await.unwrap();
        let people = json!({"search": "ada.quill@example.com"});
        let none = request(s, "codemie", "analytics.people", people, true).await;
        for f in [failed, none.unwrap_err()] {
            for private in PRIVATE {
                assert!(!format!("{f:?}").contains(private), "{f:?}");
            }
        }

        // Files that don't go up: refused, or not to be read.
        let folder = env.dir.path().join(UPLOAD[0]);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("{}.md", UPLOAD[1]));
        std::fs::write(&file, UPLOAD[2]).unwrap();
        env.picker.next_files(&[&file]);
        let refused = request(s, "codemie", "files.pick", json!({}), true).await;
        assert_eq!(refused.unwrap_err().code, "server");
        std::fs::remove_file(&file).unwrap();
        env.picker.next_files(&[&file]);
        let unread = request(s, "codemie", "files.pick", json!({}), true).await;
        assert!(matches!(
            unread,
            Ok(crate::plugins::services::codemie::Reply::Value(_))
        ));

        // Failed calls: the server's own trouble, a refused sign-in, nobody there.
        assert_eq!(
            c.json(get(&["v1", "thing"])).await.unwrap_err().code,
            "server"
        );
        c.save(secretive(&server.origin)).unwrap();
        assert_eq!(
            c.json(get(&["v1", "thing"])).await.unwrap_err().code,
            "expired"
        );
        let gone = Server::gone().await;
        c.save(secretive(&gone)).unwrap();
        assert_eq!(
            c.json(get(&["v1", "thing"])).await.unwrap_err().code,
            "offline"
        );
        log::set_max_level(log::LevelFilter::Info);

        let lines = crate::plugins::host::tests::logged("");
        assert!(lines.iter().any(|l| l.contains("the logger listens")));
        assert!(lines.iter().any(|l| l.starts_with("[codemie]")));
        let back = good
            .split("token=")
            .nth(1)
            .unwrap()
            .split(' ')
            .next()
            .unwrap();
        for secret in SECRETS.iter().chain(&PRIVATE).chain(&UPLOAD).chain(&[
            wrong.as_str(),
            back,
            "/auth?token",
            "_oauth2_proxy=",
        ]) {
            assert!(!lines.iter().any(|l| l.contains(secret)), "{secret}");
        }
    }
}
