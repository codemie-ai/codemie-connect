//! An answer from its first word to its end.
//!
//! The server gives an answer whether anybody listens or not; closing the connection doesn't stop
//! it. So an answer is followed until it is over: when the connection ends early, Connect joins the
//! answer again, or asks the server now and then how it goes. What the stored chat says in the end
//! is what counts. Nothing is ever sent a second time by itself.
//!
//! Whoever joins hears some answer of the chat that is on its way, and nothing there says whose it
//! is. So Connect joins only where its own one is the last and the only one without an end (`Spot`
//! knows which that is), what comes there is shown and nothing more, and neither how the answer
//! ends nor what its tools did is ever taken from it.
use super::super::stream::{Ended, Live, Splitter};
use super::send::{abort, begun};
use super::streams::Stream;
use super::*;
use reqwest::Response;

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
/// How often a chat is looked at whose answer can't be heard, and after how many quicker looks.
const POLL: Duration = Duration::from_millis(if cfg!(test) { 20 } else { 5000 });
const QUICK: usize = 5;
/// How often that may read the whole chat, to find an answer that isn't at its end any more.
const AGAIN: Duration = Duration::from_millis(if cfg!(test) { 200 } else { 60_000 });
/// How long an answer that something was stored after may stay as it is before Connect gives it up.
const LEFT: Duration = Duration::from_millis(if cfg!(test) { 1000 } else { 180_000 });
/// How often in a row the server may be out of reach before that.
const LOST: usize = 24;
/// How many pauses of one answer go on without the user.
const ALONE: usize = 50;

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
    /// What came isn't an answer from there on; or one that was joined had nothing to say.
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
pub(super) fn clear_later(s: &Arc<Services>) {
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

pub(super) fn too_long() -> Fail {
    Fail::new(
        "limit",
        "This answer is longer than Connect can show. Read it in CodeMie",
    )
}

/// The server can't be reached now, and maybe later.
fn is_away(f: &Fail) -> bool {
    matches!(f.code, "offline" | "slow" | "server")
}

async fn to_the_end(c: &Codemie, stream: &Arc<Stream>, mut begin: Begin) {
    let mut alone = 0;
    loop {
        let mut chat = match begin {
            Begin::Join(chat) => chat,
            Begin::Opened(response) => {
                // Once more for a stop that came before there was anything to stop.
                if stream.is_stopping() && abort(c, &stream.chat, stream.under).await.is_err() {
                    stream.goes_on_there();
                }
                let end = hear(c, stream, response, None, &mut None).await;
                match end {
                    End::Unasked => return end_unasked(c, stream).await,
                    End::Failed(f) => {
                        if f.code == "limit" {
                            c.held_under(stream.under, |held| held.chats.streams.give_up(stream));
                        }
                        return stream.finish_as_heard(State::Error, Some(f)).await;
                    }
                    _ => {}
                }
                let ended = stream.look(Live::ended);
                match settled(c, stream, ended).await {
                    Ok(chat) => chat,
                    Err(f) => return finish_unread(stream, ended, f).await,
                }
            }
        };
        let own = stream.stored(&chat);
        // Only the connection ended.
        if own.is_some_and(|(_, a)| a.goes() == State::Running) {
            chat = match rejoin(c, stream, chat).await {
                Ok(chat) => chat,
                Err(f) => return finish_unread(stream, Ended::Unsaid, f).await,
            };
        }
        stream.name(&chat);
        if let Some(policy) = stream.unkept(&chat) {
            let _ = keep(c, &chat.id, stream.under, policy).await;
        }
        // It is over too when that work broke off.
        if stream.end_as_stored(&chat).await || stream.state().is_over() {
            return;
        }
        let Some((_, answer)) = stream.stored(&chat) else {
            return finish_unread(stream, Ended::Unsaid, lost()).await;
        };
        stream.change(|live| live.pauses(answer));
        alone += 1;
        let more = match alone <= ALONE && !stream.is_stopping() {
            true => review::allow_alone(c, stream, &chat).await,
            false => None,
        };
        let Some(response) = more else {
            if !stream.wait() {
                let calls = stream.look(Live::waiting);
                c.held_under(stream.under, |held| held.chats.tools.stop(&chat.id, calls));
                stream.finish_as_heard(State::Stopped, None).await;
            }
            return;
        };
        begin = Begin::Opened(response);
    }
}

/// Stops an answer whose tools run though the server was told to ask before each of them. From now
/// on nothing counts as waiting there, for as long as this account is in use, and nobody asks
/// before the next message.
async fn end_unasked(c: &Codemie, stream: &Arc<Stream>) {
    c.held_under(stream.under, |held| {
        held.chats.tools.ran_unasked(&stream.chat)
    });
    stream.stop();
    // The server says yes to a stop also when it reaches nobody; the stored chat knows.
    let is_over = abort(c, &stream.chat, stream.under).await.is_ok()
        && settled(c, stream, Ended::Unsaid).await.is_ok();
    let why = match is_over {
        true => "CodeMie ran a tool without asking, so Connect stopped this answer",
        false => {
            "CodeMie ran a tool without asking, and Connect couldn't stop this answer. It may go on there"
        }
    };
    let why = format!("{why}. If you send it again, its tools run without asking");
    let why = Fail::new("server", why);
    stream.finish_as_heard(State::Error, Some(why)).await;
}

/// Ends an answer whose end isn't stored, or can't be read (`why`): what was heard to its end is
/// known all the same.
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

/// The stored chat, once it has what a body of Connect's own said: the server stores an answer right
/// after its last word. One that is on its way there is good only when its end wasn't heard.
async fn settled(c: &Codemie, stream: &Stream, ended: Ended) -> Result<Arc<Chat>, Fail> {
    let fits = |answer: &Answer| match ended {
        Ended::Waiting => answer.goes() == State::Waiting,
        Ended::Unsaid if !stream.is_stopping() => true,
        _ => answer.goes() != State::Running,
    };
    let (mut look, mut whole, mut away) = (0, 0, 0);
    loop {
        // The end of the chat tells whether it is worth reading as a whole, which few looks are.
        let read = async {
            if look < LOOKS {
                let end = super::head(c, &stream.chat, stream.under).await?;
                let is_worth = match stream.glimpse(&end) {
                    Some(answer) => whole < WHOLE && fits(answer),
                    None => whole == 0,
                };
                if !is_worth {
                    return Ok(None);
                }
            }
            super::read(c, &stream.chat, stream.under).await.map(Some)
        };
        match read.await {
            Ok(Some(chat)) => {
                let own = stream.stored(&chat).map(|(_, answer)| answer);
                if own.is_some_and(fits) {
                    return Ok(chat);
                }
                whole += 1;
                // Not what was heard; after a while that is all there is.
                if look >= LOOKS {
                    if own.is_some_and(|a| a.goes() == State::Running) {
                        stream.goes_on_there();
                    }
                    return match own {
                        Some(a) if ended == Ended::Waiting && a.goes().is_over() => Ok(chat),
                        _ => Err(lost()),
                    };
                }
            }
            Ok(None) => {}
            Err(f) => {
                // When its end is known, a page shouldn't wait long for the rest of it.
                let is_open = ended == Ended::Unsaid && !stream.is_stopping();
                if !is_away(&f) || away >= if is_open { LOST } else { 3 } {
                    return Err(f);
                }
                away += 1;
                tokio::time::sleep(POLL).await;
                continue;
            }
        }
        look += 1;
        tokio::time::sleep(LOOK).await;
    }
}

/// Whether the answer is on its way, by its own entry.
async fn runs(c: &Codemie, stream: &Stream) -> Result<bool, Fail> {
    let is_running = |answer: &Answer| answer.goes() == State::Running;
    let end = super::head(c, &stream.chat, stream.under).await?;
    if let Some(own) = stream.glimpse(&end) {
        return Ok(is_running(own));
    }
    let chat = super::read(c, &stream.chat, stream.under).await?;
    Ok(stream.stored(&chat).is_some_and(|(_, own)| is_running(own)))
}

/// Whether an answer that the user stopped had its time to end. `since`: when that began.
fn is_due(stream: &Stream, since: &mut Option<Instant>) -> bool {
    let now = Instant::now();
    *since = stream.is_stopping().then(|| since.unwrap_or(now));
    since.is_some_and(|since| now >= since + STOPPING)
}

/// The stored chat, once an answer that Connect doesn't hear any more isn't on its way there. Until
/// then it is joined where whoever joins hears this one, and else only looked at: also where the
/// server lets nobody join, because another process of it gives the answer.
async fn rejoin(c: &Codemie, stream: &Stream, mut chat: Arc<Chat>) -> Result<Arc<Chat>, Fail> {
    let (mut joins, mut looks, mut away, mut stops) = (true, 0, 0, None);
    // When the whole chat was read, whether it said something else than its end, and since when the
    // answer isn't the last one there and stays as it is.
    let (mut read, mut differs) = (Instant::now(), false);
    let (mut same, mut size) = (Instant::now(), 0);
    loop {
        // Not before the chat was looked at again: what is on its way there can be another one.
        if away == 0 && (looks == 0 || looks >= QUICK) {
            let own = chat.open(LIFE);
            if let Some(own) = own.filter(|own| joins && stream.is(&own.key)) {
                let began = Instant::now();
                match join(c, stream, own, &mut stops).await {
                    Ok(is_use) => {
                        joins = is_use;
                        // One that broke at once is tried again no faster than the chat is looked at.
                        if began.elapsed() > POLL {
                            looks = 0;
                        }
                    }
                    // Later, when the server can be reached again.
                    Err(f) => joins = is_away(&f),
                }
            }
        }
        let is_quick = looks < QUICK || stream.is_stopping();
        looks += 1;
        tokio::select! {
            () = tokio::time::sleep(if is_quick { LOOK } else { POLL }) => {}
            () = stream.told.notified() => {}
        }
        let look = async {
            let end = super::head(c, &stream.chat, stream.under).await?;
            let (now, own) = (Instant::now(), stream.glimpse(&end));
            let is_last = end.last().is_some_and(|(_, last)| stream.is(&last.key));
            // Whatever comes after it can be what others hear there.
            joins &= is_last;
            if is_last || own.is_some_and(|a| a.size() != size) {
                (same, size) = (now, own.map_or(0, Answer::size));
            }
            let is_left = now >= same + LEFT;
            let is_enough = match own.map(Answer::goes) {
                Some(State::Running) => !is_left,
                Some(_) => differs && now < read + AGAIN,
                None => now < read + AGAIN,
            };
            if is_enough {
                return Ok(None);
            }
            read = now;
            let chat = super::read(c, &stream.chat, stream.under).await?;
            Ok(Some((chat, is_left)))
        };
        match look.await {
            Ok(found) => {
                away = 0;
                if let Some((now, is_left)) = found {
                    match stream.stored(&now).map(|(_, own)| own.goes()) {
                        Some(State::Running) if !is_left => (chat, differs) = (now, true),
                        Some(State::Running) | None => return Err(lost()),
                        Some(_) => return Ok(now),
                    }
                }
            }
            Err(f) if is_away(&f) && away < LOST => away += 1,
            Err(f) => return Err(f),
        }
        if is_due(stream, &mut stops) {
            if away == 0 {
                stream.goes_on_there();
            }
            return Err(lost());
        }
    }
}

/// Joins an answer that is on its way (`own`), and hears all of it from its beginning. `false`: that
/// is no use here.
async fn join(
    c: &Codemie,
    stream: &Stream,
    own: &Answer,
    stops: &mut Option<Instant>,
) -> Result<bool, Fail> {
    let call = Call {
        under: Some(stream.under),
        ..Call::new(Method::GET, &["v1", CHATS, &stream.chat, "stream"])
    };
    let response = c.open(call).await?;
    let end = hear(c, stream, response, Some(begun(own)), stops).await;
    if let End::Failed(_) = end {
        // More than Connect can show, whoever's it is.
        stream.change(|live| live.join(&begun(own)));
    }
    Ok(matches!(end, End::Over))
}

/// Reads one body to its end. `again`: whoever joins hears all of an answer once more, so what was
/// said before goes when the first of that comes.
async fn hear(
    c: &Codemie,
    stream: &Stream,
    mut response: Response,
    mut again: Option<Answer>,
    stops: &mut Option<Instant>,
) -> End {
    let mut splitter = Splitter::default();
    let (is_joined, mut heard) = (again.is_some(), false);
    let mut away = 0;
    loop {
        // An answer that is stopped has little time from then on, whatever still comes.
        if is_due(stream, stops) {
            return End::Over;
        }
        let until = stops.map_or(Instant::now() + SILENCE, |since| since + STOPPING);
        let bytes = tokio::select! {
            more = tokio::time::timeout_at(until, response.chunk()) => match more {
                Ok(Ok(Some(bytes))) => bytes,
                // Nobody can join it here.
                Ok(Ok(None)) if is_joined && !heard => return End::Garbled,
                // Its end, or a broken connection: the stored chat knows which.
                Ok(_) => return End::Over,
                // Over, unless the stop failed meanwhile.
                Err(_) if stops.is_some() => continue,
                Err(_) => {
                    match runs(c, stream).await {
                        Ok(true) => away = 0,
                        Err(_) if away < 5 => away += 1,
                        _ => return End::Over,
                    }
                    continue;
                }
            },
            () = stream.told.notified() => continue,
        };
        away = 0;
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
                live.join(&answer);
            }
            values.iter().for_each(|value| live.apply(value));
            live.holds(splitter.waiting());
            (live.over(), live.ran_unasked())
        });
        let is_strict = |sent: &tools::Sent| sent.strict;
        if ran && stream.about.sent.as_ref().is_some_and(is_strict) {
            return End::Unasked;
        }
        let too_much = over || broke.as_ref().is_some_and(|f| f.code == "limit");
        if too_much {
            return End::Failed(too_long());
        }
        if broke.is_some() {
            return End::Garbled;
        }
    }
}
