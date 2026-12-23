//! What an assistant's tools may do when somebody writes to it.
//!
//! The server builds an assistant together with its helpers, and theirs. Each works with a policy
//! of its own: the one a message brings reaches it only when its author allows that, and an
//! assistant that runs outside CodeMie knows no policy at all. So the weakest of them all is what
//! applies, each is read afresh, and where Connect can't look nothing is promised.
use super::*;
use crate::plugins::services::cas::sha_hex;
use futures_util::future::join_all;
use std::collections::BTreeSet;

/// The most helpers that are read, and how many levels of them.
const HELPERS: usize = 20;
const LEVELS: usize = 3;
/// The most skills that are read.
const MANY_SKILLS: usize = 20;
/// How long an assistant, all its helpers and their skills may take together.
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

    const ALL: [Policy; 3] = [Policy::Auto, Policy::Smart, Policy::Ask];

    /// By the design's word.
    pub fn called(word: &str) -> Option<Policy> {
        Policy::ALL.into_iter().find(|p| p.word() == word)
    }

    fn of(v: &Value) -> Option<Policy> {
        Policy::ALL.into_iter().find(|p| v == p.wire())
    }
}

/// The policy that really applies to a message Connect sends.
#[derive(Clone, Copy)]
pub struct Applied {
    /// The least strict of the assistant and all its helpers. `Auto`: some or all tools run
    /// unasked, whatever a message says. What is sent reaches those that aren't locked, so it is
    /// sent also when this is something else.
    pub policy: Policy,
    /// No message makes all of them stricter than `policy`.
    pub locked: bool,
    /// The strictest policy somebody else set anywhere among them: the server's administrator for
    /// all, or the author of a locked one. `Ask` too when Connect can't look at one of them, or
    /// doesn't know the word. Anything but `Auto` keeps every pause a question to the user.
    pub floor: Policy,
}

/// An assistant and all its helpers, read from the server just now: what they may do when somebody
/// writes to it.
pub struct Tree {
    now: Now,
    helpers: Helpers,
}

impl Tree {
    /// Reads them afresh, as the account of `under`.
    pub async fn read(c: &Codemie, id: &str, under: u64) -> Result<Tree, Fail> {
        let id = api::id(id)?;
        let now = Now::read(c, id, under).await?;
        let helpers = now.helpers(c).await?;
        Ok(Tree { now, helpers })
    }

    /// Its name, or its id when it has none.
    pub fn name(&self) -> String {
        called(&self.now.assistant)
    }

    /// How strict its author wants it.
    pub fn own(&self) -> Policy {
        strictly(own(&self.now.assistant))
    }

    /// What applies when a message is sent with this policy.
    pub fn applied(&self, sent: Policy) -> Applied {
        self.now.applied(&self.helpers, sent)
    }

    /// All that can bring tools, in words for a dialog, first what Connect can't know; and a
    /// fingerprint, which is another one when something in that list comes, goes or is renamed, or
    /// an MCP server is pointed elsewhere, and the same when only the order changes. `skills`:
    /// those a message adds. All of them are read for this.
    pub async fn brings(
        &self,
        c: &Codemie,
        skills: &[String],
    ) -> Result<(Vec<String>, String), Fail> {
        for skill in skills {
            api::id(skill)?;
        }
        let read = self.now.skills(c, &self.helpers, skills).await?;
        Ok(Tools::of(&self.now.assistant, &self.helpers, skills, &read))
    }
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

impl Helpers {
    /// All that is known of them.
    fn all(&self) -> impl Iterator<Item = &Value> {
        self.read.iter().chain(&self.hidden).chain(&self.more)
    }
}

/// The skills that were looked at, by their ids.
#[derive(Default)]
struct Skills {
    read: BTreeMap<String, Value>,
    /// Those the account may not read.
    hidden: HashSet<String>,
    /// There are more than Connect reads.
    more: bool,
}

impl Now {
    /// `id` is checked. `under`: the account to read them as.
    pub(super) async fn read(c: &Codemie, id: &str, under: u64) -> Result<Now, Fail> {
        let until = Instant::now() + TIME;
        let config = Call {
            under: Some(under),
            timeout: TIME,
            ..Call::new(Method::GET, &["v1", "config"])
        };
        let mut now = Now {
            assistant: Value::Null,
            config: Value::Null,
            under,
            until,
        };
        let path = ["v1", ASSISTANTS, "id", id];
        let (assistant, config) = tokio::join!(now.one(c, &path, id), c.json(config));
        (now.assistant, now.config) = (assistant?, config?);
        if !now.config.is_array() {
            return Err(Fail::of("server"));
        }
        Ok(now)
    }

    /// The details of the thing `id` at `path`. `id` is checked.
    async fn one(&self, c: &Codemie, path: &[&str], id: &str) -> Result<Value, Fail> {
        let call = Call {
            under: Some(self.under),
            timeout: self.until.saturating_duration_since(Instant::now()),
            ..Call::new(Method::GET, path)
        };
        let mut v = c.json(call).await?;
        if !v.is_object() {
            return Err(Fail::of("server"));
        }
        v["id"] = json!(id);
        Ok(v)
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
            let read = ids.map(async |id| self.one(c, &["v1", ASSISTANTS, "id", id], id).await);
            let read = join_all(read).await;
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

    /// Reads the skills of the assistant, of its helpers and of a message (`added`), all at once.
    /// Again one that can't be read just now is no answer.
    async fn skills(
        &self,
        c: &Codemie,
        helpers: &Helpers,
        added: &[String],
    ) -> Result<Skills, Fail> {
        let theirs = helpers.all().chain([&self.assistant]).flat_map(skills_of);
        let ids: BTreeSet<&str> = theirs
            .filter_map(|(id, _)| api::id(id?).ok())
            .chain(added.iter().map(String::as_str))
            .collect();
        let mut all = Skills {
            more: ids.len() > MANY_SKILLS,
            ..Skills::default()
        };
        let ids: Vec<&str> = ids.into_iter().take(MANY_SKILLS).collect();
        let read = ids
            .iter()
            .map(async |id| self.one(c, &["v1", SKILLS, id], id).await);
        for (id, read) in ids.iter().zip(join_all(read).await) {
            match read {
                Ok(skill) => {
                    all.read.insert(id.to_string(), skill);
                }
                Err(f) if matches!(f.code, "permission" | "not_found") => {
                    all.hidden.insert(id.to_string());
                }
                Err(f) => return Err(f),
            }
        }
        Ok(all)
    }

    /// What applies to a message that is sent with this policy.
    pub(super) fn applied(&self, helpers: &Helpers, sent: Policy) -> Applied {
        let a = &self.assistant;
        let known = helpers.hidden.is_empty()
            && helpers.more.is_empty()
            && helpers.read.iter().chain([a]).all(is_inside);
        let Some(approvals) = turned_on(&self.config, "features:tool_permissions") else {
            // Nothing ever waits.
            return Applied {
                policy: Policy::Auto,
                locked: !known || is_locked(a),
                floor: Policy::Auto,
            };
        };
        let least = &approvals["settings"]["min_tool_call_policy"];
        let demanded = match known {
            true => strictly(least),
            false => Policy::Ask,
        };
        let locked = helpers.read.iter().chain([a]).filter(|a| is_locked(a));
        let demanded = locked.map(|a| strictly(own(a))).fold(demanded, Policy::max);
        if !known {
            return Applied {
                policy: Policy::Auto,
                locked: true,
                floor: demanded,
            };
        }
        // To hold tools back only a word that Connect knows counts: another may let them all run.
        let floor = Policy::of(least).unwrap_or(Policy::Auto);
        let locked = |a: &Value| {
            let theirs = Policy::of(own(a)).unwrap_or(Policy::Auto);
            is_locked(a).then(|| theirs.max(floor))
        };
        let policy = locked(a).unwrap_or(sent.max(floor));
        // What is sent reaches a helper that isn't locked.
        let weakest = helpers.read.iter().filter_map(locked).min();
        Applied {
            policy: weakest.map_or(policy, |helper| helper.min(policy)),
            locked: is_locked(a) || weakest.is_some_and(|helper| helper < Policy::Ask),
            floor: demanded,
        }
    }
}

/// The policy an assistant's author gave it.
pub(super) fn own(a: &Value) -> &Value {
    &a["tool_permissions"]["tool_call_policy"]
}

/// How strict somebody wants it with this word of the server; `null`: they didn't say. One that
/// Connect doesn't know may be the strictest.
pub fn strictly(word: &Value) -> Policy {
    match Policy::of(word) {
        Some(policy) => policy,
        None if word.is_null() => Policy::Auto,
        None => Policy::Ask,
    }
}

/// The skills an assistant names, by their ids: first those the account can see (`skills`), with
/// their names, then the others (`skill_ids` has all of them).
fn skills_of(a: &Value) -> Vec<(Option<&str>, Option<String>)> {
    let mut met = HashSet::new();
    let shown = items(&a["skills"]).map(|s| (s["id"].as_str(), text(&s["name"])));
    let all = items(&a["skill_ids"]).map(|id| (id.as_str(), None));
    let mut skills: Vec<_> = shown.collect();
    met.extend(skills.iter().map(|(id, _)| *id));
    skills.extend(all.filter(|(id, _)| met.insert(*id)));
    skills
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
    /// The words, each once, and the fingerprint. `added`: the skills a message adds.
    fn of(
        assistant: &Value,
        helpers: &Helpers,
        added: &[String],
        skills: &Skills,
    ) -> (Vec<String>, String) {
        let mut all = Tools::default();
        all.gather(assistant, skills);
        all.gather_skills("a message", &json!({ "skill_ids": added }), skills);
        for helper in &helpers.read {
            all.others.push(format!("{} (assistant)", called(helper)));
            all.gather(helper, skills);
        }
        for (id, skill) in &skills.read {
            all.gather_kits(&format!("skill {id}"), skill);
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
            all.gather_shown(helper, skills);
        }
        if !helpers.more.is_empty() {
            all.unknown
                .push("More helpers than Connect can check".into());
        }
        if skills.more {
            all.unknown
                .push("More skills than Connect can check".into());
        }
        for helper in &helpers.more {
            all.gather_shown(helper, skills);
        }

        all.marks.sort_unstable();
        let mut words = all.unknown;
        words.extend(all.tools);
        words.extend(all.others);
        let mut said = HashSet::new();
        words.retain(|w| said.insert(w.clone()));
        (words, sha_hex(all.marks.join("\n").as_bytes()))
    }

    /// Those of a helper that wasn't read, and of its own: what an answer about another one shows.
    fn gather_shown(&mut self, a: &Value, skills: &Skills) {
        self.gather(a, skills);
        items(&a["nested_assistants"]).for_each(|h| self.gather_shown(h, skills));
        let ids = sorted(items(&a["assistant_ids"]).map(Value::as_str));
        self.marks
            .push(json!([owner(a), "helpers", ids]).to_string());
    }

    /// Those of one assistant.
    fn gather(&mut self, a: &Value, skills: &Skills) {
        let owner = owner(a);
        self.mark(&owner, json!(["type", a["type"].as_str()]));
        self.gather_kits(&owner, a);
        self.gather_skills(&owner, a, skills);
    }

    fn mark(&mut self, owner: &str, what: Value) {
        self.marks.push(json!([owner, what]).to_string());
    }

    /// The toolkits and MCP servers of an assistant or a skill.
    fn gather_kits(&mut self, owner: &str, a: &Value) {
        for kit in items(&a["toolkits"]) {
            let tools = sorted(items(&kit["tools"]).map(|t| t["name"].as_str()));
            self.mark(owner, json!(["kit", kit["toolkit"].as_str(), tools]));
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
            // Where it is, as whom it is asked, and what it may do. Its parts are in one order
            // whichever way they came.
            let parts = [
                "config",
                "use_custom_config",
                "mcp_config_id",
                "mcp_connect_url",
                "command",
                "arguments",
                "integration_alias",
                "allow_user_context",
            ];
            let mut tools: Vec<_> = items(&server["tools"]).map(Value::to_string).collect();
            tools.sort_unstable();
            let place = json!([
                parts.map(|part| &server[part]),
                server["settings"]["id"],
                tools
            ]);
            let place = sha_hex(place.to_string().as_bytes());
            self.mark(owner, json!(["mcp", server["name"].as_str(), place]));
            self.tools.push(match text(&server["name"]) {
                Some(name) => format!("{name} (MCP server)"),
                None => "An MCP server without a name".into(),
            });
        }
    }

    /// The skills an assistant names. What those bring that were read is gathered on its own.
    fn gather_skills(&mut self, owner: &str, a: &Value, skills: &Skills) {
        let named = skills_of(a);
        let shown = items(&a["skills"]).count();
        self.mark(
            owner,
            json!(["skills", sorted(named.iter().map(|(id, _)| *id))]),
        );
        for (i, (id, name)) in named.into_iter().enumerate() {
            let id = id.unwrap_or_default();
            let read = skills.read.get(id);
            let hidden = skills.hidden.contains(id);
            match name.or_else(|| read.and_then(|s| text(&s["name"]))) {
                Some(name) if hidden => {
                    let line = "your account can’t see its tools";
                    self.unknown.push(format!("{name}: {line}"));
                }
                Some(name) => self.others.push(format!("{name} (skill)")),
                None if i < shown || read.is_some() => {
                    self.others.push("A skill without a name".into());
                }
                None => self.unknown.push("A skill your account can’t see".into()),
            }
        }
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
pub(super) mod tests;
