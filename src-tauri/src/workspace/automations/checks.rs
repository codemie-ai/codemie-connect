//! The Extract step of a workflow with checks (spec `2026-12-15-workflow-check-role` Design
//! item 4): a tool-free Claude run that reads the trigger mail alone and finds the value each
//! plugin's check needs, plus the rules for whether a found value counts as found at all
//! (`accept_value`). The Call step that asks the plugin (Design item 5) is a later task
//! (workflow-check-role Task 8), which wires `run_extract` into `attempt`.
use super::rules::Automation;
use crate::ai::command::RunSpec;
use crate::ai::profiles::AiProfile;
use crate::ai::stream::ErrorClass;
use crate::workspace::ai::{resolve_route, wire_name};
use crate::workspace::models::{AiSettings, Purpose, Route};
use crate::workspace::plugin_data::{CheckDef, CheckResultKind, PluginCaller};
use crate::workspace::prompts;
use crate::workspace::Core;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

/// The extract run's own timeout (spec Design item 4), separate from the workflow's Decide
/// timeout.
const EXTRACT_TIMEOUT: Duration = Duration::from_secs(60);

/// The trigger mail's own subject and body, read the same way a Decide run reads the full text
/// of the message that started it, but never the rest of its thread (spec Design item 4,
/// answers AR-3). Built by the caller from the trigger record (workflow-check-role Task 8).
#[allow(dead_code)] // built and passed to `run_extract` by workflow-check-role Task 8
#[derive(Debug, Clone)]
pub struct MailText {
    pub subject: String,
    pub body: String,
}

/// One check's result, as the Decide step reads it and the run record and a held outcome
/// approval keep it (spec Design items 7-8). Built by the Call step from an accepted value (or
/// none) and the plugin's own answer (workflow-check-role Task 8).
#[allow(dead_code)] // built by the Call step, workflow-check-role Task 8
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckResult {
    pub plugin: String,
    pub id: String,
    pub label: String,
    pub value: Option<String>,
    pub result: CheckResultKind,
    pub note: String,
    pub reused: bool,
}

/// What one extract run ended with (spec Design item 4).
#[allow(dead_code)] // matched by workflow-check-role Task 8, which calls `run_extract`
#[derive(Debug)]
pub enum Extracted {
    /// Every check's accepted value (through [`accept_value`]), keyed by check id, and the
    /// run's reported cost.
    Values(HashMap<String, Option<String>>, f64),
    /// The run failed, or answered invalid JSON; the cost it still reported (0.0 when nothing
    /// ran).
    Failed(f64),
    /// `cancel` fired during the run.
    Stopped,
}

/// The automation's checks (`a.checks`, spec Design item 3) resolved to the plugin-provided
/// definitions an extract run can read values for; a `CheckRef` whose plugin, check or approval
/// is gone is left out (consumed via [`PluginCaller::check_defs`], workflow-check-role Task 4).
#[allow(dead_code)] // called by workflow-check-role Task 8 to build `run_extract`'s `defs`
pub fn active_check_defs(caller: &dyn PluginCaller, a: &Automation) -> Vec<CheckDef> {
    a.checks
        .iter()
        .filter_map(|c| caller.check_defs(&c.plugin, &c.id))
        .collect()
}

/// Reads each check's value from the trigger mail alone (spec Design item 4): one tool-free
/// Claude run, at the workflow's cap and a 60 s timeout. Every value passes through
/// [`accept_value`], so callers get accepted-or-`None` keyed by check id. Not called from
/// `attempt` yet: workflow-check-role Task 8 wires it in, after `context::build` and before
/// Decide's `RunSpec`.
#[allow(dead_code)] // called from `attempt` by workflow-check-role Task 8
pub async fn run_extract(
    core: &Core,
    a: &Automation,
    trigger: &MailText,
    defs: &[CheckDef],
    cap_usd: f64,
    cancel: &CancellationToken,
) -> Extracted {
    let Some((profile, model)) = extract_route(core, a).await else {
        return Extracted::Failed(0.0);
    };
    let staging_root = match core.paths.ensure_staging() {
        Ok(root) => root,
        Err(_) => return Extracted::Failed(0.0),
    };
    let spec = RunSpec {
        purpose: wire_name(Purpose::Automation),
        profile_id: profile.id.clone(),
        model,
        system: prompts::EXTRACT_SYSTEM.into(),
        input: extract_input(trigger, defs),
        schema: Some(prompts::schema(prompts::EXTRACT_SCHEMA)),
        timeout: EXTRACT_TIMEOUT,
        cap_usd: Some(cap_usd),
        staging_root,
        folder: None,
        images: Vec::new(),
    };
    let result = core
        .runner
        .run(spec, &profile, cancel.clone(), Box::new(|_| {}))
        .await;
    match result {
        Ok(outcome) => {
            let cost = outcome.cost_usd.unwrap_or(0.0);
            match outcome.structured.as_ref().and_then(parse_values) {
                Some(values) => Extracted::Values(accept_all(&values, defs), cost),
                None => Extracted::Failed(cost),
            }
        }
        Err(e) if e.class == ErrorClass::Cancelled => Extracted::Stopped,
        Err(e) => Extracted::Failed(e.spent.as_deref().and_then(|o| o.cost_usd).unwrap_or(0.0)),
    }
}

/// The profile and model this run uses: the automation's own pin, else the `Automation` route,
/// the same way a Decide run resolves it. Duplicated in miniature from `run.rs`'s private
/// `pinned`/`automation_route`, which this sibling module cannot call.
async fn extract_route(core: &Core, a: &Automation) -> Option<(AiProfile, Option<String>)> {
    let settings = core.repo().ok()?.settings().ok()?;
    let ai = pinned_ai(settings.ai, &a.ai);
    resolve_route(&ai, &core.profiles.profiles().await, Purpose::Automation).ok()
}

/// The automation's own profile and model when it pins them, else the `Automation` route
/// unchanged (mirrors `run.rs::pinned`).
fn pinned_ai(mut ai: AiSettings, pin: &Route) -> AiSettings {
    let profile = pin.profile.clone().filter(|p| !p.is_empty());
    let model = pin.model.clone().filter(|m| !m.is_empty());
    if profile.is_some() {
        ai.routes
            .insert(Purpose::Automation, Route { profile, model });
    } else if model.is_some() {
        ai.routes.entry(Purpose::Automation).or_default().model = model;
    }
    ai
}

/// What goes to Claude: the trigger message alone, quarantined, and one quarantined item per
/// check's input name and description (spec Design item 4: the trigger message only, never the
/// rest of the thread).
fn extract_input(trigger: &MailText, defs: &[CheckDef]) -> Value {
    json!({
        "trigger": trigger_block(trigger),
        "items": defs.iter().map(check_item_block).collect::<Vec<_>>(),
    })
}

fn trigger_block(trigger: &MailText) -> String {
    let subject = prompts::sanitize_line(&trigger.subject, 300);
    let body = prompts::sanitize_text(&trigger.body, prompts::MAX_MESSAGE_CHARS);
    if subject.is_empty() {
        format!("<message kind=\"mail\">\n{body}\n</message>")
    } else {
        format!("<message kind=\"mail\">\nSubject: {subject}\n\n{body}\n</message>")
    }
}

fn check_item_block(def: &CheckDef) -> String {
    let id = prompts::sanitize_line(&def.id, 100);
    let name = prompts::sanitize_line(&def.input.name, 200);
    let description = prompts::sanitize_line(&def.input.description, 200);
    format!(
        "<item kind=\"check_input\">\nId: {id}\nName: {name}\nDescription: {description}\n</item>"
    )
}

/// Claude's `{values: [{id, value}]}` answer as `(id, raw value)` pairs, or `None` when the
/// shape doesn't match (an invalid-JSON run).
fn parse_values(structured: &Value) -> Option<Vec<(String, Option<String>)>> {
    let arr = structured.get("values")?.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for v in arr {
        let id = v.get("id")?.as_str()?.to_string();
        let value = match v.get("value") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            _ => return None,
        };
        out.push((id, value));
    }
    Some(out)
}

/// Every def's accepted value, keyed by check id; a def whose id the answer left out maps to
/// `None`.
fn accept_all(
    values: &[(String, Option<String>)],
    defs: &[CheckDef],
) -> HashMap<String, Option<String>> {
    defs.iter()
        .map(|def| {
            let raw = values
                .iter()
                .find(|(id, _)| id == &def.id)
                .and_then(|(_, v)| v.as_deref());
            (def.id.clone(), accept_value(raw, def))
        })
        .collect()
}

/// Whether an extracted value counts as found (spec Design item 4): absent or null, empty after
/// trim, longer than 200 chars, or not fully matching the check's `pattern` when it has one, all
/// count as not found. A value starting with `-` counts as not found unless `pattern` is given
/// and matches it.
pub fn accept_value(raw: Option<&str>, def: &CheckDef) -> Option<String> {
    let value = raw?.trim();
    if value.is_empty() || value.chars().count() > 200 {
        return None;
    }
    let matches_pattern = def.pattern.as_ref().is_some_and(|p| p.is_match(value));
    if value.starts_with('-') && !matches_pattern {
        return None;
    }
    if def.pattern.is_some() && !matches_pattern {
        return None;
    }
    Some(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::ai::stream::{RunOutcome, Usage};
    use crate::plugins::services::checks::CheckInput;
    use crate::workspace::ai::tests::ready;
    use crate::workspace::plugin_data::CheckAnswer;
    use crate::workspace::test_core;
    use futures_util::future::BoxFuture;
    use std::sync::{Arc, Mutex};

    use super::super::rules::CheckRef;

    fn def(pattern: Option<&str>) -> CheckDef {
        let compiled = pattern.map(|p| regex::Regex::new(&format!("^(?:{p})$")).unwrap());
        CheckDef {
            plugin: "projects".into(),
            id: "project_exists".into(),
            label: "Project exists".into(),
            input: CheckInput {
                name: "code".into(),
                description: "The CodeMie project code".into(),
                pattern: pattern.map(str::to_string),
            },
            pattern: compiled,
        }
    }

    #[test]
    fn accept_value_rules() {
        let no_pattern = def(None);
        let code_pattern = def(Some(r"[A-Z]{3}-[0-9]+"));
        let hyphen_pattern = def(Some(r"-X\d"));

        assert_eq!(
            accept_value(Some(&"x".repeat(201)), &no_pattern),
            None,
            ">200 chars"
        );
        assert_eq!(accept_value(None, &no_pattern), None, "null");
        assert_eq!(
            accept_value(Some("ABC-123 extra"), &code_pattern),
            None,
            "pattern partial match"
        );
        assert_eq!(
            accept_value(Some("-foo"), &no_pattern),
            None,
            "leading - without a matching pattern"
        );
        assert_eq!(
            accept_value(Some("-X1"), &hyphen_pattern),
            Some("-X1".to_string()),
            "leading - with a pattern that matches it"
        );
    }

    fn seed_profile(core: &Core) {
        let mut r = core.repo().unwrap();
        let mut s = r.settings().unwrap();
        s.ai.default_profile = Some("claude".into());
        r.settings_update(&s).unwrap();
    }

    #[tokio::test]
    async fn extract_is_tool_free_and_reads_trigger_only() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![]));
        fake.push_json(json!({"values": [{"id": "project_exists", "value": "EPM-123"}]}));
        let core = test_core(dir.path(), fake.clone(), ready());
        seed_profile(&core);

        let a = Automation {
            name: "Budget requests".into(),
            ..Automation::default()
        };
        let trigger = MailText {
            subject: "Project ABC budget".into(),
            body: "Please approve project EPM-123 for Q4.".into(),
        };
        let one_def = def(None);

        let result = run_extract(
            &core,
            &a,
            &trigger,
            std::slice::from_ref(&one_def),
            0.5,
            &CancellationToken::new(),
        )
        .await;

        let (values, cost) = match result {
            Extracted::Values(values, cost) => (values, cost),
            other => panic!("expected Values, got {other:?}"),
        };
        assert_eq!(
            values.get("project_exists"),
            Some(&Some("EPM-123".to_string()))
        );
        assert_eq!(cost, 0.008);

        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        let spec = &calls[0];
        assert!(spec.folder.is_none(), "tool-free: no folder");
        assert_eq!(spec.timeout, EXTRACT_TIMEOUT);
        assert_eq!(spec.cap_usd, Some(0.5));
        let input = spec.input.to_string();
        assert!(input.contains("Project ABC budget"));
        assert!(input.contains("Please approve project EPM-123"));
        assert!(input.contains("check_input"));
        assert!(input.contains("The CodeMie project code"));
        // The trigger message only: nothing else from a thread is in the input.
        assert_eq!(input.matches("<message").count(), 1);
    }

    #[tokio::test]
    async fn extract_invalid_json_is_failed() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![Ok(RunOutcome {
            structured: None,
            text: "not json".into(),
            usage: Usage::default(),
            cost_usd: Some(0.003),
            duration_ms: 500,
            model: Some("claude-haiku".into()),
        })]));
        let core = test_core(dir.path(), fake.clone(), ready());
        seed_profile(&core);

        let a = Automation::default();
        let trigger = MailText {
            subject: String::new(),
            body: "Hi".into(),
        };
        let one_def = def(None);

        let result = run_extract(
            &core,
            &a,
            &trigger,
            std::slice::from_ref(&one_def),
            1.0,
            &CancellationToken::new(),
        )
        .await;

        match result {
            Extracted::Failed(cost) => assert_eq!(cost, 0.003),
            other => panic!("expected Failed, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn extract_stopped_on_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeRunner::new(vec![]));
        let core = test_core(dir.path(), fake.clone(), ready());
        seed_profile(&core);

        let a = Automation::default();
        let trigger = MailText {
            subject: String::new(),
            body: "Hi".into(),
        };
        let one_def = def(None);
        let cancel = CancellationToken::new();
        cancel.cancel();

        let result = run_extract(
            &core,
            &a,
            &trigger,
            std::slice::from_ref(&one_def),
            1.0,
            &cancel,
        )
        .await;

        assert!(matches!(result, Extracted::Stopped), "{result:?}");
    }

    #[derive(Default)]
    struct FixedDefs(Mutex<HashMap<(String, String), CheckDef>>);

    impl FixedDefs {
        fn set(&self, plugin: &str, id: &str, def: CheckDef) {
            self.0
                .lock()
                .unwrap()
                .insert((plugin.to_string(), id.to_string()), def);
        }
    }

    impl PluginCaller for FixedDefs {
        fn call_plugin(
            &self,
            _plugin: &str,
            _command: &str,
            _args: Value,
        ) -> BoxFuture<'static, Result<Value, String>> {
            Box::pin(async { Err("not available in this test".into()) })
        }

        fn ask_check(
            &self,
            _plugin: &str,
            _id: &str,
            _value: &str,
            _cancel: CancellationToken,
        ) -> BoxFuture<'static, Option<CheckAnswer>> {
            Box::pin(async { None })
        }

        fn check_defs(&self, plugin: &str, id: &str) -> Option<CheckDef> {
            self.0
                .lock()
                .unwrap()
                .get(&(plugin.to_string(), id.to_string()))
                .cloned()
        }
    }

    #[test]
    fn active_check_defs_skips_a_check_the_plugin_no_longer_provides() {
        let caller = FixedDefs::default();
        caller.set("projects", "project_exists", def(None));
        let a = Automation {
            checks: vec![
                CheckRef {
                    plugin: "projects".into(),
                    id: "project_exists".into(),
                },
                CheckRef {
                    plugin: "projects".into(),
                    id: "gone".into(),
                },
            ],
            ..Automation::default()
        };

        let defs = active_check_defs(&caller, &a);
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].id, "project_exists");
    }
}
