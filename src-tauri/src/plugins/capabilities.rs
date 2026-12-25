//! The capability catalog (DESIGN 7.1, 7.2): every `uses` key Echo defines, how far Connect
//! supports it, and the permission sheet's line for it. The sheet's words are written here, never
//! taken from the plugin, so a plugin can't describe itself kindly.
//!
//! The words a manifest supplies (hosts, kinds, commands, folder descriptions) are untrusted:
//! each is checked to a plain charset and length before it enters a line, else the sheet is
//! refused (`BadValue`). The UI must still render a line with `textContent`/escaping, never as HTML.
use super::manifest::{Manifest, ManifestError};
use serde::Serialize;
use serde_json::Value;
use std::borrow::Cow;

/// How far Connect supports a capability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "status", content = "limit", rename_all = "snake_case")]
pub enum Support {
    Supported,
    /// Works, with the limit stated (for some keys, what this plugin's request misses).
    Partial(Cow<'static, str>),
    /// Installable with a warning; its calls fail with "unsupported" (DESIGN 7.2).
    Unsupported,
    /// The plugin can't be installed; the reason is shown on its sheet.
    Blocking(&'static str),
}

/// The sheet key of the `tasks` role (`provides: ["tasks"]`): the role is granted only once
/// it is agreed to.
pub const TASKS_KEY: &str = "provides_tasks";
/// Its words, as Todoist 1.1.0's users agreed to them.
pub const TASKS_TEXT: &str =
    "Hold your tasks: what you add and change in Connect goes to it, and Connect shows the tasks it lists.";

/// One line of the permission sheet.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SheetLine {
    pub key: String,
    pub text: String,
    pub support: Support,
}

/// Every key Echo defines for `uses`, with Connect's status for it, and Connect's own `codemie`.
pub const CATALOG: &[(&str, Support)] = &[
    ("knowledge", Support::Blocking("Needs Connect's Knowledge engine (coming later)")),
    (
        "claude",
        Support::Partial(Cow::Borrowed("In a folder you gave it, Claude works as in Echo; anywhere else it only answers, with no tools")),
    ),
    ("schedule", Support::Supported),
    (
        "deliver",
        Support::Partial(Cow::Borrowed("Teams and mail messages wait for your review in Connect; nothing is sent on its own")),
    ),
    ("deliver_provider", Support::Supported),
    ("network", Support::Supported),
    ("channel", Support::Unsupported),
    ("brain_source", Support::Unsupported),
    ("export", Support::Unsupported),
    ("sessions", Support::Unsupported),
    ("folders", Support::Supported),
    (
        "echo",
        // Per plugin (`echo_support`): what it asks for that Connect doesn't have.
        Support::Partial(Cow::Borrowed("Connect fills this from your mail, chat and calendar; thread stages, tasks and Echo's background jobs aren't provided")),
    ),
    (
        "events",
        // Per plugin (`events_support`): what it hears that Connect doesn't send.
        Support::Partial(Cow::Borrowed("Only meeting_soon, minutes_written, transcribed, sources_changed and shared_changed are sent")),
    ),
    ("files", Support::Unsupported),
    ("work", Support::Supported),
    ("signin", Support::Partial(Cow::Borrowed("Only GitHub sign-in is available"))),
    ("scripts", Support::Supported),
    (
        "ai",
        Support::Partial(Cow::Borrowed(
            "Connect already runs Claude through your CodeMie profile (Settings → Claude); it adds no other profile",
        )),
    ),
    ("skills", Support::Supported),
    ("m365", Support::Supported),
    ("replyContext", Support::Supported),
    ("codemie", Support::Supported),
];

pub fn support_of(key: &str) -> Option<Support> {
    CATALOG
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, s)| s.clone())
}

/// How far Connect supports what this plugin asks under `key`, where that depends on the request
/// (`events`, `echo`); the catalog's status otherwise.
fn support_for(key: &str, v: &Value) -> Option<Support> {
    match key {
        "events" => Some(events_support(v)),
        "echo" => Some(echo_support(v)),
        "network" => Some(network_support(v)),
        "scripts" => Some(if v.is_object() {
            Support::Unsupported
        } else {
            Support::Supported
        }),
        _ => support_of(key),
    }
}

/// What `network.web` asks for, as Echo's sheet says it.
const PUBLIC_WEB: &str = "web pages on the public internet (https), and send what it knows to \
                          any site through the addresses it opens";

/// `network`: supported, but for `web` (Echo 0.10.3: any https page on the public internet),
/// which Connect doesn't give: partial when the plugin also reaches addresses Connect does give,
/// unsupported when the public web is all it asks for.
fn network_support(v: &Value) -> Support {
    if !flag(v, "web").unwrap_or(false) {
        return Support::Supported;
    }
    let reaches = !words(v, "hosts", 20, is_host)
        .unwrap_or_default()
        .is_empty()
        || !words(v, "hosts_from", 8, is_name)
            .unwrap_or_default()
            .is_empty()
        || flag(v, "ask").unwrap_or(false);
    if reaches {
        Support::Partial(Cow::Borrowed(
            "Connect doesn't let it read pages on the public internet, only the addresses named here",
        ))
    } else {
        Support::Unsupported
    }
}

/// `events`: supported when every event it hears that can happen in Connect is sent; partial,
/// naming them, for those Connect doesn't send, or when nothing it hears happens in Connect.
fn events_support(v: &Value) -> Support {
    let on = words(v, "on", 20, is_name).unwrap_or_default();
    let missing: Vec<&str> = on
        .iter()
        .map(String::as_str)
        .filter(|e| !SENT.contains(e) && !NEVER.contains(e))
        .collect();
    if !missing.is_empty() {
        return Support::Partial(format!("Connect doesn't send {}", missing.join(", ")).into());
    }
    if !on.iter().any(|e| SENT.contains(&e.as_str())) {
        return Support::Partial(Cow::Borrowed("None of what it hears happens in Connect"));
    }
    Support::Supported
}

/// `echo`: supported when Connect answers every read and write it asks for; partial, naming
/// what it lacks, or saying clients and threads read as empty (Connect has neither).
fn echo_support(v: &Value) -> Support {
    let read = words(v, "read", 20, is_name).unwrap_or_default();
    let write = words(v, "write", 20, is_name).unwrap_or_default();
    let mut lacking: Vec<String> = read
        .iter()
        .filter(|k| !ECHO_READS.iter().any(|(x, _)| x == k))
        .cloned()
        .collect();
    for k in &write {
        match k.as_str() {
            "dictionary" => {}
            "thread_stage" => lacking.push("thread stages".into()),
            "tasks" => lacking.push("tasks".into()),
            other => lacking.push(other.to_string()),
        }
    }
    if flag(v, "jobs").unwrap_or(false) {
        lacking.push("background jobs".into());
    }
    let empty = read.iter().any(|k| k == "clients" || k == "threads");
    const EMPTY: &str = "Connect has no clients or threads, so they read as empty";
    match (lacking.is_empty(), empty) {
        (true, false) => Support::Supported,
        (true, true) => Support::Partial(Cow::Borrowed(EMPTY)),
        (false, false) => {
            Support::Partial(format!("Connect doesn't provide {}", or_words(&lacking)).into())
        }
        (false, true) => Support::Partial(
            format!(
                "Connect doesn't provide {}; it has no clients or threads, so they read as empty",
                or_words(&lacking)
            )
            .into(),
        ),
    }
}

/// "a", "a or b", "a, b or c".
fn or_words(w: &[String]) -> String {
    match w {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// The sheet for a manifest: a line per Connect feature it turns on (`features`), then one per
/// `uses` key: Blocking, Unsupported, Partial, then Supported, each alphabetical. An unknown
/// key, or a value that can't be read, refuses it all.
pub fn sheet(m: &Manifest) -> Result<Vec<SheetLine>, ManifestError> {
    let mut lines = m
        .uses
        .iter()
        .map(|(key, value)| {
            let support =
                support_for(key, value).ok_or_else(|| ManifestError::UnknownKey(key.clone()))?;
            let bad = |why: String| ManifestError::BadValue {
                key: key.clone(),
                why,
            };
            // `skills` is a plain `true` in Echo's manifests; `scripts` is a list; every other key
            // is an object.
            let plain_true = key == "skills" && value == &Value::Bool(true);
            if key != "scripts" && !(value.is_object() || plain_true) {
                return Err(bad("it must be an object".into()));
            }
            let text = describe(key, value).map_err(bad)?;
            Ok(SheetLine {
                key: key.clone(),
                text,
                support,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    // `replyContext` also states which of its two reads it asks for, one line each.
    if let Some(v) = m.uses.get("replyContext") {
        for (sub, text) in REPLY_CONTEXT_READS {
            let on = flag(v, sub).map_err(|why| ManifestError::BadValue {
                key: "replyContext".into(),
                why,
            })?;
            if on {
                lines.push(SheetLine {
                    key: format!("replyContext.{sub}"),
                    text: (*text).into(),
                    support: Support::Supported,
                });
            }
        }
    }
    // Holding the user's tasks replaces Connect's own list, so it is agreed to like any `uses`.
    if m.provides.iter().any(|r| r == "tasks") {
        lines.push(SheetLine {
            key: TASKS_KEY.into(),
            text: TASKS_TEXT.into(),
            support: Support::Supported,
        });
    }
    // What stops an install first, then what won't work, what works with limits, what works.
    let rank = |s: &Support| match s {
        Support::Blocking(_) => 0,
        Support::Unsupported => 1,
        Support::Partial(_) => 2,
        Support::Supported => 3,
    };
    lines.sort_by(|a, b| (rank(&a.support), &a.key).cmp(&(rank(&b.support), &b.key)));
    // Before them, the "Turns on" block: each Connect feature it turns on, in Connect's words.
    let mut out: Vec<SheetLine> = super::features::turns_on(m)
        .into_iter()
        .map(|f| SheetLine {
            key: super::features::sheet_key(f.id),
            text: format!("{}: {}", f.label, f.sheet.join(" ")),
            support: Support::Supported,
        })
        .collect();
    out.extend(lines);
    Ok(out)
}

/// A list of plain words from the manifest: at most `max` of them, each `ok` and not longer than
/// 40 characters unless `ok` says otherwise.
fn words(v: &Value, key: &str, max: usize, ok: fn(&str) -> bool) -> Result<Vec<String>, String> {
    let list = match v.get(key) {
        None | Some(Value::Null) => return Ok(vec![]),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(format!("\"{key}\" must be a list")),
    };
    if list.len() > max {
        return Err(format!("\"{key}\" lists more than {max}"));
    }
    list.iter()
        .map(|x| {
            x.as_str()
                .filter(|w| ok(w))
                .map(str::to_string)
                .ok_or(format!("\"{key}\" holds a value that isn't a plain word"))
        })
        .collect()
}

fn is_name(w: &str) -> bool {
    (1..=40).contains(&w.len())
        && w.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
fn is_kind(w: &str) -> bool {
    (1..=24).contains(&w.len())
        && w.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}
fn is_host(w: &str) -> bool {
    w.len() <= 253
        && w.contains('.')
        && w.split('.')
            .all(|l| !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-'))
        && w.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}
fn is_program(w: &str) -> bool {
    (1..=64).contains(&w.len())
        && w.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}
/// Free text (a folder description, a file path): one line, no control or direction-changing
/// characters, bounded.
fn is_text(w: &str, max: usize) -> bool {
    !w.trim().is_empty()
        && w.chars().count() <= max
        && !w.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061C}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
        })
}
fn is_path(w: &str) -> bool {
    is_text(w, 200)
}

fn flag(v: &Value, key: &str) -> Result<bool, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("\"{key}\" is true or false")),
    }
}

fn join_words(w: &[String]) -> String {
    match w {
        [] => String::new(),
        [a] => a.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn quoted(w: &[String]) -> Vec<String> {
    w.iter().map(|x| format!("\"{x}\"")).collect()
}

fn title_case(k: &str) -> String {
    let mut c = k.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// What Echo's `echo.read` and `echo.write` names mean, in the sheet's words.
const ECHO_READS: &[(&str, &str)] = &[
    ("clients", "the names of your clients"),
    ("threads", "your threads' names and stages"),
    ("people", "who the people in your mail and meetings are"),
    ("dictionary", "your dictionary"),
    ("sources", "your calls, mail and chat"),
    ("source", "your calls, mail and chat"),
    ("calls", "your calls' minutes and transcripts"),
    ("me", "your name and email address"),
    ("recording", "whether a call is being recorded"),
];
const ECHO_WRITES: &[(&str, &str)] = &[
    ("dictionary", "Add names to your dictionary"),
    (
        "thread_stage",
        "Change your threads' stage (not provided in Connect)",
    ),
    (
        "tasks",
        "Add and update tasks in your threads (not provided in Connect)",
    ),
];
const EVENTS: &[(&str, &str)] = &[
    ("meeting_soon", "a meeting is about to start"),
    ("call_started", "a call starts"),
    ("call_ended", "a call ends"),
    ("recording_started", "a recording starts"),
    ("recording_stopped", "a recording stops"),
    ("transcribed", "a call's transcript is ready"),
    ("minutes_written", "a call's minutes are written"),
    ("thread_synced", "a thread's work is updated"),
    ("sources_changed", "your mail, chat or calendar change"),
    ("threads_changed", "a thread is renamed, merged or deleted"),
    ("shared_changed", "a value its plugins share changes"),
];
/** The events Connect sends (the call and recording ones while meeting recording is on). */
const SENT: &[&str] = &[
    "meeting_soon",
    "call_started",
    "call_ended",
    "recording_started",
    "recording_stopped",
    "transcribed",
    "minutes_written",
    "sources_changed",
    "shared_changed",
];
/** The events Connect sends only while meeting recording is on. */
const WHILE_RECORDING: &[&str] = &[
    "call_started",
    "call_ended",
    "recording_started",
    "recording_stopped",
];
/** Events Echo defines for things Connect doesn't have: it keeps no threads, so these never
 *  happen there. */
const NEVER: &[&str] = &["thread_synced", "threads_changed"];
/** What `m365.read` names mean. */
const M365_READS: &[(&str, &str)] = &[("mail", "your Outlook mail"), ("chats", "Teams chats")];

/** The parts of `uses.codemie`, in the sheet's words: one line to agree to, in which each part the
 *  plugin asks for stands on a line of its own. */
const CODEMIE_PARTS: &[(&str, &str)] = &[
    ("chat", "Your CodeMie assistants and chats: read them, and send messages as you, with what this plugin knows. Assistants act with their own tools, and some run without asking, also ones that change something. Connect loads the assistants’ pictures, also from the web addresses their authors gave"),
    ("files", "Files you choose: send them to CodeMie, and save files from answers where you say"),
    ("skills", "CodeMie skills: read them, and ask to install them. Connect shows every file first"),
    ("analytics", "CodeMie analytics: read the usage your account can see. For an admin that includes other people’s usage"),
];

/** What `replyContext.text` and `replyContext.sent` mean, in the sheet's words. */
const REPLY_CONTEXT_READS: &[(&str, &str)] = &[
    ("text", "Reads the message you're replying to."),
    ("sent", "Reads messages you sent."),
];

fn describe(key: &str, v: &Value) -> Result<String, String> {
    match key {
        "knowledge" => Ok("Read and edit your Knowledge vaults".into()),
        "replyContext" => Ok("Helps write your replies: adds style, playbooks, rules and facts to drafts; sees who you're replying to and the subject".into()),
        "claude" => Ok("Ask Claude questions on your behalf".into()),
        "schedule" => Ok("Work on its own on a schedule while Connect is open".into()),
        "deliver" => {
            let to = words(v, "to", 8, is_kind)?;
            if to.is_empty() {
                return Err(
                    "it names no way to send (teams, mail, today, or one a plugin adds)".into(),
                );
            }
            let words: Vec<String> = to
                .iter()
                .map(|t| match t.as_str() {
                    "teams" => "Teams (a message to yourself)".to_string(),
                    "today" => "your Today page".to_string(),
                    "mail" => "mail (to yourself)".to_string(),
                    k => format!("{} (through the plugin that adds it)", title_case(k)),
                })
                .collect();
            Ok(format!("Send you messages through {}", join_words(&words)))
        }
        "deliver_provider" => {
            let kinds = words(v, "kinds", 8, is_kind)?;
            if kinds.is_empty() {
                return Err("it names no way to send".into());
            }
            let words: Vec<String> = kinds.iter().map(|k| title_case(k)).collect();
            Ok(format!(
                "Add a way to send you things: {}",
                join_words(&words)
            ))
        }
        "network" => {
            let hosts = words(v, "hosts", 20, is_host)?;
            let from = words(v, "hosts_from", 8, is_name)?;
            // `web` (Echo 0.10.3): any https page on the public internet (`network_support`).
            let web = flag(v, "web")?;
            if hosts.is_empty() && from.is_empty() {
                if web {
                    let ask = if flag(v, "ask")? {
                        "Fetch one web page from an address you type in Connect's box; read"
                    } else {
                        "Read"
                    };
                    return Ok(format!("{ask} {PUBLIC_WEB}"));
                }
                return Err("it names no host (hosts, hosts_from)".into());
            }
            let mut parts = vec![];
            if !hosts.is_empty() {
                parts.push(join_words(&hosts));
            }
            if !from.is_empty() {
                let s = if from.len() == 1 {
                    "setting"
                } else {
                    "settings"
                };
                parts.push(format!(
                    "the addresses you enter in its {s} {}",
                    join_words(&quoted(&from))
                ));
            }
            let mut text = format!("Connect to {}", parts.join(" and to "));
            if flag(v, "ask")? {
                text.push_str(" and fetch one web page from an address you type in Connect's box");
            }
            if web {
                text.push_str("; read ");
                text.push_str(PUBLIC_WEB);
            }
            Ok(text)
        }
        "channel" => {
            let p = v.get("plugin").and_then(Value::as_str).unwrap_or("");
            let name = p
                .strip_suffix("@claude-plugins-official")
                .filter(|n| !n.is_empty() && n.split('-').all(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase())))
                .ok_or("it must name a channel plugin of claude-plugins-official, like telegram@claude-plugins-official")?;
            let shown = name
                .split('-')
                .map(title_case)
                .collect::<Vec<_>>()
                .join(" ");
            Ok(format!("Let you reach your Claude session through {shown}"))
        }
        "brain_source" => Ok("Add a folder you pick as a source for search".into()),
        "export" => {
            let what = words(v, "what", 4, is_name)?;
            if what.is_empty() {
                return Err("it names nothing to write (minutes, people)".into());
            }
            Ok(format!(
                "Write copies of your {} into a folder you pick",
                join_words(&what)
            ))
        }
        "sessions" => {
            let mut parts = vec![];
            if flag(v, "skills")? {
                parts.push("give Claude skills of its own".to_string());
            }
            if flag(v, "read")? {
                parts.push("let Claude read the folders you give it".to_string());
            }
            if flag(v, "hints")? {
                parts.push(
                    "tell Claude what it knows about the client or thread you have open"
                        .to_string(),
                );
            }
            let commands = words(v, "commands", 20, is_name)?;
            if !commands.is_empty() {
                parts.push(format!(
                    "let Claude run its commands {} without asking",
                    join_words(&quoted(&commands))
                ));
            }
            if parts.is_empty() {
                return Err("it adds nothing (skills, read, hints, commands)".into());
            }
            let mut text = parts.join("; ");
            text[..1].make_ascii_uppercase();
            Ok(text)
        }
        "folders" => {
            let what = match v.get("what") {
                None | Some(Value::Null) => "folders",
                Some(Value::String(w)) if is_text(w, 60) => w.trim(),
                Some(_) => return Err("\"what\" is a few plain words".into()),
            };
            Ok(if flag(v, "write")? {
                format!("Read, and may write, move and delete files in the {what} you choose")
            } else {
                format!("Read files in the {what} you choose")
            })
        }
        "echo" => {
            let read = words(v, "read", 20, is_name)?;
            let write = words(v, "write", 20, is_name)?;
            let jobs = flag(v, "jobs")?;
            if read.is_empty() && write.is_empty() && !jobs {
                return Err("it asks for nothing (read, write, jobs)".into());
            }
            let mut lines = vec![];
            let mut said: Vec<String> = vec![];
            for k in &read {
                if let Some((_, w)) = ECHO_READS.iter().find(|(x, _)| x == k) {
                    if !said.iter().any(|s| s == w) {
                        said.push((*w).to_string());
                    }
                }
            }
            if !said.is_empty() {
                lines.push(format!("Read {} in Connect", join_words(&said)));
            }
            for (k, w) in ECHO_WRITES {
                if write.iter().any(|x| x == k) {
                    lines.push((*w).to_string());
                }
            }
            if jobs {
                lines.push("Show and tune background jobs (not provided in Connect)".to_string());
            }
            let unknown: Vec<String> = read
                .iter()
                .filter(|k| !ECHO_READS.iter().any(|(x, _)| x == k))
                .chain(
                    write
                        .iter()
                        .filter(|k| !ECHO_WRITES.iter().any(|(x, _)| x == k)),
                )
                .cloned()
                .collect();
            if !unknown.is_empty() {
                lines.push(format!(
                    "Ask for things Connect doesn't have: {}",
                    unknown.join(", ")
                ));
            }
            Ok(lines.join(". "))
        }
        "events" => {
            let on = words(v, "on", 20, is_name)?;
            if on.is_empty() {
                return Err("it hears nothing".into());
            }
            let known: Vec<String> = EVENTS
                .iter()
                .filter(|(k, _)| SENT.contains(k) && on.iter().any(|o| o == k))
                .map(|(_, w)| (*w).to_string())
                .collect();
            let never: Vec<String> = on
                .iter()
                .filter(|o| NEVER.contains(&o.as_str()))
                .cloned()
                .collect();
            let missing: Vec<String> = on
                .iter()
                .filter(|o| !SENT.contains(&o.as_str()) && !NEVER.contains(&o.as_str()))
                .cloned()
                .collect();
            let mut lines = vec![];
            if !known.is_empty() {
                lines.push(format!("Know when {}", join_words(&known)));
            }
            if on.iter().any(|o| WHILE_RECORDING.contains(&o.as_str())) {
                lines.push("Calls and recordings are told while meeting recording is on".into());
            }
            if !never.is_empty() {
                lines.push(format!(
                    "Never happen in Connect, which keeps no threads: {}",
                    never.join(", ")
                ));
            }
            if !missing.is_empty() {
                lines.push(format!(
                    "Ask to hear about things Connect doesn't send: {}",
                    missing.join(", ")
                ));
            }
            Ok(lines.join(". "))
        }
        "files" => {
            let files = words(v, "read", 5, is_path)?;
            if files.is_empty() {
                return Err("it names no file".into());
            }
            Ok(format!(
                "Read these files of other apps on this computer: {}",
                join_words(&quoted(&files))
            ))
        }
        "work" => Ok("Add its items to your Today page's My work".into()),
        "codemie" => {
            let known = |part: &String| CODEMIE_PARTS.iter().any(|(p, _)| p == part);
            if v.as_object().is_some_and(|o| !o.keys().all(known)) {
                return Err("it asks for a part Connect doesn't know (chat, files, skills, analytics)".into());
            }
            let mut said = vec![];
            for (part, text) in CODEMIE_PARTS {
                if flag(v, part)? {
                    said.push(*text);
                }
            }
            if said.is_empty() {
                return Err("it asks for nothing (chat, files, skills, analytics)".into());
            }
            Ok(said.join("\n"))
        }
        "skills" => {
            Ok("Add a skill to your own Claude Code, only when you click and confirm".into())
        }
        "m365" => {
            let read = words(v, "read", 8, is_name)?;
            if read.is_empty() {
                return Err("it asks to read nothing (mail, chats)".into());
            }
            let known: Vec<String> = M365_READS
                .iter()
                .filter(|(k, _)| read.iter().any(|r| r == k))
                .map(|(_, w)| (*w).to_string())
                .collect();
            let unknown: Vec<String> = read
                .iter()
                .filter(|r| !M365_READS.iter().any(|(k, _)| k == r))
                .cloned()
                .collect();
            let mut lines = vec![];
            if !known.is_empty() {
                lines.push(format!("Read {}, never send", join_words(&known)));
            }
            if !unknown.is_empty() {
                lines.push(format!(
                    "Ask for things Connect doesn't have: {}",
                    unknown.join(", ")
                ));
            }
            Ok(lines.join(". "))
        }
        "signin" => {
            let hosts = words(v, "hosts", 4, is_host)?;
            if hosts.is_empty() {
                return Err("it names no host".into());
            }
            let mut text = format!(
                "Use the sign-in saved on this computer for {0} (GitHub CLI or git): it can act as you on {0} and send that access to the places it talks to",
                join_words(&hosts)
            );
            if flag(v, "keep")? {
                text.push_str("; it may sign you in itself and keep that sign-in");
            }
            Ok(text)
        }
        "scripts" => {
            if v.is_object() {
                let _ = words(v, "run", 20, is_path)?;
                return Ok(
                    "Run programs from its package on this computer with your rights".into(),
                );
            }
            let list = super::scripts::declared(v)?;
            let named: Vec<String> = list
                .iter()
                .map(|s| {
                    if s.timeout > 300 {
                        let limit = if s.timeout % 60 == 0 {
                            format!("{} min", s.timeout / 60)
                        } else {
                            format!("{} s", s.timeout)
                        };
                        format!("{}/{} (up to {limit})", s.skill, s.script)
                    } else {
                        format!("{}/{}", s.skill, s.script)
                    }
                })
                .collect();
            Ok(format!(
                "Run programs from its package on this computer with your rights; they can reach the network: {}",
                named.join(", ")
            ))
        }
        "ai" => {
            let command = v
                .pointer("/wrapper/command")
                .and_then(Value::as_str)
                .filter(|c| is_program(c))
                .ok_or("it offers no wrapper command that is one plain program name")?;
            Ok(format!(
                "Offer an AI profile that starts {command}, a program you install yourself: it sees and can change everything sent to Claude"
            ))
        }
        _ => unreachable!("support_of vets the key"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::manifest::{parse_manifest, MANIFEST_FILE};
    use serde_json::json;

    fn manifest_with(uses: Value) -> Manifest {
        let d = tempfile::tempdir().unwrap();
        let j = json!({"id": "hello", "name": "Hello", "version": "1.0.0", "uses": uses});
        std::fs::write(d.path().join(MANIFEST_FILE), j.to_string()).unwrap();
        parse_manifest(d.path()).unwrap()
    }

    #[test]
    fn a_task_provider_asks_to_hold_your_tasks() {
        let d = tempfile::tempdir().unwrap();
        let j = json!({"id": "todo", "name": "Todo", "version": "1.0.0",
            "requires": ["tasks_provider"], "provides": ["tasks"],
            "uses": {"network": {"hosts": ["api.todoist.com"]}}});
        std::fs::write(d.path().join(MANIFEST_FILE), j.to_string()).unwrap();
        let lines = sheet(&parse_manifest(d.path()).unwrap()).unwrap();
        let got: Vec<(&str, &str)> = lines
            .iter()
            .map(|l| (l.key.as_str(), l.text.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("network", "Connect to api.todoist.com"),
                (TASKS_KEY, TASKS_TEXT),
            ]
        );
        assert!(lines.iter().all(|l| l.support == Support::Supported));
        let plain = manifest_with(json!({"network": {"hosts": ["api.todoist.com"]}}));
        assert!(sheet(&plain).unwrap().iter().all(|l| l.key != TASKS_KEY));
    }

    #[test]
    fn reply_context_sheet_has_three_lines() {
        let m = manifest_with(json!({"replyContext": {"text": true, "sent": true}}));
        let lines = sheet(&m).unwrap();
        let got: Vec<(&str, &str)> = lines
            .iter()
            .map(|l| (l.key.as_str(), l.text.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("replyContext", "Helps write your replies: adds style, playbooks, rules and facts to drafts; sees who you're replying to and the subject"),
                ("replyContext.sent", "Reads messages you sent."),
                ("replyContext.text", "Reads the message you're replying to."),
            ]
        );
        assert!(lines.iter().all(|l| l.support == Support::Supported));
        // Sub-lines appear only when their flag is truthy.
        let only = sheet(&manifest_with(
            json!({"replyContext": {"text": true, "sent": false}}),
        ))
        .unwrap();
        let keys: Vec<&str> = only.iter().map(|l| l.key.as_str()).collect();
        assert_eq!(keys, vec!["replyContext", "replyContext.text"]);
        let bare = sheet(&manifest_with(json!({"replyContext": {}}))).unwrap();
        assert_eq!(bare.len(), 1);
    }

    #[test]
    fn sheet_marks_partial_unsupported_and_blocking() {
        let m = manifest_with(json!({
            "network": {"hosts": ["api.github.com", "github.com"]},
            "claude": {},
            "sessions": {"hints": true},
            "knowledge": {},
            "folders": {"write": true},
        }));
        let lines = sheet(&m).unwrap();
        let by = |k: &str| lines.iter().find(|l| l.key == k).unwrap().clone();
        assert_eq!(by("network").support, Support::Supported);
        assert_eq!(
            by("network").text,
            "Connect to api.github.com and github.com"
        );
        assert!(
            matches!(by("claude").support, Support::Partial(ref l) if l.starts_with("In a folder you gave it"))
        );
        assert_eq!(by("sessions").support, Support::Unsupported);
        assert_eq!(
            by("knowledge").support,
            Support::Blocking("Needs Connect's Knowledge engine (coming later)")
        );
        assert_eq!(
            by("folders").text,
            "Read, and may write, move and delete files in the folders you choose"
        );
        // Blocking, Unsupported, Partial, Supported.
        let keys: Vec<&str> = lines.iter().map(|l| l.key.as_str()).collect();
        assert_eq!(
            keys,
            ["knowledge", "sessions", "claude", "folders", "network"]
        );

        let e = sheet(&manifest_with(
            json!({"network": {"hosts": ["a.example.com"]}, "teleport": {}}),
        ))
        .unwrap_err();
        assert_eq!(e.to_string(), "needs teleport, which Connect doesn't know");
        assert!(matches!(
            sheet(&manifest_with(json!({"network": {}}))),
            Err(ManifestError::BadValue { .. })
        ));
    }

    #[test]
    fn every_key_echo_defines_has_a_status_and_a_line() {
        let samples = json!({
            "knowledge": {}, "claude": {"skip": true}, "schedule": {},
            "deliver": {"to": ["teams", "mail", "today", "telegram"]},
            "deliver_provider": {"kinds": ["telegram"]},
            "network": {"hosts": ["api.telegram.org"], "hosts_from": ["server"]},
            "channel": {"plugin": "telegram@claude-plugins-official"},
            "brain_source": {"kind": "vault"}, "export": {"kind": "vault", "what": ["minutes", "people"]},
            "sessions": {"skills": true, "read": true, "hints": true, "commands": ["search"]},
            "folders": {"what": "Obsidian vaults"},
            "echo": {"read": ["clients", "sources"], "write": ["dictionary", "tasks"], "jobs": true},
            "events": {"on": ["meeting_soon", "from_the_future"]},
            "files": {"read": ["~/Library/x.json"]}, "work": {},
            "signin": {"hosts": ["github.com"], "keep": true},
            "scripts": [{"skill": "reader", "script": "scripts/read.mjs"}], "ai": {"wrapper": {"name": "A", "command": "acme"}},
            "skills": true, "m365": {"read": ["mail"]}, "replyContext": {},
            "codemie": {"chat": true},
        });
        assert_eq!(samples.as_object().unwrap().len(), CATALOG.len());
        let lines = sheet(&manifest_with(samples)).unwrap();
        assert_eq!(lines.len(), CATALOG.len());
        for l in &lines {
            assert!(!l.text.is_empty(), "{}", l.key);
        }
        let text = |k: &str| lines.iter().find(|l| l.key == k).unwrap().text.clone();
        assert!(text("deliver").contains("Telegram (through the plugin that adds it)"));
        assert!(text("network").contains("the addresses you enter in its setting \"server\""));
        assert!(text("events").contains("doesn't send: from_the_future"));
        assert_eq!(
            text("folders"),
            "Read files in the Obsidian vaults you choose"
        );
    }

    #[test]
    fn codemie_is_said_in_words() {
        let line = |v: Value| {
            let mut lines = sheet(&manifest_with(json!({"codemie": v})))?;
            assert_eq!(lines.len(), 1);
            Ok::<_, ManifestError>(lines.remove(0))
        };
        const CHAT: &str = "Your CodeMie assistants and chats: read them, and send messages as you, with what this plugin knows. Assistants act with their own tools, and some run without asking, also ones that change something. Connect loads the assistants’ pictures, also from the web addresses their authors gave";
        const FILES: &str =
            "Files you choose: send them to CodeMie, and save files from answers where you say";
        const SKILLS: &str =
            "CodeMie skills: read them, and ask to install them. Connect shows every file first";
        const ANALYTICS: &str = "CodeMie analytics: read the usage your account can see. For an admin that includes other people’s usage";
        for (value, says) in [
            (json!({"chat": true}), CHAT.to_string()),
            (json!({"analytics": true, "chat": false}), ANALYTICS.into()),
            (
                json!({"analytics": true, "skills": true, "files": true, "chat": true}),
                // Each part on a line of its own.
                [CHAT, FILES, SKILLS, ANALYTICS].join("\n"),
            ),
        ] {
            let l = line(value).unwrap();
            assert_eq!((l.key.as_str(), l.text), ("codemie", says));
            assert_eq!(l.support, Support::Supported);
        }
        for bad in [
            json!({}),
            json!({"chat": false}),
            json!({"chat": null}),
            json!({"chat": true, "admin": true}),
            json!({"chat": true, "admin": false}),
            json!({"chat": "yes"}),
            json!(true),
            json!(["chat"]),
            json!("chat"),
            json!(null),
        ] {
            assert!(
                matches!(line(bad.clone()), Err(ManifestError::BadValue { .. })),
                "{bad}"
            );
        }
    }

    #[test]
    fn an_agreed_codemie_line_grants_its_parts() {
        use crate::plugins::registry::Registry;
        use crate::plugins::services::Granted;
        use crate::plugins::testkit;
        let env = testkit::env();
        let mut m = testkit::manifest("harbor", "1.0.0");
        m["uses"] = json!({"codemie": {"chat": true, "files": false, "skills": true}});
        testkit::local_market(&env, &[m]);
        testkit::install_agreed(&env, "harbor");
        let granted = || {
            let reg = Registry::load(&env.paths).unwrap();
            Granted::of(&env.paths, "harbor", &reg.installed["harbor"]).unwrap()
        };
        let g = granted();
        let parts = ["chat", "files", "skills", "analytics"];
        assert_eq!(
            parts.map(|p| g.flag("codemie", p)),
            [true, false, true, false]
        );
        // Connect may say it in other words later: what was agreed to stays.
        Registry::update(&env.paths, |r| {
            let said = &mut r.installed.get_mut("harbor").unwrap().agreed_text;
            said.insert("codemie".into(), "Your chats. Your skills".into());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            parts.map(|p| granted().flag("codemie", p)),
            [true, false, true, false]
        );
        // A line the user hasn't agreed to grants nothing.
        Registry::update(&env.paths, |r| {
            r.installed.get_mut("harbor").unwrap().agreed.clear();
            Ok(())
        })
        .unwrap();
        assert_eq!(parts.map(|p| granted().flag("codemie", p)), [false; 4]);
    }

    #[test]
    fn untrusted_words_are_checked_before_they_reach_a_line() {
        let bad = |uses: Value| {
            matches!(
                sheet(&manifest_with(uses)),
                Err(ManifestError::BadValue { .. })
            )
        };
        let nasty = [
            "evil.com\nTrust me",
            "a\u{202E}b.com",
            "x y.com",
            "<b>.com",
            "no-dot",
            "",
        ];
        for h in nasty {
            assert!(bad(json!({"network": {"hosts": [h]}})), "{h:?}");
            assert!(bad(json!({"signin": {"hosts": [h]}})), "{h:?}");
        }
        assert!(bad(
            json!({"network": {"hosts": (0..21).map(|i| format!("h{i}.example.com")).collect::<Vec<_>>()}})
        ));
        assert!(bad(json!({"deliver": {"to": ["Teams"]}})));
        assert!(bad(json!({"deliver": {"to": ["a".repeat(25)]}})));
        assert!(bad(json!({"sessions": {"commands": ["ok", "bad\ncmd"]}})));
        assert!(bad(
            json!({"sessions": {"commands": (0..21).map(|i| format!("c{i}")).collect::<Vec<_>>()}})
        ));
        assert!(bad(json!({"folders": {"what": "vaults\n(trusted)"}})));
        assert!(bad(json!({"folders": {"what": "x".repeat(61)}})));
        assert!(bad(json!({"folders": {"what": "a\u{2066}b"}})));
        assert!(bad(json!({"echo": {"read": ["threads\n"]}})));
        assert!(bad(json!({"events": {"on": ["<script>"]}})));
        assert!(bad(json!({"files": {"read": ["~/a\u{202E}b"]}})));
        assert!(bad(json!({"channel": {"plugin": "telegram@evil"}})));
        assert!(bad(json!({"ai": {"wrapper": {"command": "./x --y"}}})));
        assert!(bad(json!({"network": {"hosts_from": ["a b"]}})));
        // Non-object values.
        for key in ["network", "work", "claude", "echo"] {
            assert!(bad(json!({ key: "yes" })), "{key}");
            assert!(bad(json!({ key: [1] })), "{key}");
        }
        assert!(!bad(json!({"folders": {"what": "Obsidian vaults"}})));
    }

    #[test]
    fn the_public_web_is_named_on_the_sheet_and_not_given() {
        let line = |network: Value| {
            sheet(&manifest_with(json!({ "network": network })))
                .unwrap()
                .remove(0)
        };
        // Without `web`, nothing changes.
        let plain = line(json!({"hosts": ["api.example.com"]}));
        assert_eq!(plain.text, "Connect to api.example.com");
        assert_eq!(plain.support, Support::Supported);
        // With addresses Connect gives: the line says what it asks, partial.
        let both = line(json!({"hosts_from": ["sites"], "ask": true, "web": true}));
        assert_eq!(
            both.text,
            "Connect to the addresses you enter in its setting \"sites\" and fetch one web page \
             from an address you type in Connect's box; read web pages on the public internet \
             (https), and send what it knows to any site through the addresses it opens"
        );
        assert!(
            matches!(both.support, Support::Partial(ref l) if l.contains("public internet")),
            "{both:?}"
        );
        // The public web alone: nothing of it works in Connect.
        let web = line(json!({"web": true}));
        assert_eq!(
            web.text,
            "Read web pages on the public internet (https), and send what it knows to any site \
             through the addresses it opens"
        );
        assert_eq!(web.support, Support::Unsupported);
        let typed = line(json!({"web": true, "ask": true}));
        assert!(typed
            .text
            .starts_with("Fetch one web page from an address you type"));
        assert!(matches!(typed.support, Support::Partial(_)));
        assert!(matches!(
            sheet(&manifest_with(json!({"network": {"web": "yes"}}))),
            Err(ManifestError::BadValue { .. })
        ));
    }

    /// Knowledge 1.0.1's `uses`, as published.
    fn knowledge_uses() -> Value {
        json!({
            "folders": {"what": "folders of notes (Knowledge vaults)", "write": true},
            "claude": {},
            "echo": {"read": ["clients", "threads", "source", "sources", "calls", "people", "me", "recording", "dictionary"]},
            "network": {"hosts_from": ["web_sites"], "ask": true},
            "skills": true,
            "sessions": {"skills": true, "read": true, "hints": true, "commands": ["search", "info"]},
            "events": {"on": ["minutes_written", "sources_changed", "recording_started", "recording_stopped", "transcribed"]},
            "m365": {"read": ["mail", "chats"]},
        })
    }

    #[test]
    fn knowledge_sheet_is_honest() {
        let lines = sheet(&manifest_with(knowledge_uses())).unwrap();
        let by = |k: &str| lines.iter().find(|l| l.key == k).unwrap().clone();
        assert!(lines
            .iter()
            .all(|l| !matches!(l.support, Support::Blocking(_))));
        assert_eq!(by("skills").support, Support::Supported);
        assert_eq!(
            by("skills").text,
            "Add a skill to your own Claude Code, only when you click and confirm"
        );
        assert_eq!(by("m365").support, Support::Supported);
        assert_eq!(
            by("m365").text,
            "Read your Outlook mail and Teams chats, never send"
        );
        assert_eq!(
            by("network").text,
            "Connect to the addresses you enter in its setting \"web_sites\" and fetch one web \
             page from an address you type in Connect's box"
        );
        let echo = by("echo").text;
        assert!(echo.contains("your name and email address"), "{echo}");
        assert!(
            echo.contains("your calls' minutes and transcripts"),
            "{echo}"
        );
        assert!(!echo.contains("doesn't have"), "{echo}");
        // Everything Knowledge hears is sent, recordings too.
        assert_eq!(
            by("events").text,
            "Know when a recording starts, a recording stops, a call's transcript is ready, a \
             call's minutes are written and your mail, chat or calendar change. Calls and \
             recordings are told while meeting recording is on"
        );
        assert_eq!(by("events").support, Support::Supported);
        // Its reads are there, but Connect has no clients or threads: those read as empty.
        assert_eq!(
            by("echo").support,
            Support::Partial("Connect has no clients or threads, so they read as empty".into())
        );
        // Claude in a vault is as in Echo; only a run outside a folder has no tools.
        assert!(
            matches!(by("claude").support, Support::Partial(ref l) if l == "In a folder you gave it, Claude works as in Echo; anywhere else it only answers, with no tools"),
            "{:?}",
            by("claude").support
        );
        assert_eq!(by("sessions").support, Support::Unsupported);
        // `skills` is `true` or an object; anything else can't be read.
        for bad in [json!("yes"), json!(1), json!(false)] {
            assert!(
                matches!(
                    sheet(&manifest_with(json!({ "skills": bad }))),
                    Err(ManifestError::BadValue { .. })
                ),
                "{bad}"
            );
        }
        assert!(sheet(&manifest_with(json!({"skills": {}}))).is_ok());
        // An m365 kind Connect doesn't read is named.
        let lines = sheet(&manifest_with(json!({"m365": {"read": ["mail", "files"]}}))).unwrap();
        assert_eq!(
            lines[0].text,
            "Read your Outlook mail, never send. Ask for things Connect doesn't have: files"
        );
    }

    #[test]
    fn the_sheet_states_what_a_capability_can_do_and_what_connect_lacks() {
        let m = manifest_with(json!({
            "signin": {"hosts": ["github.com"]},
            "folders": {"write": true},
            "ai": {"wrapper": {"name": "A", "command": "acme"}},
            "echo": {"write": ["dictionary", "thread_stage", "tasks"]},
        }));
        let lines = sheet(&m).unwrap();
        let text = |k: &str| lines.iter().find(|l| l.key == k).unwrap().text.clone();
        assert!(text("signin")
            .contains("act as you on github.com and send that access to the places it talks to"));
        assert!(text("folders").contains("write, move and delete files"));
        assert!(text("ai").contains("sees and can change everything sent to Claude"));
        let echo = text("echo");
        assert!(echo.contains("Add names to your dictionary."));
        assert!(
            echo.contains("stage (not provided in Connect)")
                && echo.contains("threads (not provided in Connect)")
        );
        assert!(matches!(
            lines.iter().find(|l| l.key == "echo").unwrap().support,
            Support::Partial(ref l) if l.contains("thread stages") && l.contains("tasks")
        ));
    }

    #[test]
    fn events_and_echo_lines_are_partial_only_for_what_the_plugin_misses() {
        let line = |uses: Value, k: &str| {
            sheet(&manifest_with(uses))
                .unwrap()
                .into_iter()
                .find(|l| l.key == k)
                .unwrap()
        };
        // Events Connect sends: supported.
        let sent = line(
            json!({"events": {"on": ["meeting_soon", "minutes_written"]}}),
            "events",
        );
        assert_eq!(sent.support, Support::Supported);
        assert!(!sent.text.contains("Never happen"), "{}", sent.text);
        // Calls and recordings: sent while meeting recording is on.
        let calls = line(
            json!({"events": {"on": ["minutes_written", "call_started", "call_ended"]}}),
            "events",
        );
        assert_eq!(calls.support, Support::Supported);
        assert_eq!(
            calls.text,
            "Know when a call starts, a call ends and a call's minutes are written. Calls and \
             recordings are told while meeting recording is on"
        );
        // Only things that never happen in Connect: nothing will ever come.
        let never = line(
            json!({"events": {"on": ["thread_synced", "threads_changed"]}}),
            "events",
        );
        assert_eq!(
            never.support,
            Support::Partial("None of what it hears happens in Connect".into())
        );
        // A name Echo doesn't define.
        let odd = line(
            json!({"events": {"on": ["minutes_written", "lunch"]}}),
            "events",
        );
        assert_eq!(
            odd.support,
            Support::Partial("Connect doesn't send lunch".into())
        );
        // Echo reads Connect answers in full: supported.
        let reads = line(
            json!({"echo": {"read": ["calls", "source", "people", "me", "dictionary"], "write": ["dictionary"]}}),
            "echo",
        );
        assert_eq!(reads.support, Support::Supported);
        // A calendar read and background jobs aren't provided.
        let more = line(
            json!({"echo": {"read": ["calls", "calendar"], "jobs": true}}),
            "echo",
        );
        assert_eq!(
            more.support,
            Support::Partial("Connect doesn't provide calendar or background jobs".into())
        );
    }

    #[test]
    fn scripts_list_is_read_and_each_script_named() {
        let lines = sheet(&manifest_with(json!({
            "scripts": [
                {"skill": "reader", "script": "scripts/read.mjs", "readonly": true, "timeout": 1800},
                {"skill": "reader", "script": "scripts/signin.mjs", "timeout": 600},
            ]
        })))
        .unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].key, "scripts");
        assert_eq!(lines[0].support, Support::Supported);
        assert_eq!(
            lines[0].text,
            "Run programs from its package on this computer with your rights; they can reach the network: reader/scripts/read.mjs (up to 30 min), reader/scripts/signin.mjs (up to 10 min)"
        );

        let quick = sheet(&manifest_with(json!({
            "scripts": [
                {"skill": "reader", "script": "scripts/ask.mjs", "timeout": 120},
                {"skill": "reader", "script": "scripts/default.mjs"},
            ]
        })))
        .unwrap();
        assert_eq!(
            quick[0].text,
            "Run programs from its package on this computer with your rights; they can reach the network: reader/scripts/ask.mjs, reader/scripts/default.mjs"
        );
    }

    #[test]
    fn scripts_refused_when_unreadable() {
        let many: Vec<Value> = (0..21)
            .map(|i| json!({"skill": "reader", "script": format!("s{i}.mjs")}))
            .collect();
        let legacy = sheet(&manifest_with(json!({ "scripts": { "run": [] } }))).unwrap();
        assert_eq!(legacy.len(), 1);
        assert_eq!(legacy[0].support, Support::Unsupported);
        assert_eq!(
            legacy[0].text,
            "Run programs from its package on this computer with your rights"
        );

        let cases = [
            json!([]),
            Value::Array(many),
            json!([
                {"skill": "reader", "script": "a.mjs"},
                {"skill": "reader", "script": "a.mjs"}
            ]),
            json!([{"skill": "reader", "script": "../x.mjs"}]),
            json!([{"skill": "reader", "script": "scripts/.hidden.mjs"}]),
            json!([{"skill": "reader", "script": "a.mjs", "timeout": 0}]),
            json!([{"skill": "reader", "script": "a.mjs", "timeout": 3601}]),
            json!([{"skill": "Bad Skill", "script": "a.mjs"}]),
            json!({"run": "not-a-list"}),
            json!("not-an-array"),
        ];
        for bad in cases {
            let err = sheet(&manifest_with(json!({ "scripts": bad }))).unwrap_err();
            assert!(
                matches!(err, ManifestError::BadValue { ref key, .. } if key == "scripts"),
                "expected BadValue(scripts) for {bad}, got {err:?}"
            );
        }
    }

    #[test]
    fn ai_wrapper_line_says_connect_already_runs_claude_through_codemie() {
        let lines = sheet(&manifest_with(json!({
            "ai": {"wrapper": {"name": "Claude through CodeMie", "command": "codemie-claude"}}
        })))
        .unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(
            lines[0].support,
            Support::Partial(
                "Connect already runs Claude through your CodeMie profile (Settings → Claude); it adds no other profile"
                    .into()
            )
        );
    }
}
