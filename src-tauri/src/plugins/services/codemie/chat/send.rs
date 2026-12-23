//! A message on its way to the server, joining an answer that is given there, and stopping one.
use super::super::stream::Live;
use super::follow::{clear_later, follow, too_long, Begin};
use super::streams::{About, Stream};
use super::tools::{self, Adds, Go, Paused, Sent, Where};
use super::*;

/// The most that goes with a message.
const FILES: usize = 20;
const SKILLS: usize = 10;
const SOURCES: usize = 20;
/// How long the server may take to begin an answer.
pub(super) const BEGIN: Duration = Duration::from_secs(180);

/// `chat.send` as the plugin says it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ask {
    chat: Option<String>,
    assistant: String,
    text: Option<String>,
    files: Option<Vec<String>>,
    model: Option<String>,
    skills: Option<Vec<String>>,
    sources: Option<Vec<String>>,
    web: Option<bool>,
    code: Option<bool>,
    images: Option<bool>,
    ask: Option<bool>,
    turn: Option<usize>,
}

/// The same, checked.
pub(in super::super) struct Message {
    /// `None`: a new one.
    chat: Option<String>,
    assistant: String,
    /// `None`: what the turn has.
    text: Option<String>,
    files: Vec<String>,
    model: Option<String>,
    adds: Adds,
    /// The new chat asks before every tool.
    ask: bool,
    /// The turn it answers again.
    turn: Option<usize>,
}

impl Message {
    fn checked(ask: Ask) -> Result<Message, Fail> {
        let bad = |why: &str| Err(Fail::new("bad", why));
        let ids = |ids: Option<Vec<String>>, most: usize| {
            let ids = ids.unwrap_or_default();
            if ids.len() > most {
                return Err(Fail::new("bad", "These are too many at once"));
            }
            ids.iter().try_for_each(|id| api::id(id).map(drop))?;
            Ok(ids)
        };
        api::id(&ask.assistant)?;
        ask.chat.as_deref().map(api::id).transpose()?;
        let text = ask.text.filter(|text| !text.trim().is_empty());
        let files = ask.files.unwrap_or_default();
        files
            .iter()
            .try_for_each(|f| api::file_token(f).map(drop))?;
        if text
            .as_ref()
            .is_some_and(|text| text.len() > history::MESSAGE)
        {
            return Err(Fail::new("limit", "This message is too long"));
        }
        if files.len() > FILES {
            return bad("A message takes 20 files at most");
        }
        if text.is_none() && (ask.turn.is_none() || !files.is_empty()) {
            return bad("A message needs a text");
        }
        if ask.turn.is_some() && ask.chat.is_none() {
            return bad("A new chat has nothing to answer again");
        }
        if ask.ask == Some(true) && ask.chat.is_some() {
            return bad("chat.policy sets what a chat asks for");
        }
        Ok(Message {
            chat: ask.chat,
            assistant: ask.assistant,
            text,
            files,
            model: ask.model.map(named).transpose()?,
            adds: Adds {
                skills: ids(ask.skills, SKILLS)?,
                sources: ids(ask.sources, SOURCES)?,
                web: ask.web,
                code: ask.code,
                images: ask.images,
                files: Vec::new(),
            },
            ask: ask.ask == Some(true),
            turn: ask.turn,
        })
    }

    /// As the server takes it. What wasn't said isn't sent, so that the chat's and the assistant's
    /// own settings hold; but always which tools have to wait.
    fn body(&self, chat: &str, turn: &Turn, earlier: Vec<Value>, policy: Policy) -> Value {
        let text = &*turn.user.text;
        let mut body = json!({
            "conversation_id": chat, "text": text, "content_raw": history::html(text),
            "file_names": turn.user.files, "history": earlier, "stream": true,
            "tool_call_policy": policy.wire(),
        });
        let adds = &self.adds;
        let some = |ids: &[String]| (!ids.is_empty()).then(|| json!(ids));
        for (field, value) in [
            // Its number is Connect's reading of the chat, which the server may read another way.
            ("history_index", Some(json!(turn.index))),
            ("llm_model", self.model.as_ref().map(|model| json!(model))),
            ("skill_ids", some(&adds.skills)),
            ("context_override", some(&adds.sources)),
            ("enable_web_search", adds.web.map(|on| json!(on))),
            ("enable_code_interpreter", adds.code.map(|on| json!(on))),
            ("enable_image_generation", adds.images.map(|on| json!(on))),
        ] {
            if let Some(value) = value {
                body[field] = value;
            }
        }
        body
    }

    /// The question it asks, with the answers that one already has.
    fn turn(&self, chat: Option<&Chat>) -> Result<Turn, Fail> {
        let mut turn = match (self.turn, chat) {
            (Some(index), Some(chat)) => {
                let turn = chat.turn(index).cloned();
                turn.ok_or_else(|| Fail::new("not_found", "This chat doesn't have this turn"))?
            }
            _ => Turn {
                index: chat.map_or(0, |chat| chat.turns.last().map_or(0, |t| t.index + 1)),
                user: history::User::none(),
                answers: Vec::new(),
            },
        };
        if let Some(text) = &self.text {
            let now = chrono::Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
            turn.user = history::User {
                text: text.as_str().into(),
                raw: String::new(),
                files: self.files.clone(),
                date: Some(now),
            };
        }
        if turn.user.text.trim().is_empty() {
            return Err(Fail::new("bad", "This turn has no text to ask again"));
        }
        Ok(turn)
    }
}

/// `chat.send`.
pub(super) async fn send(s: &Arc<Services>, who: &Caller, ask: Ask) -> Result<Reply, Fail> {
    let message = Message::checked(ask)?;
    let under = s.codemie.session()?.generation;
    go(s, who, message, under, None).await
}

/// Sends a message as the account of `under`, or asks first (`place`: where the question before
/// this one was).
pub(super) async fn go(
    s: &Arc<Services>,
    who: &Caller,
    message: Message,
    under: u64,
    place: Option<&Place<'_>>,
) -> Result<Reply, Fail> {
    let c = &s.codemie;
    let slot = c.take_place(message.chat.as_deref(), under)?;
    // Both are read now: what they said before may have changed.
    let began = Instant::now();
    let read = async {
        match &message.chat {
            Some(chat) => super::read(c, chat, under).await.map(Some),
            None => Ok(None),
        }
    };
    let (chat, crew) = tokio::join!(read, Crew::read(c, &message.assistant, under));
    let (chat, crew) = (chat?, crew?);
    if let Some(chat) = &chat {
        streams::agree(c, chat, under, began).await;
        if chat.finished {
            return Err(Fail::new("bad", "This chat is finished. Start a new one"));
        }
        let waits = tools::paused(chat).is_some();
        if chat.is_running() || (waits && !c.held().chats.tools.is_stopped(chat)) {
            return Err(Fail::new(
                "busy",
                "CodeMie hasn't finished its answer in this chat",
            ));
        }
    }
    let turn = message.turn(chat.as_deref())?;
    let models = [
        message.model.as_deref(),
        chat.as_ref().and_then(|chat| chat.model.as_deref()),
    ];
    let tree = crew.with(c, models).await?;
    let policy = match message.ask {
        true => Policy::Ask,
        false => tools::wanted(
            c,
            &who.p.id,
            under,
            chat.as_deref(),
            &message.assistant,
            tree.own(),
        ),
    };
    let sent = Sent {
        policy,
        adds: Adds {
            // Those of a turn that is answered again too.
            files: turn.user.files.clone(),
            ..message.adds.clone()
        },
        model: message.model.clone(),
        strict: policy == Policy::Ask && tree.applied(policy).policy == Policy::Ask,
    };
    let at = Where {
        who,
        assistant: &message.assistant,
        tree: &tree,
        chat: message.chat.as_deref(),
        under,
    };
    if let Some(question) = tools::unheld(c, at, &sent).await? {
        return question.ask(c, who, place, Go::Send(Box::new(message)));
    }
    if let Some(place) = place {
        place.free();
    }
    let id = match &chat {
        Some(chat) => chat.id.clone(),
        None => create(c, &message, under).await?,
    };
    let is_new = chat.is_none();
    let name = chat.as_ref().and_then(|chat| chat.name.clone());
    let size = chat.as_ref().map_or(0, |chat| chat.size());
    let to = id.clone();
    let written = move || {
        let turns = chat.as_ref().map_or(&[][..], |chat| &chat.turns);
        let earlier = history::earlier(turns, message.turn);
        let body = message.body(&to, &turn, earlier, policy);
        (body, message, turn)
    };
    let (body, message, turn) = apart(size, written).await?;
    let about = About {
        assistant: message.assistant.clone(),
        asked: turn.user.text.clone(),
        turn,
        key: None,
        sent: Some(sent),
    };
    let stream = Stream::new(who, &id, name, under, about, Live::default());
    // Before the message goes, so that the chat is taken and a stop has something to stop.
    slot.keep(who, stream.clone(), false)?;
    drop(slot);
    let call = Call {
        under: Some(under),
        body: Some(body),
        timeout: BEGIN,
        ..Call::new(
            Method::POST,
            &["v1", "assistants", &message.assistant, "model"],
        )
    };
    match c.open(call).await {
        Ok(response) => {
            c.held_under(under, |held| held.chats.tools.is_sent(&id));
            follow(s, &stream, Begin::Opened(response));
        }
        // Whether the server has it or not, the page reads the chat again.
        Err(f) => {
            c.drop_stream(&stream);
            let refused = [
                "bad",
                "permission",
                "unavailable",
                "not_found",
                "busy",
                "limit",
            ];
            if is_new && refused.contains(&f.code) {
                take_back(c, id, under).await;
            }
            return Err(f);
        }
    }
    Ok(Reply::Value(json!({"chat": id, "stream": stream.id})))
}

/// A new chat for this message. When it is to ask before every tool, the server keeps that before
/// anything is said there, or the chat goes again.
async fn create(c: &Codemie, message: &Message, under: u64) -> Result<String, Fail> {
    let call = Call {
        under: Some(under),
        body: Some(json!({
            "initialAssistantId": message.assistant, "mcpServerSingleUsage": false,
            "isWorkflow": false,
        })),
        ..Call::new(Method::POST, &["v1", CHATS])
    };
    let made = c.json(call).await?;
    let chat = id_of(&made).ok_or_else(|| Fail::of("server"))?.to_string();
    if message.ask {
        if let Err(f) = super::keep(c, &chat, under, Policy::Ask).await {
            take_back(c, chat, under).await;
            return Err(f);
        }
    }
    Ok(chat)
}

/// Deletes a chat that was made for a message which the server didn't take, unless something is
/// said in it after all.
async fn take_back(c: &Codemie, chat: String, under: u64) {
    let now = super::head(c, &chat, under).await;
    if now.is_ok_and(|chat| chat.turns.is_empty()) {
        let one = One { chat, under };
        let _ = super::delete(c, Doomed { one, clear: false }).await;
    }
}

/// `chat.join`: a stream for an answer that is on its way.
pub(super) async fn join(s: &Arc<Services>, who: &Caller, chat: String) -> Result<Value, Fail> {
    let c = &s.codemie;
    let under = c.session()?.generation;
    let own = c.held().chats.streams.going(&who.p.id, &chat);
    if let Some(own) = own.filter(|s| s.state() == State::Running) {
        return Ok(json!({ "stream": own.id }));
    }
    let began = Instant::now();
    let found = super::read(c, api::id(&chat)?, under).await?;
    let own = streams::shown(c, who, &found, under, began).await;
    if let Some(own) = own.filter(|s| !s.state().is_over()) {
        return Ok(json!({ "stream": own.id }));
    }
    let nothing = || Fail::new("not_found", "Nothing is being answered in this chat");
    let last = found.last().filter(|(_, a)| a.state == State::Running);
    let (turn, answer) = last.ok_or_else(nothing)?;
    if c.held().chats.streams.is_given_up(&found) {
        return Err(too_long());
    }
    let first = found.assistants.first().map(|a| &a.id);
    let assistant = answer.assistant.as_ref().or(first).ok_or_else(nothing)?;
    let mut earlier = turn.clone();
    earlier.answers.pop();
    let about = About {
        assistant: assistant.clone(),
        asked: answer.asked.clone(),
        turn: earlier,
        key: answer.key.clone(),
        sent: None,
    };
    let live = Live::stored(&begun(answer));
    let new = Stream::new(who, &found.id, found.name.clone(), under, about, live);
    let slot = c.take_place(None, under)?;
    // Asked twice at once, there is one all the same.
    let stream = slot.keep(who, new.clone(), true)?;
    drop(slot);
    if Arc::ptr_eq(&stream, &new) {
        follow(s, &stream, Begin::Join(found));
    }
    Ok(json!({ "stream": stream.id }))
}

/// A stored answer that is on its way, without its text: whoever joins hears that from the start.
pub(super) fn begun(answer: &Answer) -> Answer {
    Answer {
        text: String::new(),
        ..answer.clone()
    }
}

/// `chat.stop`: whatever goes on in a chat ends, whoever began it.
pub(super) async fn stop(s: &Arc<Services>, chat: String) -> Result<Value, Fail> {
    let c = &s.codemie;
    let id = api::id(&chat)?;
    let under = c.session()?.generation;
    // Again when it came to a pause just then.
    for _ in 0..3 {
        let (going, answering) = {
            let mut held = c.held();
            let streams = &mut held.chats.streams;
            streams.stop_taken(id);
            (streams.going_in(id), streams.is_answering(id))
        };
        if !answering {
            let chat = super::read(c, id, under).await?;
            let Some(pause) = tools::paused(&chat) else {
                // Here nothing goes on. In CodeMie's own window something may.
                abort(c, id, under).await?;
                match going.iter().any(|s| s.state() == State::Waiting) {
                    true if !end_waiting(s, id, under, &going).await? => continue,
                    _ => return Ok(Value::Null),
                }
            };
            // Nothing runs while calls wait, and to refuse them would let the assistant go on. So
            // it is over here, and on the server with the next message.
            if pause_is_over(c, id, under, pause)? {
                end_pause(s, &going).await;
                return Ok(Value::Null);
            }
            continue;
        }
        let stops: Vec<_> = going.iter().map(|s| s.stop()).collect();
        if let Err(f) = abort(c, id, under).await {
            // It goes on, unless another stop counts, and the page hears that this one failed.
            let failed = going.iter().zip(stops);
            failed.for_each(|(s, stop)| s.stop_failed(stop));
            return Err(f);
        }
        // Whatever is about to begin there hears of it and ends by itself.
        let answering = c.held().chats.streams.is_answering(id);
        if answering || !going.iter().any(|s| s.state() == State::Waiting) {
            return Ok(Value::Null);
        }
    }
    Err(Fail::of("busy"))
}

/// Ends the streams that wait for calls that don't: those were decided on elsewhere, or the server
/// never stored them. `false`: something begins there right now.
async fn end_waiting(
    s: &Arc<Services>,
    chat: &str,
    under: u64,
    going: &[Arc<Stream>],
) -> Result<bool, Fail> {
    let c = &s.codemie;
    let now = super::read(c, chat, under).await.ok();
    let _taken = match c.take_chat(chat, under) {
        Err(f) if f.code == "busy" => return Ok(false),
        taken => taken?,
    };
    for stream in going.iter().filter(|s| s.state() == State::Waiting) {
        let is_over = match &now {
            Some(chat) => stream.end_as_stored(chat).await,
            None => false,
        };
        if !is_over {
            stream.finish_as_heard(State::Stopped, None).await;
        }
    }
    clear_later(s);
    Ok(true)
}

/// Ends the streams of a pause that nobody decides on any more.
pub(super) async fn end_pause(s: &Arc<Services>, going: &[Arc<Stream>]) {
    for stream in going.iter().filter(|s| s.state() == State::Waiting) {
        stream.finish_as_heard(State::Stopped, None).await;
    }
    clear_later(s);
}

/// Notes that nobody decides on these calls any more. `false`: something begins there right now.
fn pause_is_over(c: &Codemie, chat: &str, under: u64, pause: Paused) -> Result<bool, Fail> {
    let mut held = c.held();
    if held.generation != under {
        return Err(Fail::of("cancelled"));
    }
    let free = !held.chats.streams.is_answering(chat);
    if free {
        held.chats.tools.stop(chat, pause);
    }
    Ok(free)
}

pub(super) async fn abort(c: &Codemie, chat: &str, under: u64) -> Result<(), Fail> {
    let call = Call {
        under: Some(under),
        ..Call::new(Method::POST, &["v1", CHATS, chat, "abort"])
    };
    // Not in the queue of the calls that read: it is the user who waits.
    c.open(call).await.map(drop)
}
