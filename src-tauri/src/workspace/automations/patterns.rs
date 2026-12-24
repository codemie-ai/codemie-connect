//! Pattern filters on a message trigger (`trigger.patterns`) and the one compiled regex matcher
//! they share with every other rule that matches text by pattern.
use super::rules::MessageIn;
use crate::workspace::models::*;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};

/// The most filters one trigger may hold.
pub const MAX_PATTERNS: usize = 10;
/// Longest pattern text a filter accepts, in characters.
pub const MAX_PATTERN_CHARS: usize = 200;
/// Compiled-program size cap handed to the regex engine, in bytes.
const SIZE_LIMIT: usize = 100_000;

/// Patterns kept compiled, so a filter or a pattern check compiles its pattern once.
const CACHE_MAX: usize = 1_000;
static COMPILED: LazyLock<Mutex<HashMap<String, Option<Matcher>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// A case-insensitive regular expression compiled under a size limit.
#[derive(Debug, Clone)]
pub struct Matcher(Arc<Regex>);

impl Matcher {
    /// Compiles `pattern`; a bad pattern, or one over the size limit, is a validation error.
    pub fn compile(pattern: &str) -> Result<Matcher> {
        RegexBuilder::new(pattern)
            .case_insensitive(true)
            .size_limit(SIZE_LIMIT)
            .build()
            .map(|re| Matcher(Arc::new(re)))
            .map_err(|e| {
                WorkspaceError::new(
                    "validation",
                    match e {
                        regex::Error::CompiledTooBig(_) => {
                            "This pattern is too large. Use a shorter one.".to_string()
                        }
                        _ => "This is not a valid pattern.".to_string(),
                    },
                )
            })
    }

    /// The one compiled matcher of `pattern` (spec Approach 1): compiled on first use and kept;
    /// `None` when it does not compile.
    pub fn cached(pattern: &str) -> Option<Matcher> {
        let mut compiled = COMPILED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(m) = compiled.get(pattern) {
            return m.clone();
        }
        if compiled.len() >= CACHE_MAX {
            compiled.clear();
        }
        let m = Matcher::compile(pattern).ok();
        compiled.insert(pattern.to_string(), m.clone());
        m
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.0.is_match(text)
    }
}

/// Which part of a message a filter reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatternField {
    Subject,
    Body,
    Sender,
}

/// `trigger.patterns[i]`: the message passes when `pattern` matches `field` (or, with `negate`,
/// when it does not).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatternFilter {
    pub field: PatternField,
    pub pattern: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub negate: bool,
}

impl PatternFilter {
    /// Whether `m` holds this filter. A pattern that no longer compiles holds nothing.
    pub fn holds(&self, m: &MessageIn) -> bool {
        let Some(matcher) = Matcher::cached(&self.pattern) else {
            return false;
        };
        let hit = match self.field {
            PatternField::Subject => matcher.is_match(&m.title),
            PatternField::Body => matcher.is_match(&m.text),
            PatternField::Sender => {
                matcher.is_match(&m.from_name) || matcher.is_match(&m.from_address)
            }
        };
        hit != self.negate
    }
}

/// Whether a filter reads the message body.
pub fn reads_body(filters: &[PatternFilter]) -> bool {
    filters.iter().any(|f| f.field == PatternField::Body)
}

/// Whether every filter holds for `m`; no filters hold for everything.
pub fn all_hold(filters: &[PatternFilter], m: &MessageIn) -> bool {
    filters.iter().all(|f| f.holds(m))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matcher_ignores_case() {
        assert!(Matcher::compile("^re: invoice")
            .unwrap()
            .is_match("RE: Invoice 7"));
    }

    #[test]
    fn a_pattern_is_compiled_once_and_reused() {
        let first = Matcher::cached("^compiled once \\d+$").expect("compiles");
        let again = Matcher::cached("^compiled once \\d+$").expect("compiles");
        assert!(Arc::ptr_eq(&first.0, &again.0), "the same compiled matcher");
        assert!(Matcher::cached("(").is_none());
    }

    #[test]
    fn compiled_size_limit_refused() {
        assert!(Matcher::compile("(a{100}){100}{100}").is_err());
    }
}
