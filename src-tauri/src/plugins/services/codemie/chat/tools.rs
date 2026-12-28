//! Which tools may run in a chat, and the user's choice.
//!
//! Two things a user can say, each in Connect's own dialog:
//!
//! - *These calls may run*: `review` has it.
//! - *All tools may run in this chat with this assistant* (`Choice`), kept in
//!   `<private>/codemie/tools.json` until the account signs out or the plugin goes that asked. It
//!   ends for good once the chat or the assistant is stricter than it was then: when Connect makes
//!   the chat so, and when it reads that somebody did.
//!
//! Where nobody can hold tools back a message goes all the same: that some run unasked is what the
//! plugin was given, and its pages show where. Everything else follows from the server's word, read
//! afresh, and where that isn't clear the stricter reading counts.
use super::super::session::{private_file, Held};
use super::*;
use crate::plugins::services::settings::write_private;
use std::collections::HashSet;

/// The most chats of each kind that are remembered.
const CHOICES: usize = 500;
/// Where the choices are in their file. An earlier version had them under `chats`: it still asked
/// about what a message brings along, so those were to less, and count for nothing.
const NOTED: &str = "choices";

/// How a message was sent.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sent {
    pub policy: Policy,
    /// The model it asked for.
    pub model: Option<String>,
    /// Every tool has to wait, so the answer ends when one runs unasked.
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
    /// What the chat and the assistant had then. Once one of them is stricter this choice goes, and
    /// it doesn't come back when that is less strict again.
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
    /// The pauses the user ended by stopping the answer. The server lets the calls wait until the
    /// next message.
    stopped: HashMap<String, Paused>,
    /// The chats in which the server ran a tool without asking, though Connect had told it to ask
    /// before each. An administrator can turn off what asks, and no client is told.
    unguarded: HashSet<String>,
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

    /// The server ran a tool that had to wait, and the user is told so in this chat.
    pub fn ran_unasked(&mut self, chat: &str) {
        if self.unguarded.len() >= CHOICES {
            self.unguarded.clear();
        }
        self.unguarded.insert(chat.into());
    }

    /// Whether it did so anywhere. Then nothing counts as waiting, in no chat.
    pub fn is_unguarded(&self) -> bool {
        !self.unguarded.is_empty()
    }

    /// Whether the user was told where it matters: in this chat (`None`: a new one) when that asks
    /// before every tool by itself, else in any.
    pub fn is_told(&self, chat: Option<&str>, asks: bool) -> bool {
        match asks {
            true => chat.is_some_and(|chat| self.unguarded.contains(chat)),
            false => self.is_unguarded(),
        }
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
                .flat_map(|v| items(&v[NOTED]).filter_map(Choice::of));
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
        let noted = json!({"account": account.mark(), NOTED: all});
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
        self.end_choices(&mut self.held(), |c| c.plugin == plugin);
    }

    /// The chat is gone, or all that was said in it.
    pub(super) fn forget_choices(&self, held: &mut Held, chat: &str) {
        held.chats.tools.stopped.remove(chat);
        self.end_choices(held, |c| c.chat == chat);
    }

    /// The chat has this policy now, for all who answer there.
    pub(super) fn chat_is(&self, held: &mut Held, chat: &str, policy: Policy) {
        self.end_choices(held, |c| c.chat == chat && c.over.0 < policy);
    }

    /// The assistant's author wants this now, in every chat.
    fn assistant_is(&self, held: &mut Held, assistant: &str, own: Policy) {
        self.end_choices(held, |c| c.assistant == assistant && c.over.1 < own);
    }

    /// Takes choices out for good. Most reads find none, and nothing is written then.
    fn end_choices(&self, held: &mut Held, ends: impl Fn(&Choice) -> bool) {
        if !self.choices(held).chosen.iter().any(&ends) {
            return;
        }
        let others = |all: &mut Vec<Choice>| all.retain(|c| !ends(c));
        if self.choose(held, others).is_err() {
            // Better none than one too many.
            others(&mut held.chats.tools.chosen);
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
    let mut chosen = None;
    c.held_under(under, |held| {
        c.assistant_is(held, assistant, own);
        let Some(chat) = chat else { return };
        let of = (plugin, chat.id.as_str(), assistant);
        let is = |c: &&Choice| (c.plugin.as_str(), c.chat.as_str(), c.assistant.as_str()) == of;
        let one = c.choices(held).chosen.iter().find(is);
        // The choice can be newer than what was read of the chat.
        let one = one.filter(|one| strictly(&chat.policy) <= one.over.0);
        chosen = one.map(|one| one.policy);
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
        let tree = crew.with(c, chat.model.as_deref()).await?;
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
