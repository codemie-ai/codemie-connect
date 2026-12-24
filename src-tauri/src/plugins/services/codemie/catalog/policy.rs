//! What an assistant's tools may do when somebody writes to it.
//!
//! The server builds an assistant together with its helpers, and theirs. Each works with a policy
//! of its own: the one a message brings reaches it only when its author allows that, and an
//! assistant that runs outside CodeMie, or on a model without tool calls of its own (`models`),
//! knows no policy at all. So the weakest of them all is what applies, each is read afresh, and
//! where Connect can't look nothing is promised.
use super::models::{is_loose, List};
use super::*;
use std::future::Future;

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
    models: Arc<List>,
    /// One of the models that may run them is one on which nothing waits.
    loose: bool,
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
        let mut tree = Tree {
            now: self.now,
            helpers: self.helpers,
            models: self.models,
            loose: true,
            unguarded: c.held().chats.tools.is_unguarded(),
        };
        tree.loose = tree.is_loose(c, &picks).await?;
        Ok(tree)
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
        (!self.helpers.others || weakest == Policy::Auto).then_some(weakest)
    }

    /// How strict its author wants it.
    pub fn own(&self) -> Policy {
        strictly(own(&self.now.assistant))
    }

    /// What applies when a message is sent with this policy.
    pub fn applied(&self, sent: Policy) -> Applied {
        self.now.applied(&self.helpers, self.waits(), sent)
    }

    /// Whether every tool waits when each is to be asked about: by all that the server says, also
    /// when it ran one all the same.
    pub fn asks_for_all(&self) -> bool {
        self.asked(self.loose) == Policy::Ask
    }

    /// Whether fewer tools wait with this model of a message than with the assistant's own, when
    /// each is to be asked about.
    pub async fn is_loosened(&self, c: &Codemie, model: &str) -> Result<bool, Fail> {
        if self.asks_for_all() {
            return Ok(false);
        }
        let own = self.asked(self.is_loose(c, &[]).await?);
        Ok(self.asked(self.is_loose(c, &[model]).await?) < own)
    }

    /// What applies when each tool is to be asked about, by all that the server says. `loose`:
    /// nothing waits on one of the models.
    fn asked(&self, loose: bool) -> Policy {
        let waits = !loose && !self.now.is_quick();
        self.now.applied(&self.helpers, waits, Policy::Ask).policy
    }

    /// Whether nothing waits on one of the models that may run them when a message or its chat asks
    /// for `picks`.
    async fn is_loose(&self, c: &Codemie, picks: &[&str]) -> Result<bool, Fail> {
        let (now, helpers) = (&self.now, &self.helpers);
        let all: Vec<&Value> = helpers.read.iter().chain([&now.assistant]).collect();
        is_loose(c, now.under, now.left(), &self.models, &all, picks).await
    }

    /// Whether no tool is started past all policies, as far as anybody knows.
    fn waits(&self) -> bool {
        !self.loose && !self.now.is_quick() && !self.unguarded
    }

    /// Whether a script in the workspace may use the other tools of its assistant. Those calls
    /// never come to a policy: only the start of the script does.
    pub fn has_script_tools(&self) -> bool {
        self.now.may_have("features:workspaceScriptBridge")
    }
}

// ------------------------------------------------------------------ an assistant and its helpers

/// One assistant and what the server has turned on, both read now.
pub(super) struct Now {
    pub(super) assistant: Value,
    config: Arc<Value>,
    /// The account they were read as.
    under: u64,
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
struct Helpers {
    read: Vec<Value>,
    /// There are others. The account may not read them, or they are too many or too deep.
    others: bool,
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
        let (assistant, config) = tokio::join!(now.one(c, id), config);
        (now.assistant, now.config) = (assistant?, config?);
        Ok(now)
    }

    /// The time that is left for all of it.
    fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    /// Whether the server starts a tool with each message, before any model and without asking.
    /// Only the assistant that is written to has one, not its helpers.
    fn is_quick(&self) -> bool {
        self.may_have("features:requestHedging") && !self.assistant["hedging_config"].is_null()
    }

    /// Whether something is turned on that runs tools without asking. Here a doubt is a yes; what
    /// the server doesn't list is off.
    fn may_have(&self, part: &str) -> bool {
        let mut parts = items(&self.config).filter(|c| c["id"] == part);
        parts.any(|c| c["settings"]["enabled"] != json!(false))
    }

    /// The details of an assistant. `id` is checked.
    async fn one(&self, c: &Codemie, id: &str) -> Result<Value, Fail> {
        let call = Call {
            under: Some(self.under),
            timeout: self.left(),
            ..Call::new(Method::GET, &["v1", ASSISTANTS, "id", id])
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
            all.others |= named.contains(&None);
            // One that was met before brings nothing new, so a circle ends.
            let mut next: Vec<String> = named.into_iter().flatten().collect();
            next.retain(|id| met.insert(id.clone()));
            if next.is_empty() {
                break;
            }
            if level > LEVELS || met.len() > 1 + HELPERS {
                all.others = true;
                break;
            }
            let read = next.iter().map(async |id| self.one(c, id).await);
            let read = join_all(read).await;
            named = Vec::new();
            for read in read {
                match read {
                    Ok(a) => {
                        named.extend(helpers_of(&a));
                        all.read.push(a);
                    }
                    Err(f) if matches!(f.code, "permission" | "not_found") => all.others = true,
                    Err(f) => return Err(f),
                }
            }
        }
        Ok(all)
    }

    /// What applies to a message that is sent with this policy. `waits`: no tool is started past
    /// all policies.
    fn applied(&self, helpers: &Helpers, waits: bool, sent: Policy) -> Applied {
        let a = &self.assistant;
        let known = waits && !helpers.others && helpers.read.iter().chain([a]).all(is_inside);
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

/// The ids of the helpers `a` names. `None`: something there that can't be a helper is one nobody
/// can see.
fn helpers_of(a: &Value) -> Vec<Option<String>> {
    let (shown, ids) = (&a["nested_assistants"], &a["assistant_ids"]);
    let named = items(ids).map(|id| id.as_str().filter(|id| api::id(id).is_ok()));
    let odd = [shown, ids].into_iter();
    let odd = odd.filter(|l| !l.is_null() && !l.is_array());
    let all = items(shown).map(id_of).chain(named);
    let all = all.chain(odd.map(|_| None));
    all.map(|id| id.map(String::from)).collect()
}

/// Whether CodeMie itself runs it, so that its tools can wait at all. The server goes by what is
/// filled in, whatever the type says.
fn is_inside(a: &Value) -> bool {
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
