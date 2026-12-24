//! Native public-client Microsoft Graph session. Tokens never cross the webview boundary.
use super::{
    ai_jobs::PostError,
    credentials::{self, Credential},
    models::*,
    Core,
};
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine,
};
use rand::RngCore;
use reqwest::{Client, Method};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use url::Url;

const GRAPH: &str = "https://graph.microsoft.com/v1.0";
/// Every read: immutable ids, UTC times, 50 items a page.
pub const PREFER: &str = "IdType=\"ImmutableId\", outlook.timezone=\"UTC\", odata.maxpagesize=50";
/// A read that asks for message bodies as plain text instead of HTML.
pub const PREFER_TEXT_BODY: &str = "IdType=\"ImmutableId\", outlook.timezone=\"UTC\", odata.maxpagesize=50, outlook.body-content-type=\"text\"";
/// A read that asks for message bodies as HTML (the reading pane draws a message's own HTML).
pub const PREFER_HTML_BODY: &str = "IdType=\"ImmutableId\", outlook.timezone=\"UTC\", odata.maxpagesize=50, outlook.body-content-type=\"html\"";
const PROFILE_PATH: &str = "/me?$select=id,displayName,givenName,surname,mail,userPrincipalName,jobTitle,department,officeLocation,proxyAddresses";
const PHOTO_LIMIT: usize = 256 * 1024;
const CALENDAR_REFRESH_SECONDS: i64 = 300;
const CHAT_WINDOW_MAX_DAYS: i64 = 14;
/// When the period that Teams chats and channels are read for starts.
pub(in crate::workspace) fn teams_window_start(sync_days: i64, now: i64) -> i64 {
    now - 86400 * sync_days.clamp(1, CHAT_WINDOW_MAX_DAYS)
}
const CHAT_SYNC_LIMIT: usize = 40;
/// Newest messages kept per Teams chat: enough for the Inbox thread and reply detection without
/// shipping every group-chat message to the window on each refresh.
pub const CHAT_KEEP_MESSAGES: i64 = 25;
/// Newest messages kept per watched Teams channel. A poll stores no more than this of what it
/// read: more, and each poll would put back what the last one pruned, and the Reply Twin, which
/// forgets pruned messages, would see them as new.
pub const CHANNEL_KEEP_MESSAGES: i64 = CHAT_KEEP_MESSAGES * (1 + CHANNEL_THREAD_FETCHES as i64);
/// Thread reply pages one channel poll fetches for posts that came without their replies.
const CHANNEL_THREAD_FETCHES: usize = 10;
/// Seconds before a background round tries again to list Teams channels after it failed.
const CHANNEL_DISCOVERY_RETRY: i64 = 1800;
/// Seconds a stored Teams channel catalog resolves name rules, plain names and team-only
/// entries before a sync round lists the channels again.
const CHANNEL_CATALOG_MAX_AGE: i64 = 1800;
/// Whether a reply moves its channel root's `lastModifiedDateTime` (spec Open risk 1, not yet
/// checked against a tenant). While false the period read does not trust it and keeps visiting
/// older roots until its call budget is spent. Flip only after a recorded read-only run shows
/// that replies bump the root.
const ROOT_BUMPED_BY_REPLY: bool = false;
const CHAT_DISCOVERY: &str =
    "/me/chats?$top=50&$orderby=lastMessagePreview/createdDateTime%20desc&$expand=lastMessagePreview";
const CHAT_MEMBERS: &str =
    "/me/chats?$top=50&$orderby=lastMessagePreview/createdDateTime%20desc&$expand=members";
const CHAT_MEMBERS_MAX_AGE: i64 = 1800;
/// Pages of `/me/memberOf` (100 groups each) read to find the account's teams, at most.
const MEMBER_PAGES_MAX: usize = 50;
const CALLBACK_TEMPLATE: &str = include_str!("callback.html");
const BASE_SCOPES: &[&str] = &["openid", "profile", "offline_access", "User.Read"];
pub const CAPABILITIES: &[(&str, &str)] = &[
    ("calendar", "Calendars.Read"),
    ("mail", "Mail.Read"),
    ("chats", "Chat.Read"),
    ("calendar_write", "Calendars.ReadWrite"),
    ("mail_send", "Mail.Send"),
    ("chat_send", "ChatMessage.Send"),
    // Find a Teams meeting by its join link, then list and read its transcripts (opt-in).
    ("meetings", "OnlineMeetings.Read"),
    ("transcripts", "OnlineMeetingTranscript.Read.All"),
    // Read joined Teams channels and their threads, or reply in a channel thread (opt-in).
    ("channels", "ChannelMessage.Read.All"),
    ("channel_send", "ChannelMessage.Send"),
];

#[derive(Default)]
pub struct Session {
    pub access: Option<String>,
    pub expires: i64,
    pub connection_id: Option<String>,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    scope: Option<String>,
}

fn random() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}
fn client() -> Result<Client> {
    Client::builder()
        .timeout(Duration::from_secs(45))
        .connect_timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| {
            WorkspaceError::new(
                "network",
                "Cannot initialize the secure Microsoft connection.",
            )
        })
}
pub fn validate_registration(client_id: &str, tenant: &str) -> Result<()> {
    uuid::Uuid::parse_str(client_id).map_err(|_| {
        WorkspaceError::new("validation", "Microsoft application ID must be a UUID.")
    })?;
    if !matches!(tenant, "common" | "organizations" | "consumers")
        && uuid::Uuid::parse_str(tenant).is_err()
    {
        return Err(WorkspaceError::new(
            "validation",
            "Use a tenant UUID, common, organizations or consumers.",
        ));
    }
    Ok(())
}
fn authority(tenant: &str) -> String {
    format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0")
}
pub fn scope_for(cap: &str) -> Option<&'static str> {
    CAPABILITIES
        .iter()
        .find(|(c, _)| *c == cap)
        .map(|(_, s)| *s)
}

/// Human-facing list of Microsoft Graph scopes required for `cap`, naming the paired channel
/// scopes (`Team.ReadBasic.All` / `Channel.ReadBasic.All`) requested by [`consent_scopes`].
pub fn scope_label(cap: &str) -> Option<&'static str> {
    match cap {
        "channels" => {
            Some("Team.ReadBasic.All, Channel.ReadBasic.All, and ChannelMessage.Read.All")
        }
        "channel_send" => Some("Channel.ReadBasic.All and ChannelMessage.Send"),
        _ => scope_for(cap),
    }
}
pub fn permitted(c: &Connection, cap: &str) -> bool {
    c.enabled.iter().any(|s| s == cap)
        && scope_for(cap).is_some_and(|scope| {
            c.scopes.iter().any(|s| {
                s.eq_ignore_ascii_case(scope)
                    || cap == "calendar" && s.eq_ignore_ascii_case("Calendars.ReadWrite")
                    || cap == "mail" && s.eq_ignore_ascii_case("Mail.ReadWrite")
                    || cap == "chats" && s.eq_ignore_ascii_case("Chat.ReadWrite")
                    || cap == "meetings" && s.eq_ignore_ascii_case("OnlineMeetings.ReadWrite")
                    || cap == "channels" && s.eq_ignore_ascii_case("ChannelMessage.ReadWrite.All")
            })
        })
}
/// OAuth scopes requested during progressive consent for the chosen capabilities.
/// `channels` pairs `Team.ReadBasic.All` (joined teams) and `Channel.ReadBasic.All` (list and
/// get channels) with `ChannelMessage.Read.All`; `channel_send` adds `Channel.ReadBasic.All` too,
/// for the channel a reply's review and its send check read. None is in `BASE_SCOPES`, so an
/// account without channels is asked for nothing new. An account whose last sign-in already
/// `granted` `Group.Read.All` is not asked for them either: that scope lists its teams (through
/// `/me/memberOf`) and their channels, and a new scope can need an administrator's approval.
pub fn consent_scopes(capabilities: &[String], granted: &[String]) -> Vec<String> {
    let groups = granted.iter().any(|s| {
        s.eq_ignore_ascii_case("Group.Read.All") || s.eq_ignore_ascii_case("Group.ReadWrite.All")
    });
    let mut scopes: Vec<String> = BASE_SCOPES.iter().map(|s| s.to_string()).collect();
    for cap in capabilities {
        if let Some(scope) = scope_for(cap) {
            scopes.push(scope.to_string());
        }
        if cap == "channels" && !groups {
            scopes.push("Team.ReadBasic.All".into());
        }
        if (cap == "channels" || cap == "channel_send") && !groups {
            scopes.push("Channel.ReadBasic.All".into());
        }
    }
    scopes.sort();
    scopes.dedup();
    scopes
}
/// Capabilities a sign-in asked for that Microsoft's granted scopes do not carry.
fn refused_after_consent(requested: &[String], granted: &[String]) -> Vec<String> {
    let asked = requested.iter().any(|cap| cap == "channels");
    let has = |scope: &str| granted.iter().any(|s| s.eq_ignore_ascii_case(scope));
    if asked && !has("ChannelMessage.Read.All") && !has("ChannelMessage.ReadWrite.All") {
        vec!["channels".to_string()]
    } else {
        Vec::new()
    }
}
/// Teams transcripts can be read: both the meeting lookup and the transcript reads are allowed.
pub fn transcripts_permitted(c: &Connection) -> bool {
    permitted(c, "meetings") && permitted(c, "transcripts")
}
/// What a background read is refreshing, for the job's progress line.
fn read_label(path: &str) -> &'static str {
    if path.contains("/mailFolders/inbox/") {
        "Outlook Inbox"
    } else if path.contains("/mailFolders/sentitems/") {
        "Outlook Sent"
    } else if path.contains("calendarView") {
        "Calendar events"
    } else if path.ends_with("/calendars") {
        "Calendar list"
    } else if path.contains("/onlineMeetings") {
        "Teams transcripts"
    } else if path.contains("/teams/")
        && (path.ends_with("/messages") || path.ends_with("/replies"))
    {
        "Teams channels"
    } else if path.ends_with("/joinedTeams")
        || path.contains("/teams/") && path.ends_with("/channels")
    {
        "Teams channel list"
    } else if path.ends_with("/messages") {
        "Teams conversations"
    } else if path.ends_with("/chats") {
        "Teams chat list"
    } else {
        "Microsoft sources"
    }
}
pub fn validate_graph_url(input: &str) -> Result<Url> {
    let raw_before_query = input.split(['?', '#']).next().unwrap_or("");
    let raw_has_traversal = raw_before_query.split('/').any(|seg| {
        seg == "."
            || seg == ".."
            || seg.eq_ignore_ascii_case("%2e")
            || seg.eq_ignore_ascii_case("%2e%2e")
            || seg.eq_ignore_ascii_case(".%2e")
            || seg.eq_ignore_ascii_case("%2e.")
    });
    let u = Url::parse(input)
        .map_err(|_| WorkspaceError::new("provider", "Microsoft returned an invalid page URL."))?;
    let path = u.path();
    let allowed_prefix = path == "/v1.0/me"
        || path.starts_with("/v1.0/me/")
        || path.starts_with("/v1.0/chats/")
        || path.starts_with("/v1.0/teams/")
        || path == "/v1.0/organization";
    if raw_has_traversal
        || u.scheme() != "https"
        || u.host_str() != Some("graph.microsoft.com")
        || u.port_or_known_default() != Some(443)
        || !u.username().is_empty()
        || u.password().is_some()
        || path.split('/').any(|seg| seg == "." || seg == "..")
        || !allowed_prefix
    {
        return Err(WorkspaceError::new(
            "provider",
            "Microsoft returned an unexpected resource URL.",
        ));
    }
    Ok(u)
}
fn segment(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}
pub fn endpoint(path: &str) -> String {
    format!("{GRAPH}{path}")
}

impl Core {
    pub async fn graph_connect(self: &Arc<Self>, capabilities: Vec<String>) -> Result<Value> {
        if capabilities.iter().any(|s| scope_for(s).is_none()) {
            return Err(WorkspaceError::new(
                "validation",
                "Unknown Microsoft capability.",
            ));
        }
        let settings = self.repo()?.settings()?;
        validate_registration(&settings.client_id, &settings.tenant)?;
        let attempt = random();
        *self.auth_attempt.lock().await = Some(attempt.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|_| {
                WorkspaceError::new(
                    "auth",
                    "Cannot open a local sign-in callback. Check local firewall access.",
                )
            })?;
        let redirect = format!("http://localhost:{}", listener.local_addr()?.port());
        let verifier = random();
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let state = random();
        let granted = settings
            .active_connection
            .as_deref()
            .and_then(|id| self.repo().ok()?.connection(id).ok())
            .map(|c| c.scopes)
            .unwrap_or_default();
        let scopes = consent_scopes(&capabilities, &granted);
        let mut auth = Url::parse(&format!("{}/authorize", authority(&settings.tenant)))
            .map_err(|_| WorkspaceError::new("auth", "Invalid authority."))?;
        auth.query_pairs_mut().extend_pairs([
            ("client_id", settings.client_id.as_str()),
            ("response_type", "code"),
            ("redirect_uri", &redirect),
            ("response_mode", "query"),
            ("scope", &scopes.join(" ")),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account"),
        ]);
        open_url(auth.as_str())?;
        self.emit("connection:changed");
        let this = self.clone();
        tauri::async_runtime::spawn(async move {
            let result = this
                .finish_auth(
                    listener,
                    attempt.clone(),
                    state,
                    verifier,
                    redirect,
                    settings.client_id,
                    settings.tenant,
                    capabilities,
                )
                .await;
            if result.is_ok() {
                // Sign-in changed the connection: read its organisation in the background.
                this.refresh_org();
            }
            let mut active = this.auth_attempt.lock().await;
            if active.as_deref() == Some(&attempt) {
                *active = None;
                if let Err(e) = result {
                    *this.auth_error.lock().await = Some(e.message);
                }
            }
            drop(active);
            this.emit("connection:changed");
        });
        Ok(json!({"status":"authorizing"}))
    }
    #[allow(clippy::too_many_arguments)]
    async fn finish_auth(
        &self,
        listener: tokio::net::TcpListener,
        attempt: String,
        state: String,
        verifier: String,
        redirect: String,
        client_id: String,
        tenant: String,
        caps: Vec<String>,
    ) -> Result<()> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
        let code = loop {
            if self.auth_attempt.lock().await.as_deref() != Some(&attempt) {
                return Err(WorkspaceError::new("cancelled", "Sign-in cancelled."));
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(WorkspaceError::new(
                    "auth_timeout",
                    "Sign-in timed out. Try again.",
                ));
            }
            let accepted =
                tokio::time::timeout(Duration::from_millis(400), listener.accept()).await;
            let Ok(Ok((mut socket, peer))) = accepted else {
                continue;
            };
            if !peer.ip().is_loopback() {
                continue;
            }
            let mut bytes = vec![0u8; 8192];
            let read = tokio::time::timeout(Duration::from_secs(3), socket.read(&mut bytes)).await;
            let Ok(Ok(n)) = read else { continue };
            let request = String::from_utf8_lossy(&bytes[..n]);
            let parsed = parse_callback(&request, &state);
            let response = callback_response(parsed.is_ok(), &random());
            let _ = socket.write_all(response.as_bytes()).await;
            match parsed {
                Ok(code) => break code,
                Err(e) if e.code == "auth_denied" => return Err(e),
                Err(_) => continue,
            }
        };
        let form = [
            ("client_id", client_id.as_str()),
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", &redirect),
            ("code_verifier", &verifier),
        ];
        let token = token_request(&tenant, &form).await?;
        let me = read_json(
            client()?
                .get(endpoint(PROFILE_PATH))
                .bearer_auth(&token.access_token)
                .send()
                .await,
        )
        .await?;
        let user_id = required(&me, "id", 200)?.to_string();
        // Never fails sign-in: Err keeps any previous photo, Ok(None) means the account has none.
        let photo = fetch_photo(&token.access_token).await;
        let account_key = format!("{:x}", Sha256::digest(format!("{client_id}:{user_id}")));
        let guard = self.auth_attempt.lock().await;
        if guard.as_deref() != Some(&attempt) {
            return Err(WorkspaceError::new("cancelled", "Sign-in cancelled."));
        }
        let previous = self
            .repo()?
            .connections()?
            .into_iter()
            .find(|c| c.account_key == account_key);
        let connection_id = previous.as_ref().map(|c| c.id.clone()).unwrap_or_else(id);
        let refresh = token.refresh_token.ok_or_else(|| {
            WorkspaceError::new(
                "auth",
                "Microsoft did not issue offline access. Reconnect and allow offline access.",
            )
        })?;
        credentials::save(
            &self.paths.private,
            &connection_id,
            &Credential {
                refresh,
                client_id,
                tenant,
            },
        )?;
        let mut enabled = caps;
        enabled.sort();
        enabled.dedup();
        let granted: Vec<String> = token
            .scope
            .clone()
            .unwrap_or_default()
            .split_whitespace()
            .map(String::from)
            .collect();
        let refused = refused_after_consent(&enabled, &granted);
        let mut c = Connection {
            id: connection_id.clone(),
            account_key,
            refused,
            display_name: "Microsoft account".into(),
            email: String::new(),
            user_id,
            generation: previous.as_ref().map(|c| c.generation + 1).unwrap_or(1),
            policy_revision: 1,
            source_revision: 0,
            scopes: token
                .scope
                .unwrap_or_default()
                .split_whitespace()
                .map(String::from)
                .collect(),
            enabled,
            status: "connected".into(),
            photo: match photo {
                Ok(photo) => photo,
                Err(_) => previous.as_ref().and_then(|c| c.photo.clone()),
            },
            ..Default::default()
        };
        apply_profile(&mut c, &me);
        {
            let mut repo = self.repo()?;
            repo.save_connection(&c)?;
            let mut settings = repo.settings()?;
            settings.active_connection = Some(connection_id.clone());
            repo.settings_update(&settings)?;
            // Sign-in is the whole setup: bind workspaces to this account with automatic sources.
            repo.auto_bind(&connection_id)?;
        }
        *self.session.lock().await = Session {
            access: Some(token.access_token),
            expires: now() + token.expires_in.unwrap_or(3600) - 90,
            connection_id: Some(connection_id),
        };
        *self.auth_error.lock().await = None;
        // Data appears right after sign-in; a failed enqueue is retried by the periodic tick.
        let _ = self.queue_sync_with(true);
        drop(guard);
        self.emit("workspace:changed");
        Ok(())
    }
    async fn access(&self, c: &Connection) -> Result<String> {
        let mut session = self.session.lock().await;
        {
            let repo = self.repo()?;
            check_connection(&repo.connection(&c.id)?, c)?;
            let policy = repo.policy(None, Some(&c.id))?;
            repo.check_policy(None, Some(&c.id), &policy)?;
        }
        if session.connection_id.as_deref() == Some(&c.id) && session.expires > now() {
            if let Some(token) = &session.access {
                return Ok(token.clone());
            }
        }
        let credential = match credentials::load(&self.paths.private, &c.id) {
            Ok(credential) => credential,
            Err(error) => {
                // On Windows another program can hold the file for a moment, which is no sign-out.
                if !(cfg!(windows) && error.code == "io") {
                    self.mark_needs_login(c, &error)?;
                }
                return Err(error);
            }
        };
        let settings = self.repo()?.settings()?;
        if credential.client_id != settings.client_id || credential.tenant != settings.tenant {
            let error = WorkspaceError::new(
                "needs_login",
                "Microsoft application registration changed. Sign in again in Settings.",
            );
            self.mark_needs_login(c, &error)?;
            return Err(error);
        }
        let form = [
            ("client_id", credential.client_id.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", credential.refresh.as_str()),
        ];
        let token = match token_request(&credential.tenant, &form).await {
            Ok(token) => token,
            Err(error) => {
                if error.code == "needs_login" {
                    self.mark_needs_login(c, &error)?;
                }
                return Err(error);
            }
        };
        let current = self.repo()?.connection(&c.id)?;
        if current.generation != c.generation
            || current.policy_revision != c.policy_revision
            || current.status != "connected"
        {
            return Err(WorkspaceError::new(
                "cancelled",
                "Connection changed during refresh.",
            ));
        }
        if let Some(refresh) = token.refresh_token {
            credentials::save(
                &self.paths.private,
                &c.id,
                &Credential {
                    refresh,
                    ..credential
                },
            )?;
        }
        *session = Session {
            access: Some(token.access_token.clone()),
            expires: now() + token.expires_in.unwrap_or(3600) - 90,
            connection_id: Some(c.id.clone()),
        };
        Ok(token.access_token)
    }
    fn mark_needs_login(&self, c: &Connection, error: &WorkspaceError) -> Result<()> {
        let mut repo = self.repo()?;
        let mut current = repo.connection(&c.id)?;
        if current.generation == c.generation && current.status == "connected" {
            current.status = "needs_login".into();
            current.sync_error = Some(error.message.clone());
            repo.save_connection(&current)?;
        }
        Ok(())
    }
    pub async fn graph_get(&self, c: &Connection, url: &str) -> Result<Value> {
        self.graph_get_prefer(c, url, PREFER).await
    }
    /// [`Core::graph_get`] with another `Prefer` header, such as [`PREFER_TEXT_BODY`].
    pub async fn graph_get_prefer(&self, c: &Connection, url: &str, prefer: &str) -> Result<Value> {
        self.graph_read(c, url, prefer, graph_response).await
    }
    /// A read whose answer is text, not JSON (a transcript's WebVTT content). Fenced, throttled
    /// and labelled like [`Core::graph_get`].
    pub async fn graph_get_text(&self, c: &Connection, url: &str) -> Result<String> {
        self.graph_read(c, url, PREFER, graph_text_response).await
    }
    /// A read whose answer is bytes (a picture in a Teams message). Fenced, throttled and
    /// labelled like [`Core::graph_get`].
    pub async fn graph_get_bytes(&self, c: &Connection, url: &str) -> Result<Vec<u8>> {
        self.graph_read(c, url, PREFER, graph_bytes_response).await
    }
    /// One Graph GET: backoff, URL check, the job row's label, a token, the account fence, the
    /// transport (curl on macOS), `decode` for the answer, and the backoff Microsoft asked for.
    async fn graph_read<T>(
        &self,
        c: &Connection,
        url: &str,
        prefer: &str,
        decode: Decoder<T>,
    ) -> Result<T> {
        self.check_backoff(c)?;
        let url = validate_graph_url(url)?;
        self.note_read(c, &url)?;
        let token = self.access(c).await?;
        check_connection(&self.repo()?.connection(&c.id)?, c)?;
        #[cfg(target_os = "macos")]
        let result = super::curl::get_bytes(self, c, url.as_str(), &token, prefer)
            .await
            .and_then(|response| response.decode(decode));
        #[cfg(not(target_os = "macos"))]
        let result = read_body(
            client()?
                .get(url)
                .bearer_auth(token)
                .header("Prefer", prefer)
                .send()
                .await,
        )
        .await
        .and_then(|(status, retry, body)| decode(status, &retry, &body));
        self.remember_backoff(c, &result)?;
        result
    }
    /// Says on a job's row what its read refreshes, while its claim still holds.
    fn note_read(&self, c: &Connection, url: &Url) -> Result<()> {
        if let Some((jid, attempt)) = &c.job_fence {
            let label = read_label(url.path());
            {
                let mut r = self.repo()?;
                r.check_claim(jid, *attempt)?;
                if let Some(mut job) = r.jobs_by_id(&[jid.as_str()])?.into_iter().next() {
                    job.result = Some(format!("Refreshing {label}…"));
                    r.save_job(&job)?;
                }
            }
            self.emit("workspace:changed");
        }
        Ok(())
    }
    /// One outward POST. A refusal before the request leaves (backoff, the URL, sign-in, access
    /// or the account changed) is `sent: false`; anything after it may have reached Microsoft.
    pub(super) async fn graph_post(
        &self,
        c: &Connection,
        url: &str,
        body: &Value,
        operation_id: &str,
        wid: &str,
        policy: &Value,
    ) -> std::result::Result<Value, PostError> {
        let (url, token, client) = async {
            self.check_backoff(c)?;
            let url = validate_graph_url(url)?;
            let token = self.access(c).await?;
            self.check_before_post(c, wid, policy)?;
            Ok((url, token, client()?))
        }
        .await
        .map_err(PostError::unsent)?;
        let result = read_json(
            client
                .request(Method::POST, url)
                .bearer_auth(token)
                .header("client-request-id", operation_id)
                .json(body)
                .send()
                .await,
        )
        .await;
        let sent = |error| PostError { error, sent: true };
        self.remember_backoff(c, &result).map_err(sent)?;
        result.map_err(sent)
    }
    /// What [`Core::graph_post`] checks last before a request leaves: the workspace's and the
    /// account's access are as they were when the send was decided.
    pub(super) fn check_before_post(
        &self,
        c: &Connection,
        wid: &str,
        policy: &Value,
    ) -> Result<()> {
        self.repo()?.check_policy(Some(wid), Some(&c.id), policy)?;
        check_connection(&self.repo()?.connection(&c.id)?, c)
    }
    fn check_backoff(&self, c: &Connection) -> Result<()> {
        self.repo()?.validate_claim(c)?;
        if self
            .repo()?
            .connection(&c.id)?
            .retry_at
            .is_some_and(|t| t > now())
        {
            return Err(WorkspaceError::new(
                "throttled",
                "Microsoft requested a pause. Refresh will resume after its retry deadline.",
            ));
        }
        Ok(())
    }
    fn remember_backoff<T>(&self, c: &Connection, result: &Result<T>) -> Result<()> {
        if let Err(error) = result {
            if let Some(seconds) = error.retry_after {
                let mut r = self.repo()?;
                let mut current = r.connection(&c.id)?;
                check_connection(&current, c)?;
                current.retry_at = Some(now() + seconds);
                r.save_connection(&current)?;
            }
        }
        Ok(())
    }
    pub async fn sync(self: &Arc<Self>, c: Connection, force: bool) -> Result<()> {
        let _serial = self.sync_lock.lock().await;
        let policy = self.repo()?.policy(None, Some(&c.id))?;
        self.repo()?.check_policy(None, Some(&c.id), &policy)?;
        let mut failures = Vec::new();
        if permitted(&c, "calendar") {
            match self
                .graph_get(
                    &c,
                    &endpoint(
                        "/me/calendars?$select=id,name,isDefaultCalendar,canEdit,color,hexColor,owner",
                    ),
                )
                .await
            {
                Ok(v) => {
                    let catalog = Record {
                        id: "calendars".into(),
                        kind: "catalog".into(),
                        connection_id: Some(c.id.clone()),
                        workspace_id: None,
                        source: "catalog".into(),
                        revision: id(),
                        updated_at: now(),
                        data: json!({"values":v["value"]}),
                    };
                    self.repo()?
                        .commit_sync(&c, "catalog", &[catalog], &[], None, false)?;
                }
                Err(e) => failures.push(e.message),
            }
        }
        if permitted(&c, "chats") {
            // One cheap request per round finds recently active chats; members refresh separately.
            if let Err(error) = self.discover_chats(&c, false).await {
                failures.push(error.message);
            } else {
                let stale = self
                    .repo()?
                    .record("catalog", "chats", Some(&c.id), None)
                    .map(|r| members_stale(&r.data, now()))
                    .unwrap_or(true);
                if stale {
                    if let Err(error) = self.refresh_chat_members(&c).await {
                        failures.push(error.message);
                    }
                }
            }
        }
        let mut calendars = Vec::new();
        let mut chats = Vec::new();
        let mut all_chats = false;
        let mut mail = false;
        let sync_days = {
            let repo = self.repo()?;
            for w in repo
                .workspaces()?
                .into_iter()
                .filter(|w| !w.archived && w.connection_id.as_deref() == Some(&c.id))
            {
                calendars.extend(repo.workspace_calendars(&w, &c.id));
                if super::repository::sources_all(&w.sources) {
                    all_chats = true;
                    mail = true;
                } else {
                    if let Some(ids) = w.sources["chats"].as_array() {
                        chats.extend(ids.iter().filter_map(Value::as_str).map(String::from));
                    }
                    mail |= w.sources["mail"].as_bool().unwrap_or(false);
                }
            }
            repo.settings()?.sync_days
        };
        let mut seen = std::collections::HashSet::new();
        calendars.retain(|cal| seen.insert(cal.clone()));
        chats.sort();
        chats.dedup();
        let (mut calendars_tried, mut calendars_done) = (0, 0);
        let mut calendar_failure: Option<String> = None;
        for cal in calendars.into_iter().take(30) {
            if !permitted(&c, "calendar") {
                break;
            }
            let key = format!("{}:{cal}", c.id);
            let recent = !force
                && self
                    .calendar_refreshed
                    .lock()
                    .ok()
                    .and_then(|done| done.get(&key).copied())
                    .is_some_and(|at| now() - at < CALENDAR_REFRESH_SECONDS);
            if recent {
                continue;
            }
            calendars_tried += 1;
            match self.sync_calendar(&c, &cal, None).await {
                Ok(()) => {
                    calendars_done += 1;
                    if let Ok(mut done) = self.calendar_refreshed.lock() {
                        done.insert(key, now());
                    }
                }
                Err(e) if e.code == "cancelled" => failures.push(e.message),
                Err(e) => {
                    calendar_failure.get_or_insert(e.message);
                }
            }
        }
        // A single shared or removed calendar (403/404) must not mark every round partial.
        if calendars_tried > 0 && calendars_done == 0 {
            if let Some(message) = calendar_failure {
                failures.push(message);
            }
        }
        if mail && permitted(&c, "mail") {
            for folder in ["inbox", "sentitems"] {
                if let Err(e) = self.sync_mail(&c, folder).await {
                    failures.push(e.message);
                }
            }
        }
        if permitted(&c, "chats") {
            let window_start = teams_window_start(sync_days, now());
            let catalog = self
                .repo()?
                .record("catalog", "chats", Some(&c.id), None)
                .map(|r| r.data)
                .unwrap_or(Value::Null);
            let mut fetched = 0;
            for (chat_id, chat) in chat_candidates(&catalog, all_chats, &chats, window_start) {
                if fetched >= CHAT_SYNC_LIMIT {
                    break;
                }
                let preview = chat["lastMessagePreview"]["id"].as_str().unwrap_or("");
                // Versioned key: older cached chat messages omitted `[image]` / `pictures` / emoji normalization.
                let cursor_key = format!("chat-v2:{chat_id}");
                let raw_cursor = self.repo()?.cursor(&c.id, &cursor_key)?;
                if raw_cursor.is_none() {
                    self.repo()?
                        .clear_cursor(&c.id, &format!("chat:{chat_id}"))?;
                }
                let cursor = raw_cursor.and_then(|v| parse_chat_cursor(&v));
                if !preview.is_empty() && cursor.as_ref().is_some_and(|(seen, _)| seen == preview) {
                    continue;
                }
                fetched += 1;
                let max_seen = cursor.and_then(|(_, max)| max);
                if let Err(e) = self
                    .sync_chat(&c, &chat_id, &chat, max_seen, window_start)
                    .await
                {
                    failures.push(e.message);
                }
            }
        }
        if permitted(&c, "channels") {
            let watched = self.channels_to_watch(&c, force).await?.pairs;
            if !watched.is_empty() {
                let window_start = teams_window_start(sync_days, now());
                let since_iso = rfc3339(window_start)?;
                if let Err(e) = self.sync_watched_channels(&c, &watched, &since_iso).await {
                    failures.push(e.message);
                }
            }
        }
        // Best effort: profile and photo never mark a round partial.
        if c.proxy_addresses.is_none() || c.profile_at.is_none_or(|at| now() - at > 86400) {
            let _ = self.refresh_profile(&c).await;
        }
        {
            let mut repo = self.repo()?;
            repo.validate_claim(&c)?;
            repo.check_policy(None, Some(&c.id), &policy)?;
            let mut current = repo.connection(&c.id)?;
            current.sync_error = (!failures.is_empty()).then(|| failures.join(" "));
            if failures.is_empty() {
                current.last_sync = Some(now());
            }
            repo.save_connection(&current)?;
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(WorkspaceError::new("sync_partial","Some sources could not refresh. Last successful data is retained; see Microsoft settings."))
        }
    }
    async fn refresh_profile(&self, c: &Connection) -> Result<()> {
        let me = self.graph_get(c, &endpoint(PROFILE_PATH)).await?;
        if me["id"].as_str() != Some(c.user_id.as_str()) {
            return Err(WorkspaceError::new(
                "provider",
                "Microsoft returned a different profile.",
            ));
        }
        let photo = {
            let token = self.access(c).await?;
            fetch_photo(&token).await
        };
        let mut repo = self.repo()?;
        repo.validate_claim(c)?;
        let mut current = repo.connection(&c.id)?;
        check_connection(&current, c)?;
        apply_profile(&mut current, &me);
        if let Ok(photo) = photo {
            current.photo = photo;
        }
        repo.save_connection(&current)
    }
    pub async fn discover_chats(&self, c: &Connection, more: bool) -> Result<()> {
        if !permitted(c, "chats") {
            return Err(WorkspaceError::new(
                "permission_required",
                "Enable Teams read access first.",
            ));
        }
        let previous = self
            .repo()?
            .record("catalog", "chats", Some(&c.id), None)
            .ok();
        let url = if more {
            if previous.as_ref().is_none_or(|r| r.data["hasMore"] != true) {
                return Ok(());
            }
            self.repo()?
                .cursor(&c.id, "catalog:chats")?
                .ok_or_else(|| {
                    WorkspaceError::new(
                        "provider",
                        "Refresh Teams source discovery before loading more.",
                    )
                })?
        } else {
            endpoint(CHAT_DISCOVERY)
        };
        let page = self.graph_get(c, &url).await?;
        let incoming = page["value"].as_array().ok_or_else(|| {
            WorkspaceError::new(
                "provider",
                "Microsoft returned an incomplete Teams source list.",
            )
        })?;
        let mut data = previous.map(|r| r.data).unwrap_or_else(|| json!({}));
        let values = merge_chats(
            data["values"].as_array().cloned().unwrap_or_default(),
            incoming,
            false,
        );
        if values.len() > 20000 {
            return Err(WorkspaceError::new(
                "provider",
                "Teams source discovery exceeded its local limit.",
            ));
        }
        let next = page["@odata.nextLink"].as_str();
        if let Some(url) = next {
            validate_graph_url(url)?;
        }
        data["values"] = values.into();
        data["hasMore"] = next.is_some().into();
        self.repo()?
            .commit_chat_catalog(c, &chat_catalog(c, data), next)
    }
    /// Members come from a separate `$expand=members` read: Graph cannot expand both at once.
    async fn refresh_chat_members(&self, c: &Connection) -> Result<()> {
        let page = self
            .graph_reads
            .get(self, c, &endpoint(CHAT_MEMBERS))
            .await?;
        let incoming = page["value"].as_array().ok_or_else(|| {
            WorkspaceError::new(
                "provider",
                "Microsoft returned an incomplete Teams member list.",
            )
        })?;
        let (previous, cursor) = {
            let repo = self.repo()?;
            (
                repo.record("catalog", "chats", Some(&c.id), None).ok(),
                repo.cursor(&c.id, "catalog:chats")?,
            )
        };
        let mut data = previous
            .map(|r| r.data)
            .unwrap_or_else(|| json!({"hasMore":false}));
        let at = now();
        let incoming: Vec<Value> = incoming
            .iter()
            .map(|chat| {
                let mut chat = chat.clone();
                chat["memberVerdict"] = member_verdict(&chat, at);
                chat
            })
            .collect();
        let mut values = merge_chats(
            data["values"].as_array().cloned().unwrap_or_default(),
            &incoming,
            true,
        );
        // Recent chats Microsoft returned without members must not retrigger a refresh every round.
        for chat in values.iter_mut().take(50) {
            if !chat["members"].is_array() {
                chat["members"] = json!([]);
            }
        }
        data["values"] = values.into();
        data["membersAt"] = now().into();
        self.repo()?
            .commit_chat_catalog(c, &chat_catalog(c, data), cursor.as_deref())
    }
    async fn pages(
        &self,
        c: &Connection,
        url: String,
    ) -> Result<(Vec<Value>, Vec<String>, Option<String>)> {
        let mut next = Some(url);
        let mut values = Vec::new();
        let mut removed = Vec::new();
        let mut delta = None;
        let mut seen = std::collections::HashSet::new();
        while let Some(url) = next {
            if !seen.insert(url.clone()) || seen.len() > 200 {
                return Err(WorkspaceError::new(
                    "provider",
                    "The resource exceeds this refresh limit. Narrow selected sources.",
                ));
            }
            let page = self.graph_get(c, &url).await?;
            let items = page["value"].as_array().ok_or_else(|| {
                WorkspaceError::new(
                    "provider",
                    "Microsoft returned an incomplete resource page.",
                )
            })?;
            for item in items {
                if item.get("@removed").is_some() {
                    if let Some(id) = item["id"].as_str() {
                        removed.push(id.into());
                    }
                } else {
                    values.push(item.clone());
                }
            }
            if values.len() > 20000 {
                return Err(WorkspaceError::new(
                    "provider",
                    "The selected resource is too large. Narrow the date window.",
                ));
            }
            next = page["@odata.nextLink"].as_str().map(String::from);
            delta = page["@odata.deltaLink"]
                .as_str()
                .map(String::from)
                .or(delta);
        }
        Ok((values, removed, delta))
    }
    pub async fn sync_calendar(
        &self,
        c: &Connection,
        cal: &str,
        window: Option<(i64, i64)>,
    ) -> Result<()> {
        if !permitted(c, "calendar") {
            return Err(WorkspaceError::new(
                "permission_required",
                "Calendar reads are disabled.",
            ));
        }
        let (start_at, end_at) = match window {
            Some(w) => w,
            None => sync_window(now())
                .ok_or_else(|| WorkspaceError::new("validation", "Invalid calendar date."))?,
        };
        let start = chrono::DateTime::from_timestamp(start_at, 0)
            .ok_or_else(|| WorkspaceError::new("validation", "Invalid date."))?
            .to_rfc3339();
        let end = chrono::DateTime::from_timestamp(end_at, 0)
            .ok_or_else(|| WorkspaceError::new("validation", "Invalid date."))?
            .to_rfc3339();
        let source = format!("calendar:{cal}");
        // CalendarView gives complete occurrence metadata with bounded payloads, including recurring exceptions.
        let fields="id,subject,start,end,isAllDay,isCancelled,originalStartTimeZone,originalEndTimeZone,location,organizer,webLink,onlineMeeting,bodyPreview,changeKey,type,seriesMasterId,attendees,showAs,responseStatus,isOnlineMeeting,onlineMeetingProvider,categories,importance,isOrganizer,sensitivity";
        let url=format!("{GRAPH}/me/calendars/{}/calendarView?startDateTime={}&endDateTime={}&$top=50&$select={fields}",segment(cal),segment(&start),segment(&end));
        let (items, _, _) = self.pages(c, url).await?;
        let records = items
            .into_iter()
            .map(|item| normalize_event(&c.id, &source, item))
            .collect::<Vec<_>>();
        self.repo()?.commit_calendar_round(
            c,
            &source,
            &records,
            &[],
            super::repository::CalendarRound {
                window: (start_at, end_at),
                full: true,
                cursor_key: &format!("calendarView-v2:{source}:{start_at}:{end_at}"),
                cursor: None,
            },
        )
    }
    async fn sync_mail(&self, c: &Connection, folder: &str) -> Result<()> {
        let source = format!("mail:{folder}");
        // Versioned key: an older delta link would keep omitting the newly selected fields.
        let cursor_key = format!("mail-v2:{folder}");
        let since_at = now() - 86400 * self.repo()?.settings()?.sync_days;
        let previous = self.repo()?.cursor(&c.id, &cursor_key)?;
        if previous.is_none() {
            self.repo()?.clear_cursor(&c.id, &source)?;
        }
        let since = chrono::DateTime::from_timestamp(since_at, 0)
            .ok_or_else(|| WorkspaceError::new("validation", "Invalid sync date."))?
            .to_rfc3339();
        let url=previous.clone().unwrap_or_else(||format!("{GRAPH}/me/mailFolders/{folder}/messages/delta?$top=100&$filter=receivedDateTime%20ge%20{}&$select=id,changeKey,lastModifiedDateTime,subject,bodyPreview,from,toRecipients,ccRecipients,replyTo,receivedDateTime,sentDateTime,conversationId,isRead,webLink,internetMessageId,importance,hasAttachments,flag",segment(&since)));
        let round = self.pages(c, url).await;
        let (items, removed, cursor) = match round {
            Err(e) if e.code == "resync" => {
                self.repo()?.clear_cursor(&c.id, &cursor_key)?;
                return Err(e);
            }
            other => other?,
        };
        let records: Vec<_> = items
            .into_iter()
            .filter(|v| {
                timestamp(
                    v["receivedDateTime"]
                        .as_str()
                        .or(v["sentDateTime"].as_str())
                        .unwrap_or(""),
                ) >= since_at
            })
            .map(|v| normalize_mail(&c.id, &source, v, &c.email))
            .collect();
        let removed: Vec<_> = removed
            .iter()
            .map(|id| canonical_id(&source, "message", id))
            .collect();
        self.repo()?.commit_keyed_sync(
            c,
            &source,
            &records,
            &removed,
            cursor.as_deref(),
            previous.is_none(),
            &cursor_key,
        )
    }
    /// Incremental chat read: from the stored high-water mark (less a minute of skew) or the
    /// window start. The cursor `{previewId}|{maxLastModifiedDateTime}` lets unchanged chats skip.
    async fn sync_chat(
        &self,
        c: &Connection,
        chat_id: &str,
        chat: &Value,
        max_seen: Option<i64>,
        window_start: i64,
    ) -> Result<()> {
        let source = format!("chat:{chat_id}");
        let cursor_key = format!("chat-v2:{chat_id}");
        let since_at = max_seen.map_or(window_start, |max| (max - 60).max(window_start));
        let since = rfc3339(since_at)?;
        let url=format!("{GRAPH}/chats/{}/messages?$top={CHAT_KEEP_MESSAGES}&$orderby=lastModifiedDateTime%20desc&$filter=lastModifiedDateTime%20gt%20{}",segment(chat_id),segment(&since));
        // Newest page only: older messages beyond the kept tail are never shown.
        let page = self.graph_get(c, &url).await?;
        let items = page["value"].as_array().cloned().ok_or_else(|| {
            WorkspaceError::new("provider", "Microsoft returned an incomplete Teams page.")
        })?;
        let removed: Vec<String> = Vec::new();
        let (records, newest) = chat_records(&c.id, &source, items, &c.user_id, chat);
        let removed: Vec<_> = removed
            .iter()
            .map(|id| canonical_id(&source, "message", id))
            .collect();
        let cursor = chat_cursor(
            chat["lastMessagePreview"]["id"].as_str().unwrap_or(""),
            newest.max(max_seen),
        );
        let mut repo = self.repo()?;
        repo.commit_keyed_sync(
            c,
            &source,
            &records,
            &removed,
            Some(&cursor),
            true,
            &cursor_key,
        )?;
        repo.prune_chat_messages(Some(&source), CHAT_KEEP_MESSAGES)?;
        Ok(())
    }
    /// A chat's own messages written since `since`, oldest first, read page by page from
    /// Microsoft (the Inbox keeps only a chat's newest messages). At most `max_pages` pages of
    /// 50; the flag says older messages of the period were left unread. System events and
    /// deleted messages are left out. Nothing is stored.
    pub(in crate::workspace) async fn chat_messages_since(
        &self,
        c: &Connection,
        chat_id: &str,
        since: i64,
        max_pages: usize,
    ) -> Result<(Vec<Value>, bool)> {
        let mut url = Some(format!(
            "{GRAPH}/chats/{}/messages?$top=50&$orderby=lastModifiedDateTime%20desc&$filter=lastModifiedDateTime%20gt%20{}",
            segment(chat_id),
            segment(&rfc3339(since)?)
        ));
        let mut out = Vec::new();
        let mut pages = 0;
        while let Some(next) = url.take() {
            if pages == max_pages {
                url = Some(next);
                break;
            }
            pages += 1;
            let page = self.graph_reads.get(self, c, &next).await?;
            let items = page["value"].as_array().ok_or_else(|| {
                WorkspaceError::new("provider", "Microsoft returned an incomplete Teams page.")
            })?;
            out.extend(
                items
                    .iter()
                    .filter(|m| {
                        m["messageType"].as_str().unwrap_or("message") == "message"
                            && m["deletedDateTime"].is_null()
                            && timestamp(m["createdDateTime"].as_str().unwrap_or("")) >= since
                    })
                    .cloned(),
            );
            url = page["@odata.nextLink"].as_str().map(String::from);
        }
        out.sort_by_key(|m| timestamp(m["createdDateTime"].as_str().unwrap_or("")));
        Ok((out, url.is_some()))
    }

    /// One Teams channel's messages written since `since`, oldest first: roots and replies, each
    /// with `replyToId` (the root's id on a reply). A root written before the period that got a
    /// reply inside it comes along with `"context": true`. Roots are read newest first, 50 a
    /// page, with one replies read per visited root; at most `max_calls` reads and the newest
    /// `max_messages` messages. The second value says why the read stopped early: `"calls"` when
    /// roots were left unvisited, `"cap"` when older messages were dropped. System events and
    /// deleted messages are left out. Nothing is stored.
    pub(in crate::workspace) async fn channel_messages_since(
        &self,
        c: &Connection,
        team: &str,
        channel: &str,
        since: i64,
        max_calls: usize,
        max_messages: usize,
    ) -> Result<(Vec<Value>, Option<&'static str>)> {
        self.channel_messages_in_period(
            c,
            team,
            channel,
            since,
            max_calls,
            max_messages,
            ROOT_BUMPED_BY_REPLY,
        )
        .await
    }

    /// [`Core::channel_messages_since`] with the bump assumption passed in. With `root_bumped`
    /// only roots modified in the period are visited and paging stops at a page without one;
    /// without it every root is visited until the budget is spent.
    #[allow(clippy::too_many_arguments)]
    async fn channel_messages_in_period(
        &self,
        c: &Connection,
        team: &str,
        channel: &str,
        since: i64,
        max_calls: usize,
        max_messages: usize,
        root_bumped: bool,
    ) -> Result<(Vec<Value>, Option<&'static str>)> {
        let written = |m: &Value| timestamp(m["createdDateTime"].as_str().unwrap_or(""));
        let kept = |m: &Value| {
            m["messageType"].as_str().unwrap_or("message") == "message"
                && m["deletedDateTime"].is_null()
        };
        let mut url = Some(endpoint(&format!(
            "/teams/{}/channels/{}/messages?$top=50",
            segment(team),
            segment(channel)
        )));
        let mut calls = 0;
        let mut stopped = None;
        let mut out: Vec<Value> = Vec::new();
        while let Some(next) = url.take() {
            if calls == max_calls {
                stopped = Some("calls");
                break;
            }
            validate_graph_url(&next)?;
            calls += 1;
            let page = self.graph_reads.get(self, c, &next).await?;
            let roots = page["value"].as_array().ok_or_else(|| {
                WorkspaceError::new("provider", "Microsoft returned an incomplete Teams page.")
            })?;
            let mut recent_root = false;
            for root in roots {
                if root["messageType"].as_str().unwrap_or("message") != "message" {
                    continue;
                }
                let Some(root_id) = root["id"].as_str().filter(|id| !id.is_empty()) else {
                    continue;
                };
                let modified = timestamp(
                    root["lastModifiedDateTime"]
                        .as_str()
                        .or(root["createdDateTime"].as_str())
                        .unwrap_or(""),
                );
                let recent = modified >= since || written(root) >= since;
                recent_root |= recent;
                let mut replies: Vec<Value> = Vec::new();
                // Every page of the thread's replies, within the call budget.
                let mut replies_url = ((recent || !root_bumped) && stopped.is_none()).then(|| {
                    endpoint(&format!(
                        "/teams/{}/channels/{}/messages/{}/replies?$top=50",
                        segment(team),
                        segment(channel),
                        segment(root_id)
                    ))
                });
                while let Some(next) = replies_url.take() {
                    if calls == max_calls {
                        stopped = Some("calls");
                        break;
                    }
                    validate_graph_url(&next)?;
                    calls += 1;
                    let page = self.graph_reads.get(self, c, &next).await?;
                    replies.extend(
                        page["value"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|r| kept(r) && written(r) >= since)
                            .cloned()
                            .map(|mut r| {
                                r["replyToId"] = json!(root_id);
                                r
                            }),
                    );
                    replies_url = page["@odata.nextLink"].as_str().map(String::from);
                }
                if kept(root) && (written(root) >= since || !replies.is_empty()) {
                    let mut root = root.clone();
                    if written(&root) < since {
                        root["context"] = json!(true);
                    }
                    out.push(root);
                }
                out.extend(replies);
            }
            if stopped.is_some() || (root_bumped && !recent_root) {
                break;
            }
            url = page["@odata.nextLink"].as_str().map(String::from);
        }
        out.sort_by_key(written);
        let in_period = out.iter().filter(|m| m["context"] != json!(true)).count();
        if in_period > max_messages {
            let mut drop = in_period - max_messages;
            out.retain(|m| {
                if drop == 0 || m["context"] == json!(true) {
                    return true;
                }
                drop -= 1;
                false
            });
            let answered: std::collections::HashSet<String> = out
                .iter()
                .filter_map(|m| m["replyToId"].as_str().map(String::from))
                .collect();
            out.retain(|m| {
                m["context"] != json!(true)
                    || m["id"].as_str().is_some_and(|id| answered.contains(id))
            });
            stopped = stopped.or(Some("cap"));
        }
        Ok((out, stopped))
    }

    /// Finds the account's Teams channels for a sync round that has none: at once on a manual
    /// sync, else not again until [`CHANNEL_DISCOVERY_RETRY`] after a failure (a joined-teams
    /// read and one per team, which would fail the same way every round). A failure is logged
    /// when it starts, not on each retry.
    pub(super) async fn discover_channels_when_due(&self, c: &Connection, force: bool) {
        let failed_at = self
            .channel_discovery_failed
            .lock()
            .ok()
            .and_then(|failed| failed.get(&c.id).copied());
        if !force && failed_at.is_some_and(|at| now() - at < CHANNEL_DISCOVERY_RETRY) {
            return;
        }
        let result = self.discover_teams_channels(c).await;
        let Ok(mut failed) = self.channel_discovery_failed.lock() else {
            return;
        };
        match result {
            Ok(_) => {
                failed.remove(&c.id);
            }
            Err(e) => {
                if failed.insert(c.id.clone(), now()).is_none() {
                    log::warn!(
                        "workspace: Teams channels could not be listed ({}): {}",
                        e.code,
                        e.message
                    );
                }
            }
        }
    }

    /// The channels a sync round watches. Lists the account's Teams channels first when the
    /// catalog is missing and a channel is watched or a trigger needs it, or when an enabled
    /// trigger resolves names through it and it is older than [`CHANNEL_CATALOG_MAX_AGE`]; then
    /// resolves again, so a new match syncs in this round. A refresh of an existing catalog
    /// queues one notification per channel it added to a flow's matches.
    pub(super) async fn channels_to_watch(&self, c: &Connection, force: bool) -> Result<Watched> {
        let watched = watched_channels_for_connection(&*self.repo()?, &c.id)?;
        let prior = self
            .repo()?
            .record("catalog", "channels", Some(&c.id), None)
            .ok();
        let due = match &prior {
            None => watched.needs_catalog || !watched.pairs.is_empty(),
            Some(rec) => watched.needs_catalog && now() - rec.updated_at > CHANNEL_CATALOG_MAX_AGE,
        };
        if !due {
            return Ok(watched);
        }
        let before = rule_matches(&*self.repo()?, &c.id)?;
        self.discover_channels_when_due(c, force).await;
        self.announce_new_matches(c, prior.as_ref(), &before)?;
        watched_channels_for_connection(&*self.repo()?, &c.id)
    }

    /// The flow editor's refresh: lists the account's Teams channels now and, like a sync
    /// round's refresh, announces each channel it added to a flow's matches.
    pub async fn refresh_channel_catalog(&self, c: &Connection) -> Result<Value> {
        let prior = self
            .repo()?
            .record("catalog", "channels", Some(&c.id), None)
            .ok();
        let before = rule_matches(&*self.repo()?, &c.id)?;
        let catalog = self.discover_teams_channels(c).await?;
        self.announce_new_matches(c, prior.as_ref(), &before)?;
        Ok(catalog)
    }

    /// After a refresh of an existing catalog (`prior`), queues one notification per channel it
    /// added to a flow's matches (`before` the refresh). A first catalog is not news.
    fn announce_new_matches(
        &self,
        c: &Connection,
        prior: Option<&Record>,
        before: &[RuleMatches],
    ) -> Result<()> {
        let mut repo = self.repo()?;
        if let (Some(prior), Ok(current)) =
            (prior, repo.record("catalog", "channels", Some(&c.id), None))
        {
            if current.revision != prior.revision {
                let after = rule_matches(&repo, &c.id)?;
                queue_new_match_notifications(&mut repo, before, &after, &current.data)?;
            }
        }
        Ok(())
    }

    /// Records on the stored connection that Microsoft refused Teams channel access, or clears it.
    /// Only a connection that turned channels on can be refused; a failed save is logged, since the
    /// listing's own result is what the caller acts on.
    fn store_channel_refusal(&self, c: &Connection, refused: bool) {
        let apply = || -> Result<()> {
            let mut repo = self.repo()?;
            let mut stored = repo.connection(&c.id)?;
            if refused && !stored.enabled.iter().any(|s| s == "channels") {
                return Ok(());
            }
            let has = stored.refused.iter().any(|s| s == "channels");
            if has == refused {
                return Ok(());
            }
            stored.refused.retain(|s| s != "channels");
            if refused {
                stored.refused.push("channels".into());
            }
            repo.save_connection(&stored)
        };
        if let Err(e) = apply() {
            log::warn!(
                "workspace: channel refusal not stored ({}): {}",
                e.code,
                e.message
            );
        }
    }

    pub async fn discover_teams_channels(&self, c: &Connection) -> Result<Value> {
        if !permitted(c, "channels") {
            return Err(WorkspaceError::new(
                "permission_required",
                "Enable Teams channel read access first.",
            ));
        }
        let joined_url = endpoint("/me/joinedTeams");
        validate_graph_url(&joined_url)?;
        let teams_raw = match self.graph_reads.get(self, c, &joined_url).await {
            Ok(page) => page["value"].as_array().cloned().ok_or_else(|| {
                WorkspaceError::new(
                    "provider",
                    "Microsoft returned an incomplete joined Teams list.",
                )
            })?,
            Err(e) if e.code == "permission_required" => {
                let member_url = endpoint("/me/memberOf");
                validate_graph_url(&member_url)?;
                let incomplete = || {
                    WorkspaceError::new(
                        "provider",
                        "Microsoft returned an incomplete group membership list.",
                    )
                };
                // Every page: teams are mixed with all the account's other groups.
                let mut items: Vec<Value> = Vec::new();
                let mut next = Some(member_url);
                let mut pages = 0;
                while let Some(url) = next.take() {
                    pages += 1;
                    if pages > MEMBER_PAGES_MAX {
                        return Err(incomplete());
                    }
                    let page = match self.graph_reads.get(self, c, &url).await {
                        Ok(page) => page,
                        Err(e) => {
                            if e.code == "permission_required" {
                                self.store_channel_refusal(c, true);
                            }
                            return Err(e);
                        }
                    };
                    items.extend(page["value"].as_array().ok_or_else(incomplete)?.clone());
                    if let Some(link) = page["@odata.nextLink"].as_str() {
                        validate_graph_url(link)?;
                        next = Some(link.to_string());
                    }
                }
                items
                    .iter()
                    .filter(|item| {
                        item["resourceProvisioningOptions"]
                            .as_array()
                            .is_some_and(|opts| opts.iter().any(|o| o.as_str() == Some("Team")))
                    })
                    .cloned()
                    .collect()
            }
            Err(e) => return Err(e),
        };

        self.store_channel_refusal(c, false);
        // A team whose channel list fails keeps what the last catalog had for it.
        let prior = self
            .repo()?
            .record("catalog", "channels", Some(&c.id), None)
            .map(|r| r.data)
            .unwrap_or(Value::Null);
        let mut values = Vec::new();
        let mut teams = Vec::new();
        let mut tried = 0usize;
        let mut succeeded = 0usize;
        let mut first_error: Option<WorkspaceError> = None;

        for team in teams_raw.into_iter().take(100) {
            let Some(team_id) = team["id"].as_str().filter(|id| !id.is_empty()) else {
                continue;
            };
            let team_name = team["displayName"]
                .as_str()
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .unwrap_or("Teams");
            let chan_url = endpoint(&format!(
                "/teams/{}/channels?$select=id,displayName,membershipType",
                segment(team_id)
            ));
            validate_graph_url(&chan_url)?;
            tried += 1;
            let page = match self.graph_reads.get(self, c, &chan_url).await {
                Ok(page) => page,
                Err(e)
                    if matches!(
                        e.code.as_str(),
                        "cancelled" | "needs_login" | "throttled" | "offline" | "unknown_outcome"
                    ) =>
                {
                    return Err(e);
                }
                Err(e) => {
                    first_error.get_or_insert(e);
                    let of_team = |list: &Value, key: &str| -> Vec<Value> {
                        list.as_array()
                            .into_iter()
                            .flatten()
                            .filter(|v| v[key].as_str() == Some(team_id))
                            .cloned()
                            .collect()
                    };
                    values.extend(of_team(&prior["values"], "teamId"));
                    teams.extend(of_team(&prior["teams"], "id"));
                    continue;
                }
            };
            succeeded += 1;
            let raw_channels = page["value"].as_array().cloned().unwrap_or_default();
            let mut team_channels = Vec::new();
            for ch in raw_channels {
                let Some(channel_id) = ch["id"].as_str().filter(|id| !id.is_empty()) else {
                    continue;
                };
                let channel_name = ch["displayName"]
                    .as_str()
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                    .unwrap_or("General");
                let membership = ch["membershipType"].clone();
                values.push(json!({
                    "id": format!("{team_id}:{channel_id}"),
                    "teamId": team_id,
                    "channelId": channel_id,
                    "teamName": team_name,
                    "channelName": channel_name,
                    "displayName": channel_name,
                    "membershipType": membership,
                    "tenantId": team["tenantId"],
                    "label": format!("{team_name} · #{channel_name}"),
                }));
                team_channels.push(json!({
                    "id": channel_id,
                    "displayName": channel_name,
                    "membershipType": ch["membershipType"],
                }));
            }
            teams.push(json!({
                "id": team_id,
                "displayName": team_name,
                "tenantId": team["tenantId"],
                "channels": team_channels,
            }));
        }

        if tried > 0 && succeeded == 0 {
            if let Some(err) = first_error {
                return Err(err);
            }
        }

        let data = json!({
            "values": values,
            "teams": teams,
        });
        let catalog = Record {
            id: "channels".into(),
            kind: "catalog".into(),
            connection_id: Some(c.id.clone()),
            workspace_id: None,
            source: "catalog".into(),
            revision: id(),
            updated_at: now(),
            data: data.clone(),
        };
        self.repo()?
            .commit_sync(c, "catalog", &[catalog], &[], None, false)?;
        Ok(data)
    }

    pub async fn sync_watched_channels(
        &self,
        c: &Connection,
        watched: &[(String, String)],
        since_iso: &str,
    ) -> Result<usize> {
        if watched.is_empty() {
            return Ok(0);
        }
        if !permitted(c, "channels") {
            return Err(WorkspaceError::new(
                "permission_required",
                "Enable Teams channel read access first.",
            ));
        }
        let catalog = self
            .repo()?
            .record("catalog", "channels", Some(&c.id), None)
            .map(|r| r.data)
            .unwrap_or(Value::Null);
        let since_at = timestamp(since_iso);
        let mut seen_pairs = std::collections::HashSet::new();
        let mut synced = 0usize;
        let mut tried = 0usize;
        let mut succeeded = 0usize;
        let mut first_error: Option<WorkspaceError> = None;

        for (team_id, channel_id) in watched {
            let team_id = team_id.trim();
            let channel_id = channel_id.trim();
            if team_id.is_empty()
                || channel_id.is_empty()
                || team_id.contains('/')
                || channel_id.contains('/')
                || team_id.contains("..")
                || channel_id.contains("..")
                || !seen_pairs.insert((team_id.to_string(), channel_id.to_string()))
            {
                continue;
            }

            let root_url = channel_page_url(team_id, channel_id);
            validate_graph_url(&root_url)?;
            tried += 1;
            let page = match self.graph_reads.get(self, c, &root_url).await {
                Ok(page) => page,
                Err(e)
                    if matches!(
                        e.code.as_str(),
                        "cancelled" | "needs_login" | "throttled" | "offline" | "unknown_outcome"
                    ) =>
                {
                    return Err(e);
                }
                Err(e) => {
                    first_error.get_or_insert(e);
                    continue;
                }
            };
            let Some(mut roots) = page["value"].as_array().cloned() else {
                first_error.get_or_insert_with(incomplete_channel_page);
                continue;
            };
            succeeded += 1;

            // Posts that came without their replies: the thread is read, for a few per round.
            let bare = roots
                .iter_mut()
                .filter(|root| !root["replies"].is_array() && recent_thread(root, since_at));
            for root in bare.take(CHANNEL_THREAD_FETCHES) {
                let replies_url = endpoint(&format!(
                    "/teams/{}/channels/{}/messages/{}/replies?$top={CHAT_KEEP_MESSAGES}",
                    segment(team_id),
                    segment(channel_id),
                    segment(root["id"].as_str().unwrap_or(""))
                ));
                validate_graph_url(&replies_url)?;
                root["replies"] = match self.graph_reads.get(self, c, &replies_url).await {
                    Ok(reply_page) => reply_page["value"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .into(),
                    Err(e) if matches!(e.code.as_str(), "not_found" | "permission_required") => {
                        json!([])
                    }
                    Err(e) => return Err(e),
                };
            }

            let source = format!("channel:{team_id}:{channel_id}");
            let records =
                channel_thread_records(c, &catalog, team_id, channel_id, &roots, since_at);
            synced += records.len();
            let mut repo = self.repo()?;
            repo.commit_sync(c, &source, &records, &[], None, false)?;
            repo.prune_channel_messages(Some(&source), CHANNEL_KEEP_MESSAGES)?;
        }

        if tried > 0 && succeeded == 0 {
            if let Some(err) = first_error {
                return Err(err);
            }
        }

        Ok(synced)
    }
}

pub fn parse_callback(request: &str, state: &str) -> Result<String> {
    let first = request.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    if parts.next() != Some("GET") {
        return Err(WorkspaceError::new("auth", "Invalid callback method."));
    }
    let path = parts.next().unwrap_or("");
    if !path.starts_with("/?") || !matches!(parts.next(), Some("HTTP/1.1" | "HTTP/1.0")) {
        return Err(WorkspaceError::new("auth", "Invalid callback path."));
    }
    let pairs: Vec<_> =
        url::form_urlencoded::parse(path.trim_start_matches("/?").as_bytes()).collect();
    let states: Vec<_> = pairs.iter().filter(|(k, _)| k == "state").collect();
    if states.len() != 1 || !constant_equal(states[0].1.as_bytes(), state.as_bytes()) {
        return Err(WorkspaceError::new("auth", "Invalid sign-in state."));
    }
    if pairs.iter().any(|(k, _)| k == "error") {
        return Err(WorkspaceError::new(
            "auth_denied",
            "Microsoft sign-in was declined or needs administrator approval.",
        ));
    }
    let codes: Vec<_> = pairs.iter().filter(|(k, _)| k == "code").collect();
    if codes.len() != 1 || codes[0].1.is_empty() {
        return Err(WorkspaceError::new("auth", "Missing sign-in response."));
    }
    Ok(codes[0].1.to_string())
}
fn constant_equal(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |v, (a, b)| v | (a ^ b)) == 0
}
async fn token_request(tenant: &str, form: &[(&str, &str)]) -> Result<Token> {
    let response = client()?
        .post(format!("{}/token", authority(tenant)))
        .form(form)
        .send()
        .await
        .map_err(|_| WorkspaceError::new("offline", "Microsoft sign-in service is unavailable."))?;
    if !response.status().is_success() {
        return Err(WorkspaceError::new("needs_login","Microsoft authorization expired, was declined or requires organizational approval. Reconnect in Settings."));
    }
    response.json().await.map_err(|_| {
        WorkspaceError::new(
            "auth",
            "Microsoft returned an invalid authorization response.",
        )
    })
}
/// The most of Microsoft's own error text kept in a message.
const GRAPH_REASON_MAX: usize = 500;
/// Microsoft's `{"error":{"code","message"}}` as `"<code>: <message>"`, on one line and short.
fn graph_reason(bytes: &[u8]) -> Option<String> {
    let body: Value = serde_json::from_slice(bytes).ok()?;
    let part = |key: &str| {
        body["error"][key]
            .as_str()
            .map(|s| {
                s.chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect::<String>()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .filter(|s| !s.is_empty())
    };
    let reason = match (part("code"), part("message")) {
        (Some(code), Some(message)) => format!("{code}: {message}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => return None,
    };
    Some(reason.chars().take(GRAPH_REASON_MAX).collect())
}
/// The error for a status outside 2xx. A 401 or 403 says why in Microsoft's words (a tenant
/// that turned transcripts off says so); other bodies are never shown.
fn graph_error(status: u16, retry: &str, bytes: &[u8]) -> WorkspaceError {
    let code = match status {
        401 => "needs_login",
        403 => "permission_required",
        // Gone: a deleted transcript, a removed calendar.
        404 => "not_found",
        410 => "resync",
        429 => "throttled",
        _ => "provider",
    };
    let reason = matches!(status, 401 | 403)
        .then(|| graph_reason(bytes))
        .flatten();
    let mut error = WorkspaceError::new(
        code,
        reason.unwrap_or_else(|| {
            format!(
                "Microsoft returned {status}. {}",
                if code == "throttled" {
                    format!("Retry after at least {retry} seconds.")
                } else {
                    "Check connection permissions and retry.".into()
                }
            )
        }),
    );
    if code == "throttled" {
        error.retry_after = Some(retry.parse::<i64>().unwrap_or(60).clamp(1, 3600));
    }
    error
}
/// Turns a response's status, `Retry-After` and body into a read's answer.
pub(super) type Decoder<T> = fn(u16, &str, &[u8]) -> Result<T>;
pub(super) fn graph_response(status: u16, retry: &str, bytes: &[u8]) -> Result<Value> {
    if !(200..300).contains(&status) {
        return Err(graph_error(status, retry, bytes));
    }
    if status == 202 || status == 204 {
        return Ok(json!({"accepted":true}));
    }
    serde_json::from_slice(bytes)
        .map_err(|_| WorkspaceError::new("provider", "Microsoft returned invalid resource data."))
}
/// [`graph_response`] for a read whose answer is text: the same status mapping; text that is
/// not UTF-8 is a `provider` error.
pub(super) fn graph_text_response(status: u16, retry: &str, bytes: &[u8]) -> Result<String> {
    if !(200..300).contains(&status) {
        return Err(graph_error(status, retry, bytes));
    }
    String::from_utf8(bytes.to_vec())
        .map_err(|_| WorkspaceError::new("provider", "Microsoft returned text Connect can’t read."))
}
/// [`graph_response`] for a read whose answer is bytes: the same status mapping.
pub(super) fn graph_bytes_response(status: u16, retry: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    if !(200..300).contains(&status) {
        return Err(graph_error(status, retry, bytes));
    }
    Ok(bytes.to_vec())
}
/// A 401 or 403 body is read (a little of it) for Microsoft's reason.
const ERROR_BODY_MAX: usize = 64 * 1024;
/// The status, `Retry-After` and body of a response; a body over the page limit is refused.
async fn read_body(
    response: std::result::Result<reqwest::Response, reqwest::Error>,
) -> Result<(u16, String, Vec<u8>)> {
    let mut response = response.map_err(|error| {
        WorkspaceError::new(
            if error.is_timeout() {
                "unknown_outcome"
            } else {
                "offline"
            },
            "Microsoft request did not complete. Cached data is retained.",
        )
    })?;
    let status = response.status().as_u16();
    let retry = response
        .headers()
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("60")
        .to_string();
    let limit = match status {
        200..=299 if status != 202 && status != 204 => 16 * 1024 * 1024,
        401 | 403 => ERROR_BODY_MAX,
        _ => return Ok((status, retry, Vec::new())),
    };
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| WorkspaceError::new("offline", "Microsoft response was interrupted."))?
    {
        if bytes.len() + chunk.len() > limit {
            if limit == ERROR_BODY_MAX {
                // Only the reason was wanted; a huge error body has none worth showing.
                return Ok((status, retry, Vec::new()));
            }
            return Err(WorkspaceError::new(
                "provider",
                "Microsoft response exceeded the safe page limit.",
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((status, retry, bytes))
}
async fn read_json(
    response: std::result::Result<reqwest::Response, reqwest::Error>,
) -> Result<Value> {
    let (status, retry, bytes) = read_body(response).await?;
    graph_response(status, &retry, &bytes)
}

/// The window the regular sync refreshes a calendar in at `now` (unix seconds): from 7 days
/// before the first of this month (UTC) to 62 days after it.
pub fn sync_window(now: i64) -> Option<(i64, i64)> {
    use chrono::Datelike;
    let anchor = chrono::DateTime::from_timestamp(now, 0)?
        .date_naive()
        .with_day(1)?
        .and_hms_opt(0, 0, 0)?
        .and_utc()
        .timestamp();
    Some((anchor - 86400 * 7, anchor + 86400 * 62))
}

pub fn timestamp(v: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(v)
        .map(|d| d.timestamp())
        .unwrap_or(0)
}
pub fn plain_html(v: &str) -> String {
    let mut output = String::new();
    let mut tag: Option<String> = None;
    for ch in v.chars().take(100_000) {
        match (&mut tag, ch) {
            (None, '<') => tag = Some(String::new()),
            (Some(t), '>') => {
                // A Teams emoji is a tag: keep it as its character.
                if let Some(alt) = super::automations::chats::emoji_alt(t) {
                    output.push_str(&alt);
                }
                output.push(' ');
                tag = None;
            }
            (Some(t), c) => t.push(c),
            (None, c) => output.push(c),
        }
    }
    output
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
}
/// A Teams message's text with what it carries besides words, one line each, so a message that
/// is only a file or a card is not blank to the person or to Claude: `[file: name]`, `[card]`.
/// A quoted message (`messageReference`) is in the body's text already.
fn with_attachments(text: String, m: &Value) -> String {
    let lines: Vec<String> = m["attachments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let kind = a["contentType"].as_str().unwrap_or("");
            let name = a["name"].as_str().map(str::trim).filter(|n| !n.is_empty());
            match kind {
                "messageReference" => None,
                "reference" => Some(format!("[file: {}]", name.unwrap_or("attachment"))),
                k if k.contains(".card") => Some(match name {
                    Some(n) => format!("[card: {n}]"),
                    None => "[card]".into(),
                }),
                _ => Some(format!("[attachment: {}]", name.unwrap_or("file"))),
            }
        })
        .collect();
    if lines.is_empty() {
        // Only a picture Teams does not store with the message (a GIF, a sticker): say so. One it
        // stores is shown as a picture (`pictures::stored_pictures`).
        let html = m["body"]["content"].as_str().unwrap_or("");
        let lower_html = html.to_ascii_lowercase();
        if text.trim().is_empty()
            && lower_html.contains("<img")
            && !html.contains("/hostedContents/")
        {
            return "[image]".into();
        }
        return text;
    }
    let lines = lines.join("\n");
    if text.trim().is_empty() {
        lines
    } else {
        format!("{}\n{lines}", text.trim_end())
    }
}
pub fn canonical_id(source: &str, kind: &str, provider_id: &str) -> String {
    let scope = if source.starts_with("mail:") {
        "mail"
    } else {
        source
    };
    format!(
        "{:x}",
        Sha256::digest(format!("{kind}:{scope}:{provider_id}"))
    )
}
pub(super) fn check_connection(current: &Connection, expected: &Connection) -> Result<()> {
    if current.status != "connected"
        || current.generation != expected.generation
        || current.policy_revision != expected.policy_revision
    {
        return Err(WorkspaceError::new(
            "cancelled",
            "Microsoft access changed during the operation.",
        ));
    }
    Ok(())
}
pub(in crate::workspace) fn base_record(
    cid: &str,
    source: &str,
    kind: &str,
    item: &Value,
    mut data: Value,
) -> Record {
    data["providerId"] = item["id"].clone();
    Record {
        id: canonical_id(source, kind, item["id"].as_str().unwrap_or("")),
        kind: kind.into(),
        connection_id: Some(cid.into()),
        workspace_id: None,
        source: source.into(),
        revision: item["changeKey"]
            .as_str()
            .or(item["lastModifiedDateTime"].as_str())
            .unwrap_or(item["id"].as_str().unwrap_or(""))
            .into(),
        updated_at: now(),
        data,
    }
}
fn normalize_event(cid: &str, source: &str, v: Value) -> Record {
    let start = v["start"]["dateTime"].as_str().unwrap_or("");
    let end = v["end"]["dateTime"].as_str().unwrap_or("");
    let all_attendees = v["attendees"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    // Large meetings keep the first 50 people; attendeeCount carries the full size and
    // peopleCount the people among them all, rooms left out.
    let attendees: Vec<Value> = all_attendees
        .iter()
        .take(50)
        .map(|a| {
            json!({"name":a["emailAddress"]["name"],"address":a["emailAddress"]["address"],"type":a["type"],"response":a["status"]["response"]})
        })
        .collect();
    let mut record = base_record(
        cid,
        source,
        "event",
        &v,
        json!({"title":v["subject"],"start":if start.ends_with('Z'){start.to_string()}else{format!("{start}Z")},"end":if end.ends_with('Z'){end.to_string()}else{format!("{end}Z")},"originalTimeZone":v["originalStartTimeZone"],"allDay":v["isAllDay"],"cancelled":v["isCancelled"],"location":v["location"]["displayName"],"organizer":v["organizer"]["emailAddress"],"attendees":attendees,"attendeeCount":all_attendees.len(),"peopleCount":all_attendees.iter().filter(|a|a["type"]!="resource").count(),"showAs":v["showAs"],"response":v["responseStatus"]["response"],"isOnlineMeeting":v["isOnlineMeeting"]==true,"onlineProvider":v["onlineMeetingProvider"],"categories":v["categories"].as_array().cloned().unwrap_or_default(),"importance":v["importance"],"isOrganizer":v["isOrganizer"]==true,"private":v["sensitivity"]=="private","url":v["webLink"],"joinUrl":v["onlineMeeting"]["joinUrl"],"preview":v["bodyPreview"],"calendarId":source.trim_start_matches("calendar:"),"seriesId":v["seriesMasterId"]}),
    );
    if v["isAllDay"] == true {
        let original = v["originalStartTimeZone"].as_str().unwrap_or("UTC");
        let zone = original.parse::<chrono_tz::Tz>().ok().or_else(|| {
            original
                .parse::<windows_timezones::WindowsTimezone>()
                .ok()
                .and_then(|w| w.tzdb_id().parse::<chrono_tz::Tz>().ok())
        });
        for (key, value) in [("startDate", start), ("endDate", end)] {
            let utc = if value.ends_with('Z') {
                value.to_string()
            } else {
                format!("{value}Z")
            };
            record.data[key] = match (chrono::DateTime::parse_from_rfc3339(&utc), zone) {
                (Ok(dt), Some(zone)) => dt.with_timezone(&zone).date_naive().to_string().into(),
                _ => value.get(..10).unwrap_or(value).into(),
            };
        }
    }
    record
}
pub(in crate::workspace) fn normalize_mail(cid: &str, source: &str, v: Value, me: &str) -> Record {
    let from = &v["from"]["emailAddress"];
    let received = v["receivedDateTime"]
        .as_str()
        .or(v["sentDateTime"].as_str())
        .unwrap_or("");
    base_record(
        cid,
        source,
        "message",
        &v,
        json!({"channel":"mail","title":v["subject"],"text":v["bodyPreview"],"from":from["name"],"fromAddress":from["address"],"to":v["toRecipients"],"cc":v["ccRecipients"],"replyTo":v["replyTo"],"at":timestamp(received),"conversationId":v["conversationId"],"isMine":from["address"].as_str().is_some_and(|address|address.eq_ignore_ascii_case(me)),"url":v["webLink"],"isRead":v["isRead"],"importance":v["importance"],"hasAttachments":v["hasAttachments"]==true,"flagged":v["flag"]["flagStatus"]=="flagged"}),
    )
}
/// Chat name as Teams shows it: the topic, else the other people in a 1:1 or group chat.
pub(in crate::workspace) fn chat_title(chat: &Value, me: &str) -> String {
    if let Some(topic) = chat["topic"]
        .as_str()
        .map(str::trim)
        .filter(|t| !t.is_empty())
    {
        return topic.into();
    }
    if matches!(chat["chatType"].as_str(), Some("oneOnOne" | "group")) {
        let names: Vec<&str> = chat["members"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["userId"].as_str() != Some(me))
            .filter_map(|m| m["displayName"].as_str().map(str::trim))
            .filter(|name| !name.is_empty())
            .collect();
        if !names.is_empty() {
            return names.join(", ");
        }
    }
    "Teams chat".into()
}
pub(in crate::workspace) fn normalize_chat(
    cid: &str,
    source: &str,
    v: Value,
    me: &str,
    chat: &Value,
) -> Record {
    base_record(
        cid,
        source,
        "message",
        &v,
        json!({"channel":"chat","title":chat_title(chat, me),"chatType":chat["chatType"],"chatId":source.strip_prefix("chat:").unwrap_or(source),"text":with_attachments(plain_html(v["body"]["content"].as_str().unwrap_or("")), &v),"pictures":super::pictures::stored_pictures(&v, &super::pictures::PictureHome::chat(source.strip_prefix("chat:").unwrap_or(source), v["id"].as_str().unwrap_or(""))),"from":v["from"]["user"]["displayName"],"fromId":v["from"]["user"]["id"],"isMine":v["from"]["user"]["id"].as_str()==Some(me),"at":timestamp(v["createdDateTime"].as_str().unwrap_or("")),"conversationId":source,"mentionsMe":v["mentions"].as_array().is_some_and(|m|m.iter().any(|m|m["mentioned"]["user"]["id"].as_str()==Some(me))),"url":v["webUrl"],"deleted":!v["deletedDateTime"].is_null()}),
    )
}
/// The newest threads of a channel, each with its replies: one request a channel.
pub(in crate::workspace) fn channel_page_url(team_id: &str, channel_id: &str) -> String {
    endpoint(&format!(
        "/teams/{}/channels/{}/messages?$top=50&$expand=replies",
        segment(team_id),
        segment(channel_id)
    ))
}

pub(in crate::workspace) fn incomplete_channel_page() -> WorkspaceError {
    WorkspaceError::new(
        "provider",
        "Microsoft returned an incomplete Teams channel page.",
    )
}

/// Whether `m` is a person's message with an id, not a system event.
fn channel_post(m: &Value) -> bool {
    (m["messageType"].is_null() || m["messageType"] == "message")
        && m["id"].as_str().is_some_and(|id| !id.is_empty())
}

/// Whether a thread may hold something since `since_at`. Microsoft sends the replies with the
/// post; a thread whose replies are known is judged by them, so a new reply in an old thread is
/// read.
fn recent_thread(root: &Value, since_at: i64) -> bool {
    let at = |v: &Value| timestamp(v.as_str().unwrap_or(""));
    let created = at(&root["createdDateTime"]);
    let modified = root["lastModifiedDateTime"]
        .as_str()
        .map_or(created, timestamp);
    channel_post(root)
        && (root["replies"].is_array()
            || since_at <= 0
            || (created == 0 && modified == 0)
            || modified >= since_at
            || created >= since_at)
}

/// The message records of a channel page's threads (`roots`, with their `replies`): the replies
/// since `since_at` with the post they answer, and the posts since then. The newest
/// [`CHANNEL_KEEP_MESSAGES`], newest first: more would be pruned once stored and written again by
/// the next round.
pub(in crate::workspace) fn channel_thread_records(
    c: &Connection,
    catalog: &Value,
    team_id: &str,
    channel_id: &str,
    roots: &[Value],
    since_at: i64,
) -> Vec<Record> {
    let (team_name, channel_name) = channel_names_from_catalog(catalog, team_id, channel_id);
    let source = format!("channel:{team_id}:{channel_id}");
    let record = |m: &Value| {
        let mapped = map_channel_message(
            team_id,
            channel_id,
            &team_name,
            &channel_name,
            m,
            &c.user_id,
        );
        base_record(&c.id, &source, "message", m, mapped)
    };
    let mut records = Vec::new();
    for root in roots.iter().filter(|r| recent_thread(r, since_at)) {
        let replies: Vec<&Value> = root["replies"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|reply| channel_post(reply))
            .filter(|reply| {
                let at = timestamp(
                    reply["lastModifiedDateTime"]
                        .as_str()
                        .or(reply["createdDateTime"].as_str())
                        .unwrap_or(""),
                );
                since_at <= 0 || at == 0 || at >= since_at
            })
            .collect();
        let created = timestamp(root["createdDateTime"].as_str().unwrap_or(""));
        if since_at <= 0 || created == 0 || created >= since_at || !replies.is_empty() {
            records.push(record(root));
        }
        for reply in replies {
            let mut reply = reply.clone();
            if reply["replyToId"].as_str().is_none_or(|s| s.is_empty()) {
                reply["replyToId"] = root["id"].clone();
            }
            records.push(record(&reply));
        }
    }
    records.sort_by_key(|r| std::cmp::Reverse(r.data["at"].as_i64().unwrap_or(0)));
    records.truncate(CHANNEL_KEEP_MESSAGES as usize);
    records
}

pub fn map_channel_message(
    team_id: &str,
    channel_id: &str,
    team_name: &str,
    channel_name: &str,
    m: &Value,
    my_id: &str,
) -> Value {
    let root_id = m["replyToId"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| m["id"].as_str().filter(|s| !s.is_empty()))
        .unwrap_or("");
    let raw_body = m["body"]["content"].as_str().unwrap_or("");
    let text = with_attachments(
        if m["body"]["contentType"]
            .as_str()
            .is_some_and(|t| t.eq_ignore_ascii_case("text"))
        {
            raw_body.to_string()
        } else {
            plain_html(raw_body)
        },
        m,
    );
    let t_trim = team_name.trim();
    let c_trim = channel_name.trim();
    let title = match (!t_trim.is_empty(), !c_trim.is_empty()) {
        (true, true) => format!("{t_trim} · #{c_trim}"),
        (false, true) => format!("#{c_trim}"),
        (true, false) => t_trim.to_string(),
        (false, false) => "Teams channel".into(),
    };
    let from_name = m["from"]["user"]["displayName"]
        .as_str()
        .or_else(|| m["from"]["application"]["displayName"].as_str());
    let from_id = m["from"]["user"]["id"].clone();
    let is_mine = !my_id.is_empty() && m["from"]["user"]["id"].as_str() == Some(my_id);
    let mentions_me = !my_id.is_empty()
        && m["mentions"].as_array().is_some_and(|ms| {
            ms.iter()
                .any(|x| x["mentioned"]["user"]["id"].as_str() == Some(my_id))
        });
    json!({
        "providerId": m["id"],
        "channel": "chat",
        "chatKind": "team_channel",
        "chatType": "channel",
        "teamId": team_id,
        "channelId": channel_id,
        "teamName": team_name,
        "channelName": channel_name,
        "title": title,
        "subject": m["subject"],
        "replyToId": if root_id.is_empty() { Value::Null } else { Value::String(root_id.into()) },
        "conversationId": format!("channel:{team_id}:{channel_id}:{root_id}"),
        "text": text,
        "pictures": super::pictures::stored_pictures(
            m,
            &super::pictures::PictureHome::channel(
                team_id,
                channel_id,
                root_id,
                m["id"].as_str().unwrap_or(""),
            ),
        ),
        "from": from_name,
        "fromId": from_id,
        "isMine": is_mine,
        "at": timestamp(m["createdDateTime"].as_str().unwrap_or("")),
        "mentionsMe": mentions_me,
        "url": m["webUrl"],
        "deleted": !m["deletedDateTime"].is_null(),
    })
}
pub fn parse_channel_ref(value: &str) -> Option<(String, String)> {
    let (team_id, channel_id) = value.split_once(':')?;
    let team_id = team_id.trim();
    let channel_id = channel_id.trim();
    if team_id.is_empty()
        || channel_id.is_empty()
        || team_id.contains('/')
        || channel_id.contains('/')
        || team_id.contains("..")
        || channel_id.contains("..")
    {
        return None;
    }
    Some((team_id.to_string(), channel_id.to_string()))
}
/// Channels added by name rules, plain names, team-only entries and Inbox FYI reads, at most,
/// per account.
pub const MAX_RULE_CHANNELS: usize = 50;

/// The Teams channels a connection's sync watches.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Watched {
    /// Exact picks (Communication Rules targets and trigger picks), then additions up to the cap.
    pub pairs: Vec<(String, String)>,
    /// Whether an enabled trigger names channels the catalog must resolve.
    pub needs_catalog: bool,
    /// Additions dropped by [`MAX_RULE_CHANNELS`].
    pub over_cap: Vec<(String, String)>,
}

/// The connection's stored channel catalog, in its order; empty when there is none.
pub(super) fn catalog_channels(
    repo: &super::repository::Repository,
    cid: &str,
) -> Vec<super::automations::CatalogChannel> {
    let Ok(rec) = repo.record("catalog", "channels", Some(cid), None) else {
        return Vec::new();
    };
    rec.data["values"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            Some(super::automations::CatalogChannel {
                team_id: v["teamId"].as_str()?.to_string(),
                channel_id: v["channelId"].as_str()?.to_string(),
                name: v["channelName"]
                    .as_str()
                    .or_else(|| v["displayName"].as_str())
                    .unwrap_or("")
                    .to_string(),
                team_name: v["teamName"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// Exact picks of every enabled Communication Rule and automation first, then the channels
/// their name rules, plain names and team-only entries add, in record and catalog order, then
/// the read channels of relevance flows with "Also show in the Inbox" on, until
/// [`MAX_RULE_CHANNELS`] additions.
pub fn watched_channels_for_connection(
    repo: &super::repository::Repository,
    cid: &str,
) -> Result<Watched> {
    watched_channels_with(repo, cid, None)
}

/// [`watched_channels_for_connection`] as it would be with `draft` saved and switched on: it
/// stands in for the personal workspace's flow of its id, first, as a save makes it the newest.
pub(in crate::workspace) fn watched_channels_with(
    repo: &super::repository::Repository,
    cid: &str,
    draft: Option<&super::automations::Automation>,
) -> Result<Watched> {
    use super::automations::{Automation, ChannelSelector};
    let mut w = Watched::default();
    let mut automations = Vec::new();
    let on = repo.workflows_on();
    for ws in repo
        .workspaces()?
        .into_iter()
        .filter(|ws| !ws.archived && ws.connection_id.as_deref() == Some(cid))
    {
        for rule in repo.local_records(&ws.id, "comm_rule")? {
            if rule.data["enabled"] == false || rule.data["mode"].as_str() == Some("off") {
                continue;
            }
            if rule.data["targetKind"].as_str() == Some("channel") {
                let parsed = rule.data["targetRef"]
                    .as_str()
                    .and_then(parse_channel_ref)
                    .or_else(|| {
                        let t = rule.data["teamId"].as_str()?;
                        let ch = rule.data["channelId"].as_str()?;
                        parse_channel_ref(&format!("{t}:{ch}"))
                    });
                if let Some(pair) = parsed.filter(|p| !w.pairs.contains(p)) {
                    w.pairs.push(pair);
                }
            }
        }
        let draft = draft.filter(|_| ws.id == "personal");
        automations.extend(draft.cloned());
        automations.extend(
            repo.local_records(&ws.id, "automation")?
                .into_iter()
                .filter(|rec| draft.is_none_or(|d| d.id != rec.id))
                .filter_map(|rec| {
                    serde_json::from_value::<Automation>(rec.data)
                        .map_err(|e| {
                            log::warn!(
                                "workspace: automation {} not read for watched channels: {e}",
                                rec.id
                            );
                        })
                        .ok()
                })
                .filter(|a| on && a.enabled),
        );
    }
    let selectors: Vec<ChannelSelector> = automations
        .iter()
        .map(|a| ChannelSelector::from_trigger(&a.trigger))
        .collect();
    w.needs_catalog = selectors.iter().any(|s| s.needs_catalog());
    // With no catalog a selector resolves to its exact picks alone.
    for pair in selectors.iter().flat_map(|s| s.resolve(&[])) {
        if !w.pairs.contains(&pair) {
            w.pairs.push(pair);
        }
    }
    let catalog = if w.needs_catalog {
        catalog_channels(repo, cid)
    } else {
        Vec::new()
    };
    // A relevance flow that shows its kept posts in the Inbox watches the channels it reads, so
    // their newest posts sync; they count toward the cap with the rules' additions.
    let fyi_reads = automations
        .iter()
        .filter(|a| a.relevance.as_ref().is_some_and(|r| r.inbox_fyi))
        .flat_map(|a| a.read.channels.iter().filter_map(|r| parse_channel_ref(r)));
    let mut added = 0;
    for pair in selectors
        .iter()
        .flat_map(|s| s.resolve(&catalog))
        .chain(fyi_reads)
    {
        if w.pairs.contains(&pair) || w.over_cap.contains(&pair) {
            continue;
        }
        if added < MAX_RULE_CHANNELS {
            w.pairs.push(pair);
            added += 1;
        } else {
            w.over_cap.push(pair);
        }
    }
    Ok(w)
}
/// One enabled automation's channels added by its name rules, plain names and team-only
/// entries (its exact picks left out).
struct RuleMatches {
    workspace_id: String,
    automation_id: String,
    name: String,
    pairs: Vec<(String, String)>,
}

/// [`RuleMatches`] of every enabled automation that resolves names, in the stored catalog.
fn rule_matches(repo: &super::repository::Repository, cid: &str) -> Result<Vec<RuleMatches>> {
    use super::automations::{Automation, ChannelSelector};
    let mut out = Vec::new();
    if !repo.workflows_on() {
        return Ok(out);
    }
    let catalog = catalog_channels(repo, cid);
    for ws in repo
        .workspaces()?
        .into_iter()
        .filter(|ws| !ws.archived && ws.connection_id.as_deref() == Some(cid))
    {
        for rec in repo.local_records(&ws.id, "automation")? {
            let Ok(a) = serde_json::from_value::<Automation>(rec.data) else {
                continue;
            };
            let selector = ChannelSelector::from_trigger(&a.trigger);
            if !a.enabled || !selector.needs_catalog() {
                continue;
            }
            let picks = selector.resolve(&[]);
            let pairs = selector
                .resolve(&catalog)
                .into_iter()
                .filter(|p| !picks.contains(p))
                .collect();
            out.push(RuleMatches {
                workspace_id: ws.id.clone(),
                automation_id: rec.id,
                name: a.name,
                pairs,
            });
        }
    }
    Ok(out)
}

/// Queues one notification per channel in `after` that was not in `before`, naming the channel
/// (`Team · #channel`) and the flow, when notifications are on. The job key
/// `channels:<automation>:<team>:<channel>` keeps a channel from being announced twice.
fn queue_new_match_notifications(
    repo: &mut super::repository::Repository,
    before: &[RuleMatches],
    after: &[RuleMatches],
    catalog: &Value,
) -> Result<()> {
    if !repo.settings()?.notifications {
        return Ok(());
    }
    for m in after {
        let old = before
            .iter()
            .find(|b| b.workspace_id == m.workspace_id && b.automation_id == m.automation_id);
        for (team, channel) in &m.pairs {
            if old.is_some_and(|o| o.pairs.iter().any(|p| p.0 == *team && p.1 == *channel)) {
                continue;
            }
            let label = channel_label(catalog, team, channel);
            let policy = repo.policy(Some(&m.workspace_id), None)?;
            repo.enqueue(&super::new_job(
                "notification",
                format!("channels:{}:{team}:{channel}", m.automation_id),
                Some(m.workspace_id.clone()),
                None,
                now(),
                policy,
                json!({"title": m.name, "body": format!("New channel matched: {label}"),
                    "automationId": m.automation_id, "expiresAt": now() + 3600}),
            ))?;
        }
    }
    Ok(())
}

/// `Team · #channel` for a channel of the stored catalog (its `data`), its ids where the catalog
/// does not name it.
pub(in crate::workspace) fn channel_label(catalog: &Value, team: &str, channel: &str) -> String {
    let entry = catalog["values"].as_array().and_then(|vs| {
        vs.iter().find(|v| {
            v["teamId"].as_str() == Some(team) && v["channelId"].as_str() == Some(channel)
        })
    });
    let text = |key: &str| {
        entry
            .and_then(|v| v[key].as_str())
            .map(str::trim)
            .filter(|t| !t.is_empty())
    };
    format!(
        "{} · #{}",
        text("teamName").unwrap_or(team),
        text("channelName")
            .or_else(|| text("displayName"))
            .unwrap_or(channel)
    )
}

fn channel_names_from_catalog(
    catalog: &Value,
    team_id: &str,
    channel_id: &str,
) -> (String, String) {
    if let Some(values) = catalog["values"].as_array() {
        if let Some(found) = values.iter().find(|v| {
            v["teamId"].as_str() == Some(team_id) && v["channelId"].as_str() == Some(channel_id)
        }) {
            let t = found["teamName"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("Teams");
            let ch = found["channelName"]
                .as_str()
                .or_else(|| found["displayName"].as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("General");
            return (t.to_string(), ch.to_string());
        }
    }
    ("Teams".into(), "General".into())
}
/// User messages only (system events such as "member added" are skipped), plus the newest
/// `lastModifiedDateTime` seen across every returned item for the incremental cursor.
fn chat_records(
    cid: &str,
    source: &str,
    items: Vec<Value>,
    me: &str,
    chat: &Value,
) -> (Vec<Record>, Option<i64>) {
    let mut newest: Option<i64> = None;
    let records = items
        .into_iter()
        .filter_map(|v| {
            let modified = timestamp(v["lastModifiedDateTime"].as_str().unwrap_or(""));
            if modified > 0 {
                newest = Some(newest.map_or(modified, |n| n.max(modified)));
            }
            (v["messageType"] == "message").then(|| normalize_chat(cid, source, v, me, chat))
        })
        .collect();
    (records, newest)
}
pub fn parse_chat_cursor(value: &str) -> Option<(String, Option<i64>)> {
    let (preview, max) = value.split_once('|')?;
    Some((preview.to_string(), Some(timestamp(max)).filter(|t| *t > 0)))
}
fn chat_cursor(preview: &str, max: Option<i64>) -> String {
    format!(
        "{preview}|{}",
        max.and_then(|t| rfc3339(t).ok()).unwrap_or_default()
    )
}
fn rfc3339(at: i64) -> Result<String> {
    Ok(chrono::DateTime::from_timestamp(at, 0)
        .ok_or_else(|| WorkspaceError::new("validation", "Invalid date."))?
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}
/// Chats to read this round, newest activity first: automatic sources take every catalog chat
/// whose last message is inside the window; explicit legacy chats without a preview still read.
fn chat_candidates(
    catalog: &Value,
    all: bool,
    explicit: &[String],
    window_start: i64,
) -> Vec<(String, Value)> {
    let values = catalog["values"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut ids: Vec<&str> = Vec::new();
    if all {
        ids.extend(values.iter().filter_map(|v| v["id"].as_str()));
    }
    ids.extend(explicit.iter().map(String::as_str));
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<(i64, String, Value)> = ids
        .into_iter()
        .filter(|id| !id.is_empty() && seen.insert(*id))
        .filter_map(|id| {
            let chat = values
                .iter()
                .find(|v| v["id"].as_str() == Some(id))
                .cloned()
                .unwrap_or(Value::Null);
            let at = timestamp(
                chat["lastMessagePreview"]["createdDateTime"]
                    .as_str()
                    .unwrap_or(""),
            );
            let wanted = if at > 0 {
                at >= window_start
            } else {
                explicit.iter().any(|e| e == id)
            };
            wanted.then(|| (at, id.to_string(), chat))
        })
        .collect();
    out.sort_by_key(|(at, _, _)| std::cmp::Reverse(*at));
    out.into_iter().map(|(_, id, chat)| (id, chat)).collect()
}
/// Discovery replaces a chat's fields but keeps its members; a members read only sets members.
/// Members kept per cached chat: enough for titles; replies re-read members from Graph.
const CHAT_MEMBERS_KEPT: usize = 25;
/// The cached catalog keeps only what titles, change detection and links need. Graph returns
/// full member objects (roles, tenant, history dates) that made large group chats megabytes.
fn slim_chat(item: &Value) -> Value {
    let mut chat = json!({
        "id": item["id"],
        "topic": item["topic"],
        "chatType": item["chatType"],
        "webUrl": item["webUrl"],
    });
    if item["lastMessagePreview"].is_object() {
        chat["lastMessagePreview"] = json!({
            "id": item["lastMessagePreview"]["id"],
            "createdDateTime": item["lastMessagePreview"]["createdDateTime"],
        });
    }
    if let Some(members) = item["members"].as_array() {
        chat["members"] = members
            .iter()
            .take(CHAT_MEMBERS_KEPT)
            .map(|m| json!({"userId": m["userId"], "displayName": m["displayName"]}))
            .collect::<Vec<_>>()
            .into();
        chat["memberCount"] = item["memberCount"]
            .as_u64()
            .map_or_else(|| members.len().into(), Value::from);
    }
    if item["memberVerdict"].is_object() {
        chat["memberVerdict"] = item["memberVerdict"].clone();
    }
    chat
}
/// Summary of every member Graph returned, kept so the organisation check needs no member list.
/// Null for an empty or missing list: no summary means the chat is judged external.
fn member_verdict(item: &Value, at: i64) -> Value {
    let Some(members) = item["members"].as_array().filter(|m| !m.is_empty()) else {
        return Value::Null;
    };
    let mut tenants: Vec<&str> = members
        .iter()
        .filter_map(|m| m["tenantId"].as_str().filter(|t| !t.is_empty()))
        .collect();
    tenants.sort_unstable();
    tenants.dedup();
    json!({
        "tenants": tenants,
        "missingTenant": members
            .iter()
            .any(|m| m["tenantId"].as_str().is_none_or(str::is_empty)),
        "judged": members.len(),
        "graphCount": item["members@odata.count"].as_u64(),
        "at": at,
        "v": 1,
    })
}
fn merge_chats(values: Vec<Value>, incoming: &[Value], members_only: bool) -> Vec<Value> {
    let mut values: Vec<Value> = values.iter().map(slim_chat).collect();
    for item in incoming {
        if item["id"].as_str().is_none() {
            continue;
        }
        let item = &slim_chat(item);
        if let Some(existing) = values.iter_mut().find(|v| v["id"] == item["id"]) {
            if members_only {
                existing["members"] = item["members"].clone();
                existing["memberCount"] = item["memberCount"].clone();
                existing["memberVerdict"] = item["memberVerdict"].clone();
            } else {
                let members = existing["members"].clone();
                let count = existing["memberCount"].clone();
                let verdict = existing["memberVerdict"].clone();
                *existing = item.clone();
                if !existing["members"].is_array() && members.is_array() {
                    existing["members"] = members;
                    existing["memberCount"] = count;
                    existing["memberVerdict"] = verdict;
                }
            }
        } else {
            values.push(item.clone());
        }
    }
    values.sort_by_key(|v| {
        std::cmp::Reverse(timestamp(
            v["lastMessagePreview"]["createdDateTime"]
                .as_str()
                .unwrap_or(""),
        ))
    });
    values
}
fn members_stale(catalog: &Value, at: i64) -> bool {
    catalog["membersAt"]
        .as_i64()
        .is_none_or(|t| at - t > CHAT_MEMBERS_MAX_AGE)
        || catalog["values"]
            .as_array()
            .is_some_and(|v| v.iter().take(50).any(|chat| !chat["members"].is_array()))
}
fn chat_catalog(c: &Connection, data: Value) -> Record {
    Record {
        id: "chats".into(),
        kind: "catalog".into(),
        connection_id: Some(c.id.clone()),
        workspace_id: None,
        source: "catalog".into(),
        revision: id(),
        updated_at: now(),
        data,
    }
}
fn apply_profile(c: &mut Connection, me: &Value) {
    let text = |key: &str| {
        me[key]
            .as_str()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(|v| v.chars().take(200).collect::<String>())
    };
    if let Some(name) = text("displayName") {
        c.display_name = name;
    }
    if let Some(email) = text("mail").or_else(|| text("userPrincipalName")) {
        c.email = email;
    }
    c.given_name = text("givenName");
    c.job_title = text("jobTitle");
    c.department = text("department");
    c.office_location = text("officeLocation");
    c.proxy_addresses = Some(
        me["proxyAddresses"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(String::from)
            .collect(),
    );
    c.profile_at = Some(now());
}
/// The signed-in account's own addresses: the lower-cased primary `mail` first, then any
/// `smtp:`/`SMTP:` proxy/alias addresses from the profile (other schemes such as `X500:` are
/// dropped), deduped in that order. Used for the reply-all exclusion and the recipient
/// filter/Send checks (spec Behaviour 1, 9).
pub(in crate::workspace) fn my_addresses(c: &Connection) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let primary = c.email.trim().to_lowercase();
    if !primary.is_empty() {
        out.push(primary);
    }
    for raw in c.proxy_addresses.iter().flatten() {
        let Some((scheme, address)) = raw.split_once(':') else {
            continue;
        };
        if !scheme.eq_ignore_ascii_case("smtp") {
            continue;
        }
        let address = address.trim().to_lowercase();
        if address.is_empty() || out.contains(&address) {
            continue;
        }
        out.push(address);
    }
    out
}
/// JPEG/PNG only, at most 256 KB raw; anything else is treated as "no photo".
pub fn photo_data_url(content_type: Option<&str>, bytes: &[u8]) -> Option<String> {
    let mime = content_type?.split(';').next()?.trim().to_ascii_lowercase();
    if !matches!(mime.as_str(), "image/jpeg" | "image/png")
        || bytes.is_empty()
        || bytes.len() > PHOTO_LIMIT
    {
        return None;
    }
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}
/// `Ok(None)`: the account has no usable photo. `Err`: transient; callers keep the previous one.
async fn fetch_photo(token: &str) -> Result<Option<String>> {
    let paths = ["/me/photos/120x120/$value", "/me/photo/$value"];
    for (index, path) in paths.iter().enumerate() {
        let url = validate_graph_url(&endpoint(path))?;
        let mut response = client()?
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|_| {
                WorkspaceError::new("offline", "Microsoft profile photo is unavailable.")
            })?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) || status == 204 {
            if index + 1 < paths.len() {
                continue;
            }
            return if status == 404 || status == 204 {
                Ok(None)
            } else {
                Err(WorkspaceError::new(
                    "provider",
                    "Microsoft profile photo is unavailable.",
                ))
            };
        }
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(String::from);
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| {
            WorkspaceError::new("offline", "Microsoft profile photo was interrupted.")
        })? {
            if bytes.len() + chunk.len() > PHOTO_LIMIT {
                return Ok(None);
            }
            bytes.extend_from_slice(&chunk);
        }
        return Ok(photo_data_url(content_type.as_deref(), &bytes));
    }
    Ok(None)
}
fn escape_html(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for ch in v.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}
/// Sign-in result page shown in the system browser. Pure: template placeholders only.
pub fn callback_page(success: bool, nonce: &str) -> String {
    let (state, title, message) = if success {
        (
            "success",
            "You're signed in",
            "CodeMie Connect is now connected to your Microsoft 365 account. You can close this tab and return to the app.",
        )
    } else {
        (
            "error",
            "Sign-in didn't complete",
            "This sign-in response was rejected. Return to CodeMie Connect and try again.",
        )
    };
    // Title and message go last so their text can never introduce another placeholder.
    CALLBACK_TEMPLATE
        .replace("{{NONCE}}", &escape_html(nonce))
        .replace("{{STATE}}", state)
        .replace("{{TITLE}}", &escape_html(title))
        .replace("{{MESSAGE}}", &escape_html(message))
}
fn callback_response(success: bool, nonce: &str) -> String {
    let body = callback_page(success, nonce);
    format!(
        "HTTP/1.1 {}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'none'; style-src 'nonce-{nonce}'; script-src 'nonce-{nonce}'; img-src data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
        if success { "200 OK" } else { "400 Bad Request" },
        body.len(),
        body
    )
}

pub fn open_url(url: &str) -> Result<()> {
    let parsed =
        Url::parse(url).map_err(|_| WorkspaceError::new("validation", "Invalid external link."))?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(WorkspaceError::new(
            "validation",
            "Only secure provider links can be opened.",
        ));
    }
    // A Teams link goes to the Teams app first; when nothing owns `msteams:` (Teams is not
    // installed), `open` fails and the link goes to the browser as before. Windows keeps the
    // browser: `rundll32` reports success even when no app owns the scheme, so the fallback
    // would never run.
    if !cfg!(windows) {
        if let Some(app) = teams_app_link(&parsed) {
            if launch_url(&app).is_ok() {
                return Ok(());
            }
        }
    }
    launch_url(url)
}

/// `https://teams.microsoft.com/l/…` (a meeting's join link, a chat message's link) as the
/// `msteams:/l/…` address the Teams app opens directly; `None` for any other link.
fn teams_app_link(link: &Url) -> Option<String> {
    (link.host_str() == Some("teams.microsoft.com")
        && link.port().is_none()
        && link.path().starts_with("/l/"))
    .then(|| format!("msteams:{}", &link[url::Position::BeforePath..]))
}

/// Opens an address with the system's handler (the browser, or the app that owns its scheme).
/// The address goes to it as one argument, never through a shell; callers check it first.
pub fn launch_url(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("/usr/bin/open")
        .arg(url)
        .status();
    #[cfg(windows)]
    let status = std::process::Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", url])
        .status();
    #[cfg(not(any(target_os = "macos", windows)))]
    let status = std::process::Command::new("xdg-open").arg(url).status();
    if !status?.success() {
        return Err(WorkspaceError::new("io", "Cannot open the system browser."));
    }
    Ok(())
}
pub fn delete_secret(dir: &std::path::Path, cid: &str) -> Result<()> {
    super::credentials::delete(dir, cid)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn message_identity_includes_teams_chat_and_mail_moves_preserve_identity() {
        assert_ne!(
            canonical_id("chat:a", "message", "42"),
            canonical_id("chat:b", "message", "42")
        );
        assert_eq!(
            canonical_id("mail:inbox", "message", "immutable-id"),
            canonical_id("mail:sentitems", "message", "immutable-id")
        );
        let r = normalize_chat(
            "account",
            "chat:a",
            json!({"id":"42","body":{"content":"hi"},"createdDateTime":"2026-11-16T10:00:00Z"}),
            "me",
            &Value::Null,
        );
        assert_eq!(r.data["providerId"], "42");
        assert_eq!(r.data["title"], "Teams chat");
        assert_eq!(r.data["chatId"], "a");
    }
    #[test]
    fn cached_chats_keep_only_slim_members_and_their_true_count() {
        let big: Vec<Value> = (0..40)
            .map(|i| json!({"userId":format!("u{i}"),"displayName":format!("Person {i}"),"email":"x@example.test","roles":["owner"],"tenantId":"t"}))
            .collect();
        let incoming = vec![
            json!({"id":"c","topic":null,"chatType":"group","members":big,"lastMessagePreview":{"id":"p","createdDateTime":"2026-11-16T10:00:00Z","body":{"content":"long html"}}}),
        ];
        let merged = merge_chats(Vec::new(), &incoming, false);
        let chat = &merged[0];
        assert_eq!(chat["members"].as_array().unwrap().len(), CHAT_MEMBERS_KEPT);
        assert_eq!(chat["memberCount"], 40);
        assert!(chat["members"][0].get("email").is_none());
        assert!(chat["lastMessagePreview"].get("body").is_none());
        let again = merge_chats(
            merged.clone(),
            &[json!({"id":"c","lastMessagePreview":{"id":"q"}})],
            false,
        );
        assert_eq!(
            again[0]["memberCount"], 40,
            "count survives later discovery rounds"
        );
        assert_eq!(again[0]["lastMessagePreview"]["id"], "q");
    }
    #[test]
    fn merge_chats_keeps_member_verdict() {
        let verdict = json!({"tenants":["t"],"missingTenant":false,"judged":1,"graphCount":null,"at":"2026-12-14T10:00:00Z","v":1});
        let incoming = vec![
            json!({"id":"c","chatType":"group","members":[{"userId":"u"}],"memberVerdict":verdict}),
        ];
        let added = merge_chats(Vec::new(), &incoming, false);
        assert_eq!(added[0]["memberVerdict"], verdict, "new chat");
        let only = merge_chats(vec![json!({"id":"c","chatType":"group"})], &incoming, true);
        assert_eq!(only[0]["memberVerdict"], verdict, "members-only branch");
        let discovery = merge_chats(
            added,
            &[json!({"id":"c","lastMessagePreview":{"id":"q"}})],
            false,
        );
        assert_eq!(discovery[0]["memberVerdict"], verdict, "discovery keeps it");
    }
    #[test]
    fn member_verdict_summarises_every_member_and_skips_empty_lists() {
        let members: Vec<Value> = (0..40)
            .map(|i| json!({"userId":format!("u{i}"),"tenantId": if i == 39 {"b"} else {"a"}}))
            .collect();
        let v = member_verdict(&json!({"members":members,"members@odata.count":41}), 1700);
        assert_eq!(
            v["tenants"],
            json!(["a", "b"]),
            "member 39 is past the slim cut"
        );
        assert_eq!(v["missingTenant"], false);
        assert_eq!(v["judged"], 40);
        assert_eq!(v["graphCount"], 41);
        assert_eq!(v["at"], 1700);
        assert_eq!(v["v"], 1);
        let v = member_verdict(&json!({"members":[{"userId":"x"},{"tenantId":""}]}), 1700);
        assert_eq!(v["missingTenant"], true);
        assert_eq!(v["tenants"], json!([]));
        assert!(v["graphCount"].is_null());
        assert!(member_verdict(&json!({"members":[]}), 1700).is_null());
        assert!(member_verdict(&json!({}), 1700).is_null());
    }
    #[test]
    fn a_teams_message_that_is_only_an_emoji_keeps_it() {
        assert_eq!(
            plain_html(r#"<p><emoji id="1f602" alt="😂" title="Laugh"></emoji></p>"#).trim(),
            "😂"
        );
        assert_eq!(
            plain_html(r#"ok <img itemtype="http://schema.skype.com/Emoji" alt="👍" src="x">"#)
                .trim(),
            "ok 👍"
        );
        // Other pictures and tags still say nothing; their alt text is not the sender's words.
        assert_eq!(
            plain_html(r#"<img alt="image" src="x"><b>hi</b>"#).trim(),
            "hi"
        );
    }
    #[test]
    fn a_teams_message_that_is_only_a_file_or_a_card_says_so() {
        let only = normalize_chat(
            "account",
            "chat:a",
            json!({"id":"7","body":{"contentType":"html","content":"<attachment id=\"f1\"></attachment> "},
            "attachments":[
                {"id":"f1","contentType":"reference","name":"plan.pdf"},
                {"contentType":"application/vnd.microsoft.card.adaptive","name":null},
                {"contentType":"messageReference","name":"quoted"}
            ]}),
            "me",
            &Value::Null,
        );
        assert_eq!(only.data["text"], "[file: plan.pdf]\n[card]");
        let words = normalize_chat(
            "account",
            "chat:a",
            json!({"id":"8","body":{"content":"<p>see this</p>"},
                "attachments":[{"contentType":"reference","name":"plan.pdf"}]}),
            "me",
            &Value::Null,
        );
        assert_eq!(words.data["text"], " see this\n[file: plan.pdf]");
        let plain = normalize_chat(
            "account",
            "chat:a",
            json!({"id":"9","body":{"content":" ok "},"attachments":[]}),
            "me",
            &Value::Null,
        );
        assert_eq!(
            plain.data["text"], " ok ",
            "text without attachments is as before"
        );
        let gif = normalize_chat(
            "account",
            "chat:a",
            json!({"id":"10","body":{"content":"<p><img src=\"https://media.example.com/a.gif\" alt=\"GIF\"></p>"},"attachments":[]}),
            "me",
            &Value::Null,
        );
        assert_eq!(gif.data["text"], "[image]", "a picture Teams does not keep");
        let post = map_channel_message(
            "team-1",
            "chan-9",
            "Team",
            "General",
            &json!({"id":"5","body":{"contentType":"html","content":""},
                "attachments":[{"contentType":"reference","name":"deck.pptx"}]}),
            "me",
        );
        assert_eq!(post["text"], "[file: deck.pptx]");
    }
    #[test]
    fn chat_title_uses_topic_then_other_members_excluding_me() {
        let members = json!([
            {"userId":"me","displayName":"Me Myself"},
            {"userId":"u1","displayName":"Ada Lovelace"},
            {"userId":"u2","displayName":"  "},
            {"userId":"u3","displayName":"Alan Turing"}
        ]);
        let group = json!({"id":"g","chatType":"group","members":members});
        let r = normalize_chat(
            "account",
            "chat:g",
            json!({"id":"1","body":{"content":"hi"}}),
            "me",
            &group,
        );
        assert_eq!(r.data["title"], "Ada Lovelace, Alan Turing");
        assert_eq!(r.data["chatType"], "group");
        assert_eq!(r.data["chatId"], "g");
        let one = json!({"chatType":"oneOnOne","members":[{"userId":"me","displayName":"Me"}]});
        assert_eq!(chat_title(&one, "me"), "Teams chat");
        let topic = json!({"chatType":"group","topic":" Launch ","members":members});
        assert_eq!(chat_title(&topic, "me"), "Launch");
        let meeting = json!({"chatType":"meeting","members":members});
        assert_eq!(chat_title(&meeting, "me"), "Teams chat");
    }
    #[test]
    fn chat_rounds_skip_system_messages_but_advance_the_high_water_mark() {
        let items = vec![
            json!({"id":"1","messageType":"message","body":{"content":"Hello"},"lastModifiedDateTime":"2026-11-16T10:00:00Z"}),
            json!({"id":"2","messageType":"systemEventMessage","body":{"content":"<systemEventMessage/>"},"lastModifiedDateTime":"2026-11-16T11:00:00.250Z"}),
            json!({"id":"3","messageType":"unknownFutureValue","lastModifiedDateTime":"bad"}),
        ];
        let (records, newest) = chat_records("a", "chat:c", items, "me", &Value::Null);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].data["providerId"], "1");
        assert_eq!(newest, Some(timestamp("2026-11-16T11:00:00Z")));
    }
    #[test]
    fn chat_cursor_round_trips_preview_and_high_water_mark() {
        let at = timestamp("2026-11-16T11:00:00Z");
        let cursor = chat_cursor("1731754800000", Some(at));
        assert_eq!(cursor, "1731754800000|2026-11-16T11:00:00Z");
        assert_eq!(
            parse_chat_cursor(&cursor),
            Some(("1731754800000".into(), Some(at)))
        );
        assert_eq!(parse_chat_cursor("p|"), Some(("p".into(), None)));
        assert_eq!(chat_cursor("p", None), "p|");
        assert_eq!(parse_chat_cursor("legacy-without-separator"), None);
    }
    #[test]
    fn chat_candidates_follow_window_preview_order_and_legacy_selection() {
        let window = timestamp("2026-11-10T00:00:00Z");
        let catalog = json!({"values":[
            {"id":"old","lastMessagePreview":{"id":"o","createdDateTime":"2026-10-01T00:00:00Z"}},
            {"id":"recent","lastMessagePreview":{"id":"r","createdDateTime":"2026-11-15T00:00:00Z"}},
            {"id":"newest","lastMessagePreview":{"id":"n","createdDateTime":"2026-11-16T00:00:00Z"}},
            {"id":"no-preview"}
        ]});
        let ids = |all: bool, explicit: &[String]| {
            chat_candidates(&catalog, all, explicit, window)
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(true, &[]), vec!["newest", "recent"]);
        assert_eq!(
            ids(false, &["no-preview".into(), "old".into(), "recent".into()]),
            vec!["recent", "no-preview"]
        );
    }
    #[test]
    fn chat_discovery_keeps_members_and_members_refresh_only_sets_members() {
        let existing = vec![json!({"id":"a","topic":"Old","members":[{"userId":"u"}]})];
        let merged = merge_chats(
            existing,
            &[
                json!({"id":"a","topic":"New","lastMessagePreview":{"createdDateTime":"2026-11-15T00:00:00Z"}}),
                json!({"id":"b","lastMessagePreview":{"createdDateTime":"2026-11-16T00:00:00Z"}}),
            ],
            false,
        );
        assert_eq!(merged[0]["id"], "b");
        assert_eq!(merged[1]["topic"], "New");
        assert_eq!(merged[1]["members"][0]["userId"], "u");
        let merged = merge_chats(
            merged,
            &[json!({"id":"b","topic":"ignored","members":[]})],
            true,
        );
        assert_eq!(merged[0]["members"], json!([]));
        assert!(merged[0]["topic"].is_null());
        let at = now();
        assert!(members_stale(&json!({"values":merged}), at));
        let mut fresh = json!({"values":merged,"membersAt":at});
        assert!(!members_stale(&fresh, at));
        assert!(members_stale(&fresh, at + CHAT_MEMBERS_MAX_AGE + 1));
        fresh["values"][0]
            .as_object_mut()
            .unwrap()
            .remove("members");
        assert!(members_stale(&fresh, at));
    }
    #[test]
    fn event_and_mail_records_carry_presence_and_triage_fields() {
        let event = normalize_event(
            "a",
            "calendar:primary",
            json!({"id":"e","subject":"Sync","start":{"dateTime":"2026-11-16T10:00:00"},"end":{"dateTime":"2026-11-16T10:30:00"},
                "attendees":[{"type":"required","status":{"response":"accepted"},"emailAddress":{"name":"Ada","address":"ada@example.test"}}],
                "showAs":"busy","responseStatus":{"response":"organizer"},"isOnlineMeeting":true,"onlineMeetingProvider":"teamsForBusiness",
                "categories":["Blue"],"importance":"high","isOrganizer":true,"sensitivity":"private"}),
        );
        assert_eq!(
            event.data["attendees"],
            json!([{"name":"Ada","address":"ada@example.test","type":"required","response":"accepted"}])
        );
        assert_eq!(event.data["showAs"], "busy");
        assert_eq!(event.data["response"], "organizer");
        // A big meeting keeps 50 attendees; the people among them all are counted, rooms left out.
        let crowd: Vec<Value> = (0..60)
            .map(|i| json!({"type": if i % 10 == 0 {"resource"} else {"required"}, "emailAddress":{"name":format!("P{i}"),"address":format!("p{i}@example.test")}}))
            .collect();
        let big = normalize_event(
            "a",
            "calendar:primary",
            json!({"id":"big","subject":"All hands","start":{"dateTime":"2026-11-16T10:00:00"},"end":{"dateTime":"2026-11-16T11:00:00"},"attendees":crowd}),
        );
        assert_eq!(big.data["attendees"].as_array().unwrap().len(), 50);
        assert_eq!(big.data["attendeeCount"], 60);
        assert_eq!(big.data["peopleCount"], 54);
        assert_eq!(event.data["isOnlineMeeting"], true);
        assert_eq!(event.data["onlineProvider"], "teamsForBusiness");
        assert_eq!(event.data["categories"], json!(["Blue"]));
        assert_eq!(event.data["importance"], "high");
        assert_eq!(event.data["isOrganizer"], true);
        assert_eq!(event.data["private"], true);
        let mail = normalize_mail(
            "a",
            "mail:inbox",
            json!({"id":"m","isRead":false,"importance":"high","hasAttachments":true,"flag":{"flagStatus":"flagged"}}),
            "me@example.test",
        );
        assert_eq!(mail.data["isRead"], false);
        assert_eq!(mail.data["importance"], "high");
        assert_eq!(mail.data["hasAttachments"], true);
        assert_eq!(mail.data["flagged"], true);
    }
    #[test]
    fn normalize_event_keeps_series_id() {
        let occurrence = normalize_event(
            "a",
            "calendar:primary",
            json!({"id":"e","subject":"Weekly sync","start":{"dateTime":"2026-11-16T10:00:00"},"end":{"dateTime":"2026-11-16T10:30:00"},
                "type":"occurrence","seriesMasterId":"series-1"}),
        );
        assert_eq!(occurrence.data["seriesId"], "series-1");
        let single = normalize_event(
            "a",
            "calendar:primary",
            json!({"id":"s","subject":"One-off","start":{"dateTime":"2026-11-16T10:00:00"},"end":{"dateTime":"2026-11-16T10:30:00"}}),
        );
        assert!(single.data["seriesId"].is_null());
    }
    #[test]
    fn graph_response_keeps_the_graph_error_on_403() {
        let body = br#"{"error":{"code":"Forbidden","message":"GraphAccessToTranscriptsDisabled: transcripts are off."}}"#;
        let e = graph_response(403, "60", body).unwrap_err();
        assert_eq!(e.code, "permission_required");
        assert_eq!(
            e.message,
            "Forbidden: GraphAccessToTranscriptsDisabled: transcripts are off."
        );
        let e = graph_text_response(401, "60", br#"{"error":{"code":"InvalidAuthenticationToken","message":"Access token is empty."}}"#).unwrap_err();
        assert_eq!(e.code, "needs_login");
        assert_eq!(
            e.message,
            "InvalidAuthenticationToken: Access token is empty."
        );
        // Only one of the two, control characters dropped, kept short.
        let e = graph_response(403, "60", br#"{"error":{"code":"Forbidden"}}"#).unwrap_err();
        assert_eq!(e.message, "Forbidden");
        let long = format!(
            r#"{{"error":{{"code":"X","message":"line\nbreak {}"}}}}"#,
            "y".repeat(2000)
        );
        let e = graph_response(403, "60", long.as_bytes()).unwrap_err();
        assert!(e.message.starts_with("X: line break y"), "{}", e.message);
        assert!(e.message.chars().count() <= 500);
        // Anything else keeps the plain message, and other statuses never show the body.
        for body in [&b"PRIVATE_PROVIDER_ERROR"[..], b"{\"error\":{}}", b""] {
            let e = graph_response(403, "60", body).unwrap_err();
            assert_eq!(
                e.message,
                "Microsoft returned 403. Check connection permissions and retry."
            );
        }
        let e = graph_response(
            503,
            "60",
            br#"{"error":{"code":"ServiceUnavailable","message":"PRIVATE"}}"#,
        )
        .unwrap_err();
        assert!(!e.message.contains("PRIVATE"));
    }
    #[test]
    fn graph_text_response_maps_statuses_like_json_reads() {
        assert_eq!(
            graph_text_response(
                200,
                "60",
                "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHi ✓".as_bytes()
            )
            .unwrap(),
            "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nHi ✓"
        );
        assert_eq!(graph_text_response(204, "60", b"").unwrap(), "");
        let e = graph_text_response(200, "60", &[0xff, 0xfe, 0x00]).unwrap_err();
        assert_eq!(e.code, "provider");
        for (status, code) in [
            (403, "permission_required"),
            (410, "resync"),
            (404, "not_found"),
            (500, "provider"),
        ] {
            assert_eq!(
                graph_text_response(status, "60", b"").unwrap_err().code,
                code
            );
        }
        let e = graph_text_response(429, "17", b"").unwrap_err();
        assert_eq!((e.code.as_str(), e.retry_after), ("throttled", Some(17)));
    }
    #[test]
    fn transcript_reads_are_labelled_and_allowed() {
        assert!(
            validate_graph_url(&crate::workspace::meetings::transcripts::lookup_url(
                "https://teams.microsoft.com/l/meetup-join/x"
            ))
            .is_ok()
        );
        assert_eq!(scope_for("meetings"), Some("OnlineMeetings.Read"));
        assert_eq!(
            scope_for("transcripts"),
            Some("OnlineMeetingTranscript.Read.All")
        );
        let mut c = Connection {
            enabled: vec!["meetings".into(), "transcripts".into()],
            scopes: vec![
                "OnlineMeetings.Read".into(),
                "OnlineMeetingTranscript.Read.All".into(),
            ],
            ..Default::default()
        };
        assert!(transcripts_permitted(&c));
        c.scopes = vec![
            "OnlineMeetings.ReadWrite".into(),
            "OnlineMeetingTranscript.Read.All".into(),
        ];
        assert!(transcripts_permitted(&c), "read-write covers reading");
        c.enabled = vec!["meetings".into()];
        assert!(!transcripts_permitted(&c));
        c.enabled = vec!["meetings".into(), "transcripts".into()];
        c.scopes = vec!["OnlineMeetings.Read".into()];
        assert!(!transcripts_permitted(&c));
        assert_eq!(
            read_label("/v1.0/me/onlineMeetings/x/transcripts"),
            "Teams transcripts"
        );
        assert_eq!(
            read_label("/v1.0/me/calendars/x/calendarView"),
            "Calendar events"
        );
    }
    #[test]
    fn callback_page_escapes_text_and_binds_nonce_to_csp() {
        let page = callback_page(true, "n0nce_-");
        assert!(page.contains("nonce=\"n0nce_-\""));
        assert!(page.contains("You&#39;re signed in"));
        assert!(!page.contains("You're signed in"));
        assert!(page.contains("success"));
        assert!(!page.contains("{{"));
        let error = callback_page(false, "abc");
        assert!(error.contains("Sign-in didn&#39;t complete"));
        assert!(error.contains("error"));
        let escaped = callback_page(true, "<script>");
        assert!(!escaped.contains("<script>\""));
        assert!(escaped.contains("&lt;script&gt;"));
        let response = callback_response(false, "abc");
        assert!(response.starts_with("HTTP/1.1 400 Bad Request\r\n"));
        assert!(response.contains("Content-Type: text/html"));
        assert!(response.contains("default-src 'none'; style-src 'nonce-abc'; script-src 'nonce-abc'; img-src data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"));
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        assert!(head.contains(&format!("Content-Length: {}", body.len())));
    }
    #[test]
    fn profile_photo_is_a_bounded_jpeg_or_png_data_url() {
        assert_eq!(
            photo_data_url(Some("image/jpeg"), b"jpg").as_deref(),
            Some("data:image/jpeg;base64,anBn")
        );
        assert!(photo_data_url(Some("Image/PNG; charset=binary"), b"png")
            .unwrap()
            .starts_with("data:image/png;base64,"));
        assert!(photo_data_url(Some("image/svg+xml"), b"<svg/>").is_none());
        assert!(photo_data_url(None, b"jpg").is_none());
        assert!(photo_data_url(Some("image/jpeg"), &[]).is_none());
        assert!(photo_data_url(Some("image/jpeg"), &vec![0; PHOTO_LIMIT + 1]).is_none());
        let mut c = Connection {
            display_name: "Old".into(),
            email: "old@example.test".into(),
            photo: Some("data:image/png;base64,AA==".into()),
            ..Default::default()
        };
        apply_profile(
            &mut c,
            &json!({"displayName":"Ada Lovelace","givenName":"Ada","userPrincipalName":"ada@example.test","jobTitle":"Engineer","department":null,"officeLocation":" "}),
        );
        assert_eq!(c.display_name, "Ada Lovelace");
        assert_eq!(c.email, "ada@example.test");
        assert_eq!(c.given_name.as_deref(), Some("Ada"));
        assert_eq!(c.job_title.as_deref(), Some("Engineer"));
        assert!(c.department.is_none() && c.office_location.is_none());
        assert!(c.profile_at.is_some());
        assert!(c.photo.is_some());
        let json = serde_json::to_value(&c).unwrap();
        for key in [
            "givenName",
            "jobTitle",
            "department",
            "officeLocation",
            "photo",
            "profileAt",
        ] {
            assert!(json.get(key).is_some(), "{key}");
        }
        let legacy: Connection = serde_json::from_value(json!({"id":"a","accountKey":"k","displayName":"QA","email":"","userId":"u","generation":1,"policyRevision":1,"scopes":[],"enabled":[],"status":"connected","lastSync":null,"syncError":null})).unwrap();
        assert!(legacy.photo.is_none() && legacy.profile_at.is_none());
    }
    #[test]
    fn my_addresses_is_primary_plus_proxy_smtp_aliases_deduped() {
        let mut c = Connection {
            email: "old@example.test".into(),
            ..Default::default()
        };
        apply_profile(
            &mut c,
            &json!({
                "mail": "A@x.com",
                "proxyAddresses": ["SMTP:A@x.com", "smtp:alias@x.com", "X500:/o=..."]
            }),
        );
        assert_eq!(my_addresses(&c), vec!["a@x.com", "alias@x.com"]);
    }
    #[test]
    fn the_profile_request_asks_graph_for_proxy_addresses() {
        // /me returns proxyAddresses only when selected; without it my_addresses loses aliases.
        let (_, query) = PROFILE_PATH.split_once("$select=").unwrap();
        let fields: Vec<&str> = query.split(',').collect();
        for field in ["id", "mail", "userPrincipalName", "proxyAddresses"] {
            assert!(
                fields.contains(&field),
                "{field} missing from {PROFILE_PATH}"
            );
        }
        let url = endpoint(PROFILE_PATH);
        assert!(validate_graph_url(&url).is_ok(), "{url}");
        let mut c = Connection::default();
        apply_profile(
            &mut c,
            &json!({"id": "me", "mail": "taylor@x.com",
                "proxyAddresses": ["SMTP:taylor@x.com", "smtp:t.reed@x.com"]}),
        );
        assert!(my_addresses(&c).contains(&"t.reed@x.com".to_string()));
    }
    #[test]
    fn my_addresses_is_the_primary_alone_without_proxy_addresses() {
        let mut c = Connection::default();
        apply_profile(&mut c, &json!({"mail": "Solo@x.com"}));
        assert_eq!(my_addresses(&c), vec!["solo@x.com"]);
        // Read and empty, unlike a profile stored before the aliases were asked for (which the
        // next round refreshes at once).
        assert_eq!(c.proxy_addresses, Some(Vec::new()));
        let mut old = serde_json::to_value(&c).unwrap();
        old.as_object_mut().unwrap().remove("proxyAddresses");
        let old: Connection = serde_json::from_value(old).unwrap();
        assert_eq!(old.proxy_addresses, None);
    }
    #[test]
    fn callback_rejects_wrong_state_duplicates_and_paths() {
        assert_eq!(
            parse_callback("GET /?state=abc&code=x HTTP/1.1\r\n", "abc").unwrap(),
            "x"
        );
        for request in [
            "POST /?state=abc&code=x HTTP/1.1",
            "GET /else?state=abc&code=x HTTP/1.1",
            "GET /?state=wrong&code=x HTTP/1.1",
            "GET /?state=abc&state=abc&code=x HTTP/1.1",
        ] {
            assert!(parse_callback(request, "abc").is_err());
        }
    }
    #[test]
    fn paging_never_leaks_bearer_to_other_origins() {
        for url in [
            "https://evil.example/v1.0/me",
            "http://graph.microsoft.com/v1.0/me",
            "https://graph.microsoft.com.evil.test/v1.0/me",
            "https://user@graph.microsoft.com/v1.0/me",
            "https://graph.microsoft.com/beta/me",
            "https://graph.microsoft.com/v1.0/users/all",
        ] {
            assert!(validate_graph_url(url).is_err());
        }
        assert!(validate_graph_url(
            "https://graph.microsoft.com/v1.0/me/calendarView/delta?$skiptoken=opaque"
        )
        .is_ok());
    }
    #[test]
    fn provider_html_is_rendered_as_text() {
        assert_eq!(
            plain_html("<b>Review</b> &amp; approve"),
            " Review  & approve"
        );
    }
    async fn local_response(status: &str, headers: &str, body: Vec<u8>) -> Result<Value> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let header = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n",
            body.len()
        );
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request).await;
            let _ = stream.write_all(header.as_bytes()).await;
            let _ = stream.write_all(&body).await;
        });
        let result = read_json(client().unwrap().get(url).send().await).await;
        server.await.unwrap();
        result
    }
    #[tokio::test]
    async fn controlled_http_maps_permissions_cursor_expiry_and_backoff_without_retaining_provider_body(
    ) {
        for (status, code) in [
            ("401 Unauthorized", "needs_login"),
            ("403 Forbidden", "permission_required"),
            ("410 Gone", "resync"),
            ("503 Unavailable", "provider"),
        ] {
            let e = local_response(status, "", b"PRIVATE_PROVIDER_ERROR".to_vec())
                .await
                .unwrap_err();
            assert_eq!(e.code, code);
            assert!(!e.message.contains("PRIVATE_PROVIDER_ERROR"));
        }
        let e = local_response("429 Too Many Requests", "Retry-After: 17\r\n", vec![])
            .await
            .unwrap_err();
        assert_eq!(e.retry_after, Some(17));
        // A 403 says why in Microsoft's words; an error body too large to be a reason is not read.
        let e = local_response(
            "403 Forbidden",
            "",
            br#"{"error":{"code":"Forbidden","message":"GraphAccessToTranscriptsDisabled"}}"#
                .to_vec(),
        )
        .await
        .unwrap_err();
        assert_eq!(e.message, "Forbidden: GraphAccessToTranscriptsDisabled");
        let e = local_response("403 Forbidden", "", vec![b' '; ERROR_BODY_MAX + 1])
            .await
            .unwrap_err();
        assert_eq!(
            e.message,
            "Microsoft returned 403. Check connection permissions and retry."
        );
    }
    #[tokio::test]
    async fn controlled_http_rejects_redirect_invalid_json_and_oversized_pages() {
        assert_eq!(
            local_response("302 Found", "Location: http://127.0.0.1:1/\r\n", vec![])
                .await
                .unwrap_err()
                .code,
            "provider"
        );
        assert_eq!(
            local_response("200 OK", "", b"invalid".to_vec())
                .await
                .unwrap_err()
                .code,
            "provider"
        );
        let e = local_response("200 OK", "", vec![b' '; 16 * 1024 * 1024 + 1])
            .await
            .unwrap_err();
        assert!(e.message.contains("page limit"));
        assert_eq!(
            local_response("202 Accepted", "", vec![]).await.unwrap()["accepted"],
            true
        );
    }

    fn sample_graph_channel_msg() -> Value {
        json!({
            "id": "reply-77",
            "replyToId": "root-42",
            "messageType": "message",
            "createdDateTime": "2026-12-03T10:05:00Z",
            "lastModifiedDateTime": "2026-12-03T10:05:00Z",
            "body": { "contentType": "html", "content": "<p><at id=\"0\">Alex</at> Can we ship build 14?</p>" },
            "from": { "user": { "id": "user-2", "displayName": "Jordan Lee" } },
            "mentions": [
                { "id": 0, "mentioned": { "user": { "id": "me-id", "displayName": "Alex" } } }
            ],
            "webUrl": "https://teams.microsoft.com/l/message/chan-9/reply-77"
        })
    }

    #[test]
    fn channel_message_maps_team_channel_and_reply_root_ids() {
        let msg = map_channel_message(
            "team-1",
            "chan-9",
            "Platform/Ops Guild",
            "General",
            &sample_graph_channel_msg(),
            "me-id",
        );
        assert_eq!(msg["channel"], "chat");
        assert_eq!(msg["chatKind"], "team_channel");
        assert_eq!(msg["teamId"], "team-1");
        assert_eq!(msg["channelId"], "chan-9");
        assert_eq!(msg["teamName"], "Platform/Ops Guild");
        assert_eq!(msg["channelName"], "General");
        assert_eq!(msg["replyToId"], "root-42");
        assert_eq!(msg["conversationId"], "channel:team-1:chan-9:root-42");
        assert_eq!(msg["mentionsMe"], true);
        assert_eq!(msg["isMine"], false);

        let root_raw = json!({
            "id": "root-42",
            "replyToId": null,
            "messageType": "message",
            "createdDateTime": "2026-12-03T10:00:00Z",
            "body": { "contentType": "text", "content": "Release checklist" },
            "from": { "user": { "id": "me-id", "displayName": "Alex" } },
            "mentions": []
        });
        let root_mapped = map_channel_message(
            "team-2",
            "chan-3",
            "Platform Engineering",
            "Releases",
            &root_raw,
            "me-id",
        );
        assert_eq!(root_mapped["replyToId"], "root-42");
        assert_eq!(
            root_mapped["conversationId"],
            "channel:team-2:chan-3:root-42"
        );
        assert_eq!(root_mapped["isMine"], true);
        assert_eq!(root_mapped["mentionsMe"], false);
    }

    #[test]
    fn channel_capabilities_are_opt_in_and_progressive_consent_requests_team_and_channel_scopes() {
        assert_eq!(scope_for("channels"), Some("ChannelMessage.Read.All"));
        assert_eq!(scope_for("channel_send"), Some("ChannelMessage.Send"));
        assert!(!BASE_SCOPES.contains(&"ChannelMessage.Read.All"));
        assert!(!BASE_SCOPES.contains(&"Team.ReadBasic.All"));
        assert!(!BASE_SCOPES.contains(&"ChannelMessage.Send"));

        assert!(!BASE_SCOPES.contains(&"Channel.ReadBasic.All"));

        // An account without channels is asked for what it had already granted, nothing new,
        // and what it has stays allowed.
        let caps: Vec<String> = ["calendar", "mail", "chats", "chat_send", "mail_send"]
            .map(String::from)
            .to_vec();
        let base_only = consent_scopes(&caps, &[]);
        assert_eq!(
            base_only,
            [
                "Calendars.Read",
                "Chat.Read",
                "ChatMessage.Send",
                "Mail.Read",
                "Mail.Send",
                "User.Read",
                "offline_access",
                "openid",
                "profile"
            ]
        );
        let granted = Connection {
            scopes: base_only.clone(),
            enabled: caps.clone(),
            ..Default::default()
        };
        assert!(caps.iter().all(|cap| permitted(&granted, cap)));

        let with_channels = consent_scopes(&["channels".into()], &[]);
        assert!(with_channels.iter().any(|s| s == "Team.ReadBasic.All"));
        assert!(with_channels.iter().any(|s| s == "Channel.ReadBasic.All"));
        assert!(with_channels.iter().any(|s| s == "ChannelMessage.Read.All"));
        let send_only = consent_scopes(&["channel_send".into()], &[]);
        assert!(send_only.iter().any(|s| s == "Channel.ReadBasic.All"));
        assert!(send_only.iter().any(|s| s == "ChannelMessage.Send"));
        assert!(!send_only.iter().any(|s| s == "Team.ReadBasic.All"));
        // Group.Read.All already lists teams and channels: nothing new to approve.
        let with_groups = consent_scopes(
            &["channels".into(), "channel_send".into()],
            &["Group.Read.All".into()],
        );
        assert!(with_groups.iter().any(|s| s == "ChannelMessage.Read.All"));
        assert!(with_groups.iter().any(|s| s == "ChannelMessage.Send"));
        assert!(!with_groups.iter().any(|s| s.contains("ReadBasic")));

        assert!(validate_graph_url(
            "https://graph.microsoft.com/v1.0/teams/team-1/channels/chan-9/messages?$top=25"
        )
        .is_ok());
        for bad in [
            "https://graph.microsoft.com/v1.0/teams/team-1/../other/channels",
            "https://graph.microsoft.com/v1.0/teams/team-1/%2e%2e/other/channels",
            "https://evil.example/v1.0/teams/team-1/channels",
        ] {
            assert!(validate_graph_url(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn discover_teams_channels_falls_back_to_member_of_on_403_and_saves_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake_graph.fail(
            &endpoint("/me/joinedTeams"),
            WorkspaceError::new(
                "permission_required",
                "Forbidden: Missing Team.ReadBasic.All",
            ),
        );
        fake_graph.answer(
            &endpoint("/me/memberOf"),
            json!({
                "value": [
                    {
                        "id": "team-eng",
                        "displayName": "Platform Engineering",
                        "resourceProvisioningOptions": ["Team"]
                    },
                    {
                        "id": "group-sec",
                        "displayName": "Security Distribution",
                        "resourceProvisioningOptions": []
                    }
                ],
                "@odata.nextLink": endpoint("/me/memberOf?$skiptoken=p2")
            }),
        );
        fake_graph.answer(
            &endpoint("/me/memberOf?$skiptoken=p2"),
            json!({
                "value": [{
                    "id": "team-ops",
                    "displayName": "Operations",
                    "resourceProvisioningOptions": ["Team"]
                }]
            }),
        );
        fake_graph.answer(
            &endpoint("/teams/team-ops/channels?$select=id,displayName,membershipType"),
            json!({
                "value": [{
                    "id": "19:alerts@thread.tacv2",
                    "displayName": "Alerts",
                    "membershipType": "standard"
                }]
            }),
        );
        fake_graph.answer(
            &endpoint("/teams/team-eng/channels?$select=id,displayName,membershipType"),
            json!({
                "value": [
                    {
                        "id": "19:general@thread.tacv2",
                        "displayName": "General",
                        "membershipType": "standard"
                    }
                ]
            }),
        );

        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph,
        );
        let c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            display_name: "Alex Taylor".into(),
            email: "alex@example.test".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["ChannelMessage.Read.All".into()],
            enabled: vec!["channels".into()],
            status: "connected".into(),
            ..Default::default()
        };
        let c = {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
            r.auto_bind(&c.id).unwrap();
            r.connection(&c.id).unwrap()
        };

        let catalog = core.discover_teams_channels(&c).await.unwrap();
        let values = catalog["values"].as_array().unwrap();
        assert_eq!(values.len(), 2, "a team on the second page is listed too");
        assert_eq!(values[1]["id"], "team-ops:19:alerts@thread.tacv2");
        assert_eq!(values[0]["id"], "team-eng:19:general@thread.tacv2");
        assert_eq!(values[0]["teamId"], "team-eng");
        assert_eq!(values[0]["channelId"], "19:general@thread.tacv2");
        assert_eq!(values[0]["teamName"], "Platform Engineering");
        assert_eq!(values[0]["channelName"], "General");

        let stored = core
            .repo()
            .unwrap()
            .record("catalog", "channels", Some(&c.id), None)
            .unwrap();
        assert_eq!(stored.data["values"], catalog["values"]);
    }

    fn refusal_core(
        dir: &std::path::Path,
        fake: Arc<crate::workspace::ai_jobs::FakeGraph>,
        enabled: Vec<String>,
    ) -> (Arc<Core>, Connection) {
        let core = crate::workspace::test_core_with_graph(
            dir,
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake,
        );
        let c = Connection {
            id: "conn-1".into(),
            user_id: "me-id".into(),
            scopes: vec!["ChannelMessage.Read.All".into()],
            enabled,
            status: "connected".into(),
            ..Default::default()
        };
        let mut r = core.repo().unwrap();
        r.save_connection(&c).unwrap();
        let mut settings = r.settings().unwrap();
        settings.active_connection = Some(c.id.clone());
        r.settings_update(&settings).unwrap();
        r.auto_bind(&c.id).unwrap();
        let c = r.connection(&c.id).unwrap();
        drop(r);
        (core, c)
    }

    fn forbidden() -> WorkspaceError {
        WorkspaceError::new("permission_required", "Forbidden")
    }

    #[tokio::test]
    async fn channel_listing_refused_twice_stores_the_refusal_and_a_later_listing_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake.fail(&endpoint("/me/joinedTeams"), forbidden());
        fake.fail(&endpoint("/me/memberOf"), forbidden());
        let (core, c) = refusal_core(dir.path(), fake.clone(), vec!["channels".into()]);
        let err = core.discover_teams_channels(&c).await.unwrap_err();
        assert_eq!(err.code, "permission_required");
        let stored = core.repo().unwrap().connection(&c.id).unwrap();
        assert_eq!(stored.refused, vec!["channels".to_string()]);
        let snapshot = serde_json::to_value(&stored).unwrap();
        assert_eq!(snapshot["refused"], json!(["channels"]));

        fake.answer(&endpoint("/me/joinedTeams"), json!({"value": []}));
        core.discover_teams_channels(&c).await.unwrap();
        let stored = core.repo().unwrap().connection(&c.id).unwrap();
        assert!(stored.refused.is_empty());
        assert!(serde_json::to_value(&stored)
            .unwrap()
            .get("refused")
            .is_none());
    }

    #[tokio::test]
    async fn channel_listing_server_error_leaves_the_refusal_empty() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake.fail(&endpoint("/me/joinedTeams"), forbidden());
        fake.fail(
            &endpoint("/me/memberOf"),
            WorkspaceError::new("provider", "Microsoft returned 503"),
        );
        let (core, c) = refusal_core(dir.path(), fake, vec!["channels".into()]);
        assert!(core.discover_teams_channels(&c).await.is_err());
        assert!(core
            .repo()
            .unwrap()
            .connection(&c.id)
            .unwrap()
            .refused
            .is_empty());
    }

    #[tokio::test]
    async fn connection_that_never_enabled_channels_stays_empty() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake.fail(&endpoint("/me/joinedTeams"), forbidden());
        fake.fail(&endpoint("/me/memberOf"), forbidden());
        let (core, c) = refusal_core(dir.path(), fake, vec!["chats".into()]);
        assert!(core.discover_teams_channels(&c).await.is_err());
        assert!(core
            .repo()
            .unwrap()
            .connection(&c.id)
            .unwrap()
            .refused
            .is_empty());
    }

    #[test]
    fn declined_channel_consent_is_a_refusal_only_when_channels_were_requested() {
        let caps = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let chat = caps(&["Chat.Read"]);
        let channel = caps(&["Chat.Read", "channelmessage.read.all"]);
        assert_eq!(
            refused_after_consent(&caps(&["channels", "chats"]), &chat),
            vec!["channels".to_string()]
        );
        assert!(refused_after_consent(&caps(&["channels"]), &channel).is_empty());
        assert!(refused_after_consent(&caps(&["chats"]), &chat).is_empty());
    }

    fn connected(core: &Core) -> Connection {
        let c = Connection {
            id: "conn-1".into(),
            user_id: "me-id".into(),
            scopes: vec!["ChannelMessage.Read.All".into(), "Chat.Read".into()],
            enabled: vec!["channels".into(), "chats".into()],
            status: "connected".into(),
            ..Default::default()
        };
        let mut r = core.repo().unwrap();
        r.save_connection(&c).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some(c.id.clone());
        r.settings_update(&s).unwrap();
        r.connection(&c.id).unwrap()
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_session_file_held_for_a_moment_is_no_sign_out() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let core = crate::workspace::test_core(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
        );
        let c = Connection {
            id: uuid::Uuid::new_v4().to_string(),
            ..connected(&core)
        };
        let c = {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
            r.connection(&c.id).unwrap()
        };
        let private = &core.paths.private;
        let secret = crate::workspace::paths::tests::synthetic_credential();
        credentials::save(private, &c.id, &secret).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(credentials::stored_path(private, &c.id))
            .unwrap();
        let status = || core.repo().unwrap().connection(&c.id).unwrap().status;
        assert_eq!(core.access(&c).await.unwrap_err().code, "io");
        assert_eq!(status(), "connected");
        // Gone for good, it does need a new sign-in.
        drop(held);
        credentials::delete(private, &c.id).unwrap();
        assert_eq!(core.access(&c).await.unwrap_err().code, "needs_login");
        assert_eq!(status(), "needs_login");
    }

    #[tokio::test]
    async fn members_refresh_stores_each_chats_member_verdict() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake_graph.answer(
            &endpoint(CHAT_MEMBERS),
            json!({"value": [{
                "id": "19:group@thread.v2",
                "chatType": "group",
                "members": [
                    {"userId": "u-1", "displayName": "Ann", "tenantId": "tenant-b"},
                    {"userId": "u-2", "displayName": "Bo", "tenantId": "tenant-a"},
                    {"userId": "u-3", "displayName": "Cy", "tenantId": "tenant-a"},
                    {"userId": "u-4", "displayName": "Guest"}
                ]
            }]}),
        );
        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph,
        );
        let c = connected(&core);
        core.refresh_chat_members(&c).await.unwrap();
        let stored = core
            .repo()
            .unwrap()
            .record("catalog", "chats", Some(&c.id), None)
            .unwrap();
        let verdict = &stored.data["values"][0]["memberVerdict"];
        assert_eq!(
            verdict["tenants"],
            json!(["tenant-a", "tenant-b"]),
            "{verdict}"
        );
        assert_eq!(verdict["missingTenant"], true);
        assert_eq!(verdict["judged"], 4);
        assert_eq!(verdict["v"], 1);
        assert!(verdict["at"].is_i64(), "{verdict}");
    }

    #[tokio::test]
    async fn joined_teams_discovery_stores_each_teams_tenant() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake_graph.answer(
            &endpoint("/me/joinedTeams"),
            json!({"value": [{"id": "team-eng", "displayName": "Eng", "tenantId": "tenant-a"}]}),
        );
        fake_graph.answer(
            &endpoint("/teams/team-eng/channels?$select=id,displayName,membershipType"),
            json!({"value": [{"id": "19:general@thread.tacv2", "displayName": "General",
                "membershipType": "standard"}]}),
        );
        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph,
        );
        let c = connected(&core);
        core.discover_teams_channels(&c).await.unwrap();
        let stored = core
            .repo()
            .unwrap()
            .record("catalog", "channels", Some(&c.id), None)
            .unwrap();
        assert_eq!(
            stored.data["values"][0]["tenantId"], "tenant-a",
            "{}",
            stored.data
        );
        assert_eq!(
            stored.data["teams"][0]["tenantId"], "tenant-a",
            "{}",
            stored.data
        );
    }

    #[tokio::test]
    async fn failed_channel_discovery_waits_before_a_background_round_tries_again() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        let joined = endpoint("/me/joinedTeams");
        fake_graph.fail(
            &joined,
            WorkspaceError::new("provider", "Microsoft is unavailable."),
        );
        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph.clone(),
        );
        let c = Connection {
            id: "conn-1".into(),
            scopes: vec!["ChannelMessage.Read.All".into()],
            enabled: vec!["channels".into()],
            status: "connected".into(),
            ..Default::default()
        };
        let c = {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
            r.connection(&c.id).unwrap()
        };
        let tries = || fake_graph.calls().iter().filter(|u| **u == joined).count();
        core.discover_channels_when_due(&c, false).await;
        assert_eq!(tries(), 1);
        // The next rounds wait; a manual sync tries at once.
        core.discover_channels_when_due(&c, false).await;
        assert_eq!(tries(), 1);
        core.discover_channels_when_due(&c, true).await;
        assert_eq!(tries(), 2);
        core.discover_channels_when_due(&c, false).await;
        assert_eq!(tries(), 2);
        // Half an hour on, a round tries again; once it works, the wait is forgotten.
        *core
            .channel_discovery_failed
            .lock()
            .unwrap()
            .get_mut(&c.id)
            .unwrap() -= CHANNEL_DISCOVERY_RETRY;
        fake_graph.answer(&joined, json!({"value": []}));
        core.discover_channels_when_due(&c, false).await;
        assert_eq!(tries(), 3);
        assert!(core.channel_discovery_failed.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn sync_watched_channels_polls_only_rule_and_automation_channels_and_fetches_replies() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake_graph.answer(
            &endpoint(
                "/teams/team-1/channels/19%3Aops%40thread.tacv2/messages?$top=50&$expand=replies",
            ),
            json!({
                "value": [
                    {
                        "id": "root-1",
                        "replyToId": null,
                        "messageType": "message",
                        "createdDateTime": "2026-12-03T10:00:00Z",
                        "lastModifiedDateTime": "2026-12-03T10:10:00Z",
                        "body": { "contentType": "text", "content": "Deploy window open" },
                        "from": { "user": { "id": "u-1", "displayName": "Sam Rivera" } },
                        "mentions": []
                    }
                ]
            }),
        );
        fake_graph.answer(
            &endpoint(
                "/teams/team-1/channels/19%3Aops%40thread.tacv2/messages/root-1/replies?$top=25",
            ),
            json!({
                "value": [
                    {
                        "id": "reply-2",
                        "replyToId": "root-1",
                        "messageType": "message",
                        "createdDateTime": "2026-12-03T10:10:00Z",
                        "lastModifiedDateTime": "2026-12-03T10:10:00Z",
                        "body": { "contentType": "html", "content": "<at id=\"0\">Alex</at> Ready?" },
                        "from": { "user": { "id": "u-2", "displayName": "Casey Kim" } },
                        "mentions": [
                            { "id": 0, "mentioned": { "user": { "id": "me-id", "displayName": "Alex" } } }
                        ]
                    }
                ]
            }),
        );
        fake_graph.answer(
            &endpoint("/teams/team-2/channels/chan-rel/messages?$top=50&$expand=replies"),
            json!({ "value": [] }),
        );

        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph.clone(),
        );
        let c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            display_name: "Alex Taylor".into(),
            email: "alex@example.test".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["ChannelMessage.Read.All".into()],
            enabled: vec!["channels".into()],
            status: "connected".into(),
            ..Default::default()
        };
        {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
            r.auto_bind(&c.id).unwrap();
            r.put_record(&Record {
                id: "rule-ops".into(),
                kind: "comm_rule".into(),
                connection_id: None,
                workspace_id: Some("personal".into()),
                source: "local".into(),
                revision: "1".into(),
                updated_at: 1,
                data: json!({
                    "enabled": true,
                    "targetKind": "channel",
                    "targetRef": "team-1:19:ops@thread.tacv2",
                    "mode": "auto"
                }),
            })
            .unwrap();
            r.put_record(&Record {
                id: "rule-disabled".into(),
                kind: "comm_rule".into(),
                connection_id: None,
                workspace_id: Some("personal".into()),
                source: "local".into(),
                revision: "1".into(),
                updated_at: 1,
                data: json!({
                    "enabled": false,
                    "targetKind": "channel",
                    "targetRef": "team-3:chan-noisy",
                    "mode": "auto"
                }),
            })
            .unwrap();
            r.put_record(&Record {
                id: "auto-rel".into(),
                kind: "automation".into(),
                connection_id: None,
                workspace_id: Some("personal".into()),
                source: "local".into(),
                revision: "1".into(),
                updated_at: 1,
                data: json!({
                    "enabled": true,
                    "trigger": {
                        "kind": "event",
                        "event": "channel_message",
                        "channels": ["team-2:chan-rel"]
                    }
                }),
            })
            .unwrap();
        }
        let c = core.repo().unwrap().connection(&c.id).unwrap();

        let watched = watched_channels_for_connection(&core.repo().unwrap(), &c.id)
            .unwrap()
            .pairs;
        assert_eq!(
            watched,
            vec![
                ("team-1".to_string(), "19:ops@thread.tacv2".to_string()),
                ("team-2".to_string(), "chan-rel".to_string()),
            ]
        );

        let count = core
            .sync_watched_channels(&c, &watched, "2026-12-03T09:00:00Z")
            .await
            .unwrap();
        assert_eq!(count, 2);

        let calls = fake_graph.calls();
        assert!(!calls.iter().any(|u| u.contains("team-3")));

        let msgs = core
            .repo()
            .unwrap()
            .provider_records(&c.id, "message")
            .unwrap();
        assert_eq!(msgs.len(), 2);
        assert!(msgs
            .iter()
            .all(|m| m.source == "channel:team-1:19:ops@thread.tacv2"));
        assert!(msgs
            .iter()
            .all(|m| m.data["conversationId"] == "channel:team-1:19:ops@thread.tacv2:root-1"));

        // The next round reads the same thread: nothing is written, so nothing is a change.
        let before = core.repo().unwrap().revision().unwrap();
        let first = msgs.clone();
        core.sync_watched_channels(&c, &watched, "2026-12-03T09:00:00Z")
            .await
            .unwrap();
        let r = core.repo().unwrap();
        assert!(r.changes_since_rows(before).unwrap().is_empty());
        let by_id = |records: &[Record]| -> std::collections::BTreeMap<String, Value> {
            records.iter().map(|m| (m.id.clone(), json!(m))).collect()
        };
        assert_eq!(
            by_id(&r.provider_records(&c.id, "message").unwrap()),
            by_id(&first),
            "updated_at included"
        );
        drop(r);

        // The Twin marks the reply's thread relevant; the reply is edited in Teams later. The
        // edit is stored and the mark stays.
        let mut reply = first
            .iter()
            .find(|m| m.data["providerId"] == "reply-2")
            .unwrap()
            .clone();
        reply.data["twinRelevant"] = true.into();
        core.repo().unwrap().put_record(&reply).unwrap();
        fake_graph.answer(
            &endpoint(
                "/teams/team-1/channels/19%3Aops%40thread.tacv2/messages/root-1/replies?$top=25",
            ),
            json!({
                "value": [
                    {
                        "id": "reply-2",
                        "replyToId": "root-1",
                        "messageType": "message",
                        "createdDateTime": "2026-12-03T10:10:00Z",
                        "lastModifiedDateTime": "2026-12-03T10:12:00Z",
                        "body": { "contentType": "text", "content": "Ready? Window closes at 11." },
                        "from": { "user": { "id": "u-2", "displayName": "Casey Kim" } },
                        "mentions": [
                            { "id": 0, "mentioned": { "user": { "id": "me-id", "displayName": "Alex" } } }
                        ]
                    }
                ]
            }),
        );
        let before = core.repo().unwrap().revision().unwrap();
        core.sync_watched_channels(&c, &watched, "2026-12-03T09:00:00Z")
            .await
            .unwrap();
        let r = core.repo().unwrap();
        let changed: Vec<String> = r
            .changes_since_rows(before)
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert_eq!(changed, vec![reply.id.clone()], "only the edited reply");
        let edited = r.record("message", &reply.id, Some(&c.id), None).unwrap();
        assert_eq!(edited.data["text"], "Ready? Window closes at 11.");
        assert_eq!(edited.revision, "2026-12-03T10:12:00Z");
        assert_eq!(edited.data["twinRelevant"], true);
    }

    #[tokio::test]
    async fn a_new_reply_in_an_old_thread_is_read_and_a_full_channel_settles() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        let (core, c) = refusal_core(dir.path(), fake.clone(), vec!["channels".into()]);
        let post = |id: &str, at: &str| {
            json!({"id": id, "messageType": "message", "createdDateTime": at,
                "lastModifiedDateTime": at, "body": {"contentType": "text", "content": id},
                "from": {"user": {"id": "u-1", "displayName": "Sam Rivera"}}})
        };
        let thread = |id: &str, replies: Vec<Value>| {
            let mut root = post(id, "2026-10-01T09:00:00Z");
            root["replies"] = replies.into();
            root
        };
        let url = endpoint("/teams/T/channels/C/messages?$top=50&$expand=replies");
        fake.answer(
            &url,
            json!({"value": [
                thread("old", vec![post("early", "2026-10-01T10:00:00Z"), post("new", "2026-12-03T10:00:00Z")]),
                thread("quiet", vec![post("past", "2026-10-02T10:00:00Z")]),
            ]}),
        );
        let watched = vec![("T".to_string(), "C".to_string())];
        let since = "2026-12-01T00:00:00Z";
        core.sync_watched_channels(&c, &watched, since)
            .await
            .unwrap();
        let stored = |core: &Core| -> std::collections::BTreeSet<String> {
            let r = core.repo().unwrap();
            r.provider_records(&c.id, "message")
                .unwrap()
                .iter()
                .map(|m| m.data["providerId"].as_str().unwrap().to_string())
                .collect()
        };
        assert_eq!(
            stored(&core).into_iter().collect::<Vec<_>>(),
            ["new", "old"],
            "the new reply and the post it answers; the quiet thread stays out"
        );
        assert_eq!(fake.calls(), vec![url.clone()], "one request per channel");

        // More messages than are kept: the newest stay and the next round writes nothing.
        let many = (0..300)
            .map(|i| {
                post(
                    &format!("r{i}"),
                    &format!("2026-12-04T{:02}:{:02}:00Z", i / 60, i % 60),
                )
            })
            .collect();
        fake.answer(&url, json!({"value": [thread("busy", many)]}));
        core.sync_watched_channels(&c, &watched, since)
            .await
            .unwrap();
        let kept = stored(&core);
        assert_eq!(kept.len() as i64, CHANNEL_KEEP_MESSAGES);
        assert!(kept.contains("r299") && !kept.contains("r0"));
        let before = core.repo().unwrap().revision().unwrap();
        core.sync_watched_channels(&c, &watched, since)
            .await
            .unwrap();
        assert!(core
            .repo()
            .unwrap()
            .changes_since_rows(before)
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn sync_watched_channels_isolates_per_channel_403_and_continues_remaining_channels() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake_graph.fail(
            &endpoint("/teams/team-1/channels/19%3Aprivate%40thread.tacv2/messages?$top=50&$expand=replies"),
            WorkspaceError::new(
                "permission_required",
                "Forbidden: Shared/private channel requires extra membership scope",
            ),
        );
        fake_graph.answer(
            &endpoint("/teams/team-2/channels/chan-std/messages?$top=50&$expand=replies"),
            json!({
                "value": [
                    {
                        "id": "root-10",
                        "replyToId": null,
                        "messageType": "message",
                        "createdDateTime": "2026-12-03T10:00:00Z",
                        "lastModifiedDateTime": "2026-12-03T10:05:00Z",
                        "body": { "contentType": "text", "content": "Restricted thread root" },
                        "from": { "user": { "id": "u-1", "displayName": "Sam Rivera" } },
                        "mentions": []
                    },
                    {
                        "id": "root-11",
                        "replyToId": null,
                        "messageType": "message",
                        "createdDateTime": "2026-12-03T10:02:00Z",
                        "lastModifiedDateTime": "2026-12-03T10:06:00Z",
                        "body": { "contentType": "text", "content": "Standard release thread" },
                        "from": { "user": { "id": "u-2", "displayName": "Casey Kim" } },
                        "mentions": []
                    }
                ]
            }),
        );
        fake_graph.fail(
            &endpoint("/teams/team-2/channels/chan-std/messages/root-10/replies?$top=25"),
            WorkspaceError::new("permission_required", "Forbidden: Replies restricted"),
        );
        fake_graph.answer(
            &endpoint("/teams/team-2/channels/chan-std/messages/root-11/replies?$top=25"),
            json!({
                "value": [
                    {
                        "id": "reply-12",
                        "replyToId": "root-11",
                        "messageType": "message",
                        "createdDateTime": "2026-12-03T10:06:00Z",
                        "lastModifiedDateTime": "2026-12-03T10:06:00Z",
                        "body": { "contentType": "text", "content": "Green on staging" },
                        "from": { "user": { "id": "u-3", "displayName": "Robin Patel" } },
                        "mentions": []
                    }
                ]
            }),
        );

        let core = crate::workspace::test_core_with_graph(
            dir.path(),
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph,
        );
        let c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            display_name: "Alex Taylor".into(),
            email: "alex@example.test".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["ChannelMessage.Read.All".into()],
            enabled: vec!["channels".into()],
            status: "connected".into(),
            ..Default::default()
        };
        let c = {
            let mut r = core.repo().unwrap();
            r.save_connection(&c).unwrap();
            let mut s = r.settings().unwrap();
            s.active_connection = Some(c.id.clone());
            r.settings_update(&s).unwrap();
            r.auto_bind(&c.id).unwrap();
            r.connection(&c.id).unwrap()
        };

        let watched = vec![
            ("team-1".to_string(), "19:private@thread.tacv2".to_string()),
            ("team-2".to_string(), "chan-std".to_string()),
        ];
        let count = core
            .sync_watched_channels(&c, &watched, "2026-12-03T09:00:00Z")
            .await
            .unwrap();
        assert_eq!(count, 3);

        let msgs = core
            .repo()
            .unwrap()
            .provider_records(&c.id, "message")
            .unwrap();
        assert_eq!(msgs.len(), 3);
        assert!(msgs.iter().all(|m| m.source == "channel:team-2:chan-std"));

        // A channel keeps its newest messages, as a chat does: the old ones go after a poll.
        let source = "channel:team-2:chan-std";
        {
            let mut r = core.repo().unwrap();
            for i in 0..CHANNEL_KEEP_MESSAGES {
                let mut old = base_record(
                    &c.id,
                    source,
                    "message",
                    &json!({"id": format!("old-{i}")}),
                    json!({"at": 1_000 + i}),
                );
                old.data["channel"] = "chat".into();
                r.put_record(&old).unwrap();
            }
        }
        core.sync_watched_channels(&c, &watched, "2026-12-03T09:00:00Z")
            .await
            .unwrap();
        let msgs = core
            .repo()
            .unwrap()
            .provider_records(&c.id, "message")
            .unwrap();
        assert_eq!(msgs.len() as i64, CHANNEL_KEEP_MESSAGES);
        let has = |pid: &str| msgs.iter().any(|m| m.data["providerId"] == pid);
        assert!(
            has("root-10") && has("root-11") && has("reply-12"),
            "the poll's messages stay"
        );
        assert!(
            !has("old-0") && !has("old-2") && has("old-3"),
            "the oldest three go"
        );

        // When every watched channel fails with 403, surface the first error.
        let only_forbidden = vec![("team-1".to_string(), "19:private@thread.tacv2".to_string())];
        let err = core
            .sync_watched_channels(&c, &only_forbidden, "2026-12-03T09:00:00Z")
            .await
            .unwrap_err();
        assert_eq!(err.code, "permission_required");
    }

    fn watched_repo(dir: &std::path::Path) -> Arc<crate::workspace::Core> {
        let core = crate::workspace::test_core(
            dir,
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
        );
        let c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            enabled: vec!["channels".into()],
            status: "connected".into(),
            ..Default::default()
        };
        let mut r = core.repo().unwrap();
        r.save_connection(&c).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some(c.id.clone());
        r.settings_update(&s).unwrap();
        r.auto_bind(&c.id).unwrap();
        drop(r);
        core
    }

    fn local(id: &str, kind: &str, data: Value) -> Record {
        Record {
            id: id.into(),
            kind: kind.into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: "1".into(),
            updated_at: 1,
            data,
        }
    }

    #[test]
    fn watched_set_resolves_rules_through_the_catalog_and_caps_additions_at_50() {
        let dir = tempfile::tempdir().unwrap();
        let core = watched_repo(dir.path());
        let values: Vec<Value> = (1..=55)
            .map(|i| {
                json!({"teamId": "T", "channelId": format!("c{i}"),
                       "channelName": format!("ch{i:02}-support")})
            })
            .collect();
        let mut r = core.repo().unwrap();
        r.put_record(&Record {
            id: "channels".into(),
            kind: "catalog".into(),
            connection_id: Some("conn-1".into()),
            workspace_id: None,
            source: "catalog".into(),
            revision: "1".into(),
            updated_at: 1,
            data: json!({ "values": values, "teams": [] }),
        })
        .unwrap();
        r.put_record(&local(
            "rule-ops",
            "comm_rule",
            json!({"enabled": true, "targetKind": "channel", "targetRef": "T2:ops", "mode": "auto"}),
        ))
        .unwrap();
        r.put_record(&local(
            "auto-rule",
            "automation",
            json!({"enabled": true, "trigger": {"kind": "event", "event": "channel_message",
                "channels": ["T:c1"],
                "channelPatterns": [{"teams": ["T"], "match": "ends_with", "text": "support"}]}}),
        ))
        .unwrap();
        drop(r);

        let w = watched_channels_for_connection(&core.repo().unwrap(), "conn-1").unwrap();
        let pair = |t: &str, c: String| (t.to_string(), c);
        let mut expected = vec![pair("T2", "ops".into()), pair("T", "c1".into())];
        expected.extend((2..=51).map(|i| pair("T", format!("c{i}"))));
        assert_eq!(w.pairs, expected);
        assert_eq!(
            w.over_cap,
            (52..=55)
                .map(|i| pair("T", format!("c{i}")))
                .collect::<Vec<_>>()
        );
        assert!(w.needs_catalog);
        assert_eq!(MAX_RULE_CHANNELS, 50);
    }

    #[test]
    fn inbox_fyi_channels_count_toward_50_limit() {
        let dir = tempfile::tempdir().unwrap();
        let core = watched_repo(dir.path());
        let values: Vec<Value> = (1..=45)
            .map(|i| {
                json!({"teamId": "T", "channelId": format!("c{i}"),
                       "channelName": format!("ch{i:02}-support")})
            })
            .collect();
        let mut r = core.repo().unwrap();
        r.put_record(&Record {
            id: "channels".into(),
            kind: "catalog".into(),
            connection_id: Some("conn-1".into()),
            workspace_id: None,
            source: "catalog".into(),
            revision: "1".into(),
            updated_at: 1,
            data: json!({ "values": values, "teams": [] }),
        })
        .unwrap();
        // A name rule adds 45 channels.
        r.put_record(&local(
            "auto-rule",
            "automation",
            json!({"enabled": true, "trigger": {"kind": "event", "event": "channel_message",
                "channelPatterns": [{"teams": ["T"], "match": "ends_with", "text": "support"}]}}),
        ))
        .unwrap();
        let schedule = json!({"kind": "schedule", "days": [1], "time": "08:00"});
        let fyi_reads: Vec<String> = (1..=8).map(|i| format!("F:f{i}")).collect();
        // The relevance flow shows its kept posts in the Inbox: its 8 channels join, one of them
        // already added by the rule.
        let mut reads = fyi_reads.clone();
        reads.push("T:c3".into());
        r.put_record(&local(
            "auto-fyi",
            "automation",
            json!({"enabled": true, "trigger": schedule, "read": {"channels": reads},
                "relevance": {"description": "Releases", "inboxFyi": true}}),
        ))
        .unwrap();
        // Without "Also show in the Inbox" a flow's read channels are not watched.
        r.put_record(&local(
            "auto-plain",
            "automation",
            json!({"enabled": true, "trigger": schedule, "read": {"channels": ["P:p1"]},
                "relevance": {"description": "Releases"}}),
        ))
        .unwrap();
        drop(r);

        let w = watched_channels_for_connection(&core.repo().unwrap(), "conn-1").unwrap();
        let pair = |t: &str, c: String| (t.to_string(), c);
        let mut expected: Vec<_> = (1..=45).map(|i| pair("T", format!("c{i}"))).collect();
        expected.extend((1..=5).map(|i| pair("F", format!("f{i}"))));
        assert_eq!(w.pairs, expected);
        assert_eq!(
            w.over_cap,
            (6..=8)
                .map(|i| pair("F", format!("f{i}")))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn kept_by_survives_sync() {
        let dir = tempfile::tempdir().unwrap();
        let core = watched_repo(dir.path());
        let c = core.repo().unwrap().connection("conn-1").unwrap();
        let source = "channel:T:C";
        let item = |text: &str, modified: &str| json!({"id": "reply-1", "lastModifiedDateTime": modified, "text": text});
        let synced = |text: &str, modified: &str| {
            base_record(
                &c.id,
                source,
                "message",
                &item(text, modified),
                json!({"channel": "chat", "text": text}),
            )
        };
        let mut first = synced("Out now", "2026-12-03T10:00:00Z");
        core.repo()
            .unwrap()
            .commit_sync(&c, source, std::slice::from_ref(&first), &[], None, false)
            .unwrap();
        first.data["keptBy"] = json!([{"flowId": "auto-llm", "name": "LLM digest"}]);
        core.repo().unwrap().put_record(&first).unwrap();
        // Edited in Teams: the edit is stored and the mark stays.
        let edited = synced("Out now, notes attached", "2026-12-03T10:05:00Z");
        core.repo()
            .unwrap()
            .commit_sync(&c, source, &[edited], &[], None, false)
            .unwrap();
        let got = core
            .repo()
            .unwrap()
            .record("message", &first.id, Some(&c.id), None)
            .unwrap();
        assert_eq!(got.data["text"], "Out now, notes attached");
        assert_eq!(
            got.data["keptBy"],
            json!([{"flowId": "auto-llm", "name": "LLM digest"}])
        );
    }

    #[test]
    fn rule_only_automation_without_a_catalog_needs_the_catalog_and_watches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let core = watched_repo(dir.path());
        core.repo()
            .unwrap()
            .put_record(&local(
                "auto-rule",
                "automation",
                json!({"enabled": true, "trigger": {"kind": "event", "event": "channel_message",
                    "channelPatterns": [{"teams": ["T"], "match": "contains", "text": "ops"}]}}),
            ))
            .unwrap();
        let w = watched_channels_for_connection(&core.repo().unwrap(), "conn-1").unwrap();
        assert!(w.needs_catalog);
        assert!(w.pairs.is_empty());
        assert!(w.over_cap.is_empty());
    }

    fn catalog_core(
        dir: &std::path::Path,
        fake_graph: Arc<crate::workspace::ai_jobs::FakeGraph>,
    ) -> (Arc<crate::workspace::Core>, Connection) {
        let core = crate::workspace::test_core_with_graph(
            dir,
            Arc::new(crate::ai::fake::FakeRunner::new(vec![])),
            crate::workspace::ai::tests::ready(),
            fake_graph,
        );
        let c = Connection {
            id: "conn-1".into(),
            account_key: "acct-1".into(),
            user_id: "me-id".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["ChannelMessage.Read.All".into()],
            enabled: vec!["channels".into()],
            status: "connected".into(),
            ..Default::default()
        };
        let mut r = core.repo().unwrap();
        r.save_connection(&c).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some(c.id.clone());
        s.notifications = true;
        r.settings_update(&s).unwrap();
        r.auto_bind(&c.id).unwrap();
        let c = r.connection(&c.id).unwrap();
        drop(r);
        (core, c)
    }

    /// Stores a channel catalog last refreshed `age` seconds ago.
    fn stored_catalog(core: &crate::workspace::Core, age: i64, values: Value, teams: Value) {
        core.repo()
            .unwrap()
            .put_record(&Record {
                id: "channels".into(),
                kind: "catalog".into(),
                connection_id: Some("conn-1".into()),
                workspace_id: None,
                source: "catalog".into(),
                revision: id(),
                updated_at: now() - age,
                data: json!({ "values": values, "teams": teams }),
            })
            .unwrap();
    }

    fn ops_rule(core: &crate::workspace::Core) {
        core.repo()
            .unwrap()
            .put_record(&local(
                "auto-ops",
                "automation",
                json!({"id": "auto-ops", "name": "Ops watch", "enabled": true,
                    "trigger": {"kind": "event", "event": "channel_message",
                    "channelPatterns": [{"teams": ["T"], "match": "contains", "text": "ops"}]}}),
            ))
            .unwrap();
    }

    fn team_t_answers(fake_graph: &crate::workspace::ai_jobs::FakeGraph, channels: Value) {
        fake_graph.answer(
            &endpoint("/me/joinedTeams"),
            json!({"value": [{"id": "T", "displayName": "Team"}]}),
        );
        fake_graph.answer(
            &endpoint("/teams/T/channels?$select=id,displayName,membershipType"),
            json!({ "value": channels }),
        );
    }

    fn joined_calls(fake_graph: &crate::workspace::ai_jobs::FakeGraph) -> usize {
        let joined = endpoint("/me/joinedTeams");
        fake_graph.calls().iter().filter(|u| **u == joined).count()
    }

    fn notifications(core: &crate::workspace::Core) -> Vec<Job> {
        core.repo()
            .unwrap()
            .jobs()
            .unwrap()
            .into_iter()
            .filter(|j| j.kind == "notification")
            .collect()
    }

    #[tokio::test]
    async fn rule_with_no_catalog_discovers_channels_and_syncs_the_match_in_the_same_round() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        team_t_answers(
            &fake_graph,
            json!([{"id": "c7", "displayName": "ops-new", "membershipType": "standard"}]),
        );
        let messages = endpoint("/teams/T/channels/c7/messages?$top=50&$expand=replies");
        fake_graph.answer(&messages, json!({ "value": [] }));
        let (core, c) = catalog_core(dir.path(), fake_graph.clone());
        ops_rule(&core);

        let _ = core.sync(c, false).await;

        assert_eq!(joined_calls(&fake_graph), 1);
        assert!(
            fake_graph.calls().contains(&messages),
            "{:?}",
            fake_graph.calls()
        );
        // The first catalog is not news: nothing is announced.
        assert!(notifications(&core).is_empty());
    }

    #[tokio::test]
    async fn catalog_refreshes_past_its_max_age_and_only_when_a_trigger_needs_it() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        let ops_a = json!([{"id": "c1", "displayName": "ops-a"}]);
        team_t_answers(&fake_graph, ops_a.clone());
        let (core, c) = catalog_core(dir.path(), fake_graph.clone());
        let values = json!([{"teamId": "T", "channelId": "c1", "teamName": "Team",
            "channelName": "ops-a"}]);
        assert_eq!(CHANNEL_CATALOG_MAX_AGE, 1800);

        // Only an exact pick: a stale catalog is not refreshed.
        core.repo()
            .unwrap()
            .put_record(&local(
                "auto-pick",
                "automation",
                json!({"enabled": true, "trigger": {"kind": "event",
                    "event": "channel_message", "channels": ["T:c1"]}}),
            ))
            .unwrap();
        stored_catalog(&core, 5000, values.clone(), json!([]));
        core.channels_to_watch(&c, false).await.unwrap();
        assert_eq!(joined_calls(&fake_graph), 0);

        ops_rule(&core);
        stored_catalog(
            &core,
            CHANNEL_CATALOG_MAX_AGE - 1,
            values.clone(),
            json!([]),
        );
        core.channels_to_watch(&c, false).await.unwrap();
        assert_eq!(joined_calls(&fake_graph), 0);

        stored_catalog(&core, CHANNEL_CATALOG_MAX_AGE + 1, values, json!([]));
        let w = core.channels_to_watch(&c, false).await.unwrap();
        assert_eq!(joined_calls(&fake_graph), 1);
        assert_eq!(w.pairs, vec![("T".to_string(), "c1".to_string())]);
    }

    #[tokio::test]
    async fn a_team_that_fails_on_refresh_keeps_its_catalog_entries_and_watched_channel() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake_graph.answer(
            &endpoint("/me/joinedTeams"),
            json!({"value": [{"id": "T", "displayName": "Team"},
                             {"id": "U", "displayName": "Uteam"}]}),
        );
        fake_graph.answer(
            &endpoint("/teams/T/channels?$select=id,displayName,membershipType"),
            json!({"value": [{"id": "c1", "displayName": "general"}]}),
        );
        fake_graph.fail(
            &endpoint("/teams/U/channels?$select=id,displayName,membershipType"),
            WorkspaceError::new("provider", "Microsoft is unavailable."),
        );
        let (core, c) = catalog_core(dir.path(), fake_graph.clone());
        core.repo()
            .unwrap()
            .put_record(&local(
                "auto-u",
                "automation",
                json!({"enabled": true, "trigger": {"kind": "event",
                    "event": "channel_message",
                    "channelPatterns": [{"teams": ["U"], "match": "is", "text": "ops-u"}]}}),
            ))
            .unwrap();
        stored_catalog(
            &core,
            CHANNEL_CATALOG_MAX_AGE + 1,
            json!([
                {"id": "T:c0", "teamId": "T", "channelId": "c0", "teamName": "Team",
                 "channelName": "old"},
                {"id": "U:u1", "teamId": "U", "channelId": "u1", "teamName": "Uteam",
                 "channelName": "ops-u"}
            ]),
            json!([
                {"id": "T", "displayName": "Team", "channels": [{"id": "c0"}]},
                {"id": "U", "displayName": "Uteam", "channels": [{"id": "u1"}]}
            ]),
        );

        let w = core.channels_to_watch(&c, false).await.unwrap();

        assert_eq!(joined_calls(&fake_graph), 1);
        assert_eq!(w.pairs, vec![("U".to_string(), "u1".to_string())]);
        let stored = core
            .repo()
            .unwrap()
            .record("catalog", "channels", Some("conn-1"), None)
            .unwrap();
        let ids: Vec<&str> = stored.data["values"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["id"].as_str())
            .collect();
        assert_eq!(ids, vec!["T:c1", "U:u1"], "{}", stored.data);
        let teams: Vec<&str> = stored.data["teams"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["id"].as_str())
            .collect();
        assert_eq!(teams, vec!["T", "U"]);
    }

    #[tokio::test]
    async fn a_refresh_that_adds_a_rule_match_queues_one_notification_once() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        team_t_answers(
            &fake_graph,
            json!([{"id": "c1", "displayName": "ops-a"}, {"id": "c7", "displayName": "ops-new"}]),
        );
        let (core, c) = catalog_core(dir.path(), fake_graph.clone());
        ops_rule(&core);
        let prior = json!([{"teamId": "T", "channelId": "c1", "teamName": "Team",
            "channelName": "ops-a"}]);
        stored_catalog(&core, CHANNEL_CATALOG_MAX_AGE + 1, prior, json!([]));

        let w = core.channels_to_watch(&c, false).await.unwrap();
        assert!(w.pairs.contains(&("T".to_string(), "c7".to_string())));
        let notes = notifications(&core);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert_eq!(notes[0].key, "channels:auto-ops:T:c7");
        let text = notes[0].payload.to_string();
        assert!(text.contains("Team · #ops-new"), "{text}");
        assert!(text.contains("Ops watch"), "{text}");

        // The same catalog again, once it is old: nothing new to announce.
        let current = core
            .repo()
            .unwrap()
            .record("catalog", "channels", Some("conn-1"), None)
            .unwrap();
        stored_catalog(
            &core,
            CHANNEL_CATALOG_MAX_AGE + 1,
            current.data["values"].clone(),
            current.data["teams"].clone(),
        );
        core.channels_to_watch(&c, false).await.unwrap();
        assert_eq!(joined_calls(&fake_graph), 2);
        assert_eq!(notifications(&core).len(), 1);
    }

    const PERIOD_START: i64 = 1_796_000_000;

    fn at(offset: i64) -> String {
        rfc3339(PERIOD_START + offset).unwrap()
    }

    fn period_root(id: &str, created: i64, modified: i64) -> Value {
        json!({"id": id, "messageType": "message", "replyToId": null,
            "createdDateTime": at(created), "lastModifiedDateTime": at(modified),
            "body": {"content": id}})
    }

    fn period_reply(id: &str, root: &str, created: i64) -> Value {
        json!({"id": id, "messageType": "message", "replyToId": root,
            "createdDateTime": at(created), "lastModifiedDateTime": at(created),
            "body": {"content": id}})
    }

    fn roots_page_url(page: usize) -> String {
        if page == 1 {
            endpoint("/teams/T/channels/C/messages?$top=50")
        } else {
            endpoint(&format!(
                "/teams/T/channels/C/messages?$top=50&$skiptoken=p{page}"
            ))
        }
    }

    fn replies_page_url(root: &str) -> String {
        endpoint(&format!(
            "/teams/T/channels/C/messages/{root}/replies?$top=50"
        ))
    }

    fn roots_page(page: usize, roots: Vec<Value>, more: bool) -> Value {
        let mut v = json!({ "value": roots });
        if more {
            v["@odata.nextLink"] = json!(roots_page_url(page + 1));
        }
        v
    }

    fn ids(messages: &[Value]) -> Vec<String> {
        messages
            .iter()
            .map(|m| m["id"].as_str().unwrap().to_string())
            .collect()
    }

    #[tokio::test]
    async fn channel_period_old_root_with_a_new_reply_comes_as_context_with_the_reply() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake.answer(
            &roots_page_url(1),
            roots_page(
                1,
                vec![period_root("new", 100, 100), period_root("old", -500, -500)],
                false,
            ),
        );
        fake.answer(&replies_page_url("new"), json!({"value": []}));
        fake.answer(
            &replies_page_url("old"),
            json!({"value": [period_reply("late", "old", 200), period_reply("early", "old", -400),
                json!({"id": "sys", "messageType": "systemEventMessage",
                    "createdDateTime": at(300), "lastModifiedDateTime": at(300)})]}),
        );
        let (core, c) = catalog_core(dir.path(), fake.clone());
        let (messages, stopped) = core
            .channel_messages_since(&c, "T", "C", PERIOD_START, 40, 300)
            .await
            .unwrap();
        assert_eq!(ids(&messages), vec!["old", "new", "late"]);
        assert_eq!(messages[0]["context"], json!(true));
        assert!(messages[1].get("context").is_none());
        assert_eq!(messages[2]["replyToId"], json!("old"));
        assert!(messages[1]["replyToId"].is_null());
        assert_eq!(stopped, None);
        assert_eq!(
            fake.calls(),
            vec![
                roots_page_url(1),
                replies_page_url("new"),
                replies_page_url("old")
            ]
        );
    }

    #[tokio::test]
    async fn channel_period_trusting_the_bump_stops_at_a_page_with_no_recent_root() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake.answer(
            &roots_page_url(1),
            roots_page(1, vec![period_root("a", 10, 10)], true),
        );
        fake.answer(
            &roots_page_url(2),
            roots_page(2, vec![period_root("b", -900, -800)], true),
        );
        fake.answer(
            &roots_page_url(3),
            roots_page(3, vec![period_root("c", -2000, -2000)], false),
        );
        fake.answer(&replies_page_url("a"), json!({"value": []}));
        let (core, c) = catalog_core(dir.path(), fake.clone());
        let (messages, stopped) = core
            .channel_messages_in_period(&c, "T", "C", PERIOD_START, 40, 300, true)
            .await
            .unwrap();
        assert_eq!(ids(&messages), vec!["a"]);
        assert_eq!(stopped, None);
        assert_eq!(
            fake.calls(),
            vec![roots_page_url(1), replies_page_url("a"), roots_page_url(2)]
        );
    }

    #[tokio::test]
    async fn channel_period_without_the_bump_finds_a_reply_on_an_unbumped_root_and_spends_the_budget(
    ) {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        let roots: Vec<Value> = (0..50)
            .map(|i| period_root(&format!("r{i}"), -1000 - i, -1000 - i))
            .collect();
        fake.answer(&roots_page_url(1), roots_page(1, roots, true));
        for i in 0..50 {
            fake.answer(&replies_page_url(&format!("r{i}")), json!({"value": []}));
        }
        fake.answer(
            &replies_page_url("r9"),
            json!({"value": [period_reply("fresh", "r9", 50)]}),
        );
        let (core, c) = catalog_core(dir.path(), fake.clone());
        let (messages, stopped) = core
            .channel_messages_since(&c, "T", "C", PERIOD_START, 40, 300)
            .await
            .unwrap();
        assert_eq!(ids(&messages), vec!["r9", "fresh"]);
        assert_eq!(messages[0]["context"], json!(true));
        assert_eq!(stopped, Some("calls"));
        assert_eq!(fake.calls().len(), 40);
    }

    #[tokio::test]
    async fn channel_period_sixty_active_roots_stop_at_exactly_forty_calls() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        let roots = |range: std::ops::Range<i64>| -> Vec<Value> {
            range
                .map(|i| period_root(&format!("a{i}"), 1000 - i, 1000 - i))
                .collect()
        };
        fake.answer(&roots_page_url(1), roots_page(1, roots(0..50), true));
        fake.answer(&roots_page_url(2), roots_page(2, roots(50..60), false));
        for i in 0..60 {
            fake.answer(&replies_page_url(&format!("a{i}")), json!({"value": []}));
        }
        let (core, c) = catalog_core(dir.path(), fake.clone());
        let (messages, stopped) = core
            .channel_messages_since(&c, "T", "C", PERIOD_START, 40, 300)
            .await
            .unwrap();
        assert_eq!(stopped, Some("calls"));
        assert_eq!(fake.calls().len(), 40);
        assert_eq!(messages.len(), 50);
    }

    #[tokio::test]
    async fn channel_period_follows_a_thread_past_its_first_page_of_replies() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        fake.answer(
            &roots_page_url(1),
            roots_page(1, vec![period_root("busy", 10, 400)], false),
        );
        let second = format!("{}&$skiptoken=r2", replies_page_url("busy"));
        fake.answer(
            &replies_page_url("busy"),
            json!({"value": [period_reply("r-a", "busy", 20)], "@odata.nextLink": second}),
        );
        fake.answer(&second, json!({"value": [period_reply("r-b", "busy", 30)]}));
        let (core, c) = catalog_core(dir.path(), fake.clone());
        let (messages, stopped) = core
            .channel_messages_since(&c, "T", "C", PERIOD_START, 40, 300)
            .await
            .unwrap();
        assert_eq!(ids(&messages), vec!["busy", "r-a", "r-b"]);
        assert_eq!(stopped, None);
        assert_eq!(
            fake.calls(),
            vec![roots_page_url(1), replies_page_url("busy"), second]
        );

        // With the budget spent inside the thread the read says it stopped at the call limit.
        let dir = tempfile::tempdir().unwrap();
        let (core, c) = catalog_core(dir.path(), fake.clone());
        let (messages, stopped) = core
            .channel_messages_since(&c, "T", "C", PERIOD_START, 2, 300)
            .await
            .unwrap();
        assert_eq!(ids(&messages), vec!["busy", "r-a"]);
        assert_eq!(stopped, Some("calls"));
    }

    #[tokio::test]
    async fn legacy_channel_entries_stay_in_the_watched_set() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        let (core, _c) = catalog_core(dir.path(), fake_graph);
        core.repo()
            .unwrap()
            .put_record(&local(
                "auto-legacy",
                "automation",
                json!({"id": "auto-legacy", "name": "Legacy", "enabled": true,
                    "trigger": {"kind": "event", "event": "channel_message",
                    "channels": [{"teamId": "T", "channelId": "c1"}, "Team · #Release"]}}),
            ))
            .unwrap();
        stored_catalog(
            &core,
            10,
            json!([{"id": "U:r1", "teamId": "U", "channelId": "r1", "teamName": "Team",
                "channelName": "Release"}]),
            json!([]),
        );
        let w = watched_channels_for_connection(&core.repo().unwrap(), "conn-1").unwrap();
        assert_eq!(
            w.pairs,
            vec![
                ("T".to_string(), "c1".to_string()),
                ("U".into(), "r1".into())
            ]
        );
    }

    #[tokio::test]
    async fn an_editor_refresh_announces_a_channel_newly_matched_by_a_name_rule() {
        let dir = tempfile::tempdir().unwrap();
        let fake_graph = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        team_t_answers(
            &fake_graph,
            json!([{"id": "c1", "displayName": "ops-a"}, {"id": "c2", "displayName": "ops-b"}]),
        );
        let (core, c) = catalog_core(dir.path(), fake_graph.clone());
        ops_rule(&core);
        stored_catalog(
            &core,
            10,
            json!([{"id": "T:c1", "teamId": "T", "channelId": "c1", "teamName": "Team",
                "channelName": "ops-a"}]),
            json!([{"id": "T", "displayName": "Team", "channels": [{"id": "c1"}]}]),
        );

        let catalog = core.refresh_channel_catalog(&c).await.unwrap();

        assert_eq!(catalog["values"].as_array().unwrap().len(), 2);
        let sent = notifications(&core);
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0].payload["title"], "Ops watch");
        assert_eq!(
            sent[0].payload["body"],
            "New channel matched: Team · #ops-b"
        );
        // A second refresh finds nothing new to announce.
        core.refresh_channel_catalog(&c).await.unwrap();
        assert_eq!(notifications(&core).len(), 1);
    }

    #[tokio::test]
    async fn channel_period_keeps_the_newest_three_hundred_of_three_hundred_fifty() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(crate::workspace::ai_jobs::FakeGraph::default());
        // 7 roots with 49 replies each: 350 messages, created one second apart.
        let roots: Vec<Value> = (0..7)
            .rev()
            .map(|r| period_root(&format!("t{r}"), r * 50, r * 50 + 49))
            .collect();
        fake.answer(&roots_page_url(1), roots_page(1, roots, false));
        for r in 0..7 {
            let root = format!("t{r}");
            let replies: Vec<Value> = (1..50)
                .map(|k| period_reply(&format!("t{r}-{k}"), &root, r * 50 + k))
                .collect();
            fake.answer(&replies_page_url(&root), json!({ "value": replies }));
        }
        let (core, c) = catalog_core(dir.path(), fake.clone());
        let (messages, stopped) = core
            .channel_messages_since(&c, "T", "C", PERIOD_START, 40, 300)
            .await
            .unwrap();
        assert_eq!(stopped, Some("cap"));
        assert_eq!(messages.len(), 300);
        assert_eq!(messages[0]["id"], json!("t1"));
        assert_eq!(messages[299]["id"], json!("t6-49"));
    }
}
