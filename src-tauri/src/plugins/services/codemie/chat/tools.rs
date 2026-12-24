//! Which tools may run in a chat, and the user's choice.
//!
//! Three things a user can say, each in Connect's own dialog:
//!
//! - *These calls may run*: `review` has it.
//! - *All tools may run in this chat with this assistant* (`Choice`), kept in
//!   `<private>/codemie/tools.json` until the account signs out or the plugin goes that asked. It
//!   holds as long as nobody made the chat or the assistant stricter since.
//! - *These tools run without asking* (`Question`), where nobody can hold them back, or more of
//!   them come than the user knew (`Why`). It is kept in memory, for one plugin and one list of
//!   what brings tools. A message that adds less than the one it was about needs no other.
//!
//! Everything else follows from the server's word, read afresh, and where that isn't clear the
//! stricter reading counts.
use super::super::session::{private_file, Held};
use super::*;
use crate::plugins::services::cas::sha_hex;
use crate::plugins::services::settings::write_private;
use std::collections::HashSet;

/// The most chats with a choice, and yeses and stopped pauses that are remembered.
const CHOICES: usize = 500;
const AGREED: usize = 1000;
/// The most lines that say what brings tools.
const LINES: usize = 300;

/// What a message adds to what its assistant has. Each can bring tools.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Adds {
    pub skills: Vec<String>,
    pub sources: Vec<String>,
    pub web: Option<bool>,
    pub code: Option<bool>,
    pub images: Option<bool>,
    /// As tokens.
    pub files: Vec<String>,
}

impl Adds {
    /// Whether a yes to these is one to `now` too, which surely brings nothing more then. The skills
    /// aside: those are in the list of what brings tools.
    fn cover(&self, now: &Adds) -> bool {
        // What isn't said is as the chat or the assistant has it: on at most, but maybe on.
        let switch = |yes: Option<bool>, now: Option<bool>| {
            yes == Some(true) || now == Some(false) || now == yes
        };
        // A message without any gets the assistant's own in their place.
        let sources = match now.sources.is_empty() {
            true => self.sources.is_empty(),
            false => now.sources.iter().all(|id| self.sources.contains(id)),
        };
        sources
            && switch(self.web, now.web)
            && switch(self.code, now.code)
            && switch(self.images, now.images)
            && now.types().is_subset(&self.types())
    }

    /// The types of its files. Connect goes by these only, not by how many there are or by their
    /// names; one it can't read counts as none.
    fn types(&self) -> HashSet<String> {
        let of = |f: &String| history::file(f)["type"].to_string();
        self.files.iter().map(of).collect()
    }

    fn brings_tools(&self) -> bool {
        !self.skills.is_empty() || !self.lines().is_empty()
    }

    /// As lines for a dialog, the skills aside.
    fn lines(&self) -> Vec<Value> {
        let on = |on: Option<bool>, kind: &str| (on == Some(true)).then(|| line(kind, None));
        let many = |n: usize, kind: &str| (n > 0).then(|| counted(kind, n));
        let all = [
            on(self.web, "web"),
            on(self.code, "code"),
            on(self.images, "images"),
            many(self.sources.len(), "sources"),
            many(self.files.len(), "files"),
        ];
        all.into_iter().flatten().collect()
    }
}

/// How a message was sent.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sent {
    pub policy: Policy,
    pub adds: Adds,
    /// The model it asked for.
    pub model: Option<String>,
    /// Every tool waits, of its assistant and of all helpers, by all that the server says.
    pub strict: bool,
}

// ------------------------------------------------------------------ what the user chose

/// What the user chose for an assistant in a chat, less strict than what is set there.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Choice {
    /// The id of the plugin whose dialog said so.
    pub plugin: String,
    pub chat: String,
    pub assistant: String,
    pub policy: Policy,
    /// What the chat and the assistant had then. When one of them is stricter now, somebody made
    /// it so since, and that counts.
    pub over: (Policy, Policy),
}

impl Choice {
    fn json(&self) -> Value {
        json!({
            "plugin": self.plugin, "chat": self.chat, "assistant": self.assistant, "policy": self.policy.word(),
            "over": [self.over.0.word(), self.over.1.word()],
        })
    }

    fn of(v: &Value) -> Option<Choice> {
        let word = |v: &Value| v.as_str().and_then(Policy::called);
        Some(Choice {
            plugin: v["plugin"].as_str()?.into(),
            chat: api::id(v["chat"].as_str()?).ok()?.into(),
            assistant: api::id(v["assistant"].as_str()?).ok()?.into(),
            policy: word(&v["policy"])?,
            over: (word(&v["over"][0])?, word(&v["over"][1])?),
        })
    }
}

/// The user's word about tools, for the account in use.
#[derive(Default)]
pub(in super::super) struct Choices {
    /// The file was read.
    loaded: bool,
    chosen: Vec<Choice>,
    /// The questions that were answered with yes.
    agreed: Vec<Yes>,
    /// The pauses the user ended by stopping the answer. The server lets the calls wait until the
    /// next message.
    stopped: HashMap<String, Paused>,
}

/// A yes to a question, and how long it is good.
struct Yes {
    /// What it was about, as in the `Question`.
    key: String,
    adds: Adds,
    /// As long as the plugin is there whose dialog it was.
    plugin: String,
    /// And, when it was about one chat, until that is cleared or deleted.
    chat: Option<String>,
}

/// The ids of the calls that wait for the user.
pub(super) type Paused = Vec<String>;

impl Choices {
    /// Whether the last answer of this chat waited for the user until they stopped it.
    pub fn is_stopped(&self, chat: &Chat) -> bool {
        let pause = self.stopped.get(&chat.id);
        pause.is_some() && pause == paused(chat).as_ref()
    }

    pub fn stop(&mut self, chat: &str, pause: Paused) {
        if self.stopped.len() >= CHOICES {
            self.stopped.clear();
        }
        self.stopped.insert(chat.into(), pause);
    }

    /// Another answer begins in this chat.
    pub fn is_sent(&mut self, chat: &str) {
        self.stopped.remove(chat);
    }
}

/// What waits for the user in a chat; `None`: nothing does.
pub(super) fn paused(chat: &Chat) -> Option<Paused> {
    let (_, answer) = chat.last()?;
    let calls: Vec<String> = answer.waiting().map(|step| step.id.clone()).collect();
    (!calls.is_empty()).then_some(calls)
}

impl Codemie {
    fn tools_file(&self) -> PathBuf {
        self.paths.codemie_state().join("tools.json")
    }

    /// Deletes what the user chose. Nothing of it is good for the next account.
    pub(in super::super) fn forget_tools(&self) -> Result<(), Fail> {
        match std::fs::remove_file(self.tools_file()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                log::warn!("[codemie] the allowed tools weren't forgotten: {e}");
                Err(Fail::new(
                    "server",
                    "Connect can't forget the tools you allowed in your chats",
                ))
            }
            _ => Ok(()),
        }
    }

    /// The choices of the account in use, read from their file the first time.
    fn choices<'a>(&self, held: &'a mut Held) -> &'a mut Choices {
        if !held.chats.tools.loaded {
            let mark = held.account.as_ref().map(|a| json!(a.mark()));
            let noted = private_file(&self.tools_file());
            let noted = noted.filter(|v| mark.is_some_and(|mark| v["account"] == mark));
            let chosen = noted
                .iter()
                .flat_map(|v| items(&v["chats"]).filter_map(Choice::of));
            held.chats.tools.chosen = chosen.take(CHOICES).collect();
            held.chats.tools.loaded = true;
        }
        &mut held.chats.tools
    }

    /// Changes the choices, in their file first.
    fn choose(&self, held: &mut Held, change: impl FnOnce(&mut Vec<Choice>)) -> Result<(), Fail> {
        let before = &self.choices(held).chosen;
        let mut chosen = before.clone();
        change(&mut chosen);
        if chosen == *before {
            return Ok(());
        }
        let extra = chosen.len().saturating_sub(CHOICES);
        chosen.drain(..extra);
        let account = held
            .account
            .as_ref()
            .ok_or_else(|| Fail::of("signed_out"))?;
        let all: Vec<Value> = chosen.iter().map(Choice::json).collect();
        let noted = json!({"account": account.mark(), "chats": all});
        write_private(&self.tools_file(), &noted).map_err(|e| {
            log::warn!("[codemie] the allowed tools weren't kept: {}", e.message);
            Fail::new("server", "Connect can't save your choice")
        })?;
        held.chats.tools.chosen = chosen;
        Ok(())
    }

    /// Notes what the user chose for an assistant in a chat; `None`: what is set there holds.
    pub(super) fn note(
        &self,
        who: &Caller,
        under: u64,
        chat: &str,
        assistant: &str,
        choice: Option<Choice>,
    ) -> Result<(), Fail> {
        let mut held = self.held();
        if held.generation != under {
            return Err(Fail::of("cancelled"));
        }
        self.still_loaded(who)?;
        let of = (who.p.id.as_str(), chat, assistant);
        self.choose(&mut held, |all| {
            all.retain(|c| (c.plugin.as_str(), c.chat.as_str(), c.assistant.as_str()) != of);
            all.extend(choice);
        })
    }

    /// The plugin is gone, and with it all that the user said in its dialogs: another one may come
    /// by its name.
    pub(in super::super) fn forget_plugin(&self, plugin: &str) {
        let mut held = self.held();
        held.chats.tools.agreed.retain(|yes| yes.plugin != plugin);
        let others = |all: &mut Vec<Choice>| all.retain(|c| c.plugin != plugin);
        if self.choose(&mut held, others).is_err() {
            // Better none than one too many.
            others(&mut held.chats.tools.chosen);
            let _ = self.forget_tools();
        }
    }

    /// The chat is gone, or all that was said in it.
    pub(super) fn forget_choices(&self, held: &mut Held, chat: &str) {
        let tools = &mut held.chats.tools;
        tools.stopped.remove(chat);
        let is_its = |yes: &Yes| yes.chat.as_deref() == Some(chat);
        tools.agreed.retain(|yes| !is_its(yes));
        let others = |all: &mut Vec<Choice>| all.retain(|c| c.chat != chat);
        if self.choose(held, others).is_err() {
            others(&mut held.chats.tools.chosen);
            // As above.
            let _ = self.forget_tools();
        }
    }
}

/// What is asked for when the user chose nothing: what the chat's owner or the assistant's author
/// want, and never less than that unknown tools wait.
fn usual(chat: Option<&Chat>, own: Policy) -> Policy {
    let theirs = chat.map_or(Policy::Auto, |chat| strictly(&chat.policy));
    theirs.max(own).max(Policy::Smart)
}

/// The policy for a plugin's messages to an assistant (`own`: what its author wants) in a chat
/// (`None`: a new one).
pub(super) fn wanted(
    c: &Codemie,
    plugin: &str,
    under: u64,
    chat: Option<&Chat>,
    assistant: &str,
    own: Policy,
) -> Policy {
    let chosen = chat.and_then(|chat| {
        let mut held = c.held();
        if held.generation != under {
            return None;
        }
        let mut all = c.choices(&mut held).chosen.iter();
        let of = (plugin, chat.id.as_str(), assistant);
        let is = |c: &&Choice| (c.plugin.as_str(), c.chat.as_str(), c.assistant.as_str()) == of;
        let one = all.find(is)?;
        let holds = strictly(&chat.policy) <= one.over.0 && own <= one.over.1;
        holds.then_some(one.policy)
    });
    chosen.unwrap_or_else(|| usual(chat, own))
}

/// Asks, in the place of the dialog before when there was one.
pub(super) fn ask(
    c: &Codemie,
    who: &Caller,
    place: Option<&Place<'_>>,
    kind: &'static str,
    facts: Value,
    then: Then,
) -> Result<Reply, Fail> {
    let then = confirm::Then::Chat(then);
    match place {
        Some(place) => place.ask(kind, facts, then),
        None => c.ask(&who.p.id, kind, facts, then),
    }
}

// ------------------------------------------------------------------ tools that nobody holds back

/// Why tools run with fewer questions than the user may think.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Why {
    /// Nobody can hold them back as far as that. True for every chat.
    Unheld,
    /// The same, because this server ran one that it was told to ask about.
    Server,
    /// The user lets all tools run in this chat, and this message brings more of them.
    Adds,
    /// The answer goes on with the policy its message was sent with.
    Before,
    /// Connect didn't send the message, so nobody here knows with which.
    Elsewhere,
}

impl Why {
    fn word(self) -> &'static str {
        match self {
            Why::Unheld => "unheld",
            Why::Server => "server",
            Why::Adds => "adds",
            Why::Before => "before",
            Why::Elsewhere => "elsewhere",
        }
    }
}

/// “These tools run without asking.”
#[derive(Debug)]
pub(in super::super) struct Question {
    /// One plugin, one assistant, one reason and one list of what brings tools, but for what the
    /// message adds.
    pub key: String,
    pub(super) adds: Adds,
    /// The chat, when a yes is for that one only.
    chat: Option<String>,
    under: u64,
    facts: Value,
}

/// What goes on after a yes to it. Everything is read again then.
pub(in super::super) enum Go {
    Send(Box<send::Message>),
    Deny(String),
}

impl Go {
    /// As the account of `under`, which the yes was given for.
    pub async fn on(
        self,
        s: &Arc<Services>,
        who: &Caller,
        under: u64,
        place: &Place<'_>,
    ) -> Result<Reply, Fail> {
        match self {
            Go::Send(message) => send::go(s, who, *message, under, Some(place)).await,
            Go::Deny(chat) => review::refuse(s, who, &chat, under, Some(place)).await,
        }
    }
}

impl Question {
    pub fn ask(
        self,
        c: &Codemie,
        who: &Caller,
        place: Option<&Place<'_>>,
        go: Go,
    ) -> Result<Reply, Fail> {
        let facts = self.facts.clone();
        ask(
            c,
            who,
            place,
            "tools_unasked",
            facts,
            Then::Unasked(self, go),
        )
    }

    /// What brings the tools, for a dialog about something else. What was left out is the last line.
    pub fn lines(&self) -> Vec<Value> {
        let mut lines: Vec<Value> = items(&self.facts["tools"]).cloned().collect();
        if self.facts["more"] != json!(0) {
            let mut more = line("more", None);
            more["count"] = self.facts["more"].clone();
            lines.push(more);
        }
        lines
    }

    /// The user said yes, as the account it gives. It is good until that one signs out or the
    /// plugin goes.
    pub fn agreed(self, c: &Codemie, who: &Caller) -> Result<u64, Fail> {
        c.still_under(self.under)?;
        let mut held = c.held();
        if held.generation != self.under {
            return Err(Fail::of("cancelled"));
        }
        c.still_loaded(who)?;
        let agreed = &mut held.chats.tools.agreed;
        if agreed.len() >= AGREED {
            agreed.clear();
        }
        agreed.push(Yes {
            key: self.key,
            adds: self.adds,
            plugin: who.p.id.clone(),
            chat: self.chat,
        });
        Ok(self.under)
    }
}

/// Where a question comes up.
#[derive(Clone, Copy)]
pub(super) struct Where<'a> {
    pub who: &'a Caller,
    pub assistant: &'a str,
    pub tree: &'a Tree,
    /// `None`: a new one.
    pub chat: Option<&'a str>,
    pub under: u64,
}

/// The question to ask before a message is sent like this, unless its tools can be held back that
/// far, or the user said yes already.
pub(super) async fn unheld(
    c: &Codemie,
    at: Where<'_>,
    sent: &Sent,
) -> Result<Option<Question>, Fail> {
    let applies = at.tree.applied(sent.policy).policy;
    // Where the user lets all tools run, that was about tools that could be held back.
    let can_wait = at.tree.applied(Policy::Smart).policy > Policy::Auto;
    let (why, of) = if at.tree.is_unguarded() {
        (Why::Server, Value::Null)
    } else if !can_wait || applies < sent.policy {
        (Why::Unheld, Value::Null)
    } else if applies == Policy::Auto && sent.adds.brings_tools() {
        (Why::Adds, json!(at.chat))
    } else {
        return Ok(None);
    };
    question(c, at, why, applies, &sent.adds, of).await
}

/// The question to ask before the answer with this `key` goes on. `sent`: how its message was sent,
/// when Connect knows. The server keeps to that, whatever is `wanted` by now.
pub(super) async fn goes_on(
    c: &Codemie,
    at: Where<'_>,
    key: &Option<String>,
    sent: Option<&Sent>,
    wanted: Policy,
) -> Result<Option<Question>, Fail> {
    let of = json!([at.chat, key]);
    let weakest = |policy| at.tree.applied(policy).policy;
    match sent {
        None => {
            // All that isn't asked for in any case.
            let applies = weakest(Policy::Auto).min(Policy::Smart);
            question(c, at, Why::Elsewhere, applies, &Adds::default(), of).await
        }
        Some(sent) if weakest(sent.policy) < weakest(wanted) => {
            question(c, at, Why::Before, weakest(sent.policy), &sent.adds, of).await
        }
        Some(sent) => unheld(c, at, sent).await,
    }
}

/// Asks unless the user said yes to just this, or to more that a message adds: for these reasons, of
/// this chat or answer (`of`), with these tools. One yes has to do: two together are none.
async fn question(
    c: &Codemie,
    at: Where<'_>,
    why: Why,
    applies: Policy,
    adds: &Adds,
    of: Value,
) -> Result<Option<Question>, Fail> {
    let (mut tools, print) = at.tree.brings(c, &adds.skills).await?;
    let plugin = &at.who.p;
    let key = json!([
        plugin.id,
        at.assistant,
        why.word(),
        of,
        applies.word(),
        print,
    ]);
    let key = sha_hex(key.to_string().as_bytes());
    {
        let held = c.held();
        let mut agreed = held.chats.tools.agreed.iter();
        let said = agreed.any(|yes| yes.key == key && yes.adds.cover(adds));
        if held.generation == at.under && said {
            return Ok(None);
        }
    }
    let lines = adds.lines();
    // What both have, such as pictures, is said once. A number is of other things than its own.
    tools.retain(|l| l["count"].is_number() || !lines.contains(l));
    let left_out = (tools.len() + lines.len()).saturating_sub(LINES);
    tools.truncate(LINES.saturating_sub(lines.len()));
    tools.extend(lines);
    let facts = json!({
        "plugin": plugin.name, "assistant": at.tree.name(), "why": why.word(),
        "policy": applies.word(), "tools": tools, "more": left_out,
    });
    let is_general = matches!(why, Why::Unheld | Why::Server);
    let chat = at.chat.filter(|_| !is_general);
    Ok(Some(Question {
        key,
        adds: adds.clone(),
        chat: chat.map(String::from),
        under: at.under,
        facts,
    }))
}

// ------------------------------------------------------------------ the policy of a chat

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Set {
    chat: String,
    assistant: String,
    policy: String,
}

/// Fewer questions in one chat for one assistant: what the dialog was about.
pub(in super::super) struct Change {
    chat: String,
    assistant: String,
    policy: Policy,
    under: u64,
    /// What the chat and the assistant had when it was asked.
    over: Option<(Policy, Policy)>,
}

/// `chat.policy`.
pub(super) async fn policy(c: &Codemie, who: &Caller, ask: Set) -> Result<Reply, Fail> {
    api::id(&ask.chat)?;
    api::id(&ask.assistant)?;
    let policy = Policy::called(&ask.policy);
    let change = Change {
        policy: policy.ok_or_else(|| Fail::new("bad", "chat.policy takes ask, smart or auto"))?,
        chat: ask.chat,
        assistant: ask.assistant,
        under: c.session()?.generation,
        over: None,
    };
    change.make(c, who, None).await
}

impl Change {
    pub async fn agreed(self, c: &Codemie, who: &Caller, place: &Place<'_>) -> Result<Reply, Fail> {
        self.make(c, who, Some(place)).await
    }

    async fn make(
        self,
        c: &Codemie,
        who: &Caller,
        place: Option<&Place<'_>>,
    ) -> Result<Reply, Fail> {
        let under = self.under;
        let (chat, crew) = tokio::join!(
            super::read(c, &self.chat, under),
            Crew::read(c, &self.assistant, under)
        );
        let (chat, crew) = (chat?, crew?);
        let tree = crew.with(c, [chat.model.as_deref(), None]).await?;
        let own = tree.own();
        let over = (strictly(&chat.policy), own);
        let now = wanted(c, &who.p.id, under, Some(&chat), &self.assistant, own);
        if self.policy < now && self.over != Some(over) {
            let facts = json!({
                "plugin": who.p.name, "chat": chat.name, "assistant": tree.name(),
                "policy": self.policy.word(), "now": now.word(),
            });
            let over = Some(over);
            let then = Then::Policy(Change { over, ..self });
            return ask(c, who, place, "policy", facts, then);
        }
        let usual = usual(Some(&chat), own);
        let choice = (self.policy < usual).then(|| Choice {
            plugin: who.p.id.clone(),
            chat: self.chat.clone(),
            assistant: self.assistant.clone(),
            policy: self.policy,
            over,
        });
        // More questions than the chat asks are for all who answer there, in CodeMie too. Fewer
        // never are: that stays Connect's own note. The server takes a chat's word instead of an
        // assistant's, so where a chat has none only the strictest is more for every one of them.
        let is_more = self.policy > strictly(&chat.policy)
            && (self.policy == Policy::Ask || !chat.policy.is_null());
        if choice.is_none() && is_more {
            let going = c.held().chats.streams.going_in(&self.chat);
            going.iter().for_each(|s| s.keeps(Some(self.policy)));
            if let Err(f) = keep(c, &self.chat, under, self.policy).await {
                going.iter().for_each(|s| s.keeps(None));
                return Err(f);
            }
        }
        c.note(who, under, &self.chat, &self.assistant, choice)?;
        c.held().chats.histories.forget(&self.chat);
        Ok(Reply::Value(json!({
            "policy": tree.applied(self.policy).policy.word(),
            "running": self.is_outrun(c, &chat, &tree),
        })))
    }

    /// Whether an answer is under way that goes on with another policy, or one nobody knows.
    fn is_outrun(&self, c: &Codemie, chat: &Chat, tree: &Tree) -> bool {
        let held = c.held();
        let going = held.chats.streams.going_in(&chat.id);
        let of = |assistant: &str| assistant == self.assistant;
        let applies = |policy| tree.applied(policy).policy;
        if !going.is_empty() {
            let mut own = going.iter().filter(|s| of(&s.about.assistant));
            return own.any(|s| match &s.about.sent {
                Some(sent) => applies(sent.policy) != applies(self.policy),
                None => true,
            });
        }
        let Some((_, last)) = chat.last() else {
            return false;
        };
        let waits = paused(chat).is_some() && !held.chats.tools.is_stopped(chat);
        (last.state == State::Running || waits) && last.assistant.as_deref().is_none_or(of)
    }
}
