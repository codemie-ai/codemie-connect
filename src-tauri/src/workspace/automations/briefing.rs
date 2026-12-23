//! The composed briefing (spec items 1 to 4): a scheduled flow's `briefing.sections`, filled by
//! Connect from other flows' items and the built-in reads, each item in the first section that
//! claims it. [`compose`] reads the records once and decides; [`render`] turns the result into
//! Blocks, one line per item. Claude writes only the Group chats summary, which `render` places
//! at that section's position.
use super::approval::{unapproved, ApprovalIndex};
use super::context::{select_fyi, select_needs_reply, select_tasks_due};
use super::coverage::{Covered, SYNC_LAG_SECS};
use super::relevance::{inbox_message_id, kept_line, Kept};
use super::rules::{Automation, BriefRead, SectionSource};
use super::tracked::{
    current_stage_flagged, list_tracked, tracked_deadline, StageKind, TrackedItem,
};
use crate::workspace::markdown::{web_link, Block, BlockKind, Inline};
use crate::workspace::models::*;
use crate::workspace::prompts;
use crate::workspace::repository::Repository;
use chrono_tz::Tz;
use std::collections::{HashMap, HashSet};

/// A first briefing reads the last 24 hours.
pub const FIRST_RUN_SECS: i64 = 86_400;
/// A briefing reads at most the last 7 days, however long ago the last one ran.
pub const WINDOW_CAP_SECS: i64 = 7 * 86_400;
const LINE_CHARS: usize = 200;

/// What the briefing's stream sources read: what is new since `last` (the briefing's last ok
/// run, `None` for a first run), within [`FIRST_RUN_SECS`] or [`WINDOW_CAP_SECS`] of `now`.
#[derive(Debug, Clone, Copy)]
pub struct Window<'a> {
    pub last: Option<&'a Covered>,
    pub now: i64,
    /// The task provider's list while it is in use (`context::Run::tasks`), else Connect's own.
    pub tasks: Option<&'a [Record]>,
}

impl Window<'_> {
    fn floor(&self) -> i64 {
        self.now
            - if self.last.is_some() {
                WINDOW_CAP_SECS
            } else {
                FIRST_RUN_SECS
            }
    }

    /// Whether `id`, written at `at`, is new since the last briefing (the coverage window,
    /// before the cap).
    fn unseen(&self, id: &str, at: i64) -> bool {
        self.last
            .is_none_or(|c| at > c.to - SYNC_LAG_SECS && !c.gave(id))
    }
}

/// One item a section placed.
#[derive(Debug, Clone)]
pub enum Item {
    Tracked {
        item: TrackedItem,
        overdue: bool,
        flagged: bool,
        href: Option<String>,
    },
    /// A kept post with its thread key (stored, else from its Inbox row, else its source key).
    Kept {
        kept: Kept,
        key: String,
        href: Option<String>,
    },
    Message(Record),
    /// A task due, with the link of its conversation when it has one.
    Task(Record, Option<String>),
}

/// Why a section shows fewer items than its source holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cut {
    /// The newest `n` (the read's cap).
    Newest(usize),
    /// The first `n` by due date (the read's cap).
    First(usize),
    /// The 7-day cap dropped older items.
    Week,
}

#[derive(Debug, Clone)]
pub enum Body {
    Items {
        items: Vec<Item>,
        cut: Option<Cut>,
    },
    /// The section's flow is unknown or switched off: this one line.
    Off(String),
    /// The Group chats section: the summary goes here.
    Chats,
}

/// A section that made it into the briefing, in order.
#[derive(Debug, Clone)]
pub struct Placed {
    pub id: String,
    pub title: String,
    pub body: Body,
}

impl Placed {
    pub fn items(&self) -> &[Item] {
        match &self.body {
            Body::Items { items, .. } => items,
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Composed {
    pub sections: Vec<Placed>,
    /// (section id, record id) of every placed item: message and task record ids, tracked
    /// items' conversation keys and kept posts' source keys.
    pub given: Vec<(String, String)>,
    /// The briefing has a Group chats section.
    pub chats: bool,
    /// The titles of the sections left out because no Microsoft account is signed in.
    pub skipped: Vec<String>,
}

/// The key that decides "each item once": a conversation key, or a task's id.
pub fn item_key(source: &Item) -> String {
    match source {
        Item::Tracked { item, .. } => item.conversation_key.clone(),
        Item::Kept { key, .. } => key.clone(),
        Item::Message(m) => prompts::conversation_key(m),
        Item::Task(t, _) => t.id.clone(),
    }
}

fn record_id(source: &Item) -> String {
    match source {
        Item::Tracked { item, .. } => item.conversation_key.clone(),
        Item::Kept { kept, .. } => kept.source_key.clone(),
        Item::Message(r) | Item::Task(r, _) => r.id.clone(),
    }
}

fn at(m: &Record) -> i64 {
    m.data["at"].as_i64().unwrap_or(0)
}

fn url(m: &Record) -> Option<String> {
    m.data["url"].as_str().and_then(web_link)
}

/// The Inbox's message rows by id, and per conversation key the link of its newest message
/// that has one: what a line without a row of its own links to.
#[derive(Default)]
struct Rows {
    by_id: HashMap<String, Record>,
    links: HashMap<String, (i64, String)>,
}

impl Rows {
    fn load(repo: &Repository, w: &Workspace, c: &Connection) -> Result<Self> {
        let mut rows = Rows::default();
        for r in repo.account_workspace_records(&c.id, &w.id)? {
            if r.kind != "message" {
                continue;
            }
            if let Some(link) = url(&r) {
                let at = at(&r);
                let slot = rows
                    .links
                    .entry(prompts::conversation_key(&r))
                    .or_insert((at, link.clone()));
                if at > slot.0 {
                    *slot = (at, link);
                }
            }
            rows.by_id.insert(r.id.clone(), r);
        }
        Ok(rows)
    }

    fn link(&self, key: &str) -> Option<String> {
        self.links.get(key).map(|(_, link)| link.clone())
    }
}

/// What the flow sections read, loaded once when the briefing has one.
struct FlowData {
    flows: HashMap<String, Automation>,
    runs: Vec<Record>,
    index: ApprovalIndex,
    tracked: Vec<TrackedItem>,
}

impl FlowData {
    fn load(repo: &Repository, w: &Workspace, c: &Connection) -> Result<Self> {
        let flows: HashMap<String, Automation> = repo
            .local_records(&w.id, "automation")?
            .into_iter()
            .filter_map(|rec| {
                let mut a: Automation = serde_json::from_value(rec.data).ok()?;
                a.id = rec.id;
                Some((a.id.clone(), a))
            })
            .collect();
        let runs = repo.local_records(&w.id, "automation_run")?;
        let activities = repo.local_records(&w.id, "twin_activity")?;
        let all: Vec<Automation> = flows.values().cloned().collect();
        let index = ApprovalIndex::from_records(&runs, &activities, &all);
        Ok(Self {
            flows,
            runs,
            index,
            tracked: list_tracked(repo, &c.id, &w.id),
        })
    }

    /// `f`'s tracked items that need us (overdue first) and its flagged items, then the kept
    /// posts of its runs that are new in the window.
    fn items(
        &self,
        rows: &Rows,
        f: &Automation,
        hours: &crate::workspace::working_hours::WorkingHours,
        tz: Tz,
        win: &Window,
    ) -> (Vec<Item>, Option<Cut>) {
        let now = win.now;
        let mut overdue = Vec::new();
        let mut needs = Vec::new();
        let mut flagged_done = Vec::new();
        for i in self.tracked.iter().filter(|i| i.automation_id == f.id) {
            let approved = self
                .index
                .approved_request_sends(&f.id, &i.conversation_key);
            let flagged = unapproved(i, f, approved, now);
            let cur = current_stage_flagged(i, Some(f), now, flagged);
            if cur.hidden {
                continue;
            }
            let href = rows.by_id.get(&i.last_source_id).and_then(url);
            let entry = |overdue| Item::Tracked {
                item: i.clone(),
                overdue,
                flagged,
                href: href.clone(),
            };
            match cur.kind {
                StageKind::NeedsUs => {
                    match tracked_deadline(i, Some(f), hours, tz, now)
                        .filter(|(_, d)| d.due_at <= now)
                    {
                        Some((_, d)) => overdue.push((d.due_at, entry(true))),
                        None => {
                            needs.push((i.needs_us_since.unwrap_or(i.stage_since), entry(false)))
                        }
                    }
                }
                StageKind::Done if flagged => {
                    flagged_done.push((i.done_at.unwrap_or(i.stage_since), entry(false)))
                }
                _ => {}
            }
        }
        let mut items = Vec::new();
        for mut group in [overdue, needs, flagged_done] {
            group.sort_by(|a, b| {
                a.0.cmp(&b.0)
                    .then_with(|| item_key(&a.1).cmp(&item_key(&b.1)))
            });
            items.extend(group.into_iter().map(|(_, i)| i));
        }

        let mut runs: Vec<&Record> = self
            .runs
            .iter()
            .filter(|r| {
                r.data["automationId"].as_str() == Some(f.id.as_str()) && r.data["status"] == "ok"
            })
            .collect();
        runs.sort_by_key(|r| {
            std::cmp::Reverse((r.data["startedAt"].as_i64().unwrap_or(0), r.id.clone()))
        });
        let floor = win.floor();
        let mut seen = HashSet::new();
        let mut capped = false;
        for r in runs {
            let started = r.data["startedAt"].as_i64().unwrap_or(0);
            let kept: Vec<Kept> =
                serde_json::from_value(r.data["kept"].clone()).unwrap_or_default();
            for k in kept {
                if !win.unseen(&k.source_key, started) || !seen.insert(k.source_key.clone()) {
                    continue;
                }
                if started <= floor {
                    capped |= win.last.is_some();
                    continue;
                }
                let row = inbox_message_id(&k).and_then(|id| rows.by_id.get(&id));
                let key = k
                    .conversation_key
                    .clone()
                    .or_else(|| row.map(prompts::conversation_key))
                    .unwrap_or_else(|| k.source_key.clone());
                items.push(Item::Kept {
                    href: row.and_then(url).or_else(|| rows.link(&key)),
                    kept: k,
                    key,
                });
            }
        }
        (items, capped.then_some(Cut::Week))
    }
}

/// Rows of a stream read within the window, with the read's own cut or the 7-day cap's.
fn stream(rows: Vec<Record>, read_cut: bool, win: &Window) -> (Vec<Item>, Option<Cut>) {
    let shown = rows.len();
    let floor = win.floor();
    let before = rows.len();
    let rows: Vec<Record> = rows.into_iter().filter(|m| at(m) > floor).collect();
    let cut = if read_cut {
        Some(Cut::Newest(shown))
    } else if rows.len() < before && win.last.is_some() {
        Some(Cut::Week)
    } else {
        None
    };
    (rows.into_iter().map(Item::Message).collect(), cut)
}

/// The briefing of `flow`: its sections in order, each item in the first that claims it (a
/// task whose conversation is placed already is skipped), empty sections left out. Things to
/// act on (tracked items that need us, flagged items, tasks due) show every time; messages,
/// FYI and kept posts only when new in `win`. A flow section whose flow is unknown or off is
/// one line; a Group chats section holds no items and sets `chats`.
pub fn compose(
    repo: &Repository,
    w: &Workspace,
    account: Option<&Connection>,
    flow: &Automation,
    win: &Window,
) -> Result<Composed> {
    let mut out = Composed::default();
    let Some(b) = &flow.briefing else {
        return Ok(out);
    };
    let settings = repo.settings()?;
    let tz: Tz = settings.time_zone.parse().unwrap_or(chrono_tz::UTC);
    let data = match account {
        Some(c)
            if b.sections
                .iter()
                .any(|s| matches!(s.source, SectionSource::Flow { .. })) =>
        {
            Some(FlowData::load(repo, w, c)?)
        }
        _ => None,
    };
    // Flow items and tasks link to their conversations through the Inbox's rows.
    let rows = match account {
        Some(c)
            if b.sections.iter().any(|s| {
                matches!(
                    s.source,
                    SectionSource::Flow { .. }
                        | SectionSource::Read {
                            read: BriefRead::TasksDue
                        }
                )
            }) =>
        {
            Rows::load(repo, w, c)?
        }
        _ => Rows::default(),
    };
    let fresh = |section: &str| win.last.and_then(|l| l.fresh(section));
    let mut placed: HashSet<String> = HashSet::new();
    for s in &b.sections {
        // Signed out, only the tasks due need no account: the rest are named as skipped.
        let c = match (account, &s.source) {
            (Some(c), _) => Some(c),
            (
                None,
                SectionSource::Read {
                    read: BriefRead::TasksDue,
                },
            ) => None,
            (None, _) => {
                out.skipped.push(s.title.clone());
                continue;
            }
        };
        let signed_in = || c.expect("only the tasks due read without an account");
        let (items, cut) = match &s.source {
            SectionSource::Flow { flow: id } => {
                let data = data.as_ref().expect("loaded for flow sections");
                let Some(f) = data.flows.get(id).filter(|f| f.enabled) else {
                    let line = match data.flows.get(id) {
                        Some(f) if !f.name.trim().is_empty() => format!("{} is off", f.name.trim()),
                        _ => "A flow is off".to_string(),
                    };
                    out.sections.push(Placed {
                        id: s.id.clone(),
                        title: s.title.clone(),
                        body: Body::Off(line),
                    });
                    continue;
                };
                data.items(&rows, f, &settings.working_hours, tz, win)
            }
            SectionSource::Read {
                read: BriefRead::NeedsReply,
            } => {
                let (rows, cut) =
                    select_needs_reply(repo, w, signed_in(), win.now, fresh("needsReply"))?;
                stream(rows, cut, win)
            }
            SectionSource::Read {
                read: BriefRead::Fyi,
            } => {
                let (rows, cut) = select_fyi(repo, w, signed_in(), win.now, fresh("fyi"))?;
                stream(rows, cut, win)
            }
            SectionSource::Read {
                read: BriefRead::TasksDue,
            } => {
                let (due, cut) = select_tasks_due(repo, w, win.tasks, tz, win.now)?;
                let shown = due.len();
                (
                    due.into_iter()
                        .map(|t| {
                            let href = t.data["conversationKey"]
                                .as_str()
                                .and_then(|k| rows.link(k));
                            Item::Task(t, href)
                        })
                        .collect(),
                    cut.then_some(Cut::First(shown)),
                )
            }
            SectionSource::Read {
                read: BriefRead::Chats,
            } => {
                out.chats = true;
                out.sections.push(Placed {
                    id: s.id.clone(),
                    title: s.title.clone(),
                    body: Body::Chats,
                });
                continue;
            }
        };
        let items: Vec<Item> = items
            .into_iter()
            .filter(|i| {
                if let Item::Task(t, _) = i {
                    if t.data["conversationKey"]
                        .as_str()
                        .is_some_and(|k| placed.contains(k))
                    {
                        return false;
                    }
                }
                placed.insert(item_key(i))
            })
            .collect();
        if items.is_empty() {
            continue;
        }
        out.given
            .extend(items.iter().map(|i| (s.id.clone(), record_id(i))));
        out.sections.push(Placed {
            id: s.id.clone(),
            title: s.title.clone(),
            body: Body::Items { items, cut },
        });
    }
    Ok(out)
}

fn plain(text: &str) -> Inline {
    Inline {
        text: text.to_string(),
        bold: false,
        italic: false,
        href: None,
        task_id: None,
    }
}

fn one_line(s: &str) -> String {
    let flat = prompts::clean_output(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    prompts::cap_chars(&flat, LINE_CHARS)
}

fn linked(text: String, href: Option<String>) -> Inline {
    Inline {
        href,
        ..plain(&text)
    }
}

fn item_line(i: &Item) -> Block {
    let mut inlines = match i {
        Item::Tracked {
            item,
            overdue,
            flagged,
            href,
        } => {
            let title = match one_line(&item.title) {
                t if t.is_empty() => "Conversation".to_string(),
                t => t,
            };
            let mut v = vec![linked(title, href.clone())];
            if *overdue {
                v.push(plain(" · overdue"));
            }
            if *flagged {
                v.push(plain(" · Set without your approval"));
            }
            v
        }
        Item::Kept { kept, href, .. } => {
            let mut v = kept_line(kept).inlines;
            if let Some(first) = v.first_mut() {
                first.href = href.clone();
            }
            v
        }
        Item::Message(m) => {
            let from = one_line(m.data["from"].as_str().unwrap_or(""));
            let what = if m.data["channel"] == "chat" {
                "text"
            } else {
                "title"
            };
            let what = one_line(m.data[what].as_str().unwrap_or(""));
            let text = match (from.is_empty(), what.is_empty()) {
                (false, false) => format!("{from}: {what}"),
                (true, _) => what,
                (false, true) => from,
            };
            vec![linked(text, url(m))]
        }
        Item::Task(t, href) => {
            let text = one_line(t.data["text"].as_str().unwrap_or(""));
            let mut first = linked(text, href.clone());
            // No conversation to link: the line opens the task in the app.
            if href.is_none() {
                first.task_id = Some(t.id.clone());
            }
            let mut v = vec![first];
            if let Some(due) = t.data["due"].as_str() {
                v.push(plain(&format!(" · due {due}")));
            }
            v
        }
    };
    inlines.retain(|i| !i.text.is_empty());
    Block {
        kind: BlockKind::Item,
        inlines,
    }
}

fn cut_line(cut: Cut) -> String {
    match cut {
        Cut::Newest(n) => format!("Showing the newest {n}."),
        Cut::First(n) => format!("Showing the first {n}."),
        Cut::Week => "Showing the last 7 days.".to_string(),
    }
}

/// `c` as Blocks: per section its title, then one line per item and the cut line, or the
/// one "is off" line. The Group chats section holds `chats_summary`, or "Chats summary
/// unavailable" when it failed; without a summary it is left out. Sections skipped for want
/// of a Microsoft account end the briefing as one "Not shown" line naming them.
pub fn render(
    c: &Composed,
    chats_summary: Option<std::result::Result<Vec<Block>, ()>>,
) -> Vec<Block> {
    let block = |kind, inlines| Block { kind, inlines };
    let mut out = Vec::new();
    for s in &c.sections {
        let heading = block(BlockKind::Heading, vec![plain(&s.title)]);
        match &s.body {
            Body::Off(line) => {
                out.push(heading);
                out.push(block(BlockKind::Paragraph, vec![plain(line)]));
            }
            Body::Chats => match &chats_summary {
                Some(Ok(summary)) if !summary.is_empty() => {
                    out.push(heading);
                    out.extend(summary.iter().cloned());
                }
                Some(Err(())) => {
                    out.push(heading);
                    out.push(block(
                        BlockKind::Paragraph,
                        vec![plain("Chats summary unavailable")],
                    ));
                }
                _ => {}
            },
            Body::Items { items, cut } => {
                out.push(heading);
                out.extend(items.iter().map(item_line));
                if let Some(cut) = cut {
                    out.push(block(BlockKind::Paragraph, vec![plain(&cut_line(*cut))]));
                }
            }
        }
    }
    if !c.skipped.is_empty() {
        out.push(block(BlockKind::Heading, vec![plain("Not shown")]));
        out.push(block(
            BlockKind::Paragraph,
            vec![plain(&format!(
                "Sign in to Microsoft 365 in Settings to see: {}.",
                c.skipped.join(", ")
            ))],
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::coverage::{self, Covered};
    use super::super::relevance::Kept;
    use super::super::rules::{Automation, BriefRead, Briefing, Section, SectionSource};
    use super::super::tracked::{save_tracked, TrackedItem};
    use super::*;
    use crate::workspace::markdown::{Block, BlockKind};
    use crate::workspace::repository::Repository;
    use serde_json::{json, Value};

    const BASE: i64 = 1_795_000_000; // Wed 18 Nov 2026 08:26:40 UTC
    const DAY: i64 = 86_400;

    fn account() -> Connection {
        Connection {
            id: "acct".into(),
            account_key: "acct".into(),
            display_name: "Taylor Reed".into(),
            email: "taylor@example.test".into(),
            user_id: "me-1".into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["Mail.Read".into(), "Chat.Read".into()],
            enabled: vec!["mail".into(), "chats".into()],
            status: "connected".into(),
            given_name: Some("Taylor".into()),
            ..Default::default()
        }
    }

    fn repo(dir: &std::path::Path) -> (Repository, Workspace, Connection) {
        let mut r = Repository::open(&dir.join("db")).unwrap();
        let c = account();
        r.save_connection(&c).unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some(c.id.clone());
        r.settings_update(&s).unwrap();
        let mut w = r.workspace("personal").unwrap();
        w.connection_id = Some(c.id.clone());
        w.sources = json!({"all": true});
        r.save_workspace(&w).unwrap();
        (r, w, c)
    }

    fn mail(id: &str, at: i64, text: &str) -> Record {
        Record {
            id: id.into(),
            kind: "message".into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: "mail:inbox".into(),
            revision: "v1".into(),
            updated_at: at,
            data: json!({"channel": "mail", "conversationId": format!("conv-{id}"),
                "title": format!("Subject {id}"), "from": "Ann Lee",
                "fromAddress": "ann@example.test", "isMine": false, "at": at, "text": text,
                "url": format!("https://outlook.example.test/{id}"),
                "to": [{"emailAddress": {"address": "taylor@example.test"}}]}),
        }
    }

    fn fyi(id: &str, at: i64) -> Record {
        mail(id, at, "FYI. Nothing asked of you.")
    }

    fn local(id: &str, kind: &str, data: Value, at: i64) -> Record {
        Record {
            id: id.into(),
            kind: kind.into(),
            connection_id: None,
            workspace_id: Some("personal".into()),
            source: "local".into(),
            revision: "v1".into(),
            updated_at: at,
            data,
        }
    }

    fn save_flow(r: &mut Repository, a: &Automation) {
        r.put_record(&local(
            &a.id,
            "automation",
            serde_json::to_value(a).unwrap(),
            1,
        ))
        .unwrap();
    }

    fn source_flow(id: &str, name: &str, enabled: bool) -> Automation {
        let mut a: Automation = serde_json::from_value(json!({"name": name})).unwrap();
        a.id = id.into();
        a.enabled = enabled;
        a
    }

    /// A tracking budget flow (needs, wait, set) with a 15-minute limit whose Approve outcome
    /// approves the request.
    fn tracked_flow() -> Automation {
        let mut a: Automation = serde_json::from_value(json!({
            "name": "Budget requests",
            "outcomes": [{"id": "o1", "name": "Approve", "when": "w", "replyInstruction": "r",
                "sendMode": "ask_approval", "approvesRequest": true}],
            "track": {"stages": [
                {"id": "needs", "label": "Needs you", "kind": "needs_us"},
                {"id": "wait", "label": "Waiting", "kind": "waiting"},
                {"id": "set", "label": "Set", "kind": "done"}], "limitMins": 15}
        }))
        .unwrap();
        a.id = "f1".into();
        a.enabled = true;
        a
    }

    fn item(key: &str, stage: &str, since: i64) -> TrackedItem {
        TrackedItem {
            automation_id: "f1".into(),
            conversation_key: key.into(),
            stage_id: stage.into(),
            stage_since: since,
            opened_at: since,
            last_message_at: since,
            last_source_id: format!("src-{key}"),
            title: format!("Title {key}"),
            channel: "mail".into(),
            ..TrackedItem::default()
        }
    }

    fn kept_run(id: &str, flow: &str, started: i64, kept: &[Kept]) -> Record {
        let mut r = local(
            id,
            "automation_run",
            json!({"automationId": flow, "status": "ok", "startedAt": started,
                "kept": serde_json::to_value(kept).unwrap()}),
            started,
        );
        r.source = "automation".into();
        r
    }

    fn section(id: &str, title: &str, source: SectionSource) -> Section {
        Section {
            id: id.into(),
            title: title.into(),
            source,
        }
    }

    fn read(r: BriefRead) -> SectionSource {
        SectionSource::Read { read: r }
    }

    fn flow_src(id: &str) -> SectionSource {
        SectionSource::Flow { flow: id.into() }
    }

    fn briefing(sections: Vec<Section>) -> Automation {
        let mut a = source_flow("brief", "Morning briefing", true);
        a.briefing = Some(Briefing { sections });
        a
    }

    fn line(b: &Block) -> String {
        b.inlines.iter().map(|i| i.text.as_str()).collect()
    }

    fn texts(blocks: &[Block]) -> Vec<String> {
        blocks.iter().map(line).collect()
    }

    fn compose_at(
        r: &Repository,
        w: &Workspace,
        c: &Connection,
        a: &Automation,
        last: Option<&Covered>,
        now: i64,
    ) -> Composed {
        compose(
            r,
            w,
            Some(c),
            a,
            &Window {
                last,
                now,
                tasks: None,
            },
        )
        .unwrap()
    }

    fn ids(c: &Composed, section: &str) -> Vec<String> {
        c.given
            .iter()
            .filter(|(s, _)| s == section)
            .map(|(_, id)| id.clone())
            .collect()
    }

    #[test]
    fn each_item_once_first_section_wins() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, w, c) = repo(dir.path());
        save_flow(&mut r, &source_flow("rel", "Relevant-only channels", true));
        r.put_record(&fyi("m1", BASE - 3600)).unwrap();
        r.put_record(&fyi("m2", BASE - 1800)).unwrap();
        let k = Kept {
            source_key: "chat-message:19:a:p1".into(),
            conversation: "19:a".into(),
            reason: "A new benchmark".into(),
            conversation_key: Some("mail:conv-m1".into()),
            ..Kept::default()
        };
        r.put_record(&kept_run("run1", "rel", BASE - 600, &[k]))
            .unwrap();
        let a = briefing(vec![
            section("relevant", "Relevant", flow_src("rel")),
            section("fyi", "FYI", read(BriefRead::Fyi)),
        ]);
        let got = compose_at(&r, &w, &c, &a, None, BASE);
        assert_eq!(ids(&got, "relevant"), ["chat-message:19:a:p1"]);
        assert_eq!(ids(&got, "fyi"), ["m2"], "m1's thread is placed already");
        let out = texts(&render(&got, None));
        assert_eq!(
            out,
            ["Relevant", "A new benchmark", "FYI", "Ann Lee: Subject m2"]
        );
        let blocks = render(&got, None);
        assert_eq!(
            blocks[3].inlines[0].href.as_deref(),
            Some("https://outlook.example.test/m2"),
            "each line links to its conversation"
        );
    }

    #[test]
    fn task_and_unsynced_kept_lines_link_to_their_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, w, c) = repo(dir.path());
        save_flow(&mut r, &source_flow("rel", "Relevant-only channels", true));
        // The threads are in the Inbox; the kept post itself never synced.
        r.put_record(&fyi("m1", BASE - 3 * DAY)).unwrap();
        r.put_record(&fyi("m2", BASE - 3 * DAY)).unwrap();
        let k = Kept {
            source_key: "chat-message:19:a:p1".into(),
            conversation: "19:a".into(),
            reason: "A new benchmark".into(),
            conversation_key: Some("mail:conv-m1".into()),
            ..Kept::default()
        };
        r.put_record(&kept_run("run1", "rel", BASE - 600, &[k]))
            .unwrap();
        r.put_record(&local(
            "t1",
            "commitment",
            json!({"text": "Answer Ann", "done": false, "due": "2026-11-18",
                "conversationKey": "mail:conv-m2"}),
            BASE - 60,
        ))
        .unwrap();
        r.put_record(&local(
            "t2",
            "commitment",
            json!({"text": "Send the roadmap", "done": false, "due": "2026-11-18"}),
            BASE - 60,
        ))
        .unwrap();
        let a = briefing(vec![
            section("relevant", "Relevant", flow_src("rel")),
            section("tasks", "Tasks due", read(BriefRead::TasksDue)),
        ]);
        let got = compose_at(&r, &w, &c, &a, None, BASE);
        let blocks = render(&got, None);
        assert_eq!(
            texts(&blocks),
            [
                "Relevant",
                "A new benchmark",
                "Tasks due",
                "Answer Ann · due 2026-11-18",
                "Send the roadmap · due 2026-11-18"
            ]
        );
        assert_eq!(
            blocks[3].inlines[0].task_id, None,
            "its conversation link is enough"
        );
        let own = &blocks[4].inlines[0];
        assert_eq!(
            (own.href.as_deref(), own.task_id.as_deref()),
            (None, Some("t2")),
            "a task with no conversation opens the task in the app"
        );
        assert_eq!(
            serde_json::to_value(&blocks[4]).unwrap()["inlines"][0]["taskId"],
            "t2"
        );
        assert!(
            serde_json::to_value(&blocks[1]).unwrap()["inlines"][0]
                .get("taskId")
                .is_none(),
            "lines without a task serialize as before"
        );
        assert_eq!(
            blocks[1].inlines[0].href.as_deref(),
            Some("https://outlook.example.test/m1"),
            "a kept post with no Inbox row links to its thread"
        );
        assert_eq!(
            blocks[3].inlines[0].href.as_deref(),
            Some("https://outlook.example.test/m2"),
            "a task links to its conversation"
        );
    }

    #[test]
    fn task_with_placed_conversation_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, w, c) = repo(dir.path());
        r.put_record(&mail("q1", BASE - 3600, "Can you check this?"))
            .unwrap();
        r.put_record(&local(
            "t1",
            "commitment",
            json!({"text": "Answer Ann", "done": false, "due": "2026-11-18",
                "conversationKey": "mail:conv-q1"}),
            BASE - 60,
        ))
        .unwrap();
        r.put_record(&local(
            "t2",
            "commitment",
            json!({"text": "Send the roadmap", "done": false, "due": "2026-11-18"}),
            BASE - 60,
        ))
        .unwrap();
        let a = briefing(vec![
            section("reply", "Needs reply", read(BriefRead::NeedsReply)),
            section("tasks", "Tasks due", read(BriefRead::TasksDue)),
        ]);
        let got = compose_at(&r, &w, &c, &a, None, BASE);
        assert_eq!(ids(&got, "reply"), ["q1"]);
        assert_eq!(ids(&got, "tasks"), ["t2"]);
        assert_eq!(
            item_key(&got.sections[1].items()[0]),
            "t2",
            "a task is keyed by its id"
        );
    }

    #[test]
    fn empty_sections_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, w, c) = repo(dir.path());
        r.put_record(&fyi("m1", BASE - 3600)).unwrap();
        let a = briefing(vec![
            section("reply", "Needs reply", read(BriefRead::NeedsReply)),
            section("tasks", "Tasks due", read(BriefRead::TasksDue)),
            section("fyi", "FYI", read(BriefRead::Fyi)),
        ]);
        let got = compose_at(&r, &w, &c, &a, None, BASE);
        assert_eq!(got.sections.len(), 1);
        assert_eq!(texts(&render(&got, None)), ["FYI", "Ann Lee: Subject m1"]);
    }

    #[test]
    fn flow_section_needs_us_and_flagged_overdue_first() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, w, c) = repo(dir.path());
        let f = tracked_flow();
        save_flow(&mut r, &f);
        let fresh = TrackedItem {
            needs_us_since: Some(BASE - 60),
            ..item("k-fresh", "needs", BASE - 60)
        };
        let overdue = TrackedItem {
            needs_us_since: Some(BASE - 3 * DAY),
            ..item("k-late", "needs", BASE - 3 * DAY)
        };
        let waiting = item("k-wait", "wait", BASE - 600);
        let quiet = item("k-quiet", "needs", BASE - 40 * DAY);
        let flagged = TrackedItem {
            done_at: Some(BASE - 10 * DAY),
            ..item("k-flag", "set", BASE - 10 * DAY)
        };
        let done_old_cleared = TrackedItem {
            done_at: Some(BASE - 10 * DAY),
            flag_cleared_at: Some(BASE - 9 * DAY),
            ..item("k-old", "set", BASE - 10 * DAY)
        };
        for i in [
            &fresh,
            &overdue,
            &waiting,
            &quiet,
            &flagged,
            &done_old_cleared,
        ] {
            save_tracked(&mut r, &c.id, &w.id, i).unwrap();
        }
        let a = briefing(vec![section("crit", "Critical", flow_src("f1"))]);
        let got = compose_at(&r, &w, &c, &a, None, BASE);
        assert_eq!(ids(&got, "crit"), ["k-late", "k-fresh", "k-flag"]);
        let out = texts(&render(&got, None));
        assert_eq!(out[0], "Critical");
        assert!(out[1].starts_with("Title k-late"), "{out:?}");
        assert!(out[1].contains("overdue"), "{out:?}");
        assert!(!out[2].contains("overdue"), "{out:?}");
        assert!(out[3].contains("Set without your approval"), "{out:?}");
        assert!(!out[1].contains("Set without your approval"));
    }

    #[test]
    fn acted_on_items_repeat_stream_items_only_new() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, w, c) = repo(dir.path());
        save_flow(&mut r, &tracked_flow());
        save_tracked(
            &mut r,
            &c.id,
            &w.id,
            &TrackedItem {
                needs_us_since: Some(BASE - 60),
                ..item("k1", "needs", BASE - 60)
            },
        )
        .unwrap();
        r.put_record(&local(
            "t1",
            "commitment",
            json!({"text": "Send the roadmap", "done": false, "due": "2026-11-18"}),
            BASE - 60,
        ))
        .unwrap();
        r.put_record(&fyi("m1", BASE - 3600)).unwrap();
        let a = briefing(vec![
            section("crit", "Critical", flow_src("f1")),
            section("tasks", "Tasks due", read(BriefRead::TasksDue)),
            section("fyi", "FYI", read(BriefRead::Fyi)),
        ]);
        let first = compose_at(&r, &w, &c, &a, None, BASE);
        assert_eq!(ids(&first, "fyi"), ["m1"]);
        let given = first.given.iter().map(|(_, id)| (id.clone(), BASE - 3600));
        let covered = Covered::of(&json!({"startedAt": BASE,
            "coverage": coverage::record(None, BASE, &["fyi"], &[], given)}));
        r.put_record(&fyi("m2", BASE + 60)).unwrap();
        let next = compose_at(&r, &w, &c, &a, Some(&covered), BASE + 3600);
        assert_eq!(ids(&next, "crit"), ["k1"], "needs us: shown until handled");
        assert_eq!(ids(&next, "tasks"), ["t1"], "due: shown until done");
        assert_eq!(ids(&next, "fyi"), ["m2"], "FYI: only what is new");
    }

    #[test]
    fn off_or_unknown_flow_renders_one_line() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, w, c) = repo(dir.path());
        save_flow(&mut r, &source_flow("budget", "Budget requests", false));
        let a = briefing(vec![
            section("crit", "Critical", flow_src("budget")),
            section("gone", "Clients", flow_src("missing")),
        ]);
        let got = compose_at(&r, &w, &c, &a, None, BASE);
        assert!(got.given.is_empty());
        assert_eq!(
            texts(&render(&got, None)),
            [
                "Critical",
                "Budget requests is off",
                "Clients",
                "A flow is off"
            ]
        );
    }

    #[test]
    fn fyi_cut_ends_with_showing_newest_25() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, w, c) = repo(dir.path());
        for i in 0..26 {
            r.put_record(&fyi(&format!("f{i:02}"), BASE - 600 * (26 - i)))
                .unwrap();
        }
        let a = briefing(vec![section("fyi", "FYI", read(BriefRead::Fyi))]);
        let got = compose_at(&r, &w, &c, &a, None, BASE);
        assert_eq!(ids(&got, "fyi").len(), 25);
        let out = render(&got, None);
        let last = out.last().unwrap();
        assert_eq!(last.kind, BlockKind::Paragraph);
        assert_eq!(line(last), "Showing the newest 25.");
    }

    #[test]
    fn first_run_reads_24h_and_window_capped_7_days() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, w, c) = repo(dir.path());
        r.put_record(&fyi("day", BASE - 23 * 3600)).unwrap();
        r.put_record(&fyi("older", BASE - 25 * 3600)).unwrap();
        let a = briefing(vec![section("fyi", "FYI", read(BriefRead::Fyi))]);
        let first = compose_at(&r, &w, &c, &a, None, BASE);
        assert_eq!(ids(&first, "fyi"), ["day"], "first run: the last 24 hours");
        assert!(
            !texts(&render(&first, None))
                .iter()
                .any(|t| t.starts_with("Showing")),
            "the first-run window is not a cut"
        );

        // The last briefing ran ten days ago: the window is capped at seven days.
        let covered = Covered::of(&json!({"startedAt": BASE - 10 * DAY,
            "coverage": coverage::record(None, BASE - 10 * DAY, &["fyi"], &[], [])}));
        r.put_record(&fyi("week", BASE - 8 * DAY)).unwrap();
        let later = compose_at(&r, &w, &c, &a, Some(&covered), BASE);
        assert_eq!(ids(&later, "fyi"), ["day", "older"]);
        let out = render(&later, None);
        assert_eq!(line(out.last().unwrap()), "Showing the last 7 days.");
    }

    #[test]
    fn chats_section_holds_the_summary_at_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let (mut r, w, c) = repo(dir.path());
        r.put_record(&fyi("m1", BASE - 3600)).unwrap();
        let a = briefing(vec![
            section("chats", "Group chats", read(BriefRead::Chats)),
            section("fyi", "FYI", read(BriefRead::Fyi)),
        ]);
        let got = compose_at(&r, &w, &c, &a, None, BASE);
        assert!(got.chats);
        let summary = Block {
            kind: BlockKind::Paragraph,
            inlines: vec![crate::workspace::markdown::Inline {
                text: "Two threads moved.".into(),
                bold: false,
                italic: false,
                href: None,
                task_id: None,
            }],
        };
        assert_eq!(
            texts(&render(&got, Some(Ok(vec![summary])))),
            [
                "Group chats",
                "Two threads moved.",
                "FYI",
                "Ann Lee: Subject m1"
            ]
        );
        assert_eq!(
            texts(&render(&got, Some(Err(()))))[..2],
            ["Group chats", "Chats summary unavailable"]
        );
    }
}
