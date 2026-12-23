//! The server's models, and on which of them tools wait at all.
//!
//! On a model that can't call tools by itself the server runs an assistant in another way, which
//! asks nobody: what a message, an author or the server itself wants there makes no difference. So
//! every model that may give an answer has to be one Connect knows and knows to wait. A router
//! picks one of several for each message, and counts by all of them.
use super::*;

/// How long a list is good, and how many projects' lists are kept.
const FRESH: Duration = Duration::from_secs(60);
const PROJECTS: usize = 50;

/// The lists of the account in use: all models, with the default of a project, or with the server's
/// own (`None`). With the time their reading began.
#[derive(Default)]
pub(in super::super) struct Kept(HashMap<Option<String>, (Instant, Arc<List>)>);

/// One model that may give an answer.
struct Model {
    label: Option<String>,
    waits: bool,
}

#[derive(Default)]
pub(super) struct List {
    /// By each name that stands for it.
    all: HashMap<String, Model>,
    /// Those that take the place of one that can't be used.
    defaults: Vec<String>,
    /// Those that nobody can pick any more. One can still be the default of a project, which no
    /// list says.
    retired: Vec<String>,
}

impl List {
    fn of(v: &Value) -> Result<List, Fail> {
        if !v.is_array() {
            return Err(Fail::of("server"));
        }
        let mut list = List::default();
        let (routers, models): (Vec<_>, Vec<_>) = items(v).partition(|m| !is_no(&m["is_router"]));
        for m in models {
            list.add(m, is_no(&m["react_agent"]));
        }
        // One that picks another router isn't followed any further.
        let known: Vec<bool> = routers.iter().map(|r| list.routes_well(r)).collect();
        for (r, waits) in routers.iter().zip(known) {
            list.add(r, waits);
        }
        let named = |m: &Value| m["base_name"].as_str().map(String::from);
        let is_default = |m: &&Value| {
            let of = items(&m["default_for_categories"]).any(|c| c == "global");
            of || m["default"] == json!(true)
        };
        list.defaults = items(v).filter(is_default).filter_map(named).collect();
        // One that is turned off isn't among them: the server takes another one instead.
        let known = [json!(null), json!("enabled"), json!("disabled")];
        let retired = items(v).filter(|m| !known.contains(&m["status"]));
        list.retired = retired.filter_map(named).collect();
        if list.defaults.is_empty() {
            let first = items(v).find(|m| m["enabled"] != json!(false));
            list.defaults.extend(first.and_then(named));
        }
        Ok(list)
    }

    fn add(&mut self, m: &Value, waits: bool) {
        for name in ["base_name", "deployment_name"] {
            let Some(name) = m[name].as_str() else {
                continue;
            };
            let model = self.all.entry(name.into()).or_insert_with(|| Model {
                label: text(&m["label"]),
                waits: true,
            });
            // Two with one name: nobody can say which it is.
            model.waits &= waits;
        }
    }

    /// Whether tools wait on each model a router picks from, and it is one that can call them.
    fn routes_well(&self, router: &Value) -> bool {
        let tiers = router["tiers"].as_object();
        let mut picks = tiers.into_iter().flat_map(|t| t.values()).peekable();
        let calls =
            router["router_type"] == "switchyard" || router["supports_tools"] == json!(true);
        calls
            && picks.peek().is_some()
            && picks.all(|tier| tier["model"].as_str().is_some_and(|m| self.waits(m)))
    }

    /// An unknown one may do anything.
    fn waits(&self, name: &str) -> bool {
        self.all.get(name).is_some_and(|m| m.waits)
    }
}

/// Said to be not so, or not said at all.
fn is_no(v: &Value) -> bool {
    matches!(v, Value::Null | Value::Bool(false))
}

/// A model on which nothing waits.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Loose {
    /// The server's name for it; `None`: it said something that is no name.
    pub id: Option<String>,
    pub label: Option<String>,
}

impl Codemie {
    /// The models of the server as the account of `under`, read a minute ago at the most.
    pub(super) async fn models(
        &self,
        project: Option<&str>,
        under: u64,
        timeout: Duration,
    ) -> Result<Arc<List>, Fail> {
        let key = project.map(String::from);
        {
            let held = self.held();
            let kept = held.models.0.get(&key);
            if let Some((at, list)) = kept.filter(|_| held.generation == under) {
                if at.elapsed() < FRESH {
                    return Ok(list.clone());
                }
            }
        }
        let began = Instant::now();
        // Those a page doesn't offer are among them: an assistant can have one all the same.
        let mut query = vec![("include_all", "true".to_string())];
        query.extend(project.map(|p| ("project_id", p.to_string())));
        let call = Call {
            under: Some(under),
            query,
            timeout,
            ..Call::new(Method::GET, &["v1", "llm_models"])
        };
        let list = Arc::new(List::of(&self.json(call).await?)?);
        let mut held = self.held();
        if held.generation == under {
            let kept = &mut held.models.0;
            if kept.len() > PROJECTS {
                kept.clear();
            }
            kept.insert(key, (began, list.clone()));
        }
        Ok(list)
    }
}

/// Whether nothing is said here: the server takes an empty name for none.
fn is_unset(model: &Value) -> bool {
    model.is_null() || model == ""
}

/// The models on which nothing waits, among those that may run these assistants. `picks`: what a
/// message or its chat asks for. The server takes it where the project of an assistant allows it,
/// else the assistant's own, else the default of the project, else its own.
pub(super) async fn loose(
    c: &Codemie,
    under: u64,
    timeout: Duration,
    list: &List,
    assistants: &[&Value],
    picks: &[&str],
) -> Result<Vec<Loose>, Fail> {
    let mut names: BTreeSet<Option<String>> = BTreeSet::new();
    names.extend(list.defaults.iter().cloned().map(Some));
    names.extend(picks.iter().map(|pick| Some(pick.to_string())));
    names.extend(assistants.iter().filter_map(|a| {
        let own = [&a["effective_llm_model"], &a["llm_model_type"]];
        let own = own.into_iter().find(|m| !is_unset(m))?;
        Some(own.as_str().map(String::from))
    }));
    // The projects whose default may run: where a pick can't be used, or an assistant is there
    // (`true`) for which the server doesn't say what runs.
    let mut projects: BTreeMap<&str, bool> = BTreeMap::new();
    for a in assistants.iter().filter(|a| a["is_global"] != json!(true)) {
        let unsaid = is_unset(&a["effective_llm_model"]);
        let project = a["project"].as_str();
        if let Some(project) = project.filter(|_| unsaid || !picks.is_empty()) {
            *projects.entry(project).or_default() |= unsaid;
        }
    }
    let read = projects.keys().map(|p| c.models(Some(p), under, timeout));
    for (read, unsaid) in join_all(read).await.into_iter().zip(projects.values()) {
        match read {
            Ok(here) => {
                names.extend(here.defaults.iter().cloned().map(Some));
                if *unsaid {
                    names.extend(here.retired.iter().cloned().map(Some));
                }
                // One that isn't offered there is replaced, not always by a default.
                if picks.iter().any(|pick| !here.all.contains_key(*pick)) {
                    names.insert(None);
                }
            }
            // It has no settings of its own.
            Err(f) if f.code == "not_found" => {}
            Err(f) if f.code == "permission" => {
                names.insert(None);
            }
            Err(f) => return Err(f),
        }
    }
    let loose = names.into_iter().filter(|name| match name {
        Some(name) => !list.waits(name),
        None => true,
    });
    let known = |id: &Option<String>| id.as_ref().and_then(|id| list.all.get(id));
    Ok(loose
        .map(|id| Loose {
            label: known(&id).and_then(|m| m.label.clone()),
            id,
        })
        .collect())
}

// ------------------------------------------------------------------ the list for a page

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in super::super) struct Ask {
    project: Option<String>,
    makes: Option<Makes>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Makes {
    Images,
}

/// `models.list`: those a chat can use, of the project when one is named, or those that make
/// pictures.
pub(in super::super) async fn offered(c: &Codemie, ask: Ask) -> Result<Value, Fail> {
    let under = c.session()?.generation;
    let mut query = Vec::new();
    if let Some(project) = ask.project {
        query.push(("project_id", named(project)?));
    }
    let mut path = vec!["v1", "llm_models"];
    match ask.makes {
        Some(Makes::Images) => path.push("image_generation"),
        None => query.push(("include_all", "false".into())),
    }
    let call = Call {
        under: Some(under),
        query,
        ..Call::new(Method::GET, &path)
    };
    let models = match c.json(call).await {
        // A server without such models may not know the question.
        Err(f) if f.code == "not_found" && ask.makes.is_some() => json!([]),
        models => models?,
    };
    // A router can pick a model that isn't offered by itself, which only the whole list has.
    let routes = items(&models).any(|m| !is_no(&m["is_router"]));
    let known = match routes {
        true => c.models(None, under, BESIDE).await.ok(),
        false => None,
    };
    let known = match known {
        Some(known) => known,
        None => Arc::new(List::of(&models)?),
    };
    let models = each(&models, |m| {
        let id = m["base_name"].as_str()?;
        let shown = text(&m["base_name"]).filter(|_| m["enabled"] != json!(false))?;
        Some(json!({
            "name": text(&m["label"]).unwrap_or(shown.clone()),
            "id": shown,
            "default": m["default"] == json!(true),
            "images": m["multimodal"] == json!(true),
            "waits": known.waits(id),
        }))
    })?;
    Ok(json!(models))
}

#[cfg(test)]
mod tests;
