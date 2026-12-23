//! The answers Connect follows, and those that ended just now. Each belongs to one plugin and one
//! account, and has a lock of its own, so that a long one never holds up another. They end with the
//! plugin or the account; what a page does, or doesn't, changes nothing about them.
//!
//! In one chat one answer is on its way at a time, whoever asked: `take` reserves the chat before
//! anything is sent there.
use super::super::session::Held;
use super::super::stream::{failed, Live, SIZE};
use super::tools::Sent;
use super::*;
use crate::plugins::services::cas::sha_hex;
use rand::RngCore;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{watch, Notify};
use tokio::task::AbortHandle;

/// Answers that are on their way at once.
pub(super) const RUNNING: usize = 6;
/// All that are kept, how much they may take together, and how long one that ended stays.
const MANY: usize = 32;
const TOGETHER: usize = if cfg!(test) { SIZE / 2 } else { RUNNING * SIZE };
/// The most chats whose last answer was given up.
const CHATS: usize = 500;
pub(super) const KEPT: Duration = Duration::from_secs(5 * 60);
/// How long a page waits for something new, and how long what is new gathers.
const WAIT: Duration = Duration::from_secs(25);
const GATHER: Duration = Duration::from_millis(40);

/// What an answer is to.
pub(super) struct About {
    /// The assistant that gives it. The decisions on its calls go to that one.
    pub assistant: String,
    /// The question, with the answers it had before.
    pub turn: Turn,
    /// The question alone. A turn can have others, and only this one tells its answer.
    pub asked: Arc<str>,
    /// Its place in the server's list; when Connect sent the message (`sent`), the first it can have.
    pub from: usize,
    /// How the message was sent; `None`: not from here, or before Connect was started.
    pub sent: Option<Sent>,
}

pub(super) struct Stream {
    pub id: String,
    pub plugin: String,
    pub chat: String,
    pub under: u64,
    pub about: About,
    /// What `about` takes in memory, and the answer.
    weight: usize,
    size: AtomicUsize,
    /// The chat's name, once it has one.
    name: Mutex<Option<String>>,
    live: Mutex<Live>,
    news: watch::Sender<News>,
    run: Mutex<Run>,
    /// Told when the user wants it to stop.
    pub stop: Notify,
}

/// What others ask of a stream, without waiting for those who read or change the answer.
#[derive(Clone, Copy)]
struct News {
    version: u64,
    state: State,
    /// It isn't kept any more: the code of why.
    gone: Option<&'static str>,
}

struct Run {
    task: Option<AbortHandle>,
    /// When it came to a pause or its end.
    since: Instant,
    stopping: Stopping,
    /// The user let all later calls of this answer run.
    whole: bool,
    spot: Spot,
}

/// Whether the user wants an answer to stop.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Stopping {
    No,
    Asked,
    /// The server didn't take the stop: the answer may go on there.
    Unheard,
}

/// A question: its words, or for an answer that is only remembered what tells them from others.
#[derive(Clone)]
enum Asked {
    Words(Arc<str>),
    Mark(String),
}

impl Asked {
    fn is(&self, words: &str) -> bool {
        match self {
            Asked::Words(own) => **own == *words,
            Asked::Mark(mark) => *mark == sha_hex(words.as_bytes()),
        }
    }

    fn mark(&self) -> Asked {
        match self {
            Asked::Words(words) => Asked::Mark(sha_hex(words.as_bytes())),
            Asked::Mark(mark) => Asked::Mark(mark.clone()),
        }
    }
}

/// Where an answer stands in its chat. The server gives it no name: when one ends, the last pair of
/// its turn goes, whoever's that is, and the finished one comes to the end of the list.
#[derive(Clone)]
struct Spot {
    turn: usize,
    /// What was asked, and the first place in the server's list that the answer can have.
    asked: Asked,
    from: usize,
    /// Its place, once it was seen there. Another answer of the same turn, given in CodeMie's own
    /// window, has another one.
    place: Option<usize>,
    /// Nobody can say that the message of this answer is the one Connect sent.
    foreign: bool,
}

impl Spot {
    /// This answer in its chat, read as a whole.
    fn find<'a>(&mut self, chat: &'a Chat) -> Option<&'a Answer> {
        let answers = chat.turn(self.turn)?.answers.iter();
        // Somebody else may have asked something in this very moment: that is never the own one.
        let own = answers.filter(|a| a.at >= Some(self.from) && self.asked.is(&a.asked));
        let own: Vec<&Answer> = own.collect();
        let last = *own.last()?;
        // It stays where it was seen. An entry that was left behind there has no end.
        let is_there = |a: &&&Answer| a.at == self.place && (!a.unended || a.at == last.at);
        if let Some(there) = own.iter().find(is_there) {
            return Some(there);
        }
        // Another one has the same words, or its place: nobody can say any more whose is whose.
        self.foreign |= self.place.is_some() || own.len() > 1;
        self.place = last.at;
        Some(last)
    }

    /// How this answer goes, by no more than the end of its chat, where places say nothing.
    fn glimpse(&self, end: &Chat) -> Option<State> {
        let turn = end.turn(self.turn);
        let own = turn.and_then(|t| t.answers.iter().rfind(|a| self.asked.is(&a.asked)));
        own.map(Answer::goes)
            .or_else(|| end.last().map(|(_, a)| a.state))
    }
}

impl Stream {
    pub fn new(
        who: &Caller,
        chat: &str,
        name: Option<String>,
        under: u64,
        about: About,
        live: Live,
    ) -> Arc<Stream> {
        let mut random = [0u8; 16];
        rand::rngs::OsRng.fill_bytes(&mut random);
        let news = News {
            version: live.version(),
            state: live.state(),
            gone: None,
        };
        // One that was there already can move forward too, as far as the last one like it.
        let same = about.turn.answers.iter().filter(|a| a.asked == about.asked);
        let behind = same.filter_map(|a| a.at).max().map_or(0, |at| at + 1);
        let known = about.sent.is_none();
        let spot = Spot {
            turn: about.turn.index,
            asked: Asked::Words(about.asked.clone()),
            from: if known { behind } else { about.from },
            place: known.then_some(about.from),
            foreign: false,
        };
        Arc::new(Stream {
            id: random.iter().map(|b| format!("{b:02x}")).collect(),
            plugin: who.p.id.clone(),
            chat: chat.into(),
            under,
            weight: about.turn.size(),
            size: AtomicUsize::new(live.size()),
            about,
            name: Mutex::new(name),
            live: Mutex::new(live),
            news: watch::channel(news).0,
            run: Mutex::new(Run {
                task: None,
                since: Instant::now(),
                stopping: Stopping::No,
                whole: false,
                spot,
            }),
            stop: Notify::new(),
        })
    }

    pub fn look<T>(&self, see: impl FnOnce(&Live) -> T) -> T {
        see(&lock(&self.live))
    }

    /// Changes what is known of the answer, and tells those who wait for it.
    pub fn change<T>(&self, change: impl FnOnce(&mut Live) -> T) -> T {
        let (done, version, state) = {
            let mut live = lock(&self.live);
            let done = change(&mut live);
            self.size.store(live.size(), Ordering::Relaxed);
            (done, live.version(), live.state())
        };
        self.news.send_if_modified(|news| {
            let more = version > news.version;
            if more {
                (news.version, news.state) = (version, state);
            }
            more
        });
        done
    }

    pub fn state(&self) -> State {
        self.news.borrow().state
    }

    fn size(&self) -> usize {
        self.size.load(Ordering::Relaxed) + self.weight
    }

    /// Some calls wait for the user. `false`: they stopped the answer meanwhile.
    pub fn wait(&self) -> bool {
        let mut run = lock(&self.run);
        let waits = run.stopping == Stopping::No;
        if waits {
            run.since = Instant::now();
            self.change(Live::wait);
        }
        waits
    }

    /// Brings a stream that waits in line with its chat, which was read since `began`. `false`:
    /// the answer goes on elsewhere, or is gone, so there is nothing to show here.
    async fn agree(self: &Arc<Self>, chat: &Arc<Chat>, began: Instant) -> bool {
        if self.state() != State::Waiting || self.since() >= began {
            return true;
        }
        match self.stored(chat) {
            Some(answer) if answer.state == State::Waiting => {
                let calls: Vec<_> = answer.waiting().map(|step| step.id.clone()).collect();
                self.change(|live| {
                    // Another pause of the same answer.
                    if live.state() == State::Waiting && live.waiting() != calls {
                        live.restart(answer);
                    }
                });
                true
            }
            _ => self.end_as_stored(chat).await,
        }
    }

    /// It is over. `turn`: what the page keeps of it.
    pub fn finish(&self, state: State, error: Option<Fail>, turn: Value) {
        lock(&self.run).since = Instant::now();
        self.change(|live| live.finish(state, error, turn));
    }

    /// `finish_as_stored`, where a long answer holds nobody up.
    pub async fn end_as_stored(self: &Arc<Self>, chat: &Arc<Chat>) -> bool {
        let (own, chat) = (self.clone(), chat.clone());
        let size = self.size() + chat.size();
        let done = apart(size, move || own.finish_as_stored(&chat)).await;
        done.unwrap_or(false)
    }

    /// Over as the stored chat has it. `false`: there it isn't over, or isn't at all.
    pub fn finish_as_stored(&self, chat: &Chat) -> bool {
        let Some(answer) = self.stored(chat).filter(|a| a.goes().is_over()) else {
            return false;
        };
        let state = answer.state;
        let error = (state == State::Error).then(|| {
            let known = self.look(|live| live.error().cloned());
            known.unwrap_or_else(|| failed(""))
        });
        let mut turn = chat
            .turn(self.about.turn.index)
            .cloned()
            .unwrap_or_else(|| self.about.turn.clone());
        // A stopped or failed answer can be stored without what was already said.
        if let Some(last) = turn.answers.iter_mut().find(|a| a.at == answer.at) {
            let heard = self.look(|live| live.answer(state, Answer::begun(&self.about.assistant)));
            if last.text.trim().is_empty() {
                last.text = heard.text;
            }
            if last.steps.is_empty() {
                last.steps = heard.steps;
            }
            last.error = error.clone();
        }
        self.name(chat);
        self.finish(state, error, turn.json());
        true
    }

    /// Over with what was heard of it here, when the server has nothing better. A long answer holds
    /// nobody up here either.
    pub async fn finish_as_heard(self: &Arc<Self>, state: State, error: Option<Fail>) {
        let own = self.clone();
        let finish = move || {
            let begun = Answer {
                error: error.clone(),
                ..Answer::begun(&own.about.assistant)
            };
            let answer = own.look(|live| live.answer(state, begun));
            let mut turn = own.about.turn.clone();
            turn.answers.push(answer);
            own.finish(state, error, turn.json());
        };
        let _ = apart(self.size(), finish).await;
    }

    /// This answer as the stored chat has it.
    pub fn stored<'a>(&self, chat: &'a Chat) -> Option<&'a Answer> {
        lock(&self.run).spot.find(chat)
    }

    /// How it goes, by the end of its chat.
    pub fn glimpse(&self, end: &Chat) -> Option<State> {
        lock(&self.run).spot.glimpse(end)
    }

    /// Why it failed, when the server has it as failed too (`state`), or as stopped, and it was
    /// Connect that stopped it.
    pub fn why(&self, state: State) -> Option<Fail> {
        let strict = self.about.sent.as_ref().is_some_and(|sent| sent.strict);
        self.look(|live| {
            let own_stop = state == State::Stopped && strict && live.ran_unasked();
            let known = live.error().filter(|_| state == State::Error || own_stop);
            known.cloned()
        })
    }

    /// How its message was sent; `None`: Connect doesn't know.
    pub fn sent(&self) -> Option<Sent> {
        let is_foreign = lock(&self.run).spot.foreign;
        self.about.sent.clone().filter(|_| !is_foreign)
    }

    /// The same for the answer at this place.
    pub fn sent_at(&self, place: usize) -> Option<Sent> {
        let is_there = lock(&self.run).spot.place == Some(place);
        self.sent().filter(|_| is_there)
    }

    /// What is stored isn't what was heard.
    pub fn is_foreign(&self) {
        let mut run = lock(&self.run);
        (run.spot.foreign, run.whole) = (true, false);
    }

    pub fn name(&self, chat: &Chat) {
        if chat.name.is_some() {
            *lock(&self.name) = chat.name.clone();
        }
    }

    /// What goes on for it: ends with the stream.
    pub fn runs(&self, task: AbortHandle) {
        let old = lock(&self.run).task.replace(task);
        // Gone before its work began.
        if self.news.borrow().gone.is_some() {
            self.abort();
        }
        drop(old);
    }

    fn abort(&self) {
        if let Some(task) = lock(&self.run).task.take() {
            task.abort();
        }
    }

    /// It isn't kept any more. The answer itself goes on at the server.
    fn leave(&self, why: &'static str) {
        self.news.send_modify(|news| {
            news.gone.get_or_insert(why);
        });
        self.abort();
    }

    /// The user wants it to stop, or changed their mind. How it was before.
    pub fn stopping(&self, yes: bool) -> Stopping {
        let now = if yes { Stopping::Asked } else { Stopping::No };
        let before = std::mem::replace(&mut lock(&self.run).stopping, now);
        if yes {
            self.stop.notify_one();
        }
        before
    }

    /// The server didn't take the last stop, so an earlier one counts as it did (`before`).
    pub fn stops_as(&self, before: Stopping) {
        let mut run = lock(&self.run);
        if run.stopping == Stopping::Asked {
            run.stopping = before;
        }
    }

    pub fn is_stopping(&self) -> bool {
        lock(&self.run).stopping != Stopping::No
    }

    /// The server didn't take the stop.
    pub fn goes_on_there(&self) {
        let mut run = lock(&self.run);
        if run.stopping == Stopping::Asked {
            run.stopping = Stopping::Unheard;
        }
    }

    /// It was stopped, as far as anybody here knows.
    pub fn is_stopped(&self) -> bool {
        lock(&self.run).stopping == Stopping::Asked
    }

    pub fn allow_whole(&self) {
        lock(&self.run).whole = true;
    }

    pub fn is_whole(&self) -> bool {
        lock(&self.run).whole
    }

    fn since(&self) -> Instant {
        lock(&self.run).since
    }

    /// A step with all that is kept of it.
    pub fn step(&self, id: &str) -> Option<Value> {
        self.look(|live| live.step(id).map(|s| s.whole()))
    }

    /// Puts this answer among the turns of a page, when the stored chat didn't have it yet, and
    /// marks its turn.
    pub fn join_in(&self, chat: &Chat, turns: &mut Vec<Value>) {
        let index = self.about.turn.index;
        let own = self.stored(chat);
        if let Some(own) = own.filter(|own| own.unended) {
            // On its way, though something was stored after it.
            let mut answers = chat.turn(index).into_iter().flat_map(|t| &t.answers);
            let n = answers.position(|a| a.at == own.at).unwrap_or_default();
            if let Some(turn) = turns.iter_mut().find(|t| t["index"] == index) {
                turn["answers"][n]["state"] = json!(self.state().word());
            }
        }
        if own.is_none() {
            let begun = Answer::begun(&self.about.assistant).json();
            match turns.iter_mut().find(|t| t["index"] == index) {
                Some(turn) => {
                    turn["user"] = self.about.turn.json()["user"].take();
                    if let Some(answers) = turn["answers"].as_array_mut() {
                        answers.push(begun);
                    }
                }
                None => {
                    let mut turn = self.about.turn.json();
                    turn["answers"] = json!([begun]);
                    turns.push(turn);
                }
            }
        }
        if let Some(turn) = turns.iter_mut().find(|t| t["index"] == index) {
            turn["stream"] = json!(self.id);
        }
    }
}

/// All streams of the account.
#[derive(Default)]
pub(in super::super) struct Streams {
    all: Vec<Arc<Stream>>,
    /// Where something is about to begin.
    taken: Vec<Taken>,
    count: u64,
    /// By their chats: the answers that Connect stopped following because they are too much for it.
    /// Whoever joined them again would hear all of that once more.
    given_up: HashMap<String, Spot>,
}

struct Taken {
    n: u64,
    /// `None`: a chat that isn't made yet.
    chat: Option<String>,
    /// It will be an answer.
    answers: bool,
    /// The user stopped it before it began.
    stopped: bool,
}

impl Streams {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.all.len()
    }

    /// Drops what ended long ago, then the oldest that don't run while all are too many or too big.
    pub fn clear(&mut self) {
        self.all
            .retain(|s| !s.state().is_over() || s.since().elapsed() < KEPT);
        let size = |all: &[Arc<Stream>]| all.iter().map(|s| s.size()).sum::<usize>();
        while self.all.len() > MANY || size(&self.all) > TOGETHER {
            let idle = self.all.iter().enumerate();
            let idle = idle.filter(|(_, s)| s.state() != State::Running);
            let Some((at, _)) = idle.min_by_key(|(_, s)| (!s.state().is_over(), s.since())) else {
                break;
            };
            self.all.remove(at).leave("not_found");
        }
    }

    fn take(&mut self, chat: Option<&str>, answers: bool) -> Result<u64, Fail> {
        if chat.is_some_and(|chat| self.is_answering(chat)) {
            return Err(Fail::new("busy", "CodeMie is still answering in this chat"));
        }
        let running = self
            .all
            .iter()
            .filter(|s| s.state() == State::Running)
            .count();
        let coming = self.taken.iter().filter(|t| t.answers).count();
        if answers && running + coming >= RUNNING {
            return Err(Fail::new(
                "limit",
                "CodeMie is already answering in six chats. Wait for one of them, or stop it",
            ));
        }
        self.count += 1;
        self.taken.push(Taken {
            n: self.count,
            chat: chat.map(String::from),
            answers,
            stopped: false,
        });
        Ok(self.count)
    }

    /// Whether an answer is on its way in this chat, or something else is about to happen there.
    pub fn is_answering(&self, chat: &str) -> bool {
        let runs = |s: &Arc<Stream>| s.chat == chat && s.state() == State::Running;
        self.is_taken(chat) || self.all.iter().any(runs)
    }

    fn is_taken(&self, chat: &str) -> bool {
        self.taken.iter().any(|t| t.chat.as_deref() == Some(chat))
    }

    /// The streams of this chat that aren't over, whoever's.
    pub(super) fn going_in(&self, chat: &str) -> Vec<Arc<Stream>> {
        let all = self.all.iter().filter(|s| s.chat == chat);
        all.filter(|s| !s.state().is_over()).cloned().collect()
    }

    /// This plugin's stream of this chat that isn't over.
    pub(super) fn going(&self, plugin: &str, chat: &str) -> Option<Arc<Stream>> {
        let mut all = self.going_in(chat).into_iter().rev();
        all.find(|s| s.plugin == plugin)
    }

    /// The answer of this stream is more than Connect can follow.
    pub(super) fn give_up(&mut self, stream: &Stream) {
        if self.given_up.len() >= CHATS {
            self.given_up.clear();
        }
        let mut spot = lock(&stream.run).spot.clone();
        spot.asked = spot.asked.mark();
        self.given_up.insert(stream.chat.clone(), spot);
    }

    /// The plugin's stream of the last answer in this chat, when it failed.
    pub(super) fn failed(&self, plugin: &str, chat: &Chat) -> Option<Arc<Stream>> {
        let (_, last) = chat.last()?;
        let is = |s: &&Arc<Stream>| {
            let is_its = || s.stored(chat).is_some_and(|a| a.at == last.at);
            let of = (s.plugin.as_str(), s.chat.as_str(), s.state());
            of == (plugin, chat.id.as_str(), State::Error) && is_its()
        };
        self.all.iter().rev().find(is).cloned()
    }

    /// Whether what is on its way in this chat, read as a whole, was given up.
    pub fn is_given_up(&mut self, chat: &Chat) -> bool {
        let running = chat.last().filter(|(_, a)| a.state == State::Running);
        let spot = self.given_up.get_mut(&chat.id);
        let (Some((_, last)), Some(spot)) = (running, spot) else {
            return false;
        };
        spot.find(chat).is_some_and(|own| own.at == last.at)
    }

    /// What is about to begin in this chat doesn't.
    pub fn stop_taken(&mut self, chat: &str) {
        let here = self.taken.iter_mut();
        here.filter(|t| t.chat.as_deref() == Some(chat))
            .for_each(|t| t.stopped = true);
    }

    /// The stream of one answer of a chat.
    pub(super) fn of_answer(
        &self,
        plugin: &str,
        chat: &str,
        turn: usize,
        answer: usize,
    ) -> Option<Arc<Stream>> {
        let is = |s: &&Arc<Stream>| {
            let about = &s.about.turn;
            s.plugin == plugin
                && s.chat == chat
                && about.index == turn
                && about.answers.len() == answer
        };
        self.all.iter().rev().find(is).cloned()
    }

    /// `chat.running`.
    pub fn of_plugin(&mut self, plugin: &str) -> Value {
        self.clear();
        let mine = self.all.iter().filter(|s| s.plugin == plugin);
        let one = |s: &Arc<Stream>| json!({"chat": s.chat, "name": *lock(&s.name), "stream": s.id, "state": s.state().word()});
        mine.map(one).collect()
    }

    /// Ends those that `which` says.
    fn end(&mut self, why: &'static str, which: impl Fn(&Stream) -> bool) {
        self.all.retain(|s| {
            let ends = which(s);
            if ends {
                s.leave(why);
            }
            !ends
        });
    }

    pub fn end_all(&mut self, why: &'static str) {
        self.end(why, |_| true);
    }

    pub fn end_plugin(&mut self, plugin: &str) {
        self.end("not_found", |s| s.plugin == plugin);
    }

    pub fn end_chat(&mut self, chat: &str) {
        self.given_up.remove(chat);
        self.end("not_found", |s| s.chat == chat);
    }

    pub fn end_one(&mut self, id: &str) {
        self.end("not_found", |s| s.id == id);
    }
}

/// A chat, or a new one, where something is about to begin. Free again when it is dropped.
pub(super) struct Slot<'a> {
    c: &'a Codemie,
    under: u64,
    n: u64,
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let n = self.n;
        let free = |held: &mut Held| held.chats.streams.taken.retain(|t| t.n != n);
        self.c.held_under(self.under, free);
    }
}

impl Slot<'_> {
    /// Fails when the user stopped this before it began, or the account changed.
    pub fn still(&self) -> Result<(), Fail> {
        self.still_in(&self.c.held())
    }

    fn still_in(&self, held: &Held) -> Result<(), Fail> {
        match self.mine(held) {
            Some(taken) if !taken.stopped => Ok(()),
            _ => Err(Fail::of("cancelled")),
        }
    }

    fn mine<'a>(&self, held: &'a Held) -> Option<&'a Taken> {
        let mut taken = held.chats.streams.taken.iter();
        taken.find(|t| held.generation == self.under && t.n == self.n)
    }

    /// The user stopped this before it began.
    pub fn is_stopped(&self) -> bool {
        self.mine(&self.c.held()).is_some_and(|taken| taken.stopped)
    }

    /// Keeps a stream, unless its account or its plugin went while it was made, or it was stopped
    /// before it began. `join`: when the plugin follows this answer already, that stream it is.
    pub fn keep(&self, who: &Caller, stream: Arc<Stream>, join: bool) -> Result<Arc<Stream>, Fail> {
        let mut held = self.c.held();
        self.still_in(&held)?;
        self.c.still_loaded(who)?;
        let streams = &mut held.chats.streams;
        let own = streams.going(&who.p.id, &stream.chat);
        if let Some(own) = own.filter(|_| join) {
            return Ok(own);
        }
        streams.given_up.remove(&stream.chat);
        streams.all.push(stream.clone());
        streams.clear();
        Ok(stream)
    }
}

impl Codemie {
    fn reserve(&self, chat: Option<&str>, under: u64, answers: bool) -> Result<Slot<'_>, Fail> {
        self.still_under(under)?;
        let mut held = self.held();
        if held.generation != under {
            return Err(Fail::of("cancelled"));
        }
        held.chats.streams.clear();
        let n = held.chats.streams.take(chat, answers)?;
        Ok(Slot { c: self, under, n })
    }

    /// Fails when the plugin was unloaded since the call began. `forget` counts that first and then
    /// drops what it had, so with `held` in hand nothing slips by.
    pub(super) fn still_loaded(&self, who: &Caller) -> Result<(), Fail> {
        let unloads = lock(&self.ends).unloads.get(&who.p.id).copied();
        match unloads.unwrap_or(0) == who.unloads {
            true => Ok(()),
            false => Err(Fail::of("cancelled")),
        }
    }

    /// Reserves a chat for an answer (`None`: a new one, or one that is on its way already), and a
    /// place among those that run at once.
    pub(super) fn take_place(&self, chat: Option<&str>, under: u64) -> Result<Slot<'_>, Fail> {
        self.reserve(chat, under, true)
    }

    /// Reserves a chat for something else.
    pub(super) fn take_chat(&self, chat: &str, under: u64) -> Result<Slot<'_>, Fail> {
        self.reserve(Some(chat), under, false)
    }

    /// Changes what is kept of the account of `under`, when that is still the one in use.
    pub(super) fn held_under(&self, under: u64, change: impl FnOnce(&mut Held)) {
        let mut held = self.held();
        if held.generation == under {
            change(&mut held);
        }
    }

    /// Drops a stream that has nothing to show.
    pub(super) fn drop_stream(&self, stream: &Stream) {
        self.held_under(stream.under, |held| held.chats.streams.end_one(&stream.id));
    }
}

/// Brings the streams that wait in line with their chat, read since `began`: a pause can be decided
/// on in CodeMie's own window too.
pub(super) async fn agree(c: &Codemie, chat: &Arc<Chat>, under: u64, began: Instant) {
    let going = {
        let held = c.held();
        if held.generation != under {
            return;
        }
        held.chats.streams.going_in(&chat.id)
    };
    for stream in going {
        if !stream.agree(chat, began).await {
            c.drop_stream(&stream);
        }
    }
}

/// The plugin's stream that has the last answer of a chat, read since `began`: one that isn't over,
/// or that ended after the chat was read.
pub(super) async fn shown(
    c: &Codemie,
    who: &Caller,
    chat: &Arc<Chat>,
    under: u64,
    began: Instant,
) -> Option<Arc<Stream>> {
    let is_taken = {
        let held = c.held();
        held.chats.streams.is_taken(&chat.id)
    };
    // While a decision is on its way there, the chat can look like anything.
    if !is_taken {
        agree(c, chat, under, began).await;
    }
    let held = c.held();
    if held.generation != under {
        return None;
    }
    let streams = &held.chats.streams;
    let going = streams.going(&who.p.id, &chat.id);
    let ended = || {
        let is_newer = |s: &&Arc<Stream>| {
            let running = || s.stored(chat).is_none_or(|a| !a.goes().is_over());
            s.plugin == who.p.id && s.chat == chat.id && s.since() >= began && running()
        };
        streams.all.iter().rev().find(is_newer).cloned()
    };
    going.or_else(ended)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Next {
    stream: String,
    after: u64,
    epoch: u64,
    length: usize,
}

/// `chat.next`: what the page doesn't have yet, as soon as there is something.
pub(super) async fn next(c: &Codemie, plugin: &str, ask: Next) -> Result<Value, Fail> {
    let stream = {
        let mut held = c.held();
        if !held.signed_in() {
            return Err(Fail::of("signed_out"));
        }
        held.chats.streams.clear();
        let mut all = held.chats.streams.all.iter();
        let mine = all.find(|s| s.id == ask.stream && s.plugin == plugin);
        mine.cloned().ok_or_else(|| Fail::of("not_found"))?
    };
    let mut news = stream.news.subscribe();
    let more = async {
        loop {
            let now = *news.borrow_and_update();
            let is_new = now.version != ask.after || stream.state().is_over();
            if now.gone.is_some() || is_new || news.changed().await.is_err() {
                return;
            }
        }
    };
    let came = tokio::time::timeout(WAIT, more).await.is_ok();
    if came && ask.after > 0 && stream.state() == State::Running {
        tokio::time::sleep(GATHER).await;
    }
    let gone = stream.news.borrow().gone;
    let size = stream.size();
    match gone {
        Some(why) => Err(Fail::of(why)),
        None => {
            let news = move || stream.look(|live| live.since(ask.after, ask.epoch, ask.length));
            apart(size, news).await
        }
    }
}
