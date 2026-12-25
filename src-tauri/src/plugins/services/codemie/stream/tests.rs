use super::super::history::{turns, State};
use super::*;

impl Splitter {
    /// The values that are whole now, when all of it makes sense.
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<Value>, Fail> {
        let (values, broke) = self.read(bytes);
        broke.map_or(Ok(values), Err)
    }
}

/// What the server sends about a step, with all the fields it has.
fn thought(id: &str, name: &str, message: &str, running: bool) -> Value {
    json!({
        "id": id, "parent_id": null, "metadata": {}, "in_progress": running, "event_type": null,
        "input_text": null, "message": message, "author_type": "Tool", "author_name": name,
        "output_format": "text", "error": false, "interrupted": false, "aborted": false,
        "truncated": null, "children": [], "routing": null,
    })
}

fn chunk(thought: Value) -> Value {
    json!({
        "time_elapsed": null, "generated_chunk": null, "generated": null, "thought": thought,
        "context": null, "last": false, "debug": null, "execution_error": null, "success": null,
        "agent_error": null, "tool_errors": null, "money_spent": null,
    })
}

/// The model says `words` in the step `id`.
fn says(id: &str, words: &str) -> Value {
    chunk(thought(id, "Codemie Thoughts", words, true))
}

fn tool(id: &str, name: &str, input: &str) -> Value {
    let mut t = thought(id, name, "", true);
    t["input_text"] = json!(input);
    chunk(t)
}

fn tool_ends(id: &str, name: &str, output: &str) -> Value {
    chunk(thought(id, name, output, false))
}

fn waits(id: &str, name: &str, input: &str) -> Value {
    let mut t = thought(id, name, "It waits for you.", false);
    t["input_text"] = json!(input);
    t["interrupted"] = json!(true);
    let mut c = chunk(t);
    c["last"] = json!(true);
    c
}

fn over(state: State, error: Option<Fail>) -> Answer {
    Answer {
        state,
        error,
        ..Answer::begun("a-1", &"x".into())
    }
}

fn closing(generated: &str) -> Value {
    let mut c = chunk(Value::Null);
    c["generated"] = json!(generated);
    c["generated_chunk"] = json!("");
    c["last"] = json!(true);
    c["success"] = json!(true);
    c["time_elapsed"] = json!(3.5);
    c
}

fn heard(chunks: &[Value]) -> Live {
    let mut live = Live::default();
    chunks.iter().for_each(|c| live.apply(c));
    live
}

/// A page that follows an answer, the way the design tells it to.
#[derive(Default)]
struct Page {
    version: u64,
    epoch: u64,
    text: Vec<u16>,
    steps: Vec<Value>,
}

impl Page {
    /// Asks what is new, takes it over and gives it back.
    fn look(&mut self, live: &Live) -> Value {
        let news = live.since(self.version, self.epoch, self.text.len());
        let from = news["from"].as_u64().unwrap() as usize;
        assert!(from <= self.text.len(), "{from} of {}", self.text.len());
        self.text.truncate(from);
        self.text
            .extend(news["text"].as_str().unwrap().encode_utf16());
        for step in items(&news["steps"]) {
            match self.steps.iter_mut().find(|s| s["id"] == step["id"]) {
                Some(old) => *old = step.clone(),
                None => self.steps.push(step.clone()),
            }
        }
        self.version = news["version"].as_u64().unwrap();
        self.epoch = news["epoch"].as_u64().unwrap();
        news
    }

    fn text(&self) -> String {
        String::from_utf16(&self.text).expect("no half of a character")
    }
}

// ------------------------------------------------------------------ Splitter

#[test]
fn objects_come_back_to_back() {
    let mut s = Splitter::default();
    let got = s
        .push(b"{\"a\":\"}{\"}{\"a\":[1,{\"b\":\"\\\"}\"}]}\n [2] \"x\"{}")
        .unwrap();
    let all = [
        json!({"a": "}{"}),
        json!({"a": [1, {"b": "\"}"}]}),
        json!([2]),
        json!("x"),
        json!({}),
    ];
    assert_eq!(got, all);
    assert_eq!(s.waiting(), 0);
    // One that isn't whole waits, and spaces around it are nothing.
    assert_eq!(s.push(b" \r\n\t{\"a\"").unwrap(), [] as [Value; 0]);
    assert_eq!(s.push(b":1}").unwrap(), [json!({"a": 1})]);
    // A number ends where something else begins.
    assert_eq!(s.push(b"12").unwrap(), [] as [Value; 0]);
    assert_eq!(s.push(b"3{}").unwrap(), [json!(123), json!({})]);
    assert_eq!(s.push(b"null true ").unwrap(), [json!(null), json!(true)]);
    for broken in ["{]", "}", "<html>", "{\"a\" 1}", "nul "] {
        let e = Splitter::default().push(broken.as_bytes()).unwrap_err();
        assert_eq!(e.code, "server", "{broken}");
    }
}

#[test]
fn a_cut_inside_a_character_waits() {
    let body = "{\"text\":\"é 🙂 }{ \\\" \\\\\"}{\"text\":\"🙂\\ud83d\\ude42\"}\n{\"n\":[{}]}";
    let whole = Splitter::default().push(body.as_bytes()).unwrap();
    assert_eq!(whole.len(), 3);
    assert_eq!(whole[0]["text"], "é 🙂 }{ \" \\");
    for cut in 0..=body.len() {
        let (one, two) = body.as_bytes().split_at(cut);
        let mut s = Splitter::default();
        let mut got = s.push(one).unwrap();
        got.extend(s.push(two).unwrap());
        assert_eq!(got, whole, "cut at {cut}");
    }
    let mut s = Splitter::default();
    let bytes = body.as_bytes().chunks(1);
    let got: Vec<Value> = bytes.flat_map(|b| s.push(b).unwrap()).collect();
    assert_eq!(got, whole);
}

#[test]
fn one_value_over_the_limit_fails() {
    let piece = vec![b'x'; 64 * 1024];
    let mut s = Splitter::default();
    s.push(b"{\"a\":\"").unwrap();
    let mut said = 0;
    let e = loop {
        match s.push(&piece) {
            Ok(values) => assert!(values.is_empty()),
            Err(e) => break e,
        }
        said += piece.len();
        assert!(said <= VALUE, "no end at {said}");
    };
    assert_eq!(e.code, "limit");
    assert!(said + piece.len() >= VALUE);
    // Whole ones that are too long too, however they arrive; and many short ones aren't one.
    let long = format!("{{\"a\":\"{}\"}}", "x".repeat(VALUE));
    let e = Splitter::default().push(long.as_bytes()).unwrap_err();
    assert_eq!(e.code, "limit");
    let many = format!("[\"{}\"]", "x".repeat(VALUE / 8)).repeat(20);
    let got = Splitter::default().push(many.as_bytes()).unwrap();
    assert_eq!(got.len(), 20);
}

#[test]
fn a_long_value_is_looked_at_once() {
    // Were its beginning looked at again for each piece, this would take minutes.
    let mut s = Splitter::default();
    s.push(b"[\"").unwrap();
    let began = std::time::Instant::now();
    for _ in 0..VALUE / 64 - 1 {
        s.push(&[b'x'; 64]).unwrap();
    }
    assert_eq!(s.push(b"\"]").unwrap().len(), 1);
    assert!(began.elapsed() < std::time::Duration::from_secs(20));
}

// ------------------------------------------------------------------ Live

#[test]
fn text_from_thoughts_is_the_live_answer() {
    let mut live = heard(&[
        says("m-1", ""),
        says("m-1", "Here is"),
        says("m-1", " a draft."),
    ]);
    let mut page = Page::default();
    let news = page.look(&live);
    assert_eq!(page.text(), "Here is a draft.");
    assert_eq!(news["steps"], json!([]));
    assert_eq!(news["state"], "running");
    assert_eq!(
        (&news["error"], &news["turn"]),
        (&json!(null), &json!(null))
    );
    // The step's end adds nothing.
    live.apply(&chunk(thought("m-1", "Codemie Thoughts", "", false)));
    page.look(&live);
    assert_eq!(
        (page.text().as_str(), page.steps.len()),
        ("Here is a draft.", 0)
    );
    // Some assistants send the text itself. Then that is the answer.
    let mut piece = chunk(Value::Null);
    piece["generated_chunk"] = json!("Hello");
    let mut live = heard(&[piece.clone(), piece]);
    live.apply(&says("m-2", "thinking"));
    let mut page = Page::default();
    page.look(&live);
    assert_eq!(page.text(), "HelloHello");
    assert_eq!(page.steps[0]["output"], "thinking");
}

#[test]
fn a_remark_before_a_tool_becomes_a_step() {
    let mut live = heard(&[says("m-1", "Let me look.")]);
    let mut page = Page::default();
    let before = page.look(&live)["epoch"].as_u64().unwrap();
    live.apply(&tool("t-1", "Search", "{\"q\":\"pier\"}"));
    let news = page.look(&live);
    assert_eq!(page.text(), "");
    assert!(news["epoch"].as_u64().unwrap() > before);
    let steps = json!([
        {"id": "m-1", "parent": null, "kind": "text", "name": "Codemie Thoughts", "input": null,
         "output": "Let me look.", "state": "running", "cut": false},
        {"id": "t-1", "parent": null, "kind": "tool", "name": "Search",
         "input": "{\"q\":\"pier\"}", "output": null, "state": "running", "cut": false},
    ]);
    assert_eq!(news["steps"], steps);
    live.apply(&tool_ends("t-1", "Search", "3 results"));
    live.apply(&says("m-2", "Found "));
    live.apply(&says("m-2", "it."));
    let news = page.look(&live);
    assert_eq!(page.text(), "Found it.");
    assert_eq!(news["steps"][0]["output"], "3 results");
    assert_eq!(news["steps"][0]["state"], "done");
    assert_eq!(items(&news["steps"]).count(), 1);
    // What a helper says is never the answer.
    let mut helper = thought("h-1", "Archivist", "", true);
    helper["author_type"] = json!("Agent");
    live.apply(&chunk(helper));
    let mut inner = thought("m-3", "Codemie Thoughts", "I am a helper", true);
    inner["parent_id"] = json!("h-1");
    live.apply(&chunk(inner));
    page.look(&live);
    assert_eq!(page.text(), "");
    let last = page.steps.last().unwrap();
    assert_eq!(
        (&last["parent"], &last["output"]),
        (&json!("h-1"), &json!("I am a helper"))
    );
}

#[test]
fn the_closing_text_replaces_the_live_text() {
    let mut live = heard(&[says("m-1", "a }_{ b")]);
    let mut page = Page::default();
    page.look(&live);
    live.apply(&closing("a }{ b"));
    let news = page.look(&live);
    assert_eq!(page.text(), "a }{ b");
    assert_eq!(news["from"], 0);
    assert_eq!(live.ended(), Ended::Closed);
    // The same text once more is no news about it.
    let mut live = heard(&[says("m-1", "same")]);
    let mut page = Page::default();
    let before = page.look(&live)["epoch"].clone();
    live.apply(&closing("same"));
    let news = page.look(&live);
    assert_eq!((&news["epoch"], &news["text"]), (&before, &json!("")));
    // Several may say that it is the last, and what follows still counts.
    let mut live = heard(&[closing("one"), closing("two")]);
    live.apply(&says("m-9", ""));
    let mut page = Page::default();
    page.look(&live);
    assert_eq!(page.text(), "two");
}

#[test]
fn hidden_steps_give_only_the_answer() {
    let nothing = chunk(Value::Null);
    let mut live = heard(&[nothing.clone(), nothing]);
    let mut page = Page::default();
    page.look(&live);
    assert_eq!((page.text().as_str(), page.steps.len()), ("", 0));
    live.apply(&closing("Done."));
    page.look(&live);
    assert_eq!((page.text().as_str(), page.steps.len()), ("Done.", 0));
    // A call that waits is shown all the same, by the few fields it comes with.
    live = heard(&[json!({"last": true, "thought": {
        "id": "t-1", "parent_id": null, "author_name": "Create Issue", "author_type": "Tool",
        "input_text": "{}", "message": "It waits for you.",
        "interrupted": true, "in_progress": false,
    }})]);
    assert_eq!(live.ended(), Ended::Waiting);
    // Nobody can decide on it before that is stored.
    assert_eq!(page.look(&live)["steps"][0]["state"], "running");
    live.wait();
    assert_eq!(page.look(&live)["steps"][0]["state"], "waiting");
}

#[test]
fn two_waiting_calls_are_one_pause() {
    let mut live = heard(&[
        says("m-1", "Two things."),
        waits("t-1", "Create Issue", "{\"title\":\"Fix the pier\"}"),
        waits("t-2", "Send Mail", "{}"),
    ]);
    assert_eq!(live.ended(), Ended::Waiting);
    live.wait();
    let mut page = Page::default();
    let news = page.look(&live);
    assert_eq!(
        (page.text().as_str(), &news["state"]),
        ("", &json!("waiting"))
    );
    let states: Vec<_> = page
        .steps
        .iter()
        .map(|s| s["state"].as_str().unwrap())
        .collect();
    assert_eq!(states, ["running", "waiting", "waiting"]);
    // The server's own words there are no output.
    assert_eq!(page.steps[1]["output"], json!(null));
    // The user allows one. What was decided isn't sent again; what ran comes with new words.
    live.decide(&|id| id == "t-1");
    let news = page.look(&live);
    assert_eq!(news["state"], "running");
    assert_eq!(
        (&page.steps[1]["state"], &page.steps[2]["state"]),
        (&json!("running"), &json!("denied"))
    );
    live.apply(&tool_ends("t-1", "Create Issue", "HAR-7"));
    assert_eq!(live.ended(), Ended::Unsaid);
    live.apply(&closing("Created."));
    assert_eq!(live.ended(), Ended::Closed);
    page.look(&live);
    assert_eq!(
        (&page.steps[1]["output"], &page.steps[1]["state"]),
        (&json!("HAR-7"), &json!("done"))
    );
    assert_eq!(page.text(), "Created.");
}

#[test]
fn null_success_is_not_a_failure() {
    let mut last = closing("Fine.");
    last["success"] = json!(null);
    let live = heard(&[last]);
    assert!(live.error().is_none());
    assert_eq!(live.ended(), Ended::Closed);
    assert_eq!(live.since(0, 0, 0)["text"], "Fine.");
}

#[test]
fn a_failure_keeps_the_text_and_says_why() {
    let key = "Bearer s3cret at http://inner.example.com";
    let mut last = closing(key);
    last["success"] = json!(false);
    last["execution_error"] = json!("agent_timeout");
    last["agent_error"] = json!({"error_code": "agent_timeout", "message": key, "details": key});
    let mut live = heard(&[says("m-1", "So far"), last.clone()]);
    let why = live.error().cloned().unwrap();
    assert_eq!(why.code, "slow");
    live.finish(&over(State::Error, Some(why)), json!({"index": 0}));
    let said = live.since(0, 0, 0);
    assert_eq!(
        (&said["text"], &said["state"]),
        (&json!("So far"), &json!("error"))
    );
    assert_eq!(said["error"]["code"], "slow");
    assert_eq!(said["turn"], json!({"index": 0}));
    // The server's own words can hold anything.
    assert!(!said.to_string().contains("s3cret"), "{said}");
    // Without a code it still failed.
    last["execution_error"] = json!(null);
    last["agent_error"] = json!(null);
    last["generated"] = json!("Half of it");
    let live = heard(&[last]);
    assert_eq!(live.error().unwrap().code, "server");
    assert_eq!(live.since(0, 0, 0)["text"], "Half of it");
    // The check for security says it in a step alone.
    let mut check = thought("s-1", "Security Validator", key, false);
    check["author_type"] = json!("System");
    check["error"] = json!(true);
    let mut last = chunk(check);
    last["generated"] = json!("");
    last["last"] = json!(true);
    assert_eq!(heard(&[last]).error().unwrap().code, "permission");
}

#[test]
fn an_end_without_a_closing_object_asks_the_history() {
    assert_eq!(heard(&[]).ended(), Ended::Unsaid);
    let live = heard(&[says("m-1", "So"), tool("t-1", "Search", "{}")]);
    assert_eq!(live.ended(), Ended::Unsaid);
}

#[test]
fn since_gives_only_what_is_new() {
    let mut live = heard(&[
        tool("t-1", "Search", "{}"),
        tool("t-2", "Read", "{}"),
        says("m-1", "One"),
    ]);
    let mut page = Page::default();
    page.look(&live);
    let nothing = page.look(&live);
    assert_eq!(
        (&nothing["text"], &nothing["steps"]),
        (&json!(""), &json!([]))
    );
    assert_eq!(nothing["from"], 3);
    live.apply(&says("m-1", " two"));
    let news = page.look(&live);
    assert_eq!((&news["from"], &news["text"]), (&json!(3), &json!(" two")));
    assert_eq!(news["steps"], json!([]));
    // A step that changed twice comes once, as it is now.
    live.apply(&chunk(thought("t-1", "Search", "a", true)));
    live.apply(&chunk(thought("t-1", "Search", "b", false)));
    let news = page.look(&live);
    assert_eq!(items(&news["steps"]).count(), 1);
    assert_eq!(
        (&news["steps"][0]["id"], &news["steps"][0]["output"]),
        (&json!("t-1"), &json!("ab"))
    );
    assert_eq!(
        (news["text"].as_str(), page.text().as_str()),
        (Some(""), "One two")
    );
}

#[test]
fn after_zero_gives_everything() {
    let live = heard(&[
        says("m-1", "First"),
        tool("t-1", "Search", "{}"),
        tool_ends("t-1", "Search", "3"),
        says("m-2", "Then"),
    ]);
    let all = live.since(0, 0, 0);
    assert_eq!((&all["text"], &all["from"]), (&json!("Then"), &json!(0)));
    let ids: Vec<_> = items(&all["steps"]).map(|s| s["id"].clone()).collect();
    assert_eq!(ids, ["m-1", "t-1"]);
    // Whatever the page says it knows of the text: with `after: 0` it knows nothing.
    assert_eq!(live.since(0, live.epoch, 3)["text"], "Then");
    // Nor of a version that was never given, or of another epoch.
    assert_eq!(live.since(u64::MAX, live.epoch, 3)["text"], "Then");
    assert_eq!(live.since(live.version, live.epoch - 1, 3)["text"], "Then");
    // More text than there is: what it has too much goes.
    let news = live.since(live.version, live.epoch, usize::MAX);
    assert_eq!((&news["from"], &news["text"]), (&json!(4), &json!("")));
}

#[test]
fn positions_are_utf16() {
    let words = ["🙂", "a🙂é", "", "𝒳𝒴", "z", "\u{200d}🙂🙂", "ü"].repeat(400);
    let whole = words.concat();
    // A page that looks after every piece, or now and then.
    for every in [1, 2, 7, 500] {
        let mut live = Live::default();
        let mut page = Page::default();
        for (i, word) in words.iter().enumerate() {
            live.apply(&says("m-1", word));
            if i % every == 0 {
                page.look(&live);
                assert_eq!(page.text(), live.text.said);
            }
        }
        page.look(&live);
        assert_eq!(page.text(), whole, "every {every}");
    }
    // A position between the halves of a character begins with the whole of it.
    let live = heard(&[says("m-1", &whole)]);
    let units: Vec<u16> = whole.encode_utf16().collect();
    for at in 0..=units.len() {
        let news = live.since(live.version, live.epoch, at);
        let from = news["from"].as_u64().unwrap() as usize;
        assert!(from == at || from + 1 == at, "{at} {from}");
        let rest: Vec<u16> = news["text"].as_str().unwrap().encode_utf16().collect();
        assert_eq!(rest, units[from..], "{at}");
    }
}

#[test]
fn a_long_answer_in_small_steps_stays_linear() {
    // 1 MB in 25,000 pieces, a page that asks after each. Were the text copied or counted from its
    // beginning every time, this would be 12 GB of work.
    let mut live = Live::default();
    let mut page = Page::default();
    let piece = "Schöne Grüße 🙂 von der Mole, wie immer.";
    let began = std::time::Instant::now();
    let mut given = 0;
    for _ in 0..25_000 {
        live.apply(&says("m-1", piece));
        given += page.look(&live)["text"].as_str().unwrap().len();
    }
    assert_eq!(given, 25_000 * piece.len());
    assert!(given > 1024 * 1024);
    assert!(
        began.elapsed() < std::time::Duration::from_secs(10),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn what_is_kept_has_a_limit() {
    let mut live = heard(&[says("m-1", &"x".repeat(TEXT))]);
    assert!(!live.over());
    live.apply(&says("m-1", "x"));
    assert!(live.over());
    // A step keeps 512 KB of what a tool says, and shows 4 of them.
    let mut live = heard(&[tool("t-0", "Read", "{}")]);
    for _ in 0..40 {
        live.apply(&chunk(thought("t-0", "Read", &"é".repeat(32 * 1024), true)));
    }
    let step = live.step("t-0").unwrap();
    assert!((512 * 1024 - 1..=512 * 1024).contains(&step.output.len()));
    let shown = &live.since(0, 0, 0)["steps"][0];
    assert_eq!(shown["cut"], true);
    assert!(shown["output"].as_str().unwrap().len() <= 4096);
    // However it comes: at once too, and an answer's own words aren't a step's.
    let live = heard(&[tool_ends("t-0", "Read", &"x".repeat(600 * 1024))]);
    assert_eq!(live.step("t-0").unwrap().output.len(), 512 * 1024);
    let live = heard(&[says("m-1", &"x".repeat(600 * 1024))]);
    assert_eq!(
        live.since(0, 0, 0)["text"].as_str().unwrap().len(),
        600 * 1024
    );
    // The turn a page keeps in the end takes memory too.
    let mut live = heard(&[says("m-1", "x")]);
    live.finish(
        &over(State::Done, None),
        json!({"text": "x".repeat(1024 * 1024)}),
    );
    assert!(live.size() > 1024 * 1024);
    let mut live = Live::default();
    // Many of them are too much all the same.
    let mut n = 0;
    while !live.over() {
        n += 1;
        assert!(n < 100, "{}", live.size());
        live.apply(&tool_ends(
            &format!("t-{n}"),
            "Read",
            &"x".repeat(1024 * 1024),
        ));
    }
    assert!(live.size() < SIZE + 2 * 1024 * 1024);
}

/// Connect's window hands on 16 MB, and the text and the whole turn can be in the same answer.
#[test]
fn a_page_that_comes_late_gets_all_steps_at_once() {
    let mut live = Live::default();
    let long = "x".repeat(8 * 1024);
    for i in 0..3000 {
        live.apply(&tool_ends(&format!("t-{i}"), "Read", &long));
    }
    assert!(!live.over());
    let news = live.since(0, 0, 0);
    assert!(news.to_string().len() < 4 * 1024 * 1024);
    let steps = news["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 3000);
    assert!(steps.iter().all(|s| s["cut"] == true && s["output"] != ""));
    // One that was there all the time gets as much of the next as ever.
    let after = live.version;
    live.apply(&tool_ends("t-x", "Read", &long));
    let news = live.since(after, live.epoch, 0);
    assert_eq!(news["steps"][0]["output"].as_str().unwrap().len(), 4096);
}

#[test]
fn an_answer_from_the_stored_chat_goes_on() {
    let stored = turns(&json!([
        {"role": "User", "message": "Do it", "historyIndex": 0},
        {"role": "Assistant", "message": "", "historyIndex": 0, "status": "success", "thoughts": [
            {"id": "m-1", "author_name": "Codemie Thoughts", "message": "Two things.",
             "in_progress": false},
            {"id": "t-1", "author_name": "Create Issue", "input_text": "{}", "interrupted": true,
             "in_progress": false, "message": "It waits for you."},
        ]},
    ]));
    let answer = &stored[0].answers[0];
    let mut live = Live::stored(answer);
    let mut page = Page::default();
    assert_eq!(page.look(&live)["state"], "waiting");
    assert_eq!(page.steps.len(), 2);
    live.decide(&|_| true);
    live.apply(&tool_ends("t-1", "Create Issue", "HAR-7"));
    live.apply(&says("m-2", "Done."));
    page.look(&live);
    assert_eq!(
        (&page.steps[1]["output"], page.text().as_str()),
        (&json!("HAR-7"), "Done.")
    );
    // From the start again, for the same page: a step said once more isn't there twice.
    live.restart(answer);
    live.apply(&chunk(thought("m-1", "Codemie Thoughts", "Two ", true)));
    live.apply(&chunk(thought("m-1", "Codemie Thoughts", "things.", false)));
    page.look(&live);
    assert_eq!((page.steps.len(), page.text().as_str()), (2, ""));
    assert_eq!(page.steps[0]["output"], "Two things.");
    // Once it is over nothing changes it, and nothing in it goes on.
    live.decide(&|_| true);
    live.finish(&over(State::Stopped, None), json!({}));
    live.apply(&says("m-3", "late"));
    let news = page.look(&live);
    assert_eq!(
        (&news["state"], page.text().as_str()),
        (&json!("stopped"), "")
    );
    assert_eq!(page.steps[1]["state"], "stopped");
}

#[test]
fn a_finished_answer_never_becomes_a_remark() {
    // Its closing text is just what was heard, and something else follows.
    let mut live = heard(&[says("m-1", "All done."), closing("All done.")]);
    live.apply(&tool("t-1", "Send Mail", "{}"));
    let mut page = Page::default();
    page.look(&live);
    assert_eq!(page.text(), "All done.");
    assert_eq!(page.steps.len(), 1, "{:?}", page.steps);
}

#[test]
fn a_thought_without_an_id_keeps_those_under_it() {
    let mut child = thought("t-1", "Search", "found", false);
    child["input_text"] = json!("tide");
    for id in [json!(null), json!("")] {
        let mut above = thought("x", "Codemie Thoughts", "", true);
        above["id"] = id;
        above["children"] = json!([child]);
        let live = heard(&[chunk(above.clone())]);
        assert!(live.step("t-1").is_some(), "{above}");
        // The stored chat has it the same way.
        let stored = turns(&json!([{"role": "Assistant", "historyIndex": 0, "thoughts": [above]}]));
        assert_eq!(stored[0].answers[0].steps.len(), 1);
    }
}

#[test]
fn what_came_before_nonsense_is_kept() {
    let mut s = Splitter::default();
    let (values, broke) = s.read(b"{\"a\":1}{\"b\":2}<html>");
    assert_eq!(values, [json!({"a": 1}), json!({"b": 2})]);
    assert_eq!(broke.unwrap().code, "server");
    let (values, broke) = Splitter::default().read(b"{\"a\":1}{\"b\" 2}{\"c\":3}");
    assert_eq!(
        (values, broke.unwrap().code),
        (vec![json!({"a": 1})], "server")
    );
}

#[test]
fn a_value_that_isnt_whole_counts_for_the_size() {
    let mut live = Live::default();
    let before = live.size();
    live.holds(VALUE);
    assert_eq!(live.size(), before + VALUE);
    assert!(!live.over());
    live.holds(SIZE + 1);
    assert!(live.over());
    live.holds(0);
    assert!(!live.over());
}
