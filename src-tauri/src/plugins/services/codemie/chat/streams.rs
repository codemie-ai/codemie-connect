//! The answers Connect follows, and those that ended just now. Each belongs to one plugin and one
//! account, and has a lock of its own, so that a long one never holds up another. They end with the
//! plugin or the account; what a page does, or doesn't, changes nothing about them.
//!
//! In one chat one answer is on its way at a time, whoever asked: `take` reserves the chat before
//! anything is sent there.
use super::super::session::Held;
use super::super::stream::{failed, Live, SIZE};
use super::spot::Spot;
use super::tools::Sent;
use super::*;
use rand::RngCore;
use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::{watch, Notify};
use tokio::task::AbortHandle;

/// Answers that are on their way at once.
pub(super) const RUNNING: usize = 6;
/// All that are kept, how much they may take together, and how long one that ended stays.
const MANY: usize = 32;
const TOGETHER: usize = if cfg!(test) { SIZE / 2 } else { RUNNING * SIZE };
/// The most chats whose last answer was given up.
const GIVEN_UP: usize = 500;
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
    /// The question alone, which the turn may not have any more.
    pub asked: Arc<str>,
    /// What tells the answer from others (`Answer::key`), when it was there already.
    pub key: Option<String>,
    /// How the message was sent; `None`: not from here, or before Connect was started.
    pub sent: Option<Sent>,
}

impl About {
    pub fn begun(&self) -> Answer {
        Answer::begun(&self.assistant, &self.asked)
    }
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
    /// This and `since` are asked for while all calls wait (`Codemie::held`), and `run` can be busy
    /// as long as somebody reads the answer. Nothing else is locked with one of these two.
    task: Mutex<Option<AbortHandle>>,
    /// When it came to a pause or its end.
    since: Mutex<Instant>,
    /// Told when the user wants it to stop.
    pub told: Notify,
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
    /// The stops that count, by their numbers, and how many there were.
    stops: Vec<(usize, Stop)>,
    count: usize,
    /// The user let all later calls of this answer run.
    whole: bool,
    /// The policy that its chat was given while this answer was on its way.
    keeps: Option<Policy>,
    spot: Spot,
    /// It is over, and what tells the answers of its turn from others.
    given: Option<given::Marks>,
}

/// What became of a stop.
#[derive(Clone, Copy, PartialEq)]
enum Stop {
    Asked,
    /// The server didn't take it: the answer may go on there.
    Unheard,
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
        Arc::new(Stream {
            id: random.iter().map(|b| format!("{b:02x}")).collect(),
            plugin: who.p.id.clone(),
            chat: chat.into(),
            under,
            weight: about.turn.size(),
            size: AtomicUsize::new(live.size()),
            name: Mutex::new(name),
            live: Mutex::new(live),
            news: watch::channel(news).0,
            task: Mutex::default(),
            since: Mutex::new(Instant::now()),
            run: Mutex::new(Run {
                stops: Vec::new(),
                count: 0,
                whole: false,
                keeps: None,
                spot: Spot::new(&about),
                given: None,
            }),
            told: Notify::new(),
            about,
        })
    }

    pub fn look<T>(&self, see: impl FnOnce(&Live) -> T) -> T {
        see(&lock(&self.live))
    }

    /// Changes what is known of the answer, and tells those who wait for it. Nobody can read it
    /// before `news` has it: whoever sees that it waits or is over may do what comes next.
    pub fn change<T>(&self, change: impl FnOnce(&mut Live) -> T) -> T {
        let mut live = lock(&self.live);
        let done = change(&mut live);
        self.size.store(live.size(), Ordering::Relaxed);
        let (version, state) = (live.version(), live.state());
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
        let run = lock(&self.run);
        let waits = run.stops.is_empty();
        if waits {
            *lock(&self.since) = Instant::now();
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
            Some((_, answer)) if answer.state == State::Waiting => {
                self.change(|live| {
                    if live.state() == State::Waiting {
                        live.pauses(answer);
                    }
                });
                true
            }
            _ => self.end_as_stored(chat).await,
        }
    }

    /// It is over: `answer` is all of it, and `turn` what the page keeps, with these `names`.
    fn finish(&self, answer: &Answer, turn: &Turn, names: &Names) {
        lock(&self.run).given = Some(given::marks(turn));
        let turn = turn.json(names);
        *lock(&self.since) = Instant::now();
        self.change(|live| live.finish(answer, turn));
    }

    /// Work that ends it, where a long answer holds nobody up. When that breaks off, it failed.
    pub async fn ends<T: Default + Send + 'static>(
        self: &Arc<Self>,
        size: usize,
        work: impl FnOnce(&Stream) -> T + Send + 'static,
    ) -> T {
        let own = self.clone();
        apart(size, move || work(&own)).await.unwrap_or_else(|f| {
            self.finish_with(Answer {
                state: State::Error,
                error: Some(f),
                ..self.about.begun()
            });
            T::default()
        })
    }

    /// Over as the stored chat has it. `false`: there it isn't over, or isn't at all.
    pub async fn end_as_stored(self: &Arc<Self>, chat: &Arc<Chat>) -> bool {
        let size = self.size() + chat.size();
        let chat = chat.clone();
        self.ends(size, move |own| own.finish_as_stored(&chat))
            .await
    }

    fn finish_as_stored(&self, chat: &Chat) -> bool {
        let Some((turn, answer)) = self.stored(chat).filter(|(_, a)| a.goes().is_over()) else {
            return false;
        };
        let (mut turn, mut answer) = (turn.clone(), answer.clone());
        // A stopped or failed answer can be stored without what was already said.
        let heard = self.look(|live| live.answer(answer.state, self.about.begun()));
        if answer.text.trim().is_empty() {
            answer.text = heard.text;
        }
        if answer.steps.is_empty() {
            answer.steps = heard.steps;
        }
        answer.error = (answer.state == State::Error).then(|| {
            let known = self.look(|live| live.error().cloned());
            known.unwrap_or_else(|| failed(""))
        });
        if let Some(stored) = turn.answers.iter_mut().find(|a| a.at == answer.at) {
            stored.clone_from(&answer);
        }
        self.name(chat);
        self.finish(&answer, &turn, &Names::of(&chat.turns));
        true
    }

    /// Over with what was heard of it here, when the server has nothing better.
    pub async fn finish_as_heard(self: &Arc<Self>, state: State, error: Option<Fail>) {
        let finish = move |own: &Stream| {
            let mut answer = own.look(|live| live.answer(state, own.about.begun()));
            answer.error = error;
            own.finish_with(answer);
        };
        self.ends(self.size(), finish).await;
    }

    /// Over with an answer that the server doesn't have like this.
    fn finish_with(&self, mut answer: Answer) {
        // It can stand there all the same.
        answer.stamp = lock(&self.run).spot.stamp();
        let mut turn = self.about.turn.clone();
        turn.answers.push(answer.clone());
        // The files of earlier turns get their plain names when the chat is read again.
        let names = Names::of(std::slice::from_ref(&turn));
        self.finish(&answer, &turn, &names);
    }

    /// This answer as the stored chat has it, which was read as a whole; with its turn.
    pub fn stored<'a>(&self, chat: &'a Chat) -> Option<(&'a Turn, &'a Answer)> {
        lock(&self.run).spot.find(chat)
    }

    /// The same in no more than the end of its chat: that it isn't there says nothing.
    pub fn glimpse<'a>(&self, end: &'a Chat) -> Option<&'a Answer> {
        lock(&self.run).spot.look(end).map(|(_, answer)| answer)
    }

    /// Why it failed, when the server has it as failed too (`state`), or as stopped, and it was
    /// Connect that stopped it.
    fn why(&self, state: State) -> Option<Fail> {
        let strict = self.about.sent.as_ref().is_some_and(|sent| sent.strict);
        self.look(|live| {
            let own_stop = state == State::Stopped && strict && live.ran_unasked();
            let known = live.error().filter(|_| state == State::Error || own_stop);
            known.cloned()
        })
    }

    /// Why this answer of `chat` failed, by its place there. The server doesn't keep it.
    pub(super) fn failed_in(&self, chat: &Chat) -> Option<(Option<usize>, Fail)> {
        let (_, own) = self.stored(chat)?;
        Some((own.at, self.why(own.state)?))
    }

    /// Whether the stored answer with this key is this one.
    pub fn is(&self, key: &Option<String>) -> bool {
        lock(&self.run).spot.is(key)
    }

    /// How the message was sent that the answer with this key is to; `None`: Connect doesn't know.
    pub fn sent(&self, key: &Option<String>) -> Option<Sent> {
        self.about.sent.clone().filter(|_| self.is(key))
    }

    /// Connect decided on the calls that waited. `turn`: with the other answers; `asked`: the
    /// question as it is stored.
    pub fn decided(&self, turn: &Turn, asked: &str, allowed: &dyn Fn(&str) -> bool) {
        lock(&self.run).spot.goes_on(turn, asked);
        self.change(|live| live.decide(allowed));
    }

    pub fn name(&self, chat: &Chat) {
        if chat.name.is_some() {
            *lock(&self.name) = chat.name.clone();
        }
    }

    /// What goes on for it: ends with the stream.
    pub fn runs(&self, task: AbortHandle) {
        let old = lock(&self.task).replace(task);
        // Gone before its work began.
        if self.news.borrow().gone.is_some() {
            self.abort();
        }
        drop(old);
    }

    fn abort(&self) {
        if let Some(task) = lock(&self.task).take() {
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

    /// The user wants it to stop. The number is for `stop_failed`.
    pub fn stop(&self) -> usize {
        let mut run = lock(&self.run);
        run.count += 1;
        let n = run.count;
        run.stops.push((n, Stop::Asked));
        self.told.notify_one();
        n
    }

    /// The user heard that this stop failed. Others count as before.
    pub fn stop_failed(&self, n: usize) {
        lock(&self.run).stops.retain(|(other, _)| *other != n);
    }

    /// The stops so far were for something else.
    pub fn forget_stops(&self) {
        lock(&self.run).stops.clear();
    }

    pub fn is_stopping(&self) -> bool {
        !lock(&self.run).stops.is_empty()
    }

    /// The server didn't take the stops.
    pub fn goes_on_there(&self) {
        let mut run = lock(&self.run);
        run.stops
            .iter_mut()
            .for_each(|(_, stop)| *stop = Stop::Unheard);
    }

    /// It was stopped, as far as anybody here knows.
    pub fn is_stopped(&self) -> bool {
        let run = lock(&self.run);
        run.stops.iter().any(|(_, stop)| *stop == Stop::Asked)
    }

    pub fn allow_whole(&self) {
        lock(&self.run).whole = true;
    }

    pub fn is_whole(&self) -> bool {
        lock(&self.run).whole
    }

    /// The chat has this policy from now on.
    pub fn keeps(&self, policy: Option<Policy>) {
        lock(&self.run).keeps = policy;
    }

    /// The same when `chat`, where this answer is stored, doesn't have it any more: the server
    /// writes an answer with all of its chat, and what changed there since it read that is gone.
    /// Said once.
    pub fn unkept(&self, chat: &Chat) -> Option<Policy> {
        let policy = lock(&self.run).keeps.take();
        policy.filter(|policy| strictly(&chat.policy) < *policy)
    }

    pub(super) fn since(&self) -> Instant {
        *lock(&self.since)
    }

    /// A step with all that is kept of it.
    pub fn step(&self, id: &str) -> Option<Value> {
        self.look(|live| live.step(id).map(|s| s.whole()))
    }

    /// Puts this answer among the turns of a page, when the stored chat didn't have it yet. The
    /// number of its turn.
    pub fn join_in(&self, chat: &Chat, turns: &mut Vec<Cow<'_, Turn>>) -> usize {
        let own = self.stored(chat);
        let index = own.map_or(self.about.turn.index, |(turn, _)| turn.index);
        let there = turns.iter_mut().find(|t| t.index == index);
        match (own, there) {
            // On its way, though something was stored after it; or it waits there, and here nobody
            // can decide on that yet, or somebody just did.
            (Some((_, own)), Some(turn))
                if own.unended
                    || (own.state == State::Waiting && self.state() == State::Running) =>
            {
                let mut answers = turn.to_mut().answers.iter_mut();
                if let Some(answer) = answers.find(|a| a.at == own.at) {
                    answer.state = self.state();
                }
            }
            (None, Some(turn)) => {
                let turn = turn.to_mut();
                turn.user = self.about.turn.user.clone();
                turn.answers.push(self.about.begun());
            }
            (None, None) => turns.push(Cow::Owned(Turn {
                answers: vec![self.about.begun()],
                ..self.about.turn.clone()
            })),
            _ => {}
        }
        index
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

/// What is about to happen in a chat.
#[derive(Clone, Copy, PartialEq)]
enum Aim {
    Answer,
    /// The answers that wait there end.
    End,
    Other,
}

struct Taken {
    n: u64,
    /// `None`: a chat that isn't made yet.
    chat: Option<String>,
    what: Aim,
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

    fn take(&mut self, chat: Option<&str>, what: Aim) -> Result<u64, Fail> {
        if chat.is_some_and(|chat| self.is_answering(chat)) {
            return Err(Fail::new("busy", "CodeMie is still answering in this chat"));
        }
        let running = self
            .all
            .iter()
            .filter(|s| s.state() == State::Running)
            .count();
        let coming = self.taken.iter().filter(|t| t.what == Aim::Answer);
        let coming = coming.count();
        if what == Aim::Answer && running + coming >= RUNNING {
            return Err(Fail::new(
                "limit",
                "CodeMie is already answering in six chats. Wait for one of them, or stop it",
            ));
        }
        self.count += 1;
        self.taken.push(Taken {
            n: self.count,
            chat: chat.map(String::from),
            what,
            stopped: false,
        });
        Ok(self.count)
    }

    /// Whether an answer is on its way in this chat, or something else is about to happen there.
    pub fn is_answering(&self, chat: &str) -> bool {
        let runs = |s: &Arc<Stream>| s.chat == chat && s.state() == State::Running;
        self.is_taken(chat) || self.all.iter().any(runs)
    }

    /// Who only ends answers there is done when they are over, and that can be heard before it says
    /// so.
    fn is_taken(&self, chat: &str) -> bool {
        let mut here = self
            .taken
            .iter()
            .filter(|t| t.chat.as_deref() == Some(chat));
        here.any(|t| t.what != Aim::End || !self.going_in(chat).is_empty())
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
        if self.given_up.len() >= GIVEN_UP {
            self.given_up.clear();
        }
        let spot = lock(&stream.run).spot.clone();
        self.given_up.insert(stream.chat.clone(), spot);
    }

    /// The plugin's streams of this chat that failed (`Stream::failed_in`).
    pub(super) fn failed(&self, plugin: &str, chat: &str) -> Vec<Arc<Stream>> {
        let is = |s: &&Arc<Stream>| {
            (s.plugin.as_str(), s.chat.as_str(), s.state()) == (plugin, chat, State::Error)
        };
        self.all.iter().filter(is).cloned().collect()
    }

    /// Whether what is on its way in this chat, read as a whole, was given up.
    pub fn is_given_up(&mut self, chat: &Chat) -> bool {
        let running = chat.last().filter(|(_, a)| a.state == State::Running);
        let spot = self.given_up.get_mut(&chat.id);
        let (Some((_, last)), Some(spot)) = (running, spot) else {
            return false;
        };
        spot.find(chat).is_some_and(|(_, own)| own.at == last.at)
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
        self.free();
    }
}

impl Slot<'_> {
    /// What it was taken for has begun, or won't.
    pub fn free(&self) {
        let free = |held: &mut Held| held.chats.streams.taken.retain(|t| t.n != self.n);
        self.c.held_under(self.under, free);
    }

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
    fn reserve(&self, chat: Option<&str>, under: u64, what: Aim) -> Result<Slot<'_>, Fail> {
        self.still_under(under)?;
        let mut held = self.held();
        if held.generation != under {
            return Err(Fail::of("cancelled"));
        }
        held.chats.streams.clear();
        let n = held.chats.streams.take(chat, what)?;
        Ok(Slot { c: self, under, n })
    }

    /// Fails when the plugin was unloaded since the call began. `forget` counts that first and then
    /// drops what it had, so with `held` in hand nothing slips by.
    pub(super) fn still_loaded(&self, who: &Caller) -> Result<(), Fail> {
        match self.has_unloaded(who) {
            true => Err(Fail::of("cancelled")),
            false => Ok(()),
        }
    }

    /// Reserves a chat for an answer (`None`: a new one, or one that is on its way already), and a
    /// place among those that run at once.
    pub(super) fn take_place(&self, chat: Option<&str>, under: u64) -> Result<Slot<'_>, Fail> {
        self.reserve(chat, under, Aim::Answer)
    }

    /// Reserves a chat for something else.
    pub(super) fn take_chat(&self, chat: &str, under: u64) -> Result<Slot<'_>, Fail> {
        self.reserve(Some(chat), under, Aim::Other)
    }

    /// Reserves a chat to end the answers that wait there.
    pub(super) fn take_end(&self, chat: &str, under: u64) -> Result<Slot<'_>, Fail> {
        self.reserve(Some(chat), under, Aim::End)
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
            let running = || s.stored(chat).is_none_or(|(_, a)| !a.goes().is_over());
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
            let own = stream.clone();
            let news = move || own.look(|live| live.since(ask.after, ask.epoch, ask.length));
            let news = apart(size, news).await?;
            // With the end the page gets the turn.
            let given = lock(&stream.run).given.clone();
            if let Some(given) = given.filter(|_| !news["turn"].is_null()) {
                c.held_under(stream.under, |held| {
                    held.chats.given.note(plugin, &stream.chat, [given]);
                });
            }
            Ok(news)
        }
    }
}
