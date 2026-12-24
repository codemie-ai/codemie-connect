//! `ctx.checks` (spec: `docs/superpowers/tasks/2026-12-15-workflow-check-role/spec.md` Design 1):
//! a plugin's own fact for an outcome workflow, never a command Claude runs. `provide(id,
//! {label, input: {name, description, pattern?}, run(value)})` adds only a check its sheet named
//! (`uses.checks.ids`), like deliver providers (`services/deliver.rs`). Core calls it later
//! through the host target `check:<id>`, never through the plugin's own arguments. `label` is
//! capped at 40 chars and `input.name`/`input.description` at 200, all through `sanitize_line`.
//! `input.pattern` is the Rust `regex` dialect (no look-around), compiled once here with a size
//! limit and anchored for a full match (`^(?:<pattern>)$`); a pattern that doesn't compile is
//! refused at `provide`. `Services::forget` drops a plugin's checks with it.
use super::{at, bad, lock, permission, text, Granted, Services};
use crate::plugins::host::HostError;
use crate::workspace::prompts::sanitize_line;
use serde_json::Value;

/// At most this many compiled bytes for one check's pattern (deliver and widgets cap what a
/// plugin gives too).
const PATTERN_SIZE_LIMIT: usize = 1 << 20;

/// The value an extract step must find in the mail before a check is asked (DESIGN item 4).
#[derive(Debug, Clone)]
pub struct CheckInput {
    pub name: String,
    pub description: String,
    /// The Rust `regex` dialect; `None` means any value found is passed through.
    pub pattern: Option<String>,
}

/// A fact-checking role a plugin adds (`ctx.checks.provide`).
#[derive(Debug, Clone)]
pub struct CheckDef {
    pub plugin: String,
    pub id: String,
    pub label: String,
    pub input: CheckInput,
    /// `input.pattern`, compiled once, anchored for a full match.
    pub pattern: Option<regex::Regex>,
}

/// What a check answered (DESIGN item 6): every failure is `Error` with its reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckResultKind {
    Yes,
    No,
    Error,
}

/// One check call's answer, as core keeps it: the plugin's own note trimmed, sanitised and
/// capped, or Connect's reason for an `Error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckAnswer {
    pub result: CheckResultKind,
    pub note: String,
}

/// The longest note a check answer keeps.
const NOTE_CAP: usize = 200;

impl CheckAnswer {
    /// An `Error` with Connect's reason.
    pub fn error(reason: impl Into<String>) -> CheckAnswer {
        CheckAnswer {
            result: CheckResultKind::Error,
            note: reason.into(),
        }
    }

    /// A plugin's answer `{result: "yes"|"no"|"error", note?: string}`; any other shape is an
    /// `Error`.
    pub fn of_plugin(answer: &Value) -> CheckAnswer {
        let result = match answer.get("result").and_then(Value::as_str) {
            Some("yes") => CheckResultKind::Yes,
            Some("no") => CheckResultKind::No,
            Some("error") => CheckResultKind::Error,
            _ => return CheckAnswer::error(UNEXPECTED_SHAPE),
        };
        let note = match answer.get("note") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(note)) => sanitize_line(note, NOTE_CAP),
            Some(_) => return CheckAnswer::error(UNEXPECTED_SHAPE),
        };
        CheckAnswer { result, note }
    }
}

const UNEXPECTED_SHAPE: &str = "the plugin answered in an unexpected shape";

/// `pattern`, anchored so a partial match doesn't count, within Connect's compiled-size limit.
fn compile(pattern: &str) -> Result<regex::Regex, regex::Error> {
    // Alone first: "a)|(?:.*" compiles only inside the anchors, which it would escape.
    regex::RegexBuilder::new(pattern)
        .size_limit(PATTERN_SIZE_LIMIT)
        .build()?;
    regex::RegexBuilder::new(&format!("^(?:{pattern})$"))
        .size_limit(PATTERN_SIZE_LIMIT)
        .build()
}

pub fn call(s: &Services, p: &Granted, name: &str, args: &Value) -> Result<Value, HostError> {
    match name {
        "checks.provide" => {
            let id = text(args, 0, "a check id")?;
            if !p.words("checks", "ids").iter().any(|i| i == id) {
                return Err(permission(format!(
                    "{} may add only the checks its sheet named (uses.checks.ids)",
                    p.id
                )));
            }
            let opts = at(args, 1);
            let label = sanitize_line(opts["label"].as_str().unwrap_or(""), 40);
            let input = &opts["input"];
            let described = |key: &str| {
                let text = sanitize_line(input[key].as_str().unwrap_or(""), 200);
                if text.is_empty() {
                    return Err(bad(format!(
                        "{}'s check needs input.{key}: what to look for in the mail",
                        p.id
                    )));
                }
                Ok(text)
            };
            let (name, description) = (described("name")?, described("description")?);
            let pattern_src = input["pattern"].as_str();
            let pattern = pattern_src
                .map(compile)
                .transpose()
                .map_err(|e| bad(format!("{}'s check pattern doesn't compile: {e}", p.id)))?;
            let def = CheckDef {
                plugin: p.id.clone(),
                id: id.to_string(),
                label: if label.is_empty() {
                    id.to_string()
                } else {
                    label
                },
                input: CheckInput {
                    name,
                    description,
                    pattern: pattern_src.map(str::to_string),
                },
                pattern,
            };
            lock(&s.checks).insert((p.id.clone(), id.to_string()), def);
            Ok(Value::Null)
        }
        _ => Err(super::unsupported(name)),
    }
}

impl Services {
    /// This plugin's checks, in id order.
    pub fn checks_of(&self, plugin: &str) -> Vec<CheckDef> {
        lock(&self.checks)
            .iter()
            .filter(|((owner, _), _)| owner == plugin)
            .map(|(_, c)| c.clone())
            .collect()
    }

    /// One of this plugin's checks by id.
    pub fn check(&self, plugin: &str, id: &str) -> Option<CheckDef> {
        lock(&self.checks)
            .get(&(plugin.to_string(), id.to_string()))
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::Env;
    use crate::plugins::host::ErrorCode;
    use serde_json::json;

    #[test]
    fn provide_refuses_undeclared_id_and_bad_pattern() {
        let env = Env::new();
        env.plugin(
            "projects",
            json!({"checks": {"ids": ["project_exists"]}}),
            json!([]),
        );

        // An id its sheet didn't name.
        let e = env
            .call(
                "projects",
                "checks.provide",
                json!(["other_id", {"label": "x", "input": {"name": "n", "description": "d"}}]),
            )
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::Permission);
        assert!(env.services.checks_of("projects").is_empty());

        // A look-around pattern doesn't compile in the Rust `regex` dialect.
        let e = env
            .call(
                "projects",
                "checks.provide",
                json!(["project_exists", {
                    "label": "Project exists",
                    "input": {
                        "name": "code",
                        "description": "The CodeMie project code",
                        "pattern": "(?=x)",
                    },
                }]),
            )
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::PluginError);
        assert!(env.services.checks_of("projects").is_empty());

        // A pattern that only compiles inside the anchors would escape the full match; a check
        // that doesn't say what to look for can't be read from a mail.
        for input in [
            json!({"name": "code", "description": "The code", "pattern": "a)|(?:.*"}),
            json!({"description": "The code"}),
            json!({"name": "code", "description": " "}),
        ] {
            let e = env
                .call(
                    "projects",
                    "checks.provide",
                    json!(["project_exists", {"label": "Project exists", "input": input}]),
                )
                .unwrap_err();
            assert_eq!(e.code, ErrorCode::PluginError);
        }
        assert!(env.services.checks_of("projects").is_empty());

        // A label past 40 chars is stored capped, the description is sanitised and capped at
        // 200, and the pattern is compiled once, anchored for a full match.
        let long_label = "x".repeat(60);
        let long_description = format!("<script>{}", "y".repeat(250));
        env.call(
            "projects",
            "checks.provide",
            json!(["project_exists", {
                "label": long_label,
                "input": {
                    "name": "code",
                    "description": long_description,
                    "pattern": "[A-Z]{3}-[0-9]+",
                },
            }]),
        )
        .unwrap();
        let defs = env.services.checks_of("projects");
        assert_eq!(defs.len(), 1);
        let def = &defs[0];
        assert_eq!(def.plugin, "projects");
        assert_eq!(def.id, "project_exists");
        assert_eq!(def.label.chars().count(), 40);
        assert_eq!(def.input.name, "code");
        assert_eq!(def.input.description.chars().count(), 200);
        assert!(
            !def.input.description.contains("<script>"),
            "{}",
            def.input.description
        );
        let re = def.pattern.as_ref().unwrap();
        assert!(re.is_match("ABC-123"));
        assert!(
            !re.is_match("ABC-123 trailing"),
            "anchored for a full match"
        );
        assert_eq!(
            env.services.check("projects", "project_exists").unwrap().id,
            "project_exists"
        );

        // `forget(plugin)` empties `checks_of`.
        env.services.forget("projects");
        assert!(env.services.checks_of("projects").is_empty());
    }
}
