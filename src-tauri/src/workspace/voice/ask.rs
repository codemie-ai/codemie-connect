//! The ask a manual draft sends to the reply-context plugins (spec section 2): one value built
//! from the marked message, the draft options and the matched Communication Rule.

use serde_json::{json, Value};

use super::super::models::Record;
use super::super::prompts::{
    sanitize_line, sanitize_text, DraftOptions, FullTexts, MAX_MESSAGE_CHARS,
};
use super::super::twin::triage::is_cyrillic_char;

const MAX_TERMS: usize = 20;
/// How many messages before the marked one the ask's text carries.
const TEXT_BEFORE: usize = 5;
/// The most characters of the ask's text.
const TEXT_MAX_CHARS: usize = 8_000;

/// What a reply is written for, as the ask names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Draft,
    Revise,
    #[allow(dead_code, reason = "the Twin's run asks with it")]
    Twin,
    #[allow(dead_code, reason = "reply and post automations ask with it")]
    Automation,
}

impl Purpose {
    /// A manual draft's purpose: `Revise` when the options carry a draft to revise.
    pub fn of_draft(opts: &DraftOptions) -> Self {
        if opts.revise.is_some() {
            Self::Revise
        } else {
            Self::Draft
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Revise => "revise",
            Self::Twin => "twin",
            Self::Automation => "automation",
        }
    }
}

/// What a rule's playbook value names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybookRef {
    Auto,
    Builtin(String),
    Plugin { plugin: String, slug: String },
}

/// `auto` or empty is `Auto`, `<plugin>:<slug>` is a plugin playbook, anything else a built-in slug.
pub fn parse_playbook_ref(s: &str) -> PlaybookRef {
    let s = s.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("auto") {
        return PlaybookRef::Auto;
    }
    match s.split_once(':') {
        Some((p, slug)) if !p.is_empty() && !slug.is_empty() => PlaybookRef::Plugin {
            plugin: p.into(),
            slug: slug.into(),
        },
        _ => PlaybookRef::Builtin(s.into()),
    }
}

/// `en`, `ru` or `uk` by the Latin/Cyrillic rule; `None` when the text has neither.
fn language(text: &str) -> Option<&'static str> {
    let cyr = text.chars().filter(|c| is_cyrillic_char(*c)).count();
    let latin = text.chars().filter(|c| c.is_ascii_alphabetic()).count();
    if cyr == 0 && latin == 0 {
        None
    } else if cyr > latin {
        let uk = text
            .chars()
            .any(|c| matches!(c, 'і' | 'ї' | 'є' | 'ґ' | 'І' | 'Ї' | 'Є' | 'Ґ'));
        Some(if uk { "uk" } else { "ru" })
    } else {
        Some("en")
    }
}

fn is_code(w: &str) -> bool {
    match w.split_once('-') {
        Some((a, b)) => {
            a.len() >= 2
                && a.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                && a.chars().any(|c| c.is_ascii_uppercase())
                && !b.is_empty()
                && b.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        }
        None => false,
    }
}

fn is_amount(w: &str) -> bool {
    w.chars().any(|c| c.is_ascii_digit())
        && w.chars().any(|c| matches!(c, '$' | '€' | '£'))
        && w.chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '$' | '€' | '£' | ',' | '.'))
}

fn is_date(w: &str) -> bool {
    let parts: Vec<&str> = w.split(['-', '/', '.']).collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        && parts.iter().any(|p| p.len() == 4)
}

fn is_capitalised(w: &str) -> bool {
    let mut cs = w.chars();
    matches!(cs.next(), Some(c) if c.is_uppercase())
        && cs.clone().count() >= 1
        && cs.all(char::is_alphabetic)
}

/// Codes, amounts, dates and capitalised name runs (two or more words), first seen first, at most 20.
fn terms(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |t: String, out: &mut Vec<String>| {
        if out.len() < MAX_TERMS && !out.contains(&t) {
            out.push(t);
        }
    };
    let mut run: Vec<&str> = Vec::new();
    let words: Vec<&str> = text.split_whitespace().collect();
    for (i, raw) in words.iter().enumerate() {
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '$' | '€' | '£'));
        let w_end = raw.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?'));
        let sentence_start = i == 0 || words[i - 1].ends_with(['.', '!', '?']);
        if is_code(w) {
            add(w.into(), &mut out);
        } else if is_amount(w_end) {
            add(w_end.into(), &mut out);
        } else if is_date(w) {
            add(w.into(), &mut out);
        }
        if is_capitalised(w)
            && !(sentence_start && run.is_empty() && !raw.ends_with(|c: char| c.is_alphabetic()))
        {
            run.push(w);
            if raw.ends_with([',', '.', ';', ':', '!', '?']) {
                flush(&mut run, &mut out, &mut add);
            }
        } else {
            flush(&mut run, &mut out, &mut add);
        }
    }
    flush(&mut run, &mut out, &mut add);
    out
}

fn flush(
    run: &mut Vec<&str>,
    out: &mut Vec<String>,
    add: &mut impl FnMut(String, &mut Vec<String>),
) {
    if run.len() >= 2 {
        add(run.join(" "), out);
    }
    run.clear();
}

fn str_or_null(v: &Value) -> Value {
    match v.as_str().map(str::trim) {
        Some(s) if !s.is_empty() => json!(s),
        _ => Value::Null,
    }
}

/// What the ask reads beside the marked message.
#[derive(Default)]
pub struct Around<'a> {
    /// The conversation as the draft reads it, oldest first; the marked message is in it.
    pub thread: &'a [Record],
    /// Full Outlook texts read for the draft, by message id.
    pub texts: Option<&'a FullTexts>,
    /// The chats catalog entry of the marked message's Teams chat.
    pub chat: Option<&'a Value>,
    /// The user's own Teams id.
    pub me_id: &'a str,
}

/// The ask for one reply written for `purpose`. The playbook is `auto` unless the pin names a
/// plugin playbook; a bare slug is the built-in layer's.
pub fn build_ask(msg: &Record, purpose: Purpose, pin: &PlaybookRef, around: &Around) -> Value {
    let d = &msg.data;
    let text = message_text(msg, around);
    let mail = d["channel"] == "mail";
    let mine = d["isMine"].as_bool().unwrap_or(false);
    let playbook = match pin {
        PlaybookRef::Plugin { plugin, slug } => format!("{plugin}:{slug}"),
        _ => "auto".into(),
    };
    let chat = if mail {
        Value::Null
    } else {
        json!({"id": str_or_null(&d["chatId"]), "title": str_or_null(&d["title"]), "type": str_or_null(&d["chatType"])})
    };
    let person = ask_person(msg, around);
    json!({
        "purpose": purpose.name(),
        "channel": if mail { "mail" } else { "chat" },
        "chat": chat,
        "person": person,
        "followUp": mine && mail,
        "subject": if mail { str_or_null(&d["title"]) } else { Value::Null },
        "language": language(text),
        "terms": terms(text),
        "playbook": playbook,
        "text": conversation_text(msg, around),
    })
}

/// Who a reply to `msg` is for: its sender, or for a follow-up to the user's own message the
/// person it went to; `null` when nobody is named.
pub fn ask_person(msg: &Record, around: &Around) -> Value {
    let d = &msg.data;
    if d["isMine"].as_bool().unwrap_or(false) {
        follow_up_person(msg, around)
    } else if str_or_null(&d["from"]).is_null() {
        Value::Null
    } else {
        json!({"name": str_or_null(&d["from"]), "address": str_or_null(&d["fromAddress"]), "teamsId": str_or_null(&d["fromId"])})
    }
}

/// A message's text as the draft read it: the full Outlook text when it was read, else the
/// stored one.
fn message_text<'a>(m: &'a Record, around: &'a Around) -> &'a str {
    around
        .texts
        .and_then(|t| t.get(&m.id))
        .map_or_else(|| m.data["text"].as_str().unwrap_or(""), String::as_str)
}

/// Who a follow-up to the user's own message is for: the first recipient of a mail, the other
/// member of a one-to-one Teams chat; nobody for a group chat.
fn follow_up_person(msg: &Record, around: &Around) -> Value {
    let d = &msg.data;
    if d["channel"] == "mail" {
        return ["to", "cc"]
            .iter()
            .flat_map(|k| d[*k].as_array().into_iter().flatten())
            .map(|r| &r["emailAddress"])
            .find(|a| !str_or_null(&a["address"]).is_null())
            .map_or(Value::Null, |a| {
                json!({"name": str_or_null(&a["name"]), "address": str_or_null(&a["address"]), "teamsId": null})
            });
    }
    let Some(chat) = around.chat.filter(|c| c["chatType"] == "oneOnOne") else {
        return Value::Null;
    };
    chat["members"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|m| {
            m["userId"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && id != around.me_id)
        })
        .map_or(Value::Null, |m| {
            json!({"name": str_or_null(&m["displayName"]), "address": null, "teamsId": str_or_null(&m["userId"])})
        })
}

/// The marked message and up to five before it in the conversation, oldest first, each
/// sanitized as a `<message>` text is; the oldest are dropped first to stay within 8,000
/// characters, and the marked message alone is cut to them.
fn conversation_text(msg: &Record, around: &Around) -> String {
    let upto = around
        .thread
        .iter()
        .position(|m| m.id == msg.id)
        .map_or(&[][..], |i| &around.thread[..i]);
    let before = &upto[upto.len().saturating_sub(TEXT_BEFORE)..];
    let block = |m: &Record| {
        let from = sanitize_line(m.data["from"].as_str().unwrap_or(""), 200);
        let text = sanitize_text(message_text(m, around), MAX_MESSAGE_CHARS);
        if from.is_empty() {
            text
        } else {
            format!("{from}:\n{text}")
        }
    };
    let marked = block(msg);
    let mut kept: Vec<String> = Vec::new();
    let mut total = marked.chars().count();
    for m in before.iter().rev() {
        let b = block(m);
        let n = b.chars().count() + 2;
        if total + n > TEXT_MAX_CHARS {
            break;
        }
        total += n;
        kept.push(b);
    }
    kept.reverse();
    kept.push(marked);
    kept.join("\n\n").chars().take(TEXT_MAX_CHARS).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::prompts::Revise;
    use crate::workspace::twin::rules::CommRule;
    use serde_json::json;

    fn msg(text: &str) -> Record {
        Record {
            id: "m1".into(),
            kind: "message".into(),
            connection_id: None,
            workspace_id: None,
            source: "mail:inbox".into(),
            revision: "v1".into(),
            updated_at: 0,
            data: json!({"channel": "mail", "title": "Budget", "from": "Priya Nair",
                "fromAddress": "priya@example.test", "isMine": false, "text": text}),
        }
    }

    fn rule(playbook: &str) -> CommRule {
        serde_json::from_value(json!({"targetKind": "mail", "playbook": playbook})).unwrap()
    }

    #[test]
    fn bare_rule_slug_asks_plugins_auto() {
        let ask = build_ask(
            &msg("hi"),
            Purpose::Draft,
            &parse_playbook_ref(&rule("close-teammates").playbook),
            &Around::default(),
        );
        assert_eq!(ask["playbook"], "auto");
        assert_eq!(
            parse_playbook_ref("close-teammates"),
            PlaybookRef::Builtin("close-teammates".into())
        );
        assert_eq!(parse_playbook_ref(""), PlaybookRef::Auto);
        assert_eq!(parse_playbook_ref("auto"), PlaybookRef::Auto);
    }

    #[test]
    fn plugin_slug_passes_as_is() {
        let ask = build_ask(
            &msg("hi"),
            Purpose::Draft,
            &parse_playbook_ref(&rule("echo:formal").playbook),
            &Around::default(),
        );
        assert_eq!(ask["playbook"], "echo:formal");
        assert_eq!(
            build_ask(
                &msg("hi"),
                Purpose::Draft,
                &PlaybookRef::Auto,
                &Around::default()
            )["playbook"],
            "auto"
        );
    }

    #[test]
    fn revise_sets_purpose_revise() {
        let mut o = DraftOptions::default();
        assert_eq!(
            build_ask(
                &msg("hi"),
                Purpose::of_draft(&o),
                &PlaybookRef::Auto,
                &Around::default()
            )["purpose"],
            "draft"
        );
        o.revise = Some(Revise {
            text: "old".into(),
            change: "shorter".into(),
        });
        assert_eq!(
            build_ask(
                &msg("hi"),
                Purpose::of_draft(&o),
                &PlaybookRef::Auto,
                &Around::default()
            )["purpose"],
            "revise"
        );
    }

    #[test]
    fn language_follows_latin_cyrillic_rule() {
        let l = |t: &str| {
            build_ask(
                &msg(t),
                Purpose::Draft,
                &PlaybookRef::Auto,
                &Around::default(),
            )["language"]
                .clone()
        };
        assert_eq!(l("Please send the budget"), "en");
        assert_eq!(l("Привет, пришли бюджет"), "ru");
        assert_eq!(l("Привіт, надішли бюджет"), "uk");
        assert_eq!(l("12345 !!!"), Value::Null);
    }

    #[test]
    fn terms_capped_at_20() {
        let text: String = (1..=30).map(|i| format!("EPM-{i} ")).collect();
        let ask = build_ask(
            &msg(&text),
            Purpose::Draft,
            &PlaybookRef::Auto,
            &Around::default(),
        );
        assert_eq!(ask["terms"].as_array().unwrap().len(), 20);
        let t = build_ask(
            &msg("Budget for EPM-XYZ1 from Priya Nair is $12,000."),
            Purpose::Draft,
            &PlaybookRef::Auto,
            &Around::default(),
        );
        let t = t["terms"].as_array().unwrap();
        assert!(t.contains(&json!("Priya Nair")) && t.contains(&json!("$12,000")));
    }
    #[test]
    fn terms_take_letter_suffixed_codes() {
        let ask = build_ask(
            &msg("Budget for EPM-XYZ from Priya Nair, see ABC-12."),
            Purpose::Draft,
            &PlaybookRef::Auto,
            &Around::default(),
        );
        let t = ask["terms"].as_array().unwrap();
        for term in ["EPM-XYZ", "ABC-12", "Priya Nair"] {
            assert!(t.contains(&json!(term)), "{term} in {t:?}");
        }
    }

    fn chat_msg(chat_type: &str) -> Record {
        let mut m = msg("ping");
        m.source = "chat:19:a".into();
        m.data = json!({"channel": "chat", "chatId": "19:a", "chatType": chat_type, "title": "Ann Lee",
            "from": "Taylor Reed", "fromId": "me-1", "isMine": true, "text": "ping"});
        m
    }

    #[test]
    fn follow_up_names_its_first_recipient_or_the_one_to_one_member() {
        let mut m = msg("Any news?");
        m.data["isMine"] = json!(true);
        m.data["from"] = json!("Taylor Reed");
        m.data["to"] = json!([{"emailAddress": {"name": "Ann Lee", "address": "ann@example.test"}},
            {"emailAddress": {"name": "Bob Stone", "address": "bob@example.test"}}]);
        let ask = build_ask(&m, Purpose::Draft, &PlaybookRef::Auto, &Around::default());
        assert_eq!(
            ask["person"],
            json!({"name": "Ann Lee", "address": "ann@example.test", "teamsId": null})
        );

        let entry = |chat_type: &str| {
            json!({"id": "19:a", "chatType": chat_type, "members": [
                {"userId": "me-1", "displayName": "Taylor Reed"},
                {"userId": "u-ann", "displayName": "Ann Lee"}]})
        };
        let one = entry("oneOnOne");
        let around = Around {
            chat: Some(&one),
            me_id: "me-1",
            ..Around::default()
        };
        let ask = build_ask(
            &chat_msg("oneOnOne"),
            Purpose::Draft,
            &PlaybookRef::Auto,
            &around,
        );
        assert_eq!(
            ask["person"],
            json!({"name": "Ann Lee", "address": null, "teamsId": "u-ann"})
        );

        let group = entry("group");
        let around = Around {
            chat: Some(&group),
            me_id: "me-1",
            ..Around::default()
        };
        let ask = build_ask(
            &chat_msg("group"),
            Purpose::Draft,
            &PlaybookRef::Auto,
            &around,
        );
        assert_eq!(ask["person"], Value::Null, "a group follow-up names nobody");
    }

    fn numbered(i: usize, text: &str) -> Record {
        let mut m = msg(text);
        m.id = format!("m{i}");
        m.data["from"] = json!(format!("Sender {i}"));
        m
    }

    #[test]
    fn text_is_the_marked_message_and_five_before_sanitized_and_capped() {
        let thread: Vec<Record> = (0..8)
            .map(|i| numbered(i, &format!("TEXT-{i} <b>bold</b>")))
            .collect();
        let around = Around {
            thread: &thread,
            ..Around::default()
        };
        let ask = build_ask(&thread[6], Purpose::Draft, &PlaybookRef::Auto, &around);
        let text = ask["text"].as_str().unwrap();
        for i in 1..=6 {
            assert!(text.contains(&format!("TEXT-{i}")), "{text}");
        }
        assert!(!text.contains("TEXT-0"), "at most 5 before: {text}");
        assert!(
            !text.contains("TEXT-7"),
            "nothing after the marked one: {text}"
        );
        assert!(!text.contains('<') && !text.contains('>'), "{text}");
        assert!(text.find("TEXT-1").unwrap() < text.find("TEXT-6").unwrap());

        // Long messages: the cap keeps the marked message and drops the oldest first.
        let long: Vec<Record> = (0..6)
            .map(|i| numbered(i, &format!("LONG-{i} {}", "x".repeat(3_000))))
            .collect();
        let around = Around {
            thread: &long,
            ..Around::default()
        };
        let ask = build_ask(&long[5], Purpose::Draft, &PlaybookRef::Auto, &around);
        let text = ask["text"].as_str().unwrap();
        assert!(text.chars().count() <= 8_000, "{}", text.chars().count());
        assert!(text.contains("LONG-5") && text.contains("LONG-4"));
        assert!(!text.contains("LONG-0"));

        // Full Outlook text wins over the stored preview.
        let texts: FullTexts = [("m6".to_string(), "FULL-SIX".to_string())].into();
        let around = Around {
            thread: &thread,
            texts: Some(&texts),
            ..Around::default()
        };
        let ask = build_ask(&thread[6], Purpose::Draft, &PlaybookRef::Auto, &around);
        assert!(ask["text"].as_str().unwrap().contains("FULL-SIX"));
    }
}
