//! What a chat can be had with: assistants, models, data sources and projects, and the user's
//! favourites.
//!
//! An assistant's body carries the settings of its toolkits and MCP servers, which can hold other
//! people's keys, and the server doesn't mask them all. So every answer here is put together field
//! by field, and of a tool only its name is taken.
use super::*;
use crate::plugins::services::cas::sha_hex;
use std::collections::{BTreeSet, HashSet};
use std::time::Duration;
use tokio::time::Instant;

/// The two kinds of things with cards, as the server's addresses and its favourites name them.
pub(super) const ASSISTANTS: &str = "assistants";
pub(super) const SKILLS: &str = "skills";

/// Cards on a page.
const PAGE: usize = 24;
/// The most assistants asked for by their ids at once.
const IDS: usize = 50;
/// Projects a search answers.
const FOUND: usize = 20;
/// How long the names of the categories are kept.
const KEPT: Duration = Duration::from_secs(5 * 60);
/// How long an answer waits for what only adds to it.
pub(super) const BESIDE: Duration = Duration::from_secs(10);

// ------------------------------------------------------------------ lists, of skills too

/// What narrows a list, checked. All of it is text for the server's filters and nothing else.
pub(super) struct Narrow {
    search: Option<String>,
    project: Option<String>,
    category: Option<String>,
    page: u32,
}

impl Narrow {
    pub fn checked(
        search: Option<String>,
        project: Option<String>,
        category: Option<String>,
        page: Option<u32>,
    ) -> Result<Narrow, Fail> {
        if let Some(category) = &category {
            api::id(category)?;
        }
        Ok(Narrow {
            search: typed(search)?,
            project: project.map(named).transpose()?,
            category,
            page: page.unwrap_or(0),
        })
    }

    /// As the server's `filters`.
    pub fn filters(&self) -> Map<String, Value> {
        let mut filters = Map::new();
        if let Some(search) = &self.search {
            filters.insert("search".into(), json!(search));
        }
        if let Some(project) = &self.project {
            filters.insert("project".into(), json!([project]));
        }
        if let Some(category) = &self.category {
            filters.insert("categories".into(), json!([category]));
        }
        filters
    }

    /// The query for this page of a list with `filters`.
    pub fn query(&self, filters: Map<String, Value>) -> Vec<(&'static str, String)> {
        let mut query = vec![("filters", Value::Object(filters).to_string())];
        query.extend(self.paged());
        query
    }

    fn paged(&self) -> [(&'static str, String); 2] {
        [
            ("page", self.page.to_string()),
            ("per_page", PAGE.to_string()),
        ]
    }
}

/// How a thing of a list becomes a card; `None` when nobody could ask for it.
type Card = fn(&Value, &Beside) -> Option<Value>;

/// One page of cards from `call`.
pub(super) async fn page(
    c: &Codemie,
    kind: &'static str,
    call: Call<'_>,
    narrow: &Narrow,
    card: Card,
) -> Result<Value, Fail> {
    let (v, beside) = tokio::join!(c.json(call), Beside::read(c, kind));
    paged(&v?, &beside, narrow.page, card)
}

/// One page of the user's favourites, which the server lists elsewhere and in its own way.
pub(super) async fn favorites_page(
    c: &Codemie,
    kind: &'static str,
    narrow: &Narrow,
    card: Card,
) -> Result<Value, Fail> {
    let (under, me) = c.me()?;
    let given = [
        ("search", &narrow.search),
        ("project", &narrow.project),
        ("categories", &narrow.category),
    ];
    let mut query: Vec<_> = given
        .into_iter()
        .filter_map(|(name, v)| Some((name, v.clone()?)))
        .collect();
    query.extend(narrow.paged());
    let call = Call {
        query,
        under: Some(under),
        ..Call::new(Method::GET, &["v1", "preferences", &me, "favorites", kind])
    };
    let (v, categories) = tokio::join!(c.json(call), categories(c, kind));
    let beside = Beside {
        categories: categories.unwrap_or_default(),
        favorites: Favorites::All,
    };
    paged(&v?, &beside, narrow.page, card)
}

fn paged(v: &Value, beside: &Beside, page: u32, card: Card) -> Result<Value, Fail> {
    let list = [&v["data"], &v["skills"]]
        .into_iter()
        .find(|l| l.is_array())
        .ok_or_else(|| Fail::of("server"))?;
    // Beside the list, or in an object of its own.
    let counts = if v["pagination"].is_object() {
        &v["pagination"]
    } else {
        v
    };
    Ok(json!({
        "items": items(list).filter_map(|v| card(v, beside)).collect::<Vec<_>>(),
        "page": page,
        "pages": figure(&counts["pages"]),
        "total": figure(&counts["total"]),
    }))
}

/// What a card shows that its list doesn't say. A list comes without what can't be read of it.
pub(super) struct Beside {
    categories: Arc<Vec<Category>>,
    favorites: Favorites,
}

enum Favorites {
    /// The server doesn't say.
    Unknown,
    These(HashSet<String>),
    /// The list is one of favourites.
    All,
}

impl Beside {
    pub async fn read(c: &Codemie, kind: &'static str) -> Beside {
        let favorites = async {
            let (under, me) = c.me()?;
            preferences(c, under, &me).await
        };
        let (categories, favorites) = tokio::join!(categories(c, kind), favorites);
        Beside {
            categories: categories.unwrap_or_default(),
            favorites: favorites.map_or(Favorites::Unknown, |all| {
                let ids = all.get(kind).into_iter().flat_map(items);
                Favorites::These(ids.filter_map(Value::as_str).map(str::to_string).collect())
            }),
        }
    }

    /// Whether the thing is a favourite; `None` when that isn't known.
    pub fn favorite(&self, id: &str) -> Option<bool> {
        match &self.favorites {
            Favorites::Unknown => None,
            Favorites::These(ids) => Some(ids.contains(id)),
            Favorites::All => Some(true),
        }
    }

    /// The names of a thing's categories: lists have their ids, details the whole of them.
    pub fn categories(&self, v: &Value) -> Vec<String> {
        items(&v["categories"])
            .filter_map(|v| match v.as_str() {
                Some(id) => self.categories.iter().find(|c| c.id == id)?.name.clone(),
                None => text(&v["name"]),
            })
            .collect()
    }
}

/// A category of assistants or of skills.
#[derive(serde::Serialize)]
pub(super) struct Category {
    id: String,
    name: Option<String>,
}

pub(super) async fn categories(
    c: &Codemie,
    kind: &'static str,
) -> Result<Arc<Vec<Category>>, Fail> {
    let under = {
        let held = c.held();
        match held.categories.get(kind) {
            Some((at, kept)) if at.elapsed() < KEPT => return Ok(kept.clone()),
            _ => held.generation,
        }
    };
    let call = Call {
        under: Some(under),
        timeout: BESIDE,
        ..Call::new(Method::GET, &["v1", kind, "categories"])
    };
    let v = c.json(call).await?;
    if !v.is_array() {
        return Err(Fail::of("server"));
    }
    let list = items(&v).filter_map(|v| {
        // Assistants have `id` and `name`, skills `value` and `label`.
        let id = v["id"].as_str().or_else(|| v["value"].as_str())?;
        Some(Category {
            id: api::id(id).ok()?.to_string(),
            name: text(&v["name"]).or_else(|| text(&v["label"])),
        })
    });
    let list = Arc::new(list.collect::<Vec<_>>());
    let mut held = c.held();
    if held.generation == under {
        held.categories.insert(kind, (Instant::now(), list.clone()));
    }
    Ok(list)
}

// ------------------------------------------------------------------ favourites

impl Codemie {
    /// The account in use, as its generation, and its user's id on the server.
    fn me(&self) -> Result<(u64, String), Fail> {
        let session = self.session()?;
        let id = api::id(session.account.user.id()).map_err(|_| Fail::of("server"))?;
        Ok((session.generation, id.to_string()))
    }
}

/// The `favorites` of the user's preferences: a list of ids for each kind. Who never wrote any has
/// none.
async fn preferences(c: &Codemie, under: u64, me: &str) -> Result<Map<String, Value>, Fail> {
    let call = Call {
        under: Some(under),
        timeout: BESIDE,
        ..Call::new(Method::GET, &["v1", "preferences", me])
    };
    let mut all = match c.json(call).await {
        Ok(Value::Object(all)) => all,
        Ok(_) => return Err(Fail::of("server")),
        Err(f) if f.code == "not_found" => return Ok(Map::new()),
        Err(f) => return Err(f),
    };
    match all.remove("favorites") {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(favorites)) => Ok(favorites),
        Some(_) => Err(Fail::of("server")),
    }
}

/// Makes `id` a favourite, or not. The server replaces all of `favorites` with what it is sent, so
/// they are read, changed and written back, one call after the other, and nothing is written when
/// they can't be read. What Connect doesn't know in them goes back as it came.
pub(super) async fn mark(c: &Codemie, kind: &str, id: &str, on: bool) -> Result<Value, Fail> {
    let id = api::id(id)?;
    let _alone = c.marking.lock().await;
    let (under, me) = c.me()?;
    let mut all = preferences(c, under, &me).await?;
    for kind in [ASSISTANTS, "workflows", SKILLS] {
        let list = all.entry(kind).or_insert(Value::Null);
        if list.is_null() {
            *list = json!([]);
        }
    }
    let list = all.get_mut(kind).and_then(Value::as_array_mut);
    let list = list.ok_or_else(|| Fail::of("server"))?;
    if list.iter().any(|v| v == id) != on {
        if on {
            list.push(json!(id));
        } else {
            list.retain(|v| v != id);
        }
        let call = Call {
            body: Some(json!({"favorites": all})),
            under: Some(under),
            ..Call::new(Method::PUT, &["v1", "preferences", &me])
        };
        c.json(call).await?;
    }
    Ok(json!({"on": on}))
}

// ------------------------------------------------------------------ assistants

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Scope {
    Project,
    Marketplace,
    Favorites,
    Mine,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Sort {
    Usage,
    Name,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct List {
    scope: Option<Scope>,
    ids: Option<Vec<String>>,
    search: Option<String>,
    project: Option<String>,
    category: Option<String>,
    sort: Option<Sort>,
    page: Option<u32>,
}

/// `assistants.list`.
pub(super) async fn list(c: &Codemie, ask: List) -> Result<Value, Fail> {
    let alone = ask.search.is_none()
        && ask.project.is_none()
        && ask.category.is_none()
        && ask.sort.is_none()
        && ask.page.is_none();
    let scope = match (ask.scope, ask.ids) {
        (None, Some(ids)) if alone => return by_ids(c, ids).await,
        (Some(scope), None) => scope,
        _ => {
            return Err(Fail::new(
                "bad",
                "assistants.list takes a scope with what narrows it, or ids alone",
            ))
        }
    };
    let narrow = Narrow::checked(ask.search, ask.project, ask.category, ask.page)?;
    if ask.sort.is_some() && !matches!(scope, Scope::Marketplace) {
        return Err(Fail::new("bad", "“sort” works in the marketplace only"));
    }
    let scope = match scope {
        Scope::Favorites => return favorites_page(c, ASSISTANTS, &narrow, card).await,
        Scope::Project => "visible_to_user",
        Scope::Marketplace => "marketplace",
        Scope::Mine => "created_by_user",
    };
    // The marketplace refuses a list without `filters`.
    let mut query = narrow.query(narrow.filters());
    if let Some(sort) = ask.sort {
        let (by, order) = match sort {
            Sort::Usage => ("usage", "desc"),
            Sort::Name => ("name", "asc"),
        };
        query.extend([("sort_by", by.into()), ("sort_order", order.into())]);
    }
    page(c, ASSISTANTS, cards(scope, query), &narrow, card).await
}

/// Assistants as short as the server lists them: without their instructions and tools.
fn cards(scope: &str, mut query: Vec<(&'static str, String)>) -> Call<'static> {
    query.extend([("scope", scope.into()), ("minimal_response", "true".into())]);
    Call {
        query,
        ..Call::new(Method::GET, &["v1", ASSISTANTS])
    }
}

/// These assistants, in this order, without those the account can't see.
async fn by_ids(c: &Codemie, ids: Vec<String>) -> Result<Value, Fail> {
    if ids.len() > IDS {
        return Err(Fail::new("bad", format!("At most {IDS} ids at once")));
    }
    let mut asked: Vec<&str> = Vec::new();
    for id in &ids {
        let id = api::id(id)?;
        if !asked.contains(&id) {
            asked.push(id);
        }
    }
    let mut found = Vec::new();
    // An empty list of ids filters nothing: the server would answer everything it has.
    if !asked.is_empty() {
        let query = vec![
            ("filters", json!({"id": asked}).to_string()),
            ("page", "0".into()),
            ("per_page", asked.len().to_string()),
        ];
        let (v, beside) = tokio::join!(c.json(cards("all", query)), Beside::read(c, ASSISTANTS));
        let v = v?;
        if !v["data"].is_array() {
            return Err(Fail::of("server"));
        }
        let named = |id: &str| items(&v["data"]).find(|a| a["id"] == id);
        found.extend(asked.iter().filter_map(|id| card(named(id)?, &beside)));
    }
    Ok(json!({
        "page": 0,
        "pages": usize::from(!found.is_empty()),
        "total": found.len(),
        "items": found,
    }))
}

/// `Assistant` of the design.
fn card(a: &Value, beside: &Beside) -> Option<Value> {
    let id = id_of(a)?;
    Some(json!({
        "id": id,
        "name": text(&a["name"]),
        "about": prose(&a["description"]),
        "project": text(&a["project"]),
        "type": text(&a["type"]),
        "by": text(&a["created_by"]["name"]),
        "users": figure(&a["unique_users_count"]),
        "likes": figure(&a["unique_likes_count"]),
        "copies": figure(&a["clone_count"]),
        "shared": a["shared"].as_bool(),
        "global": a["is_global"].as_bool(),
        "categories": beside.categories(a),
        "favorite": beside.favorite(id),
    }))
}

/// One assistant and what the server has turned on, both read now. `id` is checked.
async fn read(c: &Codemie, id: &str) -> Result<(Value, Value), Fail> {
    let under = Some(c.generation());
    let assistant = Call {
        under,
        ..Call::new(Method::GET, &["v1", ASSISTANTS, "id", id])
    };
    let config = Call {
        under,
        ..Call::new(Method::GET, &["v1", "config"])
    };
    let (assistant, config) = tokio::join!(c.json(assistant), c.json(config));
    let (mut assistant, config) = (assistant?, config?);
    if !assistant.is_object() || !config.is_array() {
        return Err(Fail::of("server"));
    }
    assistant["id"] = json!(id);
    Ok((assistant, config))
}

/// `assistants.get`.
pub(super) async fn get(c: &Codemie, ById { id }: ById) -> Result<Value, Fail> {
    let id = api::id(&id)?;
    let (read, beside) = tokio::join!(read(c, id), Beside::read(c, ASSISTANTS));
    let (a, config) = read?;
    let mut answer = card(&a, &beside).ok_or_else(|| Fail::of("server"))?;
    let kits: Vec<Value> = items(&a["toolkits"])
        .map(|k| (text(&k["toolkit"]), names(&k["tools"], "name")))
        .filter(|(kit, tools)| kit.is_some() || !tools.is_empty())
        .map(|(kit, tools)| json!({"kit": kit, "tools": tools}))
        .collect();
    let sources: Vec<Value> = items(&a["context"])
        .filter_map(|s| Some(json!({"name": text(&s["name"])?, "kind": text(&s["context_type"])})))
        .collect();
    let variables: Vec<Value> = items(&a["prompt_variables"])
        .filter_map(|v| Some(json!({"key": text(&v["key"])?, "about": prose(&v["description"])})))
        .collect();
    let applied = Applied::of(&a, &config);
    // The first of these fields that holds a date.
    let when = |fields: [&str; 2]| fields.iter().find_map(|f| date(&a[*f]));
    let more = json!({
        "instructions": a["system_prompt"].as_str().filter(|t| !t.is_empty()),
        "model": text(&a["effective_llm_model"]).or_else(|| text(&a["llm_model_type"])),
        "starters": items(&a["conversation_starters"]).filter_map(prose).collect::<Vec<_>>(),
        "tools": kits,
        "mcp": mcp_servers(&a),
        "sources": sources,
        "skills": refs(&a["skills"]),
        "helpers": refs(&a["nested_assistants"]),
        "variables": variables,
        "policy": applied.policy.word(),
        "policyLocked": applied.locked,
        "hidesSteps": a["hide_tool_outputs"].as_bool(),
        // The server takes files unless it says that it doesn't.
        "takesFiles": a["file_attachment_enabled"] != json!(false),
        "created": when(["created_date", "date"]),
        "updated": when(["updated_date", "update_date"]),
    });
    if let (Value::Object(answer), Value::Object(more)) = (&mut answer, more) {
        answer.extend(more);
    }
    Ok(answer)
}

// ------------------------------------------------------------------ what its tools may do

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
struct Applied {
    policy: Policy,
    locked: bool,
    floor: Policy,
}

impl Applied {
    fn of(assistant: &Value, config: &Value) -> Applied {
        let own = &assistant["tool_permissions"];
        let locked = own["allow_override"] == json!(false);
        let Some(approvals) = turned_on(config, "features:tool_permissions") else {
            return Applied {
                policy: Policy::Auto,
                locked,
                floor: Policy::Auto,
            };
        };
        // A floor Connect doesn't know can't be counted on.
        let floor =
            Policy::of(&approvals["settings"]["min_tool_call_policy"]).unwrap_or(Policy::Auto);
        let said = &own["tool_call_policy"];
        let policy = match Policy::of(said) {
            // The author's own; one Connect doesn't know may let every tool run.
            own if locked => own.unwrap_or(Policy::Auto),
            // Connect sends one itself, never a weaker one than “smart”.
            Some(own) => own.max(Policy::Smart),
            None if said.is_null() => Policy::Smart,
            None => Policy::Ask,
        };
        Applied {
            policy: policy.max(floor),
            locked,
            floor,
        }
    }
}

/// What an assistant may do when somebody writes to it, read from the server just now.
#[derive(Clone, Debug, PartialEq)]
pub struct AssistantPolicy {
    /// What really applies: the policy Connect sends when nothing stricter is asked for, or the
    /// assistant's own when it is `locked`, or `Auto` when the server has no approvals.
    pub policy: Policy,
    /// The assistant keeps its own policy, whatever a message says.
    pub locked: bool,
    /// The least the server's administrator allows for every assistant.
    pub floor: Policy,
    /// Its name, or its id when it has none.
    pub name: String,
    /// All that can bring tools, in words for a dialog.
    pub tools: Vec<String>,
    /// Another one when something in that list comes, goes or is renamed; the same when only its
    /// order changes.
    pub fingerprint: String,
}

/// Reads an assistant and what its tools may do, afresh each time.
pub async fn policy_of(c: &Codemie, assistant: &str) -> Result<AssistantPolicy, Fail> {
    let id = api::id(assistant)?;
    let (a, config) = read(c, id).await?;
    let applied = Applied::of(&a, &config);
    let mut tools = Tools::default();
    tools.gather("", &a);
    let (tools, fingerprint) = tools.done();
    Ok(AssistantPolicy {
        policy: applied.policy,
        locked: applied.locked,
        floor: applied.floor,
        name: text(&a["name"]).unwrap_or_else(|| id.to_string()),
        tools,
        fingerprint,
    })
}

/// What can bring tools to an answer: in words, and as marks that tell one list from another. A
/// mark holds whole names and ids, never a setting.
#[derive(Default)]
struct Tools {
    /// Kits and MCP servers.
    tools: Vec<String>,
    /// Skills and helpers.
    others: Vec<String>,
    marks: Vec<String>,
}

impl Tools {
    fn mark(&mut self, owner: &str, kind: &str, names: &[&Value]) {
        let names: Vec<_> = names.iter().map(|n| n.as_str()).collect();
        self.marks.push(json!([owner, kind, names]).to_string());
    }

    /// Those of `a`; `owner` is its id when it is a helper.
    fn gather(&mut self, owner: &str, a: &Value) {
        for kit in items(&a["toolkits"]) {
            let name = text(&kit["toolkit"]);
            self.mark(owner, "kit", &[&kit["toolkit"]]);
            let before = self.tools.len();
            for tool in items(&kit["tools"]) {
                self.mark(owner, "tool", &[&kit["toolkit"], &tool["name"]]);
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
            self.mark(owner, "mcp", &[&server["name"]]);
            self.tools.push(match text(&server["name"]) {
                Some(name) => format!("{name} (MCP server)"),
                None => "An MCP server without a name".into(),
            });
        }
        self.beside(owner, "skill", &a["skill_ids"], &a["skills"]);
        let helpers = &a["nested_assistants"];
        self.beside(owner, "assistant", &a["assistant_ids"], helpers);
        for helper in items(helpers) {
            self.gather(helper["id"].as_str().unwrap_or("?"), helper);
        }
    }

    /// Skills or helpers: `list` has those the account can see, `ids` all of them.
    fn beside(&mut self, owner: &str, kind: &str, ids: &Value, list: &Value) {
        let one = if kind == "skill" {
            "A skill"
        } else {
            "An assistant"
        };
        for v in items(list) {
            self.mark(owner, kind, &[&v["id"]]);
            self.others.push(match text(&v["name"]) {
                Some(name) => format!("{name} ({kind})"),
                None => format!("{one} without a name"),
            });
        }
        for id in items(ids).filter(|id| items(list).all(|v| v["id"] != **id)) {
            self.mark(owner, kind, &[id]);
            self.others.push(format!("{one} your account can’t see"));
        }
    }

    /// The words, each once, and the fingerprint.
    fn done(mut self) -> (Vec<String>, String) {
        self.marks.sort_unstable();
        let mut words = self.tools;
        words.extend(self.others);
        let mut said = BTreeSet::new();
        words.retain(|w| said.insert(w.clone()));
        (words, sha_hex(self.marks.join("\n").as_bytes()))
    }
}

// ------------------------------------------------------------------ models, sources, projects

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Models {
    project: Option<String>,
}

/// `models.list`: those a chat can use, of the project when one is named.
pub(super) async fn models(c: &Codemie, ask: Models) -> Result<Value, Fail> {
    let mut query = vec![("include_all", "false".to_string())];
    if let Some(project) = ask.project {
        query.push(("project_id", named(project)?));
    }
    let call = Call {
        query,
        ..Call::new(Method::GET, &["v1", "llm_models"])
    };
    let models = each(&c.json(call).await?, |m| {
        let id = text(&m["base_name"]).filter(|_| m["enabled"] != json!(false))?;
        Some(json!({
            "id": id,
            "name": text(&m["label"]).unwrap_or(id.clone()),
            "default": m["default"] == json!(true),
            "images": m["multimodal"] == json!(true),
        }))
    })?;
    Ok(json!(models))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Sources {
    project: String,
}

/// `sources.list`: the project's data sources that can be used.
pub(super) async fn sources(c: &Codemie, ask: Sources) -> Result<Value, Fail> {
    let call = Call {
        query: vec![
            ("project_name", named(ask.project)?),
            ("completed_only", "true".into()),
        ],
        ..Call::new(Method::GET, &["v1", ASSISTANTS, "context"])
    };
    let sources = each(&c.json(call).await?, |s| {
        Some(json!({
            "id": id_of(s)?,
            "name": text(&s["name"]),
            "kind": text(&s["context_type"]),
        }))
    })?;
    Ok(json!(sources))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Search {
    search: String,
}

/// `projects.search`.
pub(super) async fn projects(c: &Codemie, ask: Search) -> Result<Value, Fail> {
    let mut query = vec![("page", "0".to_string()), ("per_page", FOUND.to_string())];
    if let Some(search) = typed(Some(ask.search))? {
        query.push(("search", search));
    }
    let call = Call {
        query,
        ..Call::new(Method::GET, &["v1", "projects"])
    };
    let mut found = each(&c.json(call).await?["data"], |p| {
        Some(json!({"name": text(&p["name"])?, "title": text(&p["display_name"])}))
    })?;
    found.truncate(FOUND);
    Ok(json!(found))
}

/// Each thing of a list as `one` puts it; no list is no answer.
fn each(list: &Value, one: impl Fn(&Value) -> Option<Value>) -> Result<Vec<Value>, Fail> {
    if !list.is_array() {
        return Err(Fail::of("server"));
    }
    Ok(items(list).filter_map(one).collect())
}

#[cfg(test)]
mod tests;
