//! The check library (spec `2026-12-21-flow-blocks-relevance` item 6): generic checks an outcome
//! workflow configures itself, inline or through a saved `check_set` record. The pattern,
//! required-field and personal-data kinds run here in Rust at no AI cost; custom checks are
//! judged together in one cheapest-model call by `checks::run_checks`. [`resolve`] is the one
//! resolver for the plugin checks and the library checks, with sets expanded at run time.
use super::checks::{CheckResult, MailText};
use super::patterns::Matcher;
use super::rules::{invalid_at, Automation, CheckRef};
use crate::workspace::models::{Record, Result};
use crate::workspace::plugin_data::CheckResultKind;
use crate::workspace::repository::Repository;
use crate::workspace::Core;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::LazyLock;

/// The fixed plugin namespace every library result carries, so `CheckResult::from_record` keeps
/// it and a plugin's check of the same id is never mistaken for it.
pub const NAMESPACE: &str = "library";
/// The record kind of a saved set of library checks.
pub const KIND_CHECK_SET: &str = "check_set";
const PERSONAL: &str = "personal";
/// Longest text a check's name, label, set id or id may hold, in characters.
const NAME_MAX: usize = 80;
/// Longest custom instruction, in characters.
pub const INSTRUCTION_MAX: usize = 500;
/// Characters of a found field value kept on the result.
const VALUE_MAX: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryKind {
    Pattern,
    Field,
    Pii,
    Custom,
}

/// The personal data a `pii` check looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PiiKind {
    Email,
    Phone,
    Card,
    Iban,
}

impl PiiKind {
    fn word(self) -> &'static str {
        match self {
            PiiKind::Email => "email",
            PiiKind::Phone => "phone",
            PiiKind::Card => "card",
            PiiKind::Iban => "iban",
        }
    }
}

/// One configured library check: `pattern` (a regex on the `field` subject or body, passing when
/// found, or when not found with `absent`), `field` (a line starting with `label` and a colon),
/// `pii` (fails when one of the picked kinds is found) or `custom` (`instruction` in plain words).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryCheck {
    pub id: String,
    pub name: String,
    pub kind: LibraryKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub absent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pii: Vec<PiiKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction: Option<String>,
}

/// One entry of `automation.libraryChecks`: a saved set by id, or a check inline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum LibraryEntry {
    Set { set: String },
    Check(LibraryCheck),
}

/// A `check_set` record: a named list of configured library checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckSet {
    pub name: String,
    pub checks: Vec<LibraryCheck>,
}

/// The flow's checks as a run reads them: its plugin checks, its library checks with every set
/// expanded in place, and the set ids that did not resolve (each holds an automatic send).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolved {
    pub plugin: Vec<CheckRef>,
    pub library: Vec<LibraryCheck>,
    pub unresolved_sets: Vec<String>,
}

/// The saved set `id`; `None` when there is none, or the record is not a set's shape.
pub fn read_check_set(r: &Repository, id: &str) -> Result<Option<CheckSet>> {
    match r.record(KIND_CHECK_SET, id, None, Some(PERSONAL)) {
        Ok(rec) => Ok(serde_json::from_value(rec.data).ok()),
        Err(e) if e.code == "not_found" => Ok(None),
        Err(e) => Err(e),
    }
}

/// The one resolver: `outcome_hold`, `run_checks`, the save and Describe all read the flow's
/// checks here.
pub fn resolve(r: &Repository, a: &Automation) -> Result<Resolved> {
    resolve_with(r, a, None)
}

/// [`resolve`], reading the set `changed.0` as `changed.1` (a set update not yet stored).
fn resolve_with(
    r: &Repository,
    a: &Automation,
    changed: Option<(&str, &CheckSet)>,
) -> Result<Resolved> {
    let mut out = Resolved {
        plugin: a.checks.clone(),
        ..Resolved::default()
    };
    for entry in &a.library_checks {
        match entry {
            LibraryEntry::Check(c) => out.library.push(c.clone()),
            LibraryEntry::Set { set } => match changed {
                Some((id, s)) if id == set => out.library.extend(s.checks.iter().cloned()),
                _ => match read_check_set(r, set)? {
                    Some(s) => out.library.extend(s.checks),
                    None => out.unresolved_sets.push(set.clone()),
                },
            },
        }
    }
    Ok(out)
}

/// The first check id `resolved` holds twice, across the plugin and the library checks.
fn repeated_id(resolved: &Resolved) -> Option<&str> {
    let mut seen: HashSet<&str> = resolved.plugin.iter().map(|c| c.id.as_str()).collect();
    resolved
        .library
        .iter()
        .map(|c| c.id.as_str())
        .find(|id| !seen.insert(id))
}

pub fn resolve_checks(core: &Core, a: &Automation) -> Result<Resolved> {
    resolve(&*core.repo()?, a)
}

/// The save's checks that need the store: every set id resolves, and check ids stay unique
/// across the plugin checks and the expanded library checks.
pub fn validate_saved(r: &Repository, a: &Automation) -> Result<()> {
    let resolved = resolve(r, a)?;
    if let Some(set) = resolved.unresolved_sets.first() {
        let i = a
            .library_checks
            .iter()
            .position(|e| matches!(e, LibraryEntry::Set { set: s } if s == set))
            .unwrap_or(0);
        return Err(invalid_at(
            &format!("libraryChecks[{i}].set"),
            format!("The check set \"{set}\" no longer exists."),
        ));
    }
    if let Some(id) = repeated_id(&resolved) {
        return Err(invalid_at(
            "libraryChecks",
            format!("Two checks are called \"{id}\": give each its own id."),
        ));
    }
    Ok(())
}

/// The most checks one saved set holds.
const SET_CHECKS_MAX: usize = 20;
/// The most saved sets a workspace keeps.
const SETS_MAX: usize = 50;

/// The workflows (id, name) whose `libraryChecks` reference the saved set `set_id`.
pub fn set_users(r: &Repository, set_id: &str) -> Result<Vec<(String, String)>> {
    Ok(users_of(r, set_id)?
        .into_iter()
        .map(|a| (a.id, a.name))
        .collect())
}

/// The workflows whose `libraryChecks` reference the saved set `set_id`.
fn users_of(r: &Repository, set_id: &str) -> Result<Vec<Automation>> {
    let mut users = Vec::new();
    for rec in r.local_records(PERSONAL, "automation")? {
        let Ok(mut a) = serde_json::from_value::<Automation>(rec.data.clone()) else {
            continue;
        };
        if a.library_checks
            .iter()
            .any(|e| matches!(e, LibraryEntry::Set { set } if set == set_id))
        {
            a.id = rec.id;
            users.push(a);
        }
    }
    Ok(users)
}

/// Saves a set (`data` is `{name, checks}`). With `id`, updates that set (it must exist); without,
/// creates one under `new_id`, or, with `reuse_by_name` (a template's first or later use), finds
/// the set of the same name and leaves it as it is. Returns the record and whether it was created.
pub fn save_set(
    r: &mut Repository,
    id: Option<&str>,
    data: &serde_json::Value,
    reuse_by_name: bool,
    new_id: &str,
) -> Result<(Record, bool)> {
    let mut set: CheckSet = serde_json::from_value(data.clone())
        .map_err(|_| invalid_at("checks", "Enter a name and the checks of this set."))?;
    set.name = set.name.trim().to_string();
    if set.name.is_empty() || set.name.chars().count() > NAME_MAX || set.name.contains('\0') {
        return Err(invalid_at(
            "name",
            format!("Give the set a name (up to {NAME_MAX} characters)."),
        ));
    }
    if set.checks.len() > SET_CHECKS_MAX {
        return Err(invalid_at(
            "checks",
            format!("A set holds up to {SET_CHECKS_MAX} checks."),
        ));
    }
    let mut seen = HashSet::new();
    for (i, c) in set.checks.iter().enumerate() {
        validate_check(i, c).map_err(|mut e| {
            e.field = e.field.map(|f| f.replacen("libraryChecks", "checks", 1));
            e
        })?;
        if !seen.insert(c.id.as_str()) {
            return Err(invalid_at(
                &format!("checks[{i}].id"),
                format!("Two checks are called \"{}\": give each its own id.", c.id),
            ));
        }
    }
    let existing = r.local_records(PERSONAL, KIND_CHECK_SET)?;
    if id.is_none() && reuse_by_name {
        let found = existing.iter().find(|rec| {
            rec.data["name"]
                .as_str()
                .is_some_and(|n| n.trim() == set.name)
        });
        if let Some(rec) = found {
            return Ok((rec.clone(), false));
        }
    }
    let (record_id, created) = match id {
        Some(id) => {
            if !existing.iter().any(|rec| rec.id == id) {
                return Err(invalid_at("id", "This check set no longer exists."));
            }
            // The changed set must still fit every workflow that uses it.
            for a in users_of(r, id)? {
                if let Some(dup) = repeated_id(&resolve_with(r, &a, Some((id, &set)))?) {
                    return Err(invalid_at(
                        "checks",
                        format!(
                            "\"{}\" already has a check called \"{dup}\": give this one its own id.",
                            a.name
                        ),
                    ));
                }
            }
            (id.to_string(), false)
        }
        None => {
            if existing.len() >= SETS_MAX {
                return Err(invalid_at(
                    "name",
                    format!("You can keep up to {SETS_MAX} check sets. Delete one first."),
                ));
            }
            (new_id.to_string(), true)
        }
    };
    let record = Record {
        id: record_id,
        kind: KIND_CHECK_SET.into(),
        connection_id: None,
        workspace_id: Some(PERSONAL.into()),
        source: "local".into(),
        revision: crate::workspace::models::id(),
        updated_at: crate::workspace::models::now(),
        data: serde_json::to_value(&set).map_err(|_| invalid_at("checks", "Invalid set."))?,
    };
    r.put_record(&record)?;
    Ok((record, created))
}

/// Deletes a set no workflow uses; one in use is refused, naming the workflows.
pub fn delete_set(r: &mut Repository, id: &str) -> Result<()> {
    let users = set_users(r, id)?;
    if !users.is_empty() {
        let names: Vec<String> = users.into_iter().map(|(_, n)| format!("\"{n}\"")).collect();
        return Err(invalid_at(
            "id",
            format!(
                "This set is used by {}. Remove it there first.",
                names.join(", ")
            ),
        ));
    }
    r.delete_local(KIND_CHECK_SET, id, PERSONAL)
}

/// The pure rules of one inline check at `libraryChecks[i]` (`rules::validate`).
pub fn validate_check(i: usize, c: &LibraryCheck) -> Result<()> {
    let at = |key: &str| format!("libraryChecks[{i}].{key}");
    let short = |s: &str| {
        let t = s.trim();
        !t.is_empty() && t.chars().count() <= NAME_MAX && !t.contains('\0')
    };
    if !short(&c.id) {
        return Err(invalid_at(&at("id"), "Give the check an id."));
    }
    if !short(&c.name) {
        return Err(invalid_at(
            &at("name"),
            format!("Give the check a name (up to {NAME_MAX} characters)."),
        ));
    }
    match c.kind {
        LibraryKind::Pattern => {
            if !matches!(c.field.as_deref(), Some("subject" | "body")) {
                return Err(invalid_at(&at("field"), "Choose the subject or the body."));
            }
            let pattern = c.pattern.as_deref().unwrap_or("");
            if pattern.trim().is_empty()
                || pattern.chars().count() > super::patterns::MAX_PATTERN_CHARS
            {
                return Err(invalid_at(&at("pattern"), "Enter a pattern."));
            }
            Matcher::compile(pattern).map_err(|e| invalid_at(&at("pattern"), e.message))?;
        }
        LibraryKind::Field => {
            if !c.label.as_deref().is_some_and(short) {
                return Err(invalid_at(
                    &at("label"),
                    "Enter the label the line starts with, for example Cost center.",
                ));
            }
        }
        LibraryKind::Pii => {
            if c.pii.is_empty() {
                return Err(invalid_at(
                    &at("pii"),
                    "Choose at least one kind of personal data.",
                ));
            }
        }
        LibraryKind::Custom => {
            let text = c.instruction.as_deref().unwrap_or("").trim();
            if text.is_empty() || text.chars().count() > INSTRUCTION_MAX || text.contains('\0') {
                return Err(invalid_at(
                    &at("instruction"),
                    format!(
                        "Describe the check in plain words (up to {INSTRUCTION_MAX} characters)."
                    ),
                ));
            }
        }
    }
    Ok(())
}

/// The hash a custom check's result is kept under: a later run reuses the result only while
/// the instruction is the same.
pub fn instruction_hash(instruction: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(instruction.trim().as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn result(
    c: &LibraryCheck,
    kind: CheckResultKind,
    value: Option<String>,
    note: String,
) -> CheckResult {
    CheckResult {
        plugin: NAMESPACE.into(),
        id: c.id.clone(),
        label: c.name.clone(),
        value,
        result: kind,
        note,
        reused: false,
        instruction_hash: None,
    }
}

/// A custom check's result from the judge's verdict (`relevant` = it holds).
pub fn custom_result(c: &LibraryCheck, holds: bool, reason: &str) -> CheckResult {
    let kind = if holds {
        CheckResultKind::Yes
    } else {
        CheckResultKind::No
    };
    CheckResult {
        instruction_hash: Some(instruction_hash(c.instruction.as_deref().unwrap_or(""))),
        ..result(c, kind, None, reason.to_string())
    }
}

/// A custom check that could not be judged.
pub fn custom_error(c: &LibraryCheck) -> CheckResult {
    result(
        c,
        CheckResultKind::Error,
        None,
        "the custom check could not be judged".into(),
    )
}

/// Runs one of the three Rust kinds on the trigger mail. A custom check is not judged here: it
/// comes back as an error.
pub fn run_free(c: &LibraryCheck, mail: &MailText) -> CheckResult {
    match c.kind {
        LibraryKind::Pattern => {
            let text = match c.field.as_deref() {
                Some("subject") => &mail.subject,
                _ => &mail.body,
            };
            let Some(m) = Matcher::cached(c.pattern.as_deref().unwrap_or("")) else {
                return result(
                    c,
                    CheckResultKind::Error,
                    None,
                    "the pattern is not valid".into(),
                );
            };
            let found = m.is_match(text);
            let note = if found {
                "The pattern was found"
            } else {
                "The pattern was not found"
            };
            let kind = if found != c.absent {
                CheckResultKind::Yes
            } else {
                CheckResultKind::No
            };
            result(c, kind, None, note.into())
        }
        LibraryKind::Field => {
            let label = c.label.as_deref().unwrap_or("").trim();
            let found = std::iter::once(mail.subject.as_str())
                .chain(mail.body.lines())
                .find_map(|line| field_value(line, label));
            match found {
                Some(v) => result(
                    c,
                    CheckResultKind::Yes,
                    Some(v),
                    format!("\"{label}\" was found"),
                ),
                None => result(
                    c,
                    CheckResultKind::No,
                    None,
                    format!("\"{label}\" was not found"),
                ),
            }
        }
        LibraryKind::Pii => {
            let text = format!("{}\n{}", mail.subject, mail.body);
            let found: Vec<&str> = c
                .pii
                .iter()
                .filter(|k| has_pii(**k, &text))
                .map(|k| k.word())
                .collect();
            if found.is_empty() {
                result(
                    c,
                    CheckResultKind::Yes,
                    None,
                    "No personal data was found".into(),
                )
            } else {
                result(
                    c,
                    CheckResultKind::No,
                    None,
                    format!("Personal data was found: {}", found.join(", ")),
                )
            }
        }
        LibraryKind::Custom => custom_error(c),
    }
}

/// The value of `line` when it starts with `label` (case-insensitive), then a colon and a value.
fn field_value(line: &str, label: &str) -> Option<String> {
    if label.is_empty() {
        return None;
    }
    let line = line.trim_start();
    let mut rest = line.char_indices();
    let mut end = 0;
    for l in label.chars() {
        let (i, c) = rest.next()?;
        if !c.to_lowercase().eq(l.to_lowercase()) {
            return None;
        }
        end = i + c.len_utf8();
    }
    let value = line[end..].trim_start().strip_prefix(':')?.trim();
    (!value.is_empty()).then(|| value.chars().take(VALUE_MAX).collect())
}

static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}\b").expect("email pattern")
});
static PHONE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\+?\(?\d[\d ()./-]{6,20}\d").expect("phone pattern"));
static CARD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b\d(?:[ -]?\d){12,18}\b").expect("card pattern"));
/// ASCII only, spaces only between groups of four, so a following word is never part of it.
static IBAN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i-u)\b[a-z]{2}[0-9]{2}(?: ?[a-z0-9]{4}){2,7}(?: ?[a-z0-9]{1,3})?\b")
        .expect("iban pattern")
});

/// Whether the IBAN-like `found`, or a shorter span of it ending at a space, is an IBAN: a
/// word after a complete IBAN ("with", "the") is taken by the pattern as one more group.
/// `iban_valid` refuses a span under 15 characters.
fn has_iban(found: &str) -> bool {
    let mut span = found;
    loop {
        if iban_valid(span) {
            return true;
        }
        match span.rsplit_once(' ') {
            Some((head, _)) => span = head,
            None => return false,
        }
    }
}

fn has_pii(kind: PiiKind, text: &str) -> bool {
    match kind {
        PiiKind::Email => EMAIL.is_match(text),
        PiiKind::Phone => PHONE.find_iter(text).any(|m| is_phone(m.as_str())),
        PiiKind::Card => CARD.find_iter(text).any(|m| luhn(&digits(m.as_str()))),
        PiiKind::Iban => IBAN.find_iter(text).any(|m| has_iban(m.as_str())),
    }
}

fn digits(s: &str) -> Vec<u32> {
    s.chars().filter_map(|c| c.to_digit(10)).collect()
}

/// 9 to 15 digits, written as a phone number is: with a leading `+`, or in groups. A date
/// (`2026-12-21`) or an amount (`1,500.00`) never qualifies.
fn is_phone(s: &str) -> bool {
    let n = digits(s).len();
    if !(9..=15).contains(&n) {
        return false;
    }
    s.starts_with('+') || s.starts_with('(') || s.contains(' ') || s.matches('-').count() >= 2
}

fn luhn(d: &[u32]) -> bool {
    if !(13..=19).contains(&d.len()) {
        return false;
    }
    let sum: u32 = d
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &x)| {
            if i % 2 == 1 {
                let y = x * 2;
                if y > 9 {
                    y - 9
                } else {
                    y
                }
            } else {
                x
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// An IBAN's ISO 13616 check: 15 to 34 characters whose mod-97 value is 1.
fn iban_valid(s: &str) -> bool {
    if !s.is_ascii() {
        return false;
    }
    let s: String = s
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    if !(15..=34).contains(&s.len()) {
        return false;
    }
    let (head, tail) = s.split_at(4);
    let mut rem: u32 = 0;
    for c in tail.chars().chain(head.chars()) {
        let v = match c {
            '0'..='9' => c as u32 - '0' as u32,
            'A'..='Z' => c as u32 - 'A' as u32 + 10,
            _ => return false,
        };
        rem = if v >= 10 {
            (rem * 100 + v) % 97
        } else {
            (rem * 10 + v) % 97
        };
    }
    rem == 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::models::Record;
    use serde_json::{json, Value};

    fn mail(subject: &str, body: &str) -> MailText {
        MailText {
            subject: subject.into(),
            body: body.into(),
        }
    }

    fn check(v: Value) -> LibraryCheck {
        serde_json::from_value(v).unwrap()
    }

    fn pattern(field: &str, p: &str, absent: bool) -> LibraryCheck {
        check(
            json!({"id": "p", "name": "Invoice number", "kind": "pattern",
            "field": field, "pattern": p, "absent": absent}),
        )
    }

    #[test]
    fn pattern_present_absent_uses_patterns_matcher() {
        let m = mail("Invoice INV-42", "Please pay.");
        // Case-insensitive, like every other pattern (patterns::Matcher).
        let present = run_free(&pattern("subject", r"inv-\d+", false), &m);
        assert_eq!(present.result, CheckResultKind::Yes);
        assert_eq!(present.plugin, NAMESPACE);
        assert_eq!(present.label, "Invoice number");
        let body = run_free(&pattern("body", r"inv-\d+", false), &m);
        assert_eq!(body.result, CheckResultKind::No, "{}", body.note);
        // "absent": the check passes only when the pattern is not there.
        let absent = run_free(&pattern("subject", r"inv-\d+", true), &m);
        assert_eq!(absent.result, CheckResultKind::No);
        let absent_ok = run_free(&pattern("body", "urgent", true), &m);
        assert_eq!(absent_ok.result, CheckResultKind::Yes);
        // A pattern that does not compile is an error, never a pass.
        let bad = run_free(&pattern("body", "(", false), &m);
        assert_eq!(bad.result, CheckResultKind::Error);
    }

    #[test]
    fn required_field_found_by_label() {
        let c = check(json!({"id": "cc", "name": "Cost center", "kind": "field",
            "label": "Cost center"}));
        let found = run_free(&c, &mail("Budget", "Hello,\n  cost CENTER : 4711 \nThanks"));
        assert_eq!(found.result, CheckResultKind::Yes);
        assert_eq!(found.value.as_deref(), Some("4711"));
        // The label must start the line and be followed by a colon and a value.
        for body in [
            "No cost center here",
            "Cost center:",
            "My cost center: 4711",
            "Cost centers: 1",
        ] {
            let missing = run_free(&c, &mail("Budget", body));
            assert_eq!(missing.result, CheckResultKind::No, "{body}");
            assert_eq!(missing.value, None);
        }
    }

    #[test]
    fn pii_email_phone_card_luhn_iban_fails_when_found() {
        let pii = |kinds: &[&str]| {
            check(json!({"id": "pii", "name": "No personal data", "kind": "pii", "pii": kinds}))
        };
        let cases = [
            ("email", "Write to ann.lee@example.org please."),
            ("phone", "Call me at +49 151 2345 6789."),
            ("card", "Card 4111 1111 1111 1111 exp 12/29"),
            ("iban", "IBAN DE89 3704 0044 0532 0130 00"),
        ];
        for (kind, text) in cases {
            let r = run_free(&pii(&[kind]), &mail("Hi", text));
            assert_eq!(r.result, CheckResultKind::No, "{kind}: {text}");
            assert!(r.note.contains(kind), "{}", r.note);
            assert_eq!(r.value, None, "the personal data itself is never stored");
        }
        // Only the kinds the user picked count.
        let r = run_free(&pii(&["email"]), &mail("Hi", cases[2].1));
        assert_eq!(r.result, CheckResultKind::Yes);
        // A 16-digit number that fails Luhn is not a card; a bad IBAN checksum is not an IBAN.
        let clean = "Order 4111 1111 1111 1112, ref DE00 3704 0044 0532 0130 00, total 500.";
        let r = run_free(&pii(&["card", "iban", "email"]), &mail("Hi", clean));
        assert_eq!(r.result, CheckResultKind::Yes, "{}", r.note);
        // Dates and amounts are not phone numbers.
        let r = run_free(
            &pii(&["phone"]),
            &mail("Hi", "On 2026-12-21 we spend 1,500.00."),
        );
        assert_eq!(r.result, CheckResultKind::Yes, "{}", r.note);
    }

    #[test]
    fn iban_followed_by_words_is_found() {
        let c =
            check(json!({"id": "pii", "name": "No personal data", "kind": "pii", "pii": ["iban"]}));
        for text in [
            "Please pay to DE89 3704 0044 0532 0130 00 for the transfer.",
            "IBAN: BE68 5390 0754 7034 the rest is mine",
            "DE89370400440532013000 thanks",
            "BE68 5390 0754 7034 with thanks",
            "BE68 5390 0754 7034 to you",
            "BE68 5390 0754 7034 thanks a lot",
            "BE68 5390 0754 7034 from this sent",
        ] {
            let r = run_free(&c, &mail("Hi", text));
            assert_eq!(r.result, CheckResultKind::No, "{text}: {}", r.note);
        }
    }

    #[test]
    fn non_ascii_iban_like_text_does_not_panic() {
        let c =
            check(json!({"id": "pii", "name": "No personal data", "kind": "pii", "pii": ["iban"]}));
        // An Arabic-Indic digit inside the first four characters, and the Kelvin sign.
        for text in [
            "DE1\u{0663}4567890123456789",
            "\u{212A}E89 3704 0044 0532 0130 00",
        ] {
            let r = run_free(&c, &mail("Hi", text));
            assert_eq!(r.result, CheckResultKind::Yes, "{text}");
        }
        assert!(!iban_valid("DE1\u{0663}4567890123456789"));
    }

    #[test]
    fn updating_a_set_refuses_an_id_a_user_already_has() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("w.db")).unwrap();
        r.put_record(&set_record("set-1", finance_set())).unwrap();
        r.put_record(&automation_record(
            "a1",
            "Invoices",
            json!([{"id": "polite", "name": "Polite", "kind": "custom", "instruction": "x"},
                {"set": "set-1"}]),
        ))
        .unwrap();
        let mut clash = finance_set();
        clash["checks"].as_array_mut().unwrap().push(
            json!({"id": "polite", "name": "Polite too", "kind": "custom", "instruction": "y"}),
        );
        let err = save_set(&mut r, Some("set-1"), &clash, false, "op-1").unwrap_err();
        assert!(err.message.contains("Invoices"), "{}", err.message);
        assert!(err.message.contains("polite"), "{}", err.message);
        assert_eq!(
            read_check_set(&r, "set-1").unwrap().unwrap().checks.len(),
            1
        );
        // A change that clashes with no user goes through.
        let mut fine = finance_set();
        fine["name"] = json!("Finance 2");
        save_set(&mut r, Some("set-1"), &fine, false, "op-2").unwrap();
    }

    fn set_record(id: &str, data: Value) -> Record {
        Record {
            id: id.into(),
            kind: KIND_CHECK_SET.into(),
            connection_id: None,
            workspace_id: Some(PERSONAL.into()),
            source: "local".into(),
            revision: "v1".into(),
            updated_at: 1,
            data,
        }
    }

    #[test]
    fn check_set_record_reads_and_expands() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("w.db")).unwrap();
        let set = json!({"name": "Finance basics", "checks": [
            {"id": "cc", "name": "Cost center", "kind": "field", "label": "Cost center"},
            {"id": "pii", "name": "No personal data", "kind": "pii", "pii": ["iban"]},
        ]});
        r.put_record(&set_record("set-1", set.clone())).unwrap();
        let read = read_check_set(&r, "set-1").unwrap().expect("the set reads");
        assert_eq!(read.name, "Finance basics");
        assert_eq!(read.checks.len(), 2);
        // The record serializes back to the same shape.
        assert_eq!(serde_json::to_value(&read).unwrap(), set);
        assert!(read_check_set(&r, "gone").unwrap().is_none());

        let a: Automation = serde_json::from_value(json!({
            "checks": [{"plugin": "projects", "id": "exists"}],
            "libraryChecks": [
                {"id": "own", "name": "Says please", "kind": "custom", "instruction": "Is it polite?"},
                {"set": "set-1"},
                {"set": "gone"},
            ]
        }))
        .unwrap();
        let resolved = resolve(&r, &a).unwrap();
        assert_eq!(resolved.plugin, a.checks);
        let ids: Vec<&str> = resolved.library.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, vec!["own", "cc", "pii"]);
        assert_eq!(resolved.unresolved_sets, vec!["gone".to_string()]);
    }

    #[test]
    fn save_refuses_unknown_set_id() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("w.db")).unwrap();
        r.put_record(&set_record(
            "set-1",
            json!({"name": "Finance", "checks": [
                {"id": "cc", "name": "Cost center", "kind": "field", "label": "Cost center"}]}),
        ))
        .unwrap();
        let flow = |entries: Value| -> Automation {
            serde_json::from_value(json!({"libraryChecks": entries})).unwrap()
        };
        validate_saved(&r, &flow(json!([{"set": "set-1"}]))).unwrap();
        let err =
            validate_saved(&r, &flow(json!([{"set": "set-1"}, {"set": "gone"}]))).unwrap_err();
        assert_eq!(err.field.as_deref(), Some("libraryChecks[1].set"));
        // A set's check may not reuse an inline check's id.
        let twice = flow(json!([
            {"id": "cc", "name": "Mine", "kind": "custom", "instruction": "x"},
            {"set": "set-1"}]));
        assert_eq!(
            validate_saved(&r, &twice).unwrap_err().field.as_deref(),
            Some("libraryChecks")
        );
    }

    fn automation_record(id: &str, name: &str, entries: Value) -> Record {
        Record {
            id: id.into(),
            kind: "automation".into(),
            connection_id: None,
            workspace_id: Some(PERSONAL.into()),
            source: "local".into(),
            revision: "v1".into(),
            updated_at: 1,
            data: json!({"id": id, "name": name, "libraryChecks": entries}),
        }
    }

    fn finance_set() -> Value {
        json!({"name": "Finance", "checks": [
            {"id": "cc", "name": "Cost center", "kind": "field", "label": "Cost center"}]})
    }

    #[test]
    fn save_set_refuses_unknown_set_id_and_bad_checks() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("w.db")).unwrap();
        // Updating a set id that does not exist is refused, naming the field.
        let err = save_set(&mut r, Some("gone"), &finance_set(), false, "op-1").unwrap_err();
        assert_eq!(err.field.as_deref(), Some("id"));
        // A set needs a name and valid checks.
        let nameless = json!({"name": " ", "checks": []});
        let err = save_set(&mut r, None, &nameless, false, "op-1").unwrap_err();
        assert_eq!(err.field.as_deref(), Some("name"));
        let bad = json!({"name": "Bad", "checks": [{"id": "x", "name": "X", "kind": "custom"}]});
        let err = save_set(&mut r, None, &bad, false, "op-1").unwrap_err();
        assert_eq!(err.field.as_deref(), Some("checks[0].instruction"));
        // A new set is stored and reads back; an update keeps the id.
        let (rec, created) = save_set(&mut r, None, &finance_set(), false, "op-1").unwrap();
        assert!(created);
        assert_eq!(rec.id, "op-1");
        let mut renamed = finance_set();
        renamed["name"] = json!("Finance 2");
        let (rec, created) = save_set(&mut r, Some("op-1"), &renamed, false, "op-2").unwrap();
        assert!(!created);
        assert_eq!(
            read_check_set(&r, &rec.id).unwrap().unwrap().name,
            "Finance 2"
        );
    }

    #[test]
    fn set_users_lists_referencing_workflows() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("w.db")).unwrap();
        r.put_record(&set_record("set-1", finance_set())).unwrap();
        r.put_record(&automation_record(
            "a1",
            "Invoices",
            json!([{"set": "set-1"}]),
        ))
        .unwrap();
        r.put_record(&automation_record("a2", "Other", json!([{"set": "set-2"}])))
            .unwrap();
        r.put_record(&automation_record("a3", "Plain", json!([])))
            .unwrap();
        let users = set_users(&r, "set-1").unwrap();
        assert_eq!(users, vec![("a1".to_string(), "Invoices".to_string())]);
        assert!(set_users(&r, "set-9").unwrap().is_empty());
    }

    #[test]
    fn delete_set_in_use_refused() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("w.db")).unwrap();
        r.put_record(&set_record("set-1", finance_set())).unwrap();
        r.put_record(&automation_record(
            "a1",
            "Invoices",
            json!([{"set": "set-1"}]),
        ))
        .unwrap();
        let err = delete_set(&mut r, "set-1").unwrap_err();
        assert_eq!(err.field.as_deref(), Some("id"));
        assert!(err.message.contains("Invoices"), "{}", err.message);
        assert!(read_check_set(&r, "set-1").unwrap().is_some());
        // Unused, it goes.
        r.put_record(&automation_record("a1", "Invoices", json!([])))
            .unwrap();
        delete_set(&mut r, "set-1").unwrap();
        assert!(read_check_set(&r, "set-1").unwrap().is_none());
    }

    #[test]
    fn template_creates_named_set_on_first_use_or_reuses_existing() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Repository::open(&dir.path().join("w.db")).unwrap();
        let (first, created) = save_set(&mut r, None, &finance_set(), true, "op-1").unwrap();
        assert!(created);
        // A second use of the template finds the set by its name, without a second record.
        let (again, created) = save_set(&mut r, None, &finance_set(), true, "op-2").unwrap();
        assert!(!created);
        assert_eq!(again.id, first.id);
        assert_eq!(r.local_records(PERSONAL, KIND_CHECK_SET).unwrap().len(), 1);
        // Without reuse, the same name is a second set.
        let (other, created) = save_set(&mut r, None, &finance_set(), false, "op-3").unwrap();
        assert!(created);
        assert_ne!(other.id, first.id);
    }

    /// Regenerate with `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures`.
    #[test]
    fn contract_fixtures_match_the_check_set_shape() {
        let set = json!({"name": "Finance basics", "checks": [
            {"id": "inv", "name": "Invoice number", "kind": "pattern", "field": "subject",
                "pattern": "INV-\\d+"},
            {"id": "no-urgent", "name": "Not urgent", "kind": "pattern", "field": "body",
                "pattern": "urgent", "absent": true},
            {"id": "cc", "name": "Cost center", "kind": "field", "label": "Cost center"},
            {"id": "pii", "name": "No personal data", "kind": "pii",
                "pii": ["email", "phone", "card", "iban"]},
            {"id": "polite", "name": "Polite", "kind": "custom",
                "instruction": "Is the request polite?"},
        ]});
        let read: CheckSet = serde_json::from_value(set.clone()).unwrap();
        for (i, c) in read.checks.iter().enumerate() {
            validate_check(i, c).unwrap();
        }
        let a: Automation = serde_json::from_value(json!({
            "libraryChecks": [{"set": "set-finance"},
                {"id": "own", "name": "Says please", "kind": "custom", "instruction": "Does it say please?"}],
        }))
        .unwrap();
        crate::plugins::testkit::contract_fixture(
            "check-set.json",
            &json!({
                "checkSet": {"id": "set-finance", "kind": KIND_CHECK_SET,
                    "data": serde_json::to_value(&read).unwrap()},
                "libraryChecks": serde_json::to_value(&a).unwrap()["libraryChecks"],
            }),
        );
    }
}
