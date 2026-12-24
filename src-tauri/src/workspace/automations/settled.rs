//! What a client's short closing message says: thanks, "it works", or "I'll try it" (AC18 of the
//! `2026-12-23-workflow-clarity` story). A message is read as one of these only when every word of
//! it is known; one unknown word (a new problem, a request, a question) leaves it unread, so its
//! conversation keeps waiting.
use super::rules::MessageIn;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Said {
    Thanks,
    Solved,
    /// Will try the answer: settles nothing and asks nothing.
    Trying,
}

const MAX_CHARS: usize = 200;
const MAX_NAME_WORDS: usize = 4;

/// Whether a short reply says the work is done ("Done", "Yes, done!"). From us that answers a
/// client; "ok" or "got it" only promises to look.
pub(super) fn says_done(text: &str) -> bool {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w == "done")
}

/// What a known phrase counts as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Thanks,
    Solved,
    /// "It works" alone may be a bystander's; with thanks, "now" or "yes" it says solved.
    Works,
    Trying,
    /// "Yes, thanks" may accept an offer, so it is not mere thanks.
    Yes,
    Now,
    /// "Looks like", "seems that": opens "it was fixed" or "it works", and says nothing alone.
    Hedge,
    Filler,
}

const THANKS: &[&str] = &[
    "thanks",
    "thank you",
    "thank u",
    "thx",
    "tnx",
    "ty",
    "many thanks",
    "much appreciated",
    "appreciated",
    "appreciate it",
    "i appreciate it",
    "спасибо",
    "спс",
    "благодарю",
    "дякую",
    "дяки",
    "дяк",
    "спасибі",
];
const SOLVED: &[&str] = &[
    "it's working now",
    "it is working now",
    "working now",
    "works now",
    "it worked",
    "that worked",
    "this worked",
    "it helped",
    "that helped",
    "this helped",
    "solved",
    "it's solved",
    "it is solved",
    "resolved",
    "it's resolved",
    "it is resolved",
    "issue solved",
    "issue resolved",
    "the issue is solved",
    "the issue is resolved",
    "issue is solved",
    "issue is resolved",
    "problem solved",
    "the problem is solved",
    "problem is solved",
    "fixed",
    "it's fixed",
    "it is fixed",
    "it was fixed",
    "it was solved",
    "it was resolved",
    "it has been fixed",
    "it has been solved",
    "it has been resolved",
    "it got fixed",
    "the issue was fixed",
    "the issue was resolved",
    "the issue is fixed",
    "the issue has been fixed",
    "the issue has been resolved",
    "the problem was fixed",
    "the problem is fixed",
    "i have access now",
    "now i have access",
    "i got access",
    "i can log in now",
    "now i can log in",
    "i can login now",
    "now i can login",
    "i can see it now",
    "now i can see it",
    "заработало",
    "помогло",
    "получилось",
    "решено",
    "решилось",
    "проблема решена",
    "вопрос решен",
    "доступ появился",
    "исправлено",
    "было исправлено",
    "исправили",
    "починили",
    "проблему решили",
    "проблему исправили",
    "запрацювало",
    "допомогло",
    "вийшло",
    "вирішено",
    "проблему вирішено",
    "питання вирішено",
    "доступ з'явився",
    "виправлено",
    "було виправлено",
    "виправили",
    "полагодили",
    "проблему вирішили",
    "проблему виправили",
];
const WORKS: &[&str] = &[
    "it works",
    "it works fine",
    "it's working",
    "it is working",
    "everything works",
    "everything works fine",
    "everything is working",
    "all works",
    "all works fine",
    "seems to work",
    "seems to be working",
    "i have access",
    "i can log in",
    "i can login",
    "i can see it",
    "работает",
    "все работает",
    "доступ есть",
    "есть доступ",
    "у меня есть доступ",
    "працює",
    "все працює",
    "доступ є",
    "є доступ",
    "у мене є доступ",
    "маю доступ",
];
const TRYING: &[&str] = &[
    "i'll try",
    "i will try",
    "will try",
    "let me try",
    "i'll check",
    "i will check",
    "will check",
    "let me check",
    "попробую",
    "проверю",
    "спробую",
    "перевірю",
];
const YES: &[&str] = &["yes", "yep", "yeah", "sure", "да", "ага", "так"];
const NOW: &[&str] = &["now", "теперь", "сейчас", "уже", "тепер", "зараз", "вже"];
const HEDGE: &[&str] = &[
    "looks like",
    "it looks like",
    "seems",
    "seems like",
    "seems that",
    "seems to be",
    "it seems",
    "it seems like",
    "it seems that",
    "похоже",
    "кажется",
    "вроде",
    "вроде бы",
    "схоже",
    "здається",
    "начебто",
    "ніби",
];
/// What may follow a hedge, also after a comma: "Похоже, что исправили".
const THAT: &[&str] = &["что", "що"];
/// "I have access to the project": words that open what the access is to, and what it may be to
/// when more than one word names it.
const TO: &[&str] = &["to", "к", "ко", "до"];
const THING_OPENING: &[&str] = &["the", "your", "our", "my", "this"];
const THINGS: &[&str] = &[
    "account",
    "app",
    "application",
    "board",
    "channel",
    "cluster",
    "dashboard",
    "environment",
    "folder",
    "group",
    "page",
    "portal",
    "project",
    "repo",
    "repository",
    "server",
    "site",
    "space",
    "system",
    "tool",
    "wiki",
    "workspace",
    "аккаунту",
    "группе",
    "папке",
    "порталу",
    "проекту",
    "репозиторию",
    "серверу",
    "системе",
    "акаунта",
    "групи",
    "папки",
    "порталу",
    "проекту",
    "репозиторію",
    "сервера",
    "системи",
];
/// Words that make it access to less than was asked for.
const NOT_THINGS: &[&str] = &[
    "old", "wrong", "other", "some", "part", "half", "first", "second", "none",
];
const FILLER: &[&str] = &[
    "all",
    "everyone",
    "everybody",
    "both",
    "team",
    "support team",
    "guys",
    "folks",
    "colleagues",
    "dear",
    "hi",
    "hello",
    "hey",
    "again",
    "so much",
    "very much",
    "a lot",
    "it",
    "this",
    "that",
    "and",
    "ok",
    "okay",
    "great",
    "perfect",
    "awesome",
    "excellent",
    "cool",
    "nice",
    "super",
    "good",
    "got it",
    "understood",
    "все",
    "всем",
    "большое",
    "огромное",
    "очень",
    "еще раз",
    "коллеги",
    "ребята",
    "команда",
    "привет",
    "и",
    "ок",
    "отлично",
    "супер",
    "хорошо",
    "понял",
    "поняла",
    "понятно",
    "за помощь",
    "за поддержку",
    "за ответ",
    "за быстрый ответ",
    "за оперативность",
    "за информацию",
    "всім",
    "дуже",
    "велике",
    "щиро",
    "ще раз",
    "колеги",
    "привіт",
    "і",
    "та",
    "чудово",
    "добре",
    "зрозумів",
    "зрозуміла",
    "зрозуміло",
    "за допомогу",
    "за підтримку",
    "за відповідь",
    "за швидку відповідь",
    "за інформацію",
];
/// "for the quick help": what thanks may be for.
const FOR_OPENING: &[&str] = &[
    "the", "your", "all", "quick", "fast", "prompt", "great", "kind",
];
const FOR_WHAT: &[&str] = &[
    "help",
    "support",
    "assistance",
    "response",
    "reply",
    "answer",
    "update",
    "information",
    "info",
    "explanation",
    "clarification",
    "time",
];
/// Capitalized words that are no person's name: they open a problem, a request or a reminder.
const NOT_NAMES: &[&str] = &[
    "a",
    "access",
    "account",
    "also",
    "another",
    "any",
    "anyone",
    "but",
    "down",
    "error",
    "errors",
    "export",
    "help",
    "how",
    "however",
    "if",
    "import",
    "issue",
    "issues",
    "invoice",
    "just",
    "last",
    "login",
    "missing",
    "more",
    "need",
    "never",
    "new",
    "next",
    "no",
    "nobody",
    "not",
    "nothing",
    "one",
    "only",
    "page",
    "partially",
    "password",
    "please",
    "problem",
    "question",
    "quick",
    "reminder",
    "report",
    "request",
    "same",
    "server",
    "still",
    "support",
    "the",
    "unfortunately",
    "until",
    "update",
    "urgent",
    "waiting",
    "what",
    "when",
    "where",
    "why",
    "ошибка",
    "доступ",
    "не",
    "нет",
    "но",
    "еще",
    "только",
    "пока",
    "как",
    "когда",
    "почему",
    "срочно",
    "жду",
    "ждем",
    "напоминаю",
    "опять",
    "снова",
    "также",
    "вопрос",
    "проблема",
    "нужно",
    "надо",
    "помогите",
    "помилка",
    "ні",
    "але",
    "ще",
    "тільки",
    "поки",
    "як",
    "коли",
    "чому",
    "терміново",
    "чекаю",
    "чекаємо",
    "нагадую",
    "знову",
    "також",
    "питання",
    "потрібно",
    "треба",
    "допоможіть",
];
const UNHAPPY: &[char] = &[
    '👎', '😞', '😢', '😭', '😡', '😠', '🙁', '😕', '😟', '😔', '☹',
];

/// What comes between a word and the next one.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Gap {
    Space,
    Comma,
    Break,
}
struct Word {
    lower: String,
    capital: bool,
    after: Gap,
}

/// The words of `text`; `None` when it asks something, looks unhappy or holds a sign no thanks has.
fn words(text: &str) -> Option<Vec<Word>> {
    let mut out: Vec<Word> = Vec::new();
    let mut word = String::new();
    let push = |word: &mut String, out: &mut Vec<Word>| {
        let w = std::mem::take(word);
        let w = w.trim_matches('\'');
        if !w.is_empty() {
            out.push(Word {
                lower: w.to_lowercase().replace('ё', "е"),
                // An acronym is no name.
                capital: w.starts_with(char::is_uppercase) && w.contains(char::is_lowercase),
                after: Gap::Space,
            });
        }
    };
    for c in text.chars() {
        let gap = match c {
            c if c.is_alphanumeric() => {
                word.push(c);
                continue;
            }
            '\'' | '’' | 'ʼ' => {
                word.push('\'');
                continue;
            }
            '\n' | '.' | '!' | ';' | ':' | '…' => Gap::Break,
            ',' | '(' | ')' | '–' | '—' => Gap::Comma,
            '-' | '@' | '+' | '"' | '&' => Gap::Space,
            c if c.is_whitespace() => Gap::Space,
            c if UNHAPPY.contains(&c) => return None,
            c if crate::workspace::twin::triage::is_emoji(c) => Gap::Break,
            _ => return None,
        };
        push(&mut word, &mut out);
        if let Some(last) = out.last_mut().filter(|_| gap != Gap::Space) {
            if last.after != Gap::Break {
                last.after = gap;
            }
        }
    }
    push(&mut word, &mut out);
    Some(out)
}

/// How many words of `words` say what an access just named is to ("to the billing portal"). An
/// article and any one word, or up to two words before a known thing; 0 when it is neither.
fn access_to(words: &[Word]) -> usize {
    let together = |len: usize| words[..len - 1].iter().all(|w| w.after == Gap::Space);
    if !words
        .first()
        .is_some_and(|w| TO.contains(&w.lower.as_str()))
    {
        return 0;
    }
    let from = 1 + words
        .get(1)
        .is_some_and(|w| THING_OPENING.contains(&w.lower.as_str())) as usize;
    let thing = |i: usize| {
        words
            .get(i)
            .is_some_and(|w| THINGS.contains(&w.lower.as_str()))
    };
    let plain = |i: usize| {
        words.get(i).is_some_and(|w| {
            let w = w.lower.as_str();
            !NOT_NAMES.contains(&w) && !NOT_THINGS.contains(&w)
        })
    };
    let len = (from..from + 3)
        .find(|&i| thing(i) && (from..i).all(plain))
        .or_else(|| plain(from).then_some(from))
        .map_or(0, |i| i + 1);
    if len > 0 && together(len) {
        len
    } else {
        0
    }
}

/// The longest known phrase that starts `words`, and how many words it has.
fn phrase(words: &[Word]) -> Option<(usize, Part)> {
    let lists = [
        (THANKS, Part::Thanks),
        (SOLVED, Part::Solved),
        (WORKS, Part::Works),
        (TRYING, Part::Trying),
        (YES, Part::Yes),
        (NOW, Part::Now),
        (HEDGE, Part::Hedge),
        (FILLER, Part::Filler),
    ];
    let known = |p: &str| {
        let mut len = 0;
        for part in p.split(' ') {
            let fits = words.get(len).is_some_and(|w| w.lower == part)
                && (len == 0 || words[len - 1].after == Gap::Space);
            if !fits {
                return None;
            }
            len += 1;
        }
        Some(len)
    };
    let found = lists
        .iter()
        .flat_map(|(list, part)| list.iter().filter_map(|p| Some((known(p)?, *part))))
        .max_by_key(|(len, _)| *len)
        .map(|(len, part)| match part {
            Part::Hedge => {
                let that = words
                    .get(len)
                    .is_some_and(|w| THAT.contains(&w.lower.as_str()));
                (len + that as usize, part)
            }
            _ if words[len - 1].after == Gap::Space
                && ["access", "доступ"].contains(&words[len - 1].lower.as_str()) =>
            {
                (len + access_to(&words[len..]), part)
            }
            _ => (len, part),
        });
    // "Доступ к проекту появился" names the thing before the verb.
    let found = found.or_else(|| {
        let first = words.first().filter(|w| w.lower == "доступ")?;
        let to = access_to(&words[1..]);
        let end = words
            .get(1 + to)
            .filter(|_| to > 0 && first.after == Gap::Space && words[to].after == Gap::Space)?;
        match end.lower.as_str() {
            "появился" | "з'явився" => Some((to + 2, Part::Solved)),
            "есть" | "є" => Some((to + 2, Part::Works)),
            _ => None,
        }
    });
    found.or_else(|| {
        let (_, rest) = words.split_first().filter(|(w, _)| w.lower == "for")?;
        let skip = rest
            .iter()
            .take_while(|w| FOR_OPENING.contains(&w.lower.as_str()))
            .count();
        FOR_WHAT
            .contains(&rest.get(skip)?.lower.as_str())
            .then_some((skip + 2, Part::Filler))
    })
}

/// How many words from the start of `words` name a person.
fn names(words: &[Word], opens_message: bool) -> usize {
    let mut len = 0;
    while len < words.len().min(MAX_NAME_WORDS) {
        let w = &words[len];
        if !w.capital
            || NOT_NAMES.contains(&w.lower.as_str())
            || (len > 0 && (words[len - 1].after == Gap::Break || phrase(&words[len..]).is_some()))
        {
            break;
        }
        len += 1;
    }
    // Any first word has a capital: one alone is a name only when a comma sets it apart.
    if opens_message && len == 1 && words[0].after != Gap::Comma {
        return 0;
    }
    len
}

fn read(text: &str) -> Option<Said> {
    if text.chars().count() > MAX_CHARS || text.contains(":(") || text.contains(":-(") {
        return None;
    }
    let words = words(text)?;
    let mut parts: Vec<Part> = Vec::new();
    let mut at = 0;
    while at < words.len() {
        if let Some((len, part)) = phrase(&words[at..]) {
            parts.push(part);
            at += len;
            continue;
        }
        // A name stands at the start or beside what was just said, not as a sentence of its own.
        let len = if at == 0 || words[at - 1].after != Gap::Break {
            names(&words[at..], at == 0)
        } else {
            0
        };
        if len == 0 {
            return None;
        }
        at += len;
    }
    let has = |p: Part| parts.contains(&p);
    if has(Part::Hedge) && !has(Part::Solved) && !has(Part::Works) {
        None
    } else if has(Part::Trying) {
        Some(Said::Trying)
    } else if has(Part::Solved)
        || has(Part::Works) && (has(Part::Thanks) || has(Part::Now) || has(Part::Yes))
    {
        Some(Said::Solved)
    } else if has(Part::Thanks) && !has(Part::Yes) {
        Some(Said::Thanks)
    } else {
        None
    }
}

/// Whether the text of Teams message `m` is all it shows: no subject and no picture.
pub(super) fn text_is_all(m: &MessageIn) -> bool {
    !m.has_pictures && (m.mention_text.is_empty() || m.mention_text.trim() == m.text.trim())
}

/// What channel post `m` says, when that is all it says.
pub(super) fn said(m: &MessageIn) -> Option<Said> {
    if text_is_all(m) {
        read(&m.text)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_messages_are_read_in_three_languages() {
        for text in [
            "Thanks!",
            "Thank you Alex Kim!",
            "Thanks a lot, Alex 🙂",
            "Alex Kim, thank you so much for the quick help!",
            "Many thanks, Alex and Robin!",
            "Ok, thanks for your support 🙏🏻",
            "Большое спасибо, Анна!",
            "Спасибо за помощь 👍",
            "Всё понятно, спасибо",
            "Щиро дякую, Олено!",
            "Дуже дякую за допомогу",
        ] {
            assert_eq!(read(text), Some(Said::Thanks), "{text}");
        }
        for text in [
            "Alex Kim now I have access, thanks for the help.",
            "It works now, thanks",
            "Yes, it works. Thank you!",
            "Thank you, that helped",
            "Hi Alex, everything works fine now 🎉",
            "The issue is resolved, thanks all",
            "Заработало, спасибо!",
            "Теперь всё работает",
            "Вже працює, дякую",
            "Дякую, допомогло!",
            "Alex Kim now I have access to repository, thanks for the help.",
            "I have access to staging now, thanks",
            "I got access to the billing portal, thank you!",
            "looks like it was fixed",
            "It seems the issue has been resolved",
            "seems that it works) Thanks a lot 🙂🎉",
            "Seems to work now, thanks",
            "Похоже, что исправили",
            "Кажется, всё починили, спасибо",
            "Вроде работает, спасибо",
            "Теперь есть доступ к репозиторию, спасибо",
            "Доступ к проекту появился",
            "Схоже, виправили",
            "Здається, що вже працює)",
            "Тепер маю доступ до репозиторію, дякую",
        ] {
            assert_eq!(read(text), Some(Said::Solved), "{text}");
        }
        for text in [
            "I'll try it",
            "Ok, let me check",
            "Попробую, спасибо",
            "Спробую",
        ] {
            assert_eq!(read(text), Some(Said::Trying), "{text}");
        }
    }

    #[test]
    fn anything_else_is_left_unread() {
        for text in [
            "",
            "Great",
            "Thanks, but it still fails",
            "Thanks in advance",
            "Thanks, does it work for exports?",
            "Thanks. Waiting",
            "Thanks! Login Page is blank",
            "Thank you 😢",
            "Thanks :(",
            "Yes, thanks",
            "No, thanks",
            "Not solved",
            "Not Solved",
            "Still not solved, thanks",
            "Nearly solved",
            "It works",
            "Works for me",
            "It worked yesterday",
            "Please get it fixed, thanks",
            "Tuesday works",
            "Urgent, thanks",
            "Access Request, thanks",
            "Is it solved",
            "looks like it was fixed, but the second one fails",
            "Looks like it was not fixed",
            "Looks like it was fixed?",
            "Looks like it was fixed only on staging",
            "Seems that it works",
            "Looks like the login page is down, thanks",
            "Looks like Alex, thanks",
            "thanks, I hope it lands this year",
            "I hope it was fixed",
            "Was it fixed",
            "I have access to nothing, thanks",
            "I have access to the old repository, thanks",
            "Now I have access to staging, please add production",
            "Now I have access to repository but the build fails",
            "Now I have access to repository builds fail, thanks",
            "Похоже, не исправили",
            "Что исправили",
            "Кажется, исправили, но вторая не работает",
            "Теперь есть доступ только к тесту, спасибо",
            "Схоже, ще не виправили",
            "Thanks, see https://status.example.test/1",
            "Не работает, спасибо",
            "Спасибо, но не помогло",
            "Спасибо, а как выгрузить отчет",
            "Не вирішено",
            "Дякую, але ще не працює",
            "Как решено",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
        let long = "Thanks ".repeat(40);
        assert_eq!(read(&long), None);
    }

    #[test]
    fn a_subject_or_a_picture_says_more_than_the_text() {
        let m = MessageIn {
            text: "Thanks!".into(),
            mention_text: "Thanks!".into(),
            ..MessageIn::default()
        };
        assert_eq!(said(&m), Some(Said::Thanks));
        let titled = MessageIn {
            mention_text: "Login Broken\nThanks!".into(),
            ..m.clone()
        };
        assert_eq!(said(&titled), None);
        let pictured = MessageIn {
            has_pictures: true,
            ..m
        };
        assert_eq!(said(&pictured), None);
    }
}
