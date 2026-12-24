//! The setup screen's preview (story `2026-12-23-workflow-clarity`): the conversations a channel
//! tracking workflow would show now, saved or not. Reads each of its channels from Microsoft once
//! and keeps what it read in memory, so an edit is judged without reading again. The posts go
//! through `tracked::replay`, as a sync round builds the live items. Stores nothing.
use super::engine::{me_aliases, personal_account, PERSONAL};
use super::known::{collect_teams_people, TeamsPerson};
use super::rules::{
    conversation_or_id, invalid_at, Automation, ChannelSelector, EventBatch, EventKind, MessageIn,
    Trigger,
};
use super::tracked::{self, Current, MoveTo, StageKind, TrackedItem};
use crate::workspace::{
    graph, models::*, prompts, repository::record_selected, repository::source_available,
    working_hours, Core,
};
use futures_util::{future::BoxFuture, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

/// Channels read from Microsoft at the same time.
const READS_AT_ONCE: usize = 4;
const TEXT_MAX: usize = 400;

/// Team and channel.
type Pair = (String, String);
/// Connection, team and channel.
type PageKey = (String, String, String);

/// What the last reads of the channels answered.
#[derive(Default)]
pub(in crate::workspace) struct Pages {
    read: HashMap<PageKey, Result<Vec<Record>>>,
    /// When Microsoft allows the next read, once it asked for a pause.
    retry_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Channel {
    id: String,
    label: String,
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    Waiting,
    Answered,
    /// Would wait, but the user marked it "Not a client question".
    SetAside,
    /// Another workflow follows it.
    Elsewhere,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Conversation {
    key: String,
    channel: String,
    /// Who wrote the message it waits on (or opened with), and that message.
    by: String,
    text: String,
    url: String,
    /// When its last message came.
    at: i64,
    state: State,
    late: bool,
    waited_mins: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    answered_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tracked_by: Option<String>,
    /// Who answered last without being on the team.
    #[serde(skip_serializing_if = "Option::is_none")]
    ask: Option<TeamsPerson>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct TeamPick {
    user_id: String,
    name: String,
    /// Their mail address, for search and to tell two of one name apart; never matched on.
    address: String,
    /// The previewed channels they replied in within the period.
    channels: usize,
}

/// What the preview needs of the draft: what it watches and how it tracks, switched on. The rest
/// of it may still be unfinished.
fn draft(sent: &Value) -> Result<Automation> {
    let mut a: Automation = serde_json::from_value(json!({
        "id": sent["id"].as_str().unwrap_or(""),
        "name": "Preview",
        "enabled": true,
        "trigger": sent["trigger"],
        "track": sent["track"],
    }))
    .map_err(|_| WorkspaceError::new("validation", "The workflow to preview could not be read."))?;
    a.normalize();
    let channels = matches!(
        a.trigger,
        Trigger::Event {
            event: EventKind::ChannelMessage,
            ..
        }
    );
    if !channels || a.track.is_none() {
        return Err(invalid_at(
            "trigger",
            "Only a workflow that follows Teams channels has a preview.",
        ));
    }
    super::rules::validate(&a)?;
    Ok(a)
}

impl Core {
    /// `automation_preview {automation, refresh}`: see the module. `refresh` reads every channel
    /// again; without it only channels not read yet are.
    pub(in crate::workspace) async fn automation_preview(&self, req: &Request) -> Result<Value> {
        let flow = draft(&req.data["automation"])?;
        let refresh = req.data["refresh"].as_bool() == Some(true);
        let (c, _) = personal_account(&*self.repo()?)?
            .ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft 365 first."))?;
        if !graph::permitted(&c, "channels") {
            return Err(WorkspaceError::new(
                "permission_required",
                "Enable Teams channel read access first.",
            ));
        }
        let selector = ChannelSelector::from_trigger(&flow.trigger);
        let listed = self
            .repo()?
            .record("catalog", "channels", Some(&c.id), None)
            .is_ok();
        if !listed && selector.needs_catalog() {
            if !refresh {
                return Err(WorkspaceError::new(
                    "not_listed",
                    "Your Teams channels are not listed yet.",
                ));
            }
            self.refresh_channel_catalog(&c).await?;
        }
        let (mut channels, pairs) = self.preview_channels(&c, &flow)?;
        // One preview at a time: a second one finds what the first one read.
        let mut pages = self.preview_pages.lock().await;
        self.read_pages(&c, &pairs, refresh, &mut pages).await?;
        let mut posts: Vec<&Record> = Vec::new();
        for ch in channels.iter_mut().filter(|ch| ch.state == "ok") {
            let (team, channel) = ch.id.split_once(':').unwrap_or_default();
            match pages.read.get(&page_key(&c, team, channel)) {
                Some(Ok(records)) => posts.extend(records),
                Some(Err(e)) => {
                    ch.state = "missing";
                    ch.reason = Some(e.code.clone());
                }
                None => ch.state = "missing",
            }
        }
        let paused = channels
            .iter()
            .any(|ch| ch.reason.as_deref() == Some("throttled"));
        let now = now();
        let days = {
            let settings = self.repo()?.settings()?;
            (now - graph::teams_window_start(settings.sync_days, now)) / 86_400
        };
        Ok(json!({
            "days": days,
            "retryAt": pages.retry_at.filter(|_| paused),
            "notChecked": if req.data["automation"]["meaning"].is_null() { vec![] } else { vec!["meaning"] },
            "conversations": self.preview_conversations(&c, &flow, &posts, now)?,
            "people": self.preview_people(&posts, now - days * 86_400)?,
            "channels": channels,
        }))
    }

    /// The channels `flow` names and the pairs to read of them. One that would not be synced, over
    /// the limit or left out of what Connect reads, is missing. A flow that names none has none.
    fn preview_channels(
        &self,
        c: &Connection,
        flow: &Automation,
    ) -> Result<(Vec<Channel>, Vec<Pair>)> {
        let r = self.repo()?;
        let workspace = r.workspace(PERSONAL)?;
        let catalog = r
            .record("catalog", "channels", Some(&c.id), None)
            .map_or(Value::Null, |rec| rec.data);
        let watched = graph::watched_channels_with(&r, &c.id, Some(flow))?;
        let named = ChannelSelector::from_trigger(&flow.trigger)
            .resolve(&graph::catalog_channels(&r, &c.id));
        let mut channels = Vec::new();
        let mut pairs: Vec<Pair> = Vec::new();
        for (team, channel) in named {
            let source = Record {
                kind: "message".into(),
                source: format!("channel:{team}:{channel}"),
                ..empty_record()
            };
            let reason = if !watched.pairs.contains(&(team.clone(), channel.clone())) {
                Some("over_cap")
            } else if !record_selected(&source, &workspace) {
                Some("not_selected")
            } else {
                None
            };
            channels.push(Channel {
                id: format!("{team}:{channel}"),
                label: graph::channel_label(&catalog, &team, &channel),
                state: if reason.is_some() { "missing" } else { "ok" },
                reason: reason.map(String::from),
            });
            if reason.is_none() {
                pairs.push((team, channel));
            }
        }
        Ok((channels, pairs))
    }

    /// Reads the channels of `pairs` that `pages` does not hold, all of them on `refresh`, one
    /// request each. A channel that fails keeps its error; once Microsoft asks for a pause, no
    /// more are started. Only a lost sign-in fails the whole read.
    async fn read_pages(
        &self,
        c: &Connection,
        pairs: &[Pair],
        refresh: bool,
        pages: &mut Pages,
    ) -> Result<()> {
        let (catalog, since, retry_at) = {
            let r = self.repo()?;
            (
                r.record("catalog", "channels", Some(&c.id), None)
                    .map_or(Value::Null, |rec| rec.data),
                graph::teams_window_start(r.settings()?.sync_days, now()),
                r.connection(&c.id)?.retry_at,
            )
        };
        let paused = retry_at.max(pages.retry_at).filter(|at| *at > now());
        pages.retry_at = paused;
        // In a pause nothing can be read again, so what was read stays.
        if refresh && paused.is_none() {
            pages.read.clear();
        }
        if paused.is_none() {
            pages
                .read
                .retain(|_, page| !matches!(page, Err(e) if e.code == "throttled"));
        }
        let stopped: Mutex<Option<WorkspaceError>> =
            Mutex::new(paused.map(|_| {
                WorkspaceError::new("throttled", "Microsoft asked Connect to slow down.")
            }));
        let mut reads: Vec<BoxFuture<'_, (PageKey, Result<Vec<Record>>)>> = Vec::new();
        for (team, channel) in pairs {
            let key = page_key(c, team, channel);
            if pages.read.contains_key(&key) {
                continue;
            }
            let (catalog, stopped) = (&catalog, &stopped);
            reads.push(Box::pin(async move {
                let halted = stopped.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(e) = halted {
                    return (key, Err(e));
                }
                let url = graph::channel_page_url(team, channel);
                let read = self.graph_reads.get(self, c, &url).await;
                let read = read.and_then(|page| match page["value"].as_array() {
                    Some(roots) => Ok(graph::channel_thread_records(
                        c, catalog, team, channel, roots, since,
                    )),
                    None => Err(graph::incomplete_channel_page()),
                });
                if let Err(e) = &read {
                    if matches!(e.code.as_str(), "throttled" | "offline") || lost(e) {
                        let mut stopped = stopped.lock().unwrap_or_else(|e| e.into_inner());
                        stopped.get_or_insert_with(|| e.clone());
                    }
                }
                (key, read)
            }));
        }
        let done: Vec<_> = futures_util::stream::iter(reads)
            .buffer_unordered(READS_AT_ONCE)
            .collect()
            .await;
        let mut failed = None;
        for (key, read) in done {
            match read {
                Err(e) if lost(&e) => {
                    failed.get_or_insert(e);
                }
                read => {
                    if let Err(WorkspaceError {
                        retry_after: Some(secs),
                        ..
                    }) = &read
                    {
                        pages.retry_at = pages.retry_at.max(Some(now() + secs));
                    }
                    pages.read.insert(key, read);
                }
            }
        }
        failed.map_or(Ok(()), Err)
    }

    /// The conversations in `posts` that `flow` would follow: those waiting for us first, the
    /// late ones before the rest and the longest wait before a shorter one.
    fn preview_conversations(
        &self,
        c: &Connection,
        flow: &Automation,
        posts: &[&Record],
        now: i64,
    ) -> Result<Vec<Conversation>> {
        let r = self.repo()?;
        let settings = r.settings()?;
        let flows = std::slice::from_ref(flow);
        let aliases = me_aliases(&r, Some(c), flows)?;
        let batch = EventBatch {
            me_aliases: &aliases,
            ..EventBatch::default()
        };
        let saved: Vec<Automation> = super::engine::load_automations(&r)?
            .into_iter()
            .map(|(_, a)| a)
            .collect();
        let see = Seen {
            before: saved
                .iter()
                .find(|a| a.id == flow.id)
                .and_then(|a| a.track.clone()),
            flow,
            batch,
            move_to: super::approval::ApprovalIndex::load(&r, PERSONAL)?.move_to(flows),
            stored: tracked::list_tracked(&r, &c.id, PERSONAL),
            names: saved.into_iter().map(|a| (a.id, a.name)).collect(),
            hours: settings.working_hours,
            zone: prompts::time_zone(&settings.time_zone),
            now,
        };
        drop(r);
        let mut threads: BTreeMap<String, Vec<MessageIn>> = BTreeMap::new();
        let mut urls: HashMap<&str, &str> = HashMap::new();
        for rec in posts.iter().filter(|rec| source_available(rec)) {
            let m = MessageIn::from_record(rec);
            urls.insert(&rec.id, rec.data["url"].as_str().unwrap_or(""));
            let key = conversation_or_id(&m).to_string();
            threads.entry(key).or_default().push(m);
        }
        let mut out: Vec<Conversation> = threads
            .into_iter()
            .filter_map(|(key, msgs)| see.conversation(key, msgs, &urls))
            .collect();
        out.sort_by(|a, b| {
            (a.state != State::Waiting)
                .cmp(&(b.state != State::Waiting))
                .then(b.late.cmp(&a.late))
                .then(b.waited_mins.cmp(&a.waited_mins))
                .then(b.at.cmp(&a.at))
                .then(a.key.cmp(&b.key))
        });
        Ok(out)
    }

    /// Who can be picked for the team: everyone who wrote in the channels read, then the other
    /// Teams people Connect knows; one entry a person, those who reply in most channels first.
    fn preview_people(&self, posts: &[&Record], since: i64) -> Result<Vec<TeamPick>> {
        let (mail, teams) = self.known_and_teams_people()?;
        let mut names: HashMap<String, String> = HashMap::new();
        let mut replied: HashMap<String, HashSet<&str>> = HashMap::new();
        for rec in posts.iter().filter(|rec| rec.data["isMine"] != true) {
            let Some(id) = rec.data["fromId"].as_str().map(str::trim) else {
                continue;
            };
            if id.is_empty() {
                continue;
            }
            let name = rec.data["from"].as_str().unwrap_or("").trim();
            let known = names.entry(id.to_string()).or_default();
            if known.is_empty() {
                *known = name.to_string();
            }
            let reply = rec.data["replyToId"] != rec.data["providerId"];
            if reply && rec.data["at"].as_i64().unwrap_or(0) >= since {
                replied
                    .entry(id.to_string())
                    .or_default()
                    .insert(&rec.source);
            }
        }
        for p in teams {
            let known = names.entry(p.user_id).or_default();
            if known.is_empty() {
                *known = p.name;
            }
        }
        let same = |name: &str| name.trim().to_lowercase();
        let mut of_name: HashMap<String, usize> = HashMap::new();
        for name in names.values() {
            *of_name.entry(same(name)).or_default() += 1;
        }
        let mut addresses: HashMap<String, Vec<String>> = HashMap::new();
        for p in mail {
            addresses.entry(same(&p.name)).or_default().push(p.address);
        }
        let mut people: Vec<TeamPick> = names
            .into_iter()
            .map(|(user_id, name)| {
                let address = match addresses.get(&same(&name)).map(Vec::as_slice) {
                    Some([one]) if !name.is_empty() && of_name[&same(&name)] == 1 => one.clone(),
                    _ => String::new(),
                };
                TeamPick {
                    channels: replied.get(&user_id).map_or(0, HashSet::len),
                    name: if name.is_empty() {
                        user_id.clone()
                    } else {
                        name
                    },
                    address,
                    user_id,
                }
            })
            .collect();
        people.sort_by(|a, b| {
            b.channels
                .cmp(&a.channels)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.user_id.cmp(&b.user_id))
        });
        Ok(people)
    }
}

/// The sign-in is gone or the account changed: no channel can be read.
fn lost(e: &WorkspaceError) -> bool {
    matches!(e.code.as_str(), "needs_login" | "cancelled")
}

impl Pages {
    /// Who wrote in the channels a preview read for the connection `cid`, me left out.
    pub(super) fn authors(&self, cid: &str) -> Vec<TeamsPerson> {
        let read = self.read.iter().filter(|((c, ..), _)| c == cid);
        collect_teams_people(read.filter_map(|(_, r)| r.as_ref().ok()).flatten())
    }
}

fn page_key(c: &Connection, team: &str, channel: &str) -> PageKey {
    (c.id.clone(), team.into(), channel.into())
}

fn empty_record() -> Record {
    Record {
        id: String::new(),
        kind: String::new(),
        connection_id: None,
        workspace_id: None,
        source: String::new(),
        revision: String::new(),
        updated_at: 0,
        data: Value::Null,
    }
}

/// What a conversation is judged against.
struct Seen<'a> {
    flow: &'a Automation,
    batch: EventBatch<'a>,
    move_to: MoveTo,
    stored: Vec<TrackedItem>,
    /// How the saved workflow tracks: what its marks set aside is not a stage set by hand.
    before: Option<tracked::Track>,
    names: HashMap<String, String>,
    hours: working_hours::WorkingHours,
    zone: chrono_tz::Tz,
    now: i64,
}

impl Seen<'_> {
    fn conversation(
        &self,
        key: String,
        mut msgs: Vec<MessageIn>,
        urls: &HashMap<&str, &str>,
    ) -> Option<Conversation> {
        let track = self.flow.track.as_ref()?;
        let mut item = tracked::replay(self.flow, &self.batch, &mut msgs, &self.move_to)?;
        let stored = self.stored.iter().find(|i| i.conversation_key == key);
        let owner = stored.filter(|i| i.automation_id != self.flow.id);
        let mut marked = track.mark_for(&item).is_some() && item.manual_stage_id.is_some();
        // A stage set by hand holds until someone writes again. One a saved mark set follows the
        // draft's marks instead, and a mark not saved yet moves the item whatever its stage.
        if let Some(i) = stored.filter(|i| {
            i.automation_id == self.flow.id
                && i.manual_stage_id.is_some()
                && i.last_message_at >= item.last_message_at
        }) {
            let saved_mark = self.before.as_ref().and_then(|t| t.mark_for(i));
            let by_mark = saved_mark.is_some_and(|m| i.manual_at == Some(m.at));
            if !by_mark && !(marked && saved_mark.is_none()) {
                item = i.clone();
                marked = false;
            }
        }
        let Current { kind, .. } = tracked::current_stage(&item, Some(self.flow), self.now);
        let state = match (owner, kind) {
            (Some(_), _) => State::Elsewhere,
            (None, _) if marked => State::SetAside,
            (None, StageKind::NeedsUs) => State::Waiting,
            _ => State::Answered,
        };
        let waiting = state == State::Waiting;
        let ours = |m: &MessageIn| m.is_mine || tracked::on_our_side(track, m);
        let opened = msgs.iter().find(|m| m.at == item.opened_at && !ours(m));
        let since = item.needs_us_since.unwrap_or(item.stage_since);
        let asked = msgs
            .iter()
            .find(|m| waiting && m.at == since && !ours(m))
            .or(opened)
            .or(msgs.first())?;
        let last = msgs.last()?;
        let ask = last
            .from_id
            .clone()
            .filter(|id| {
                waiting && !ours(last) && opened.and_then(|m| m.from_id.as_ref()) != Some(id)
            })
            .map(|user_id| TeamsPerson {
                name: last.from_name.clone(),
                user_id,
            });
        let answered_by = msgs
            .iter()
            .rev()
            .find(|m| ours(m))
            .filter(|_| state == State::Answered)
            .map(|m| {
                if m.is_mine {
                    "You".to_string()
                } else {
                    m.from_name.clone()
                }
            });
        let worked = working_hours::spans(
            tracked::hours_in_effect(track, &self.hours),
            self.zone,
            since,
            self.now,
        );
        Some(Conversation {
            channel: asked.title.clone(),
            by: asked.from_name.clone(),
            text: prompts::sanitize_line(&asked.text, TEXT_MAX),
            url: urls.get(asked.id.as_str()).copied().unwrap_or("").into(),
            at: last.at,
            state,
            late: waiting
                && tracked::tracked_deadline(
                    &item,
                    Some(self.flow),
                    &self.hours,
                    self.zone,
                    self.now,
                )
                .is_some_and(|(_, d)| d.due_at <= self.now),
            waited_mins: if waiting {
                worked.iter().map(|(from, to)| to - from).sum::<i64>() / 60
            } else {
                0
            },
            answered_by,
            tracked_by: owner.map(|i| {
                self.names
                    .get(&i.automation_id)
                    .cloned()
                    .unwrap_or_default()
            }),
            ask,
            key,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::workspace::ai::tests::{mutation, ready};
    use crate::workspace::ai_jobs::FakeGraph;
    use std::sync::Arc;

    const ANA: (&str, &str) = ("u-ana", "Ana Client");
    const TOM: (&str, &str) = ("u-tom", "Tom Team");
    const LENA: (&str, &str) = ("u-lena", "Lena Other");
    const ME: (&str, &str) = ("me-1", "Taylor Reed");
    const ASK: &str = "The export page is empty, can you check?";

    /// A signed-in core that lists `n` channels `c1`… of the team `T`, named `Acme 1 support`….
    fn setup(dir: &std::path::Path, n: usize) -> (Arc<Core>, Arc<FakeGraph>) {
        let graph = Arc::new(FakeGraph::default());
        let core = crate::workspace::test_core_with_graph(
            dir,
            Arc::new(FakeRunner::new(vec![])),
            ready(),
            graph.clone(),
        );
        let mut r = core.repo().unwrap();
        r.save_connection(&Connection {
            id: "acct".into(),
            account_key: "acct".into(),
            display_name: "Taylor Reed".into(),
            email: "taylor@example.test".into(),
            user_id: ME.0.into(),
            generation: 1,
            policy_revision: 1,
            scopes: vec!["ChannelMessage.Read.All".into(), "Mail.Read".into()],
            enabled: vec!["channels".into(), "mail".into()],
            status: "connected".into(),
            ..Default::default()
        })
        .unwrap();
        let mut s = r.settings().unwrap();
        s.active_connection = Some("acct".into());
        // Around the clock, so a wait is as long as the time that passed.
        s.working_hours = working_hours::WorkingHours {
            days: (1..=7).collect(),
            start: "00:00".into(),
            end: "23:59".into(),
        };
        r.settings_update(&s).unwrap();
        let mut w = r.workspace(PERSONAL).unwrap();
        w.connection_id = Some("acct".into());
        w.sources = json!({"all": true});
        r.save_workspace(&w).unwrap();
        let values: Vec<Value> = (1..=n)
            .map(|i| {
                json!({"teamId": "T", "teamName": "Client Delivery", "channelId": format!("c{i}"),
                "channelName": format!("Acme {i} support")})
            })
            .collect();
        r.put_record(&Record {
            id: "channels".into(),
            kind: "catalog".into(),
            connection_id: Some("acct".into()),
            source: "catalog".into(),
            updated_at: now(),
            data: json!({"values": values, "teams": [{"id": "T", "name": "Client Delivery"}]}),
            ..empty_record()
        })
        .unwrap();
        drop(r);
        (core, graph)
    }
    fn iso(at: i64) -> String {
        chrono::DateTime::from_timestamp(at, 0)
            .unwrap()
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string()
    }
    fn post(id: &str, from: (&str, &str), text: &str, at: i64) -> Value {
        json!({"id": id, "messageType": "message", "createdDateTime": iso(at),
            "lastModifiedDateTime": iso(at), "body": {"contentType": "text", "content": text},
            "webUrl": format!("https://teams.example.test/{id}"),
            "from": {"user": {"id": from.0, "displayName": from.1}}})
    }
    /// A thread `id` whose posts came ten minutes apart from `start`.
    fn thread(id: &str, start: i64, posts: &[((&str, &str), &str)]) -> Value {
        let posts: Vec<Value> = posts
            .iter()
            .enumerate()
            .map(|(n, (from, text))| {
                let pid = if n == 0 {
                    id.into()
                } else {
                    format!("{id}-{n}")
                };
                post(&pid, *from, text, start + 600 * n as i64)
            })
            .collect();
        let mut root = posts[0].clone();
        root["replies"] = posts[1..].to_vec().into();
        root
    }
    fn answer(graph: &FakeGraph, channel: usize, threads: &[Value]) {
        graph.answer(&url(channel), json!({"value": threads}));
    }
    fn url(channel: usize) -> String {
        graph::channel_page_url("T", &format!("c{channel}"))
    }
    fn flow(team: &[(&str, &str)]) -> Value {
        let team: Vec<Value> = team
            .iter()
            .map(|(id, name)| json!({"name": name, "userId": id}))
            .collect();
        json!({"id": "auto-clients", "name": "Client questions", "enabled": true,
            "trigger": {"kind": "event", "event": "channel_message",
                "channelPatterns": [{"teams": ["T"], "match": "ends_with", "text": "support"}]},
            "prompt": "", "deliver": {},
            "track": {"stages": [
                {"id": "needs", "label": "Needs you", "kind": "needs_us"},
                {"id": "wait", "label": "Waiting", "kind": "waiting"},
                {"id": "done", "label": "Done", "kind": "done"}],
                "limitMins": 120, "ourSide": team}})
    }
    async fn ask(core: &Arc<Core>, automation: &Value, refresh: bool) -> Result<Value> {
        core.request(Request {
            operation_id: None,
            expected_revision: None,
            ..mutation(
                core,
                Operation::AutomationPreview,
                json!({"automation": automation, "refresh": refresh}),
            )
        })
        .await
    }
    fn waiting(answer: &Value) -> Vec<String> {
        answer["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["state"] == "waiting")
            .map(|c| c["key"].as_str().unwrap().to_string())
            .collect()
    }
    fn channel_reads(graph: &FakeGraph) -> usize {
        graph.calls().len()
    }

    /// Two channels as clients use them.
    fn client_channels(graph: &FakeGraph, start: i64) {
        let q = (ANA, ASK);
        answer(
            graph,
            1,
            &[
                thread("open", start, &[q]),
                thread(
                    "thanks",
                    start,
                    &[q, (TOM, "Try again"), (ANA, "Thank you!")],
                ),
                thread("notice", start, &[(TOM, "Maintenance tonight")]),
                thread(
                    "old",
                    start - 30 * 86_400,
                    &[(TOM, "Release notes for November")],
                ),
            ],
        );
        answer(
            graph,
            2,
            &[
                thread("outsider", start + 60, &[q, (LENA, "Same for me")]),
                thread("mine", start, &[q, (ME, "Fixed")]),
                thread("system", start, &[(ANA, "Thanks all")]),
            ],
        );
    }

    #[tokio::test]
    async fn preview_and_live_agree() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 2);
        client_channels(&graph, now() - 4 * 3_600);
        let shown = ask(&core, &flow(&[TOM]), true).await.unwrap();
        assert_eq!(channel_reads(&graph), 2, "one request a channel");
        assert!(core
            .repo()
            .unwrap()
            .provider_records("acct", "message")
            .unwrap()
            .is_empty());

        core.request(mutation(&core, Operation::AutomationSave, flow(&[TOM])))
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        let c = core.repo().unwrap().connection("acct").unwrap();
        let watched = graph::watched_channels_for_connection(&core.repo().unwrap(), "acct")
            .unwrap()
            .pairs;
        let since = iso(graph::teams_window_start(30, now()));
        core.sync_watched_channels(&c, &watched, &since)
            .await
            .unwrap();
        core.automations_after_sync().unwrap();
        let live: std::collections::BTreeSet<String> = {
            let r = core.repo().unwrap();
            let (_, a) = super::super::engine::load_automations(&r)
                .unwrap()
                .remove(0);
            tracked::list_tracked(&r, "acct", PERSONAL)
                .into_iter()
                .filter(|i| tracked::current_stage(i, Some(&a), now()).kind == StageKind::NeedsUs)
                .map(|i| i.conversation_key)
                .collect()
        };
        assert_eq!(live.len(), 2);
        assert_eq!(
            waiting(&shown)
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>(),
            live
        );
        // The same workflow opened again, now on: the same conversations.
        let again = ask(&core, &flow(&[TOM]), true).await.unwrap();
        assert_eq!(waiting(&again), waiting(&shown));
    }

    #[tokio::test]
    async fn edits_do_not_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 2);
        client_channels(&graph, now() - 4 * 3_600);
        let mut one = flow(&[TOM]);
        one["trigger"] = json!({"kind": "event", "event": "channel_message", "channels": ["T:c2"]});
        let first = ask(&core, &one, true).await.unwrap();
        assert_eq!(waiting(&first).len(), 1);
        one["track"]["ourSide"] = json!([{"name": LENA.1, "userId": LENA.0}]);
        let edited = ask(&core, &one, false).await.unwrap();
        assert!(waiting(&edited).is_empty());
        assert_eq!(channel_reads(&graph), 1);
        ask(&core, &flow(&[TOM]), false).await.unwrap();
        assert_eq!(graph.calls(), [url(2), url(1)], "only the new channel");
        ask(&core, &flow(&[TOM]), true).await.unwrap();
        assert_eq!(channel_reads(&graph), 4);
    }

    #[tokio::test]
    async fn a_slowdown_names_the_missing_channels() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 25);
        let start = now() - 4 * 3_600;
        for i in 1..=25 {
            answer(&graph, i, &[thread(&format!("t{i}"), start, &[(ANA, ASK)])]);
        }
        let mut slow = WorkspaceError::new("throttled", "Slow down.");
        slow.retry_after = Some(120);
        graph.fail(&url(10), slow);
        let shown = ask(&core, &flow(&[TOM]), true).await.unwrap();
        let channels = shown["channels"].as_array().unwrap();
        let missing: Vec<&str> = channels
            .iter()
            .filter(|c| c["state"] == "missing")
            .map(|c| {
                assert_eq!(c["reason"], "throttled");
                c["label"].as_str().unwrap()
            })
            .collect();
        assert_eq!(channels.len(), 25);
        assert_eq!(missing.len(), 16);
        assert_eq!(missing[0], "Client Delivery · #Acme 10 support");
        assert_eq!(waiting(&shown).len(), 9, "what was read shows");
        assert_eq!(channel_reads(&graph), 10, "no read is started after it");
        let retry = shown["retryAt"].as_i64().unwrap();
        assert!((now() + 100..=now() + 121).contains(&retry));

        // Read again during the pause: nothing is asked, and what was read stays.
        let again = ask(&core, &flow(&[TOM]), true).await.unwrap();
        assert_eq!(waiting(&again).len(), 9);
        assert_eq!(channel_reads(&graph), 10);

        // Once it is over, the missing ones are read, not the rest.
        core.preview_pages.lock().await.retry_at = Some(now() - 1);
        answer(&graph, 10, &[]);
        let after = ask(&core, &flow(&[TOM]), false).await.unwrap();
        assert_eq!(channel_reads(&graph), 26);
        assert_eq!(waiting(&after).len(), 24);
        assert_eq!(after["retryAt"], Value::Null);
    }

    #[tokio::test]
    async fn one_refused_channel_does_not_hide_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 2);
        client_channels(&graph, now() - 3_600);
        graph.fail(
            &url(1),
            WorkspaceError::new("permission_required", "No access."),
        );
        let shown = ask(&core, &flow(&[TOM]), true).await.unwrap();
        assert_eq!(shown["channels"][0]["state"], "missing");
        assert_eq!(shown["channels"][0]["reason"], "permission_required");
        assert_eq!(shown["channels"][1]["state"], "ok");
        assert_eq!(waiting(&shown).len(), 1);

        // The account's own sign-in is another matter: nothing can be shown.
        graph.fail(&url(1), WorkspaceError::new("needs_login", "Sign in."));
        let e = ask(&core, &flow(&[TOM]), true).await.unwrap_err();
        assert_eq!(e.code, "needs_login");
        let mut c = core.repo().unwrap().connection("acct").unwrap();
        c.enabled.retain(|s| s != "channels");
        core.repo().unwrap().save_connection(&c).unwrap();
        let e = ask(&core, &flow(&[TOM]), true).await.unwrap_err();
        assert_eq!(e.code, "permission_required");
    }

    #[tokio::test]
    async fn channels_connect_does_not_read_are_named() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 52);
        for i in 1..=52 {
            answer(&graph, i, &[]);
        }
        let shown = ask(&core, &flow(&[TOM]), true).await.unwrap();
        let over: Vec<&Value> = shown["channels"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| c["reason"] == "over_cap")
            .collect();
        assert_eq!((over.len(), channel_reads(&graph)), (2, 50));

        let mut w = core.repo().unwrap().workspace(PERSONAL).unwrap();
        w.sources = json!({"channels": ["T:c2"]});
        core.repo().unwrap().save_workspace(&w).unwrap();
        let shown = ask(&core, &flow(&[TOM]), false).await.unwrap();
        assert_eq!(shown["channels"][0]["reason"], "not_selected");
        assert_eq!(shown["channels"][1]["state"], "ok");

        let mut none = flow(&[TOM]);
        none["trigger"] = json!({"kind": "event", "event": "channel_message"});
        let shown = ask(&core, &none, false).await.unwrap();
        assert_eq!(shown["channels"], json!([]));
        assert_eq!(shown["conversations"], json!([]));
    }

    #[tokio::test]
    async fn a_channel_only_writer_is_offered() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 2);
        client_channels(&graph, now() - 3_600);
        {
            let mut r = core.repo().unwrap();
            let mail = |id: &str, name: &str, address: &str| Record {
                id: id.into(),
                kind: "message".into(),
                connection_id: Some("acct".into()),
                source: "mail:inbox".into(),
                revision: "v1".into(),
                data: json!({"channel": "mail", "from": name, "fromAddress": address, "to": [],
                    "at": 1, "text": "Hello"}),
                ..empty_record()
            };
            r.put_record(&mail("m1", "tom team", "tom@example.test"))
                .unwrap();
            r.put_record(&mail("m2", "Ana Client", "ana@one.example.test"))
                .unwrap();
            r.put_record(&mail("m3", "Ana Client", "ana@two.example.test"))
                .unwrap();
        }
        let shown = ask(&core, &flow(&[]), true).await.unwrap();
        assert_eq!(
            shown["people"],
            json!([
                {"userId": LENA.0, "name": LENA.1, "address": "", "channels": 1},
                {"userId": TOM.0, "name": TOM.1, "address": "tom@example.test", "channels": 1},
                {"userId": ANA.0, "name": ANA.1, "address": "", "channels": 1},
            ])
            .as_array()
            .map(|people| {
                let mut people = people.clone();
                people.sort_by_key(|p| p["name"].as_str().unwrap().to_string());
                Value::Array(people)
            })
            .unwrap(),
            "by name when they reply in as many channels; me never"
        );
    }

    #[tokio::test]
    async fn an_outsider_reply_asks() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 2);
        client_channels(&graph, now() - 3_600);
        let shown = ask(&core, &flow(&[TOM]), true).await.unwrap();
        let of = |name: &str| {
            shown["conversations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["key"].as_str().unwrap().ends_with(name))
                .unwrap_or_else(|| panic!("{name} is not shown"))
                .clone()
        };
        let c = of(":outsider");
        assert_eq!(c["ask"], json!({"userId": LENA.0, "name": LENA.1}));
        assert_eq!((&c["by"], &c["text"]), (&json!(ANA.1), &json!(ASK)));
        assert_eq!(c["url"], "https://teams.example.test/outsider");
        assert_eq!(of(":open")["ask"], Value::Null, "nobody else wrote there");
        assert_eq!(of(":thanks")["answeredBy"], TOM.1);
        assert_eq!(of(":mine")["answeredBy"], "You");
        assert!(shown["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| !c["key"].as_str().unwrap().ends_with(":notice")));
    }

    #[tokio::test]
    async fn late_ones_come_first() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 1);
        let hours = |n: i64| now() - n * 3_600;
        answer(
            &graph,
            1,
            &[
                thread("fresh", hours(1), &[(ANA, ASK)]),
                thread("later", hours(3), &[(ANA, ASK)]),
                thread("latest", hours(9), &[(ANA, ASK)]),
                thread("done", hours(20), &[(ANA, ASK), (TOM, "It is back")]),
            ],
        );
        let shown = ask(&core, &flow(&[TOM]), true).await.unwrap();
        let rows: Vec<(String, bool)> = shown["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                let key = c["key"].as_str().unwrap();
                (
                    key.rsplit(':').next().unwrap().to_string(),
                    c["late"] == true,
                )
            })
            .collect();
        let want = [
            ("latest", true),
            ("later", true),
            ("fresh", false),
            ("done", false),
        ];
        assert_eq!(rows, want.map(|(k, l)| (k.to_string(), l)));
        let waited = shown["conversations"][0]["waitedMins"].as_i64().unwrap();
        assert!((538..=541).contains(&waited), "{waited}");
    }

    #[tokio::test]
    async fn a_stage_set_by_hand_and_another_workflow_are_respected() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 1);
        let start = now() - 3_600;
        let key = |name: &str| format!("chat:channel:T:c1:{name}");
        answer(
            &graph,
            1,
            &[
                thread("moved", start, &[(ANA, ASK)]),
                thread("again", start, &[(ANA, ASK), (ANA, "Any news?")]),
                thread("other", start, &[(ANA, ASK)]),
            ],
        );
        let mut other = flow(&[]);
        other["id"] = "auto-other".into();
        other["name"] = "Escalations".into();
        core.request(mutation(&core, Operation::AutomationSave, other))
            .await
            .unwrap();
        {
            let mut r = core.repo().unwrap();
            let item = |name: &str, owner: &str, manual: Option<&str>| TrackedItem {
                automation_id: owner.into(),
                conversation_key: key(name),
                stage_id: "needs".into(),
                opened_at: start,
                last_message_at: start,
                manual_stage_id: manual.map(String::from),
                ..Default::default()
            };
            for i in [
                item("moved", "auto-clients", Some("done")),
                item("again", "auto-clients", Some("done")),
                item("other", "auto-other", None),
            ] {
                tracked::save_tracked(&mut r, "acct", PERSONAL, &i).unwrap();
            }
        }
        let shown = ask(&core, &flow(&[TOM]), true).await.unwrap();
        assert_eq!(waiting(&shown), [key("again")]);
        let other = shown["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["key"] == key("other"))
            .unwrap();
        assert_eq!(other["state"], "elsewhere");
        assert_eq!(other["trackedBy"], "Escalations");
    }

    #[tokio::test]
    async fn not_a_client_question_before_and_after_a_save() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 1);
        let start = now() - 3_600;
        answer(&graph, 1, &[thread("chat", start, &[(ANA, "Lunch?")])]);
        let state = |shown: &Value| shown["conversations"][0]["state"].clone();
        let shown = ask(&core, &flow(&[TOM]), true).await.unwrap();
        assert_eq!(state(&shown), "waiting");
        let (key, at) = (
            &shown["conversations"][0]["key"],
            &shown["conversations"][0]["at"],
        );
        let mut marked = flow(&[TOM]);
        marked["track"]["setAside"] = json!([{"conversation": key, "at": at}]);
        let shown = ask(&core, &marked, false).await.unwrap();
        assert_eq!(state(&shown), "set_aside");

        // Saved and followed live, then undone in the draft: it waits again before that save.
        let mut item = TrackedItem {
            automation_id: "auto-clients".into(),
            conversation_key: key.as_str().unwrap().into(),
            stage_id: "needs".into(),
            opened_at: start,
            last_message_at: at.as_i64().unwrap(),
            ..Default::default()
        };
        core.request(mutation(&core, Operation::AutomationSave, marked.clone()))
            .await
            .unwrap();
        item.manual_stage_id = Some("done".into());
        item.manual_at = at.as_i64();
        tracked::save_tracked(&mut core.repo().unwrap(), "acct", PERSONAL, &item).unwrap();
        let shown = ask(&core, &marked, false).await.unwrap();
        assert_eq!(state(&shown), "set_aside");
        let shown = ask(&core, &flow(&[TOM]), false).await.unwrap();
        assert_eq!(state(&shown), "waiting");

        // Moved back by hand since: the saved mark no longer holds it.
        item.manual_stage_id = Some("needs".into());
        item.manual_at = Some(now());
        tracked::save_tracked(&mut core.repo().unwrap(), "acct", PERSONAL, &item).unwrap();
        let shown = ask(&core, &marked, false).await.unwrap();
        assert_eq!(state(&shown), "waiting");

        // A new message brings it back.
        let asked = [(ANA, "Lunch?"), (ANA, "And is the export down?")];
        answer(&graph, 1, &[thread("chat", start, &asked)]);
        let shown = ask(&core, &marked, true).await.unwrap();
        assert_eq!(state(&shown), "waiting");
    }

    #[tokio::test]
    async fn an_unfinished_draft_is_previewed_and_other_kinds_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 2);
        client_channels(&graph, now() - 3_600);
        let mut unnamed = flow(&[TOM]);
        unnamed["name"] = "".into();
        unnamed["id"] = "".into();
        unnamed["meaning"] = json!({"description": "asks for a refund"});
        let shown = ask(&core, &unnamed, true).await.unwrap();
        assert_eq!(waiting(&shown).len(), 2);
        assert_eq!(shown["notChecked"], json!(["meaning"]));
        let mut mail = flow(&[TOM]);
        mail["trigger"] = json!({"kind": "event", "event": "mail_from", "senders": ["a@b.test"]});
        let e = ask(&core, &mail, true).await.unwrap_err();
        assert_eq!(e.code, "validation");
    }

    /// The answer the setup screen and the browser mock read. Regenerate with
    /// `UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixture`.
    #[tokio::test]
    async fn contract_fixture_automation_preview() {
        let dir = tempfile::tempdir().unwrap();
        let (core, graph) = setup(dir.path(), 3);
        client_channels(&graph, now() - 4 * 3_600);
        graph.fail(
            &url(3),
            WorkspaceError::new("permission_required", "No access."),
        );
        let mut shown = ask(&core, &flow(&[TOM]), true).await.unwrap();
        // What varies per run is pinned.
        for (n, c) in shown["conversations"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            c["at"] = (1_796_000_000 - 60 * n as i64).into();
            if c["state"] == "waiting" {
                c["waitedMins"] = (240 - n as i64).into();
            }
        }
        crate::plugins::testkit::contract_fixture("automation-preview.json", &shown);
    }
}
