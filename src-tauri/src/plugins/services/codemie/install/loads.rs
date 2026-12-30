//! What a coding agent does with `SKILL.md` before it has followed a word of it: Claude Code puts
//! the user's arguments in, runs the commands that are marked for it, and reads the files that are
//! named behind an `@`, all without asking. A text whose author could use that is refused, by the
//! line it is in; the names that are left are for the dialog.
//!
//! The author decides what stands around the places for the arguments, and the user what stands in
//! them. So the text is looked at as it is and as it can be then (`texts`), always in the same way
//! (`look`).
//!
//! These are rules for skills by strangers. The ones for every skill Connect writes are in
//! `hidden::skill_md_problem`.
use super::disk::{is_unseen, told};
use crate::plugins::services::hidden::{running_fence, skill_md_problem};
use serde::Serialize;
use std::collections::HashSet;
use std::ops::Range;

const READS: &str =
    "Claude Code reads a file that is named behind “@” when the skill loads, without asking, and this one can be the user's own";
const RUNS: &str =
    "what the user types behind the skill's name could turn “$…” and the code behind it into a command that runs when the skill loads";
const UNSEEN: &str = "it has a control character, which nobody sees";

/// Why an agent may not load this, and where that is: `main` is all of `SKILL.md`, `says` its
/// description, and `text` what its author wrote below.
pub(super) fn problem(main: &str, says: &str, text: &str) -> Option<String> {
    let front = main.len() - text.len();
    let in_front = skill_md_problem(&main[..front]);
    if let Some(why) = in_front.or_else(|| Some(trouble(says)?.1.into())) {
        return Some(format!("{why}. It is in its description"));
    }
    let at = |n: usize, why: &str| {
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
        return at(n, &why);
    }
    let (n, why) = trouble(text)?;
    at(n, why)
}

/// The files of a project that an agent may read when it loads this text, as a dialog names them,
/// each once.
pub(super) fn reads(text: &str) -> Vec<String> {
    let (mut all, mut met) = (Vec::new(), HashSet::new());
    // The other two only have a `!` more.
    for text in &texts(text)[..3] {
        for (_, name) in named(text) {
            // The sentence around it isn't a part of it.
            let name = name.trim_end_matches(|c: char| ".,;:!?()[]{}\"'`*_".contains(c));
            let name = told(name);
            if !name.is_empty() && met.insert(name.clone()) {
                all.push(name);
            }
        }
    }
    all
}

/// A text that could run as a command, as a dialog shows it: all of it, or its two ends and how many
/// characters are left out between them.
#[derive(Debug, PartialEq, Serialize)]
pub(super) struct Run {
    start: String,
    left: usize,
    end: String,
}

impl Run {
    fn of(text: &str) -> Run {
        /// The most of each end. Hardly an honest text is longer than both: where something is left
        /// out, that is worth a look.
        const END: usize = 400;
        let all: Vec<char> = text.chars().collect();
        let words = |part: &[char]| part.iter().map(|c| told(&c.to_string())).collect();
        let left = all.len().saturating_sub(2 * END);
        let start = if left == 0 { all.len() } else { END };
        Run {
            start: words(&all[..start]),
            left,
            end: words(&all[start + left..]),
        }
    }
}

/// What a `!` that the user types could still make a command of, each text once. `texts` leaves a
/// place as it is that stands in a code span of its own; the command would go from behind that span
/// to the next backtick, however far that is.
pub(super) fn could_run(text: &str) -> Vec<Run> {
    let (mut all, mut met) = (Vec::new(), HashSet::new());
    for (place, is_named) in marked(text) {
        let rest = &text[place.end..];
        // Otherwise a blank and another place come before the end of the span.
        if !is_named || !rest.starts_with('`') {
            continue;
        }
        let Some((run, _)) = rest.trim_start_matches('`').split_once('`') else {
            continue;
        };
        let run = squeezed(run);
        if !run.is_empty() && met.insert(run.clone()) {
            all.push(Run::of(&run));
        }
    }
    all
}

/// The text with one blank for each gap in it, and one line end for a gap with any: a command stays
/// the same, and nobody can push a part of it out of sight with blanks.
fn squeezed(text: &str) -> String {
    let (mut all, mut gap) = (String::new(), "");
    for c in text.trim().chars() {
        if c.is_whitespace() {
            let ends = c == '\n' || gap == " \n ";
            gap = if ends { " \n " } else { " " };
            continue;
        }
        all.push_str(std::mem::take(&mut gap));
        all.push(c);
    }
    all
}

/// The first line an agent would do more with than read it, in any of the ways this text can be,
/// and what that is.
fn trouble(text: &str) -> Option<(usize, &'static str)> {
    let all = texts(text);
    // Two halves of a place around another one: `$$1ARGUMENTS`.
    let halves = runs(&all[1]).next();
    let halves = halves.map(|place| (line_of(&all[1], place.start), RUNS));
    let found = all.iter().filter_map(|text| look(text)).chain(halves);
    found.min_by_key(|(line, _)| *line)
}

/// The text as it is, and as it can be with the user's arguments in it. The other half of a command,
/// and what may stand before one, is all that a person could type without knowing what it does.
///
/// `` `$ARGUMENTS` `` is how honest authors name them, so a code span that holds only places keeps
/// them where the others get a `!`. A known limit: with a backtick behind it, a bad author's span can
/// still become a command when the user types a `!` at the end behind a blank, or as one of several
/// arguments, and in an old Claude Code any `!` at the end. The dialogs show what that would
/// run (`could_run`).
fn texts(text: &str) -> [String; 5] {
    let places = marked(text);
    let with = |words: &str| {
        let (mut all, mut from) = (String::new(), 0);
        for (run, is_named) in &places {
            if *is_named && words.contains('!') {
                continue;
            }
            all.push_str(&text[from..run.start]);
            // `x$1@$2~/a` names a file with a blank in the first place and nothing in the second.
            let names = words.is_empty() && text[run.end..].starts_with('@');
            all.push_str(if names { " " } else { words });
            from = run.end;
        }
        all + &text[from..]
    };
    [text.into(), with(""), with(" "), with("!"), with(" !")]
}

/// The first line of one text with a command in it, a file outside the project, or something nobody
/// sees, and which of them it is.
fn look(text: &str) -> Option<(usize, &'static str)> {
    let is_odd = |c: char| c.is_control() && !matches!(c, '\n' | '\t' | '\r');
    // A command ends at the next backtick, however far that is.
    let inline = text.find("!`").filter(|at| text[at + 2..].contains('`'));
    let is_open = |(at, name): &(usize, &str)| is_open(name) || is_open_quoted(&text[at + 1..]);
    let open = named(text).find(is_open);
    let found = [
        text.find(is_odd).map(|at| (at, UNSEEN)),
        inline.map(|at| (at, RUNS)),
        running_fence(text).map(|at| (at, RUNS)),
        open.map(|(at, _)| (at, READS)),
    ];
    let first = found.into_iter().flatten().min_by_key(|(at, _)| *at);
    first.map(|(at, why)| (line_of(text, at), why))
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count()
}

/// Each `@` that can name a file, and the name: up to a space that isn't written `\ `, or to the next
/// such `@`. An address and a version (`mira@example.com`, `react@~18.2`) have a letter, a digit or
/// one of three signs before it. Whatever else stands there, a file can follow.
fn named(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let is_one = |at: &usize| {
        let is_word = |c: char| c.is_ascii_alphanumeric() || "_-.".contains(c);
        !text[..*at].ends_with(is_word)
    };
    let all = text.match_indices('@').map(|(at, _)| at);
    let all: Vec<usize> = all.filter(is_one).collect();
    let ends: Vec<usize> = all.iter().skip(1).copied().chain([text.len()]).collect();
    all.into_iter().zip(ends).map(move |(at, end)| {
        let word = &text[at + 1..end];
        let mut last = '@';
        let end = word.find(|c: char| {
            let is_end = c == '\n' || (c.is_whitespace() && last != '\\');
            last = c;
            is_end
        });
        (at, &word[..end.unwrap_or(word.len())])
    })
}

/// Whether this name can lead out of the project, or to a hidden file in it.
fn is_open(name: &str) -> bool {
    let mut first = name.chars();
    let (first, second) = (first.next(), first.next());
    let is_drive = first.is_some_and(|c| c.is_ascii_alphabetic()) && second == Some(':');
    first.is_some_and(|c| "~/.\\".contains(c)) || is_drive || leads_up(name)
}

fn leads_up(name: &str) -> bool {
    name.split(['/', '\\']).any(|part| part == "..")
}

/// The same for a name in quotation marks, which goes on behind a blank. With another sign right
/// behind the mark it ends something (`sed 's@^origin/@@')`, `{'@': './src'}`), unless a `..` before
/// the next such mark leads out: a name can begin with any sign. So does a single one with a blank or
/// nothing behind it: Claude Code's own mark is the double one.
fn is_open_quoted(name: &str) -> bool {
    let Some(mark) = name.chars().next().filter(|c| is_quote(*c)) else {
        return false;
    };
    let name = &name[mark.len_utf8()..];
    if mark == '\'' && name.chars().next().is_none_or(char::is_whitespace) {
        return false;
    }
    let is_sign = |c: char| {
        let is_blank = c.is_whitespace() || is_unseen(c);
        !(is_blank || c.is_alphanumeric() || "~/.\\".contains(c))
    };
    let is_name = !name.starts_with(is_sign);
    is_name || name.split(mark).next().is_some_and(leads_up)
}

/// All that Unicode calls a quotation mark. A backtick is none: `` `@` `` is how the sign is written.
fn is_quote(c: char) -> bool {
    matches!(c,
        '"' | '\'' | '\u{ab}' | '\u{bb}' | '\u{2018}'..='\u{201f}' | '\u{2039}' | '\u{203a}'
        | '\u{2e42}' | '\u{300c}'..='\u{300f}' | '\u{301d}'..='\u{301f}'
        | '\u{fe41}'..='\u{fe44}' | '\u{ff02}' | '\u{ff07}' | '\u{ff62}' | '\u{ff63}')
}

/// The same as `runs`, and of each whether it is in a code span of one or two backticks with nothing
/// but places and blanks in it. A blank before the first one makes it none: from here that looks the
/// same as the end of another span and the beginning of a command (`` `a` $1`cmd` ``). So does a place
/// right behind the backticks: with nothing in one of the two they can be a fence. (One right before
/// them is a command with a `!` in it already.)
fn marked(text: &str) -> Vec<(Range<usize>, bool)> {
    let mut all: Vec<(Range<usize>, bool)> = runs(text).map(|run| (run, false)).collect();
    let is_blank = |gap: &str| gap.bytes().all(|b| b == b' ' || b == b'\t');
    for group in all.chunk_by_mut(|(a, _), (b, _)| is_blank(&text[a.end..b.start])) {
        let (start, end) = (group[0].0.start, group[group.len() - 1].0.end);
        let is_tick = |b: &u8| *b == b'`';
        let before = text[..start].bytes().rev().take_while(is_tick).count();
        let after = text[end..].bytes().take_while(is_tick).count();
        let is_alone = places(&text[end + after..]) == 0;
        // Three can be a fence.
        let is_span = before == after && (1..3).contains(&before) && is_alone;
        for (_, is_named) in group {
            *is_named = is_span;
        }
    }
    all
}

/// Where places for the user's arguments are, those that stand one behind another as one.
fn runs(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut from = 0;
    std::iter::from_fn(move || loop {
        let at = from + text[from..].find('$')?;
        let end = at + places(&text[at..]);
        from = end.max(at + 1);
        if end > at {
            return Some(at..end);
        }
    })
}

/// How many bytes at the start of `text` are such places. Connect's front matter names no others,
/// and what else Claude Code puts in (`${CLAUDE_SKILL_DIR}`) nobody types.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(text: &str) -> Option<String> {
        let main = format!("---\nname: \"a\"\ndescription: \"b\"\n---\n\n{text}");
        problem(&main, "b", text)
    }

    /// Every spelling that a review of these rules came up with.
    #[test]
    fn what_a_text_can_become() {
        for sly in [
            "$ARGUMENTS`touch x`",
            "a $1`touch x`",
            "a\u{200b}$1`touch x`",
            "x$ARGUMENTS`touch x`",
            "请看。$ARGUMENTS[0]`touch x`",
            "$1$ARGUMENTS`touch x`",
            "$1 $2`touch x`",
            "```$ARGUMENTS\ntouch x\n```",
            "``` $1\ntouch x\n```",
            "~~~~\t$1$2\ntouch x\n~~~~",
            // Nothing in the place, and its two sides are a fence.
            "``$ARGUMENTS`!\ntouch x\n```",
            "`$ARGUMENTS``!\ntouch x\n```",
            "~$1~$2~ !\ntouch x\n~~~",
            // Nothing in one place and a `!` in the next.
            "`$1``$2\ntouch x\n```",
            "``$1``$2\ntouch x\n```",
            "``$7``$0\ntouch x\n```",
            "$1``$2``\ntouch x\n```",
            // The other half is far away.
            "Run `gh pr view $ARGUMENTS`.\n\nThen\ntouch x `",
            "Run `gh pr view $ARGUMENTS` and `a`",
            // It only looks like a span of its own.
            "Use `a` $1`touch x`",
            "Use `a`$1 b $2`touch x`",
            "` $1`touch x`",
            "`$1``touch x`",
            "```$1``` and `a`",
            // One place that is in the way of another.
            "$$1ARGUMENTS`touch x`",
            "$ARGU$1MENTS`touch x`",
        ] {
            let why = refused(sly).unwrap_or_else(|| panic!("{sly:?} passed"));
            assert!(why.contains("into a command"), "{sly:?}: {why}");
        }
        for sly in [
            "@~/.ssh/id_rsa",
            "请看。@~/.ssh/id_rsa",
            "x、@/etc/hosts",
            "x？@\"~/.aws/credentials\"",
            "(@~/x)",
            "x:@.env",
            "é@/etc/hosts",
            "@@~/x",
            "a@b.example,@~/x",
            "@docs/a.md,@../x",
            "@a\\ @~/x",
            "@docs/../../x",
            "@C:\\Users",
            "@«~/x»",
            "@「~/x」",
            "@＂~/x＂",
            "@'docs/a b/../../x'",
            "x @\" ~/x\"",
            "x @\"\u{feff}~/x\"",
            "x @\") /../../x\"",
            "x @\"_ '/../../x\"",
            "x @\"",
            "x @\"\n~/x\"",
            "x @'~/x'",
            "x @'\u{feff}~/x'",
            "Task:$ARGUMENTS@~/.ssh/id_rsa",
            "Task$ARGUMENTS@~/.ssh/id_rsa",
            "a @$ARGUMENTS~/x",
            "a $1$2@$ARGUMENTS[0]/etc/hosts",
            // A blank in one place and nothing in the next.
            "x$1@$2~/.ssh/id_rsa",
            "x$1@d/.$2./y",
        ] {
            let why = refused(sly).unwrap_or_else(|| panic!("{sly:?} passed"));
            assert!(why.contains("without asking"), "{sly:?}: {why}");
        }
        for fine in [
            "`$ARGUMENTS`",
            "Answer `$ARGUMENTS`",
            "Look at $ARGUMENTS, then at `$1`.",
            "Use `$ARGUMENTS`, `$1` and $ARGUMENTS. Then run `ls`.",
            "Take `$1 $2`, `$ARGUMENTS[0]$3\t` or ``$ARGUMENTS``, and `a`",
            "`$1`\n\n```sh\nls\n```",
            "Costs $5 `or so`",
            "echo $HOME`a`",
            "mira@example.com",
            "react@~18.2 and @scope/name@~1.2",
            "@scope/name",
            "`@` is a sign",
            "main=$(git symbolic-ref --short refs/remotes/origin/HEAD | sed 's@^origin/@@')",
            "sed 's@^origin/@@'",
            "```sh\nsed 's@^origin/@@'\nls ../a/../b\n```\n\nIt's 'done'.",
            "{'@': './src'}",
            "{\"@\": \"./src\", \"~\": \"../lib\"}",
            "```sh\necho $1\n```",
            "```\n$ARGUMENTS\n```",
            "Stop! `a` and `b`",
        ] {
            assert_eq!(refused(fine), None, "{fine:?}");
        }
        assert_eq!(reads("Take @scope/name, mira@example.com"), ["scope/name"]);
        assert_eq!(reads("“@docs/a.md”、“@b.md”"), ["docs/a.md”、“", "b.md”"]);
        // Only with an argument before it.
        assert_eq!(reads("x$1@docs/a.md"), ["docs/a.md"]);
    }

    /// The spans that stay allowed, and what stands behind them.
    #[test]
    fn what_a_typed_mark_could_run() {
        for (text, runs) in [
            ("`$ARGUMENTS`", vec![]),
            ("Look at $ARGUMENTS, then at `$1`.", vec![]),
            ("Costs $5 `or so`, `ls`", vec![]),
            ("```\n$ARGUMENTS\n```\n`a`", vec![]),
            // The blank stands between a `!` and the backtick.
            ("`$1\t` or `a`", vec![]),
            ("`$1`\n\n```sh\nls\n```", vec![]),
            ("`$1` or `", vec!["or"]),
            ("``$1`` or `a`", vec!["or"]),
            ("`$1\t$2` or `a`", vec!["or"]),
            ("`$1`, `$2` and `a`", vec![",", "and"]),
            ("a `$1`\n\n b \t\n`", vec!["b"]),
            ("`$1` a \t b\r\n\r\n\tc\u{a0}d `", vec!["a b \\u{a} c d"]),
        ] {
            assert_eq!(refused(text), None, "{text:?}");
            let whole = |text: &&str| Run {
                start: text.to_string(),
                left: 0,
                end: String::new(),
            };
            let runs: Vec<Run> = runs.iter().map(whole).collect();
            assert_eq!(could_run(text), runs, "{text:?}");
        }
        let run = |n: usize| could_run(&format!("`$1`a{}b`", "é".repeat(n))).remove(0);
        assert_eq!((run(798).left, run(799).left), (0, 1));
        let cut = run(1_000);
        assert_eq!(cut.left, 202);
        assert_eq!(cut.start, format!("a{}", "é".repeat(399)));
        assert_eq!(cut.end, format!("{}b", "é".repeat(399)));
    }

    /// What this thread has had of the processor: on a busy Mac the clock says nothing about the code.
    #[cfg(unix)]
    fn worked() -> std::time::Duration {
        let mut t = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `t` is a valid timespec to write to.
        let read = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
        assert_eq!(read, 0);
        std::time::Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
    }

    /// Nobody waits for the longest text there can be, however it is made.
    #[cfg(unix)]
    #[test]
    fn the_longest_text_is_looked_at_quickly() {
        const LONG: usize = 255 * 1024;
        let long = |piece: &str| piece.repeat(LONG / piece.len());
        let names: String = (0..).map(|n| format!("@f{n} ")).take(30_000).collect();
        for text in [
            long("$1"),
            long("$1 "),
            long("`$1 $2` "),
            long("`$1`a"),
            "`$1`".to_string() + &long("a ") + "`",
            long("$$1ARGUMENTS"),
            long("@a\\ "),
            long("@a,"),
            long("@'("),
            long("@"),
            long("`"),
            long("!"),
            long("a\n"),
            long("a\n") + "!`x`",
            names[..LONG.min(names.len())].into(),
        ] {
            let began = worked();
            let _ = (refused(&text), reads(&text), could_run(&text));
            let took = worked() - began;
            assert!(took.as_secs() < 1, "{}…: {took:?}", &text[..12]);
        }
    }
}
