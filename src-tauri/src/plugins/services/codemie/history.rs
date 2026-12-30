//! A chat as CodeMie keeps it, read into turns. Only what the design lists is taken: what a step
//! carries besides its words (settings, pictures, traces) stays here.
//!
//! The server has one flat list. A question and its answer share a number (`historyIndex`); an
//! answer that is given anew adds another such pair at the end, with the number of the old one. So
//! the entry that was written last is the one that may still be on its way, whatever its number, and
//! a rating needs an answer's place in that whole list (`Answer::at`).
use super::*;
use crate::plugins::services::cas::sha_hex;
use base64::Engine;
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::time::Duration;

mod stamp;

/// Turns in one answer of `chat.get`.
pub(super) const TURNS: usize = 30;
/// The most of its turns that a page gets at once, in bytes of JSON. Connect's window hands on 16 MB.
const ROOM: usize = 8 * 1024 * 1024;
/// The most of a step's input or output that is shown at once, and that is kept, in bytes.
const SHOWN: usize = 4 * 1024;
pub(super) const WHOLE: usize = 512 * 1024;
/// The longest message, in bytes.
pub(super) const MESSAGE: usize = 1024 * 1024;
/// What a string costs besides its bytes, roughly.
const OVERHEAD: usize = 64;

/// How much is shown of each input and output of a step, and of any other text, in bytes.
#[derive(Clone, Copy)]
pub(super) struct Cut {
    pub step: usize,
    text: usize,
}

/// As ever, and then shorter and shorter, until nearly anything fits.
const CUTS: [Cut; 4] = [
    Cut {
        step: SHOWN,
        text: usize::MAX,
    },
    Cut {
        step: 1024,
        text: usize::MAX,
    },
    Cut {
        step: 128,
        text: usize::MAX,
    },
    Cut {
        step: 128,
        text: 64 * 1024,
    },
];

/// What `write` gives with as much of the long texts as `room` bytes of JSON hold.
pub(super) fn fitting(room: usize, write: impl Fn(Cut) -> Value) -> Value {
    let [usual, shorter @ ..] = CUTS;
    let mut v = write(usual);
    for cut in shorter {
        if length(&v) <= room {
            break;
        }
        v = write(cut);
    }
    v
}

/// The bytes of a value as JSON: at least as many as the window counts.
fn length(v: &Value) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, v).map_or(usize::MAX, |()| count.0)
}

/// A text that is shown in full or says that it isn't.
fn short(text: &str, most: usize) -> Cow<'_, str> {
    match up_to(text, most) {
        (_, false) => text.into(),
        (start, true) => {
            format!("{start}…\n\nThis text is too long for Connect. Read it in CodeMie.").into()
        }
    }
}

/// What became of an answer or a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Running,
    /// For the user: some tool calls need a yes or a no.
    Waiting,
    Done,
    Stopped,
    Error,
    /// The user said no (steps only).
    Denied,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Running => "running",
            State::Waiting => "waiting",
            State::Done => "done",
            State::Stopped => "stopped",
            State::Error => "error",
            State::Denied => "denied",
        }
    }

    pub fn is_over(self) -> bool {
        !matches!(self, State::Running | State::Waiting)
    }
}

/// A tool call, a helper at work, or words between them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Step {
    pub id: String,
    /// The helper's step it is a part of.
    pub parent: Option<String>,
    /// It is a part of one that isn't here, or has no id.
    pub lost: bool,
    /// Words of the model, in `output`; else a tool or a helper.
    pub is_text: bool,
    /// A helper: the steps under it are its own.
    pub is_helper: bool,
    pub name: Option<String>,
    /// The tool's own name, where the server says it.
    pub tool: Option<String>,
    pub input: Option<String>,
    pub output: String,
    /// More came than is kept: `input`, `output`.
    pub over: (bool, bool),
    pub state: State,
}

impl Step {
    /// The step a thought of the server is about, without those under it. `None`: it has no id.
    pub fn of(t: &Value, parent: Option<&str>) -> Option<Step> {
        let id = t["id"].as_str().filter(|id| !id.is_empty())?;
        let mut step = Step {
            id: id.into(),
            parent: parent.map(String::from),
            lost: parent.is_none() && t["parent_id"].as_str().is_some_and(|id| !id.is_empty()),
            is_text: false,
            is_helper: false,
            name: None,
            tool: None,
            input: None,
            output: String::new(),
            over: (false, false),
            state: State::Running,
        };
        step.take(t);
        Some(step)
    }

    /// Takes over what a thought says about this step. Its words are added to those it has, which is
    /// how they stream.
    pub fn take(&mut self, t: &Value) {
        let was = self.state;
        self.state = state_of(t);
        if let Some(name) = text(&t["author_name"]) {
            self.name = Some(name);
        }
        if let Some(kind) = t["author_type"].as_str() {
            self.is_helper = kind == "Agent";
        }
        if let Some(tool) = text(&t["metadata"]["tool_name"]) {
            self.tool = Some(tool);
        }
        // A call that waits is shown as one, whatever it calls itself.
        let name = self.name.as_deref().unwrap_or_default();
        self.is_text = name.ends_with(" Thoughts") && self.state != State::Waiting;
        // An empty text says nothing: a call without arguments has `{}`.
        let given = |v| said(v).filter(|input| !input.trim().is_empty());
        let input = given(&t["input_text"]).or_else(|| given(&t["metadata"]["tool_args_text"]));
        if let Some(input) = input {
            let (input, over) = up_to(&input, WHOLE);
            self.input = Some(input.into());
            self.over.0 = over;
        }
        match self.state {
            // Nothing ran: the words there are the server's own, not a tool's.
            State::Waiting | State::Denied | State::Stopped if !self.is_text => {
                self.output.clear();
            }
            _ => {
                if was == State::Waiting {
                    self.output.clear();
                }
                self.add(t["message"].as_str().unwrap_or_default());
            }
        }
    }

    /// More of its words, as many as are kept.
    pub fn add(&mut self, more: &str) {
        let room = WHOLE.saturating_sub(self.output.len());
        let (more, over) = up_to(more, room);
        if !self.over.1 {
            self.output.push_str(more);
            self.over.1 = over;
        }
    }

    /// `Step` of the design, with no more than `most` of its input and of its output.
    pub fn json(&self, most: usize) -> Value {
        let (input, long_input) = up_to(self.input.as_deref().unwrap_or_default(), most);
        let (output, long_output) = up_to(&self.output, most);
        let there = |text: &str| (!text.is_empty()).then(|| text.to_string());
        json!({
            "id": self.id,
            "parent": self.parent,
            "kind": if self.is_text { "text" } else { "tool" },
            "name": self.name,
            "input": there(input).filter(|_| !self.is_text),
            "output": there(output),
            "state": self.state.word(),
            "cut": (long_input && !self.is_text) || long_output,
        })
    }

    /// The same in an answer that waits for the user, or doesn't (`waits`). There the server has only
    /// said so of this call, and nobody can decide on it: it counts as running.
    pub fn within(&self, waits: bool, most: usize) -> Value {
        let mut step = self.json(most);
        if self.state == State::Waiting && !waits {
            step["state"] = json!(State::Running.word());
        }
        step
    }

    /// All that is kept of its input and output: `chat.step`.
    pub fn whole(&self) -> Value {
        let input = self.input.as_deref().filter(|_| !self.is_text);
        json!({"input": input, "output": Some(&self.output).filter(|o| !o.is_empty())})
    }

    pub fn size(&self) -> usize {
        let texts = [&self.parent, &self.name, &self.tool, &self.input];
        let texts = texts.into_iter().flatten().map(String::len);
        texts.sum::<usize>() + self.id.len() + self.output.len() + 5 * OVERHEAD
    }
}

/// What the server says about a step. It is done only when that is said; while nothing is said, it
/// runs.
fn state_of(t: &Value) -> State {
    let yes = |field: &str| t[field] == json!(true);
    let words = || t["message"].as_str().unwrap_or_default().to_lowercase();
    if yes("aborted") {
        return match words().contains("denied") {
            true => State::Denied,
            false => State::Stopped,
        };
    }
    if yes("interrupted") {
        return State::Waiting;
    }
    match &t["in_progress"] {
        _ if yes("error") => State::Error,
        Value::Bool(false) => State::Done,
        _ => State::Running,
    }
}

/// A text of the server as it is; something else as JSON.
fn said(v: &Value) -> Option<std::borrow::Cow<'_, str>> {
    match v {
        Value::Null => None,
        Value::String(text) => Some(text.into()),
        other => Some(other.to_string().into()),
    }
}

/// The beginning of a text, at most `max` bytes and never a part of a character; whether that isn't
/// all.
pub(super) fn up_to(text: &str, max: usize) -> (&str, bool) {
    if text.len() <= max {
        return (text, false);
    }
    let end = (0..=max).rev().find(|end| text.is_char_boundary(*end));
    (&text[..end.unwrap_or(0)], true)
}

/// All steps of a list of thoughts, those under another one right behind it. `lost`: the one right
/// above them has no id.
fn flat(thoughts: &Value, parent: Option<&str>, lost: bool, all: &mut Vec<Step>) {
    for t in items(thoughts) {
        let id = Step::of(t, parent).map(|mut step| {
            step.lost |= lost;
            let id = step.id.clone();
            all.push(step);
            id
        });
        flat(&t["children"], id.as_deref().or(parent), id.is_none(), all);
    }
}

/// Ends the steps of an answer that is over: nothing goes on in it, and it waits for nobody unless
/// `waits`.
pub(super) fn settle(steps: &mut [Step], waits: bool) {
    for step in steps {
        if step.state == State::Running || (step.state == State::Waiting && !waits) {
            step.state = State::Stopped;
        }
    }
}

/// An answer, one of those a question got.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Answer {
    pub text: String,
    pub steps: Vec<Step>,
    pub files: Vec<String>,
    /// The id of the assistant that gave it.
    pub assistant: Option<String>,
    pub state: State,
    /// The server never noted an end of it, whatever was stored since.
    pub unended: bool,
    /// Why it failed, when Connect knows. The server doesn't keep it.
    pub error: Option<Fail>,
    pub date: Option<String>,
    pub seconds: Option<Value>,
    pub input: Option<Value>,
    pub output: Option<Value>,
    pub cost: Option<Value>,
    pub cost_pending: bool,
    pub mark: Option<&'static str>,
    /// Its place in the server's whole list; `None`: the server doesn't have it.
    pub at: Option<usize>,
    /// Its number among the answers of its turn as the server counts them, to export it: it takes
    /// what it keeps of a turn for pairs of a question and an answer.
    pub pair: Option<usize>,
    /// The id of its rating, to take it back.
    pub rating: Option<String>,
    /// The question it answers, which another answer of this turn may not share; and `User::raw`.
    pub asked: Arc<str>,
    pub raw: String,
    /// What tells it from all others, and stays the same when it ends; only a decision on calls that
    /// waited changes it. That is the server's number for what was asked, or the question's date from
    /// one that doesn't say it.
    pub key: Option<String>,
    /// What tells it, as it is stored, from any other that can come to its place. The question's
    /// date alone doesn't. `None`: it isn't stored.
    pub stamp: Option<String>,
}

impl Answer {
    /// One to this question that hasn't begun.
    pub fn begun(assistant: &str, asked: &Arc<str>) -> Answer {
        Answer {
            text: String::new(),
            steps: Vec::new(),
            files: Vec::new(),
            assistant: Some(assistant.into()),
            state: State::Running,
            unended: false,
            error: None,
            date: None,
            seconds: None,
            input: None,
            output: None,
            cost: None,
            cost_pending: false,
            mark: None,
            at: None,
            pair: None,
            rating: None,
            asked: asked.clone(),
            raw: String::new(),
            key: None,
            stamp: None,
        }
    }

    /// From an entry of the server's list. `last`: it was written last, so it may be on its way, or
    /// waiting. An older one is over, even when the server never noted its end.
    fn of(e: &Value, at: usize, last: bool, question: &User) -> Answer {
        let unended = e["inProgress"] == json!(true);
        let running = unended && last;
        let mut steps = Vec::new();
        flat(&e["thoughts"], None, false, &mut steps);
        let stamp = stamp::stamp(e, question, &steps);
        let waits = last && !running && steps.iter().any(|s| s.state == State::Waiting);
        let state = match &e["status"] {
            _ if running => State::Running,
            _ if waits => State::Waiting,
            _ if unended => State::Stopped,
            Value::Null => State::Done,
            said if said == "success" => State::Done,
            said if said == "error" => State::Error,
            _ => State::Stopped,
        };
        if !running {
            settle(&mut steps, waits);
        }
        let mut text = e["message"].as_str().unwrap_or_default().to_string();
        parted(&mut steps, &mut text, state);
        let figure = |field: &str| figure(&e[field]).cloned();
        let unavailable = e["moneySpentUnavailable"] == json!(true);
        Answer {
            text,
            steps,
            files: files_of(e),
            assistant: e["assistantId"]
                .as_str()
                .and_then(|id| api::id(id).ok())
                .map(String::from),
            state,
            unended,
            error: None,
            date: date(&e["date"]),
            seconds: figure("responseTime"),
            input: figure("inputTokens"),
            output: figure("outputTokens"),
            cost: figure("moneySpent").filter(|_| !unavailable),
            cost_pending: e["moneySpentPending"] == json!(true),
            mark: match e["userMark"]["mark"].as_str() {
                Some("correct") => Some("up"),
                Some("wrong") => Some("down"),
                _ => None,
            },
            at: Some(at),
            pair: None,
            rating: e["userMark"]["feedback_id"].as_str().map(String::from),
            asked: question.text.clone(),
            raw: question.raw.clone(),
            key: super::text(&e["requestId"]).or(question.date.clone()),
            stamp: Some(stamp),
        }
    }

    /// How it goes by its own entry alone: one without an end is on its way. That is for who knows
    /// whose it is; for all others an old one like that was left behind.
    pub fn goes(&self) -> State {
        match self.unended {
            true => State::Running,
            false => self.state,
        }
    }

    /// The calls that wait for the user.
    pub fn waiting(&self) -> impl Iterator<Item = &Step> {
        let waits = self.state == State::Waiting;
        let steps = self.steps.iter().filter(move |_| waits);
        steps.filter(|s| s.state == State::Waiting)
    }

    /// `Answer` of the design, in a turn whose question is `now`.
    fn json(&self, now: &str, names: &Names, cut: Cut) -> Value {
        let asked = Some(&*self.asked).filter(|asked| *asked != now);
        let waits = self.state == State::Waiting;
        let steps = self.steps.iter().map(|step| step.within(waits, cut.step));
        json!({
            "text": short(&names.plain(&self.text), cut.text),
            "steps": steps.collect::<Vec<_>>(),
            "files": self.files.iter().map(|token| file(token)).collect::<Vec<_>>(),
            "assistant": self.assistant,
            "state": self.state.word(),
            "date": self.date,
            "seconds": self.seconds,
            "input": self.input,
            "output": self.output,
            "cost": self.cost,
            "costPending": self.cost_pending,
            "mark": self.mark,
            "error": self.error.as_ref().map(|f| json!({"code": f.code, "message": f.message})),
            "asked": asked.map(|asked| short(asked, cut.text)),
        })
    }

    pub fn size(&self) -> usize {
        let steps = self.steps.iter().map(Step::size).sum::<usize>();
        let files = self.files.iter().map(|f| f.len() + OVERHEAD).sum::<usize>();
        self.text.len() + self.asked.len() + steps + files + 8 * OVERHEAD
    }
}

/// Parts the model's words among the steps: what it said before something else happened is a remark
/// and stays there; its last words are the answer itself, which stands in `text`, or belongs there
/// when the server kept none.
fn parted(steps: &mut Vec<Step>, text: &mut String, state: State) {
    steps.retain(|s| !s.is_text || !s.output.trim().is_empty());
    let last = steps.iter().rposition(|s| s.parent.is_none());
    let Some(at) = last.filter(|at| steps[*at].is_text) else {
        return;
    };
    let said = steps[at].output.trim();
    if text.trim().is_empty() {
        *text = steps.remove(at).output;
    } else if state == State::Done || said == text.trim() {
        steps.remove(at);
    }
}

/// What the user asked, or added.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct User {
    /// The words the model got.
    pub text: Arc<str>,
    /// A hash of the HTML that the server keeps beside them. It is only there to know a message of
    /// Connect's by: a guardrail can have changed the words.
    pub raw: String,
    pub files: Vec<String>,
    pub date: Option<String>,
}

impl User {
    pub fn none() -> User {
        User {
            text: "".into(),
            raw: String::new(),
            files: Vec::new(),
            date: None,
        }
    }

    fn of(e: &Value) -> User {
        let words = |field: &str| e[field].as_str().unwrap_or_default();
        User {
            text: words("message").into(),
            raw: sha_hex(words("messageRaw").as_bytes()),
            files: files_of(e),
            date: date(&e["date"]),
        }
    }

    fn size(&self) -> usize {
        let files = self.files.iter().map(|f| f.len() + OVERHEAD).sum::<usize>();
        self.text.len() + files + 3 * OVERHEAD
    }
}

/// Words as the editor of CodeMie's own window has them, a paragraph for each line: that window
/// shows this HTML and not the words.
pub(super) fn html(text: &str) -> String {
    let safe = text.replace('&', "&amp;").replace('<', "&lt;");
    let safe = safe.replace('>', "&gt;");
    let lines = safe.lines().map(|line| match line {
        "" => "<p><br></p>".into(),
        _ => format!("<p>{line}</p>"),
    });
    lines.collect()
}

/// A question and all the answers it got; the last one counts.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Turn {
    /// Its number on the server.
    pub index: usize,
    pub user: User,
    pub answers: Vec<Answer>,
}

impl Turn {
    /// `Turn` of the design, of a chat with these files. One that is too much for a page shows less
    /// of its steps, which can be read one by one, and then of its texts.
    pub fn json(&self, names: &Names) -> Value {
        // A question that isn't there in full is still too long to be sent again like that.
        let asked = |cut: Cut| short(&self.user.text, cut.text.max(MESSAGE));
        let now = &self.user.text;
        fitting(ROOM, |cut| {
            json!({
                "index": self.index,
                "user": {
                    "text": asked(cut),
                    "files": self.user.files.iter().map(|token| file(token)).collect::<Vec<_>>(),
                    "date": self.user.date,
                },
                "answers": self.answers.iter().map(|a| a.json(now, names, cut)).collect::<Vec<_>>(),
            })
        })
    }

    pub fn size(&self) -> usize {
        self.user.size() + self.answers.iter().map(Answer::size).sum::<usize>()
    }
}

/// The turns of a server's `history`, in the order of their numbers.
pub(super) fn turns(history: &Value) -> Vec<Turn> {
    let number = |e: &Value| u32::try_from(e["historyIndex"].as_u64()?).ok();
    let is = |e: &Value, role: &str| e["role"] == role;
    let last = items(history)
        .enumerate()
        .filter(|(_, e)| is(e, "Assistant"));
    let last = last.last().map(|(at, _)| at);
    let mut turns: BTreeMap<usize, Turn> = BTreeMap::new();
    // The number of the next question, when the server doesn't say it.
    let mut next = 0;
    // How many entries of each number came so far.
    let mut met: BTreeMap<u32, usize> = BTreeMap::new();
    for (at, e) in items(history).enumerate() {
        let before = number(e).map(|index| {
            let count = met.entry(index).or_default();
            *count += 1;
            *count - 1
        });
        let asks = is(e, "User");
        if !asks && !is(e, "Assistant") {
            continue;
        }
        let index = match number(e) {
            Some(index) => index as usize,
            None if asks => next,
            None => next.saturating_sub(1),
        };
        next = next.max(index + 1);
        let turn = turns.entry(index).or_insert_with(|| Turn {
            index,
            user: User::none(),
            answers: Vec::new(),
        });
        if asks {
            turn.user = User::of(e);
        } else {
            let mut answer = Answer::of(e, at, last == Some(at), &turn.user);
            answer.pair = before.filter(|n| n % 2 == 1).map(|n| n / 2);
            turn.answers.push(answer);
        }
    }
    turns.into_values().collect()
}

/// The last turns, or the last ones before the turn numbered `before`; and what to pass as `before`
/// for those in front of them.
pub(super) fn window(turns: &[Turn], before: Option<usize>) -> (&[Turn], Option<usize>) {
    let end = match before {
        Some(before) => turns.partition_point(|t| t.index < before),
        None => turns.len(),
    };
    let start = end.saturating_sub(TURNS);
    let part = &turns[start..end];
    (part, part.first().filter(|_| start > 0).map(|t| t.index))
}

/// The last of these turns for a page: as many as it gets at once, and always one.
pub(super) fn fit(turns: &[Cow<'_, Turn>], names: &Names) -> Vec<Value> {
    let mut room = Some(ROOM);
    let mut fit = Vec::new();
    for turn in turns.iter().rev() {
        let turn = turn.json(names);
        room = room.and_then(|room| room.checked_sub(length(&turn)));
        if room.is_none() && !fit.is_empty() {
            break;
        }
        fit.push(turn);
    }
    fit.reverse();
    fit
}

/// What the model has to be told of the turns before the one numbered `before` (`None`: of all),
/// the last answer of each. The server doesn't add them itself.
pub(super) fn earlier(turns: &[Turn], before: Option<usize>) -> Vec<Value> {
    let told = turns.iter().filter(|t| before.is_none_or(|b| t.index < b));
    let lines = told.flat_map(|t| {
        let answer = t.answers.last().map_or("", |a| a.text.as_str());
        [("User", &*t.user.text), ("Assistant", answer)]
    });
    let lines = lines.filter(|(_, text)| !text.trim().is_empty());
    lines
        .map(|(role, text)| json!({"role": role, "message": text}))
        .collect()
}

/// A chat with everything Connect needs of it.
pub(super) struct Chat {
    pub id: String,
    pub name: Option<String>,
    pub folder: Option<String>,
    pub pinned: bool,
    pub project: Option<String>,
    pub model: Option<String>,
    /// The policy its owner gave it: the server's word, or something Connect doesn't know.
    pub policy: Value,
    /// Those that answer in it, the one that does now first: what the page shows of each.
    pub assistants: Vec<Member>,
    pub turns: Vec<Turn>,
    /// Nothing can be added to it any more.
    pub finished: bool,
    size: usize,
}

/// An assistant of a chat.
pub(super) struct Member {
    pub id: String,
    pub name: Option<String>,
    /// Where its icon is, as the server says it.
    pub icon: Option<Value>,
    pub hides_steps: Option<bool>,
    pub starters: Vec<String>,
}

impl Chat {
    /// `None`: it isn't a chat with assistants. `id` is checked.
    pub fn of(id: &str, v: &Value) -> Option<Chat> {
        if !v.is_object() || v["is_workflow_conversation"] == json!(true) {
            return None;
        }
        let details: HashMap<_, _> = items(&v["assistant_data"])
            .filter_map(|a| Some((a["assistant_id"].as_str()?, a)))
            .collect();
        let first = v["initial_assistant_id"].as_str();
        let mut ids: Vec<&str> = items(&v["assistant_ids"])
            .filter_map(Value::as_str)
            .collect();
        if ids.is_empty() {
            ids.extend(first);
        }
        let mut chat = Chat {
            id: id.into(),
            name: text(&v["conversation_name"]),
            folder: text(&v["folder"]),
            pinned: v["pinned"] == json!(true),
            project: text(&v["project"]),
            model: text(&v["llm_model"]),
            policy: v["tool_call_policy"].clone(),
            assistants: ids
                .into_iter()
                .filter_map(|id| {
                    let a = details.get(id).copied().unwrap_or(&Value::Null);
                    Some(Member {
                        id: api::id(id).ok()?.into(),
                        name: text(&a["assistant_name"]),
                        icon: icons::in_chat(&a["assistant_icon"]).cloned(),
                        hides_steps: a["hide_tool_outputs"].as_bool(),
                        starters: items(&a["conversation_starters"])
                            .filter_map(prose)
                            .collect(),
                    })
                })
                .collect(),
            turns: turns(&v["history"]),
            finished: !v["finished_at"].is_null(),
            size: 0,
        };
        chat.size = chat.turns.iter().map(Turn::size).sum::<usize>() + 4 * 1024;
        Some(chat)
    }

    pub fn size(&self) -> usize {
        self.size
    }

    /// All answers, each with its turn.
    pub fn answers(&self) -> impl Iterator<Item = (&Turn, &Answer)> {
        let turns = self.turns.iter();
        turns.flat_map(|t| t.answers.iter().map(move |a| (t, a)))
    }

    /// The answer that was written last: the only one that can be running or waiting.
    pub fn last(&self) -> Option<(&Turn, &Answer)> {
        self.answers().max_by_key(|(_, a)| a.at)
    }

    /// The last answer when it alone has no end: the server lets whoever joins hear any that has
    /// none. One that began more than `life` before it doesn't count: it was left behind.
    pub fn open(&self, life: Duration) -> Option<&Answer> {
        let (_, last) = self.last()?;
        let began = |a: &Answer| moment(&json!(a.date));
        let is_old = |a: &Answer| {
            let age = began(last).zip(began(a)).map(|(last, a)| last - a);
            age.is_some_and(|age| age.to_std().is_ok_and(|age| age > life))
        };
        let mut others = self.answers().filter(|(_, a)| a.at != last.at);
        (last.unended && !others.any(|(_, a)| a.unended && !is_old(a))).then_some(last)
    }

    /// Whether an answer is on its way in it.
    pub fn is_running(&self) -> bool {
        self.last().is_some_and(|(_, a)| a.state == State::Running)
    }

    pub fn turn(&self, index: usize) -> Option<&Turn> {
        self.turns.iter().find(|t| t.index == index)
    }

    /// The answer a page means with the number of a turn and the place among its answers. `Answer::at`
    /// is its place on the server.
    pub fn answer(&self, turn: usize, answer: usize) -> Option<&Answer> {
        self.turn(turn)?.answers.get(answer)
    }

    /// The name of one of its assistants, or its id.
    pub fn called(&self, assistant: &str) -> String {
        let one = self.assistants.iter().find(|a| a.id == assistant);
        let name = one.and_then(|a| a.name.clone());
        name.unwrap_or_else(|| assistant.into())
    }
}

// ------------------------------------------------------------------ files

/// The files an entry names, as tokens that may be asked for.
fn files_of(e: &Value) -> Vec<String> {
    let tokens = items(&e["fileNames"]).filter_map(Value::as_str);
    let tokens = tokens.filter(|token| api::file_token(token).is_ok());
    tokens.map(String::from).collect()
}

/// `File` of the design. The token says what the file is; when it can't be read, it is a file.
pub(super) fn file(token: &str) -> Value {
    let (kind, name) = read_token(token).unwrap_or_default();
    let name = parts(&name).map_or(&*name, |(_, plain)| plain);
    let picture = matches!(
        kind.as_str(),
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    );
    json!({
        "file": token,
        "name": text(&json!(name)).unwrap_or_else(|| "File".into()),
        "type": text(&json!(kind)),
        "picture": picture,
    })
}

/// The user's files of a chat: the id in front of each name on the server, and the name behind it.
#[derive(Default)]
pub(super) struct Names(HashMap<String, String>);

impl Names {
    pub fn of(turns: &[Turn]) -> Names {
        let files = turns.iter().flat_map(|turn| &turn.user.files);
        let names = files.filter_map(|token| {
            let (_, name) = read_token(token)?;
            let (id, plain) = parts(&name)?;
            Some((id.into(), plain.into()))
        });
        Names(names.collect())
    }

    /// The text of an answer as the user reads it. The server tells the model the names it has
    /// itself, and the model repeats them. Only for the window: the model and the server hear the
    /// text as it is.
    fn plain<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let (mut plain, mut from) = (String::new(), 0);
        let marks = text.match_indices('_').filter(|_| !self.0.is_empty());
        for (end, _) in marks {
            let start = end.checked_sub(UUID).filter(|start| *start >= from);
            let id = start.and_then(|start| text.get(start..end));
            let name = id.and_then(|id| self.0.get(id));
            if name.is_some_and(|name| text[end + 1..].starts_with(name)) {
                plain.push_str(&text[from..end - UUID]);
                from = end + 1;
            }
        }
        match from {
            0 => Cow::Borrowed(text),
            _ => Cow::Owned(plain + &text[from..]),
        }
    }
}

/// The type and the name in a token, the name as the server has it: base64 of three texts (type,
/// owner, name), each behind its length in characters and a `~`.
fn read_token(token: &str) -> Option<(String, String)> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(token)
        .ok()?;
    let whole = String::from_utf8(bytes).ok()?;
    let mut rest = whole.as_str();
    let mut part = || {
        let (length, behind) = rest.split_once('~')?;
        let length: usize = length.parse().ok()?;
        let part = cut(behind, length);
        rest = &behind[part.len()..];
        Some(part)
    };
    let (kind, _owner, name) = (part()?, part()?, part()?);
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    Some((kind.into(), name.into()))
}

/// The id in front of a file's name on the server, and the name behind it. Connect puts one there,
/// so that no file takes another's place, and the server does with files that assistants make.
/// CodeMie's own window sends the bare name.
fn parts(name: &str) -> Option<(&str, &str)> {
    name.split_once('_').filter(|(id, _)| is_uuid(id))
}

/// The length of an id.
const UUID: usize = 36;

fn is_uuid(text: &str) -> bool {
    let dash = |at: usize| matches!(at, 8 | 13 | 18 | 23);
    text.len() == UUID
        && text.bytes().enumerate().all(|(at, b)| {
            if dash(at) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

#[cfg(test)]
mod tests;
