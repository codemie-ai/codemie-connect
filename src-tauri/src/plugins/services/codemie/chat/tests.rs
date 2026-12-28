use super::super::testing::{
    account, all, asked, call, refused, signed_in, token, value, Answer, Feed, Seen, Server, MARK,
    SERVER,
};
use super::super::{answer, peek, request};
use super::*;
use crate::plugins::services::testing::Env;
use crate::plugins::testkit;
use std::collections::{HashSet, VecDeque};
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering};

mod ends;
pub(in crate::plugins::services::codemie) mod facts;
mod given;
mod guard;
mod lists;
mod models;
mod overruled;
mod places;
mod ready;
mod refused;
mod streams;
mod strict;
mod tools;
mod yes;

/// What the server has. A message and a decision change its chats as the real one's do.
#[derive(Default)]
struct Kept {
    chats: HashMap<String, Value>,
    assistants: HashMap<String, Value>,
    /// The next answers to a message or a decision, with what the stored answer is then.
    says: VecDeque<(Answer, Value)>,
    /// The answer about the models, when it isn't the usual one.
    models: Option<Answer>,
    /// The same about those of a project, when it has settings of its own.
    offers: Option<Answer>,
    /// What somebody hears who joins, by the date of the question. An answer that isn't here is
    /// given by another process of the server, or by none any more.
    joins: HashMap<String, VecDeque<Answer>>,
    /// The server fails where a request (method and path) ends like this.
    broken: Vec<&'static str>,
    /// A stop is taken with a yes and reaches nobody, as on a server of several processes.
    deaf: bool,
    /// It takes a policy for a chat with a yes and doesn't keep it.
    forgets: bool,
    /// An older server: it doesn't say the number of what was asked.
    numberless: bool,
    /// What a guardrail takes out of a message before anybody else sees it.
    masks: Option<&'static str>,
}

type Shared = Arc<Mutex<Kept>>;

struct World {
    env: Env,
    server: Server,
    kept: Shared,
}

fn config(more: Value) -> Value {
    json!([{"id": "features:tool_permissions", "settings": more}])
}

/// An assistant with one tool; `more` replaces fields.
fn assistant(id: &str, name: &str, more: Value) -> Value {
    let mut a = json!({
        "id": id, "name": name, "type": "codemie", "tool_permissions": null,
        "toolkits": [{"toolkit": "Jira", "tools": [{"name": "create_issue"}]}],
        "mcp_servers": [], "assistant_ids": [], "nested_assistants": [], "skill_ids": [],
        "skills": [], "system_prompt": MARK,
    });
    a.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    a
}

fn locked(policy: &str) -> Value {
    json!({"tool_permissions": {"tool_call_policy": policy, "allow_override": false}})
}

fn chat(id: &str, history: Value) -> Value {
    json!({
        "id": id, "conversation_name": "Release notes", "folder": null, "pinned": false,
        "project": "harbor", "llm_model": null, "tool_call_policy": null, "user_name": MARK,
        "assistant_ids": ["a-1"], "initial_assistant_id": "a-1", "finished_at": null,
        "assistant_data": [
            {"assistant_id": "a-1", "assistant_name": "Release Writer", "hide_tool_outputs": false,
             "conversation_starters": ["Draft the notes"], "context": MARK},
        ],
        "history": history, "is_workflow_conversation": false,
    })
}

/// A date nobody else has: the server notes one with each question.
fn moment() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!(
        "2026-12-20T09:{:02}:{:02}.000{:03}",
        n / 60_000 % 60,
        n / 1000 % 60,
        n % 1000
    )
}

/// Words as the editor of CodeMie's own window has them.
fn typed(text: &str) -> String {
    let safe = text.replace('&', "&amp;").replace('<', "&lt;");
    let lines = safe.replace('>', "&gt;");
    let lines = lines.split('\n').map(|line| format!("<p>{line}</p>"));
    lines.collect::<String>().replace("<p></p>", "<p><br></p>")
}

/// The same as the server has them when nobody said how they were typed.
fn escaped(text: &str) -> String {
    let safe = text.replace('&', "&amp;").replace('<', "&lt;");
    let safe = safe.replace('>', "&gt;").replace('"', "&quot;");
    safe.replace('\'', "&#x27;")
}

fn asks(index: usize, text: &str) -> Value {
    json!({"role": "User", "message": text, "messageRaw": typed(text), "historyIndex": index,
        "fileNames": [], "date": moment()})
}

fn answers(index: usize, text: &str) -> Value {
    json!({"role": "Assistant", "message": text, "historyIndex": index, "inProgress": false,
        "status": "success", "assistantId": "a-1", "thoughts": [], "fileNames": [],
        "date": moment()})
}

/// Two turns, the first of them answered twice.
fn some_turns() -> Value {
    json!([
        asks(0, "one"),
        answers(0, "first"),
        asks(1, "two"),
        answers(1, "other"),
        asks(0, "one again"),
        answers(0, "second"),
    ])
}

fn waiting_step(id: &str, name: &str, input: &str) -> Value {
    json!({"id": id, "parent_id": null, "author_name": name, "author_type": "Tool",
        "input_text": input, "metadata": {}, "interrupted": true, "in_progress": false,
        "message": "It waits for you.", "children": []})
}

/// The model says this in the step `id`.
fn says(id: &str, words: &str) -> Value {
    json!({"last": false, "thought": {"id": id, "author_name": "Codemie Thoughts",
        "author_type": "Tool", "message": words, "in_progress": true}})
}

fn closing(text: &str) -> Value {
    json!({"generated": text, "generated_chunk": "", "last": true, "success": true, "thought": null})
}

fn joined(chunks: &[Value]) -> Vec<u8> {
    chunks
        .iter()
        .map(Value::to_string)
        .collect::<String>()
        .into_bytes()
}

/// An answer that is given at once.
fn saying(text: &str) -> (Answer, Value) {
    let chunks = joined(&[says("m-1", text), closing(text)]);
    (Answer::pieces([chunks]), json!({"message": text}))
}

/// One that stops at these calls: `(id, name, arguments)`.
fn pausing(calls: &[(&str, &str, &str)]) -> (Answer, Value) {
    let steps: Vec<Value> = calls
        .iter()
        .map(|(id, n, i)| waiting_step(id, n, i))
        .collect();
    let chunks: Vec<Value> = steps
        .iter()
        .map(|s| json!({"thought": s, "last": true}))
        .collect();
    (
        Answer::pieces([joined(&chunks)]),
        json!({"message": "", "thoughts": steps}),
    )
}

/// Fails where something may never end.
async fn soon<T>(what: impl Future<Output = T>) -> T {
    let done = tokio::time::timeout(Duration::from_secs(15), what).await;
    done.expect("it never ended")
}

/// Connect doesn't listen any more.
async fn closes(feed: &Feed) {
    let closing = async {
        while feed.is_heard() {
            feed.say(" ");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    soon(closing).await;
}

/// One that the test gives itself; until it stores another entry it is on its way.
fn feeding() -> ((Answer, Value), Feed) {
    let (answer, feed) = Answer::streamed();
    ((answer, json!({"inProgress": true})), feed)
}

fn body(r: &Seen) -> Value {
    serde_json::from_slice(&r.body).unwrap_or(Value::Null)
}

/// After a decision the last answer goes on as a new one to the same question. How that was typed
/// is forgotten.
fn goes_on(history: &mut [Value]) {
    let start = history.len() - 2;
    for e in &mut history[start..] {
        e["date"] = json!(moment());
    }
    let asked = escaped(history[start]["message"].as_str().unwrap());
    history[start]["messageRaw"] = json!(asked);
}

/// The dates of the questions whose answers have no end.
fn on_their_way(chat: &Value) -> Vec<String> {
    let mut date = String::new();
    let mut open = Vec::new();
    for e in items(&chat["history"]) {
        if e["role"] == "User" {
            date = e["date"].as_str().unwrap_or_default().into();
        } else if e["inProgress"] == json!(true) {
            open.push(date.clone());
        }
    }
    open
}

/// What the server gives of a chat, all of it or a page of its history.
fn given(kept: &Kept, id: &str, r: &Seen) -> Option<Value> {
    let mut c = kept.chats.get(id)?.clone();
    let history = c["history"].as_array_mut().unwrap();
    let mut number = json!(null);
    for e in history.iter_mut() {
        if e["role"] == "User" {
            number = json!(format!("r-{}", e["date"].as_str().unwrap_or_default()));
        } else if !kept.numberless {
            // Written with the answer from its beginning, and again at its end.
            e["requestId"] = number.clone();
        }
    }
    let page = r.asked("per_page");
    if let Some(many) = &page {
        assert_eq!(r.asked("sort_order").as_deref(), Some("desc"));
        // By the dates of the entries, not by their places in the list.
        history.sort_by_key(|e| std::cmp::Reverse(e["date"].as_str().map(String::from)));
        history.truncate(many.parse().unwrap());
    }
    // A chat without a name has the words of the first entry that is given with it.
    let first = history.first().map(|e| e["message"].clone());
    if c["conversation_name"] == "" {
        c["conversation_name"] = first.unwrap_or(json!(""));
    }
    if page.is_some() {
        // A page is read without it, and says so as if there were none.
        c["tool_call_policy"] = json!(null);
    }
    Some(c)
}

fn respond(kept: &mut Kept, r: &Seen) -> Answer {
    let what = format!("{} {}", r.method, r.path());
    if kept.broken.iter().any(|end| what.ends_with(end)) {
        return Answer::error(500, "no");
    }
    let path: Vec<&str> = r.path().split('/').skip(2).collect();
    let one = |found: Option<&Value>| match found {
        Some(v) => Answer::json(v.clone()),
        None => Answer::error(404, "Not found"),
    };
    let say = |kept: &mut Kept, chat: &str, message: Option<&Value>| {
        let (answer, stored) = kept.says.pop_front().expect("nobody expects this message");
        if stored.is_null() {
            return answer;
        }
        let c = kept.chats.get_mut(chat).expect("a chat that is there");
        let history = c["history"].as_array_mut().unwrap();
        if message.is_none() {
            goes_on(history);
        }
        if let Some(m) = message {
            let next = history
                .iter()
                .filter_map(|e| e["historyIndex"].as_u64())
                .max();
            let next = json!(next.map_or(0, |n| n + 1));
            let index = Some(&m["history_index"])
                .filter(|i| !i.is_null())
                .unwrap_or(&next);
            let index = index.as_u64().unwrap() as usize;
            let text = m["text"].as_str().unwrap();
            let mut user = asks(index, &text.replace(kept.masks.unwrap_or("\0"), "*****"));
            user["fileNames"] = m["file_names"].clone();
            user["messageRaw"] = m["content_raw"].clone();
            history.push(user);
            history.push(answers(index, ""));
        }
        let entry = history.last_mut().unwrap().as_object_mut().unwrap();
        entry.extend(json!({"inProgress": false}).as_object().unwrap().clone());
        entry.extend(stored.as_object().unwrap().clone());
        answer
    };
    match (r.method.as_str(), &path[..]) {
        ("GET", ["assistants", "id", id]) => one(kept.assistants.get(*id)),
        ("GET", ["llm_models"]) => {
            let usual = || Answer::error(404, "Not found");
            let of_project = r.asked("project_id").and(kept.offers.clone());
            of_project.or(kept.models.clone()).unwrap_or_else(usual)
        }
        ("GET", ["assistants", "metrics", _]) => Answer::json(json!({
            "total_input_tokens": 1200, "total_output_tokens": 300, "total_money_spent": 0.02,
            "conversation_id": MARK,
        })),
        ("POST", ["conversations"]) => {
            let mut new = chat("c-new", json!([]));
            new["conversation_name"] = json!("");
            kept.chats.insert("c-new".into(), new.clone());
            Answer::json(new)
        }
        // The first answer that is on its way there, whoever asked for it.
        ("GET", ["conversations", id, "stream"]) => {
            let open = kept.chats.get(*id).map(on_their_way).unwrap_or_default();
            let mut bodies = open
                .iter()
                .filter_map(|on| kept.joins.get_mut(on)?.pop_front());
            let nothing = || Answer::raw(200, "").with("content-type", "application/x-ndjson");
            bodies.next().unwrap_or_else(nothing)
        }
        ("POST", ["conversations", id, "abort"]) => {
            let Some(c) = kept.chats.get_mut(*id) else {
                return Answer::error(404, "No such chat");
            };
            // No other entry than the last one is marked.
            if let Some(last) = c["history"].as_array_mut().unwrap().last_mut() {
                if last["inProgress"] == json!(true) && !kept.deaf {
                    last["inProgress"] = json!(false);
                    last["status"] = json!("interrupted");
                }
            }
            Answer::json(json!({"message": "It ends"}))
        }
        ("GET", ["conversations", id]) => one(given(kept, id, r).as_ref()),
        ("PUT", ["conversations", id]) => {
            let c = kept.chats.get_mut(*id).unwrap();
            if let Some(policy) = body(r).get("toolCallPolicy").filter(|_| !kept.forgets) {
                c["tool_call_policy"] = policy.clone();
            }
            Answer::json(c.clone())
        }
        ("POST", ["assistants", id, "model"]) => {
            assert!(kept.assistants.contains_key(*id));
            let m = body(r);
            say(kept, m["conversation_id"].as_str().unwrap(), Some(&m))
        }
        ("POST", ["assistants", _, "model", "tool-call", "resume"]) => {
            let d = body(r);
            let id = d["conversation_id"].as_str().unwrap();
            let last = kept.chats[id]["history"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .clone();
            let waiting = |v: &Value| -> HashSet<String> {
                let steps = items(v).filter(|t| t["interrupted"] == json!(true));
                steps
                    .map(|t| t["id"].as_str().unwrap().to_string())
                    .collect()
            };
            let decided = items(&d["decisions"]).map(|d| d["thought_id"].as_str().unwrap());
            let decided: HashSet<_> = decided.map(String::from).collect();
            if waiting(&last["thoughts"]).is_empty() {
                return Answer::error(404, "Nothing waits here");
            }
            if waiting(&last["thoughts"]) != decided {
                return Answer::error(409, "Others wait here");
            }
            // What was decided on doesn't wait any more.
            let last = kept.chats.get_mut(id).unwrap()["history"]
                .as_array_mut()
                .unwrap();
            let steps = last.last_mut().unwrap()["thoughts"].as_array_mut().unwrap();
            for d in items(&d["decisions"]) {
                let step = steps
                    .iter_mut()
                    .find(|t| t["id"] == d["thought_id"])
                    .unwrap();
                step["interrupted"] = json!(false);
                if d["action"] == "deny" {
                    step["aborted"] = json!(true);
                    step["message"] = json!("This was denied.");
                }
            }
            say(kept, id, None)
        }
        ("GET", ["conversations"]) => {
            let mut all: Vec<_> = kept.chats.values().cloned().collect();
            all.sort_by_key(|c| c["id"].as_str().map(String::from));
            Answer::json(json!(all))
        }
        ("DELETE", ["conversations", id]) => {
            kept.chats.remove(*id);
            Answer::json(json!({"message": "It is gone"}))
        }
        ("DELETE", ["conversations", id, "history"]) => {
            kept.chats.get_mut(*id).unwrap()["history"] = json!([]);
            Answer::json(json!({}))
        }
        ("POST", ["feedback"]) => Answer::json(json!({"id": "f-1"})),
        ("DELETE", ["feedback"]) => Answer::json(json!({"message": "removed"})),
        ("POST", ["share", "conversations"]) => {
            Answer::refused(201, json!({"token": "share-of-mira", "share_id": MARK}))
        }
        _ => Answer::error(404, "Not found"),
    }
}

impl World {
    async fn new() -> World {
        World::with(config(json!({"enabled": true}))).await
    }

    /// The assistant `a-1` with one tool and the chat `c-1` with two turns.
    async fn with(config: Value) -> World {
        let kept: Shared = Arc::default();
        {
            let mut k = lock(&kept);
            let writer = assistant("a-1", "Release Writer", json!({}));
            k.assistants.insert("a-1".into(), writer);
            k.chats.insert("c-1".into(), chat("c-1", some_turns()));
        }
        let answers = kept.clone();
        let server = Server::with_config(config, move |r| respond(&mut lock(&answers), r)).await;
        let env = signed_in(&server, "mira");
        World { env, server, kept }
    }

    fn set<T>(&self, change: impl FnOnce(&mut Kept) -> T) -> T {
        change(&mut lock(&self.kept))
    }

    fn assistant(&self, id: &str, name: &str, more: Value) {
        self.set(|k| k.assistants.insert(id.into(), assistant(id, name, more)));
    }

    /// The date of the last question in a chat.
    fn asked_last(&self, chat: &str) -> String {
        self.set(|k| {
            let all = items(&k.chats[chat]["history"]).filter(|e| e["role"] == "User");
            all.last().unwrap()["date"].as_str().unwrap().into()
        })
    }

    /// Whoever joins the answer to this question hears what the feed gives.
    fn joins(&self, date: &str) -> Feed {
        let (answer, feed) = Answer::streamed();
        self.set(|k| k.joins.entry(date.into()).or_default().push_back(answer));
        feed
    }

    /// The next message or decision is answered with this; `null` in place of the stored answer:
    /// nothing is stored.
    fn next(&self, says: (Answer, Value)) {
        self.set(|k| k.says.push_back(says));
    }

    /// The stored last answer of a chat is this from now on.
    fn store(&self, chat: &str, entry: Value) {
        self.set(|k| {
            let history = k.chats.get_mut(chat).unwrap()["history"]
                .as_array_mut()
                .unwrap();
            let last = history.last_mut().unwrap().as_object_mut().unwrap();
            last.extend(entry.as_object().unwrap().clone());
        });
    }

    async fn ask(&self, op: &str, args: Value) -> Result<Reply, Fail> {
        request(&self.env.services, "codemie", op, args, true).await
    }

    async fn choose(&self, token: &str, choice: Value) -> Result<Reply, Fail> {
        answer(&self.env.services, "codemie", token, choice).await
    }

    /// Sends, and gives the stream.
    async fn send(&self, args: Value) -> String {
        let sent = value(self.ask("chat.send", args).await);
        sent["stream"].as_str().unwrap().into()
    }

    /// Sends, and waits for the end of the answer.
    async fn sends(&self, args: Value) {
        self.next(saying("ok"));
        let s = self.send(args).await;
        self.over(&s).await;
    }

    /// What was sent there, in its order.
    fn posts(&self, path: &str) -> Vec<Value> {
        let seen = self.server.seen();
        let seen = seen
            .iter()
            .filter(|r| r.path() == path && r.method == "POST");
        seen.map(body).collect()
    }

    fn messages(&self) -> Vec<Value> {
        self.posts("/v1/assistants/a-1/model")
    }

    fn decisions(&self) -> Vec<Value> {
        self.posts("/v1/assistants/a-1/model/tool-call/resume")
    }

    /// Follows a stream as the page does, until it says one of these states.
    async fn follow(&self, stream: &str, until: &[&str]) -> Value {
        let (mut after, mut epoch, mut text) = (0, 0, Vec::new());
        let mut steps: Vec<Value> = Vec::new();
        for _ in 0..500 {
            let args =
                json!({"stream": stream, "after": after, "epoch": epoch, "length": text.len()});
            let mut news = call(&self.env, "chat.next", args).await.unwrap();
            text.truncate(news["from"].as_u64().unwrap() as usize);
            text.extend(news["text"].as_str().unwrap().encode_utf16());
            for step in items(&news["steps"]) {
                match steps.iter_mut().find(|s| s["id"] == step["id"]) {
                    Some(old) => *old = step.clone(),
                    None => steps.push(step.clone()),
                }
            }
            if until.contains(&news["state"].as_str().unwrap()) {
                news["text"] = json!(String::from_utf16(&text).unwrap());
                news["steps"] = json!(steps);
                return news;
            }
            after = news["version"].as_u64().unwrap();
            epoch = news["epoch"].as_u64().unwrap();
        }
        panic!("{stream} never came to {until:?}")
    }

    /// What the stream has once that is `so`.
    async fn hears(&self, stream: &str, so: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..2000 {
            let all = json!({"stream": stream, "after": 0, "epoch": 0, "length": 0});
            let now = call(&self.env, "chat.next", all).await.unwrap();
            if so(&now) {
                return now;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        panic!("{stream} never came to that")
    }

    async fn over(&self, stream: &str) -> Value {
        self.follow(stream, &["done", "stopped", "error"]).await
    }

    async fn get(&self, chat: &str) -> Value {
        call(&self.env, "chat.get", json!({"chat": chat}))
            .await
            .unwrap()
    }
}

const OVER: [&str; 4] = ["done", "stopped", "error", "waiting"];

// ------------------------------------------------------------------ sending

#[tokio::test]
async fn a_new_chat_is_made_before_the_first_message() {
    let w = World::new().await;
    w.next(saying("Here is a draft."));
    let args = json!({"assistant": "a-1", "text": "Draft the notes"});
    let sent = value(w.ask("chat.send", args).await);
    assert_eq!(sent["chat"], "c-new");
    let end = w.over(sent["stream"].as_str().unwrap()).await;
    assert_eq!(
        (&end["state"], &end["text"]),
        (&json!("done"), &json!("Here is a draft."))
    );
    assert_eq!(end["turn"]["answers"][0]["text"], "Here is a draft.");
    assert_eq!(end["turn"]["user"]["text"], "Draft the notes");
    let changes: Vec<_> = w
        .server
        .seen()
        .into_iter()
        .filter(|r| r.method == "POST")
        .collect();
    let paths: Vec<_> = changes.iter().map(Seen::path).collect();
    assert_eq!(paths, ["/v1/conversations", "/v1/assistants/a-1/model"]);
    let made =
        json!({"initialAssistantId": "a-1", "mcpServerSingleUsage": false, "isWorkflow": false});
    assert_eq!(body(&changes[0]), made);
    let message = body(&changes[1]);
    assert_eq!(message["conversation_id"], "c-new");
    assert_eq!(
        (&message["stream"], &message["history"]),
        (&json!(true), &json!([]))
    );
    // Another assistant's chat isn't made when the assistant can't be read.
    let e = w
        .ask("chat.send", json!({"assistant": "a-9", "text": "x"}))
        .await
        .unwrap_err();
    assert_eq!(e.code, "not_found");
    assert_eq!(w.posts("/v1/conversations").len(), 1);
}

#[tokio::test]
async fn a_message_carries_the_earlier_turns() {
    let w = World::new().await;
    let line = |role: &str, text: &str| json!({"role": role, "message": text});
    let first = [line("User", "one again"), line("Assistant", "second")];
    w.next(saying("third"));
    let s = w
        .send(json!({"chat": "c-1", "assistant": "a-1", "text": "three"}))
        .await;
    let end = w.over(&s).await;
    assert_eq!(end["turn"]["index"], 2);
    let message = &w.messages()[0];
    let mut all = first.to_vec();
    all.extend([line("User", "two"), line("Assistant", "other")]);
    assert_eq!(message["history"], json!(all));
    assert_eq!(
        (&message["text"], &message["content_raw"]),
        (&json!("three"), &json!("<p>three</p>"))
    );
    assert_eq!(message["history_index"], 2);
    // Answering again tells only what came before that turn.
    w.next(saying("better"));
    let args = json!({"chat": "c-1", "assistant": "a-1", "text": "two!", "turn": 1});
    let s = w.send(args).await;
    let end = w.over(&s).await;
    let message = &w.messages()[1];
    assert_eq!(
        (&message["history"], &message["history_index"]),
        (&json!(first), &json!(1))
    );
    let answers: Vec<_> = items(&end["turn"]["answers"])
        .map(|a| (a["text"].clone(), a["asked"].clone()))
        .collect();
    // The first one was given to other words.
    let first = (json!("other"), json!("two"));
    assert_eq!(answers, [first, (json!("better"), json!(null))]);
    let e = w
        .ask(
            "chat.send",
            json!({"chat": "c-1", "assistant": "a-1", "turn": 9}),
        )
        .await;
    assert_eq!(e.unwrap_err().code, "not_found");
}

#[tokio::test]
async fn answering_again_without_text_reuses_the_text_and_files() {
    let w = World::new().await;
    w.set(|k| {
        let mut ask = asks(2, "Read & sum up");
        ask["messageRaw"] = json!("Read &amp; sum up");
        ask["fileNames"] = json!(["MTV+eA=="]);
        let history = k.chats.get_mut("c-1").unwrap()["history"]
            .as_array_mut()
            .unwrap();
        history.extend([ask, answers(2, "short")]);
    });
    w.next(saying("shorter"));
    let s = w
        .send(json!({"chat": "c-1", "assistant": "a-1", "turn": 2}))
        .await;
    w.over(&s).await;
    let message = &w.messages()[0];
    assert_eq!(
        (&message["text"], &message["file_names"]),
        (&json!("Read & sum up"), &json!(["MTV+eA=="]))
    );
    assert_eq!(message["history_index"], 2);
    // Another text has files of its own, or none.
    w.next(saying("other"));
    let s = w
        .send(json!({"chat": "c-1", "assistant": "a-1", "turn": 2, "text": "x"}))
        .await;
    w.over(&s).await;
    assert_eq!(w.messages()[1]["file_names"], json!([]));
    // Files without the text they belong to, or nothing at all.
    for wrong in [
        json!({"chat": "c-1", "assistant": "a-1", "turn": 2, "files": ["MTV+eA=="]}),
        json!({"chat": "c-1", "assistant": "a-1"}),
        json!({"chat": "c-1", "assistant": "a-1", "text": "  "}),
        json!({"chat": "c-1", "assistant": "a-1", "text": "x", "files": ["../x"]}),
        json!({"chat": "c-1", "assistant": "a-1", "text": "x", "files": vec!["a"; 21]}),
        json!({"chat": "c-1", "assistant": "a-1", "text": "x", "skills": vec!["a"; 11]}),
        json!({"chat": "c-1", "assistant": "a-1", "text": "x", "sources": ["a/b"]}),
        json!({"assistant": "a-1", "text": "x", "turn": 0}),
        json!({"chat": "../c", "assistant": "a-1", "text": "x"}),
    ] {
        assert_eq!(
            refused(&w.env, "chat.send", wrong.clone()).await,
            "bad",
            "{wrong}"
        );
    }
    assert_eq!(w.messages().len(), 2);
}

/// CodeMie's own window sends the words, and beside them the HTML of its editor. Only that has the
/// people and assistants who are mentioned.
#[tokio::test]
async fn words_from_codemies_own_window_are_plain() {
    let w = World::new().await;
    let words = "First line\n\nAsk , if a < b";
    w.set(|k| {
        let mut ask = asks(2, words);
        let mention = "<span class=\"mention\" data-id=\"a-2\">@Courier</span>";
        let html = typed(words).replace("Ask ,", &format!("Ask {mention},"));
        ask["messageRaw"] = json!(html);
        let history = &mut k.chats.get_mut("c-1").unwrap()["history"];
        let history = history.as_array_mut().unwrap();
        history.extend([ask, answers(2, "short")]);
    });
    let turn = |turn: &Value| turn["user"]["text"].clone();
    assert_eq!(turn(&w.get("c-1").await["turns"][2]), words);
    let rate = json!({"chat": "c-1", "turn": 2, "answer": 0, "mark": "up"});
    call(&w.env, "chat.rate", rate).await.unwrap();
    assert_eq!(w.posts("/v1/feedback")[0]["request"], words);
    // Answered again as it is, and with other words: both are sent as that window would.
    let other = "if a < b && c:\n  \"<div>\"\n\nend";
    let mut end = Value::Null;
    for text in [None, Some(other)] {
        w.next(saying("better"));
        let args = json!({"chat": "c-1", "assistant": "a-1", "turn": 2, "text": text});
        end = w.over(&w.send(args).await).await;
    }
    let sent = w.messages();
    let sent: Vec<_> = sent
        .iter()
        .map(|m| (&m["text"], &m["content_raw"]))
        .collect();
    let html = "<p>First line</p><p><br></p><p>Ask , if a &lt; b</p>";
    let others = "<p>if a &lt; b &amp;&amp; c:</p><p>  \"&lt;div&gt;\"</p><p><br></p><p>end</p>";
    assert_eq!(
        sent,
        [
            (&json!(words), &json!(html)),
            (&json!(other), &json!(others))
        ]
    );
    // The older answers say in plain words what they were to, and the model hears such words.
    assert_eq!(turn(&end["turn"]), other);
    let asked: Vec<_> = items(&end["turn"]["answers"])
        .map(|a| &a["asked"])
        .collect();
    assert_eq!(asked, [&json!(words), &json!(words), &json!(null)]);
    w.next(saying("ok"));
    let s = w
        .send(json!({"chat": "c-1", "assistant": "a-1", "text": "x"}))
        .await;
    w.over(&s).await;
    assert_eq!(w.messages()[2]["history"][4]["message"], other);
}

#[tokio::test]
async fn a_model_or_folder_is_sent_only_when_set() {
    let w = World::new().await;
    w.next(saying("ok"));
    let s = w
        .send(json!({"assistant": "a-1", "text": "x", "model": null, "skills": [], "web": null}))
        .await;
    w.over(&s).await;
    let made = &w.posts("/v1/conversations")[0];
    assert!(made.get("folder").is_none(), "{made}");
    let message = &w.messages()[0];
    let mut keys: Vec<_> = message
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    let bare = [
        "content_raw",
        "conversation_id",
        "file_names",
        "history",
        "history_index",
        "stream",
        "text",
        "tool_call_policy",
    ];
    assert_eq!(keys, bare);
    w.next(saying("ok"));
    let args = json!({
        "chat": "c-1", "assistant": "a-1", "text": "x", "model": "m-1", "skills": ["s-1"],
        "sources": ["d-1"], "web": false, "code": true, "images": true,
    });
    let s = w.send(args).await;
    w.over(&s).await;
    let message = &w.messages()[1];
    for (field, sent) in [
        ("llm_model", json!("m-1")),
        ("skill_ids", json!(["s-1"])),
        ("context_override", json!(["d-1"])),
        ("enable_web_search", json!(false)),
        ("enable_code_interpreter", json!(true)),
        ("enable_image_generation", json!(true)),
    ] {
        assert_eq!(message[field], sent, "{field}");
    }
}

#[tokio::test]
async fn a_message_is_never_sent_twice() {
    let w = World::new().await;
    // The server refuses, or nobody knows what it did: the page hears it, and nothing is repeated.
    for (status, code) in [(500, "server"), (504, "slow"), (429, "limit"), (400, "bad")] {
        let before = w.messages().len();
        w.next((
            Answer::error(status, MARK),
            json!({"message": "", "status": "error"}),
        ));
        let args = json!({"chat": "c-1", "assistant": "a-1", "text": "x"});
        assert_eq!(refused(&w.env, "chat.send", args).await, code);
        assert_eq!(w.messages().len(), before + 1, "{status}");
    }
    assert_eq!(
        call(&w.env, "chat.running", json!({})).await.unwrap(),
        json!([])
    );
    // An integration that wants a sign-in of its own says nothing about the user's.
    let wants = json!({"error": "jira_auth_required", "servers": [MARK]});
    w.next((
        Answer::refused(401, wants),
        json!({"message": "", "status": "error"}),
    ));
    let args = json!({"chat": "c-1", "assistant": "a-1", "text": "x"});
    let e = call(&w.env, "chat.send", args).await.unwrap_err();
    assert_eq!(e.code, "permission");
    assert!(e.message.contains("integration"), "{}", e.message);
    let known = call(&w.env, "account.get", json!({})).await.unwrap();
    assert_eq!(known["state"], "in");
}

#[tokio::test]
async fn one_answer_at_a_time_in_a_chat() {
    let w = World::new().await;
    let (says, feed) = feeding();
    w.next(says);
    let args = json!({"chat": "c-1", "assistant": "a-1", "text": "x"});
    let s = w.send(args.clone()).await;
    assert_eq!(refused(&w.env, "chat.send", args.clone()).await, "busy");
    for op in ["chat.remove", "chat.clear"] {
        assert_eq!(
            refused(&w.env, op, json!({"chat": "c-1"})).await,
            "busy",
            "{op}"
        );
    }
    assert_eq!(w.messages().len(), 1);
    feed.chunks(&[closing("ok")]);
    w.store("c-1", json!({"inProgress": false, "message": "ok"}));
    drop(feed);
    w.over(&s).await;
    // Another window of CodeMie answers there: that counts too.
    w.store("c-1", json!({"inProgress": true, "message": ""}));
    assert_eq!(refused(&w.env, "chat.send", args.clone()).await, "busy");
    // And a call that waits must be decided on, or stopped, first.
    w.store(
        "c-1",
        json!({"inProgress": false, "thoughts": [waiting_step("t-1", "Send Mail", "{}")]}),
    );
    assert_eq!(refused(&w.env, "chat.send", args).await, "busy");
    assert_eq!(w.messages().len(), 1);
}
