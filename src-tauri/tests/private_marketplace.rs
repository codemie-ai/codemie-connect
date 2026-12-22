//! Generic end-to-end check for an external Echo marketplace checkout.
//!
//! Nothing of the external marketplace is named or copied into this repository.
//! - `CONNECT_PRIVATE_MARKETPLACE_DIR`: path to a marketplace folder (or its `plugins/` subfolder).
//!   When unset, the test prints `skipped:` and passes.
//! - `CONNECT_PRIVATE_MARKETPLACE_ENV` (optional): path to a `KEY=value` file loaded into the
//!   process environment before scripts run (for example, pointing at a fake CLI and state file).
//! - `CONNECT_PRIVATE_MARKETPLACE_KNOWN` (optional): comma- or whitespace-separated `plugin:widget`
//!   entries whose widget-shape refusals are known upstream plugin bugs.
use app_lib::plugins::capabilities::Support;
use app_lib::plugins::git::CliGit;
use app_lib::plugins::host::Limits;
use app_lib::plugins::install::{self, sheet_hash, Agreement, Outcome};
use app_lib::plugins::manager::{PluginManager, WidgetAsk};
use app_lib::plugins::manifest::parse_manifest;
use app_lib::plugins::market;
use app_lib::plugins::registry::{PluginPaths, Registry};
use app_lib::plugins::scripts;
use app_lib::plugins::services::{self, Outside};
use app_lib::testing::{self, FakeGh, FakeRunner, HttpClient, Opened, Picked};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

struct Capture(Mutex<Vec<String>>);

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        let line = format!("{} {}", record.level(), record.args());
        self.0.lock().unwrap().push(line);
    }
    fn flush(&self) {}
}

fn captured() -> &'static Capture {
    static CAPTURE: OnceLock<&'static Capture> = OnceLock::new();
    CAPTURE.get_or_init(|| {
        let capture: &'static Capture = Box::leak(Box::new(Capture(Mutex::default())));
        let _ = log::set_logger(capture);
        log::set_max_level(log::LevelFilter::Info);
        capture
    })
}

fn copy_market(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        if entry.file_name() == ".git" {
            continue;
        }
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_market(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn resolve_market_root(raw: &str) -> Option<PathBuf> {
    let p = PathBuf::from(raw);
    if p.join(market::CATALOG_FILE).is_file() {
        return Some(p);
    }
    if let Some(parent) = p.parent() {
        if parent.join(market::CATALOG_FILE).is_file() {
            return Some(parent.to_path_buf());
        }
    }
    None
}

fn load_env_file(path: &Path) {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("couldn't read {}: {e}", path.display()));
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, val)) = line.split_once('=') else {
            panic!("invalid KEY=value line in {}: {line}", path.display());
        };
        let key = key.trim();
        let val = val.trim().trim_matches('"').trim_matches('\'');
        std::env::set_var(key, val);
    }
}

fn parse_known(raw: Option<String>) -> BTreeSet<String> {
    raw.unwrap_or_default()
        .split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Extracts `<plugin>:<widget>` from `[plugin:<plugin>] widget:<widget>: ...`.
fn widget_key_from_log(line: &str) -> Option<String> {
    let after_tag = line.split_once("[plugin:")?.1;
    let (plugin, rest) = after_tag.split_once("] ")?;
    let after_widget = rest.strip_prefix("widget:")?;
    let (widget, _) = after_widget.split_once(':')?;
    Some(format!("{plugin}:{widget}"))
}

#[tokio::test]
async fn private_marketplace_plugins_install_load_tick_and_check() {
    let Some(raw_dir) = std::env::var("CONNECT_PRIVATE_MARKETPLACE_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
    else {
        eprintln!("skipped: set CONNECT_PRIVATE_MARKETPLACE_DIR to a marketplace checkout");
        return;
    };
    let root = resolve_market_root(&raw_dir)
        .unwrap_or_else(|| panic!("no {} in {} (or its parent)", market::CATALOG_FILE, raw_dir));
    let env_file = std::env::var("CONNECT_PRIVATE_MARKETPLACE_ENV")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from);
    if let Some(ref path) = env_file {
        load_env_file(path);
    }
    let known = parse_known(std::env::var("CONNECT_PRIVATE_MARKETPLACE_KNOWN").ok());

    let log_capture = captured();
    log_capture.0.lock().unwrap().clear();

    let tmp = tempfile::Builder::new()
        .prefix("connect-")
        .tempdir()
        .unwrap();
    let copy = tmp.path().join("market");
    copy_market(&root, &copy);

    let catalog = market::read_catalog(&copy).unwrap();
    assert!(
        !catalog.plugins.is_empty(),
        "catalog in {} lists no plugins",
        copy.display()
    );

    let runner = Arc::new(FakeRunner::new(Vec::new()));
    let core = testing::core(
        &tmp.path().join("data"),
        runner,
        vec![testing::claude_profile()],
    );
    testing::choose_profile(&core, "claude");
    let paths = PluginPaths::new(&core.paths.data, &core.paths.private);
    let m = market::add(&paths, &CliGit::default(), copy.to_str().unwrap()).unwrap();

    let mut ids = Vec::new();
    for entry in &catalog.plugins {
        let id = &entry.id;
        let offer = install::offer(&paths, &m, id)
            .unwrap_or_else(|e| panic!("{id}: inspect failed: {}", e.message));
        assert!(
            offer.refusal.is_none(),
            "{id} refused install: {:?}",
            offer.refusal
        );
        for line in &offer.sheet {
            assert!(
                !matches!(line.support, Support::Blocking(_)),
                "{id} has a Blocking sheet line: {line:?}"
            );
            assert!(
                !matches!(line.support, Support::Unsupported) || line.key == "sessions",
                "{id} has an unexpected Unsupported sheet line: {line:?}"
            );
        }
        let keys: Vec<String> = offer.sheet.iter().map(|l| l.key.clone()).collect();
        let hash = sheet_hash(&offer.sheet);
        let agreement = Agreement {
            keys: &keys,
            sheet_hash: &hash,
        };
        let out = install::install(&paths, &m.name, id, agreement)
            .unwrap_or_else(|e| panic!("{id}: install failed: {}", e.message));
        assert!(matches!(out, Outcome::Installed(ref got) if got == id));
        ids.push(id.clone());
    }

    let (http, _sent) = HttpClient::offline();
    let outside = Outside {
        picker: Arc::new(Picked::default()),
        signin: Arc::new(FakeGh::default()),
        http,
        codemie: Arc::new(Opened::default()).wire(&core.paths.private),
    };
    let manager = PluginManager::new(core.clone(), outside, Limits::default());
    manager.reload().await;
    assert!(
        manager.problems().is_empty(),
        "plugins failed to load: {:?}",
        manager.problems()
    );

    manager.tick().await;

    let unexpected_refusals: Vec<String> = {
        let lines = log_capture.0.lock().unwrap();
        lines
            .iter()
            .filter(|l| l.contains("can't be drawn") || l.contains("data is an object"))
            .filter(|l| {
                widget_key_from_log(l)
                    .map(|k| !known.contains(&k))
                    .unwrap_or(true)
            })
            .cloned()
            .collect()
    };
    assert!(
        unexpected_refusals.is_empty(),
        "unexpected widget refusals after tick: {unexpected_refusals:?}"
    );

    if env_file.is_some() {
        let reg = Registry::load(&paths).unwrap();
        for id in &ids {
            let status = manager
                .call(id, "status", Value::Null)
                .await
                .unwrap_or_else(|e| panic!("{id} status failed: {e}"));
            assert!(
                status.is_object(),
                "{id} status was not an object: {status}"
            );

            let installed = &reg.installed[id];
            let pkg_dir = paths.installed().join(id).join(&installed.version);
            let manifest = parse_manifest(&pkg_dir).unwrap();

            // Every declared dashboard evaluates cleanly via `ask_widgets` (both unscoped and
            // scoped to a synthesized watched-project scope).
            for dash in &manifest.dashboards {
                let build_asks = |scope: Option<&str>| -> Vec<WidgetAsk> {
                    dash.items
                        .iter()
                        .enumerate()
                        .map(|(idx, item)| {
                            let (target_plugin, target_widget) =
                                match item.widget.strip_prefix("plugin:") {
                                    Some(rest) => rest.split_once(':').unwrap(),
                                    None => (id.as_str(), item.widget.as_str()),
                                };
                            let mut params = item.params.clone();
                            if let Some(sc) = scope {
                                if let Ok(tp) = manager.services().granted(target_plugin) {
                                    if let Some(wdef) =
                                        tp.widgets.iter().find(|w| w.id == target_widget)
                                    {
                                        if let Some(tparam) =
                                            wdef.params.iter().find(|p| p.kind == "thread")
                                        {
                                            params.insert(tparam.key.clone(), json!(sc));
                                        }
                                    }
                                }
                            }
                            WidgetAsk {
                                key: idx.to_string(),
                                plugin: target_plugin.to_string(),
                                widget: target_widget.to_string(),
                                size: item.size.clone(),
                                height: item.height,
                                params,
                            }
                        })
                        .collect()
                };
                for scope in [None, Some("watch-test-sample-one")] {
                    let answers =
                        manager
                            .ask_widgets(build_asks(scope))
                            .await
                            .unwrap_or_else(|e| {
                                panic!("{id} dashboard {} ask_widgets failed: {e}", dash.id)
                            });
                    assert_eq!(
                        answers.len(),
                        dash.items.len(),
                        "{id} dashboard {} omitted an enabled item",
                        dash.id
                    );
                    for ans in &answers {
                        let wkey = format!("{}:{}", ans.plugin, ans.widget);
                        if !known.contains(&wkey) {
                            assert!(
                                ans.error.is_none(),
                                "{id} dashboard {} item {wkey} returned error: {:?}",
                                dash.id,
                                ans.error
                            );
                        }
                    }
                }
            }

            let decls = manifest
                .uses
                .get("scripts")
                .map(|v| scripts::declared(v).unwrap())
                .unwrap_or_default();
            if !decls.is_empty() {
                let granted = manager.services().granted(id).unwrap();
                let first = &decls[0];
                let raw = services::scripts::run(
                    manager.services(),
                    &granted,
                    &json!([first.skill, first.script, ["check"], {"timeout": 120}]),
                )
                .await
                .unwrap_or_else(|e| panic!("{id} direct script check failed: {e}"));
                let stdout = raw["stdout"].as_str().unwrap_or("");
                let last = stdout.trim().lines().last().unwrap_or("");
                let parsed: Value = serde_json::from_str(last).unwrap_or_else(|e| {
                    panic!("{id} check stdout last line is not JSON ({e}): {raw}")
                });
                assert!(
                    parsed.get("ok").is_some_and(Value::is_boolean),
                    "{id} script check JSON has no boolean `ok`: {parsed}"
                );

                let checked = manager
                    .call(id, "check", Value::Null)
                    .await
                    .unwrap_or_else(|e| panic!("{id} check command failed: {e}"));
                assert_eq!(
                    checked.get("ok"),
                    Some(&json!(true)),
                    "{id} check command did not succeed: {checked}"
                );
            }
        }
    }
}
