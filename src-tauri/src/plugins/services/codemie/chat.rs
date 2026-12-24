//! Chats with CodeMie's assistants: the list, one chat with its turns, and what is done with it.
//!
//! - `streams`: answers on their way, kept here so that a page can go and come back.
//! - `send`: a message, joining an answer and stopping one.
//! - `follow`: an answer until its end; `spot`: which one of the stored ones it is.
//! - `tools`: which tools may run in a chat, and the user's choice.
//! - `review`: the calls that wait, and the user's yes or no to them.
//!
//! A message can make an assistant run tools, so what the user agreed to rests on the server's
//! chat and assistant as they are read just before, never on the plugin's word. The calls that
//! belong together (reading a policy, sending the message) go to one account: `under` is the
//! generation they began with, and none of them reaches another one.
use super::catalog::{counted, line, strictly, Crew, Ground, Policy, Tree, BESIDE};
use super::history::{fit, settle, window, Answer, Chat, Names, State, Turn};
use super::*;
use futures_util::future::join_all;
use std::borrow::Cow;
use std::collections::VecDeque;
use std::time::Duration;
use streams::Streams;
use tokio::time::Instant;

mod follow;
mod review;
mod send;
mod spot;
mod streams;
mod tools;

/// As the server's addresses name them.
pub(super) const CHATS: &str = "conversations";
/// Chats on a page of the list.
const PAGE: usize = 200;
/// The shortest search the server takes, and the longest, in characters.
const SEARCH: (usize, usize) = (3, 100);
/// The longest history that is read, in bytes, and how long that may take.
const HISTORY: usize = 32 * 1024 * 1024;
const HISTORY_TIME: Duration = Duration::from_secs(60);
/// The histories that are kept: how many, how much together, and how long they are good.
const HISTORIES: usize = 3;
const TOGETHER: usize = 32 * 1024 * 1024;
const FRESH: Duration = Duration::from_secs(5 * 60);
/// The most assistants of a chat whose policy is looked at, and how long a chat waits for them.
const MEMBERS: usize = 10;
const POLICIES: Duration = if cfg!(test) {
    Duration::from_secs(2)
} else {
    BESIDE
};

/// What Connect keeps of the account's chats, in memory.
#[derive(Default)]
pub(super) struct Kept {
    pub streams: Streams,
    pub histories: Histories,
    pub tools: tools::Choices,
    /// The server ran a tool without asking, though Connect had told it to ask before each. An
    /// administrator can turn off what asks, and no client is told.
    pub unguarded: bool,
}

/// A yes that is waited for.
pub(super) enum Then {
    /// The user said that tools may run unasked: then the message, or the refusal, goes.
    Unasked(tools::Question, tools::Go),
    Review(Box<review::Review>),
    Policy(tools::Change),
    Delete(Doomed),
    Share(One),
}

/// A chat of the account of `under`.
pub(super) struct One {
    chat: String,
    under: u64,
}

pub(super) struct Doomed {
    one: One,
    /// Only its turns go.
    clear: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OfChat {
    chat: String,
}

/// The calls of chats.
pub(super) async fn run(
    s: &Arc<Services>,
    who: &Caller,
    op: &'static str,
    args: Value,
) -> Result<Reply, Fail> {
    let c = &s.codemie;
    let chat = |args| arguments(op, args).map(|OfChat { chat }| chat);
    let done = match op {
        "chat.list" => list(c, arguments(op, args)?).await?,
        "chat.search" => search(c, arguments(op, args)?).await?,
        "chat.folders" => {
            let NoArgs {} = arguments(op, args)?;
            folders(c).await?
        }
        "chat.newFolder" => new_folder(c, arguments(op, args)?).await?,
        "chat.get" => get(c, who, arguments(op, args)?).await?,
        "chat.step" => step(c, who, arguments(op, args)?).await?,
        "chat.rename" => {
            let Rename { chat, name } = arguments(op, args)?;
            change(c, &chat, json!({ "name": named(name)? })).await?
        }
        "chat.pin" => {
            let Pin { chat, on } = arguments(op, args)?;
            change(c, &chat, json!({ "pinned": on })).await?
        }
        "chat.move" => {
            let Move { chat, folder } = arguments(op, args)?;
            // The empty name is no folder.
            let folder = match folder.as_str() {
                "" => folder,
                _ => named(folder)?,
            };
            change(c, &chat, json!({ "folder": folder })).await?
        }
        "chat.rate" => rate(c, arguments(op, args)?).await?,
        "chat.clear" => return doom(c, who, chat(args)?, true).await,
        "chat.remove" => return doom(c, who, chat(args)?, false).await,
        "chat.share" => return share(c, who, chat(args)?).await,
        "chat.next" => streams::next(c, &who.p.id, arguments(op, args)?).await?,
        "chat.running" => {
            let NoArgs {} = arguments(op, args)?;
            c.held().chats.streams.of_plugin(&who.p.id)
        }
        "chat.send" => return send::send(s, who, arguments(op, args)?).await,
        "chat.join" => send::join(s, who, chat(args)?).await?,
        "chat.stop" => send::stop(s, chat(args)?).await?,
        "chat.review" => return review::review(s, who, chat(args)?).await,
        "chat.deny" => return review::deny(s, who, chat(args)?).await,
        "chat.policy" => return tools::policy(c, who, arguments(op, args)?).await,
        _ => return Err(Fail::of("bad")),
    };
    Ok(Reply::Value(done))
}

/// The user's choice in a dialog about a chat; `null`: they said no.
pub(super) async fn answer(
    s: &Arc<Services>,
    who: &Caller,
    place: &Place<'_>,
    then: Then,
    choice: Value,
) -> Result<Reply, Fail> {
    let c = &s.codemie;
    match then {
        Then::Unasked(question, go) => {
            said_yes(&choice)?;
            let under = question.agreed(c, who)?;
            go.on(s, who, under, place).await
        }
        Then::Review(review) => review.answered(s, who, place, choice).await,
        Then::Policy(change) => {
            said_yes(&choice)?;
            change.agreed(c, who, place).await
        }
        Then::Delete(doomed) => {
            said_yes(&choice)?;
            delete(c, doomed).await.map(Reply::Value)
        }
        Then::Share(one) => {
            said_yes(&choice)?;
            link(c, one).await.map(Reply::Value)
        }
    }
}

/// More of an open dialog about a chat.
pub(super) fn peek(then: &Then, ask: Value) -> Result<Value, Fail> {
    match then {
        Then::Review(review) => review.open(ask),
        _ => Err(Fail::of("bad")),
    }
}

// ------------------------------------------------------------------ lists

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    page: Option<u32>,
}

async fn list(c: &Codemie, ask: List) -> Result<Value, Fail> {
    let under = c.session()?.generation;
    let call = Call {
        query: vec![
            ("page", ask.page.unwrap_or(0).to_string()),
            ("per_page", PAGE.to_string()),
        ],
        under: Some(under),
        ..Call::new(Method::GET, &["v1", CHATS])
    };
    let found = c.json(call).await?;
    let all = found.as_array().ok_or_else(|| Fail::of("server"))?;
    // The server has the names in the order of the alphabet, and none of an assistant that is gone:
    // only one name beside one id is surely its own.
    let certain = |v: &Value| match (
        v["assistant_ids"].as_array(),
        v["assistant_names"].as_array(),
    ) {
        (Some(ids), Some(names)) if ids.len() == 1 && names.len() == 1 => {
            Some((ids[0].as_str()?.to_string(), text(&names[0])?))
        }
        _ => None,
    };
    let names: HashMap<_, _> = all.iter().filter_map(certain).collect();
    let chats = all.iter().filter(|v| v["is_workflow"] != json!(true));
    let chats = chats.filter_map(|v| {
        let assistant = v["assistant_ids"][0]
            .as_str()
            .or(v["initial_assistant_id"].as_str());
        let assistant = assistant.and_then(|id| api::id(id).ok());
        let assistant = assistant.map(|id| {
            // Its icon is that of the assistant it began with, which can be another one by now.
            let is_own = v["initial_assistant_id"] == id;
            let icon = icons::in_chat(&v["assistant_icon"]).filter(|_| is_own);
            json!({"id": id, "name": names.get(id), "icon": c.icon(under, id, icon)})
        });
        Some(json!({
            "id": id_of(v)?,
            "name": text(&v["name"]),
            "folder": text(&v["folder"]),
            "pinned": v["pinned"] == json!(true),
            "updated": date(&v["update_date"]).or_else(|| date(&v["date"])),
            "assistant": assistant,
        }))
    });
    Ok(json!({"items": chats.collect::<Vec<_>>(), "more": all.len() >= PAGE}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
}

async fn search(c: &Codemie, ask: Search) -> Result<Value, Fail> {
    let query = ask.query.trim();
    if query.chars().count() < SEARCH.0 {
        return Ok(json!([]));
    }
    let call = Call {
        query: vec![("query", cut(query, SEARCH.1).into())],
        ..Call::new(Method::GET, &["v1", CHATS, "search"])
    };
    let found = c.json(call).await?;
    let chats = items(&found["items"]).filter(|v| v["type"] == "chat");
    let chats = chats.filter_map(|v| {
        Some(json!({
            "id": id_of(v)?,
            "name": text(&v["name"]),
            "folder": text(&v["folder"]),
            "pinned": null,
            "updated": date(&v["updated_at"]),
            "assistant": null,
        }))
    });
    Ok(chats.collect())
}

async fn folders(c: &Codemie) -> Result<Value, Fail> {
    let call = Call::new(Method::GET, &["v1", CHATS, "folders", "list"]);
    Ok(json!(names(&c.json(call).await?, "folder_name")))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Folder {
    name: String,
}

async fn new_folder(c: &Codemie, ask: Folder) -> Result<Value, Fail> {
    let call = Call {
        body: Some(json!({ "folder": named(ask.name)? })),
        ..Call::new(Method::POST, &["v1", CHATS, "folder"])
    };
    c.json(call).await.map_err(|f| match f.code {
        "bad" => Fail::new(
            "bad",
            "There is a folder with this name already, or CodeMie doesn't take the name",
        ),
        _ => f,
    })?;
    Ok(Value::Null)
}

// ------------------------------------------------------------------ one chat

/// The histories that were read last, for what follows the reading: earlier turns, a step in full,
/// a rating.
#[derive(Default)]
pub(super) struct Histories {
    /// Apart, for the timer that drops them. Nothing else is locked while this is.
    all: Arc<Mutex<VecDeque<History>>>,
    /// When a chat was changed last. What was read since before that can be old.
    changed: Option<Instant>,
}

#[derive(Clone)]
struct History {
    chat: Arc<Chat>,
    /// When its reading began.
    at: Instant,
    /// The assistants and totals that were shown with it.
    beside: Option<Arc<(Value, Value)>>,
}

impl Histories {
    fn keep(&mut self, chat: &Arc<Chat>, at: Instant) {
        let mut all = lock(&self.all);
        let newer = |h: &History| h.chat.id == chat.id && h.at > at;
        if self.changed.is_some_and(|then| at < then) || all.iter().any(newer) {
            return;
        }
        all.retain(|h| h.chat.id != chat.id);
        all.push_back(History {
            chat: chat.clone(),
            at,
            beside: None,
        });
        while all.len() > HISTORIES || together(&all) > TOGETHER {
            all.pop_front();
        }
        // It goes then, also when nobody looks for one any more.
        let all = Arc::downgrade(&self.all);
        tokio::spawn(async move {
            tokio::time::sleep(FRESH).await;
            if let Some(all) = all.upgrade() {
                lock(&all).retain(|h| h.at.elapsed() < FRESH);
            }
        });
    }

    /// What is shown with this chat, as it was read then.
    fn beside(&self, chat: &Arc<Chat>, beside: &Arc<(Value, Value)>) {
        let mut all = lock(&self.all);
        if let Some(h) = all.iter_mut().find(|h| Arc::ptr_eq(&h.chat, chat)) {
            h.beside = Some(beside.clone());
        }
    }

    fn of(&self, chat: &str) -> Option<History> {
        let fresh = |h: &&History| h.chat.id == chat && h.at.elapsed() < FRESH;
        lock(&self.all).iter().find(fresh).cloned()
    }

    /// The chat isn't any more as it was read.
    fn forget(&mut self, chat: &str) {
        self.changed = Some(Instant::now());
        lock(&self.all).retain(|h| h.chat.id != chat);
    }

    #[cfg(test)]
    pub(super) fn size(&self) -> usize {
        together(&lock(&self.all))
    }
}

fn together(all: &VecDeque<History>) -> usize {
    all.iter().map(|h| h.chat.size()).sum()
}

/// What handles `size` bytes at once has a thread that may take its time, when that is much.
async fn apart<T: Send + 'static>(
    size: usize,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, Fail> {
    match size > api::LONG {
        true => api::aside(work).await,
        false => Ok(work()),
    }
}

/// Reads a chat with its whole history. `id` is checked.
async fn read(c: &Codemie, id: &str, under: u64) -> Result<Arc<Chat>, Fail> {
    let began = Instant::now();
    let call = Call {
        under: Some(under),
        limit: HISTORY,
        timeout: HISTORY_TIME,
        ..Call::new(Method::GET, &["v1", CHATS, id])
    };
    let v = c.json(call).await?;
    let own = id.to_string();
    let chat = api::aside(move || Chat::of(&own, &v)).await?;
    let chat = Arc::new(chat.ok_or_else(|| Fail::of("not_found"))?);
    let mut held = c.held();
    if held.generation == under {
        held.chats.histories.keep(&chat, began);
    }
    Ok(chat)
}

/// Reads no more than the end of a chat, to see how its answers go. The server sorts that by date,
/// so a question doesn't always stand right in front of its answer. It leaves out the chat's policy
/// there, and can name the chat after its last words, so nothing else of a page is handed on, and a
/// policy that wasn't read counts as the strictest.
async fn head(c: &Codemie, id: &str, under: u64) -> Result<Chat, Fail> {
    let call = Call {
        under: Some(under),
        query: vec![
            ("page", "0".into()),
            ("per_page", "4".into()),
            ("sort_order", "desc".into()),
        ],
        limit: HISTORY,
        timeout: HISTORY_TIME,
        ..Call::new(Method::GET, &["v1", CHATS, api::id(id)?])
    };
    let mut v = c.json(call).await?;
    if let Some(end) = v["history"].as_array_mut() {
        // An older server gives a question and its answer the same date.
        end.sort_by_key(|e| (moment(&e["date"]), e["role"] == "Assistant"));
    }
    let of = "is_workflow_conversation";
    let v = json!({"history": v["history"].take(), of: v[of], "tool_call_policy": "unread"});
    let own = id.to_string();
    let chat = api::aside(move || Chat::of(&own, &v)).await?;
    chat.ok_or_else(|| Fail::of("not_found"))
}

/// Something in the chat as it was read a moment ago; else as it is now.
pub(super) async fn find<T>(
    c: &Codemie,
    id: &str,
    under: u64,
    find: impl Fn(&Chat) -> Option<T>,
) -> Result<T, Fail> {
    let kept = {
        let held = c.held();
        let kept = held.chats.histories.of(id).map(|h| h.chat);
        kept.filter(|_| held.generation == under)
    };
    if let Some(found) = kept.and_then(|chat| find(&chat)) {
        return Ok(found);
    }
    let chat = read(c, id, under).await?;
    find(&chat).ok_or_else(|| Fail::of("not_found"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Get {
    chat: String,
    before: Option<usize>,
}

async fn get(c: &Codemie, who: &Caller, ask: Get) -> Result<Value, Fail> {
    let id = api::id(&ask.chat)?;
    let under = c.session()?.generation;
    let kept = ask.before.and_then(|_| {
        let held = c.held();
        let h = held.chats.histories.of(id)?;
        let kept = (h.chat, h.beside?, h.at);
        (held.generation == under).then_some(kept)
    });
    let (chat, beside, began) = match kept {
        Some(kept) => kept,
        None => {
            let began = Instant::now();
            let with_members = async {
                let chat = read(c, id, under).await?;
                let members = members(c, who, &chat, under).await;
                Ok::<_, Fail>((chat, members))
            };
            let totals = async { Ok(totals(c, id, under).await) };
            let ((chat, members), totals) = tokio::try_join!(with_members, totals)?;
            let beside = Arc::new((members, totals));
            c.still_under(under)?;
            c.held().chats.histories.beside(&chat, &beside);
            (chat, beside, began)
        }
    };
    let stream = streams::shown(c, who, &chat, under, began).await;
    // What Connect knows of its answers, and the server doesn't: by their places.
    let (known, is_over) = {
        // Why they failed is read before the lock that all calls share is taken again.
        let failed = c.held().chats.streams.failed(&who.p.id, &chat.id);
        let failed = failed.iter().filter_map(|stream| stream.failed_in(&chat));
        let mut known: Known = failed.map(|(at, why)| (at, Some(why))).collect();
        let mut held = c.held();
        let last = chat.last().and_then(|(_, last)| last.at);
        if held.chats.streams.is_given_up(&chat) {
            known.insert(last, Some(follow::too_long()));
        } else if held.chats.tools.is_stopped(&chat) {
            known.insert(last, None);
        }
        let is_over = known.contains_key(&last);
        (known, is_over)
    };
    let busy = stream.is_none() && chat.is_running() && !is_over;
    // A long chat takes a while to write down.
    api::aside(move || {
        let (part, mut earlier) = window(&chat.turns, ask.before);
        let mut all: Vec<_> = part.iter().map(|turn| ended(turn, &known)).collect();
        let own = stream.as_ref().filter(|_| ask.before.is_none());
        let own = own.map(|stream| (stream.join_in(&chat, &mut all), &stream.id));
        let names = Names::of(&chat.turns);
        let mut turns = fit(&all, &names);
        // Those that didn't fit come with the next ones.
        if let Some(last) = all.len().checked_sub(turns.len() + 1) {
            earlier = Some(all[last].index + 1);
        }
        if let Some((index, id)) = own {
            let its = turns.iter_mut().find(|turn| turn["index"] == index);
            its.into_iter().for_each(|turn| turn["stream"] = json!(id));
        }
        let (members, totals) = &*beside;
        json!({
            "id": chat.id, "name": chat.name, "folder": chat.folder, "pinned": chat.pinned,
            "project": chat.project, "model": chat.model,
            "asks": strictly(&chat.policy) == Policy::Ask, "assistants": members, "turns": turns,
            "earlier": earlier, "totals": totals, "running": stream.map(|s| s.id.clone()),
            "busy": busy,
        })
    })
    .await
}

/// Answers by their places, and why each failed as only Connect knows; `None`: it waited until the
/// user stopped it.
type Known = HashMap<Option<usize>, Option<Fail>>;

/// A turn with what is known of its answers.
fn ended<'a>(turn: &'a Turn, known: &Known) -> Cow<'a, Turn> {
    if !turn.answers.iter().any(|a| known.contains_key(&a.at)) {
        return Cow::Borrowed(turn);
    }
    let mut turn = turn.clone();
    for answer in &mut turn.answers {
        if let Some(why) = known.get(&answer.at) {
            answer.state = why.as_ref().map_or(State::Stopped, |_| State::Error);
            answer.error.clone_from(why);
            settle(&mut answer.steps, false);
        }
    }
    Cow::Owned(turn)
}

/// An assistant with its helpers and the models that may run them.
async fn tree(
    c: &Codemie,
    assistant: &str,
    under: u64,
    picks: [Option<&str>; 2],
) -> Result<Tree, Fail> {
    Crew::read(c, assistant, under).await?.with(c, picks).await
}

/// The assistants of a chat with the policy that applies to each: `null` for one that can't be read
/// in time, or isn't looked at because they are many. A message to it is asked about as ever.
async fn members(c: &Codemie, who: &Caller, chat: &Chat, under: u64) -> Value {
    let until = Instant::now() + POLICIES;
    let ground = tokio::time::timeout_at(until, Ground::read(c, under)).await;
    let ground = ground.ok().and_then(Result::ok);
    let policy = async |assistant: &str| {
        let crew = Crew::on(c, assistant, under, ground.as_ref()?);
        let tree = async { crew.await?.with(c, [chat.model.as_deref(), None]).await };
        let tree = tokio::time::timeout_at(until, tree).await.ok()?.ok()?;
        let own = tree.own();
        Some(tree.applied(tools::wanted(
            c,
            &who.p.id,
            under,
            Some(chat),
            assistant,
            own,
        )))
    };
    let all = chat.assistants.iter().enumerate().map(async |(n, a)| {
        let applied = match n < MEMBERS {
            true => policy(&a.id).await,
            false => None,
        };
        json!({
            "id": a.id, "name": a.name, "icon": c.icon(under, &a.id, a.icon.as_ref()),
            "hidesSteps": a.hides_steps, "starters": a.starters,
            "policy": applied.map(|a| a.policy.word()),
            "policyLocked": applied.is_some_and(|a| a.locked),
        })
    });
    json!(join_all(all).await)
}

/// What a chat took so far; nulls when the server doesn't say.
async fn totals(c: &Codemie, id: &str, under: u64) -> Value {
    let call = Call {
        under: Some(under),
        timeout: BESIDE,
        ..Call::new(Method::GET, &["v1", "assistants", "metrics", id])
    };
    let v = c.json(call).await.unwrap_or_default();
    let partial = ["money_spent_pending", "money_spent_unavailable"];
    json!({
        "input": figure(&v["total_input_tokens"]),
        "output": figure(&v["total_output_tokens"]),
        "cost": figure(&v["total_money_spent"]),
        "partial": partial.iter().any(|field| v[field] == json!(true)),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OneStep {
    chat: String,
    turn: usize,
    answer: usize,
    step: String,
}

/// A step with all that is kept of its input and output.
async fn step(c: &Codemie, who: &Caller, ask: OneStep) -> Result<Value, Fail> {
    let id = api::id(&ask.chat)?;
    let under = c.session()?.generation;
    let live = c
        .held()
        .chats
        .streams
        .of_answer(&who.p.id, id, ask.turn, ask.answer);
    if let Some(found) = live.and_then(|stream| stream.step(&ask.step)) {
        return Ok(found);
    }
    find(c, id, under, |chat| {
        let answer = chat.answer(ask.turn, ask.answer)?;
        let step = answer.steps.iter().find(|s| s.id == ask.step)?;
        Some(step.whole())
    })
    .await
}

// ------------------------------------------------------------------ changes

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rename {
    chat: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    chat: String,
    on: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Move {
    chat: String,
    folder: String,
}

/// Changes fields of a chat. What isn't named stays as it is.
async fn change(c: &Codemie, chat: &str, fields: Value) -> Result<Value, Fail> {
    let under = c.session()?.generation;
    put(c, api::id(chat)?, under, fields).await?;
    Ok(Value::Null)
}

/// Has the server keep how strict a chat is, for all who answer there. An older one takes what it
/// doesn't know with a yes.
async fn keep(c: &Codemie, chat: &str, under: u64, policy: Policy) -> Result<(), Fail> {
    let word = policy.wire();
    let now = put(c, chat, under, json!({ "toolCallPolicy": word })).await?;
    if now["tool_call_policy"] != word {
        return Err(Fail::new(
            "server",
            "CodeMie didn't save that this chat asks before tools run",
        ));
    }
    Ok(())
}

/// Changes a chat, and gives it as the server has it then.
async fn put(c: &Codemie, chat: &str, under: u64, fields: Value) -> Result<Value, Fail> {
    let call = Call {
        under: Some(under),
        body: Some(fields),
        // It answers with the whole chat.
        limit: HISTORY,
        timeout: HISTORY_TIME,
        ..Call::new(Method::PUT, &["v1", CHATS, chat])
    };
    let now = c.json(call).await?;
    c.held().chats.histories.forget(chat);
    Ok(now)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Rate {
    chat: String,
    turn: usize,
    answer: usize,
    /// `null` takes a rating back; it has to be said.
    mark: Value,
    comment: Option<String>,
}

async fn rate(c: &Codemie, ask: Rate) -> Result<Value, Fail> {
    let id = api::id(&ask.chat)?;
    let mark = match &ask.mark {
        Value::Null => None,
        Value::String(mark) if mark == "up" => Some("correct"),
        Value::String(mark) if mark == "down" => Some("wrong"),
        _ => return Err(Fail::new("bad", "chat.rate doesn't take these arguments")),
    };
    let comment = ask.comment.unwrap_or_default();
    if cut(&comment, 10_000) != comment {
        return Err(Fail::new("limit", "This comment is too long"));
    }
    let under = c.session()?.generation;
    let answer = find(c, id, under, |chat| {
        let answer = chat.answer(ask.turn, ask.answer)?;
        Some((answer.at?, answer.assistant.clone()?, answer.clone()))
    });
    let (at, assistant, answer) = answer.await?;
    let mut body = json!({
        "conversationId": id, "messageIndex": at, "assistant_id": assistant, "author": "user",
    });
    let method = match (mark, &answer.rating) {
        (Some(mark), _) => {
            body["mark"] = json!(mark);
            body["request"] = json!(*answer.asked);
            body["response"] = json!(answer.text);
            body["comments"] = json!(comment);
            body["type"] = json!("Other");
            Method::POST
        }
        (None, Some(rating)) => {
            body["feedbackId"] = json!(rating);
            Method::DELETE
        }
        (None, None) => return Ok(Value::Null),
    };
    let call = Call {
        under: Some(under),
        body: Some(body),
        ..Call::new(method, &["v1", "feedback"])
    };
    c.json(call).await?;
    // It has another rating now, whose id only the server knows.
    c.held().chats.histories.forget(id);
    Ok(Value::Null)
}

/// Fails for a chat that can't be changed any more, only deleted.
fn unfinished(chat: &Chat) -> Result<(), Fail> {
    match chat.finished {
        true => Err(Fail::new("bad", "This chat is finished. Start a new one")),
        false => Ok(()),
    }
}

/// Asks before a chat, or all its turns, is deleted. What the dialog says is the server's.
async fn doom(c: &Codemie, who: &Caller, chat: String, clear: bool) -> Result<Reply, Fail> {
    let under = c.session()?.generation;
    let found = quiet(c, api::id(&chat)?, under).await?;
    if clear {
        unfinished(&found)?;
    }
    let facts = json!({"plugin": who.p.name, "name": found.name, "turns": found.turns.len()});
    let kind = if clear { "chat_clear" } else { "chat_delete" };
    let one = One { chat, under };
    c.ask(
        &who.p.id,
        kind,
        facts,
        confirm::Then::Chat(Then::Delete(Doomed { one, clear })),
    )
}

/// A chat in which nothing is being answered. A chat deleted during an answer would come back with
/// it.
async fn quiet(c: &Codemie, id: &str, under: u64) -> Result<Arc<Chat>, Fail> {
    let chat = read(c, id, under).await?;
    if chat.is_running() || c.held().chats.streams.is_answering(id) {
        return Err(Fail::new(
            "busy",
            "CodeMie is still answering in this chat. Stop it first",
        ));
    }
    Ok(chat)
}

async fn delete(c: &Codemie, doomed: Doomed) -> Result<Value, Fail> {
    let One { chat, under } = &doomed.one;
    // Nothing is sent there from here until it is gone, and nobody else's answer goes with it.
    let _taken = c.take_chat(chat, *under)?;
    if head(c, chat, *under).await?.is_running() {
        return Err(Fail::of("busy"));
    }
    let mut path = vec!["v1", CHATS, chat.as_str()];
    if doomed.clear {
        path.push("history");
    }
    let call = Call {
        under: Some(*under),
        limit: HISTORY,
        ..Call::new(Method::DELETE, &path)
    };
    c.json(call).await?;
    let mut held = c.held();
    if held.generation == *under {
        held.chats.histories.forget(chat);
        held.chats.streams.end_chat(chat);
        c.forget_choices(&mut held, chat);
    }
    Ok(Value::Null)
}

async fn share(c: &Codemie, who: &Caller, chat: String) -> Result<Reply, Fail> {
    let session = c.session()?;
    let under = session.generation;
    let found = read(c, api::id(&chat)?, under).await?;
    let facts = json!({
        "plugin": who.p.name, "name": found.name, "server": session.account.origin,
    });
    let then = Then::Share(One { chat, under });
    c.ask(&who.p.id, "chat_share", facts, confirm::Then::Chat(then))
}

/// Shares it, and gives the address where the others read it.
async fn link(c: &Codemie, one: One) -> Result<Value, Fail> {
    c.still_under(one.under)?;
    let session = c.session()?;
    let call = Call {
        under: Some(one.under),
        body: Some(json!({ "chat_id": one.chat })),
        ..Call::new(Method::POST, &["v1", "share", CHATS])
    };
    let shared = c.json(call).await?;
    let token = shared["token"].as_str().and_then(|t| api::id(t).ok());
    let token = token.ok_or_else(|| Fail::of("server"))?;
    let origin = &session.account.origin;
    Ok(json!({ "url": format!("{origin}/share/conversations/{token}") }))
}

#[cfg(test)]
mod tests;
