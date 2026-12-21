//! Pattern filters on a message trigger (`trigger.patterns`) and the one compiled regex matcher
//! they share with every other rule that matches text by pattern.
use super::rules::MessageIn;
use crate::workspace::models::*;
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

/// The most filters one trigger may hold.
pub const MAX_PATTERNS: usize = 10;
/// Longest pattern text a filter accepts, in characters.
pub const MAX_PATTERN_CHARS: usize = 200;
/// Compiled-program size cap handed to the regex engine, in bytes.
const SIZE_LIMIT: usize = 100_000;

/// A case-insensitive regular expression compiled under a size limit.
#[derive(Debug, Clone)]
pub struct Matcher(Regex);

impl Matcher {
    /// Compiles `pattern`; a bad pattern, or one over the size limit, is a validation error.
    pub fn compile(pattern: &str) -> Result<Matcher> {
        RegexBuilder::new(pattern)
            .case_insensitive(true)
            .size_limit(SIZE_LIMIT)
            .build()
            .map(Matcher)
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
        let Ok(matcher) = Matcher::compile(&self.pattern) else {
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
    fn compiled_size_limit_refused() {
        assert!(Matcher::compile("(a{100}){100}{100}").is_err());
    }
}
