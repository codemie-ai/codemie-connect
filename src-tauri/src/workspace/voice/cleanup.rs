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
            // A check never empties the draft: a one-line "Thanks!" stays as it is.
            if next != out && !next.trim().is_empty() {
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
            && contains_phrase(&lower, &entry.to_lowercase())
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

/// Whether `phrase` occurs in `haystack` as whole words: the characters next to a match are not
/// letters or digits, so "кот" is not found in "котлета". Both arguments are lowercased.
fn contains_phrase(haystack: &str, phrase: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    haystack.match_indices(phrase).any(|(i, m)| {
        let before = haystack[..i].chars().next_back();
        let after = haystack[i + m.len()..].chars().next();
        let starts = phrase.chars().next().is_some_and(|c| !word(c)) || !before.is_some_and(word);
        let ends = phrase.chars().next_back().is_some_and(|c| !word(c)) || !after.is_some_and(word);
        starts && ends
    })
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

/// Words that may follow an opener in place of a name ("Hi team,").
const ADDRESSEES: &[&str] = &[
    "all",
    "everyone",
    "team",
    "there",
    "folks",
    "colleagues",
    "коллеги",
    "всем",
    "всім",
    "команда",
];

/// The greeting at the start of `line` (opener, then a name of up to three words, then its
/// punctuation): how many bytes it takes, or `None` when the line does not open with one.
/// "Hello is a word." is no greeting: what follows the opener is neither a name nor set off by
/// punctuation.
fn greeting_len(line: &str) -> Option<usize> {
    if line.trim_start().starts_with('>') {
        return None;
    }
    let lead = line.len() - line.trim_start().len();
    let t = &line[lead..];
    let opener = GREETINGS.iter().find_map(|g| {
        let n = g.chars().count();
        let end = t.char_indices().nth(n).map_or(t.len(), |(i, _)| i);
        let whole_word = !t[end..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '-');
        (t[..end].to_lowercase() == *g && whole_word).then_some(end)
    })?;
    let mut at = opener;
    let after = t[at..].trim_start();
    let comma = after.starts_with(',');
    if comma {
        at = t.len() - after.len() + 1;
    }
    let rest = &t[at..];
    let stop = rest.find([',', '!', '.', ':']).unwrap_or(rest.len());
    let words: Vec<&str> = rest[..stop].split_whitespace().collect();
    let named = words.len() <= 3
        && words.iter().all(|w| {
            w.chars().next().is_some_and(char::is_uppercase)
                || ADDRESSEES.contains(&w.to_lowercase().as_str())
        });
    let end = if named && stop < rest.len() {
        at + stop + 1
    } else if named {
        t.len()
    } else if comma {
        at
    } else {
        return None;
    };
    Some(lead + end)
}

/// Removes a leading greeting (and the blank lines after it when it is the whole line). Only
/// the first non-empty line is looked at, never a mid-paragraph word or a quoted line; what
/// follows the greeting on its line stays, from a capital letter.
fn greeting(text: &str) -> String {
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    let Some(first) = lines.iter().position(|l| !l.trim().is_empty()) else {
        return text.to_string();
    };
    let Some(n) = greeting_len(&lines[first]) else {
        return text.to_string();
    };
    let rest = lines[first][n..].trim();
    if rest.is_empty() {
        let mut next = first + 1;
        while next < lines.len() && lines[next].trim().is_empty() {
            next += 1;
        }
        return lines[next..].join("\n");
    }
    let mut cs = rest.chars();
    lines[first] = match cs.next() {
        Some(c) => c.to_uppercase().chain(cs).collect(),
        None => String::new(),
    };
    lines[first..].join("\n")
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

/// A line that reads as a name: one to three words, each from a capital letter, no sentence
/// punctuation but an initial's dot.
fn is_name_line(line: &str) -> bool {
    let t = line.trim();
    let words: Vec<&str> = t.split_whitespace().collect();
    (1..=3).contains(&words.len())
        && t.chars().count() <= 40
        && !t.contains(['!', '?', ',', ':', ';'])
        && words.iter().all(|w| {
            w.chars().next().is_some_and(char::is_uppercase)
                && (!w.ends_with('.') || w.chars().count() == 2)
        })
}

/// Removes a trailing sign-off block: a sign-off line plus up to two name lines after it, at
/// the very end. A sign-off phrase earlier in the text, or one a real sentence follows, stays.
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
        if is_sign_off_line(lines[start]) && tail[1..].iter().all(|&i| is_name_line(lines[i])) {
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
    fn cr028_phrase_matches_whole_words_only() {
        let flagged = |text: &str, phrase: &str| {
            cleanup(text, Channel::Mail, &never(&[phrase]))
                .flagged
                .len()
                == 1
        };
        assert!(!flagged("Это котлета.", "кот"));
        assert!(flagged("Кот пришёл.", "кот"));
        assert!(!flagged("That is a skindly note.", "kindly"));
        assert!(!flagged("Kindlyness aside.", "kindly"));
        assert!(flagged("Kindly, confirm.", "kindly"));
        assert!(flagged("We will circle back soon.", "circle back"));
        assert!(!flagged("We will circle backwards.", "circle back"));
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
    #[test]
    fn cleanup_never_empties_a_short_draft() {
        let n = never(&["greeting", "sign-off", "exclamation"]);
        for text in ["Thanks!", "Hi Ann!"] {
            let c = cleanup(text, Channel::Mail, &n);
            assert!(!c.text.trim().is_empty(), "{text} became {:?}", c.text);
            assert!(
                !c.cleaned.iter().any(|x| x == "greeting" || x == "sign-off"),
                "{c:?}"
            );
        }
    }

    #[test]
    fn greeting_with_content_keeps_the_content() {
        let n = never(&["greeting"]);
        assert_eq!(
            cleanup("Hi, yes I'll send it today.", Channel::Teams, &n).text,
            "Yes I'll send it today."
        );
        assert_eq!(
            cleanup(
                "Hello Anna, the report is ready.\nSee attached.",
                Channel::Mail,
                &n
            )
            .text,
            "The report is ready.\nSee attached."
        );
        let word = "Hello is a word.";
        assert_eq!(cleanup(word, Channel::Mail, &n).text, word);
        assert_eq!(
            cleanup("Good morning team,\n\nAll set.", Channel::Mail, &n).text,
            "All set."
        );
    }

    #[test]
    fn sign_off_keeps_a_real_closing_line() {
        let n = never(&["sign-off"]);
        for text in [
            "Thanks!\nSee you Monday.",
            "Done.\nThanks!\nSee you Monday.",
        ] {
            assert_eq!(cleanup(text, Channel::Mail, &n).text, text);
        }
        assert_eq!(
            cleanup("Done.\n\nBest regards,\nTaylor Reed", Channel::Mail, &n).text,
            "Done."
        );
    }
}
