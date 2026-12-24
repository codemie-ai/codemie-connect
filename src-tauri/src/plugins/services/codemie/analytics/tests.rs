//! Reports: which exist, what is asked for them, and how long and for whom they are kept.
use super::super::testing::{account, call, refused, signed_in, Answer, Seen, Server, MARK};
use super::*;
use crate::plugins::services::testing::Env;
use std::sync::atomic::{AtomicUsize, Ordering};

mod long;
mod people;

const WEEK: &str = "last_7_days";
/// Where the server answers `ai.overview`.
const OVERVIEW: &str = "/v1/analytics/cli-analytics/overview";

/// A server whose every report says how many it gave before.
async fn counting() -> Server {
    let n = AtomicUsize::new(0);
    Server::codemie_with(move |_| {
        Answer::json(json!({"data": {"n": n.fetch_add(1, Ordering::SeqCst)}, "metadata": {}}))
    })
    .await
}

fn week() -> Value {
    json!({"period": WEEK})
}

/// The arguments of one report of the last week, with `more`.
fn of(report: &str, more: Value) -> Value {
    let mut args = json!({"report": report, "filters": week()});
    for (key, v) in more.as_object().unwrap() {
        args[key] = v.clone();
    }
    args
}

/// Asks beside the test, and says which report (by its number) came, or why none did.
fn ask(env: &Env, args: Value) -> tokio::task::JoinHandle<Result<Value, &'static str>> {
    let s = env.services.clone();
    tokio::spawn(async move {
        match get(&s, serde_json::from_value(args).unwrap()).await {
            Ok(v) => Ok(v["data"]["n"].clone()),
            Err(f) => Err(f.code),
        }
    })
}

/// Lets `seconds` go by for everything that waits.
async fn later(seconds: u64) {
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(seconds)).await;
    tokio::time::resume();
    // Those whose time is over get to say so.
    tokio::time::sleep(Duration::from_millis(50)).await;
}

/// The last request, without the period.
fn asked(server: &Server) -> (String, Vec<(String, String)>) {
    let last: Seen = server.seen().pop().unwrap();
    let mut query = last.query();
    query.retain(|(k, _)| k != "time_period");
    let path = last
        .path()
        .strip_prefix("/v1/analytics/")
        .unwrap()
        .to_string();
    (path, query)
}

#[tokio::test]
async fn reports_are_a_fixed_table() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let hundred: &[(&str, &str)] = &[("page", "2"), ("per_page", "100")];
    let thousand: &[(&str, &str)] = &[("page", "2"), ("per_page", "1000")];
    let paged = json!({"page": 2});
    let none = json!({});
    for (report, more, path, query) in [
        ("summary", &none, "summaries", &[][..]),
        ("cli.summary", &none, "cli-summary", &[]),
        ("spend.projects", &paged, "projects-activity", thousand),
        ("spend.people", &paged, "users-activity", thousand),
        ("spend.models", &paged, "llms-expenses", thousand),
        ("assistants.top", &paged, "top-agents-usage", hundred),
        ("mcp", &paged, "mcp-servers", hundred),
        ("savings.routing", &none, "routing/summary", &[]),
        ("savings.tokens", &none, "headroom/summary", &[]),
        ("cli.agents", &paged, "cli-agents", hundred),
        ("cli.depth", &paged, "cli-insights-session-depth", hundred),
        ("cli.tools", &paged, "cli-tools", hundred),
        (
            "cli.weekdays",
            &paged,
            "cli-insights-weekday-pattern",
            hundred,
        ),
        ("cli.hours", &paged, "cli-insights-hourly-usage", hundred),
        ("ai.overview", &none, "cli-analytics/overview", &[]),
        (
            "ai.people",
            &paged,
            "cli-analytics/users",
            &[
                ("include_daily_activity", "false"),
                ("page", "2"),
                ("per_page", "100"),
            ],
        ),
        (
            "ai.projects",
            &json!({"search": " har&bor "}),
            "cli-analytics/projects",
            &[
                ("include_repositories", "false"),
                ("include_branches", "false"),
                ("page", "0"),
                ("per_page", "100"),
                ("search", "har&bor"),
            ],
        ),
        ("ai.tools", &none, "cli-analytics/tools", &[]),
        (
            "ai.activity",
            &json!({"zone": "Europe/Riga"}),
            "cli-analytics/activity",
            &[("tz", "Europe/Riga")],
        ),
        ("ai.efficiency", &none, "cli-analytics/efficiency", &[]),
        (
            "ai.repositories",
            &json!({"search": "api", "project": "harbor"}),
            "cli-analytics/repositories",
            &[
                ("projects", "harbor"),
                ("include_branches", "false"),
                ("unattributed_last", "true"),
                ("page", "0"),
                ("per_page", "100"),
                ("search", "api"),
            ],
        ),
        (
            "ai.branches",
            &json!({"repository": "harbor/api", "page": 1}),
            "cli-analytics/branches",
            &[
                ("page", "1"),
                ("per_page", "100"),
                ("repository", "harbor/api"),
            ],
        ),
        (
            "ai.sessions",
            &json!({"project": "harbor", "repository": "harbor/api", "branch": "main", "search": "retry",
                    "framework": "Pure chat", "sort": "context"}),
            "cli-analytics/sessions",
            &[
                ("projects", "harbor"),
                ("page", "0"),
                ("per_page", "100"),
                ("search", "retry"),
                ("repositories", "harbor/api"),
                ("branch", "main"),
                ("framework", "Pure chat"),
                ("sort_by", "ctx_per_call"),
            ],
        ),
        (
            "ai.session",
            &json!({"session": "5e2f-aa"}),
            "cli-analytics/sessions/5e2f-aa",
            &[],
        ),
    ] {
        call(&env, "analytics.get", of(report, more.clone()))
            .await
            .unwrap();
        let mut want: Vec<_> = query
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let (at, mut got) = asked(&server);
        want.sort();
        got.sort();
        assert_eq!((at.as_str(), got), (path, want), "{report}");
        let period = server.seen().pop().unwrap().asked("time_period");
        let timed = report != "ai.session";
        assert_eq!(period.as_deref(), timed.then_some(WEEK), "{report}");
    }
    for (by, path) in [
        ("country", "country"),
        ("city", "city"),
        ("job-title", "job-title"),
        ("primary-skill", "primary-skill"),
    ] {
        call(&env, "analytics.get", of("cli.people", json!({"by": by})))
            .await
            .unwrap();
        let (at, query) = asked(&server);
        assert_eq!(at, format!("cli-insights-by-enriched-user-{path}"));
        // It can't be turned to a next page, so this one has all.
        assert!(query.contains(&("per_page".into(), "1000".into())));
    }
    for (report, path) in [
        ("budgets", "budget_usage"),
        ("ai.frameworks", "cli-analytics/frameworks"),
    ] {
        call(&env, "analytics.get", json!({"report": report}))
            .await
            .unwrap();
        assert_eq!(asked(&server), (path.to_string(), vec![]));
        assert_eq!(server.seen().pop().unwrap().asked("time_period"), None);
        assert_eq!(
            refused(&env, "analytics.get", of(report, none.clone())).await,
            "bad"
        );
    }
    // The server knows one week only, whatever is chosen.
    let args =
        json!({"report": "spend.week", "filters": {"period": "last_year", "projects": ["harbor"]}});
    call(&env, "analytics.get", args).await.unwrap();
    assert_eq!(server.seen().pop().unwrap().asked("time_period"), None);
    let projects = vec![("projects".to_string(), "harbor".to_string())];
    assert_eq!(
        asked(&server),
        ("engagement/weekly-histogram".to_string(), projects)
    );

    let before = server.seen().len();
    for args in [
        json!({}),
        json!({"report": "summary"}),
        json!({"report": "summary", "filters": []}),
        of("budget_usage", json!({})),
        of("../user", json!({})),
        of("ai", json!({})),
        of("cli.people", json!({})),
        of("cli.people", json!({"by": "salary"})),
        of("cli.people", json!({"by": "job_title"})),
        of("summary", json!({"by": "city"})),
        of("summary", json!({"page": 1})),
        of("summary", json!({"project": null})),
        of("spend.people", json!({"search": "a"})),
        of("spend.people", json!({"page": -1})),
        of("spend.people", json!({"per_page": 5000})),
        of("ai.overview", json!({"zone": "UTC"})),
        of("ai.overview", json!({"page": 1})),
        of("ai.tools", json!({"page": 0})),
        of("ai.activity", json!({"page": 1})),
        of("ai.efficiency", json!({"page": 1})),
        of("cli.people", json!({"by": "city", "page": 1})),
        of("ai.sessions", json!({"sort": "cost_usd"})),
        of("ai.sessions", json!({"search": "a".repeat(301)})),
        of("ai.sessions", json!({"session": "5e2f"})),
        of("ai.session", json!({})),
        of("ai.session", json!({"session": "a/b"})),
        of("ai.branches", json!({})),
        // The server can't list these.
        of("ai.branches", json!({"repository": null})),
    ] {
        let words = args.to_string();
        assert_eq!(refused(&env, "analytics.get", args).await, "bad", "{words}");
    }
    assert_eq!(server.seen().len(), before);
}

#[tokio::test]
async fn filters_are_checked_and_sent_one_way() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let get = |filters: Value| {
        call(
            &env,
            "analytics.get",
            json!({"report": "summary", "filters": filters}),
        )
    };
    get(json!({"projects": ["quay", "harbor", "quay"], "people": ["u-2", "mira.holt@example.com"], "from": "2026-01-31", "to": "2026-02-01"}))
        .await
        .unwrap();
    let pair = |k: &str, v: &str| (k.to_string(), v.to_string());
    assert_eq!(
        asked(&server).1,
        [
            pair("start_date", "2026-01-31T00:00:00Z"),
            pair("end_date", "2026-02-01T23:59:59Z"),
            pair("users", "mira.holt@example.com,u-2"),
            pair("projects", "harbor,quay"),
        ]
    );
    get(json!({"projects": [], "people": null, "period": null}))
        .await
        .unwrap();
    assert_eq!(asked(&server).1, []);
    let before = server.seen().len();
    for filters in [
        json!({"period": "last_hour"}),
        json!({"period": ""}),
        json!({"period": WEEK, "from": "2026-01-01"}),
        json!({"period": WEEK, "to": "2026-01-01"}),
        json!({"from": "2026-02-01", "to": "2026-01-31"}),
        json!({"from": "2026-02-30"}),
        json!({"from": "2026-1-1"}),
        json!({"from": "2026-01-01T00:00:00Z"}),
        json!({"projects": ["harbor,quay"]}),
        json!({"projects": [" "]}),
        json!({"projects": "harbor"}),
        json!({"people": ["u-1,u-2"]}),
        json!({"users": ["u-1"]}),
    ] {
        let words = filters.to_string();
        let args = json!({"report": "summary", "filters": filters});
        assert_eq!(refused(&env, "analytics.get", args).await, "bad", "{words}");
    }
    let many: Vec<String> = (0..201).map(|i| format!("p{i}")).collect();
    let args = json!({"report": "summary", "filters": {"projects": many}});
    assert_eq!(refused(&env, "analytics.get", args).await, "limit");
    assert_eq!(server.seen().len(), before);
}

#[tokio::test]
async fn null_is_not_attributed_and_missing_is_all() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let project = "is_project_unattributed";
    for (report, more, sent) in [
        ("ai.sessions", json!({}), vec![]),
        (
            "ai.sessions",
            json!({"project": null}),
            vec![(project, "true")],
        ),
        (
            "ai.sessions",
            json!({"repository": null}),
            vec![("is_unattributed", "true")],
        ),
        (
            "ai.sessions",
            json!({"repository": "harbor/api", "branch": null}),
            vec![
                ("repositories", "harbor/api"),
                ("is_branch_unattributed", "true"),
            ],
        ),
        (
            "ai.repositories",
            json!({"project": null}),
            vec![(project, "true")],
        ),
        (
            "ai.branches",
            json!({"repository": "harbor/api", "project": null}),
            vec![("repository", "harbor/api"), (project, "true")],
        ),
    ] {
        // Whoever looks at one project, or at none, isn't held to the chosen ones.
        for chosen in [json!([]), json!(["quay"])] {
            let mut args = of(report, more.clone());
            args["filters"]["projects"] = chosen.clone();
            call(&env, "analytics.get", args).await.unwrap();
            let (_, mut got) = asked(&server);
            got.retain(|(k, _)| {
                k.starts_with("is_")
                    || matches!(
                        k.as_str(),
                        "projects" | "repositories" | "repository" | "branch"
                    )
            });
            let mut want: Vec<_> = sent
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            if more.get("project").is_none() && chosen != json!([]) {
                want.push(("projects".into(), "quay".into()));
            }
            want.sort();
            got.sort();
            assert_eq!(got, want, "{report} {more}");
        }
    }
    for more in [
        // No branch of which repository?
        json!({"branch": null}),
        json!({"branch": null, "repository": null}),
        json!({"repository": "a,b"}),
        json!({"repository": ""}),
        json!({"project": " "}),
        json!({"branch": 1}),
    ] {
        assert_eq!(
            refused(&env, "analytics.get", of("ai.sessions", more)).await,
            "bad"
        );
    }
}

#[tokio::test]
async fn a_future_end_is_left_out() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let day = |ahead: i64| {
        let day = chrono::Utc::now().date_naive() + chrono::Duration::days(ahead);
        day.format("%Y-%m-%d").to_string()
    };
    for (ahead, sent) in [(-1, true), (0, false), (1, false), (400, false)] {
        let args = json!({"report": "summary", "filters": {"from": "2026-01-01", "to": day(ahead)}, "refresh": true});
        call(&env, "analytics.get", args).await.unwrap();
        let end = server.seen().pop().unwrap().asked("end_date");
        assert_eq!(
            end,
            sent.then(|| format!("{}T23:59:59Z", day(ahead))),
            "{ahead}"
        );
    }
}

#[tokio::test]
async fn a_report_is_passed_on_as_it_came() {
    let data = json!({"rows": [{"project_name": null, "total_cost": null, "more": [1, "ü"]}], "totals": null});
    let answer = json!({"data": data, "metadata": {"spend": null}, "pagination": {"page": 0, "has_more": false}, "fixed_timeframe": MARK});
    let server = Server::codemie_with(move |r| match r.path() {
        "/v1/analytics/projects-activity" => Answer::json(answer.clone()),
        "/v1/analytics/cli-analytics/frameworks" => Answer::json(json!({"data": ["Pure chat"]})),
        "/v1/analytics/mcp-servers" => Answer::raw(
            200,
            format!("{{\"data\": \"{}\"}}", "a".repeat(4 * 1024 * 1024)),
        ),
        "/v1/analytics/summaries" => Answer::json(json!({"data": null, "metadata": {}})),
        _ => Answer::json(json!(["no report"])),
    })
    .await;
    let env = signed_in(&server, "mira");
    assert_eq!(
        call(&env, "analytics.get", of("spend.projects", json!({})))
            .await
            .unwrap(),
        json!({"data": data, "meta": {"spend": null}, "page": {"page": 0, "has_more": false}})
    );
    assert_eq!(
        call(
            &env,
            "analytics.get",
            json!({"report": "ai.frameworks", "filters": {}})
        )
        .await
        .unwrap(),
        json!({"data": ["Pure chat"], "meta": null, "page": null})
    );
    assert_eq!(
        refused(&env, "analytics.get", of("mcp", json!({}))).await,
        "limit"
    );
    assert_eq!(
        refused(&env, "analytics.get", of("summary", json!({}))).await,
        "server"
    );
    assert_eq!(
        refused(&env, "analytics.get", of("cli.summary", json!({}))).await,
        "server"
    );
}

#[tokio::test]
async fn equal_reports_share_one_request() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let path = "/v1/analytics/summaries";
    let go = server.hold(path);
    let asks = |projects: [&str; 2], refresh: bool| {
        ask(
            &env,
            json!({"report": "summary", "filters": {"projects": projects}, "refresh": refresh}),
        )
    };
    let first = asks(["harbor", "quay"], false);
    server.hears(path, 0).await;
    let others = [
        asks(["quay", "harbor"], false),
        asks(["harbor", "quay"], true),
    ];
    tokio::time::sleep(Duration::from_millis(50)).await;
    // The first one goes away: its page was closed.
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    go.notify_one();
    for other in others {
        assert_eq!(other.await.unwrap(), Ok(json!(0)));
    }
    assert_eq!(server.heard(path), 1);
    // Nobody waits at all: it is still there for the next one.
    let gone = ask(&env, of("cli.summary", json!({})));
    server.hears("/v1/analytics/cli-summary", 0).await;
    gone.abort();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        ask(&env, of("cli.summary", json!({}))).await.unwrap(),
        Ok(json!(1))
    );
}

#[tokio::test]
async fn a_report_is_kept_five_minutes_per_account_and_filters() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let one = || of("spend.projects", json!({}));
    assert_eq!(ask(&env, one()).await.unwrap(), Ok(json!(0)));
    later(299).await;
    assert_eq!(ask(&env, one()).await.unwrap(), Ok(json!(0)));
    // Another page, other filters and another report are others.
    assert_eq!(
        ask(&env, of("spend.projects", json!({"page": 1})))
            .await
            .unwrap(),
        Ok(json!(1))
    );
    let other = json!({"report": "spend.projects", "filters": {"period": "last_30_days"}});
    assert_eq!(ask(&env, other).await.unwrap(), Ok(json!(2)));
    assert_eq!(
        ask(&env, of("spend.people", json!({}))).await.unwrap(),
        Ok(json!(3))
    );
    later(2).await;
    assert_eq!(ask(&env, one()).await.unwrap(), Ok(json!(4)));
    // Asked anew, and that one is kept.
    assert_eq!(
        ask(&env, of("spend.projects", json!({"refresh": true})))
            .await
            .unwrap(),
        Ok(json!(5))
    );
    assert_eq!(ask(&env, one()).await.unwrap(), Ok(json!(5)));
    // Another account sees none of it, and neither does the same one after a sign-out.
    env.services.codemie.save(account(&server, "noor")).unwrap();
    assert_eq!(ask(&env, one()).await.unwrap(), Ok(json!(6)));
    env.services.codemie.sign_out().unwrap();
    assert_eq!(ask(&env, one()).await.unwrap(), Err("signed_out"));
    env.services.codemie.save(account(&server, "mira")).unwrap();
    assert_eq!(ask(&env, one()).await.unwrap(), Ok(json!(7)));
}

#[tokio::test]
async fn a_failed_report_is_not_kept() {
    let n = AtomicUsize::new(0);
    let server = Server::codemie_with(move |_| match n.fetch_add(1, Ordering::SeqCst) {
        1 => Answer::error(503, "Analytics storage is not available"),
        n => Answer::json(json!({"data": {"n": n}})),
    })
    .await;
    let env = signed_in(&server, "mira");
    let one = |refresh: bool| ask(&env, of("summary", json!({"refresh": refresh})));
    assert_eq!(one(false).await.unwrap(), Ok(json!(0)));
    assert_eq!(one(true).await.unwrap(), Err("server"));
    // What was there before is.
    assert_eq!(one(false).await.unwrap(), Ok(json!(0)));
    assert_eq!(one(true).await.unwrap(), Ok(json!(2)));
}

#[tokio::test]
async fn the_kept_reports_stay_bounded() {
    let mut kept = Reports::default();
    let body = |n: usize| Body::from(vec![b' '; n]);
    for i in 0..70 {
        kept.keep(format!("{i}"), body(10));
    }
    assert_eq!(kept.kept.len(), 60);
    assert!(kept.find("9").is_none() && kept.find("10").is_some());
    // The same one again takes the place of the old one.
    kept.keep("10".into(), body(20));
    assert_eq!(kept.kept.len(), 60);
    assert_eq!(kept.find("10").unwrap().len(), 20);
    let mb = 1024 * 1024;
    for i in 100..120 {
        kept.keep(format!("{i}"), body(4 * mb));
        let size: usize = kept.kept.iter().map(|k| k.key.len() + k.body.len()).sum();
        assert!(size <= 32 * mb, "{size}");
    }
    assert_eq!(kept.kept.len(), 7);
    assert!(kept.find("119").is_some() && kept.find("112").is_none());
    // One that would fill the place alone isn't worth all others.
    kept.keep("big".into(), body(33 * mb));
    assert!(kept.find("big").is_none() && kept.find("119").is_some());
    // Those whose time is over go with the next one.
    later(301).await;
    kept.keep("new".into(), body(1));
    assert_eq!(kept.kept.len(), 1);
}

/// How many answers are in memory, and whether something waits to drop them.
fn kept(env: &Env) -> (usize, bool) {
    let held = env.services.codemie.held();
    (held.reports.kept.len(), held.reports.clearing.is_some())
}

#[tokio::test]
async fn an_old_answer_does_not_wait_in_memory() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let one = |page: u32| of("spend.projects", json!({ "page": page }));
    assert_eq!(kept(&env), (0, false));
    ask(&env, one(0)).await.unwrap().unwrap();
    later(200).await;
    ask(&env, one(1)).await.unwrap().unwrap();
    assert_eq!(kept(&env), (2, true));
    // Each when its own time is over, and then nothing runs any more.
    later(101).await;
    assert_eq!(kept(&env), (1, true));
    later(200).await;
    assert_eq!(kept(&env), (0, false));
    // The next one starts it again, and the account takes both with it.
    ask(&env, one(0)).await.unwrap().unwrap();
    assert_eq!(kept(&env), (1, true));
    let clearing = env.services.codemie.held().reports.clearing.clone();
    env.services.codemie.save(account(&server, "noor")).unwrap();
    assert_eq!(kept(&env), (0, false));
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(clearing.unwrap().is_finished());
}

/// While the Mac sleeps, the clock that waits stands still and the one on the wall doesn't.
#[tokio::test]
async fn an_answer_gets_old_while_the_mac_sleeps() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let one = || of("summary", json!({}));
    let slept = |seconds: u64| {
        let mut held = env.services.codemie.held();
        held.reports.kept[0].day -= Duration::from_secs(seconds);
    };
    assert_eq!(ask(&env, one()).await.unwrap(), Ok(json!(0)));
    slept(290);
    assert_eq!(ask(&env, one()).await.unwrap(), Ok(json!(0)));
    slept(20);
    assert_eq!(ask(&env, one()).await.unwrap(), Ok(json!(1)));
    // It goes soon after the Mac wakes up, not after five more minutes.
    slept(3600);
    later(61).await;
    assert_eq!(kept(&env), (0, false));
}

/// A report whose task broke is asked for again.
#[tokio::test]
async fn a_report_nobody_works_on_is_replaced() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let args = of("summary", json!({}));
    let key = request(serde_json::from_value(args.clone()).unwrap())
        .unwrap()
        .key();
    let broken = || Running {
        done: watch::channel(None).1,
        task: tokio::spawn(async {}).abort_handle(),
    };
    {
        let mut held = env.services.codemie.held();
        let running = &mut held.reports.running;
        running.insert(key, broken());
        // They don't count as reports that run, either.
        running.extend((0..QUEUE).map(|i| (format!("broken {i}"), broken())));
    }
    assert_eq!(ask(&env, args).await.unwrap(), Ok(json!(0)));
    assert!(env.services.codemie.held().reports.running.is_empty());
}

/// What stands in the filters is nobody's business but the server's.
#[tokio::test]
async fn a_refusal_never_quotes_the_arguments() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    for (op, args) in [
        (
            "analytics.get",
            json!({"report": "summary", "filters": {"people": MARK}}),
        ),
        (
            "analytics.get",
            json!({"report": "summary", "filters": {MARK: 1}}),
        ),
        ("analytics.get", of("ai.sessions", json!({"sort": MARK}))),
        ("analytics.get", of("ai.sessions", json!({"page": MARK}))),
        ("analytics.people", json!({"search": "a", "projects": MARK})),
        ("assistants.list", json!({"scope": MARK})),
    ] {
        let fail = call(&env, op, args).await.unwrap_err();
        assert_eq!(fail.code, "bad");
        assert!(fail.message.contains(op), "{}", fail.message);
        assert!(!fail.message.contains(MARK), "{}", fail.message);
    }
}

#[tokio::test]
async fn a_feature_that_is_off_is_unavailable() {
    for (report, status, said, code) in [
        ("summary", 403, "Feature not available", "unavailable"),
        (
            "cli.people",
            403,
            "User enrichment analytics is not enabled for this instance.",
            "unavailable",
        ),
        (
            "savings.routing",
            404,
            "Routing Analytics feature is not available",
            "unavailable",
        ),
        ("ai.overview", 404, "Not Found", "unavailable"),
        (
            "ai.session",
            404,
            "Local Analytics feature is not available",
            "unavailable",
        ),
        ("ai.session", 404, "Session not found", "not_found"),
        ("summary", 403, "Access denied", "permission"),
        ("summary", 403, "Forbidden", "permission"),
        (
            "ai.sessions",
            504,
            "The sessions list took too long to build",
            "slow",
        ),
    ] {
        let server = Server::codemie_with(move |_| Answer::error(status, said)).await;
        let env = signed_in(&server, "mira");
        let more = match report {
            "cli.people" => json!({"by": "city"}),
            "ai.session" => json!({"session": "s-1"}),
            _ => json!({}),
        };
        assert_eq!(
            refused(&env, "analytics.get", of(report, more)).await,
            code,
            "{report} {said}"
        );
    }
}

#[tokio::test]
async fn a_report_that_ends_after_sign_out_is_dropped() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let c = &env.services.codemie;
    let path = "/v1/analytics/summaries";
    let one = || of("summary", json!({}));
    let go = server.hold(path);
    let asked = ask(&env, one());
    server.hears(path, 0).await;
    c.sign_out().unwrap();
    // Whoever waits hears it at once, not when the server or the time is done.
    let at_once = |asked| tokio::time::timeout(Duration::from_secs(5), asked);
    assert_eq!(at_once(asked).await.unwrap().unwrap(), Err("signed_out"));

    c.save(account(&server, "mira")).unwrap();
    let asked = ask(&env, one());
    server.hears(path, 1).await;
    c.save(account(&server, "noor")).unwrap();
    assert_eq!(at_once(asked).await.unwrap().unwrap(), Err("cancelled"));
    // The next one gets their own: the late answers of the others change nothing.
    let asked = ask(&env, one());
    server.hears(path, 2).await;
    for _ in 0..3 {
        go.notify_one();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(asked.await.unwrap(), Ok(json!(2)));
    assert_eq!(
        server.seen().pop().unwrap().header("cookie"),
        Some("_oauth2_proxy=noor")
    );
    assert_eq!(ask(&env, one()).await.unwrap(), Ok(json!(2)));
}

/// `n` different reports at once.
fn many(
    env: &Env,
    report: &str,
    n: usize,
) -> Vec<tokio::task::JoinHandle<Result<Value, &'static str>>> {
    (0..n)
        .map(|i| {
            ask(
                env,
                json!({"report": report, "filters": {"projects": [format!("p{i}")]}}),
            )
        })
        .collect()
}

#[tokio::test]
async fn no_more_than_four_reports_run_at_once() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let path = "/v1/analytics/summaries";
    let go = server.hold(path);
    let asked = many(&env, "summary", 6);
    server.hears(path, 3).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(server.heard(path), 4);
    // Other calls aren't held up.
    assert!(env.services.codemie.account().await.is_ok());
    go.notify_one();
    server.hears(path, 4).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(server.heard(path), 5);
    for _ in 0..5 {
        go.notify_one();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for one in asked {
        assert!(one.await.unwrap().is_ok());
    }
}

#[tokio::test]
async fn reports_that_wait_are_counted() {
    let server = counting().await;
    let env = signed_in(&server, "mira");
    let _go = server.hold("/v1/analytics/summaries");
    let asked = many(&env, "summary", 64);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        refused(&env, "analytics.get", of("cli.summary", json!({}))).await,
        "limit"
    );
    // One that already waits can still be shared.
    let same = ask(
        &env,
        json!({"report": "summary", "filters": {"projects": ["p60"]}}),
    );
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!same.is_finished());
    env.services.codemie.sign_out().unwrap();
    for one in asked {
        assert_eq!(one.await.unwrap(), Err("signed_out"));
    }
}

#[tokio::test]
async fn a_slow_report_frees_its_place() {
    for (report, path, time, places) in [
        ("summary", "/v1/analytics/summaries", 60, 4),
        // The server gives itself 540 s.
        ("ai.overview", OVERVIEW, 570, 6),
    ] {
        let server = counting().await;
        let env = signed_in(&server, "mira");
        let go = server.hold(path);
        let mut asked = many(&env, report, places + 1);
        server.hears(path, places - 1).await;
        later(time - 2).await;
        assert!(asked.iter().all(|a| !a.is_finished()));
        assert_eq!(server.heard(path), places);
        later(3).await;
        server.hears(path, places).await;
        // Those that ran are over; the one that waited has all its time.
        let waited = asked.pop().unwrap();
        for one in asked {
            assert_eq!(one.await.unwrap(), Err("slow"));
        }
        later(time - 10).await;
        assert!(!waited.is_finished());
        for _ in 0..=places {
            go.notify_one();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(waited.await.unwrap().is_ok());
    }
}
