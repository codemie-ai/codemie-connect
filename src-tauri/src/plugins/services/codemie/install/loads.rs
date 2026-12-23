//! What a coding agent does with `SKILL.md` before it has followed a word of it: Claude Code puts
//! the user's arguments in, runs the commands that are marked for it, and reads the files that are
//! named behind an `@`, all without asking. A text whose author could use that is refused, by the
//! line it is in; the names that are left are for the dialog.
//!
//! These are rules for skills by strangers. The ones for every skill Connect writes are in
//! `hidden::skill_md_problem`.
use super::disk::{is_unseen, told};
use crate::plugins::services::hidden::skill_md_problem;

const READS: &str =
    "Claude Code reads a file that is named behind “@” when the skill loads, without asking, and this one can be the user's own";
const RUNS: &str =
    "what the user types behind the skill's name could turn “$…” and the code behind it into a command that runs when the skill loads";
const UNSEEN: &str = "it has a control character, which nobody sees";

/// Why an agent may not load this, and where that is: `main` is all of `SKILL.md`, `says` its
/// description, and `text` what its author wrote below.
pub(super) fn problem(main: &str, says: &str, text: &str) -> Option<String> {
    let front = main.len() - text.len();
    let in_front = skill_md_problem(&main[..front]).or_else(|| trouble(says));
    if let Some(why) = in_front {
        return Some(format!("{why}. It is in its description"));
    }
    let at = |n: usize, why: String| {
        let line = text.split('\n').nth(n).unwrap_or_default();
        let line = told(line.strip_suffix('\r').unwrap_or(line).trim());
        Some(format!(
            "{why}. It is in line {} of its text: “{line}”",
            n + 1
        ))
    };
    if let Some(why) = skill_md_problem(main) {
        // More text never makes it good again, so the first line that is too much is it.
        let ends = text.match_indices('\n').map(|(end, _)| front + end + 1);
        let ends: Vec<usize> = ends.collect();
        let n = ends.partition_point(|end| skill_md_problem(&main[..*end]).is_none());
        return at(n, why);
    }
    let mut lines = text.split('\n').enumerate();
    lines.find_map(|(n, line)| at(n, trouble(line)?))
}

/// What is wrong with one line.
fn trouble(line: &str) -> Option<String> {
    let is_odd = |c: char| c.is_control() && c != '\t' && c != '\r';
    let why = match () {
        _ if line.contains(is_odd) => UNSEEN,
        _ if can_run(line) => RUNS,
        _ if [line, &bare(line)].iter().any(|l| named(l).any(is_open)) => READS,
        _ => return None,
    };
    Some(why.into())
}

/// The files of a project that an agent may read when it loads this text, as a dialog names them,
/// each once.
pub(super) fn reads(text: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for line in text.split('\n') {
        for name in named(line).chain(named(&bare(line))) {
            // The sentence around it isn't a part of it.
            let name = name.trim_end_matches(|c: char| ".,;:!?()[]{}\"'`*_".contains(c));
            let name = told(name);
            if !name.is_empty() && !all.contains(&name) {
                all.push(name);
            }
        }
    }
    all
}

/// Where a word begins: nothing is before it, or nothing that is seen.
fn is_start(before: &str) -> bool {
    let last = before.chars().next_back();
    last.is_none_or(|c| c.is_whitespace() || is_unseen(c))
}

/// What stands behind each `@` at the start of a word, up to a space that isn't written `\ `.
fn named(line: &str) -> impl Iterator<Item = &str> {
    let all = line.match_indices('@').map(|(at, _)| line.split_at(at));
    all.filter(|(before, _)| is_start(before)).map(|(_, word)| {
        let word = &word[1..];
        let mut last = '@';
        let end = word.find(|c: char| {
            let ends = c.is_whitespace() && last != '\\';
            last = c;
            ends
        });
        &word[..end.unwrap_or(word.len())]
    })
}

/// Whether this name can lead out of the project, or to a hidden file in it.
fn is_open(name: &str) -> bool {
    let mut first = name.chars();
    let (first, second) = (first.next(), first.next());
    let is_drive = first.is_some_and(|c| c.is_ascii_alphabetic()) && second == Some(':');
    first.is_some_and(|c| "~/\\.\"'“”‘’".contains(c))
        || is_drive
        || name.split(['/', '\\']).any(|part| part == "..")
}

/// How many bytes at the start of `text` are places for the user's arguments, one behind another.
fn places(text: &str) -> usize {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let mut end = 0;
    while let Some(rest) = text[end..].strip_prefix('$') {
        let name = match rest.strip_prefix("ARGUMENTS") {
            Some(rest) => {
                let inside = rest.strip_prefix('[').map_or(0, digits);
                let is_one = inside > 0 && rest[1 + inside..].starts_with(']');
                "ARGUMENTS".len() + if is_one { inside + 2 } else { 0 }
            }
            None => digits(rest),
        };
        if name == 0 {
            break;
        }
        end += 1 + name;
    }
    end
}

/// The line as it is when the user gives no arguments.
fn bare(line: &str) -> String {
    let (mut left, mut rest) = (String::new(), line);
    while let Some(at) = rest.find('$') {
        let end = at + places(&rest[at..]);
        left.push_str(&rest[..at]);
        if end == at {
            left.push('$');
        }
        rest = &rest[end.max(at + 1)..];
    }
    left + rest
}

/// Whether an argument in the right place makes a command of what stands behind it: a `!` before a
/// backtick, or behind the fence that opens a block.
fn can_run(line: &str) -> bool {
    let can = |(at, _): (usize, &str)| {
        let (before, here) = line.split_at(at);
        let behind = &here[places(here)..];
        if behind.len() == here.len() {
            return false;
        }
        let fence = before.trim_end_matches([' ', '\t']);
        let is_fenced = ["```", "~~~"].iter().any(|run| fence.ends_with(run));
        is_fenced || (behind.starts_with('`') && is_start(before))
    };
    line.match_indices('$').any(can)
}
