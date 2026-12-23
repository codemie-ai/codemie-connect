//! Which tools may run in a chat, and the user's choice.
//!
//! Three things a user can say, each in Connect's own dialog:
//!
//! - *These calls may run*: `review` has it.
//! - *All tools may run in this chat with this assistant* (`Choice`), kept in
//!   `<private>/codemie/tools.json` until the account signs out. It holds as long as nobody made
//!   the chat or the assistant stricter since.
//! - *This assistant's tools run without asking* (`Question`), where nobody can hold them back. It
//!   is kept in memory, for one plugin and one list of what brings tools.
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
}

impl Adds {
    /// In words for a dialog, the skills aside.
    fn words(&self) -> Vec<String> {
        let on = |on: Option<bool>, word: &str| (on == Some(true)).then(|| word.to_string());
        let sources = match self.sources.len() {
            0 => None,
            1 => Some("A data source this message adds".into()),
            n => Some(format!("{n} data sources this message adds")),
        };
        let all = [
            on(self.web, "Web search"),
            on(self.code, "Code interpreter"),
            on(self.images, "Pictures"),
            sources,
        ];
        all.into_iter().flatten().collect()
    }
}

/// How a message was sent.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Sent {
    pub policy: Policy,
    /// The message itself asked to wait before every tool.
    pub ask: bool,
    pub adds: Adds,
}

// ------------------------------------------------------------------ what the user chose

/// What the user chose for an assistant in a chat, less strict than what is set there.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Choice {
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
            "chat": self.chat, "assistant": self.assistant, "policy": self.policy.word(),
            "over": [self.over.0.word(), self.over.1.word()],
        })
    }

    fn of(v: &Value) -> Option<Choice> {
        let word = |v: &Value| v.as_str().and_then(Policy::called);
        Some(Choice {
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
    /// The questions that were answered with yes, by their keys.
    agreed: HashSet<String>,
    /// The calls that waited in a chat until the user stopped the answer. The server lets them
    /// wait until the next message.
    stopped: HashMap<String, Vec<String>>,
}

impl Choices {
    /// Whether the last answer of this chat waited for the user until they stopped it.
    pub fn is_stopped(&self, chat: &Chat) -> bool {
        let calls = self.stopped.get(&chat.id);
        calls.is_some_and(|calls| *calls == waiting_in(chat))
    }

    pub fn stop(&mut self, chat: &str, calls: Vec<String>) {
        if self.stopped.len() >= CHOICES {
            self.stopped.clear();
        }
        self.stopped.insert(chat.into(), calls);
    }
}

/// The ids of the calls that wait in a chat.
pub(super) fn waiting_in(chat: &Chat) -> Vec<String> {
    let last = chat.last().into_iter().flat_map(|(_, a)| a.waiting());
    last.map(|step| step.id.clone()).collect()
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
        under: u64,
        chat: &str,
        assistant: &str,
        choice: Option<Choice>,
    ) -> Result<(), Fail> {
        let mut held = self.held();
        if held.generation != under {
            return Err(Fail::of("cancelled"));
        }
        self.choose(&mut held, |all| {
            all.retain(|c| (c.chat.as_str(), c.assistant.as_str()) != (chat, assistant));
            all.extend(choice);
        })
    }

    /// The chat is gone.
    pub(super) fn forget_choices(&self, held: &mut Held, chat: &str) {
        held.chats.tools.stopped.remove(chat);
        // When the file can't be written now, a choice stays for a chat that doesn't exist.
        let _ = self.choose(held, |all| all.retain(|c| c.chat != chat));
    }
}

/// What is asked for when the user chose nothing: what the chat's owner or the assistant's author
/// want, and never less than that unknown tools wait.
fn usual(chat: Option<&Chat>, own: Policy) -> Policy {
    let theirs = chat.map_or(Policy::Auto, |chat| strictly(&chat.policy));
    theirs.max(own).max(Policy::Smart)
}

/// The policy for the messages to an assistant (`own`: what its author wants) in a chat (`None`: a
/// new one).
pub(super) fn wanted(
    c: &Codemie,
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
        let one = all.find(|c| c.chat == chat.id && c.assistant == assistant)?;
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

/// “The tools of this assistant run without asking.”
#[derive(Debug)]
pub(in super::super) struct Question {
    /// One plugin, one assistant and one list of what brings tools.
    pub key: String,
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

    /// What brings the tools, for a dialog about something else.
    pub fn lines(&self) -> Vec<Value> {
        let mut lines: Vec<Value> = items(&self.facts["tools"]).cloned().collect();
        if self.facts["more"] != json!(0) {
            lines.push(json!(format!("And {} more", self.facts["more"])));
        }
        lines
    }

    /// The user said yes, as the account it gives. It is good until that one signs out.
    pub fn agreed(self, c: &Codemie) -> Result<u64, Fail> {
        c.still_under(self.under)?;
        let mut held = c.held();
        if held.generation != self.under {
            return Err(Fail::of("cancelled"));
        }
        let agreed = &mut held.chats.tools.agreed;
        if agreed.len() >= AGREED {
            agreed.clear();
        }
        agreed.insert(self.key);
        Ok(self.under)
    }
}

/// The question to ask before an answer goes on with this policy, unless its tools can be held
/// back that far, or the user said yes already.
pub(super) async fn unheld(
    c: &Codemie,
    who: &Caller,
    assistant: &str,
    tree: &Tree,
    sent: &Sent,
    under: u64,
) -> Result<Option<Question>, Fail> {
    let applies = tree.applied(sent.policy).policy;
    // Where the user lets all tools run, that was about tools that could be held back.
    let can_wait = tree.applied(Policy::Smart).policy > Policy::Auto;
    if can_wait && applies >= sent.policy {
        return Ok(None);
    }
    let (mut tools, print) = tree.brings(c, &sent.adds.skills).await?;
    let adds = &sent.adds;
    let more = json!([adds.sources, adds.web, adds.code, adds.images]);
    let key = json!([who.p.id, assistant, applies.word(), print, more]).to_string();
    let key = sha_hex(key.as_bytes());
    {
        let held = c.held();
        if held.generation == under && held.chats.tools.agreed.contains(&key) {
            return Ok(None);
        }
    }
    let words = adds.words();
    let left_out = (tools.len() + words.len()).saturating_sub(LINES);
    tools.truncate(LINES.saturating_sub(words.len()));
    tools.extend(words);
    let facts = json!({
        "plugin": who.p.name, "assistant": tree.name(), "policy": applies.word(),
        "tools": tools, "more": left_out,
    });
    Ok(Some(Question { key, under, facts }))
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
        let (chat, tree) = tokio::join!(
            super::head(c, &self.chat, under),
            Tree::read(c, &self.assistant, under)
        );
        let (chat, tree) = (chat?, tree?);
        let own = tree.own();
        let over = (strictly(&chat.policy), own);
        let now = wanted(c, under, Some(&chat), &self.assistant, own);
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
            chat: self.chat.clone(),
            assistant: self.assistant.clone(),
            policy: self.policy,
            over,
        });
        if self.policy > usual {
            // More questions are for everybody who writes in this chat, in CodeMie too. Fewer never
            // are: that stays Connect's own note.
            let policy = json!({ "toolCallPolicy": self.policy.wire() });
            put(c, &self.chat, under, policy).await?;
        }
        c.note(under, &self.chat, &self.assistant, choice)?;
        c.held().chats.histories.forget(&self.chat);
        Ok(Reply::Value(
            json!({ "policy": tree.applied(self.policy).policy.word() }),
        ))
    }
}
