//! Guards on decoded text (spec §7): lines that are known hallucinations or word lists are dropped,
//! a "me" line that repeats what the remote side said is echo, and a decode made with the glossary
//! as a hint is kept only when it agrees with the plain decode.
use super::Piece;

/// A me-piece sharing at least this share of its words with nearby remote speech is echo...
pub const ECHO_OVERLAP: f64 = 0.6;
/// ...when the two are at most this far apart (s).
pub const ECHO_WINDOW_S: f64 = 4.0;
/// A me-piece shorter than this is never taken for echo.
pub const ECHO_MIN_WORDS: usize = 3;
/// A hinted decode's length may be 0.6–1.8 times the plain one's...
pub const HINT_RATIO: (f64, f64) = (0.6, 1.8);
/// ...and at most this many characters longer.
pub const HINT_MAX_GROWTH: usize = 80;
/// Utterances shorter than this (s) keep the plain decode.
pub const HINT_MIN_S: f64 = 1.0;

/// Whole sentences that come from noise or silence, normalized ([`words`] joined by spaces).
const HALLUCINATIONS: &[&str] = &[
    "thanks for watching",
    "thank you for watching",
    "thank you so much for watching",
    "thanks for listening",
    "please subscribe",
    "like and subscribe",
    "спасибо за просмотр",
    "спасибо за внимание",
    "продолжение следует",
    "подписывайтесь на канал",
    "дякую за перегляд",
    "дякую за увагу",
    "підписуйтесь на канал",
];
/// Subtitle credits, at the start of a sentence (said mid-sentence they are real speech).
const CREDITS: &[&str] = &[
    "subtitles by",
    "subtitled by",
    "captions by",
    "amara org",
    "субтитры сделал",
    "субтитры создавал",
    "субтитры подготовил",
    "редактор субтитров",
    "субтитри зробив",
    "субтитри створив",
];
/// Sounds that say nothing on their own.
const FILLERS: &[&str] = &[
    "uh", "uhm", "um", "umm", "hmm", "hm", "mm", "ah", "eh", "er", "erm", "э", "ээ", "эм", "мм",
    "хм", "е", "ем", "м",
];

/// A text's words, lower case, without punctuation.
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// True for a sentence known to be made up from noise or silence: subtitle credits, "thanks for
/// watching", or nothing but fillers.
pub fn is_hallucination(text: &str) -> bool {
    let w = words(text);
    let line = w.join(" ");
    w.iter().all(|w| FILLERS.contains(&w.as_str()))
        || HALLUCINATIONS.contains(&line.as_str())
        || CREDITS.iter().any(|c| line.starts_with(c))
}

/// True for a list of words rather than speech ("Jira, Azure, Kubernetes, Terraform, Slack"): at
/// least 5 items between commas or semicolons, every one of one or two words.
pub fn is_word_list(text: &str) -> bool {
    let items: Vec<usize> = text
        .split([',', ';', '\n'])
        .map(|i| words(i).len())
        .filter(|&n| n > 0)
        .collect();
    items.len() >= 5 && items.iter().all(|&n| n <= 2)
}

/// The me-pieces that aren't echo: a piece of at least [`ECHO_MIN_WORDS`] words is dropped when at
/// least [`ECHO_OVERLAP`] of them were said on the remote track within [`ECHO_WINDOW_S`] of it.
/// Shorter replies ("Yes.", "Okay, sure.") repeat the other side too often to tell.
pub fn drop_echo(me: Vec<Piece>, remote: &[Piece]) -> Vec<Piece> {
    me.into_iter()
        .filter(|p| {
            let mine = words(&p.text);
            let mut heard: Vec<String> = remote
                .iter()
                .filter(|r| r.end >= p.start - ECHO_WINDOW_S && r.start <= p.end + ECHO_WINDOW_S)
                .flat_map(|r| words(&r.text))
                .collect();
            // Each remote word matches one of mine at most.
            let repeated = mine
                .iter()
                .filter(|w| match heard.iter().position(|h| h == *w) {
                    Some(i) => {
                        heard.swap_remove(i);
                        true
                    }
                    None => false,
                })
                .count();
            mine.len() < ECHO_MIN_WORDS || (repeated as f64) < ECHO_OVERLAP * mine.len() as f64
        })
        .collect()
}

/// The hinted text when it agrees with the plain decode of the same utterance, else `None` (keep
/// the plain text). It agrees when the utterance is at least [`HINT_MIN_S`] long, the lengths are
/// close ([`HINT_RATIO`], [`HINT_MAX_GROWTH`]), and it has no glossary term the plain decode
/// didn't hear something like.
pub fn choose_hinted(plain: &Piece, hinted: &Piece, terms: &[String]) -> Option<String> {
    if plain.end - plain.start < HINT_MIN_S {
        return None;
    }
    let (p, h) = (plain.text.chars().count(), hinted.text.chars().count());
    let ratio = h as f64 / p.max(1) as f64;
    if ratio < HINT_RATIO.0 || ratio > HINT_RATIO.1 || h > p + HINT_MAX_GROWTH {
        return None;
    }
    let (pw, hw) = (words(&plain.text), words(&hinted.text));
    let added = terms.iter().any(|t| {
        let t = words(t).concat();
        !t.is_empty() && count(&hw, &t, 0) > count(&pw, &t, t.chars().count() / 4)
    });
    (!added).then(|| hinted.text.clone())
}

/// How often `term` (lower case, no spaces) appears in `words` as one to three adjacent words run
/// together, within `typos` edits.
fn count(words: &[String], term: &str, typos: usize) -> usize {
    let (mut i, mut n) = (0, 0);
    while i < words.len() {
        match (i + 1..=(i + 3).min(words.len()))
            .find(|&j| edits(&words[i..j].concat(), term) <= typos)
        {
            Some(j) => {
                n += 1;
                i = j;
            }
            None => i += 1,
        }
    }
    n
}

/// Levenshtein distance in characters.
fn edits(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let next = (prev + usize::from(ca != *cb))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            prev = row[j + 1];
            row[j + 1] = next;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(start: f64, end: f64, text: &str) -> Piece {
        Piece {
            start,
            end,
            text: text.into(),
            lang: None,
        }
    }

    #[test]
    fn hallucination_lines_are_dropped() {
        for made_up in [
            "Thanks for watching!",
            "Thank you for watching.",
            "Subtitles by the Amara.org community",
            "Спасибо за просмотр.",
            "Дякую за перегляд!",
            "Субтитры сделал DimaTorzok",
            "Редактор субтитров А. Синецкая",
            "Um.",
            "Uh, hmm...",
            "Э-э.",
            "...",
        ] {
            assert!(is_hallucination(made_up), "{made_up}");
        }
        for real in [
            "Thanks for watching the demo yesterday, it helped.",
            "Um, I think we should ship on Friday.",
            "Yes.",
            "Okay.",
            "Добре, домовились.",
            "Can you send the subtitles by Friday?",
            "Нам нужен редактор субтитров.",
        ] {
            assert!(!is_hallucination(real), "{real}");
        }
    }

    #[test]
    fn word_lists_are_dropped() {
        assert!(is_word_list(
            "Kubernetes, Terraform, Jira, Confluence, CodeMie, Azure."
        ));
        assert!(is_word_list("Jira; Azure; Slack; Teams; Outlook"));
        assert!(!is_word_list(
            "We moved the service to Kubernetes, then to Azure, and it worked."
        ));
        assert!(!is_word_list("Yes, no, maybe."));
        assert!(!is_word_list(
            "We use Jira, Confluence, Slack, Teams, and Outlook."
        ));
        assert!(!is_word_list("Let us meet on Thursday at ten."));
    }

    #[test]
    fn echoed_me_lines_are_dropped() {
        let remote = vec![
            piece(
                10.0,
                13.0,
                "The build dropped frames whenever the share started.",
            ),
            piece(30.0, 32.0, "Let us look at it on Thursday."),
            piece(40.0, 41.5, "Yes, Friday works. You?"),
        ];
        let me = vec![
            // The remote line again, 0.2 s later: echo.
            piece(
                10.2,
                13.2,
                "build dropped frames whenever the share started",
            ),
            // Mostly the same words, but 10 s after: not echo.
            piece(
                23.5,
                26.0,
                "the build dropped frames whenever the share started",
            ),
            // Said at the same time, different words: kept.
            piece(30.1, 32.0, "I can do Friday instead."),
            // Half the words echo: under 60%, kept.
            piece(31.0, 33.0, "on Thursday I am away from the office"),
            // A short reply with a word the remote just said: too short to tell, kept.
            piece(41.8, 42.1, "Yes."),
        ];
        let kept: Vec<String> = drop_echo(me, &remote).into_iter().map(|p| p.text).collect();
        assert_eq!(
            kept,
            [
                "the build dropped frames whenever the share started",
                "I can do Friday instead.",
                "on Thursday I am away from the office",
                "Yes.",
            ]
        );
    }

    #[test]
    fn hinted_decode_kept_only_when_it_agrees() {
        let terms = vec!["CodeMie".to_string(), "Kubernetes".to_string()];
        let plain = piece(0.0, 2.5, "we deploy with code me tomorrow");
        // A spelling the plain decode heard something like: kept.
        assert_eq!(
            choose_hinted(
                &plain,
                &piece(0.0, 2.5, "we deploy with CodeMie tomorrow"),
                &terms
            ),
            Some("we deploy with CodeMie tomorrow".into())
        );
        // A term the plain decode didn't hear at all: added, so dropped.
        let plain = piece(0.0, 2.5, "let us meet tomorrow morning");
        assert_eq!(
            choose_hinted(
                &plain,
                &piece(0.0, 2.5, "let us meet Kubernetes tomorrow morning"),
                &terms
            ),
            None
        );
        // Under 1 s: the plain decode stays.
        let short = piece(0.0, 0.8, "code me");
        assert_eq!(
            choose_hinted(&short, &piece(0.0, 0.8, "CodeMie"), &terms),
            None
        );
        // Much shorter or much longer: dropped.
        let plain = piece(0.0, 3.0, "okay so the plan for the release is fine");
        assert_eq!(
            choose_hinted(&plain, &piece(0.0, 3.0, "okay"), &terms),
            None
        );
        let long = format!(
            "{} {}",
            plain.text,
            "and then some more words that were never said ".repeat(3)
        );
        assert_eq!(choose_hinted(&plain, &piece(0.0, 3.0, &long), &terms), None);
        // No terms involved and the same length: the hinted decode is fine.
        assert_eq!(
            choose_hinted(
                &plain,
                &piece(0.0, 3.0, "Okay, so the plan for the release is fine."),
                &terms
            ),
            Some("Okay, so the plan for the release is fine.".into())
        );
    }
}
