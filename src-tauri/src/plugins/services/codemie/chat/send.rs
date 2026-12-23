//! A message and its answer, from the reading of the policy to the end of the stream.
//!
//! The server gives an answer whether anybody listens or not; closing the connection doesn't stop
//! it. So an answer is followed until it is over: when the connection ends early, Connect joins the
//! answer again, or asks the server now and then how it goes. What the stored chat says in the end
//! is what counts. Nothing is ever sent a second time by itself.
use super::super::stream::{Ended, Live, Splitter};
use super::streams::{About, Stream};
use super::tools::{self, Adds, Go, Paused, Sent, Where};
use super::*;
use reqwest::Response;

/// The longest message, in bytes, and the most that goes with it.
const TEXT: usize = 1024 * 1024;
const FILES: usize = 20;
const SKILLS: usize = 10;
const SOURCES: usize = 20;
/// How long the server may take to begin an answer.
pub(super) const BEGIN: Duration = Duration::from_secs(180);
/// Without a word for so long, the server is asked whether the answer still goes on.
const SILENCE: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 120_000 });
/// How long an answer that was stopped may take to end.
const STOPPING: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 10_000 });
/// The longest life of an answer.
const LIFE: Duration = Duration::from_secs(6 * 60 * 60);
/// How long the server takes to store what it just said, at the most: so many looks, so far apart.
const LOOKS: usize = 15;
const LOOK: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 400 });
/// How often a chat is looked at whose answer can't be heard, first and later.
const POLL: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 2000 });
const POLL_LATER: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 5000 });
/// How often in a row the server may be out of reach before Connect gives an answer up.
const LOST: usize = 24;
/// How many pauses of one answer go on without the user.
const ALONE: usize = 50;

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
        if text.as_ref().is_some_and(|text| text.len() > TEXT) {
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
        let text = turn.user.message();
        let mut body = json!({
            "conversation_id": chat, "text": text, "content_raw": *turn.user.text,
            "file_names": turn.user.files, "history": earlier, "stream": true,
            "tool_call_policy": policy.wire(),
        });
        let adds = &self.adds;
        let some = |ids: &[String]| (!ids.is_empty()).then(|| json!(ids));
        for (field, value) in [
            ("history_index", self.turn.map(|turn| json!(turn))),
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
                sent: None,
                files: self.files.clone(),
                date: Some(now),
            };
        }
        if turn.user.message().trim().is_empty() {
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
    let chat = chat.as_deref();
    if let Some(chat) = chat {
        streams::agree(c, chat, under, began);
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
    let turn = message.turn(chat)?;
    let models = [
        message.model.as_deref(),
        chat.and_then(|chat| chat.model.as_deref()),
    ];
    let tree = crew.with(c, models).await?;
    let policy = match message.ask {
        true => Policy::Ask,
        false => tools::wanted(c, &who.p.id, under, chat, &message.assistant, tree.own()),
    };
    let sent = Sent {
        policy,
        ask: message.ask,
        adds: Adds {
            // Those of a turn that is answered again too.
            files: turn.user.files.clone(),
            ..message.adds.clone()
        },
        model: message.model.clone(),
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
    let id = match chat {
        Some(chat) => chat.id.clone(),
        None => create(c, &message.assistant, under).await?,
    };
    let earlier = chat.map_or(Vec::new(), |chat| {
        history::earlier(&chat.turns, message.turn)
    });
    let body = message.body(&id, &turn, earlier, policy);
    let about = About {
        assistant: message.assistant.clone(),
        turn,
        from: chat.map_or(0, Chat::length),
        sent: Some(sent),
    };
    let name = chat.and_then(|chat| chat.name.clone());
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
            return Err(f);
        }
    }
    Ok(Reply::Value(json!({"chat": id, "stream": stream.id})))
}

/// A new chat with this assistant.
async fn create(c: &Codemie, assistant: &str, under: u64) -> Result<String, Fail> {
    let call = Call {
        under: Some(under),
        body: Some(json!({
            "initialAssistantId": assistant, "mcpServerSingleUsage": false, "isWorkflow": false,
        })),
        ..Call::new(Method::POST, &["v1", CHATS])
    };
    let made = c.json(call).await?;
    id_of(&made)
        .map(String::from)
        .ok_or_else(|| Fail::of("server"))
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
    let own = streams::shown(c, who, &found, under, began);
    if let Some(own) = own.filter(|s| !s.state().is_over()) {
        return Ok(json!({ "stream": own.id }));
    }
    let nothing = || Fail::new("not_found", "Nothing is being answered in this chat");
    let last = found.last().filter(|(_, a)| a.state == State::Running);
    let (turn, answer) = last.ok_or_else(nothing)?;
    let first = found.assistants.first().map(|a| &a.id);
    let assistant = answer.assistant.as_ref().or(first).ok_or_else(nothing)?;
    let mut earlier = turn.clone();
    earlier.answers.pop();
    let about = About {
        assistant: assistant.clone(),
        turn: earlier,
        from: answer.at.unwrap_or_default(),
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
fn begun(answer: &Answer) -> Answer {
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
            let Some(pause) = tools::paused(&*super::read(c, id, under).await?) else {
                // Here nothing goes on. In CodeMie's own window something may.
                return abort(c, id, under).await.map(|()| Value::Null);
            };
            // Nothing runs while calls wait, and to refuse them would let the assistant go on. So
            // it is over here, and on the server with the next message.
            if pause_is_over(c, id, under, pause)? {
                let waiting = going.iter().filter(|s| s.state() == State::Waiting);
                waiting.for_each(|s| s.finish_as_heard(State::Stopped, None));
                clear_later(s);
                return Ok(Value::Null);
            }
            continue;
        }
        going.iter().for_each(|s| s.stopping(true));
        if let Err(f) = abort(c, id, under).await {
            // It goes on, and the page hears that it couldn't be stopped.
            going.iter().for_each(|s| s.stopping(false));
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

async fn abort(c: &Codemie, chat: &str, under: u64) -> Result<(), Fail> {
    let call = Call {
        under: Some(under),
        ..Call::new(Method::POST, &["v1", CHATS, chat, "abort"])
    };
    c.json(call).await.map(drop)
}

// ------------------------------------------------------------------ following

/// Where the following of an answer begins.
pub(super) enum Begin {
    /// The server began to answer.
    Opened(Response),
    /// It did before; the chat as it is stored.
    Join(Arc<Chat>),
}

/// How a body ended.
enum End {
    /// The connection is closed, or nothing comes any more.
    Over,
    /// Nothing came at all.
    Empty,
    /// It can't go on here.
    Failed(Fail),
}

/// Follows an answer until it is over or waits for the user, whoever looks.
pub(super) fn follow(s: &Arc<Services>, stream: &Arc<Stream>, begin: Begin) {
    let (services, own) = (s.clone(), stream.clone());
    let task = tokio::spawn(async move {
        let c = &services.codemie;
        if tokio::time::timeout(LIFE, to_the_end(c, &own, begin))
            .await
            .is_err()
        {
            own.finish_as_heard(State::Error, Some(lost()));
        }
        clear_later(&services);
    });
    stream.runs(task.abort_handle());
}

/// Frees what ended, once it was kept long enough.
fn clear_later(s: &Arc<Services>) {
    let s = Arc::downgrade(s);
    tokio::spawn(async move {
        tokio::time::sleep(streams::KEPT).await;
        if let Some(s) = s.upgrade() {
            s.codemie.held().chats.streams.clear();
        }
    });
}

fn lost() -> Fail {
    Fail::new(
        "offline",
        "Connect lost this answer. It may go on in CodeMie: open the chat again later",
    )
}

async fn to_the_end(c: &Codemie, stream: &Stream, begin: Begin) {
    let mut end = match begin {
        Begin::Opened(response) => {
            // A stop that came before there was anything to stop.
            if stream.is_stopping() {
                let _ = abort(c, &stream.chat, stream.under).await;
            }
            hear(c, stream, response, None).await
        }
        Begin::Join(chat) => rejoin(c, stream, &chat).await,
    };
    let (mut alone, mut joined) = (0, false);
    loop {
        if let End::Failed(f) = end {
            return stream.finish_as_heard(State::Error, Some(f));
        }
        let ended = stream.look(Live::ended);
        let chat = match settled(c, stream, ended).await {
            Ok(chat) => chat,
            Err(f) => return finish_unread(stream, ended, f),
        };
        stream.name(&chat);
        if stream.finish_as_stored(&chat) {
            return;
        }
        match stream.stored(&chat) {
            Some(answer) if answer.state == State::Waiting => {
                let calls: Vec<String> = answer.waiting().map(|step| step.id.clone()).collect();
                if stream.look(Live::waiting) != calls {
                    if ended == Ended::Waiting {
                        stream.is_foreign();
                    }
                    stream.change(|live| live.restart(answer));
                }
                alone += 1;
                let more = match alone <= ALONE && !stream.is_stopping() {
                    true => review::allow_alone(c, stream, &chat).await,
                    false => None,
                };
                let Some(response) = more else {
                    if !stream.wait() {
                        let pause = (answer.at, calls);
                        c.held_under(stream.under, |held| held.chats.tools.stop(&chat.id, pause));
                        stream.finish_as_heard(State::Stopped, None);
                    }
                    return;
                };
                if stream.is_stopping() {
                    let _ = abort(c, &stream.chat, stream.under).await;
                }
                end = hear(c, stream, response, None).await;
            }
            // It goes on, and only the connection ended.
            Some(_) => {
                if std::mem::replace(&mut joined, true) {
                    tokio::time::sleep(POLL).await;
                }
                end = rejoin(c, stream, &chat).await;
            }
            None => return stream.finish_as_heard(State::Error, Some(lost())),
        }
    }
}

/// Ends an answer whose chat can't be read (`why`): what was heard to its end is known all the same.
fn finish_unread(stream: &Stream, ended: Ended, why: Fail) {
    let (failed, good) = stream.look(|live| (live.error().cloned(), live.is_good()));
    let (state, error) = match (ended, failed) {
        (Ended::Waiting, _) if stream.wait() => return,
        (Ended::Waiting, _) => (State::Stopped, None),
        (_, Some(failed)) => (State::Error, Some(failed)),
        _ if stream.is_stopping() => (State::Stopped, None),
        (Ended::Closed, None) if good => (State::Done, None),
        (_, None) => (State::Error, Some(why)),
    };
    stream.finish_as_heard(state, error);
}

/// The stored chat, once it has what was heard: the server stores an answer right after its last
/// word. An answer that is on its way there is good only when its end wasn't heard.
async fn settled(c: &Codemie, stream: &Stream, ended: Ended) -> Result<Arc<Chat>, Fail> {
    let mut lost = 0;
    for look in 0.. {
        let chat = super::read(c, &stream.chat, stream.under).await;
        let is_there = |chat: &Arc<Chat>| {
            let state = stream.stored(chat).map(|a| a.state);
            match ended {
                Ended::Waiting => state == Some(State::Waiting),
                Ended::Closed => state.is_some_and(|s| s != State::Running),
                Ended::Unsaid if stream.is_stopping() => state.is_some_and(|s| s != State::Running),
                Ended::Unsaid => state.is_some(),
            }
        };
        match chat {
            Ok(chat) if is_there(&chat) => return Ok(chat),
            // Not what was heard; after a while that is all there is.
            Ok(chat) if look >= LOOKS => {
                let state = stream.stored(&chat).map(|a| a.state);
                return match (ended, state) {
                    (Ended::Waiting, Some(state)) if state.is_over() => Ok(chat),
                    _ => Err(self::lost()),
                };
            }
            Ok(_) => tokio::time::sleep(LOOK).await,
            Err(f) if matches!(f.code, "offline" | "slow" | "server") && lost < LOST => {
                lost += 1;
                // Its end is known; a page shouldn't wait long for the rest of it.
                if ended != Ended::Unsaid && lost > 2 {
                    return Err(f);
                }
                tokio::time::sleep(POLL_LATER).await;
            }
            Err(f) => return Err(f),
        }
    }
    Err(self::lost())
}

/// Hears an answer from its beginning that is on its way already. Where the server can't let
/// anybody join (another process of it gives the answer), it is asked until the answer is over.
async fn rejoin(c: &Codemie, stream: &Stream, chat: &Chat) -> End {
    let call = Call {
        under: Some(stream.under),
        ..Call::new(Method::GET, &["v1", CHATS, &stream.chat, "stream"])
    };
    let stored = stream.stored(chat).map(begun);
    let stored = stored.unwrap_or_else(|| Answer::begun(&stream.about.assistant));
    if let Ok(response) = c.open(call).await {
        match hear(c, stream, response, Some(stored)).await {
            End::Empty => {}
            end => return end,
        }
    }
    let (mut lost, mut wait) = (0, POLL);
    while lost < LOST {
        tokio::time::sleep(wait).await;
        wait = POLL_LATER;
        match super::head(c, &stream.chat, stream.under).await {
            Ok(chat) if chat.is_running() => lost = 0,
            Ok(_) => return End::Over,
            Err(f) if matches!(f.code, "offline" | "slow" | "server") => lost += 1,
            Err(f) => return End::Failed(f),
        }
    }
    End::Failed(self::lost())
}

/// Reads one body to its end. `again`: it says all of this answer once more, so what was heard of
/// it goes when the first of that comes.
async fn hear(
    c: &Codemie,
    stream: &Stream,
    mut response: Response,
    mut again: Option<Answer>,
) -> End {
    let mut splitter = Splitter::default();
    let mut heard = false;
    let mut lost = 0;
    loop {
        let quiet = if stream.is_stopping() {
            STOPPING
        } else {
            SILENCE
        };
        let bytes = tokio::select! {
            more = tokio::time::timeout(quiet, response.chunk()) => match more {
                Ok(Ok(Some(bytes))) => bytes,
                // Its end, or a broken connection: the stored chat knows which.
                Ok(_) if heard => return End::Over,
                Ok(_) => return End::Empty,
                Err(_) if stream.is_stopping() => return End::Over,
                Err(_) => {
                    match super::head(c, &stream.chat, stream.under).await {
                        Ok(chat) if chat.is_running() => lost = 0,
                        Ok(_) => return End::Over,
                        Err(_) if lost < 5 => lost += 1,
                        Err(_) => return End::Over,
                    }
                    continue;
                }
            },
            // From now on it has little time.
            () = stream.stop.notified() => continue,
        };
        lost = 0;
        let values = match splitter.waiting() + bytes.len() > api::LONG {
            false => splitter.push(&bytes),
            true => {
                let mut own = std::mem::take(&mut splitter);
                let done = api::aside(move || {
                    let values = own.push(&bytes);
                    (own, values)
                });
                match done.await {
                    Ok((own, values)) => {
                        splitter = own;
                        values
                    }
                    Err(f) => Err(f),
                }
            }
        };
        let values = match values {
            Ok(values) => values,
            Err(f) if f.code == "limit" => return End::Failed(too_long()),
            Err(f) => return End::Failed(f),
        };
        if values.is_empty() {
            continue;
        }
        heard = true;
        let over = stream.change(|live| {
            if let Some(answer) = again.take() {
                live.restart(&answer);
            }
            values.iter().for_each(|value| live.apply(value));
            live.over()
        });
        if over.is_some() {
            return End::Failed(too_long());
        }
    }
}

fn too_long() -> Fail {
    Fail::new(
        "limit",
        "This answer is longer than Connect can show. Read it in CodeMie",
    )
}
