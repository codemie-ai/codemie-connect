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
/// How many of them may read the whole chat before the last one.
const WHOLE: usize = 3;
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
        let text = turn.user.message();
        let mut body = json!({
            "conversation_id": chat, "text": text, "content_raw": *turn.user.text,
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
    let from = chat.as_ref().map_or(0, |chat| chat.length());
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
        from,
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
            let one = One { chat, under };
            let _ = super::delete(c, Doomed { one, clear: false }).await;
            return Err(f);
        }
    }
    Ok(chat)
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
        let before: Vec<_> = going.iter().map(|s| s.stopping(true)).collect();
        if let Err(f) = abort(c, id, under).await {
            // It goes on, unless a stop from before counts, and the page hears that this one failed.
            going
                .iter()
                .zip(before)
                .for_each(|(s, was)| s.stops_as(was));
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
    /// What came isn't an answer from there on.
    Garbled,
    /// It can't go on here.
    Failed(Fail),
    /// A tool ran that had to wait.
    Unasked,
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
            own.finish_as_heard(State::Error, Some(lost())).await;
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

fn unstopped() -> Fail {
    Fail::new(
        "server",
        "CodeMie didn't stop this answer. It may go on there: open the chat again later",
    )
}

/// Asks once more for a stop that came before there was anything to stop.
async fn abort_again(c: &Codemie, stream: &Stream) {
    if stream.is_stopping() && abort(c, &stream.chat, stream.under).await.is_err() {
        stream.goes_on_there();
    }
}

async fn to_the_end(c: &Codemie, stream: &Arc<Stream>, begin: Begin) {
    let mut end = match begin {
        Begin::Opened(response) => {
            abort_again(c, stream).await;
            hear(c, stream, response, None).await
        }
        Begin::Join(chat) => rejoin(c, stream, &chat, false).await,
    };
    let (mut alone, mut joined, mut garbled) = (0, false, false);
    loop {
        garbled |= matches!(end, End::Garbled);
        if let End::Unasked = end {
            return end_unasked(c, stream).await;
        }
        if let End::Failed(f) = end {
            if f.code == "limit" {
                c.held_under(stream.under, |held| held.chats.streams.give_up(stream));
            }
            return stream.finish_as_heard(State::Error, Some(f)).await;
        }
        let ended = stream.look(Live::ended);
        let chat = match settled(c, stream, ended).await {
            Ok(chat) => chat,
            Err(f) => return finish_unread(stream, ended, f).await,
        };
        stream.name(&chat);
        if stream.end_as_stored(&chat).await {
            return;
        }
        match stream.stored(&chat) {
            Some(answer) if answer.state == State::Waiting => {
                let calls: Vec<String> = answer.waiting().map(|step| step.id.clone()).collect();
                if stream.look(Live::waiting) != calls {
                    // Also when the connection just broke: it can be the pause of another one.
                    stream.is_foreign();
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
                        stream.finish_as_heard(State::Stopped, None).await;
                    }
                    return;
                };
                abort_again(c, stream).await;
                end = hear(c, stream, response, None).await;
            }
            // It goes on, and only the connection ended.
            Some(_) => {
                if std::mem::replace(&mut joined, true) {
                    tokio::time::sleep(POLL).await;
                }
                end = rejoin(c, stream, &chat, garbled).await;
            }
            None => return stream.finish_as_heard(State::Error, Some(lost())).await,
        }
    }
}

/// Stops an answer whose tools run though the server was told to ask before each of them. From now
/// on nothing counts as waiting there, for as long as this account is in use.
async fn end_unasked(c: &Codemie, stream: &Arc<Stream>) {
    c.held_under(stream.under, |held| held.chats.unguarded = true);
    stream.stopping(true);
    // The server says yes to a stop also when it reaches nobody; the stored chat knows.
    let is_over = abort(c, &stream.chat, stream.under).await.is_ok()
        && settled(c, stream, Ended::Unsaid).await.is_ok();
    let why = match is_over {
        true => "CodeMie ran a tool without asking, so Connect stopped this answer",
        false => {
            "CodeMie ran a tool without asking, and Connect couldn't stop this answer. It may go on there"
        }
    };
    let why = Fail::new("server", why);
    stream.finish_as_heard(State::Error, Some(why)).await;
}

/// Ends an answer whose chat can't be read (`why`): what was heard to its end is known all the same.
async fn finish_unread(stream: &Arc<Stream>, ended: Ended, why: Fail) {
    let (failed, good) = stream.look(|live| (live.error().cloned(), live.is_good()));
    let (state, error) = match (ended, failed) {
        (Ended::Waiting, _) if stream.wait() => return,
        (Ended::Waiting, _) => (State::Stopped, None),
        (_, Some(failed)) => (State::Error, Some(failed)),
        _ if stream.is_stopped() => (State::Stopped, None),
        _ if stream.is_stopping() => (State::Error, Some(unstopped())),
        (Ended::Closed, None) if good => (State::Done, None),
        (_, None) => (State::Error, Some(why)),
    };
    stream.finish_as_heard(state, error).await;
}

/// The stored chat, once it has what was heard: the server stores an answer right after its last
/// word. An answer that is on its way there is good only when its end wasn't heard.
async fn settled(c: &Codemie, stream: &Stream, ended: Ended) -> Result<Arc<Chat>, Fail> {
    let fits = |state: Option<State>| match ended {
        Ended::Waiting => state == Some(State::Waiting),
        Ended::Unsaid if !stream.is_stopping() => state.is_some(),
        _ => state.is_some_and(|s| s != State::Running),
    };
    let (mut look, mut whole, mut lost) = (0, 0, 0);
    loop {
        // The end of the chat tells whether it is worth reading as a whole, which few looks are.
        let read = async {
            if look < LOOKS {
                let end = super::head(c, &stream.chat, stream.under).await?;
                if whole >= WHOLE || !fits(stream.glimpse(&end)) {
                    return Ok(None);
                }
            }
            super::read(c, &stream.chat, stream.under).await.map(Some)
        };
        match read.await {
            Ok(Some(chat)) => {
                let state = stream.stored(&chat).map(Answer::goes);
                if fits(state) {
                    return Ok(chat);
                }
                whole += 1;
                // Not what was heard; after a while that is all there is.
                if look >= LOOKS {
                    if stream.is_stopping() && state == Some(State::Running) {
                        stream.goes_on_there();
                    }
                    return match (ended, state) {
                        (Ended::Waiting, Some(state)) if state.is_over() => Ok(chat),
                        _ => Err(self::lost()),
                    };
                }
            }
            Ok(None) => {}
            Err(f) if matches!(f.code, "offline" | "slow" | "server") && lost < LOST => {
                lost += 1;
                // Its end is known; a page shouldn't wait long for the rest of it.
                if ended != Ended::Unsaid && lost > 2 {
                    return Err(f);
                }
                tokio::time::sleep(POLL_LATER).await;
                continue;
            }
            Err(f) => return Err(f),
        }
        look += 1;
        tokio::time::sleep(LOOK).await;
    }
}

/// Hears an answer from its beginning that is on its way already. Where the server can't let
/// anybody join (another process of it gives the answer), or says something else (`garbled`), it is
/// asked until the answer is over.
async fn rejoin(c: &Codemie, stream: &Stream, chat: &Chat, garbled: bool) -> End {
    let call = Call {
        under: Some(stream.under),
        ..Call::new(Method::GET, &["v1", CHATS, &stream.chat, "stream"])
    };
    let stored = stream.stored(chat).map(begun);
    let stored = stored.unwrap_or_else(|| Answer::begun(&stream.about.assistant));
    let joins = async {
        match garbled {
            true => None,
            false => c.open(call).await.ok(),
        }
    };
    if let Some(response) = joins.await {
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
            Ok(end) if stream.glimpse(&end) == Some(State::Running) => lost = 0,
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
    let mut stops: Option<Instant> = None;
    loop {
        // An answer that is stopped has little time from then on, whatever still comes.
        let now = Instant::now();
        stops = match stream.is_stopping() {
            true => stops.or(Some(now + STOPPING)),
            false => None,
        };
        if stops.is_some_and(|end| end <= now) {
            return End::Over;
        }
        let until = stops.unwrap_or(now + SILENCE);
        let bytes = tokio::select! {
            more = tokio::time::timeout_at(until, response.chunk()) => match more {
                Ok(Ok(Some(bytes))) => bytes,
                // Its end, or a broken connection: the stored chat knows which.
                Ok(_) if heard => return End::Over,
                Ok(_) => return End::Empty,
                // Over, unless the stop failed meanwhile.
                Err(_) if stops.is_some() => continue,
                Err(_) => {
                    match super::head(c, &stream.chat, stream.under).await {
                        Ok(end) if stream.glimpse(&end) == Some(State::Running) => lost = 0,
                        Ok(_) => return End::Over,
                        Err(_) if lost < 5 => lost += 1,
                        Err(_) => return End::Over,
                    }
                    continue;
                }
            },
            () = stream.stop.notified() => continue,
        };
        lost = 0;
        let read = match splitter.waiting() + bytes.len() > api::LONG {
            false => Ok(splitter.read(&bytes)),
            true => {
                let mut own = std::mem::take(&mut splitter);
                let done = api::aside(move || {
                    let read = own.read(&bytes);
                    (own, read)
                });
                done.await.map(|(own, read)| {
                    splitter = own;
                    read
                })
            }
        };
        let (values, broke) = match read {
            Ok(read) => read,
            Err(f) => return End::Failed(f),
        };
        heard |= !values.is_empty();
        let (over, ran) = stream.change(|live| {
            if let Some(answer) = again.take_if(|_| !values.is_empty()) {
                live.restart(&answer);
            }
            values.iter().for_each(|value| live.apply(value));
            live.holds(splitter.waiting());
            (live.over(), live.ran_unasked())
        });
        if ran && stream.sent().is_some_and(|sent| sent.strict) {
            return End::Unasked;
        }
        let too_much = over.is_some() || broke.as_ref().is_some_and(|f| f.code == "limit");
        if too_much {
            return End::Failed(too_long());
        }
        if broke.is_some() {
            return End::Garbled;
        }
    }
}

pub(super) fn too_long() -> Fail {
    Fail::new(
        "limit",
        "This answer is longer than Connect can show. Read it in CodeMie",
    )
}
