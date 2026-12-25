//! An answer while CodeMie gives it.
//!
//! What arrives is JSON objects back to back, cut anywhere (`Splitter`). Each says a little more
//! about one step or about the text. Connect keeps no list of them, only what they add up to
//! (`Live`): the text with an `epoch` that grows whenever what was said is replaced, and the steps
//! with the version at which each last changed. So a page that asks for what is new gets just that,
//! however long the answer is, and one that lost everything asks from the start.
//!
//! The server rarely sends the text as such. It comes as steps named “… Thoughts”, one for each time
//! the model speaks, and once in full at the end. The newest of those steps is the text; when
//! something else follows it, it was a remark and becomes a step.
use super::history::{fitting, settle, Answer, State, Step};
use super::*;
use std::collections::BTreeMap;

/// The longest single object of a stream, in bytes.
const VALUE: usize = 8 * 1024 * 1024;
/// The longest text of an answer, and the most one answer may take in memory, in bytes.
pub(super) const TEXT: usize = 4 * 1024 * 1024;
pub(super) const SIZE: usize = 32 * 1024 * 1024;
/// The most of its steps that a page gets at once, in bytes of JSON: the text and the whole turn can
/// come with them.
const STEPS: usize = 3 * 1024 * 1024;

// ------------------------------------------------------------------ objects back to back

/// Finds the JSON values in bytes that arrive in pieces.
#[derive(Default)]
pub(super) struct Splitter {
    /// The value that isn't whole yet.
    tail: Vec<u8>,
    /// How much of it was looked at, and what that says about the next byte.
    seen: usize,
    inside: Inside,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Inside {
    /// Between two values.
    #[default]
    Nothing,
    /// In an object or array, so many levels deep; in a string there; behind a `\` in that.
    Nested(usize),
    Text(usize),
    Escape(usize),
    /// A number or a word: it ends where something else begins.
    Bare,
}

impl Splitter {
    /// The values that are whole now, and why nothing more can be read after them.
    pub fn read(&mut self, bytes: &[u8]) -> (Vec<Value>, Option<Fail>) {
        let mut values = Vec::new();
        let broke = self.find(bytes, &mut values).err();
        (values, broke)
    }

    fn find(&mut self, bytes: &[u8], values: &mut Vec<Value>) -> Result<(), Fail> {
        self.tail.extend_from_slice(bytes);
        let mut start = 0;
        while let Some(&b) = self.tail.get(self.seen) {
            if self.inside == Inside::Nothing && !may_begin(b) {
                return Err(Fail::of("server"));
            }
            // Whether the value ends before this byte, or with it.
            let (before, with) = self.look(b);
            if before {
                values.push(self.value(start, self.seen)?);
                start = self.seen;
                continue;
            }
            self.seen += 1;
            if with {
                values.push(self.value(start, self.seen)?);
                start = self.seen;
            } else if self.inside == Inside::Nothing {
                start = self.seen;
            }
        }
        self.tail.drain(..start);
        self.seen -= start;
        match self.tail.len() > VALUE {
            true => Err(Fail::of("limit")),
            false => Ok(()),
        }
    }

    /// How much of a value waits for its end.
    pub fn waiting(&self) -> usize {
        self.tail.len()
    }

    fn look(&mut self, b: u8) -> (bool, bool) {
        use Inside::*;
        let ends;
        (self.inside, ends) = match (self.inside, b) {
            (Nothing, b' ' | b'\n' | b'\r' | b'\t') => (Nothing, false),
            (Nothing, b'{' | b'[') => (Nested(1), false),
            (Nothing, b'"') => (Text(0), false),
            (Nothing, _) => (Bare, false),
            (Bare, b' ' | b'\n' | b'\r' | b'\t' | b'{' | b'[' | b'"') => {
                self.inside = Nothing;
                return (true, false);
            }
            (Bare, _) => (Bare, false),
            (Nested(n), b'{' | b'[') => (Nested(n + 1), false),
            (Nested(1), b'}' | b']') => (Nothing, true),
            (Nested(n), b'}' | b']') => (Nested(n - 1), false),
            (Nested(n), b'"') => (Text(n), false),
            (Nested(n), _) => (Nested(n), false),
            (Text(n), b'\\') => (Escape(n), false),
            (Text(0), b'"') => (Nothing, true),
            (Text(n), b'"') => (Nested(n), false),
            (Text(n) | Escape(n), _) => (Text(n), false),
        };
        (false, ends)
    }

    fn value(&self, start: usize, end: usize) -> Result<Value, Fail> {
        if end - start > VALUE {
            return Err(Fail::of("limit"));
        }
        serde_json::from_slice(&self.tail[start..end]).map_err(|_| Fail::of("server"))
    }
}

/// Whether a JSON value can begin with this, or it stands between two.
fn may_begin(b: u8) -> bool {
    b.is_ascii_digit() || b" \n\r\t{[\"-tfn".contains(&b)
}

// ------------------------------------------------------------------ text by JavaScript's positions

/// How far apart the marks of a `Text` are.
const APART: usize = 1024;

/// A text that is only added to, whose positions count UTF-16 units as a page does.
#[derive(Default)]
struct Text {
    said: String,
    length: usize,
    /// For each multiple of `APART`, the last beginning of a character up to it: in bytes, and in
    /// units.
    marks: Vec<(usize, usize)>,
}

impl Text {
    fn push(&mut self, more: &str) {
        for (at, ch) in more.char_indices() {
            while self.marks.len() * APART < self.length + ch.len_utf16() {
                self.marks.push((self.said.len() + at, self.length));
            }
            self.length += ch.len_utf16();
        }
        self.said.push_str(more);
    }

    /// What follows `position`, and where that begins: at the end when it is beyond that, and in
    /// front of a pair of surrogates when it is between them.
    fn from(&self, position: usize) -> (usize, &str) {
        if position >= self.length {
            return (self.length, "");
        }
        let (start, mut units) = self.marks[position / APART];
        let rest = &self.said[start..];
        for (at, ch) in rest.char_indices() {
            if units + ch.len_utf16() > position {
                return (units, &rest[at..]);
            }
            units += ch.len_utf16();
        }
        (self.length, "")
    }
}

// ------------------------------------------------------------------ the answer

/// Where the live text comes from.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Nothing,
    /// The text itself, piece by piece.
    Pieces,
    /// The words of this step.
    Step(usize),
}

struct Known {
    step: Step,
    /// The page knows it. Words that may still turn out to be the answer aren't a step yet.
    shown: bool,
    /// It was read from the stored chat, or decided on: the next thing the server says about it
    /// replaces its words.
    stale: bool,
    version: u64,
}

/// How a stream ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Ended {
    /// Some tool calls wait for the user.
    Waiting,
    /// The server said that the answer is over.
    Closed,
    /// It just stopped. Only the stored chat knows why.
    Unsaid,
}

pub(super) struct Live {
    version: u64,
    epoch: u64,
    text: Text,
    source: Source,
    steps: Vec<Known>,
    places: HashMap<String, usize>,
    /// The shown steps by the version at which they last changed.
    changed: BTreeMap<u64, usize>,
    state: State,
    error: Option<Fail>,
    turn: Option<Value>,
    closed: bool,
    /// Some call waited for the user, or was decided on.
    asked: bool,
    /// A tool ran before that, in a body that Connect opened itself.
    ran: bool,
    /// The server said that it went well.
    good: bool,
    seconds: Option<Value>,
    cost: Option<Value>,
    /// The bytes of the steps, and of what isn't whole yet.
    size: usize,
    tail: usize,
    /// What the bodies said that Connect opened itself, once it has joined an answer: what comes
    /// there is shown, and nobody can say that it is of the same one.
    own: Option<Box<Live>>,
}

impl Default for Live {
    fn default() -> Live {
        Live {
            version: 1,
            epoch: 1,
            text: Text::default(),
            source: Source::Nothing,
            steps: Vec::new(),
            places: HashMap::new(),
            changed: BTreeMap::new(),
            state: State::Running,
            error: None,
            turn: None,
            closed: false,
            asked: false,
            ran: false,
            good: false,
            seconds: None,
            cost: None,
            size: 0,
            tail: 0,
            own: None,
        }
    }
}

impl Live {
    /// Begins with what the stored chat has of the answer. The server may say all of it again, or
    /// only what comes now.
    pub fn stored(answer: &Answer) -> Live {
        let mut live = Live::default();
        live.begin_with(answer);
        live
    }

    /// Begins once more with what the stored chat has, for a page that has read more already.
    pub fn restart(&mut self, answer: &Answer) {
        *self = Live {
            version: self.version + 1,
            epoch: self.epoch + 1,
            ..Live::default()
        };
        self.begin_with(answer);
    }

    /// The same for who joins the answer: all of it is said once more.
    pub fn join(&mut self, answer: &Answer) {
        let (version, epoch) = (self.version, self.epoch);
        let mut before = std::mem::take(self);
        let own = before.own.take().unwrap_or_else(|| Box::new(before));
        (self.version, self.epoch) = (version, epoch);
        self.restart(answer);
        self.own = Some(own);
    }

    /// The server has it waiting for the user like this.
    pub fn pauses(&mut self, answer: &Answer) {
        let calls = answer.waiting().map(|step| &step.id);
        if self.own.is_some() || !self.waiting().iter().eq(calls) {
            let state = self.state;
            self.restart(answer);
            self.state = state;
        }
    }

    /// What Connect heard for certain of this answer.
    fn heard(&self) -> &Live {
        self.own.as_deref().unwrap_or(self)
    }

    fn begin_with(&mut self, answer: &Answer) {
        // What ran before that is nothing Connect could have stopped.
        self.asked = true;
        for step in &answer.steps {
            let at = self.add(step.clone());
            self.steps[at].stale = true;
            self.show(at);
        }
        self.text.push(&answer.text);
        self.state = match answer.state {
            State::Waiting => State::Waiting,
            _ => State::Running,
        };
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// What the server says next.
    pub fn apply(&mut self, chunk: &Value) {
        if self.state.is_over() {
            return;
        }
        if chunk["thought"].is_object() {
            self.think(&chunk["thought"], None);
        }
        if let Some(more) = chunk["generated_chunk"].as_str().filter(|t| !t.is_empty()) {
            self.fold();
            if self.source != Source::Pieces {
                self.source = Source::Pieces;
                self.replace("");
            }
            self.text.push(more);
            self.version += 1;
        }
        let waits = chunk["thought"]["interrupted"] == json!(true);
        if let Some(code) = chunk["execution_error"].as_str().filter(|c| !c.is_empty()) {
            self.error = Some(failed(code));
        }
        // Each waiting call comes with `last` too.
        if chunk["last"] == json!(true) && !waits {
            self.close(chunk);
        }
    }

    /// One that says `last`. There can be several.
    fn close(&mut self, chunk: &Value) {
        self.closed = true;
        self.good = chunk["success"] == json!(true);
        let said = chunk["generated"].as_str().unwrap_or_default();
        match &chunk["success"] {
            Value::Bool(true) => self.error = None,
            Value::Bool(false) if self.error.is_none() => {
                self.error = Some(failed(
                    chunk["agent_error"]["error_code"]
                        .as_str()
                        .unwrap_or_default(),
                ));
            }
            // A check for security says so in a step only.
            Value::Null if said.is_empty() && chunk["thought"]["error"] == json!(true) => {
                self.error = Some(failed("guardrails"));
            }
            _ => {}
        }
        // After a failure this can be the reason once more, which isn't an answer.
        let why = chunk["agent_error"]["message"].as_str().unwrap_or_default();
        let is_why = self.error.is_some() && said.trim() == why.trim();
        if !said.trim().is_empty() && !is_why {
            // Whatever comes now, this is the answer and no remark.
            self.source = Source::Pieces;
            if said != self.text.said {
                self.replace(said);
            }
        }
        for (field, kept) in [
            ("time_elapsed", &mut self.seconds),
            ("money_spent", &mut self.cost),
        ] {
            if let Some(figure) = figure(&chunk[field]) {
                *kept = Some(figure.clone());
            }
        }
        self.version += 1;
    }

    /// What a step says, and those under it.
    fn think(&mut self, t: &Value, parent: Option<&str>) {
        self.asked |= t["interrupted"] == json!(true);
        self.ran |= !self.asked && has_run(t);
        let known = t["id"].as_str().and_then(|id| self.places.get(id).copied());
        let at = known.or_else(|| {
            let above = parent.or_else(|| t["parent_id"].as_str());
            let above = above.filter(|p| self.places.contains_key(*p));
            let mut step = Step::of(t, above)?;
            // Its words are added below, as those of one that is known.
            step.output.clear();
            step.over.1 = false;
            Some(self.add(step))
        });
        let id = at.map(|at| {
            self.hear(at, t);
            self.steps[at].step.id.clone()
        });
        // One without an id isn't shown; those under it are.
        for child in items(&t["children"]) {
            self.think(child, id.as_deref().or(parent));
        }
    }

    fn add(&mut self, step: Step) -> usize {
        let at = self.steps.len();
        self.places.insert(step.id.clone(), at);
        self.size += step.size();
        self.steps.push(Known {
            step,
            shown: false,
            stale: false,
            version: 0,
        });
        at
    }

    fn hear(&mut self, at: usize, t: &Value) {
        let known = &mut self.steps[at];
        let before = known.step.size();
        if std::mem::take(&mut known.stale) {
            known.step.output.clear();
            known.step.over.1 = false;
        }
        known.step.take(t);
        let (step, shown) = (&mut known.step, known.shown);
        let top = step.parent.is_none();
        // The model speaks to the user, and nothing says yet that this isn't the answer.
        if step.is_text && top && !shown && self.source != Source::Pieces {
            // All of it, however long: only a step is cut.
            let more = t["message"].as_str().unwrap_or_default();
            step.output.clear();
            step.over.1 = false;
            let after = step.size();
            self.size = self.size + after - before;
            if !more.is_empty() {
                if self.source != Source::Step(at) {
                    self.fold();
                    self.source = Source::Step(at);
                }
                self.text.push(more);
                self.version += 1;
            }
            return;
        }
        let blank = step.is_text && step.output.trim().is_empty();
        let after = step.size();
        self.size = self.size + after - before;
        if blank && !shown {
            return;
        }
        if top && !shown {
            // Something else happens: what was said before it is a remark.
            self.fold();
        }
        self.show(at);
    }

    /// Makes the words of a step that were the live text a remark among the steps.
    fn fold(&mut self) {
        let Source::Step(at) = self.source else {
            return;
        };
        self.source = Source::Nothing;
        let said = std::mem::take(&mut self.text).said;
        if !said.trim().is_empty() {
            let step = &mut self.steps[at].step;
            step.add(&said);
            self.size += step.output.len();
            self.show(at);
        }
        self.epoch += 1;
        self.version += 1;
    }

    /// Tells the page about a step, or that it changed.
    fn show(&mut self, at: usize) {
        self.version += 1;
        let known = &mut self.steps[at];
        self.changed.remove(&known.version);
        known.shown = true;
        known.version = self.version;
        self.changed.insert(self.version, at);
    }

    /// Another text in place of all that was said.
    fn replace(&mut self, text: &str) {
        if self.text.length > 0 {
            self.epoch += 1;
        }
        self.text = Text::default();
        self.text.push(text);
        self.version += 1;
    }

    /// Whether it is more than Connect keeps, so that it can't go on here.
    pub fn over(&self) -> bool {
        let before = self.own.as_ref().map_or(0, |own| own.size());
        self.text.said.len() > TEXT || self.size() - before > SIZE
    }

    pub fn size(&self) -> usize {
        let own = self.own.as_ref().map_or(0, |own| own.size());
        self.size + self.text.said.len() + self.tail + own
    }

    /// So many bytes wait for the rest of what they say.
    pub fn holds(&mut self, tail: usize) {
        self.tail = tail;
    }

    /// The body is over.
    pub fn ended(&self) -> Ended {
        if !self.waiting().is_empty() {
            Ended::Waiting
        } else if self.closed {
            Ended::Closed
        } else {
            Ended::Unsaid
        }
    }

    /// Whether a tool ran before anybody was asked about one.
    pub fn ran_unasked(&self) -> bool {
        self.ran
    }

    /// Whether the server said that it went well, not just that it is over.
    pub fn is_good(&self) -> bool {
        self.heard().good
    }

    pub fn error(&self) -> Option<&Fail> {
        self.heard().error.as_ref()
    }

    /// Nothing more comes until the user decides.
    pub fn wait(&mut self) {
        self.state = State::Waiting;
        // Until now the page heard that they run (`Step::within`).
        for at in 0..self.steps.len() {
            let known = &self.steps[at];
            if known.shown && known.step.state == State::Waiting {
                self.show(at);
            }
        }
        self.version += 1;
    }

    /// The user decided on the calls that wait: `allowed` may run, the others don't.
    pub fn decide(&mut self, allowed: &dyn Fn(&str) -> bool) {
        for at in 0..self.steps.len() {
            let known = &mut self.steps[at];
            if known.step.state == State::Waiting {
                let yes = allowed(&known.step.id);
                known.step.state = if yes { State::Running } else { State::Denied };
                known.stale = yes;
                self.show(at);
            }
        }
        self.state = State::Running;
        self.closed = false;
        self.asked = true;
        self.version += 1;
    }

    /// The answer is over, one way or another: `answer` is all of it, and `turn` what the page
    /// keeps.
    pub fn finish(&mut self, answer: &Answer, turn: Value) {
        if self.own.is_some() {
            self.restart(answer);
        }
        let (state, error) = (answer.state, answer.error.clone());
        for at in 0..self.steps.len() {
            let state = self.steps[at].step.state;
            settle(std::slice::from_mut(&mut self.steps[at].step), false);
            if self.steps[at].shown && self.steps[at].step.state != state {
                self.show(at);
            }
        }
        self.state = state;
        self.error = error;
        self.size += weight(&turn);
        self.tail = 0;
        self.turn = Some(turn);
        self.version += 1;
    }

    /// The ids of the calls that wait for the user.
    pub fn waiting(&self) -> Vec<String> {
        let waits = self.steps.iter().filter(|k| k.step.state == State::Waiting);
        waits.map(|k| k.step.id.clone()).collect()
    }

    /// One of its steps, with all that is kept of it.
    pub fn step(&self, id: &str) -> Option<&Step> {
        let known = &self.steps[*self.places.get(id)?];
        known.shown.then_some(&known.step)
    }

    /// The answer as far as it is known here, for a page when the server has none.
    pub fn answer(&self, state: State, begun: Answer) -> Answer {
        let own = self.heard();
        let shown = own.steps.iter().filter(|k| k.shown);
        let mut steps: Vec<Step> = shown.map(|k| k.step.clone()).collect();
        if state.is_over() {
            settle(&mut steps, false);
        }
        Answer {
            text: own.text.said.clone(),
            steps,
            state,
            seconds: own.seconds.clone(),
            cost: own.cost.clone(),
            ..begun
        }
    }

    /// What a page doesn't have yet that knows the version `after`, and `length` units of the text of
    /// `epoch`. `after: 0` gives everything.
    pub fn since(&self, after: u64, epoch: u64, length: usize) -> Value {
        // A version from the future is of something else.
        let after = if after > self.version { 0 } else { after };
        let known = if after > 0 && epoch == self.epoch {
            length
        } else {
            0
        };
        let (from, text) = self.text.from(known);
        let mut steps: Vec<usize> = self.changed.range(after + 1..).map(|(_, at)| *at).collect();
        steps.sort_unstable();
        let steps = fitting(STEPS, |cut| {
            let steps = steps.iter().map(|at| &self.steps[*at].step);
            let waits = self.state == State::Waiting;
            steps.map(|step| step.within(waits, cut.step)).collect()
        });
        let error = self.error.as_ref().filter(|_| self.state.is_over());
        json!({
            "version": self.version,
            "epoch": self.epoch,
            "from": from,
            "text": text,
            "steps": steps,
            "state": self.state.word(),
            "error": error.map(|f| json!({"code": f.code, "message": f.message})),
            "turn": self.turn,
        })
    }
}

/// Whether a step says that a tool has run. The server says these two words of a tool's result
/// only: not of the model's own words, a call that waits, or one that was refused.
fn has_run(t: &Value) -> bool {
    let yes = |field: &str| t[field] == json!(true);
    matches!(t["event_type"].as_str(), Some("tool_end" | "tool_error"))
        && t["in_progress"] == json!(false)
        && !yes("aborted")
        && !yes("interrupted")
}

/// Roughly what a value takes in memory, in bytes.
fn weight(v: &Value) -> usize {
    let inside = match v {
        Value::String(text) => text.len(),
        Value::Array(all) => all.iter().map(weight).sum(),
        Value::Object(all) => all.iter().map(|(k, v)| 32 + k.len() + weight(v)).sum(),
        _ => 0,
    };
    std::mem::size_of::<Value>() + inside
}

/// Why an answer failed, by the server's code for it. The server's own words can hold anything an
/// inner service answered, an address or a key too, so they stay here.
pub(super) fn failed(code: &str) -> Fail {
    let is = |part: &str| code.contains(part);
    if is("timeout") {
        Fail::new("slow", "This answer took CodeMie too long. Try again")
    } else if is("budget") {
        Fail::new("limit", "The budget for this is used up")
    } else if is("rate_limited") || is("tpm_limit") || is("rpm_limit") {
        Fail::new(
            "limit",
            "The model has too much to do now. Try again in a minute",
        )
    } else if is("token_limit") || is("context_length") {
        Fail::new(
            "limit",
            "This is too much text for the model. Start a new chat, or ask for less",
        )
    } else if is("guardrails") || is("content_policy") {
        Fail::new(
            "permission",
            "The rules of your CodeMie server don’t allow this",
        )
    } else if is("authentication") || is("authorization") || is("permission") {
        Fail::new(
            "permission",
            "CodeMie isn’t allowed to use something this answer needs",
        )
    } else if is("unavailable") || is("network") {
        Fail::new("server", "CodeMie couldn’t reach the model. Try again")
    } else if is("empty_answer") {
        Fail::new("server", "The model gave no answer. Try again")
    } else {
        Fail::new("server", "CodeMie couldn’t finish this answer. Try again")
    }
}

#[cfg(test)]
mod tests;
