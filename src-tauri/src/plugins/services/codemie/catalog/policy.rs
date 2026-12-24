//! What an assistant's tools may do when somebody writes to it.
//!
//! The server builds an assistant together with its helpers, and theirs. Each works with a policy
//! of its own: the one a message brings reaches it only when its author allows that, and an
//! assistant that runs outside CodeMie, or on a model without tool calls of its own (`models`),
//! knows no policy at all. So the weakest of them all is what applies, each is read afresh, and
//! where Connect can't look nothing is promised.
use super::brings::Brings;
use super::models::{loose, List, Loose};
use super::*;
use std::future::Future;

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

/// What is turned on at the server, read just now for several assistants.
pub struct Ground(Arc<Value>);

impl Ground {
    /// With the list of models, which is kept for all of them.
    pub async fn read(c: &Codemie, under: u64) -> Result<Ground, Fail> {
        let (config, models) = tokio::join!(config(c, under), c.models(None, under, TIME));
        models?;
        config.map(Ground)
    }
}

/// An assistant and all its helpers, read from the server just now. What they may do is known only
/// `with` the models a message and its chat ask for.
pub struct Crew {
    now: Arc<Now>,
    helpers: Helpers,
    models: Arc<List>,
}

/// The same with the models that may run them: what they may do when somebody writes to it.
pub struct Tree {
    now: Arc<Now>,
    helpers: Helpers,
    /// The models on which nothing waits.
    loose: Vec<Loose>,
    /// The server ran a tool that it was told to ask about, so nothing waits there at all.
    unguarded: bool,
}

impl Crew {
    /// Reads them afresh, as the account of `under`.
    pub async fn read(c: &Codemie, id: &str, under: u64) -> Result<Crew, Fail> {
        let now = Now::read(c, api::id(id)?, under).await?;
        Crew::of(c, Arc::new(now)).await
    }

    /// The same for one of several.
    pub async fn on(c: &Codemie, id: &str, under: u64, ground: &Ground) -> Result<Crew, Fail> {
        let config = async { Ok(ground.0.clone()) };
        let now = Now::with(c, api::id(id)?, under, config).await?;
        Crew::of(c, Arc::new(now)).await
    }

    pub(super) async fn of(c: &Codemie, now: Arc<Now>) -> Result<Crew, Fail> {
        let (helpers, models) = tokio::join!(now.helpers(c), c.models(None, now.under, now.left()));
        Ok(Crew {
            helpers: helpers?,
            models: models?,
            now,
        })
    }

    /// With what a message and its chat ask for (`None`: nothing). The server takes the chat's when
    /// the message says nothing, also when an answer goes on after a pause; both count.
    pub async fn with(self, c: &Codemie, picks: [Option<&str>; 2]) -> Result<Tree, Fail> {
        let picks: Vec<&str> = picks.into_iter().flatten().collect();
        let (now, helpers) = (self.now, self.helpers);
        let all: Vec<&Value> = helpers.read.iter().chain([&now.assistant]).collect();
        let loose = loose(c, now.under, now.left(), &self.models, &all, &picks).await?;
        Ok(Tree {
            now,
            helpers,
            loose,
            unguarded: c.held().chats.unguarded,
        })
    }
}

impl Tree {
    /// Its name, or its id.
    pub fn name(&self) -> String {
        let a = &self.now.assistant;
        text(&a["name"]).unwrap_or_else(|| id_of(a).unwrap_or_default().into())
    }

    /// Its body, as the server sent it.
    pub(in super::super) fn assistant(&self) -> &Value {
        &self.now.assistant
    }

    /// What applies when a message is sent without any policy, as the CodeMie CLI does: each of
    /// them goes by its own. A word that Connect doesn't know may let all tools run. `None`: it
    /// can't look at all of them.
    pub(in super::super) fn unsaid(&self) -> Option<Policy> {
        let approvals = turned_on(&self.now.config, "features:tool_permissions");
        let all = || self.helpers.read.iter().chain([&self.now.assistant]);
        let Some(approvals) = approvals.filter(|_| self.waits() && all().all(is_inside)) else {
            return Some(Policy::Auto);
        };
        let known = |word: &Value| Policy::of(word).unwrap_or(Policy::Auto);
        let floor = known(&approvals["settings"]["min_tool_call_policy"]);
        let weakest = all().map(|a| known(own(a)).max(floor)).min()?;
        let whole = self.helpers.hidden.is_empty() && self.helpers.more.is_empty();
        (whole || weakest == Policy::Auto).then_some(weakest)
    }

    /// How strict its author wants it.
    pub fn own(&self) -> Policy {
        strictly(own(&self.now.assistant))
    }

    /// What applies when a message is sent with this policy.
    pub fn applied(&self, sent: Policy) -> Applied {
        self.now.applied(&self.helpers, self.waits(), sent)
    }

    /// Whether no tool is started past all policies, as far as anybody knows.
    fn waits(&self) -> bool {
        self.loose.is_empty() && self.now.quick().is_none() && !self.unguarded
    }

    pub fn is_unguarded(&self) -> bool {
        self.unguarded
    }

    /// Whether a script in the workspace may use the other tools of its assistant. Those calls
    /// never come to a policy: only the start of the script does.
    pub fn has_script_tools(&self) -> bool {
        self.now.may_have("features:workspaceScriptBridge")
    }

    /// All that can bring tools, as lines for a dialog, first what Connect can't know; and a
    /// fingerprint, which is another one when something in that list comes, goes or is renamed, or
    /// an MCP server is pointed elsewhere, or the server may pick tools by itself now; and the same
    /// when only the order changes. `skills`: those a message adds. All of them are read for this.
    pub async fn brings(
        &self,
        c: &Codemie,
        skills: &[String],
    ) -> Result<(Vec<Value>, String), Fail> {
        for skill in skills {
            api::id(skill)?;
        }
        let read = self.now.skills(c, &self.helpers, skills).await?;
        Ok(self.lines(skills, &read))
    }

    fn lines(&self, added: &[String], read: &Skills) -> (Vec<Value>, String) {
        Brings::of(&self.now, &self.helpers, &self.loose, added, read)
    }
}

// ------------------------------------------------------------------ an assistant and its helpers

/// One assistant and what the server has turned on, both read now.
pub(super) struct Now {
    pub(super) assistant: Value,
    config: Arc<Value>,
    /// The account they were read as.
    pub(super) under: u64,
    /// When the time for its helpers is over.
    until: Instant,
}

async fn config(c: &Codemie, under: u64) -> Result<Arc<Value>, Fail> {
    let call = Call {
        under: Some(under),
        timeout: TIME,
        ..Call::new(Method::GET, &["v1", "config"])
    };
    let config = c.json(call).await?;
    match config.is_array() {
        true => Ok(Arc::new(config)),
        false => Err(Fail::of("server")),
    }
}

/// The helpers of an assistant and theirs, each once.
#[derive(Default)]
pub(super) struct Helpers {
    pub read: Vec<Value>,
    /// Those the account may not read, as the one they help shows them.
    pub hidden: Vec<Value>,
    /// Those that are too many or too deep, the same way. What helps them wasn't looked at.
    pub more: Vec<Value>,
}

impl Helpers {
    /// All that is known of them.
    fn all(&self) -> impl Iterator<Item = &Value> {
        self.read.iter().chain(&self.hidden).chain(&self.more)
    }
}

/// The skills that were looked at, by their ids.
#[derive(Default)]
pub(super) struct Skills {
    pub read: BTreeMap<String, Value>,
    /// Those the account may not read.
    pub hidden: HashSet<String>,
    /// There are more than Connect reads.
    pub more: bool,
}

impl Now {
    /// `id` is checked. `under`: the account to read them as.
    pub(super) async fn read(c: &Codemie, id: &str, under: u64) -> Result<Now, Fail> {
        Now::with(c, id, under, config(c, under)).await
    }

    async fn with(
        c: &Codemie,
        id: &str,
        under: u64,
        config: impl Future<Output = Result<Arc<Value>, Fail>>,
    ) -> Result<Now, Fail> {
        let mut now = Now {
            assistant: Value::Null,
            config: Arc::default(),
            under,
            until: Instant::now() + TIME,
        };
        let path = ["v1", ASSISTANTS, "id", id];
        let (assistant, config) = tokio::join!(now.one(c, &path, id), config);
        (now.assistant, now.config) = (assistant?, config?);
        Ok(now)
    }

    /// The time that is left for all of it.
    fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    /// The tool that the server starts with each message, before any model and without asking.
    /// Only the assistant that is written to has one, not its helpers.
    pub(super) fn quick(&self) -> Option<&Value> {
        let own = &self.assistant["hedging_config"];
        Some(own).filter(|own| self.may_have("features:requestHedging") && !own.is_null())
    }

    /// Whether something is turned on that runs tools without asking. Here a doubt is a yes; what
    /// the server doesn't list is off.
    fn may_have(&self, part: &str) -> bool {
        let mut parts = items(&self.config).filter(|c| c["id"] == part);
        parts.any(|c| c["settings"]["enabled"] != json!(false))
    }

    /// The details of the thing `id` at `path`. `id` is checked.
    async fn one(&self, c: &Codemie, path: &[&str], id: &str) -> Result<Value, Fail> {
        let call = Call {
            under: Some(self.under),
            timeout: self.left(),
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
    async fn helpers(&self, c: &Codemie) -> Result<Helpers, Fail> {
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

    /// What applies to a message that is sent with this policy. `waits`: no tool is started past
    /// all policies.
    fn applied(&self, helpers: &Helpers, waits: bool, sent: Policy) -> Applied {
        let a = &self.assistant;
        let known = waits
            && helpers.hidden.is_empty()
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
pub(super) fn skills_of(a: &Value) -> Vec<(Option<&str>, Option<String>)> {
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

/// Whether CodeMie itself runs it, so that its tools can wait at all. The server goes by what is
/// filled in, whatever the type says.
pub(super) fn is_inside(a: &Value) -> bool {
    let empty = |v: &Value| v.is_null() || v == "";
    let parts = [
        ("bedrock", "bedrock_agent_id"),
        ("bedrock_agentcore_runtime", "runtime_arn"),
    ];
    let mut unused = parts.into_iter().map(|(part, field)| match &a[part] {
        Value::Null => true,
        Value::Object(part) => part.get(field).is_none_or(empty),
        _ => false,
    });
    a["type"] == "codemie" && unused.all(|unused| unused)
}

/// Whether it keeps its author's policy, whatever a message says. Anything but a clear no is a yes.
fn is_locked(a: &Value) -> bool {
    let own = &a["tool_permissions"];
    let open = matches!(own["allow_override"], Value::Null | Value::Bool(true));
    !(open && (own.is_null() || own.is_object()))
}

#[cfg(test)]
pub(super) mod tests;
