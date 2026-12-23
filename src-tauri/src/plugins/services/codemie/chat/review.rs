//! The calls of a chat that wait for the user, and what becomes of them.
//!
//! What a dialog shows is the server's stored pause, read for it. A yes is worth exactly the calls
//! that were shown: with the chat reserved everything is read once more, and when a call, its
//! arguments or what the yes rests on changed, it is asked again. All calls of a pause are decided
//! on at once, those the user didn't pick with a no.
use super::super::catalog::Applied;
use super::super::stream::Live;
use super::streams::{About, Slot, Stream};
use super::tools::{ask, goes_on, wanted, Choice, Go, Question, Sent, Where};
use super::*;
use reqwest::Response;
use std::collections::HashSet;

/// The most calls that are looked at in one dialog.
const CALLS: usize = 50;
/// How much of a call's arguments is shown before it is opened: characters and lines.
const PART: (usize, usize) = (2000, 30);

/// A call that waits, as the stored chat has it.
#[derive(Clone, Debug, PartialEq)]
struct Waits {
    id: String,
    tool: String,
    /// The server gives no name of the tool itself, only what it shows for it.
    label: bool,
    assistant: String,
    input: String,
    /// More than Connect keeps, so nobody can see what it would do.
    too_long: bool,
}

impl Waits {
    /// The server doesn't say what it would do. A call without arguments has `{}`.
    fn is_missing(&self) -> bool {
        self.input.trim().is_empty()
    }

    /// It starts a script in the workspace: by the tool's name, or by what is shown for it.
    fn is_script(&self) -> bool {
        let letters = self.tool.chars().filter(char::is_ascii_alphanumeric);
        let name: String = letters.map(|ch| ch.to_ascii_lowercase()).collect();
        name.contains("executeworkspacescript")
    }
}

/// The calls of a chat that wait for the user: read from the server, nothing of it from a plugin
/// or from the answer that was heard.
pub(super) struct Pause {
    chat: String,
    name: Option<String>,
    under: u64,
    /// The assistant whose answer it is, and its name.
    assistant: String,
    called: String,
    /// The question with the answers before this one; the answer, and its place.
    turn: Turn,
    answer: Answer,
    from: usize,
    calls: Vec<Waits>,
}

fn nothing() -> Fail {
    Fail::new("not_found", "Nothing waits for you in this chat any more")
}

impl Pause {
    /// `not_found` when nothing waits.
    pub fn of(chat: &Chat, under: u64) -> Result<Pause, Fail> {
        let (turn, answer) = chat.last().ok_or_else(nothing)?;
        let from = answer.at.ok_or_else(nothing)?;
        let assistant = answer
            .assistant
            .as_ref()
            .or(chat.assistants.first().map(|a| &a.id));
        let assistant = assistant.ok_or_else(nothing)?;
        let called = chat.called(assistant);
        // Whose call it is: the nearest helper above it.
        let of = |step: &history::Step| {
            let mut above = step.parent.as_deref();
            for _ in 0..answer.steps.len() {
                let Some(up) = answer.steps.iter().find(|s| Some(s.id.as_str()) == above) else {
                    break;
                };
                if up.is_helper {
                    return up
                        .name
                        .clone()
                        .unwrap_or_else(|| "A helper without a name".into());
                }
                above = up.parent.as_deref();
            }
            called.clone()
        };
        let calls: Vec<Waits> = answer
            .waiting()
            .map(|step| Waits {
                id: step.id.clone(),
                tool: step
                    .tool
                    .clone()
                    .or_else(|| step.name.clone())
                    .unwrap_or_else(|| "A tool without a name".into()),
                label: step.tool.is_none(),
                assistant: of(step),
                input: step.input.clone().unwrap_or_default(),
                too_long: step.over.0,
            })
            .collect();
        if calls.is_empty() {
            return Err(nothing());
        }
        let ids: HashSet<&str> = calls.iter().map(|call| call.id.as_str()).collect();
        if ids.len() < calls.len() {
            // A yes to one of them would be one to another.
            return Err(Fail::of("server"));
        }
        let mut turn = turn.clone();
        turn.answers.pop();
        Ok(Pause {
            chat: chat.id.clone(),
            name: chat.name.clone(),
            under,
            assistant: assistant.clone(),
            called,
            answer: answer.clone(),
            turn,
            from,
            calls,
        })
    }

    /// Reads it now. Streams that wait for what was decided already end with this.
    async fn read(c: &Codemie, chat: &str, under: u64) -> Result<(Arc<Chat>, Pause), Fail> {
        let began = Instant::now();
        let chat = super::read(c, api::id(chat)?, under).await?;
        streams::agree(c, &chat, under, began).await;
        let pause = Pause::of(&chat, under)?;
        if c.held().chats.tools.is_stopped(&chat) {
            return Err(nothing());
        }
        Ok((chat, pause))
    }

    fn is_same(&self, other: &Pause) -> bool {
        let of = |p: &Pause| (p.under, p.from, p.turn.index);
        of(self) == of(other) && self.assistant == other.assistant && self.calls == other.calls
    }

    /// The last look before a decision: whether the same calls wait, and `chat` wants what it did.
    async fn is_still(&self, c: &Codemie, chat: &Chat) -> Result<bool, Fail> {
        let end = super::head(c, &self.chat, self.under).await?;
        let now = Pause::of(&end, self.under);
        let same = now.is_ok_and(|p| p.assistant == self.assistant && p.calls == self.calls);
        Ok(same && end.policy == chat.policy && end.model == chat.model)
    }

    /// Fails when the user stopped this since it was begun (`slot`), or the account changed. After a
    /// stop nobody decides on these calls any more, as when it comes while they wait.
    async fn is_wanted(&self, s: &Arc<Services>, slot: &Slot<'_>) -> Result<(), Fail> {
        let Err(f) = slot.still() else {
            return Ok(());
        };
        if slot.is_stopped() {
            let ids = self.calls.iter().map(|call| call.id.clone()).collect();
            let mut going = Vec::new();
            s.codemie.held_under(self.under, |held| {
                held.chats.tools.stop(&self.chat, (Some(self.from), ids));
                going = held.chats.streams.going_in(&self.chat);
            });
            send::end_pause(s, &going).await;
        }
        Err(f)
    }

    /// Sends the decisions on all its calls at once, and gives the answer that goes on.
    async fn decide(&self, c: &Codemie, allowed: &HashSet<&str>) -> Result<Response, Fail> {
        let decisions = self.calls.iter().map(|call| {
            let action = if allowed.contains(call.id.as_str()) {
                "allow"
            } else {
                "deny"
            };
            json!({"thought_id": call.id, "action": action})
        });
        let decisions: Vec<Value> = decisions.collect();
        let path = [
            "v1",
            "assistants",
            &self.assistant,
            "model",
            "tool-call",
            "resume",
        ];
        let call = Call {
            under: Some(self.under),
            body: Some(json!({
                "conversation_id": self.chat, "decisions": decisions, "stream": true,
            })),
            timeout: send::BEGIN,
            ..Call::new(Method::POST, &path)
        };
        c.open(call).await.map_err(|f| match f.code {
            // Somebody else decided, or other calls wait now: the chat has to be read again.
            "busy" | "not_found" => {
                Fail::new("not_found", "These calls don't wait for you any more")
            }
            _ => f,
        })
    }
}

/// What a yes to a pause rests on besides its calls.
#[derive(Debug)]
struct Terms {
    /// The user may let the later calls run too.
    whole: bool,
    /// A script that is started here can use the assistant's other tools, and nobody is asked.
    scripts: bool,
    /// Tools that run unasked once the answer goes on.
    unasked: Option<Question>,
    /// What the assistant's author wants.
    own: Policy,
}

impl Terms {
    async fn read(c: &Codemie, who: &Caller, chat: &Chat, pause: &Pause) -> Result<Terms, Fail> {
        let stream = {
            let held = c.held();
            held.chats.streams.going(&who.p.id, &pause.chat)
        };
        let sent = stream.and_then(|s| s.sent_at(pause.from));
        let tree = tree(c, &pause.assistant, pause.under, models(&sent, chat)).await?;
        let own = tree.own();
        let now = wanted(c, &who.p.id, pause.under, Some(chat), &pause.assistant, own);
        let scripts = tree.has_script_tools() && pause.calls.iter().any(Waits::is_script);
        let alone = |sent: &Sent| goes_on_alone(&tree, sent, now);
        let whole = !scripts && sent.as_ref().is_some_and(alone);
        let at = Where {
            who,
            assistant: &pause.assistant,
            tree: &tree,
            chat: Some(&pause.chat),
            under: pause.under,
        };
        let unasked = goes_on(c, at, pause.from, sent.as_ref(), now).await?;
        Ok(Terms {
            whole,
            scripts,
            unasked,
            own,
        })
    }

    fn is_same(&self, other: &Terms) -> bool {
        let key = |t: &Terms| t.unasked.as_ref().map(|q| q.key.clone());
        let of = |t: &Terms| (t.whole, t.scripts, key(t));
        of(self) == of(other)
    }
}

/// The models an answer goes on with: the message's, else what the chat has now.
fn models<'a>(sent: &'a Option<Sent>, chat: &'a Chat) -> [Option<&'a str>; 2] {
    let sent = sent.as_ref().and_then(|sent| sent.model.as_deref());
    [sent, chat.model.as_deref()]
}

/// Whether only Connect's own “ask me for unknown tools” is why the calls of an answer wait, so
/// that the user can let all of them run at once. `now`: what is wanted for the next message.
fn goes_on_alone(tree: &Tree, sent: &Sent, now: Policy) -> bool {
    let Applied { policy, floor, .. } = tree.applied(Policy::Smart);
    (sent.policy, sent.ask) == (Policy::Smart, false)
        && (policy, floor) == (Policy::Smart, Policy::Auto)
        && now <= Policy::Smart
}

/// The dialog about the calls that wait.
pub(in super::super) struct Review {
    pause: Pause,
    terms: Terms,
    /// The long calls the user looked at in full.
    opened: Mutex<HashSet<usize>>,
}

/// The first lines of a call's arguments, and whether there are more.
fn part(input: &str) -> (&str, bool) {
    let lines = input.match_indices('\n').nth(PART.1 - 1);
    let short = cut(lines.map_or(input, |(end, _)| &input[..end]), PART.0);
    (short, short.len() < input.len())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Look {
    call: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Allow {
    allow: Vec<usize>,
    #[serde(default)]
    whole: bool,
}

impl Review {
    /// `again`: where the dialog before this one was, and what its answer had reserved.
    async fn ask(
        s: &Arc<Services>,
        who: &Caller,
        again: Option<(&Place<'_>, &Slot<'_>)>,
        (chat, pause): (Arc<Chat>, Pause),
        terms: Option<Terms>,
    ) -> Result<Reply, Fail> {
        let c = &s.codemie;
        if pause.calls.len() > CALLS {
            return Err(Fail::new(
                "limit",
                "More tool calls wait here than Connect can show. Refuse them, or decide in CodeMie",
            ));
        }
        let terms = match terms {
            Some(terms) => terms,
            None => Terms::read(c, who, &chat, &pause).await?,
        };
        if let Some((_, slot)) = again {
            pause.is_wanted(s, slot).await?;
        }
        let calls = pause.calls.iter().enumerate().map(|(n, call)| {
            let (input, is_cut) = part(&call.input);
            json!({
                "call": n, "tool": call.tool, "label": call.label, "assistant": call.assistant,
                "input": input, "cut": is_cut, "tooLong": call.too_long,
                "missing": call.is_missing(), "script": terms.scripts && call.is_script(),
            })
        });
        let calls: Vec<Value> = calls.collect();
        let facts = json!({
            "plugin": who.p.name, "chat": pause.name, "assistant": pause.called, "calls": calls,
            "whole": terms.whole,
            "unasked": terms.unasked.as_ref().map(Question::lines),
        });
        let review = Review {
            pause,
            terms,
            opened: Mutex::default(),
        };
        ask(
            c,
            who,
            again.map(|(place, _)| place),
            "tools",
            facts,
            Then::Review(Box::new(review)),
        )
    }

    /// `peek {call}`: all its arguments, which counts as looking at them.
    pub fn open(&self, ask: Value) -> Result<Value, Fail> {
        let Look { call } = arguments("tools", ask)?;
        let one = self.pause.calls.get(call).ok_or_else(|| Fail::of("bad"))?;
        lock(&self.opened).insert(call);
        Ok(json!({ "input": one.input }))
    }

    /// The ids of the calls the user allowed, when that is something they could.
    fn allowed(&self, choice: &Allow) -> Result<HashSet<&str>, Fail> {
        let opened = lock(&self.opened);
        let mut allowed = HashSet::new();
        for n in &choice.allow {
            let call = self.pause.calls.get(*n).ok_or_else(|| Fail::of("bad"))?;
            let unseen = part(&call.input).1 && !opened.contains(n);
            if call.too_long || call.is_missing() || unseen || !allowed.insert(call.id.as_str()) {
                return Err(Fail::of("bad"));
            }
        }
        let all = allowed.len() == self.pause.calls.len();
        if choice.whole && !(self.terms.whole && all) {
            return Err(Fail::of("bad"));
        }
        Ok(allowed)
    }

    pub async fn answered(
        self,
        s: &Arc<Services>,
        who: &Caller,
        place: &Place<'_>,
        choice: Value,
    ) -> Result<Reply, Fail> {
        if choice.is_null() {
            return Err(Fail::of("cancelled"));
        }
        let choice: Allow = arguments("tools", choice)?;
        let allowed = self.allowed(&choice)?;
        let c = &s.codemie;
        // The yes was for the calls that were shown, as this account. From here on nobody else
        // decides or sends there.
        let slot = c.take_place(Some(&self.pause.chat), self.pause.under)?;
        let (chat, now) = Pause::read(c, &self.pause.chat, self.pause.under).await?;
        let terms = Terms::read(c, who, &chat, &now).await?;
        if !now.is_same(&self.pause) || !terms.is_same(&self.terms) {
            return Review::ask(s, who, Some((place, &slot)), (chat, now), Some(terms)).await;
        }
        if !now.is_still(c, &chat).await? {
            let found = Pause::read(c, &now.chat, now.under).await?;
            return Review::ask(s, who, Some((place, &slot)), found, None).await;
        }
        place.free();
        let whole = choice.whole.then(|| Choice {
            plugin: who.p.id.clone(),
            chat: now.chat.clone(),
            assistant: now.assistant.clone(),
            policy: Policy::Auto,
            over: (strictly(&chat.policy), terms.own),
        });
        let stream = go_on(s, who, slot, &now, &allowed, whole).await?;
        Ok(Reply::Value(json!({ "stream": stream.id })))
    }
}

/// `chat.review`.
pub(super) async fn review(s: &Arc<Services>, who: &Caller, chat: String) -> Result<Reply, Fail> {
    let c = &s.codemie;
    let under = c.session()?.generation;
    if c.held().chats.streams.is_answering(&chat) {
        return Err(Fail::of("busy"));
    }
    let found = Pause::read(c, &chat, under).await?;
    Review::ask(s, who, None, found, None).await
}

/// `chat.deny`.
pub(super) async fn deny(s: &Arc<Services>, who: &Caller, chat: String) -> Result<Reply, Fail> {
    let under = s.codemie.session()?.generation;
    refuse(s, who, &chat, under, None).await
}

/// Refuses all calls that wait. The assistant goes on without them, so tools that nobody can hold
/// back are asked about first, as before a message.
pub(super) async fn refuse(
    s: &Arc<Services>,
    who: &Caller,
    chat: &str,
    under: u64,
    place: Option<&Place<'_>>,
) -> Result<Reply, Fail> {
    let c = &s.codemie;
    let slot = c.take_place(Some(chat), under)?;
    // Again when something changed while the rest was read.
    for _ in 0..3 {
        let (found, pause) = Pause::read(c, chat, under).await?;
        let terms = Terms::read(c, who, &found, &pause).await?;
        if let Some(question) = terms.unasked {
            pause.is_wanted(s, &slot).await?;
            return question.ask(c, who, place, Go::Deny(pause.chat));
        }
        if !pause.is_still(c, &found).await? {
            continue;
        }
        if let Some(place) = place {
            place.free();
        }
        let stream = go_on(s, who, slot, &pause, &HashSet::new(), None).await?;
        return Ok(Reply::Value(json!({ "stream": stream.id })));
    }
    Err(Fail::of("busy"))
}

/// Sends the decisions on a pause and follows the answer that goes on: with the plugin's stream
/// that came to it, or a new one. `whole`: the user's word on all later calls too.
async fn go_on(
    s: &Arc<Services>,
    who: &Caller,
    slot: Slot<'_>,
    pause: &Pause,
    allowed: &HashSet<&str>,
    whole: Option<Choice>,
) -> Result<Arc<Stream>, Fail> {
    let c = &s.codemie;
    let own = {
        let held = c.held();
        held.chats.streams.going(&who.p.id, &pause.chat)
    };
    let is_new = own.is_none();
    let stream = match own {
        Some(stream) => stream,
        None => {
            let about = About {
                assistant: pause.assistant.clone(),
                asked: pause.answer.asked.clone(),
                turn: pause.turn.clone(),
                from: pause.from,
                sent: None,
            };
            let live = Live::stored(&pause.answer);
            let name = pause.name.clone();
            let stream = Stream::new(who, &pause.chat, name, pause.under, about, live);
            match slot.keep(who, stream, false) {
                Ok(stream) => stream,
                Err(f) => {
                    pause.is_wanted(s, &slot).await?;
                    return Err(f);
                }
            }
        }
    };
    // A stop from before was for something else. One that comes from here on marks the place too.
    stream.stopping(false);
    let decided = match pause.is_wanted(s, &slot).await {
        Ok(()) => pause.decide(c, allowed).await,
        Err(f) => Err(f),
    };
    let response = match decided {
        Ok(response) => response,
        Err(f) => {
            // It waits as before.
            stream.stopping(false);
            if is_new {
                c.drop_stream(&stream);
            }
            return Err(f);
        }
    };
    // Noted before anything more is heard. When that fails, the next calls wait again.
    if let Some(choice) = whole {
        let noted = c.note(
            who,
            pause.under,
            &pause.chat,
            &pause.assistant,
            Some(choice),
        );
        if noted.is_ok() {
            stream.allow_whole();
        }
    }
    stream.change(|live| live.decide(&|id| allowed.contains(id)));
    drop(slot);
    send::follow(s, &stream, send::Begin::Opened(response));
    Ok(stream)
}

/// Lets the calls run at which an answer stopped, when the user said yes to all of its later ones,
/// didn't take that back, and nothing got stricter since. `chat`: as it was stored with this pause.
pub(super) async fn allow_alone(c: &Codemie, stream: &Stream, chat: &Chat) -> Option<Response> {
    let pause = Pause::of(chat, stream.under).ok()?;
    let sent = stream.sent_at(pause.from).filter(|_| stream.is_whole());
    let known = sent.as_ref()?;
    let ids: Vec<String> = pause.calls.iter().map(|call| call.id.clone()).collect();
    let is_its = pause.turn.index == stream.about.turn.index
        && pause.assistant == stream.about.assistant
        && ids == stream.look(Live::waiting);
    let tree = tree(c, &pause.assistant, stream.under, models(&sent, chat));
    let tree = tree.await.ok()?;
    let still = pause.is_still(c, chat).await.ok()?;
    // Nothing is waited for from here on: this is what holds when the decision goes.
    let (plugin, own) = (&stream.plugin, tree.own());
    let now = wanted(c, plugin, stream.under, Some(chat), &pause.assistant, own);
    let scripts = tree.has_script_tools() && pause.calls.iter().any(Waits::is_script);
    let alone = now == Policy::Auto && !scripts && goes_on_alone(&tree, known, now);
    if !is_its || !still || !alone || stream.is_stopping() {
        return None;
    }
    let all: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let response = pause.decide(c, &all).await.ok()?;
    stream.change(|live| live.decide(&|_| true));
    Some(response)
}
