//! The cleanup pass on a parsed draft, before it is stored. The named checks rewrite the
//! text (optionally scoped `:mail` / `:teams`); a literal phrase is never rewritten, only
//! flagged. Pure: the original text is returned beside the cleaned one.

use super::super::prompts::Channel;

/// The named checks, one table read by the cleanup pass and by `reply_context::validate`.
pub type Check = fn(&str) -> String;
pub const NAMED_CHECKS: &[(&str, Check)] = &[
    ("em-dash", em_dash),
    ("greeting", greeting),
    ("sign-off", sign_off),
    ("exclamation", exclamation),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cleaned {
    pub text: String,
    pub original: String,
    /// Named checks (as written in the never list) that changed the text.
    pub cleaned: Vec<String>,
    /// Literal phrases found in the text.
    pub flagged: Vec<String>,
}

/// Splits `em-dash:mail` into the check and its channel scope.
fn split_entry(entry: &str) -> (&str, Option<&str>) {
    match entry.split_once(':') {
        Some((name, scope)) => (name, Some(scope)),
        None => (entry, None),
    }
}

/// True for a named check, with or without a valid `:mail` / `:teams` scope.
pub fn is_named_check(entry: &str) -> bool {
    let (name, scope) = split_entry(entry);
    NAMED_CHECKS.iter().any(|(n, _)| *n == name) && matches!(scope, None | Some("mail" | "teams"))
}

pub fn cleanup(text: &str, channel: Channel, never: &[String]) -> Cleaned {
    let mut out = text.to_string();
    let mut cleaned = Vec::new();
    let mut flagged = Vec::new();
    for entry in never {
        if is_named_check(entry) {
            let (name, scope) = split_entry(entry);
            if scope.is_some_and(|s| s != channel.name()) {
                continue;
            }
            let Some((_, check)) = NAMED_CHECKS.iter().find(|(n, _)| *n == name) else {
                continue;
            };
            let next = check(&out);
            if next != out {
                out = next;
                if !cleaned.contains(entry) {
                    cleaned.push(entry.clone());
                }
            }
        }
    }
    let lower = out.to_lowercase();
    for entry in never {
        if !is_named_check(entry)
            && !entry.is_empty()
            && lower.contains(&entry.to_lowercase())
            && !flagged.contains(entry)
        {
            flagged.push(entry.clone());
        }
    }
    Cleaned {
        text: out,
        original: text.to_string(),
        cleaned,
        flagged,
    }
}

fn em_dash(text: &str) -> String {
    text.replace(" — ", ", ").replace('—', "-")
}

const GREETINGS: &[&str] = &[
    "good morning",
    "good afternoon",
    "good evening",
    "hello",
    "dear",
    "hey",
    "hi",
    "здравствуйте",
    "добрый день",
    "привет",
    "вітаю",
    "привіт",
];

/// A greeting line is short and starts with an opener as a whole word.
fn is_greeting_line(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() || t.starts_with('>') || t.chars().count() > 60 {
        return false;
    }
    let lower = t.to_lowercase();
    GREETINGS.iter().any(|g| {
        lower.strip_prefix(g).is_some_and(|rest| {
            !rest
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '-')
        })
    }) && t.ends_with([',', '!', '.', ':'])
        || GREETINGS.iter().any(|g| lower == *g)
}

/// Removes a leading greeting line (and the blank lines after it). Only the first
/// non-empty line is looked at, never a mid-paragraph word or a quoted line.
fn greeting(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let Some(first) = lines.iter().position(|l| !l.trim().is_empty()) else {
        return text.to_string();
    };
    if !is_greeting_line(lines[first]) {
        return text.to_string();
    }
    let mut rest = first + 1;
    while rest < lines.len() && lines[rest].trim().is_empty() {
        rest += 1;
    }
    lines[rest..].join("\n")
}

const SIGN_OFFS: &[&str] = &[
    "best regards",
    "kind regards",
    "regards",
    "best wishes",
    "best",
    "thanks",
    "thank you",
    "cheers",
    "sincerely",
    "с уважением",
    "спасибо",
    "дякую",
    "з повагою",
];

fn is_sign_off_line(line: &str) -> bool {
    let t = line
        .trim()
        .trim_end_matches([',', '!', '.', ':'])
        .to_lowercase();
    SIGN_OFFS.contains(&t.as_str())
}

/// Removes a trailing sign-off block: a sign-off line plus up to two short name lines
/// after it, at the very end. A sign-off phrase earlier in the text stays.
fn sign_off(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let content: Vec<usize> = (0..lines.len())
        .filter(|&i| !lines[i].trim().is_empty())
        .collect();
    let n = content.len();
    for back in 0..3.min(n) {
        let tail = &content[n - 1 - back..];
        let start = tail[0];
        if tail.iter().any(|&i| lines[i].trim().starts_with('>')) {
            return text.to_string();
        }
        if is_sign_off_line(lines[start])
            && tail[1..]
                .iter()
                .all(|&i| lines[i].trim().chars().count() <= 40)
        {
            let kept = lines[..start].join("\n");
            return kept.trim_end().to_string();
        }
    }
    text.to_string()
}

/// Turns a closing `!` into `.`.
fn exclamation(text: &str) -> String {
    let trimmed = text.trim_end();
    if !trimmed.ends_with('!')
        || trimmed
            .lines()
            .last()
            .is_some_and(|l| l.trim().starts_with('>'))
    {
        return text.to_string();
    }
    let body = trimmed.trim_end_matches('!');
    format!("{body}.{}", &text[trimmed.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn scoped_check_rewrites_only_on_its_channel() {
        let text = "Hi Anna,\n\nGot it — will do.";
        let n = never(&["greeting:teams", "em-dash:mail"]);
        let teams = cleanup(text, Channel::Teams, &n);
        assert_eq!(teams.text, "Got it — will do.");
        assert_eq!(teams.cleaned, vec!["greeting:teams"]);
        let mail = cleanup(text, Channel::Mail, &n);
        assert_eq!(mail.text, "Hi Anna,\n\nGot it, will do.");
        assert_eq!(mail.cleaned, vec!["em-dash:mail"]);
    }

    #[test]
    fn phrase_only_flags() {
        let c = cleanup(
            "Kindly confirm.",
            Channel::Mail,
            &never(&["kindly", "absent"]),
        );
        assert_eq!(c.text, "Kindly confirm.");
        assert_eq!(c.flagged, vec!["kindly"]);
        assert!(c.cleaned.is_empty());
    }

    #[test]
    fn original_text_kept() {
        let c = cleanup(
            "Hello,\nDone!",
            Channel::Teams,
            &never(&["greeting", "exclamation"]),
        );
        assert_eq!(c.original, "Hello,\nDone!");
        assert_eq!(c.text, "Done.");
        assert_eq!(c.cleaned, vec!["greeting", "exclamation"]);
    }

    #[test]
    fn mid_paragraph_greeting_word_untouched() {
        let n = never(&["greeting", "sign-off"]);
        let text = "Please check the report.\nHi Anna, thanks for asking.\n> Привет, команда,\nHello is a word.";
        assert_eq!(cleanup(text, Channel::Mail, &n).text, text);
        let quoted = "> Hi Anna,\nYes, agreed.";
        assert_eq!(cleanup(quoted, Channel::Mail, &n).text, quoted);
        let word = "Hi-fi gear arrived, check it.";
        assert_eq!(cleanup(word, Channel::Mail, &n).text, word);
    }

    #[test]
    fn mixed_cyrillic_and_latin() {
        let n = never(&["greeting", "sign-off"]);
        let text = "Привет, Anna!\n\nОтправил PR, thanks for the review.\n\nС уважением,\nНикита";
        assert_eq!(
            cleanup(text, Channel::Mail, &n).text,
            "Отправил PR, thanks for the review."
        );
        let mid = "Отправил PR.\nСпасибо, Anna, всё ок.\nBest regards";
        assert_eq!(
            cleanup(mid, Channel::Mail, &n).text,
            "Отправил PR.\nСпасибо, Anna, всё ок."
        );
    }

    #[test]
    fn every_named_check_is_in_the_table() {
        let names: Vec<&str> = NAMED_CHECKS.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, ["em-dash", "greeting", "sign-off", "exclamation"]);
        assert!(is_named_check("greeting:teams"));
        assert!(!is_named_check("greeting:slack"));
        assert!(!is_named_check("Kindly"));
    }
}
