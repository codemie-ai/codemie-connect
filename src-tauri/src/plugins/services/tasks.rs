//! `ctx.tasks.provide(ops)`: a plugin that `provides` the `tasks` role registers the task
//! operations it handles. The functions stay in the plugin's own worker (the prelude keeps
//! them); this side keeps only which operations each provider has, so core can ask the one
//! active provider (`task_provider`).
use super::{at, bad, lock, permission, unsupported, Granted, Services};
use crate::plugins::host::HostError;
use serde_json::Value;

/// The task operations a provider may handle, in the order Connect keeps them.
pub const OPS: [&str; 7] = [
    "status",
    "list",
    "changedSince",
    "create",
    "update",
    "complete",
    "remove",
];

pub fn call(s: &Services, p: &Granted, name: &str, args: &Value) -> Result<Value, HostError> {
    match name {
        "tasks.provide" => {
            if !p.provides.iter().any(|r| r == "tasks") {
                return Err(permission(format!(
                    "{} may not hold your tasks: it doesn't provide them, or you haven't agreed to \
                     it yet (turn it off and on in Settings › Plugins)",
                    p.name
                )));
            }
            let ops = ops_of(at(args, 0))?;
            let answer = serde_json::json!(ops);
            lock(&s.tasks).insert(p.id.clone(), ops);
            Ok(answer)
        }
        _ => Err(unsupported(name)),
    }
}

/// The operations a `provide` names, each once and in `OPS` order: refused as `bad` when it
/// names none, or one Connect doesn't have.
fn ops_of(given: &Value) -> Result<Vec<String>, HostError> {
    let names: Vec<&str> = given
        .as_array()
        .and_then(|a| a.iter().map(Value::as_str).collect())
        .ok_or_else(|| bad("ctx.tasks.provide needs a list of operation names"))?;
    if names.is_empty() {
        return Err(bad("ctx.tasks.provide needs at least one operation"));
    }
    if let Some(unknown) = names.iter().find(|n| !OPS.contains(n)) {
        return Err(bad(format!(
            "ctx.tasks.provide: Connect has no task operation {unknown:?} (it has {})",
            OPS.join(", ")
        )));
    }
    Ok(OPS
        .iter()
        .filter(|op| names.contains(op))
        .map(|op| op.to_string())
        .collect())
}

impl Services {
    /// The active task provider and its operations: of the registered providers that can list
    /// tasks, the one with the lowest id. One that cannot list never hides one that can.
    pub fn task_provider(&self) -> Option<(String, Vec<String>)> {
        lock(&self.tasks)
            .iter()
            .find(|(_, ops)| ops.iter().any(|op| op == "list"))
            .map(|(id, ops)| (id.clone(), ops.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::Env;
    use super::*;
    use crate::plugins::host::ErrorCode;
    use serde_json::json;

    fn provide(env: &Env, plugin: &str, ops: Value) -> Result<Value, HostError> {
        env.call(plugin, "tasks.provide", json!([ops]))
    }

    fn active(env: &Env) -> Option<(String, Vec<String>)> {
        env.services.task_provider()
    }

    fn holds(id: &str, ops: &[&str]) -> Option<(String, Vec<String>)> {
        Some((id.into(), ops.iter().map(|o| o.to_string()).collect()))
    }

    #[test]
    fn provide_records_ops_in_host_order() {
        let env = Env::new();
        env.provider("todo", &["tasks"]);
        assert_eq!(
            provide(&env, "todo", json!(["list", "status"])),
            Ok(json!(["status", "list"]))
        );
        assert_eq!(active(&env), holds("todo", &["status", "list"]));
    }

    #[test]
    fn refused_without_provides_tasks() {
        let env = Env::new();
        env.provider("todo", &["reply-context"]);
        let e = provide(&env, "todo", json!(["list"])).unwrap_err();
        assert_eq!(e.code, ErrorCode::Permission);
        assert_eq!(active(&env), None);
    }

    #[test]
    fn empty_or_unknown_op_is_bad() {
        let env = Env::new();
        env.provider("todo", &["tasks"]);
        for ops in [json!([]), json!(["list", "frobnicate"]), json!("list")] {
            let e = provide(&env, "todo", ops.clone()).unwrap_err();
            assert_eq!(e.code, ErrorCode::PluginError, "{ops}");
        }
        assert_eq!(active(&env), None);
    }

    #[test]
    fn a_second_provider_is_recorded_not_active() {
        let env = Env::new();
        env.provider("b-todo", &["tasks"]);
        env.provider("a-todo", &["tasks"]);
        provide(&env, "b-todo", json!(["list"])).unwrap();
        provide(&env, "a-todo", json!(["list", "create"])).unwrap();
        assert_eq!(active(&env), holds("a-todo", &["list", "create"]));
    }

    #[test]
    fn a_provider_that_cannot_list_does_not_hide_one_that_can() {
        let env = Env::new();
        env.provider("a-todo", &["tasks"]);
        env.provider("b-todo", &["tasks"]);
        provide(&env, "a-todo", json!(["create"])).unwrap();
        provide(&env, "b-todo", json!(["list"])).unwrap();
        assert_eq!(active(&env), holds("b-todo", &["list"]));
        env.services.forget("b-todo");
        assert_eq!(active(&env), None);
    }

    #[test]
    fn a_repeat_call_replaces_its_own_ops() {
        let env = Env::new();
        env.provider("todo", &["tasks"]);
        provide(&env, "todo", json!(["list"])).unwrap();
        provide(&env, "todo", json!(["list", "create", "create"])).unwrap();
        assert_eq!(active(&env), holds("todo", &["list", "create"]));
        provide(&env, "todo", json!(["create"])).unwrap();
        assert_eq!(active(&env), None);
    }

    #[test]
    fn forget_passes_the_role_to_the_next() {
        let env = Env::new();
        env.provider("a-todo", &["tasks"]);
        env.provider("b-todo", &["tasks"]);
        provide(&env, "a-todo", json!(["list"])).unwrap();
        provide(&env, "b-todo", json!(["list", "status"])).unwrap();
        env.services.forget("a-todo");
        assert_eq!(active(&env), holds("b-todo", &["status", "list"]));
        env.services.forget("b-todo");
        assert_eq!(active(&env), None);
    }

    #[test]
    fn other_task_calls_are_unsupported() {
        let env = Env::new();
        env.provider("todo", &["tasks"]);
        let e = env.call("todo", "tasks.list", json!([])).unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported);
    }
}
