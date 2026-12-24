//! Reports about what AI use costs and brings. The server decides whose numbers an account sees.
//!
//! A plugin names a report of the table below and never an address. The answer goes through as the
//! server sent it, so the table and the size limit are what guards it. It can hold other people's
//! e-mails and prompts: it is kept in memory only, five minutes at most, and nothing of it, or of
//! the filters, gets into a log line or an error.
//!
//! Each report runs in a task of its own, so whoever asks may go away while others wait for the
//! same one. What is kept and what runs belongs to the account (`Held`): another account, or none,
//! ends both.
use super::*;
use chrono::Utc;
use serde::Deserializer;
use std::collections::VecDeque;
use std::time::{Duration, SystemTime};
use tokio::sync::watch;
use tokio::task::AbortHandle;
use tokio::time::Instant;

/// Reports that run at once, and beside them those that can take minutes (`Pace::Long`). A page asks
/// for four at a time: when the user gives these up for a shorter period they go on, and the two it
/// needs first then don't wait.
pub(super) const PLACES: usize = 4;
pub(super) const LONG_PLACES: usize = 6;
/// Those that run and those that wait for a place.
const QUEUE: usize = 64;
/// How long a report may run, one of AI Attribution (`ai.…`) that the server answers quickly, and any
/// other of those, for which it gives itself 540 s.
const TIME: Duration = Duration::from_secs(60);
const QUICK: Duration = Duration::from_secs(120);
const LONG: Duration = Duration::from_secs(570);
/// How long an answer is kept, how many are, and how many bytes they have together.
const LIFE: Duration = Duration::from_secs(5 * 60);
const KEPT: usize = 60;
const SIZE: usize = 32 * 1024 * 1024;
/// The longest wait before old answers are looked for again: see `Kept::age`.
const LOOK: Duration = Duration::from_secs(60);
/// The most names in one filter.
const NAMES: usize = 200;
/// People a search answers.
const FOUND: usize = 50;

const PERIODS: [&str; 5] = [
    "last_24_hours",
    "last_7_days",
    "last_30_days",
    "last_60_days",
    "last_year",
];

// ------------------------------------------------------------------ the table

/// What a report does with `filters`.
#[derive(Clone, Copy, PartialEq)]
enum Takes {
    All,
    /// All but the time: the server always answers the last week.
    NoTime,
    /// They say nothing about it and aren't sent.
    Nothing,
    /// There must be none.
    Refused,
}

struct Report {
    name: &'static str,
    /// Its address under `/v1/analytics`.
    path: &'static str,
    filters: Takes,
    /// Rows on a page; 0: the server doesn't page it.
    rows: u32,
    /// What it takes besides `report`, `filters` and `refresh`.
    more: &'static [&'static str],
    /// Sent each time.
    fixed: &'static [(&'static str, &'static str)],
}

const fn report(
    name: &'static str,
    path: &'static str,
    filters: Takes,
    rows: u32,
    more: &'static [&'static str],
) -> Report {
    Report {
        name,
        path,
        filters,
        rows,
        more,
        fixed: &[],
    }
}

impl Report {
    const fn with(mut self, fixed: &'static [(&'static str, &'static str)]) -> Report {
        self.fixed = fixed;
        self
    }
}

/// Every report there is. The server can't sort most tables, hence the long pages.
const REPORTS: &[Report] = &[
    report("budgets", "budget_usage", Takes::Refused, 0, &[]),
    report("summary", "summaries", Takes::All, 0, &[]),
    report(
        "spend.week",
        "engagement/weekly-histogram",
        Takes::NoTime,
        0,
        &[],
    ),
    report(
        "spend.projects",
        "projects-activity",
        Takes::All,
        1000,
        &["page"],
    ),
    report(
        "spend.people",
        "users-activity",
        Takes::All,
        1000,
        &["page"],
    ),
    report("spend.models", "llms-expenses", Takes::All, 1000, &["page"]),
    report(
        "assistants.top",
        "top-agents-usage",
        Takes::All,
        100,
        &["page"],
    ),
    report("mcp", "mcp-servers", Takes::All, 100, &["page"]),
    report("savings.routing", "routing/summary", Takes::All, 0, &[]),
    report("savings.tokens", "headroom/summary", Takes::All, 0, &[]),
    report("cli.summary", "cli-summary", Takes::All, 0, &[]),
    report("cli.agents", "cli-agents", Takes::All, 100, &["page"]),
    report(
        "cli.depth",
        "cli-insights-session-depth",
        Takes::All,
        100,
        &["page"],
    ),
    report("cli.tools", "cli-tools", Takes::All, 100, &["page"]),
    report(
        "cli.weekdays",
        "cli-insights-weekday-pattern",
        Takes::All,
        100,
        &["page"],
    ),
    report(
        "cli.hours",
        "cli-insights-hourly-usage",
        Takes::All,
        100,
        &["page"],
    ),
    // `by` ends its address. Its rows are groups of people, and it has no next page.
    report(
        "cli.people",
        "cli-insights-by-enriched-user-",
        Takes::All,
        1000,
        &["by"],
    ),
    report("ai.overview", "cli-analytics/overview", Takes::All, 0, &[]),
    report(
        "ai.people",
        "cli-analytics/users",
        Takes::All,
        100,
        &["page"],
    )
    .with(&[("include_daily_activity", "false")]),
    report(
        "ai.projects",
        "cli-analytics/projects",
        Takes::All,
        100,
        &["page", "search"],
    )
    .with(&[
        ("include_repositories", "false"),
        ("include_branches", "false"),
    ]),
    report("ai.tools", "cli-analytics/tools", Takes::All, 0, &[]),
    report(
        "ai.activity",
        "cli-analytics/activity",
        Takes::All,
        0,
        &["zone"],
    ),
    report(
        "ai.efficiency",
        "cli-analytics/efficiency",
        Takes::All,
        0,
        &[],
    ),
    report(
        "ai.repositories",
        "cli-analytics/repositories",
        Takes::All,
        100,
        &["page", "search", "project"],
    )
    .with(&[("include_branches", "false"), ("unattributed_last", "true")]),
    report(
        "ai.branches",
        "cli-analytics/branches",
        Takes::All,
        100,
        &["page", "repository", "project"],
    ),
    report(
        "ai.sessions",
        "cli-analytics/sessions",
        Takes::All,
        100,
        &[
            "page",
            "search",
            "project",
            "repository",
            "branch",
            "framework",
            "sort",
        ],
    ),
    report(
        "ai.frameworks",
        "cli-analytics/frameworks",
        Takes::Refused,
        0,
        &[],
    ),
    // `session` ends its address.
    report(
        "ai.session",
        "cli-analytics/sessions/",
        Takes::Nothing,
        0,
        &["session"],
    ),
];

// ------------------------------------------------------------------ what is asked

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Filters {
    period: Option<String>,
    from: Option<String>,
    to: Option<String>,
    projects: Option<Vec<String>>,
    people: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Sort {
    Recent,
    Cost,
    Context,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Ask {
    report: String,
    filters: Option<Filters>,
    refresh: Option<bool>,
    page: Option<u32>,
    search: Option<String>,
    by: Option<String>,
    zone: Option<String>,
    /// These three: left out is all, `null` is “not attributed”.
    #[serde(default, deserialize_with = "said")]
    project: Option<Option<String>>,
    #[serde(default, deserialize_with = "said")]
    repository: Option<Option<String>>,
    #[serde(default, deserialize_with = "said")]
    branch: Option<Option<String>>,
    framework: Option<String>,
    sort: Option<Sort>,
    session: Option<String>,
}

fn said<'de, D: Deserializer<'de>>(v: D) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(v).map(Some)
}

type Query = Vec<(&'static str, String)>;

/// Where a question runs, and how long it may.
#[derive(Clone, Copy)]
enum Pace {
    /// It is no report and needs no place.
    Beside,
    /// These two in one of the `PLACES`.
    Usual,
    Quick,
    /// In one of the `LONG_PLACES`.
    Long,
}

/// A question to the server, checked.
struct Request {
    /// Under `/v1/analytics`.
    path: String,
    query: Query,
    pace: Pace,
    /// The server says “not found” for a thing that isn't there. Elsewhere it says so for a part of
    /// analytics that is off.
    one: bool,
}

impl Request {
    /// The same for equal questions.
    fn key(&self) -> String {
        let mut query = url::form_urlencoded::Serializer::new(String::new());
        query.extend_pairs(&self.query);
        format!("{}?{}", self.path, query.finish())
    }
}

fn bad(why: impl Into<String>) -> Fail {
    Fail::new("bad", why)
}

/// A day as `YYYY-MM-DD`.
fn day(text: &str) -> Result<NaiveDate, Fail> {
    NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .ok()
        .filter(|day| day.to_string() == text)
        .ok_or_else(|| bad("A date is a day like 2026-01-31"))
}

fn period(text: String) -> Result<(&'static str, String), Fail> {
    if !PERIODS.contains(&text.as_str()) {
        return Err(bad("Connect doesn't know this period"));
    }
    Ok(("time_period", text))
}

impl Filters {
    fn is_empty(&self) -> bool {
        let none = |names: &Option<Vec<String>>| names.as_ref().is_none_or(Vec::is_empty);
        self.period.is_none()
            && self.from.is_none()
            && self.to.is_none()
            && none(&self.projects)
            && none(&self.people)
    }

    /// The time they name. Days are in UTC and `to` is one of them.
    fn time(&mut self) -> Result<Query, Fail> {
        let from = self.from.as_deref().map(day).transpose()?;
        let to = self.to.as_deref().map(day).transpose()?;
        if let Some(text) = self.period.take() {
            if from.is_some() || to.is_some() {
                return Err(bad("“filters” has a period or dates, never both"));
            }
            return Ok(vec![period(text)?]);
        }
        if from.zip(to).is_some_and(|(from, to)| from > to) {
            return Err(bad("“from” is after “to”"));
        }
        let mut query = Query::new();
        if let Some(from) = from {
            query.push(("start_date", format!("{from}T00:00:00Z")));
        }
        // The server refuses an end that isn't over yet; without one it takes “until now”.
        if let Some(to) = to.filter(|to| *to < Utc::now().date_naive()) {
            query.push(("end_date", format!("{to}T23:59:59Z")));
        }
        Ok(query)
    }
}

/// A name that is one of several in a value: a comma in it would make two of it.
fn listed(name: String) -> Result<String, Fail> {
    if name.contains(',') {
        return Err(bad("A name in a filter can't have a comma"));
    }
    named(name)
}

/// Names as the server takes them, in one order, so that equal filters are equal questions.
fn joined(names: Option<Vec<String>>) -> Result<Option<String>, Fail> {
    let names = names.unwrap_or_default();
    if names.len() > NAMES {
        return Err(Fail::of("limit"));
    }
    let mut names = names
        .into_iter()
        .map(listed)
        .collect::<Result<Vec<_>, _>>()?;
    names.sort_unstable();
    names.dedup();
    Ok((!names.is_empty()).then(|| names.join(",")))
}

/// What to ask the server for `ask`, whose every argument is checked here.
fn request(ask: Ask) -> Result<Request, Fail> {
    let report = REPORTS
        .iter()
        .find(|r| r.name == ask.report)
        .ok_or_else(|| bad(format!("Connect has no report “{}”", cut(&ask.report, 40))))?;
    for (name, given) in [
        ("page", ask.page.is_some()),
        ("search", ask.search.is_some()),
        ("by", ask.by.is_some()),
        ("zone", ask.zone.is_some()),
        ("project", ask.project.is_some()),
        ("repository", ask.repository.is_some()),
        ("branch", ask.branch.is_some()),
        ("framework", ask.framework.is_some()),
        ("sort", ask.sort.is_some()),
        ("session", ask.session.is_some()),
    ] {
        if given && !report.more.contains(&name) {
            return Err(bad(format!("{} doesn't take “{name}”", report.name)));
        }
    }

    let mut path = report.path.to_string();
    if report.more.contains(&"by") {
        let by = ask.by.unwrap_or_default();
        if !["country", "city", "job-title", "primary-skill"].contains(&by.as_str()) {
            return Err(bad(format!("{} needs a “by” it knows", report.name)));
        }
        path.push_str(&by);
    }
    if report.more.contains(&"session") {
        path.push_str(api::id(&ask.session.unwrap_or_default())?);
    }

    let mut filters = match (report.filters, ask.filters) {
        (Takes::Refused, Some(f)) if !f.is_empty() => {
            return Err(bad(format!("{} takes no filters", report.name)))
        }
        (Takes::Refused | Takes::Nothing, _) => Filters::default(),
        (_, Some(filters)) => filters,
        (_, None) => return Err(bad(format!("{} needs “filters”", report.name))),
    };
    let mut query = filters.time()?;
    if report.filters == Takes::NoTime {
        query.clear();
    }
    let people = joined(filters.people)?;
    query.extend(people.map(|people| ("users", people)));
    // One project, or none, is looked at instead of the chosen ones.
    let projects = joined(filters.projects)?;
    match ask.project {
        None => query.extend(projects.map(|projects| ("projects", projects))),
        Some(Some(project)) => query.push(("projects", listed(project)?)),
        Some(None) => query.push(("is_project_unattributed", "true".into())),
    }
    query.extend(report.fixed.iter().map(|(k, v)| (*k, v.to_string())));
    if report.rows > 0 {
        query.push(("page", ask.page.unwrap_or(0).to_string()));
        query.push(("per_page", report.rows.to_string()));
    }
    query.extend(typed(ask.search)?.map(|search| ("search", search)));
    if let Some(zone) = ask.zone {
        query.push(("tz", named(zone)?));
    }

    let in_repository = matches!(ask.repository, Some(Some(_)));
    match ask.repository {
        Some(Some(name)) if report.name == "ai.branches" => {
            query.push(("repository", named(name)?));
        }
        // The server lists the branches of one repository only.
        _ if report.name == "ai.branches" => return Err(bad("ai.branches needs a “repository”")),
        None => {}
        Some(Some(name)) => query.push(("repositories", listed(name)?)),
        Some(None) => query.push(("is_unattributed", "true".into())),
    }
    match ask.branch {
        None => {}
        Some(Some(name)) => query.push(("branch", named(name)?)),
        Some(None) if in_repository => query.push(("is_branch_unattributed", "true".into())),
        Some(None) => return Err(bad("A “branch” of null needs a “repository”")),
    }
    if let Some(framework) = ask.framework {
        query.push(("framework", named(framework)?));
    }
    if let Some(sort) = ask.sort {
        let by = match sort {
            Sort::Recent => "start_time",
            Sort::Cost => "cost_usd",
            Sort::Context => "ctx_per_call",
        };
        query.push(("sort_by", by.into()));
    }
    Ok(Request {
        path,
        query,
        pace: match report.name {
            "ai.session" | "ai.frameworks" => Pace::Quick,
            name if name.starts_with("ai.") => Pace::Long,
            _ => Pace::Usual,
        },
        one: report.name == "ai.session",
    })
}

// ------------------------------------------------------------------ running and kept

/// An answer, as the text of `{data, meta, page}`: exactly as long as it is counted, and shared.
type Body = Arc<[u8]>;

/// The reports of one account.
#[derive(Default)]
pub(super) struct Reports {
    /// Those that run or wait for a place, by their question.
    running: HashMap<String, Running>,
    /// The oldest first.
    kept: VecDeque<Kept>,
    /// Drops them when their time is over. None while nothing is kept.
    clearing: Option<AbortHandle>,
}

struct Running {
    done: watch::Receiver<Option<Result<Body, Fail>>>,
    task: AbortHandle,
}

struct Kept {
    key: String,
    body: Body,
    at: Instant,
    /// The same moment on the clock that goes on while the computer sleeps.
    day: SystemTime,
}

impl Kept {
    /// By the clock that says more. One that was set back tells nothing: too old.
    fn age(&self) -> Duration {
        self.at.elapsed().max(self.day.elapsed().unwrap_or(LIFE))
    }

    fn size(&self) -> usize {
        self.key.len() + self.body.len()
    }
}

impl Drop for Reports {
    /// The account is gone: nobody may see what still comes for it.
    fn drop(&mut self) {
        let running = self.running.values().map(|r| &r.task);
        running.chain(&self.clearing).for_each(AbortHandle::abort);
    }
}

impl Reports {
    fn find(&self, key: &str) -> Option<Body> {
        let kept = self.kept.iter().find(|k| k.key == key)?;
        (kept.age() < LIFE).then(|| kept.body.clone())
    }

    /// Keeps an answer in place of the one before, and drops the old and the oldest.
    fn keep(&mut self, key: String, body: Body) {
        self.kept.retain(|k| k.key != key && k.age() < LIFE);
        let new = Kept {
            key,
            body,
            at: Instant::now(),
            day: SystemTime::now(),
        };
        if new.size() > SIZE {
            return;
        }
        self.kept.push_back(new);
        while self.kept.len() > KEPT || self.kept.iter().map(Kept::size).sum::<usize>() > SIZE {
            self.kept.pop_front();
        }
    }

    /// Drops the old ones and says when to look again; `None`: nothing is kept any more.
    fn clear(&mut self) -> Option<Duration> {
        self.kept.retain(|k| k.age() < LIFE);
        let next = self.kept.iter().map(|k| LIFE - k.age().min(LIFE)).min();
        next.map(|next| next.min(LOOK))
    }
}

/// Drops the answers of the account of `generation` as they get old, until none is left.
async fn clearing(s: Weak<Services>, generation: u64) {
    loop {
        let next = {
            let Some(s) = s.upgrade() else { return };
            let mut held = s.codemie.held();
            if held.generation != generation {
                return;
            }
            let next = held.reports.clear();
            if next.is_none() {
                held.reports.clearing = None;
            }
            next
        };
        let Some(next) = next else { return };
        tokio::time::sleep(next).await;
    }
}

/// The answer to `request`: the kept one (not with `refresh`), the one that is on its way, or a new
/// one.
async fn answer_of(s: &Arc<Services>, request: Request, refresh: bool) -> Result<Body, Fail> {
    let c = &s.codemie;
    let key = request.key();
    let (generation, mut done) = {
        let mut held = c.held();
        if !held.signed_in() {
            return Err(Fail::of("signed_out"));
        }
        let generation = held.generation;
        let reports = &mut held.reports;
        if let Some(body) = reports.find(&key).filter(|_| !refresh) {
            return Ok(body);
        }
        // One that broke tells nobody anything any more.
        reports.running.retain(|_, r| r.done.has_changed().is_ok());
        let done = match reports.running.get(&key) {
            Some(running) => running.done.clone(),
            None if reports.running.len() >= QUEUE => return Err(Fail::of("limit")),
            None => {
                let (tell, done) = watch::channel(None);
                let work = run(s.clone(), generation, key.clone(), request, tell);
                let running = Running {
                    done: done.clone(),
                    task: tokio::spawn(work).abort_handle(),
                };
                reports.running.insert(key, running);
                done
            }
        };
        (generation, done)
    };
    // It ends without an answer when its account does.
    let answer = done.wait_for(Option::is_some).await;
    let answer = answer.ok().and_then(|answer| answer.clone());
    c.still_under(generation)?;
    answer.unwrap_or_else(|| Err(Fail::of("server")))
}

/// Asks the server, once there is a place if it needs one, keeps a good answer, and tells whoever
/// waits.
async fn run(
    s: Arc<Services>,
    generation: u64,
    key: String,
    request: Request,
    tell: watch::Sender<Option<Result<Body, Fail>>>,
) {
    let c = &s.codemie;
    let answer = {
        let (places, timeout) = match request.pace {
            Pace::Beside => (None, TIME),
            Pace::Usual => (Some(&c.reports), TIME),
            Pace::Quick => (Some(&c.reports), QUICK),
            Pace::Long => (Some(&c.long_reports), LONG),
        };
        let _place = match places {
            Some(places) => places.acquire().await.ok(),
            None => None,
        };
        let mut path = vec!["v1", "analytics"];
        path.extend(request.path.split('/'));
        let call = Call {
            query: request.query,
            under: Some(generation),
            timeout,
            apart: matches!(request.pace, Pace::Long),
            ..Call::new(Method::GET, &path)
        };
        c.json(call).await
    };
    let answer = match answer {
        Err(f) if f.code == "not_found" && !request.one => Err(Fail::of("unavailable")),
        answer => answer.and_then(passed_on),
    };
    {
        let mut held = c.held();
        if held.generation != generation {
            return;
        }
        held.reports.running.remove(&key);
        if let Ok(body) = &answer {
            held.reports.keep(key, body.clone());
            if held.reports.clearing.is_none() {
                let clearing = tokio::spawn(clearing(Arc::downgrade(&s), generation));
                held.reports.clearing = Some(clearing.abort_handle());
            }
        }
    }
    tell.send_replace(Some(answer));
}

/// The server's answer under the service's names.
fn passed_on(answer: Value) -> Result<Body, Fail> {
    let Value::Object(mut answer) = answer else {
        return Err(Fail::of("server"));
    };
    let mut take = |name| answer.remove(name).unwrap_or(Value::Null);
    let data = take("data");
    if data.is_null() {
        return Err(Fail::of("server"));
    }
    let whole = json!({"data": data, "meta": take("metadata"), "page": take("pagination")});
    Ok(whole.to_string().into_bytes().into())
}

/// `analytics.get`.
pub(super) async fn get(s: &Arc<Services>, ask: Ask) -> Result<Value, Fail> {
    let refresh = ask.refresh == Some(true);
    let body = answer_of(s, request(ask)?, refresh).await?;
    api::parsed(&body)
}

// ------------------------------------------------------------------ people to choose from

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct People {
    search: String,
    projects: Option<Vec<String>>,
    period: Option<String>,
}

/// `analytics.people`. The server searches for those who see everybody, also by what it doesn't
/// show, so what it finds is right. Anybody else, and everybody on a server without user
/// management, gets all they may see, whatever is searched for: it is asked for once, and searched
/// here.
pub(super) async fn people(s: &Arc<Services>, ask: People) -> Result<Value, Fail> {
    let search = typed(Some(ask.search))?;
    let mut query = Query::new();
    query.extend(ask.period.map(period).transpose()?);
    query.extend(joined(ask.projects)?.map(|projects| ("projects", projects)));
    let searches = s.codemie.searches_people().await;
    let search = match search {
        Some(search) if searches => {
            query.push(("search", search));
            None
        }
        search => search.map(|search| search.to_lowercase()),
    };
    let request = Request {
        path: "users".into(),
        query,
        pace: Pace::Beside,
        one: false,
    };
    let answer = api::parsed(&answer_of(s, request, false).await?)?;
    let users = &answer["data"]["users"];
    if !users.is_array() {
        return Err(Fail::of("server"));
    }
    let search = search.unwrap_or_default();
    let found = items(users)
        .filter_map(|u| Some((text(&u["id"])?, text(&u["name"]), text(&u["email"]))))
        .filter(|(id, name, email)| {
            [Some(id), name.as_ref(), email.as_ref()]
                .into_iter()
                .flatten()
                .any(|text| text.to_lowercase().contains(&search))
        })
        .take(FOUND)
        .map(|(id, name, email)| json!({"id": id, "name": name, "email": email}));
    Ok(found.collect())
}

#[cfg(test)]
mod tests;
