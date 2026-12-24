//! What a chat can be had with: assistants, models, data sources and projects, and the user's
//! favourites.
//!
//! An assistant's body carries the settings of its toolkits and MCP servers, which can hold other
//! people's keys, and the server doesn't mask them all. So every answer here is put together field
//! by field, and of a tool only its name is taken.
use super::*;
use futures_util::future::join_all;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;
use tokio::time::Instant;

mod brings;
pub(super) mod models;
mod policy;
pub use brings::{counted, line};
pub use policy::{strictly, Applied, Crew, Ground, Policy, Tree};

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
    let under = c.session()?.generation;
    let call = Call {
        under: Some(under),
        ..call
    };
    let (v, beside) = tokio::join!(c.json(call), Beside::read(c, kind, under));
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
    let (v, categories) = tokio::join!(c.json(call), names_of(c, kind));
    let beside = Beside {
        c,
        under,
        categories,
        favorites: Favorites::All,
    };
    let v = match v {
        // Nobody wrote any yet.
        Err(f) if f.code == "not_found" => json!({"data": [], "pages": 0, "total": 0}),
        v => v?,
    };
    paged(&v, &beside, narrow.page, card)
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
pub(super) struct Beside<'a> {
    c: &'a Codemie,
    /// The account all of it was read as.
    under: u64,
    /// The names by their ids.
    categories: HashMap<String, String>,
    favorites: Favorites,
}

enum Favorites {
    /// The server doesn't say.
    Unknown,
    These(HashSet<String>),
    /// The list is one of favourites.
    All,
}

impl<'a> Beside<'a> {
    pub async fn read(c: &'a Codemie, kind: &'static str, under: u64) -> Beside<'a> {
        let favorites = async {
            let (_, me) = c.me()?;
            preferences(c, under, &me).await
        };
        let (categories, favorites) = tokio::join!(names_of(c, kind), favorites);
        Beside {
            c,
            under,
            categories,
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
                Some(id) => self.categories.get(id).cloned(),
                None => text(&v["name"]),
            })
            .collect()
    }
}

/// The names of the categories; none when they can't be read.
async fn names_of(c: &Codemie, kind: &'static str) -> HashMap<String, String> {
    let all = categories(c, kind).await.unwrap_or_default();
    all.iter()
        .filter_map(|c| Some((c.id.clone(), c.name.clone()?)))
        .collect()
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
    /// The account in use, as its generation, and its user's id on the server. That is whatever the
    /// sign-in provider calls them, an e-mail address too; it enters an address as one part.
    fn me(&self) -> Result<(u64, String), Fail> {
        let session = self.session()?;
        let id = session.account.user.id();
        let fits = !id.is_empty() && cut(id, 200) == id && !id.chars().any(char::is_control);
        fits.then(|| (session.generation, id.to_string()))
            .ok_or_else(|| Fail::of("server"))
    }
}

/// The `favorites` of the user's preferences: a list of ids for each kind. Who never wrote any has
/// none, and only CodeMie's own “not found” says so: what is made of this replaces all there is.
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
        Some(Value::Object(favorites)) => Ok(favorites),
        _ => Err(Fail::of("server")),
    }
}

/// Makes `id` a favourite, or not. The server replaces all of `favorites` with what it is sent, so
/// they are read, changed and written back, one call after the other, and nothing is written when
/// they can't be read. What Connect doesn't know in them goes back as it came. One that waits for
/// its turn stays with the account it was asked for.
pub(super) async fn mark(c: &Codemie, kind: &str, id: &str, on: bool) -> Result<Value, Fail> {
    let id = api::id(id)?;
    let (under, me) = c.me()?;
    let _alone = c.marking.lock().await;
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
    let mut asked = ids
        .iter()
        .map(|id| api::id(id))
        .collect::<Result<Vec<_>, _>>()?;
    let mut met = HashSet::new();
    asked.retain(|id| met.insert(*id));
    let mut found = Vec::new();
    // An empty list of ids filters nothing: the server would answer everything it has.
    if !asked.is_empty() {
        let query = vec![
            ("filters", json!({"id": asked}).to_string()),
            ("page", "0".into()),
            ("per_page", asked.len().to_string()),
        ];
        let under = c.session()?.generation;
        let call = Call {
            under: Some(under),
            ..cards("all", query)
        };
        let (v, beside) = tokio::join!(c.json(call), Beside::read(c, ASSISTANTS, under));
        let v = v?;
        if !v["data"].is_array() {
            return Err(Fail::of("server"));
        }
        let came: HashMap<_, _> = items(&v["data"])
            .filter_map(|a| Some((id_of(a)?, a)))
            .collect();
        found.extend(asked.iter().filter_map(|id| card(came.get(id)?, &beside)));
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
        "icon": beside.c.icon(beside.under, id, a.get("icon_url")),
    }))
}

/// `assistants.get`.
pub(super) async fn get(c: &Codemie, ById { id }: ById) -> Result<Value, Fail> {
    let id = api::id(&id)?;
    let under = c.generation();
    let all = async {
        let now = Arc::new(policy::Now::read(c, id, under).await?);
        let tree = async { Crew::of(c, now.clone()).await?.with(c, [None, None]).await };
        let tree = tree.await;
        Ok((now, tree))
    };
    let (all, beside) = tokio::join!(all, Beside::read(c, ASSISTANTS, under));
    let (now, tree) = all?;
    c.still_under(under)?;
    let a = &now.assistant;
    let mut answer = card(a, &beside).ok_or_else(|| Fail::of("server"))?;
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
    // Nobody knows while its helpers or the models can't be read.
    let sent = strictly(policy::own(a)).max(Policy::Smart);
    let applied = tree.ok().map(|tree| tree.applied(sent));
    // The first of these fields that holds a date.
    let when = |fields: [&str; 2]| fields.iter().find_map(|f| date(&a[*f]));
    let more = json!({
        "instructions": a["system_prompt"].as_str().filter(|t| !t.is_empty()),
        "model": text(&a["effective_llm_model"]).or_else(|| text(&a["llm_model_type"])),
        "starters": items(&a["conversation_starters"]).filter_map(prose).collect::<Vec<_>>(),
        "tools": kits,
        "mcp": mcp_servers(a),
        "sources": sources,
        "skills": refs(&a["skills"]),
        "helpers": c.with_icons(under, &a["nested_assistants"]),
        "variables": variables,
        "policy": applied.map(|a| a.policy.word()),
        "policyLocked": applied.is_some_and(|a| a.locked),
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

// ------------------------------------------------------------------ sources, projects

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
    let search = typed(Some(ask.search))?;
    let mut query = vec![("page", "0".to_string()), ("per_page", FOUND.to_string())];
    query.extend(search.clone().map(|search| ("search", search)));
    let call = Call {
        query,
        ..Call::new(Method::GET, &["v1", "projects"])
    };
    let list = match c.json(call).await {
        // It has no such list when it doesn't manage its users, only each user's own projects.
        Err(f) if f.code == "bad" => {
            let mut user = c.json(Call::new(Method::GET, &["v1", "user"])).await?;
            let mut own = user["projects"].take();
            let search = search.unwrap_or_default().to_lowercase();
            let has = |name: &Value| {
                let name = name.as_str().unwrap_or_default();
                name.to_lowercase().contains(&search)
            };
            if let Some(own) = own.as_array_mut() {
                own.retain(|p| has(&p["name"]) || has(&p["display_name"]));
            }
            own
        }
        found => found?["data"].take(),
    };
    let mut found = each(&list, |p| {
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
