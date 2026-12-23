use super::super::testing::MARK;
use super::*;

fn asks(index: usize, text: &str) -> Value {
    json!({"role": "User", "message": text, "messageRaw": format!("<p>{text}</p>"), "historyIndex": index,
        "date": "2026-12-20T09:00:00", "fileNames": []})
}

fn answers(index: usize, text: &str) -> Value {
    json!({"role": "Assistant", "message": text, "historyIndex": index, "inProgress": false,
        "status": "success", "assistantId": "a-1", "date": "2026-12-20T09:00:12", "thoughts": []})
}

/// `turns` questions with an answer each.
fn long(turns: usize) -> Vec<Turn> {
    let list = (0..turns).flat_map(|i| [asks(i, &format!("q{i}")), answers(i, &format!("a{i}"))]);
    super::turns(&Value::Array(list.collect()))
}

/// The file `name` as a token of the server.
fn token(kind: &str, name: &str) -> String {
    let count = |t: &str| t.chars().count();
    let text = format!("{}~{kind}6~u-mira{}~{name}", count(kind), count(name));
    base64::engine::general_purpose::STANDARD.encode(text)
}

#[test]
fn an_answer_to_other_words_says_which() {
    let long = "older ".repeat(1000);
    let pair = |text: &str, n: usize| {
        let date = format!("2026-12-20T09:00:0{n}");
        [
            json!({"role": "User", "message": text, "historyIndex": 0, "date": date}),
            json!({"role": "Assistant", "message": "a", "historyIndex": 0}),
        ]
    };
    let all = [pair(&long, 1), pair("newer", 2), pair("newer", 3)].concat();
    let turns = turns(&json!(all));
    let json = turns[0].json(&Names::default());
    let asked: Vec<_> = items(&json["answers"])
        .map(|a| a["asked"].clone())
        .collect();
    assert_eq!(asked, [json!(long), json!(null), json!(null)]);
    assert_eq!(json["user"]["text"], "newer");
    // It counts for what a chat takes.
    assert!(turns[0].size() > long.len());
}

#[test]
fn only_listed_fields_come_through() {
    let file = token("application/pdf", "plan.pdf");
    let step = json!({
       "id": "t-1", "parent_id": null, "author_name": "Search", "author_type": "Tool",
       "input_text": "{\"q\":\"notes\"}", "message": "3 results", "in_progress": false,
       "error": false, "event_type": MARK, "output_format": MARK, "children": [],
       "metadata": {"image_artifacts": [{"data": MARK}], "api_key": MARK, "status": MARK},
       "routing": {"routed_model": MARK},
    });
    let answer = json!({"role": "Assistant", "message": "Here is a draft.", "messageRaw": MARK, "historyIndex": 0,
         "date": "2026-12-20T09:00:12", "responseTime": 11.8, "inputTokens": 812,
         "outputTokens": 96, "cacheReadInputTokens": 7, "moneySpent": 0.004, "moneySpentPending": true,
         "assistantId": "a-1", "status": "success", "inProgress": false, "fileNames": [],
         "requestId": MARK, "routing": {"routed_model": MARK}, "executionId": MARK,
         "operatorMark": {"mark": "wrong", "comments": MARK},
         "userMark": {"mark": "correct", "comments": MARK, "feedback_id": "f-1"},
         "thoughts": [step]});
    let list = json!([
        {"role": "User", "message": "Draft <the> notes", "messageRaw": MARK,
         "historyIndex": 0, "date": "2026-12-20T09:00:00", "fileNames": [file, "../x", 7],
         "requestId": MARK, "a2uiAction": {"x": MARK}, "thoughts": [{"id": MARK}]},
        answer,
        {"role": "System", "message": MARK, "historyIndex": 0},
    ]);
    let turns = turns(&list);
    assert_eq!(turns.len(), 1);
    let json = turns[0].json(&Names::default());
    assert!(!json.to_string().contains(MARK), "{json}");
    assert_eq!(
        json,
        json!({
            "index": 0,
            "user": {
                "text": "Draft <the> notes",
                "files": [{"file": file, "name": "plan.pdf", "type": "application/pdf", "picture": false}],
                "date": "2026-12-20T09:00:00Z",
            },
            "answers": [{
                "text": "Here is a draft.", "files": [], "assistant": "a-1", "state": "done",
                "date": "2026-12-20T09:00:12Z", "seconds": 11.8, "input": 812, "output": 96,
                "cost": 0.004, "costPending": true, "mark": "up", "error": null, "asked": null,
                "steps": [{"id": "t-1", "parent": null, "kind": "tool", "name": "Search",
                    "input": "{\"q\":\"notes\"}", "output": "3 results", "state": "done",
                    "cut": false}],
            }],
        })
    );
    // What is missing is null, never 0.
    let bare = super::turns(&json!([{"role": "Assistant", "message": "x", "historyIndex": 4}]));
    let answer = &bare[0].json(&Names::default())["answers"][0];
    for field in [
        "seconds",
        "input",
        "output",
        "cost",
        "date",
        "assistant",
        "mark",
    ] {
        assert_eq!(answer[field], Value::Null, "{field}");
    }
    assert_eq!((bare[0].index, answer["state"].as_str()), (4, Some("done")));
    // A chat's own fields too.
    let chat = Chat::of(
        "c-1",
        &json!({
            "id": MARK, "conversation_name": "Release notes", "folder": "Plans", "pinned": true,
            "project": "harbor", "user_name": MARK, "llm_model": "m-1", "attributes": MARK,
            "assistant_ids": ["a-2", "a-1", "../x"], "initial_assistant_id": "a-1",
            "assistant_data": [{"assistant_id": "a-1", "assistant_name": "Release Writer",
                "context": MARK, "conversation_starters": ["Draft"], "hide_tool_outputs": true}],
            "history": list,
        }),
    )
    .unwrap();
    let ids: Vec<_> = chat.assistants.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["a-2", "a-1"]);
    assert_eq!(
        (chat.called("a-1"), chat.called("a-2")),
        ("Release Writer".into(), "a-2".into())
    );
    assert!(Chat::of("c-1", &json!({"is_workflow_conversation": true})).is_none());
    assert!(Chat::of("c-1", &json!([])).is_none());
}

#[test]
fn the_users_words_are_those_the_model_got() {
    // Beside them the server keeps HTML: of its own window's editor, or made from the words.
    for (words, raw) in [
        ("one\n\na < b", "<p>one</p><p><br></p><p>a &lt; b</p>"),
        ("a < b & 'c'", "a &lt; b &amp; &#x27;c&#x27;"),
        ("a &lt; b", "<p>a &amp;lt; b</p>"),
        ("sent", "typed"),
        ("sent", ""),
    ] {
        let one = json!([{"role": "User", "message": words, "messageRaw": raw, "historyIndex": 0}]);
        assert_eq!(&*turns(&one).remove(0).user.text, words);
    }
}

#[test]
fn a_second_answer_is_a_variant_of_its_turn() {
    let turns = turns(&json!([
        asks(0, "one"),
        answers(0, "first"),
        asks(1, "two"),
        answers(1, "other"),
        asks(0, "one, better"),
        answers(0, "second"),
    ]));
    assert_eq!(turns.len(), 2);
    let texts: Vec<_> = turns[0].answers.iter().map(|a| a.text.as_str()).collect();
    assert_eq!(texts, ["first", "second"]);
    assert_eq!(&*turns[0].user.text, "one, better");
    // Each keeps the question it answers.
    assert_eq!(
        (&*turns[0].answers[0].asked, &*turns[0].answers[1].asked),
        ("one", "one, better")
    );
    // The model hears the last ones only, and nothing that is blank.
    let line = |role: &str, text: &str| json!({"role": role, "message": text});
    let all = [
        line("User", "one, better"),
        line("Assistant", "second"),
        line("User", "two"),
        line("Assistant", "other"),
    ];
    assert_eq!(earlier(&turns, None), all);
    assert_eq!(earlier(&turns, Some(1)), all[..2]);
    assert_eq!(earlier(&turns, Some(0)), [] as [Value; 0]);
    let blank = super::turns(&json!([asks(0, "one"), answers(0, " ")]));
    assert_eq!(earlier(&blank, None), [line("User", "one")]);
}

#[test]
fn child_steps_are_flat_with_a_parent() {
    let step = |id: &str, name: &str, kind: &str, children: Value| {
        json!({"id": id, "author_name": name, "author_type": kind, "message": format!("{id}!"),
            "in_progress": false, "children": children})
    };
    let mut one = answers(0, "Done.");
    one["thoughts"] = json!([
        step("m-1", "Codemie Thoughts", "Tool", json!([])),
        step(
            "h-1",
            "Archivist",
            "Agent",
            json!([
                step("m-2", "Codemie Thoughts", "Tool", json!([])),
                step(
                    "t-1",
                    "Search",
                    "Tool",
                    json!([step("t-2", "Read", "Tool", json!([]))])
                ),
            ])
        ),
        step("m-3", "Codemie Thoughts", "Tool", json!([])),
    ]);
    let answer = &turns(&json!([asks(0, "x"), one]))[0].answers[0];
    let steps: Vec<_> = answer
        .steps
        .iter()
        .map(|s| (s.id.as_str(), s.parent.as_deref(), s.is_text))
        .collect();
    // The last words are the answer itself; a helper's words and an earlier remark aren't.
    let flat = [
        ("m-1", None, true),
        ("h-1", None, false),
        ("m-2", Some("h-1"), true),
        ("t-1", Some("h-1"), false),
        ("t-2", Some("t-1"), false),
    ];
    assert_eq!(steps, flat);
    assert!(answer.steps[1].is_helper);
    assert_eq!(answer.text, "Done.");
    // An answer that was stopped has no text of its own: there the last words are it.
    let mut one = answers(0, "");
    one["status"] = json!("interrupted");
    one["thoughts"] = json!([step("m-1", "Codemie Thoughts", "Tool", json!([]))]);
    let answer = &turns(&json!([asks(0, "x"), one]))[0].answers[0];
    assert_eq!((answer.text.as_str(), answer.steps.len()), ("m-1!", 0));
    assert_eq!(answer.state, State::Stopped);
}

#[test]
fn a_step_is_done_only_when_that_is_said() {
    let state = |more: Value| {
        let mut step = json!({"id": "t-1", "author_name": "Search", "message": "words"});
        step.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let mut one = answers(0, "x");
        one["thoughts"] = json!([step]);
        let answer = turns(&json!([asks(0, "x"), one]))
            .remove(0)
            .answers
            .remove(0);
        (
            answer.state.word(),
            answer.steps[0].state.word(),
            answer.steps[0].output.clone(),
        )
    };
    let words = || "words".to_string();
    assert_eq!(
        state(json!({"in_progress": false})),
        ("done", "done", words())
    );
    assert_eq!(
        state(json!({"in_progress": false, "error": true})),
        ("done", "error", words())
    );
    // It ran when the answer ended, or nobody says what became of it.
    assert_eq!(
        state(json!({"in_progress": true})),
        ("done", "stopped", words())
    );
    assert_eq!(state(json!({})), ("done", "stopped", words()));
    let waits = json!({"in_progress": false, "interrupted": true});
    assert_eq!(state(waits), ("waiting", "waiting", String::new()));
    let denied = json!({"in_progress": false, "aborted": true, "message": "Tool call was denied by the user."});
    assert_eq!(state(denied), ("done", "denied", String::new()));
    let cancelled =
        json!({"in_progress": false, "aborted": true, "message": "Tool call was cancelled."});
    assert_eq!(state(cancelled), ("done", "stopped", String::new()));
}

#[test]
fn only_the_last_answer_can_wait_or_run() {
    let waiting = json!([{"id": "t-1", "author_name": "Send Mail", "interrupted": true, "in_progress": false}]);
    let mut old = answers(0, "");
    old["thoughts"] = waiting.clone();
    let mut new = answers(1, "");
    new["inProgress"] = json!(true);
    let turns = turns(&json!([asks(0, "x"), old.clone(), asks(1, "y"), new]));
    assert_eq!(turns[0].answers[0].state, State::Done);
    assert_eq!(turns[0].answers[0].steps[0].state, State::Stopped);
    assert_eq!(turns[0].answers[0].waiting().count(), 0);
    assert_eq!(turns[1].answers[0].state, State::Running);
    // An older one whose end the server never noted: it was restarted, say.
    let mut lost = answers(0, "so far");
    lost["inProgress"] = json!(true);
    lost["thoughts"] = json!([{"id": "t-1", "author_name": "Search", "in_progress": true}]);
    let chat = json!({"history": [asks(0, "x"), lost, asks(1, "y"), answers(1, "b")]});
    let chat = Chat::of("c-1", &chat).unwrap();
    let first = &chat.turns[0].answers[0];
    let states = (first.state, first.steps[0].state);
    assert_eq!(states, (State::Stopped, State::Stopped));
    assert!(!chat.is_running());
    // Written last, whatever its number.
    let turns = super::turns(&json!([
        asks(0, "x"),
        answers(0, "a"),
        asks(1, "y"),
        answers(1, "b"),
        asks(0, "x"),
        old
    ]));
    assert_eq!(turns[0].answers[1].state, State::Waiting);
    let chat = Chat::of("c-1", &json!({"history": []})).unwrap();
    assert!(chat.last().is_none());
    let chat = Chat { turns, ..chat };
    let (turn, answer) = chat.last().unwrap();
    assert_eq!((turn.index, answer.at), (0, Some(5)));
    assert_eq!(answer.waiting().count(), 1);
}

#[test]
fn long_output_is_cut_and_marked() {
    let step = |input: &str, output: &str| {
        let t = json!({"id": "t-1", "author_name": "Read", "input_text": input, "message": output, "in_progress": false});
        Step::of(&t, None).unwrap()
    };
    let long = format!("a{}", "🙂".repeat(300 * 1024));
    let one = step("{}", &long).json(SHOWN);
    assert_eq!(one["cut"], true);
    let shown = one["output"].as_str().unwrap();
    assert!((4093..=4096).contains(&shown.len()), "{}", shown.len());
    assert!(long.starts_with(shown));
    assert_eq!(step(&long, "x").json(SHOWN)["cut"], true);
    assert_eq!(step("{}", &"x".repeat(4096)).json(SHOWN)["cut"], false);
    // 512 KB are kept.
    let kept = step(&long, &long);
    let input = kept.input.as_deref().unwrap();
    assert!((WHOLE - 3..=WHOLE).contains(&input.len()));
    assert!((WHOLE - 3..=WHOLE).contains(&kept.output.len()));
    assert_eq!(kept.over, (true, true));
    // What isn't text is shown as it was sent.
    let t = json!({"id": "t-1", "author_name": "Read", "input_text": {"a": 1}});
    assert_eq!(
        Step::of(&t, None).unwrap().json(SHOWN)["input"],
        "{\"a\":1}"
    );
}

#[test]
fn the_last_thirty_turns_come_first() {
    let turns = long(75);
    let at = |before| {
        let (part, earlier) = window(&turns, before);
        (part[0].index, part.len(), earlier)
    };
    assert_eq!(at(None), (45, 30, Some(45)));
    assert_eq!(at(Some(45)), (15, 30, Some(15)));
    assert_eq!(at(Some(15)), (0, 15, None));
    assert_eq!(at(Some(9999)), (45, 30, Some(45)));
    assert_eq!(window(&turns, Some(0)), (&[] as &[Turn], None));
    assert_eq!(window(&long(30), None).1, None);
    assert_eq!(window(&[], None), (&[] as &[Turn], None));
}

#[test]
fn a_page_gets_so_many_turns_at_once_and_always_one() {
    let shown = |turns: &[Turn]| {
        let all: Vec<_> = turns.iter().map(Cow::Borrowed).collect();
        fit(&all, &Names::of(turns))
    };
    let long = |many: usize| "é".repeat(many * 512 * 1024);
    let turns = |sizes: &[usize]| {
        let pair = |(i, size): (usize, &usize)| [asks(i, "q"), answers(i, &long(*size))];
        super::turns(&sizes.iter().enumerate().flat_map(pair).collect())
    };
    for (sizes, wanted) in [
        (&[3, 3, 3, 3][..], &[2, 3][..]),
        (&[1, 1, 7], &[2]),
        (&[1, 9], &[0, 1]),
        (&[1, 1, 1], &[0, 1, 2]),
        (&[], &[]),
    ] {
        let got = shown(&turns(sizes));
        let got: Vec<_> = got.iter().map(|turn| turn["index"].clone()).collect();
        assert_eq!(json!(got), json!(wanted), "{sizes:?}");
    }
    // One that stays too long is there all the same.
    let mut busy = answers(1, "a");
    let said = "x".repeat(128);
    let step = |i| {
        json!({"id": format!("t-{i}"), "author_name": "Read", "input_text": said, "message": said,
            "in_progress": false})
    };
    busy["thoughts"] = (0..30_000).map(step).collect();
    let all = super::turns(&json!([asks(0, "q"), answers(0, "a"), asks(1, "r"), busy]));
    let got = shown(&all);
    assert_eq!((got.len(), &got[0]["index"]), (1, &json!(1)));
    // One with too long texts says that they aren't all.
    let all = super::turns(&json!([asks(0, &long(9)), answers(0, &long(9))]));
    let turn = &shown(&all)[0];
    let texts = [&turn["user"]["text"], &turn["answers"][0]["text"]].map(|t| t.as_str().unwrap());
    for text in texts {
        assert!(text.ends_with("Read it in CodeMie."));
        assert!(text.len() < 2 * 1024 * 1024);
    }
    // Such a question can't be sent again as if that were all of it.
    assert!(texts[0].len() > MESSAGE);
}

#[test]
fn the_flat_position_for_a_rating_counts_variants() {
    let chat = json!({"history": [
        asks(0, "one"), answers(0, "first"),
        asks(1, "two"), answers(1, "other"),
        asks(0, "one"), answers(0, "second"),
        asks(2, "three"), answers(2, "last"),
    ]});
    let chat = Chat::of("c-1", &chat).unwrap();
    let at = |turn, answer| {
        chat.answer(turn, answer)
            .map(|a| (a.at.unwrap(), a.text.as_str()))
    };
    assert_eq!(at(0, 0), Some((1, "first")));
    assert_eq!(at(0, 1), Some((5, "second")));
    assert_eq!(at(1, 0), Some((3, "other")));
    assert_eq!(at(2, 0), Some((7, "last")));
    assert_eq!((at(0, 2), at(3, 0)), (None, None));
}

#[test]
fn a_file_is_named_by_its_token() {
    let named = |kind: &str, name: &str| {
        let f = file(&token(kind, name));
        (
            f["name"].as_str().unwrap().to_string(),
            f["picture"] == json!(true),
        )
    };
    assert_eq!(named("image/png", "chart.png"), ("chart.png".into(), true));
    assert_eq!(
        named("image/svg+xml", "chart.svg"),
        ("chart.svg".into(), false)
    );
    assert_eq!(named("text/plain", "Grüße 🙂.txt").0, "Grüße 🙂.txt");
    assert_eq!(
        named("text/plain", "0b9e6f0a-5c0e-4a53-9d53-1f0c2f0f7a11_a_b.txt").0,
        "a_b.txt"
    );
    assert_eq!(named("text/plain", "../../etc/x").0, "x");
    for odd in ["not base64!", "MTV+", "OTk5OTk5OTk5OTk5OTk5OTk5OTk5fg=="] {
        assert_eq!(file(odd)["name"], "File", "{odd}");
    }
}

#[test]
fn an_answer_names_a_file_as_the_user_does() {
    let (id, other) = (
        "0b9e6f0a-5c0e-4a53-9d53-1f0c2f0f7a11",
        "5a1d2c3b-0f0e-4d4c-8b8a-7f6e5d4c3b2a",
    );
    let long = format!("{id}_a_b.txt");
    let mut first = asks(0, "Read them");
    first["fileNames"] = json!([token("text/plain", &long), token("text/plain", "c_d.txt")]);
    // Told by the server, and by the model in a later turn too.
    let says =
        format!("🙂{long}, `{long}` and c_d.txt; {other}_a_b.txt, {id}_x.txt, {id}, _{long}_");
    let plain =
        format!("🙂a_b.txt, `a_b.txt` and c_d.txt; {other}_a_b.txt, {id}_x.txt, {id}, _a_b.txt_");
    let mut second = answers(1, &says);
    second["thoughts"] = json!([{"id": "t-1", "author_name": "Read", "author_type": "Tool",
        "input_text": long, "message": long, "in_progress": false, "children": []}]);
    let turns = super::turns(&json!([first, answers(0, "Done"), asks(1, &long), second]));
    let names = Names::of(&turns);
    let json = turns[1].json(&names);
    let answer = &json["answers"][0];
    assert_eq!(answer["text"], json!(plain));
    // What a tool got and gave, and the user's own words, are shown as they are.
    let step = &answer["steps"][0];
    assert_eq!(
        (&step["input"], &step["output"]),
        (&json!(long), &json!(long))
    );
    assert_eq!(json["user"]["text"], json!(long));
    assert_eq!(turns[0].json(&names)["user"]["files"][0]["name"], "a_b.txt");
    // The model hears its own words again.
    assert_eq!(earlier(&turns, None)[3]["message"], json!(says));
}

#[test]
fn strange_lists_are_read_all_the_same() {
    for odd in [
        json!(null),
        json!({}),
        json!("x"),
        json!([1, "x", null, {}, {"role": 7}]),
    ] {
        assert_eq!(turns(&odd), []);
    }
    // Without numbers a question begins a turn.
    let turns = turns(&json!([
        {"role": "User", "message": "a"}, {"role": "Assistant", "message": "b"},
        {"role": "User", "message": "c"}, {"role": "Assistant", "message": "d", "historyIndex": -1},
    ]));
    let indexes: Vec<_> = turns.iter().map(|t| (t.index, t.answers.len())).collect();
    assert_eq!(indexes, [(0, 1), (1, 1)]);
}

#[test]
fn words_are_sent_as_the_web_editor_has_them() {
    for (words, html) in [
        ("hello", "<p>hello</p>"),
        ("one\n\ntwo\r\n", "<p>one</p><p><br></p><p>two</p>"),
        (
            "a < b && \"c\" > 'd'",
            "<p>a &lt; b &amp;&amp; \"c\" &gt; 'd'</p>",
        ),
        ("<div>&lt;", "<p>&lt;div&gt;&amp;lt;</p>"),
    ] {
        assert_eq!(super::html(words), html);
    }
}
