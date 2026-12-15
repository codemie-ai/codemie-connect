//! The ask a manual draft sends to the reply-context plugins (spec section 2): one value built
//! from the marked message, the draft options and the matched Communication Rule.
#![allow(dead_code)] // the draft path that sends this ask lands in a later task

use serde_json::{json, Value};

use super::super::models::Record;
use super::super::prompts::DraftOptions;
use super::super::twin::rules::CommRule;
use super::super::twin::triage::is_cyrillic_char;

const MAX_TERMS: usize = 20;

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
                && b.chars().all(|c| c.is_ascii_digit())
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

/// The ask for one draft. `revise` when the options carry a draft to revise, else `draft`.
/// The playbook is `auto` unless the rule names a plugin playbook; a bare slug is the built-in layer's.
pub fn build_ask(msg: &Record, opts: &DraftOptions, rule: Option<&CommRule>) -> Value {
    let d = &msg.data;
    let text = d["text"].as_str().unwrap_or("");
    let mail = d["channel"] == "mail";
    let mine = d["isMine"].as_bool().unwrap_or(false);
    let playbook = match rule.map(|r| parse_playbook_ref(&r.playbook)) {
        Some(PlaybookRef::Plugin { plugin, slug }) => format!("{plugin}:{slug}"),
        _ => "auto".into(),
    };
    let chat = if mail {
        Value::Null
    } else {
        json!({"id": str_or_null(&d["chatId"]), "title": str_or_null(&d["title"]), "type": str_or_null(&d["chatType"])})
    };
    let person = if mine || str_or_null(&d["from"]).is_null() {
        Value::Null
    } else {
        json!({"name": str_or_null(&d["from"]), "address": str_or_null(&d["fromAddress"]), "teamsId": str_or_null(&d["fromId"])})
    };
    json!({
        "purpose": if opts.revise.is_some() { "revise" } else { "draft" },
        "channel": if mail { "mail" } else { "chat" },
        "chat": chat,
        "person": person,
        "followUp": mine && mail,
        "subject": if mail { str_or_null(&d["title"]) } else { Value::Null },
        "language": language(text),
        "terms": terms(text),
        "playbook": playbook,
        "text": text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::prompts::Revise;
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
            &DraftOptions::default(),
            Some(&rule("close-teammates")),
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
            &DraftOptions::default(),
            Some(&rule("echo:formal")),
        );
        assert_eq!(ask["playbook"], "echo:formal");
        assert_eq!(
            build_ask(&msg("hi"), &DraftOptions::default(), None)["playbook"],
            "auto"
        );
    }

    #[test]
    fn revise_sets_purpose_revise() {
        let mut o = DraftOptions::default();
        assert_eq!(build_ask(&msg("hi"), &o, None)["purpose"], "draft");
        o.revise = Some(Revise {
            text: "old".into(),
            change: "shorter".into(),
        });
        assert_eq!(build_ask(&msg("hi"), &o, None)["purpose"], "revise");
    }

    #[test]
    fn language_follows_latin_cyrillic_rule() {
        let l = |t: &str| build_ask(&msg(t), &DraftOptions::default(), None)["language"].clone();
        assert_eq!(l("Please send the budget"), "en");
        assert_eq!(l("Привет, пришли бюджет"), "ru");
        assert_eq!(l("Привіт, надішли бюджет"), "uk");
        assert_eq!(l("12345 !!!"), Value::Null);
    }

    #[test]
    fn terms_capped_at_20() {
        let text: String = (1..=30).map(|i| format!("EPM-{i} ")).collect();
        let ask = build_ask(&msg(&text), &DraftOptions::default(), None);
        assert_eq!(ask["terms"].as_array().unwrap().len(), 20);
        let t = build_ask(
            &msg("Budget for EPM-XYZ1 from Priya Nair is $12,000."),
            &DraftOptions::default(),
            None,
        );
        let t = t["terms"].as_array().unwrap();
        assert!(t.contains(&json!("Priya Nair")) && t.contains(&json!("$12,000")));
    }
}
