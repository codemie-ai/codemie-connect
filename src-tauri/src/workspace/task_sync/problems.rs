//! What a failed provider ask means for the sync: the plugin's error codes, read only at the
//! start of its message.
use crate::workspace::plugin_data::AskError;

/// A provider error as the sync reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Problem {
    /// `needs_token:` the sentence to show.
    Token(String),
    /// `offline:`, or no answer by the deadline.
    Offline,
    /// `rate_limited:<n>:` wait this many seconds (at most `WAIT_MAX`).
    RateLimited(i64),
    /// `refused:` the sentence to show.
    Refused(String),
    /// `not_found:` the provider no longer has the record.
    Gone,
    /// A plugin not loaded or a host error: try again later.
    Retry,
    /// The plugin's own uncoded error: tried again later, and a change failing so
    /// `TRIES_MAX` times is skipped.
    Failed,
}

/// A `rate_limited:<n>` wait is capped at this many seconds.
const WAIT_MAX: i64 = 3600;
/// What the plugin's own errors start with.
const PLUGIN_ERROR: &str = "plugin_error: ";

/// The problem an ask's error stands for. Codes count only at the start of the plugin's
/// message, so a code quoted inside another message is not read.
pub(crate) fn classify(e: &AskError) -> Problem {
    let msg = match e {
        AskError::Error(msg) => msg,
        AskError::Timeout => return Problem::Offline,
        AskError::NotLoaded => return Problem::Retry,
    };
    let Some(m) = msg.strip_prefix(PLUGIN_ERROR) else {
        return Problem::Retry;
    };
    if let Some(s) = m.strip_prefix("needs_token:") {
        Problem::Token(s.trim().to_string())
    } else if m.starts_with("offline:") {
        Problem::Offline
    } else if let Some(s) = m.strip_prefix("rate_limited:") {
        let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
        match digits.parse::<i64>() {
            Ok(n) if s[digits.len()..].starts_with(':') || s.len() == digits.len() => {
                Problem::RateLimited(n.min(WAIT_MAX))
            }
            _ => Problem::Retry,
        }
    } else if let Some(s) = m.strip_prefix("refused:") {
        Problem::Refused(s.trim().to_string())
    } else if m.starts_with("not_found:") {
        Problem::Gone
    } else {
        Problem::Failed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(s: &str) -> AskError {
        AskError::Error(s.into())
    }

    #[test]
    fn classify_matches_only_at_start() {
        assert_eq!(
            classify(&err("plugin_error: offline: needs_token: x")),
            Problem::Offline
        );
        assert_eq!(
            classify(&err("plugin_error: not_found: gone")),
            Problem::Gone
        );
        for host in [
            "not_found: todoist has stopped",
            "not_found: nothing provides “tasks:update”",
            "not_found: \"todoist\" isn't on in Connect",
        ] {
            assert_eq!(classify(&err(host)), Problem::Retry, "{host}");
        }
        assert_eq!(classify(&AskError::NotLoaded), Problem::Retry);
        assert_eq!(
            classify(&AskError::Timeout),
            Problem::Offline,
            "no answer reads as offline"
        );
        assert_eq!(
            classify(&err("plugin_error: rate_limited:9000: x")),
            Problem::RateLimited(3600)
        );
        assert_eq!(
            classify(&err("plugin_error: rate_limited:300")),
            Problem::RateLimited(300)
        );
        assert_eq!(
            classify(&err("plugin_error: needs_token: Add a token")),
            Problem::Token("Add a token".into())
        );
        assert_eq!(
            classify(&err("plugin_error: refused: no")),
            Problem::Refused("no".into())
        );
        assert_eq!(classify(&err("plugin_error: boom")), Problem::Failed);
    }
}
