//! What can bring tools to an answer, for the user to look at before those run unasked.
//!
//! A line says what it is about by its kind, never in words: the names come from whoever wrote the
//! assistant, the skill or the tool, and could be made to look like words of Connect.
use super::models::Loose;
use super::policy::{is_inside, skills_of, Helpers, Now, Skills};
use super::*;
use crate::plugins::services::cas::sha_hex;

/// A line for a dialog: `kind` is Connect's, `name` somebody else's.
pub fn line(kind: &str, name: Option<String>) -> Value {
    json!({"kind": kind, "name": name})
}

/// A line that says only how many there are.
pub fn counted(kind: &str, count: usize) -> Value {
    json!({"kind": kind, "name": null, "count": count})
}

/// The lines, and marks that tell one list from another. A mark holds whole names and ids; of a
/// setting only the hash.
#[derive(Default)]
pub(super) struct Brings {
    /// What nobody can say, or hold back.
    unknown: Vec<Value>,
    /// Kits and MCP servers.
    tools: Vec<Value>,
    /// The data sources of the assistant and its helpers, each once. The server makes tools for
    /// them.
    sources: HashSet<String>,
    /// Whether one of them makes pictures.
    images: bool,
    /// Skills and helpers.
    others: Vec<Value>,
    marks: Vec<String>,
}

impl Brings {
    /// The lines, each once, and the fingerprint. `loose`: models on which nothing waits. `added`:
    /// the skills a message adds.
    pub fn of(
        now: &Now,
        helpers: &Helpers,
        loose: &[Loose],
        added: &[String],
        skills: &Skills,
    ) -> (Vec<Value>, String) {
        let assistant = &now.assistant;
        let mut all = Brings::default();
        for model in loose {
            all.mark("a model", json!(model.id));
            let name = model.label.clone();
            let name = name.or_else(|| text(&json!(model.id)));
            all.unknown.push(line("model", name));
        }
        if let Some(tool) = now.quick() {
            all.mark("at once", json!(sha_hex(tool.to_string().as_bytes())));
            let names = [&tool["tool"]["name"], &tool["provider_tool"]["tool_name"]];
            let name = names.into_iter().find_map(text);
            all.unknown.push(line("quick", name));
        }
        all.gather(assistant, skills);
        all.gather_skills("a message", &json!({ "skill_ids": added }), skills);
        for helper in &helpers.read {
            all.others.push(line("assistant", known_as(helper)));
            all.gather(helper, skills);
        }
        for (id, skill) in &skills.read {
            all.gather_kits(&format!("skill {id}"), skill);
        }
        for a in helpers.read.iter().chain([assistant]) {
            if !is_inside(a) {
                all.unknown.push(line("outside", known_as(a)));
            }
        }
        for helper in &helpers.hidden {
            let name = text(&helper["name"]);
            all.unknown.push(line("hidden_assistant", name));
            all.gather_shown(helper, skills);
        }
        if !helpers.more.is_empty() {
            all.unknown.push(line("more_assistants", None));
        }
        if skills.more {
            all.unknown.push(line("more_skills", None));
        }
        for helper in &helpers.more {
            all.gather_shown(helper, skills);
        }

        all.marks.sort_unstable();
        let mut lines = all.unknown;
        lines.extend(all.tools);
        lines.extend((!all.sources.is_empty()).then(|| counted("sources", all.sources.len())));
        lines.extend(all.images.then(|| line("images", None)));
        lines.extend(all.others);
        let mut said = HashSet::new();
        lines.retain(|l| said.insert(l.to_string()));
        (lines, sha_hex(all.marks.join("\n").as_bytes()))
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
        let kind = json!(["type", a["type"].as_str(), is_inside(a)]);
        self.mark(&owner, kind);
        self.gather_kits(&owner, a);
        self.gather_skills(&owner, a, skills);
        for source in items(&a["context"]) {
            // It goes by its name in the assistant's project.
            let parts = [&a["project"], &source["context_type"], &source["name"]];
            let source = json!(parts.map(Value::as_str));
            self.mark(&owner, json!(["source", source]));
            self.sources.insert(source.to_string());
        }
        // With the second one the server looks for tools that fit the message.
        let is_on = |what: &str| a[what] == json!(true);
        let on = ["enable_image_generation", "smart_tool_selection_enabled"].map(is_on);
        self.mark(&owner, json!(["on", on]));
        self.images |= on[0];
    }

    fn mark(&mut self, owner: &str, what: Value) {
        self.marks.push(json!([owner, what]).to_string());
    }

    /// The toolkits and MCP servers of an assistant or a skill.
    fn gather_kits(&mut self, owner: &str, a: &Value) {
        for kit in items(&a["toolkits"]) {
            // As whom it works: with another integration the same tools reach something else.
            let by = |v: &Value| {
                let id = &v["settings"]["id"];
                (!id.is_null()).then(|| sha_hex(id.to_string().as_bytes()))
            };
            let tools = items(&kit["tools"]).map(|t| (t["name"].as_str(), by(t)));
            let mut tools: Vec<_> = tools.collect();
            tools.sort_unstable();
            self.mark(
                owner,
                json!(["kit", kit["toolkit"].as_str(), by(kit), tools]),
            );
            let name = text(&kit["toolkit"]);
            let before = self.tools.len();
            for tool in items(&kit["tools"]) {
                let mut one = line("tool", text(&tool["name"]));
                one["kit"] = json!(name);
                self.tools.push(one);
            }
            if self.tools.len() == before {
                self.tools.push(line("kit", name));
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
            self.tools.push(line("mcp", text(&server["name"])));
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
            let name = name.or_else(|| read.and_then(|s| text(&s["name"])));
            // One of which there is no more than an id may be anything, too.
            let known = name.is_some() || i < shown || read.is_some();
            if known && !skills.hidden.contains(id) {
                self.others.push(line("skill", name));
            } else {
                self.unknown.push(line("hidden_skill", name));
            }
        }
    }
}

/// Its name, or its id when it has none.
fn known_as(a: &Value) -> Option<String> {
    text(&a["name"]).or_else(|| id_of(a).map(String::from))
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
