//! What an assistant's tools may do when somebody writes to it.
//!
//! The server builds an assistant together with its helpers, and theirs. Each works with a policy
//! of its own: the one a message brings reaches it only when its author allows that, and an
//! assistant that runs outside CodeMie knows no policy at all. So the weakest of them all is what
//! applies, each is read afresh, and where Connect can't look nothing is promised.
use super::*;
use crate::plugins::services::cas::sha_hex;
use futures_util::future::join_all;

/// The most helpers that are read, and how many levels of them.
const HELPERS: usize = 20;
const LEVELS: usize = 3;
/// How long an assistant and all its helpers may take together.
const TIME: Duration = Duration::from_secs(30);

/// Which tool calls wait for a yes. The later, the stricter.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Policy {
    /// None.
    Auto,
    /// Those the server doesn't know as safe.
    Smart,
    /// All.
    Ask,
}

impl Policy {
    /// The design's word for it.
    pub fn word(self) -> &'static str {
        match self {
            Policy::Auto => "auto",
            Policy::Smart => "smart",
            Policy::Ask => "ask",
        }
    }

    /// The server's.
    pub fn wire(self) -> &'static str {
        match self {
            Policy::Auto => "auto_approve",
            Policy::Smart => "approve_for_me",
            Policy::Ask => "ask_for_approval",
        }
    }

    fn of(v: &Value) -> Option<Policy> {
        [Policy::Auto, Policy::Smart, Policy::Ask]
            .into_iter()
            .find(|p| v == p.wire())
    }
}

/// The policy that really applies to a message Connect sends.
pub(super) struct Applied {
    pub(super) policy: Policy,
    pub(super) locked: bool,
    floor: Policy,
}

/// What an assistant may do when somebody writes to it, read from the server just now.
#[derive(Clone, Debug, PartialEq)]
pub struct AssistantPolicy {
    /// What really applies to the assistant and all its helpers when nothing stricter is asked
    /// for: the least strict of them. `Auto`: some or all tools run unasked, whatever a message
    /// says. Connect sends this also when it is `locked`: it reaches the helpers that aren't.
    pub policy: Policy,
    /// No message makes all of them stricter than `policy`.
    pub locked: bool,
    /// The least the server's administrator allows for every assistant. `Auto` when one of them is
    /// out of its reach.
    pub floor: Policy,
    /// Its name, or its id when it has none.
    pub name: String,
    /// All that can bring tools, in words for a dialog; first what Connect can't know.
    pub tools: Vec<String>,
    /// Another one when something in that list comes, goes or is renamed, or an MCP server is
    /// pointed elsewhere; the same when only the order changes.
    pub fingerprint: String,
}

/// Reads an assistant with its helpers and what their tools may do, afresh each time.
pub async fn policy_of(c: &Codemie, assistant: &str) -> Result<AssistantPolicy, Fail> {
    let now = Now::read(c, api::id(assistant)?).await?;
    let helpers = now.helpers(c).await?;
    let applied = now.applied(&helpers);
    let (tools, fingerprint) = Tools::of(&now.assistant, &helpers);
    Ok(AssistantPolicy {
        policy: applied.policy,
        locked: applied.locked,
        floor: applied.floor,
        name: called(&now.assistant),
        tools,
        fingerprint,
    })
}

// ------------------------------------------------------------------ an assistant and its helpers

/// One assistant and what the server has turned on, both read now.
pub(super) struct Now {
    pub(super) assistant: Value,
    config: Value,
    /// The account they were read as.
    pub(super) under: u64,
    /// When the time for its helpers is over.
    until: Instant,
}

/// The helpers of an assistant and theirs, each once.
#[derive(Default)]
pub(super) struct Helpers {
    read: Vec<Value>,
    /// Those the account may not read, as the one they help shows them.
    hidden: Vec<Value>,
    /// Those that are too many or too deep, the same way. What helps them wasn't looked at.
    more: Vec<Value>,
}

impl Now {
    /// `id` is checked.
    pub(super) async fn read(c: &Codemie, id: &str) -> Result<Now, Fail> {
        let under = c.generation();
        let until = Instant::now() + TIME;
        let config = Call {
            under: Some(under),
            timeout: TIME,
            ..Call::new(Method::GET, &["v1", "config"])
        };
        let (assistant, config) = tokio::join!(details(c, id, under, until), c.json(config));
        let (assistant, config) = (assistant?, config?);
        if !config.is_array() {
            return Err(Fail::of("server"));
        }
        Ok(Now {
            assistant,
            config,
            under,
            until,
        })
    }

    /// Reads the helpers, those of one level at once. When one can't be read just now, that says
    /// nothing about it, so there is no answer.
    pub(super) async fn helpers(&self, c: &Codemie) -> Result<Helpers, Fail> {
        let mut all = Helpers::default();
        let mut met: HashSet<String> = id_of(&self.assistant)
            .map(String::from)
            .into_iter()
            .collect();
        let mut named = helpers_of(&self.assistant);
        for level in 1.. {
            let (mut next, odd): (Vec<_>, Vec<_>) =
                named.into_iter().partition(|h| id_of(h).is_some());
            all.hidden.extend(odd);
            // One that was met before brings nothing new, so a circle ends.
            next.retain(|h| id_of(h).is_some_and(|id| met.insert(id.into())));
            if next.is_empty() {
                break;
            }
            if level > LEVELS || met.len() > 1 + HELPERS {
                all.more = next;
                break;
            }
            let ids = next.iter().filter_map(id_of);
            let read = join_all(ids.map(|id| details(c, id, self.under, self.until))).await;
            named = Vec::new();
            for (helper, read) in next.into_iter().zip(read) {
                match read {
                    Ok(a) => {
                        named.extend(helpers_of(&a));
                        all.read.push(a);
                    }
                    Err(f) if matches!(f.code, "permission" | "not_found") => {
                        all.hidden.push(helper);
                    }
                    Err(f) => return Err(f),
                }
            }
        }
        Ok(all)
    }

    pub(super) fn applied(&self, helpers: &Helpers) -> Applied {
        let a = &self.assistant;
        let known = helpers.hidden.is_empty()
            && helpers.more.is_empty()
            && helpers.read.iter().chain([a]).all(is_inside);
        let approvals = turned_on(&self.config, "features:tool_permissions");
        let (true, Some(approvals)) = (known, approvals) else {
            return Applied {
                policy: Policy::Auto,
                locked: !known || is_locked(a),
                floor: Policy::Auto,
            };
        };
        // A floor Connect doesn't know can't be counted on.
        let floor = Policy::of(&approvals["settings"]["min_tool_call_policy"]);
        let floor = floor.unwrap_or(Policy::Auto);
        let own = |a: &Value| Policy::of(&a["tool_permissions"]["tool_call_policy"]);
        // The author's own; one Connect doesn't know may let every tool run.
        let locked = |a: &Value| is_locked(a).then(|| own(a).unwrap_or(Policy::Auto).max(floor));
        // Connect sends one itself, never a weaker one than “smart”.
        let sent = match own(a) {
            Some(own) => own.max(Policy::Smart),
            None if a["tool_permissions"]["tool_call_policy"].is_null() => Policy::Smart,
            None => Policy::Ask,
        };
        let policy = locked(a).unwrap_or(sent.max(floor));
        // What is sent reaches a helper that isn't locked.
        let weakest = helpers.read.iter().filter_map(locked).min();
        Applied {
            policy: weakest.map_or(policy, |helper| helper.min(policy)),
            locked: is_locked(a) || weakest.is_some_and(|helper| helper < Policy::Ask),
            floor,
        }
    }
}

/// An assistant's details. `id` is checked.
async fn details(c: &Codemie, id: &str, under: u64, until: Instant) -> Result<Value, Fail> {
    let call = Call {
        under: Some(under),
        timeout: until.saturating_duration_since(Instant::now()),
        ..Call::new(Method::GET, &["v1", ASSISTANTS, "id", id])
    };
    let mut a = c.json(call).await?;
    if !a.is_object() {
        return Err(Fail::of("server"));
    }
    a["id"] = json!(id);
    Ok(a)
}

/// The helpers `a` names: with what it shows of those the account can see, else by the id alone.
/// Something there that can't be a helper is one nobody can see.
fn helpers_of(a: &Value) -> Vec<Value> {
    let (shown, ids) = (&a["nested_assistants"], &a["assistant_ids"]);
    let met: HashSet<_> = items(shown).filter_map(|h| h["id"].as_str()).collect();
    let others = items(ids).filter(|id| id.as_str().is_none_or(|id| !met.contains(id)));
    let odd = [shown, ids]
        .into_iter()
        .filter(|l| !l.is_null() && !l.is_array());
    let others = others.map(|id| json!({ "id": id }));
    let odd = odd.map(|_| json!({}));
    items(shown).cloned().chain(others).chain(odd).collect()
}

/// Whether CodeMie itself runs it, so that its tools can wait at all.
fn is_inside(a: &Value) -> bool {
    a["type"] == "codemie"
}

/// Whether it keeps its author's policy, whatever a message says. Anything but a clear no is a yes.
fn is_locked(a: &Value) -> bool {
    let own = &a["tool_permissions"];
    let open = matches!(own["allow_override"], Value::Null | Value::Bool(true));
    !(open && (own.is_null() || own.is_object()))
}

/// Its name, or its id when it has none.
fn called(a: &Value) -> String {
    text(&a["name"])
        .or_else(|| id_of(a).map(String::from))
        .unwrap_or_else(|| "An assistant without a name".into())
}

// ------------------------------------------------------------------ what brings tools

/// What can bring tools to an answer: in words, and as marks that tell one list from another. A
/// mark holds whole names and ids; of a setting only the hash.
#[derive(Default)]
struct Tools {
    /// What nobody can say.
    unknown: Vec<String>,
    /// Kits and MCP servers.
    tools: Vec<String>,
    /// Skills and helpers.
    others: Vec<String>,
    marks: Vec<String>,
}

impl Tools {
    /// The words, each once, and the fingerprint.
    fn of(assistant: &Value, helpers: &Helpers) -> (Vec<String>, String) {
        let mut all = Tools::default();
        all.gather(assistant);
        for helper in &helpers.read {
            all.others.push(format!("{} (assistant)", called(helper)));
            all.gather(helper);
        }
        for a in helpers.read.iter().chain([assistant]) {
            if !is_inside(a) {
                let line = "runs outside CodeMie, its tools aren’t known";
                all.unknown.push(format!("{}: {line}", called(a)));
            }
        }
        for helper in &helpers.hidden {
            all.unknown.push(match text(&helper["name"]) {
                Some(name) => format!("{name}: your account can’t see its tools"),
                None => "An assistant your account can’t see".into(),
            });
            all.gather_shown(helper);
        }
        if !helpers.more.is_empty() {
            all.unknown
                .push("More helpers than Connect can check".into());
        }
        helpers.more.iter().for_each(|h| all.gather_shown(h));

        all.marks.sort_unstable();
        let mut words = all.unknown;
        words.extend(all.tools);
        words.extend(all.others);
        let mut said = HashSet::new();
        words.retain(|w| said.insert(w.clone()));
        (words, sha_hex(all.marks.join("\n").as_bytes()))
    }

    /// Those of a helper that wasn't read, and of its own: what an answer about another one shows.
    fn gather_shown(&mut self, a: &Value) {
        self.gather(a);
        items(&a["nested_assistants"]).for_each(|h| self.gather_shown(h));
        let ids = sorted(items(&a["assistant_ids"]).map(Value::as_str));
        self.marks
            .push(json!([owner(a), "helpers", ids]).to_string());
    }

    /// Those of one assistant.
    fn gather(&mut self, a: &Value) {
        let owner = owner(a);
        let mut mark = |what: Value| self.marks.push(json!([owner, what]).to_string());
        mark(json!(["type", a["type"].as_str()]));
        for kit in items(&a["toolkits"]) {
            let tools = sorted(items(&kit["tools"]).map(|t| t["name"].as_str()));
            mark(json!(["kit", kit["toolkit"].as_str(), tools]));
            let name = text(&kit["toolkit"]);
            let before = self.tools.len();
            for tool in items(&kit["tools"]) {
                self.tools.push(match (&name, text(&tool["name"])) {
                    (Some(kit), Some(tool)) => format!("{kit}: {tool}"),
                    (Some(kit), None) => format!("{kit}: a tool without a name"),
                    (None, Some(tool)) => tool,
                    (None, None) => "A tool without a name".into(),
                });
            }
            if self.tools.len() == before {
                self.tools
                    .push(name.unwrap_or_else(|| "A tool kit without a name".into()));
            }
        }
        for server in items(&a["mcp_servers"]).filter(|m| m["enabled"] != json!(false)) {
            // Where it is. Its parts are in one order whichever way they came.
            let place = [
                "config",
                "mcp_config_id",
                "mcp_connect_url",
                "command",
                "arguments",
            ];
            let place = json!(place.map(|part| &server[part])).to_string();
            mark(json!([
                "mcp",
                server["name"].as_str(),
                sha_hex(place.as_bytes())
            ]));
            self.tools.push(match text(&server["name"]) {
                Some(name) => format!("{name} (MCP server)"),
                None => "An MCP server without a name".into(),
            });
        }
        // `skills` has those the account can see, `skill_ids` all of them.
        let mut shown = HashSet::new();
        for skill in items(&a["skills"]) {
            shown.insert(skill["id"].as_str());
            self.others.push(match text(&skill["name"]) {
                Some(name) => format!("{name} (skill)"),
                None => "A skill without a name".into(),
            });
        }
        for id in items(&a["skill_ids"]).map(Value::as_str) {
            if shown.insert(id) {
                self.others.push("A skill your account can’t see".into());
            }
        }
        mark(json!(["skills", sorted(shown.into_iter())]));
    }
}

/// Whose marks they are, short whatever stands there.
fn owner(a: &Value) -> String {
    let id = || sha_hex(a["id"].to_string().as_bytes());
    id_of(a).map_or_else(id, String::from)
}

fn sorted<'a>(names: impl Iterator<Item = Option<&'a str>>) -> Vec<Option<&'a str>> {
    let mut names: Vec<_> = names.collect();
    names.sort_unstable();
    names
}

#[cfg(test)]
mod tests;
