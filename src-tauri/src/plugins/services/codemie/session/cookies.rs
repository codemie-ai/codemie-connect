//! The cookies of a sign-in, and how an answer of the server renews them.
//!
//! A proxy cuts a session that is too long for one cookie into `<name>_0`, `<name>_1` and so on.
//! These and `<name>` itself are one family: only together they are the session, and the next one can
//! be in more of them or in fewer. So an answer that sets any of a family replaces all of it. A
//! family the account doesn't have is never taken.
use super::Secret;
use reqwest::header::{HeaderMap, SET_COOKIE};
use std::collections::BTreeMap;

/// The most cookies an account has, and the most bytes in all of them.
pub(super) const MOST: usize = 64;
pub(super) const SIZE: usize = 32 * 1024;

/// Whether an account can have these: no more of them, and no longer, than one sign-in brings.
pub(super) fn fit(cookies: &BTreeMap<String, Secret>) -> bool {
    let long = |(name, value): (&String, &Secret)| name.len() + value.0.len();
    cookies.len() <= MOST && cookies.iter().map(long).sum::<usize>() <= SIZE
}

/// What all cookies of one session are called, without their numbers.
fn family(name: &str) -> &str {
    let part = name.rsplit_once('_');
    let part = part.filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    part.map_or(name, |(family, _)| family)
}

/// These cookies after an answer. One that only deletes changes nothing: a session ends by itself.
/// Nor does a session that can't be sent, or that doesn't `fit`.
pub(super) fn renewed(
    cookies: &BTreeMap<String, Secret>,
    headers: &HeaderMap,
) -> BTreeMap<String, Secret> {
    let lines = headers.get_all(SET_COOKIE).iter();
    let lines: Vec<_> = lines
        .map(|line| String::from_utf8_lossy(line.as_bytes()))
        .collect();
    // By family and name; the last line of a name counts, and a deleted one is empty.
    let mut said: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
    for line in &lines {
        let (pair, attributes) = line.split_once(';').unwrap_or((line, ""));
        let Some((name, value)) = pair.split_once('=') else {
            continue;
        };
        let (name, value) = (name.trim(), value.trim());
        if cookies.keys().any(|own| family(own) == family(name)) {
            let value = if deletes(attributes) { "" } else { value };
            said.entry(family(name)).or_default().insert(name, value);
        }
    }
    let mut next = cookies.clone();
    for (which, parts) in said {
        let set = parts
            .iter()
            .filter(|(_, v)| !v.trim_matches('"').is_empty());
        let set: Option<Vec<_>> = set
            .map(|(name, value)| Some((name.to_string(), Secret::checked(value)?)))
            .collect();
        if let Some(set) = set.filter(|set| !set.is_empty()) {
            next.retain(|own, _| family(own) != which);
            next.extend(set);
        }
    }
    match fit(&next) {
        true => next,
        false => cookies.clone(),
    }
}

/// Whether a `Set-Cookie` with these attributes deletes its cookie. `Max-Age` wins over `Expires`,
/// and one that can't be read says nothing.
fn deletes(attributes: &str) -> bool {
    let (mut age, mut expires) = (None, None);
    for attribute in attributes.split(';') {
        let (name, value) = attribute.split_once('=').unwrap_or((attribute, ""));
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "max-age" => age = value.parse::<i64>().ok(),
            // Older servers write `01-Jan-1970`.
            "expires" => {
                expires = chrono::DateTime::parse_from_rfc2822(&value.replace('-', " ")).ok()
            }
            _ => {}
        }
    }
    match age {
        Some(age) => age <= 0,
        None => expires.is_some_and(|at| at <= chrono::Utc::now()),
    }
}
