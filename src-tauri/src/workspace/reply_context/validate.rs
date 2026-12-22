//! Validates what a reply-context source answers and what a plugin's
//! `playbooks()` returns. Over-long text is cut at a line end, extra items and
//! unknown fields are dropped, malformed input is `Invalid`. Nothing here keeps
//! state: `playbooks()` results are never cached.

use serde_json::{Map, Value};

/// Every limit of an answer, in one table read by the validator and the tests.
pub(crate) const CAPS: &[(&str, usize)] = &[
    ("style", 3_000),
    ("person.writing", 6_000),
    ("person.about", 1_500),
    ("playbooks", 5),
    ("playbook.markdown", 6_000),
    ("rules", 10),
    ("rule.text", 600),
    ("facts", 8),
    ("fact.text", 600),
    ("never", 30),
    ("never.phrase", 80),
    ("person.name", 200),
    ("person.reference", 500),
    ("rule.why", 500),
    ("fact.title", 200),
    ("fact.reference", 500),
    ("playbook.slug", 200),
    ("playbook.name", 200),
    ("playbook.audience", 200),
    ("playbook.language", 200),
    ("playbook.delivery", 200),
    ("playbook_list", 50),
];

fn cap(name: &str) -> usize {
    CAPS.iter()
        .find(|(n, _)| *n == name)
        .map_or(0, |(_, limit)| *limit)
}

/// The answer is malformed: the source is recorded as `invalid`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Invalid(pub String);

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Answer {
    pub style: Option<String>,
    pub person: Option<Person>,
    pub playbooks: Vec<AnswerPlaybook>,
    pub rules: Vec<Rule>,
    pub facts: Vec<Fact>,
    pub never: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Person {
    pub name: Option<String>,
    pub writing: Option<String>,
    pub about: Option<String>,
    pub reference: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AnswerPlaybook {
    pub item: PlaybookItem,
    pub markdown: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rule {
    pub text: String,
    pub why: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Fact {
    pub title: Option<String>,
    pub reference: Option<String>,
    pub text: String,
}

/// One entry of a plugin's `playbooks()` listing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlaybookItem {
    pub slug: String,
    pub name: String,
    pub audience: Option<String>,
    pub language: Option<String>,
    pub delivery: Option<String>,
    pub confidence_threshold: Option<f64>,
}

fn bad<T>(what: &str) -> Result<T, Invalid> {
    Err(Invalid(what.to_string()))
}

/// Cuts `text` to `limit` characters, back to the last line end when it is cut.
fn cut(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let head: String = text.chars().take(limit).collect();
    // A line end at index 0 would cut everything: fall back to the character cut.
    let kept = match head.rfind('\n') {
        Some(i) if i > 0 => &head[..i],
        _ => &head,
    };
    kept.trim_end().to_string()
}

fn opt_str(
    obj: &Map<String, Value>,
    key: &str,
    limit: Option<usize>,
) -> Result<Option<String>, Invalid> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(limit.map_or_else(|| s.clone(), |l| cut(s, l)))),
        Some(_) => bad(key),
    }
}

fn req_str(obj: &Map<String, Value>, key: &str, limit: Option<usize>) -> Result<String, Invalid> {
    opt_str(obj, key, limit)?.map_or_else(|| bad(key), Ok)
}

fn object<'a>(value: &'a Value, what: &str) -> Result<&'a Map<String, Value>, Invalid> {
    value.as_object().map_or_else(|| bad(what), Ok)
}

/// The first `limit` items of an optional array.
fn items<'a>(obj: &'a Map<String, Value>, key: &str, limit: usize) -> Result<&'a [Value], Invalid> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) => Ok(&a[..a.len().min(limit)]),
        Some(_) => bad(key),
    }
}

fn playbook_item(obj: &Map<String, Value>) -> Result<PlaybookItem, Invalid> {
    let threshold = match obj.get("confidenceThreshold") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_f64() {
            Some(t) if (0.0..=1.0).contains(&t) => Some(t),
            _ => return bad("confidenceThreshold"),
        },
    };
    let slug = req_str(obj, "slug", Some(cap("playbook.slug")))?;
    let name = req_str(obj, "name", Some(cap("playbook.name")))?;
    if slug.is_empty() || name.is_empty() {
        return bad("slug or name is empty");
    }
    Ok(PlaybookItem {
        slug,
        name,
        audience: opt_str(obj, "audience", Some(cap("playbook.audience")))?,
        language: opt_str(obj, "language", Some(cap("playbook.language")))?,
        delivery: opt_str(obj, "delivery", Some(cap("playbook.delivery")))?,
        confidence_threshold: threshold,
    })
}

/// A `never` entry: a phrase up to the cap. The named checks (`em-dash`, `greeting`,
/// `sign-off`, `exclamation`, optionally `:mail` / `:teams`) are short strings that
/// pass as they are; the table of names lives in `voice::cleanup::NAMED_CHECKS`.
/// An empty or over-long entry is dropped, not cut: a cut phrase would match other text.
fn never_entry(s: &str) -> bool {
    if crate::workspace::voice::cleanup::is_named_check(s) {
        return true;
    }
    if s.is_empty() || s.chars().count() > cap("never.phrase") {
        return false;
    }
    true
}

pub(crate) fn validate_answer(raw: Value) -> Result<Answer, Invalid> {
    let obj = object(&raw, "answer")?;
    let person = match obj.get("person") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let p = object(v, "person")?;
            Some(Person {
                name: opt_str(p, "name", Some(cap("person.name")))?,
                writing: opt_str(p, "writing", Some(cap("person.writing")))?,
                about: opt_str(p, "about", Some(cap("person.about")))?,
                reference: opt_str(p, "ref", Some(cap("person.reference")))?,
            })
        }
    };
    let mut playbooks = Vec::new();
    for v in items(obj, "playbooks", cap("playbooks"))? {
        let p = object(v, "playbook")?;
        playbooks.push(AnswerPlaybook {
            item: playbook_item(p)?,
            markdown: req_str(p, "markdown", Some(cap("playbook.markdown")))?,
        });
    }
    let mut rules = Vec::new();
    for v in items(obj, "rules", cap("rules"))? {
        let r = object(v, "rule")?;
        rules.push(Rule {
            text: req_str(r, "text", Some(cap("rule.text")))?,
            why: opt_str(r, "why", Some(cap("rule.why")))?,
        });
    }
    let mut facts = Vec::new();
    for v in items(obj, "facts", cap("facts"))? {
        let f = object(v, "fact")?;
        facts.push(Fact {
            title: opt_str(f, "title", Some(cap("fact.title")))?,
            reference: opt_str(f, "ref", Some(cap("fact.reference")))?,
            text: req_str(f, "text", Some(cap("fact.text")))?,
        });
    }
    let mut never = Vec::new();
    for v in items(obj, "never", cap("never"))? {
        match v.as_str() {
            Some(s) if never_entry(s) => never.push(s.to_string()),
            Some(_) => {}
            None => return bad("never"),
        }
    }
    Ok(Answer {
        style: opt_str(obj, "style", Some(cap("style")))?,
        person,
        playbooks,
        rules,
        facts,
        never,
    })
}

/// Validates a plugin's `playbooks()` result: items that are not well formed are
/// skipped, the list is cut to 50. A result that is not a list is empty.
pub(crate) fn validate_playbooks(raw: Value) -> Vec<PlaybookItem> {
    let Value::Array(list) = raw else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|v| v.as_object().and_then(|o| playbook_item(o).ok()))
        .take(cap("playbook_list"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn cap(name: &str) -> usize {
        CAPS.iter().find(|(n, _)| *n == name).unwrap().1
    }

    fn long_lines(chars: usize) -> String {
        let line = format!("{}\n", "x".repeat(49));
        line.repeat(chars / 50 + 2)
    }

    /// Every text limit in CAPS: over-long text is cut at a line end.
    #[test]
    fn caps_every_limit_from_table() {
        let ans = validate_answer(json!({
            "style": long_lines(cap("style") * 2),
            "person": {"writing": long_lines(cap("person.writing") * 2),
                       "about": long_lines(cap("person.about") * 2)},
            "playbooks": [{"slug": "a", "name": "A", "markdown": long_lines(cap("playbook.markdown") * 2)}],
            "rules": [{"text": long_lines(cap("rule.text") * 2)}],
            "facts": [{"text": long_lines(cap("fact.text") * 2)}],
        }))
        .unwrap();
        let ends_at_line = |s: &str, n: usize| {
            assert!(s.chars().count() <= n, "{} > {n}", s.chars().count());
            assert!(s.chars().count() > n - 50, "cut too early");
            assert!(s.ends_with('x'), "cut mid-line or kept newline");
            assert!(s.lines().all(|l| l.len() == 49), "partial line kept");
        };
        ends_at_line(ans.style.as_deref().unwrap(), cap("style"));
        let p = ans.person.unwrap();
        ends_at_line(p.writing.as_deref().unwrap(), cap("person.writing"));
        ends_at_line(p.about.as_deref().unwrap(), cap("person.about"));
        ends_at_line(&ans.playbooks[0].markdown, cap("playbook.markdown"));
        ends_at_line(&ans.rules[0].text, cap("rule.text"));
        ends_at_line(&ans.facts[0].text, cap("fact.text"));
    }

    #[test]
    fn text_without_a_line_end_is_cut_at_the_limit() {
        let ans = validate_answer(json!({"style": "y".repeat(cap("style") + 500)})).unwrap();
        assert_eq!(ans.style.unwrap().chars().count(), cap("style"));
    }

    #[test]
    fn cut_keeps_text_when_first_newline_is_at_zero() {
        let ans = validate_answer(json!({"style": format!("\n{}", "y".repeat(cap("style") + 10))}))
            .unwrap();
        let style = ans.style.unwrap();
        assert!(!style.is_empty());
        assert!(style.chars().count() <= cap("style"));
        let ans = validate_answer(json!({"style": "\nshort"})).unwrap();
        assert_eq!(ans.style.as_deref(), Some("\nshort"));
    }

    #[test]
    fn every_answer_string_is_capped() {
        let over = |name: &str| "z".repeat(cap(name) + 40);
        let ans = validate_answer(json!({
            "person": {"name": over("person.name"), "ref": over("person.reference")},
            "rules": [{"text": "r", "why": over("rule.why")}],
            "facts": [{"title": over("fact.title"), "ref": over("fact.reference"), "text": "f"}],
            "playbooks": [{"slug": over("playbook.slug"), "name": over("playbook.name"),
                "audience": over("playbook.audience"), "language": over("playbook.language"),
                "delivery": over("playbook.delivery"), "markdown": "m"}],
        }))
        .unwrap();
        let n = |s: &str| s.chars().count();
        let p = ans.person.unwrap();
        assert_eq!(n(&p.name.unwrap()), cap("person.name"));
        assert_eq!(n(&p.reference.unwrap()), cap("person.reference"));
        assert_eq!(n(&ans.rules[0].why.clone().unwrap()), cap("rule.why"));
        assert_eq!(n(&ans.facts[0].title.clone().unwrap()), cap("fact.title"));
        assert_eq!(
            n(&ans.facts[0].reference.clone().unwrap()),
            cap("fact.reference")
        );
        let i = &ans.playbooks[0].item;
        assert_eq!(n(&i.slug), cap("playbook.slug"));
        assert_eq!(n(&i.name), cap("playbook.name"));
        assert_eq!(n(&i.audience.clone().unwrap()), cap("playbook.audience"));
        assert_eq!(n(&i.language.clone().unwrap()), cap("playbook.language"));
        assert_eq!(n(&i.delivery.clone().unwrap()), cap("playbook.delivery"));
    }

    #[test]
    fn extra_items_are_dropped_at_each_count_limit() {
        let pb: Vec<Value> = (0..cap("playbooks") + 3)
            .map(|i| json!({"slug": format!("s{i}"), "name": "n", "markdown": "m"}))
            .collect();
        let rules: Vec<Value> = (0..cap("rules") + 3)
            .map(|_| json!({"text": "r"}))
            .collect();
        let facts: Vec<Value> = (0..cap("facts") + 3)
            .map(|_| json!({"text": "f"}))
            .collect();
        let never: Vec<Value> = (0..cap("never") + 3)
            .map(|i| json!(format!("p{i}")))
            .collect();
        let ans = validate_answer(json!({
            "playbooks": pb, "rules": rules, "facts": facts, "never": never
        }))
        .unwrap();
        assert_eq!(ans.playbooks.len(), cap("playbooks"));
        assert_eq!(ans.rules.len(), cap("rules"));
        assert_eq!(ans.facts.len(), cap("facts"));
        assert_eq!(ans.never.len(), cap("never"));
        assert_eq!(ans.playbooks[0].item.slug, "s0");
    }

    #[test]
    fn unknown_fields_are_dropped() {
        let ans = validate_answer(json!({
            "style": "s", "extra": 1,
            "person": {"writing": "w", "mystery": true},
            "rules": [{"text": "r", "color": "red"}]
        }))
        .unwrap();
        assert_eq!(ans.style.as_deref(), Some("s"));
        assert_eq!(ans.rules[0].text, "r");
    }

    #[test]
    fn empty_object_is_an_empty_answer() {
        assert_eq!(validate_answer(json!({})).unwrap(), Answer::default());
    }

    #[test]
    fn never_keeps_phrases_up_to_the_limit_and_named_checks() {
        let ok = "k".repeat(cap("never.phrase"));
        let too_long = "k".repeat(cap("never.phrase") + 1);
        let ans = validate_answer(json!({"never": [
            "Kindly", ok.clone(), too_long, "",
            "em-dash", "greeting", "sign-off", "exclamation",
            "em-dash:mail", "greeting:teams", "sign-off:mail", "exclamation:teams"
        ]}))
        .unwrap();
        assert_eq!(ans.never.len(), 10);
        assert!(ans.never.contains(&ok));
        assert!(ans.never.contains(&"greeting:teams".to_string()));
        assert!(!ans.never.iter().any(|s| s.is_empty()));
    }

    #[test]
    fn validate_accepts_named_checks_from_the_table() {
        use crate::workspace::voice::cleanup::NAMED_CHECKS;
        let entries: Vec<String> = NAMED_CHECKS
            .iter()
            .flat_map(|(n, _)| [n.to_string(), format!("{n}:mail"), format!("{n}:teams")])
            .collect();
        let ans = validate_answer(json!({ "never": entries })).unwrap();
        assert_eq!(ans.never.len(), NAMED_CHECKS.len() * 3);
    }

    #[test]
    fn malformed_input_is_invalid() {
        for bad in [
            json!("text"),
            json!([1]),
            json!(null),
            json!({"style": 3}),
            json!({"person": "x"}),
            json!({"playbooks": {"a": 1}}),
            json!({"playbooks": [{"slug": "a"}]}),
            json!({"rules": [{"why": "no text"}]}),
            json!({"rules": ["bare"]}),
            json!({"facts": [5]}),
            json!({"never": [7]}),
            json!({"never": "em-dash"}),
        ] {
            assert!(validate_answer(bad.clone()).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn playbooks_list_is_capped_and_skips_bad_items() {
        let mut items: Vec<Value> = (0..cap("playbook_list") + 10)
            .map(|i| {
                json!({"slug": format!("s{i}"), "name": "N", "audience": "a",
                "language": "en", "delivery": "single", "confidenceThreshold": 0.9, "x": 1})
            })
            .collect();
        items.insert(0, json!({"name": "no slug"}));
        items.insert(1, json!("junk"));
        let out = validate_playbooks(Value::Array(items));
        assert_eq!(out.len(), cap("playbook_list"));
        assert_eq!(out[0].slug, "s0");
        assert_eq!(out[0].confidence_threshold, Some(0.9));
        assert_eq!(out[0].delivery.as_deref(), Some("single"));
    }

    #[test]
    fn playbooks_list_of_a_non_array_is_empty() {
        assert!(validate_playbooks(json!({"a": 1})).is_empty());
        assert!(validate_playbooks(json!(null)).is_empty());
    }

    #[test]
    fn playbook_threshold_outside_zero_to_one_is_dropped_item() {
        let out = validate_playbooks(json!([
            {"slug": "a", "name": "A", "confidenceThreshold": 1.5},
            {"slug": "b", "name": "B", "confidenceThreshold": "high"},
            {"slug": "c", "name": "C"}
        ]));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].slug, "c");
        assert_eq!(out[0].confidence_threshold, None);
    }
}
