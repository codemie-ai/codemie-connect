//! Connect features a plugin turns on (`connect.features` in its manifest, a block Echo doesn't
//! read): parts of Connect, such as meeting recording, that stay hidden until a plugin the user
//! installed, turned on and agreed to asks for them. `check` refuses a feature this Connect
//! doesn't know, or a `connect.min` above this Connect, where an install already judges the
//! Echo range (`install::admit`); the permission sheet names each feature first, under "Turns
//! on" (`capabilities::sheet`); `active` is what is on now, which `Core::feature_active` asks.
use super::install::installed_manifest;
use super::manifest::Manifest;
use super::registry::{PluginPaths, Registry};
use semver::Version;
use serde::Serialize;
use std::collections::BTreeSet;

/// A feature Connect has for plugins to turn on.
pub struct FeatureDef {
    pub id: &'static str,
    /// Its name on the plugin's row and on the sheet.
    pub label: &'static str,
    /// What it does, as the sheet's "Turns on" line says it after the label.
    pub sheet: &'static [&'static str],
}

/// Every feature a plugin may turn on.
pub const FEATURES: &[FeatureDef] = &[FeatureDef {
    id: "recording",
    label: "Meeting recording",
    sheet: &["records the calls you choose (your microphone and the call's sound), transcribes on this computer, keeps text only."],
}];

/// Why `check` refuses a plugin.
pub const NEEDS_NEWER: &str = "Needs a newer Connect";

/// A feature's line on the permission sheet: never a `uses` key, so agreeing to it grants the
/// plugin nothing in `services`.
pub fn sheet_key(id: &str) -> String {
    format!("feature:{id}")
}

/// A feature the plugin's row names.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TurnsOn {
    pub id: &'static str,
    pub label: &'static str,
}

/// The known features a manifest turns on, each once, in its order.
pub fn turns_on(m: &Manifest) -> Vec<&'static FeatureDef> {
    let mut seen = BTreeSet::new();
    m.connect
        .iter()
        .flat_map(|c| &c.features)
        .filter_map(|f| FEATURES.iter().find(|d| d.id == f))
        .filter(|d| seen.insert(d.id))
        .collect()
}

/// `TurnsOn` for each feature `m` turns on.
pub fn row(m: &Manifest) -> Vec<TurnsOn> {
    turns_on(m)
        .into_iter()
        .map(|d| TurnsOn {
            id: d.id,
            label: d.label,
        })
        .collect()
}

/// Refuses a plugin that turns on a feature this Connect doesn't know, or needs a newer Connect
/// (`connect.min`, compared with `connect_version`; a `min` Connect can't read counts as newer).
pub fn check(m: &Manifest, connect_version: &str) -> Result<(), String> {
    let Some(c) = &m.connect else {
        return Ok(());
    };
    let known = c
        .features
        .iter()
        .all(|f| FEATURES.iter().any(|d| d.id == f));
    let min_met = c.min.as_deref().is_none_or(|min| {
        matches!(
            (Version::parse(min.trim()), Version::parse(connect_version)),
            (Ok(min), Ok(have)) if have >= min
        )
    });
    if known && min_met {
        Ok(())
    } else {
        Err(NEEDS_NEWER.into())
    }
}

/// The features on now: those of plugins installed, turned on and agreed to (the feature's sheet
/// line among the agreed keys) whose package this Connect still admits (`install::admission`).
pub fn active(paths: &PluginPaths, connect_version: &str) -> BTreeSet<String> {
    let Ok(reg) = Registry::load(paths) else {
        return BTreeSet::new();
    };
    let mut on = BTreeSet::new();
    for (id, p) in reg
        .installed
        .iter()
        .filter(|(id, p)| super::valid_id(id) && p.enabled)
    {
        let Some(m) = installed_manifest(paths, id, p).filter(|m| &m.id == id) else {
            continue;
        };
        if super::install::admission(&m, connect_version).is_err() {
            continue;
        }
        on.extend(
            turns_on(&m)
                .into_iter()
                .filter(|d| p.agreed.contains(&sheet_key(d.id)))
                .map(|d| d.id.to_string()),
        );
    }
    on
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::fake::FakeRunner;
    use crate::plugins::capabilities::sheet;
    use crate::plugins::commands::dispatch;
    use crate::plugins::host::Limits;
    use crate::plugins::install::admit;
    use crate::plugins::manager::PluginManager;
    use crate::plugins::manifest::{parse_manifest, MANIFEST_FILE};
    use crate::plugins::services::testing::{FakeGh, Opened, Picked};
    use crate::plugins::services::{http, Outside};
    use crate::plugins::testkit::{self, NoGit};
    use crate::workspace::models::{Operation, Request};
    use crate::workspace::{test_core, Core};
    use serde_json::{json, Value};
    use std::path::Path;
    use std::sync::Arc;

    /// Meeting Recorder's manifest as the plugins repo publishes it (spec §1, with the
    /// `agent.summary` Echo's `plugin check` wants beside its `agent/`).
    const MEETING_RECORDER: &str = r#"{
  "id": "meeting-recorder",
  "name": "Meeting Recorder",
  "version": "1.0.0",
  "echo": ">=0.10.7",
  "summary": "Records the Teams calls you choose and turns them into transcripts, notes and tasks in CodeMie Connect. Audio and transcription stay on this computer.",
  "icon": "icon.svg",
  "agent": { "summary": "Turns on meeting recording in CodeMie Connect; it has nothing for Claude to run." },
  "connect": { "min": "3.1.0", "features": ["recording"] }
}"#;

    fn write_package(dir: &Path, manifest: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(MANIFEST_FILE), manifest).unwrap();
        std::fs::write(
            dir.join("icon.svg"),
            "<svg xmlns=\"http://www.w3.org/2000/svg\"/>\n",
        )
        .unwrap();
    }

    fn parsed(manifest: &str) -> Manifest {
        let d = tempfile::tempdir().unwrap();
        write_package(d.path(), manifest);
        parse_manifest(d.path()).unwrap()
    }

    fn with_connect(connect: Value) -> String {
        let mut m: Value = serde_json::from_str(MEETING_RECORDER).unwrap();
        m["connect"] = connect;
        m.to_string()
    }

    /// A Connect with its plugin manager, and a folder marketplace offering one plugin.
    struct Chain {
        _dir: tempfile::TempDir,
        core: Arc<Core>,
        manager: Arc<PluginManager>,
        paths: PluginPaths,
        market: String,
    }

    impl Chain {
        fn new(manifest: &str) -> Chain {
            let dir = tempfile::tempdir().unwrap();
            let core = test_core(
                &dir.path().join("connect"),
                Arc::new(FakeRunner::new(vec![])),
                vec![],
            );
            let outside = Outside {
                picker: Arc::new(Picked::default()),
                signin: Arc::new(FakeGh::default()),
                http: http::Client::new(),
                codemie: Arc::new(Opened::default()).wire(&core.paths.private),
            };
            let manager = PluginManager::new(core.clone(), outside, Limits::default());
            let paths = PluginPaths::new(&core.paths.data, &core.paths.private);
            let id = serde_json::from_str::<Value>(manifest).unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string();
            let market = dir.path().join("market");
            write_package(&market.join("plugins").join(&id), manifest);
            testkit::write_catalog(&market, "local", &[(&id, &format!("./plugins/{id}"))]);
            let added = dispatch(&paths, &NoGit, "market_add", json!({"source": market})).unwrap();
            Chain {
                _dir: dir,
                core,
                manager,
                paths,
                market: added["name"].as_str().unwrap().to_string(),
            }
        }

        fn run(&self, op: &str, data: Value) -> Value {
            dispatch(&self.paths, &NoGit, op, data).unwrap()
        }

        /// Installs `id`, agreeing to every line of the sheet shown: `(inspect, installed)`.
        fn install(&self, id: &str) -> (Value, Value) {
            let inspect = self.run("inspect", json!({"market": self.market, "id": id}));
            let keys: Vec<Value> = inspect["sheet"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["key"].clone())
                .collect();
            let installed = self.run(
                "install",
                json!({"market": self.market, "id": id, "agreed": keys, "sheetHash": inspect["sheetHash"]}),
            );
            assert_eq!(installed["status"], "installed", "{installed}");
            self.run("set_enabled", json!({"id": id, "enabled": true}));
            (inspect, installed)
        }

        async fn snapshot_features(&self) -> Value {
            let answer = self
                .core
                .request(Request {
                    op: Operation::Snapshot,
                    workspace_id: Some("personal".into()),
                    expected_revision: None,
                    operation_id: None,
                    data: json!({}),
                })
                .await
                .unwrap();
            answer["snapshot"]["features"].clone()
        }
    }

    #[tokio::test]
    async fn manifest_without_connect_has_no_features() {
        let mut plain: Value = serde_json::from_str(MEETING_RECORDER).unwrap();
        plain.as_object_mut().unwrap().remove("connect");
        let m = parsed(&plain.to_string());
        assert!(m.connect.is_none());
        assert_eq!(check(&m, "3.1.0"), Ok(()));
        assert!(sheet(&m).unwrap().is_empty());

        let c = Chain::new(&plain.to_string());
        c.install("meeting-recorder");
        assert!(c.manager.features().is_empty());
        assert!(!c.core.feature_active("recording"));
        assert_eq!(c.snapshot_features().await, json!([]));
    }

    #[tokio::test]
    async fn manifest_with_recording_turns_it_on() {
        let m = parsed(MEETING_RECORDER);
        let connect = m.connect.as_ref().unwrap();
        assert_eq!(connect.min.as_deref(), Some("3.1.0"));
        assert_eq!(connect.features, ["recording"]);
        assert_eq!(check(&m, "3.1.0"), Ok(()));

        let c = Chain::new(MEETING_RECORDER);
        // Nothing is on before it is installed.
        assert!(!c.core.feature_active("recording"));
        let (inspect, _) = c.install("meeting-recorder");
        // Its sheet is the "Turns on" line, agreed to like any other.
        assert_eq!(
            inspect["sheet"],
            json!([{
                "key": "feature:recording",
                "text": "Meeting recording: records the calls you choose (your microphone and the call's sound), transcribes on this computer, keeps text only.",
                "support": {"status": "supported"},
            }])
        );
        assert_eq!(
            c.manager.features(),
            BTreeSet::from(["recording".to_string()])
        );
        assert!(c.core.feature_active("recording"));
        assert!(!c.core.feature_active("teleport"));
        assert_eq!(c.snapshot_features().await, json!(["recording"]));

        // What the window reads: the sheet with its "Turns on" line, and the row's "Turns on".
        let installed = c.run("installed", Value::Null);
        assert_eq!(
            installed[0]["turnsOn"],
            json!([{"id": "recording", "label": "Meeting recording"}])
        );
        let mut fixture = json!({"inspect": inspect, "installed": installed});
        let real = dunce::canonicalize(c._dir.path()).unwrap();
        testkit::pin_paths(
            &mut fixture,
            &[
                (real.as_path(), "/Users/taylor/Plugins"),
                (c._dir.path(), "/Users/taylor/Plugins"),
            ],
        );
        fixture["installed"][0]["installedAt"] = json!("2026-11-17T09:30:00Z");
        testkit::contract_fixture("plugins-feature.json", &fixture);
    }

    #[test]
    fn unknown_feature_needs_a_newer_connect() {
        let m = parsed(&with_connect(
            json!({"features": ["recording", "teleport"]}),
        ));
        assert_eq!(check(&m, "3.1.0"), Err("Needs a newer Connect".to_string()));
        // Where an install judges the package, in the sentence the window shows.
        let refused = admit(&m, "meeting-recorder").unwrap_err();
        assert_eq!(
            (refused.code.as_str(), refused.message.as_str()),
            ("incompatible", "Needs a newer Connect.")
        );
    }

    #[test]
    fn min_above_this_connect_needs_a_newer_connect() {
        let m = parsed(&with_connect(
            json!({"min": "3.2.0", "features": ["recording"]}),
        ));
        assert_eq!(check(&m, "3.1.0"), Err("Needs a newer Connect".to_string()));
        assert_eq!(check(&m, "3.2.0"), Ok(()));
        assert_eq!(check(&m, "4.0.1"), Ok(()));
        let unreadable = parsed(&with_connect(json!({"min": "soon", "features": []})));
        assert_eq!(
            check(&unreadable, "3.1.0"),
            Err("Needs a newer Connect".to_string())
        );
        let no_min = parsed(&with_connect(json!({"features": ["recording"]})));
        assert_eq!(check(&no_min, "3.1.0"), Ok(()));
    }

    #[tokio::test]
    async fn disabled_plugin_turns_nothing_on() {
        let c = Chain::new(MEETING_RECORDER);
        c.install("meeting-recorder");
        assert!(c.core.feature_active("recording"));
        c.run(
            "set_enabled",
            json!({"id": "meeting-recorder", "enabled": false}),
        );
        assert!(c.manager.features().is_empty());
        assert!(!c.core.feature_active("recording"));
        assert_eq!(c.snapshot_features().await, json!([]));
    }

    /// A reply-context plugin as the plugins repo publishes it: `plugin.json`, a `connect.min`
    /// and no Connect feature. Reply context is an optional engine feature (`requires`), not a
    /// `connect.features` id: it installs from a marketplace, and its `provide` registers.
    #[tokio::test]
    async fn reply_context_plugin_installs_from_plugin_json_and_provides() {
        let manifest = json!({
            "id": "voice-notes",
            "name": "Voice Notes",
            "version": "1.0.0",
            "summary": "Adds your style notes to reply drafts.",
            "icon": "icon.svg",
            "main": "main.js",
            "requires": ["reply_context"],
            "provides": ["reply-context"],
            "uses": {
                "folders": {"what": "notes folders"},
                "replyContext": {"text": true, "sent": true},
            },
            "connect": {"min": "3.1.0"},
        })
        .to_string();
        let main = "export function apply(ctx) {\n  ctx.replyContext.provide({ sources: [{ id: 'style', name: 'Style' }], contribute: () => 'x' })\n}\n";
        let d = tempfile::tempdir().unwrap();
        write_package(d.path(), &manifest);
        std::fs::write(d.path().join("main.js"), main).unwrap();
        let m = parse_manifest(d.path()).unwrap();
        assert_eq!(check(&m, "3.1.0"), Ok(()));
        assert!(turns_on(&m).is_empty());
        let c = Chain::new(&manifest);
        std::fs::write(
            c._dir
                .path()
                .join("market/plugins/voice-notes")
                .join("main.js"),
            main,
        )
        .unwrap();
        let (inspect, _) = c.install("voice-notes");
        let keys: Vec<&str> = inspect["sheet"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["key"].as_str().unwrap())
            .collect();
        assert_eq!(
            keys,
            [
                "folders",
                "replyContext",
                "replyContext.sent",
                "replyContext.text"
            ]
        );
        // Read-only folders by default (`"write": true` asks for more).
        assert_eq!(
            inspect["sheet"][0]["text"],
            "Read files in the notes folders you choose"
        );
        c.manager.reload().await;
        assert_eq!(
            c.manager.loaded(),
            ["voice-notes"],
            "{:?}",
            c.manager.problems()
        );
        assert_eq!(c.manager.services().reply_plugins(), ["voice-notes"]);
        let ids: Vec<String> = c
            .manager
            .services()
            .reply_sources("voice-notes")
            .into_iter()
            .map(|d| d.id)
            .collect();
        assert_eq!(ids, ["style"]);
        // It turns no Connect feature on.
        assert!(c.manager.features().is_empty());
    }

    /// A plugin whose package this Connect no longer admits turns nothing on, though it is
    /// turned on and its "Turns on" line agreed to.
    #[tokio::test]
    async fn a_plugin_refused_by_admission_counts_no_features() {
        let c = Chain::new(MEETING_RECORDER);
        c.install("meeting-recorder");
        assert!(c.core.feature_active("recording"));
        let mut needy: Value = serde_json::from_str(MEETING_RECORDER).unwrap();
        needy["requires"] = json!(["sessions"]);
        let dir = c.paths.installed().join("meeting-recorder").join("1.0.0");
        std::fs::write(dir.join(MANIFEST_FILE), needy.to_string()).unwrap();
        assert!(!c.manager.features().contains("recording"));
    }

    #[test]
    fn echo_fields_still_parse_with_connect_block() {
        let mut echo: Value = serde_json::from_str(MEETING_RECORDER).unwrap();
        echo.as_object_mut().unwrap().remove("connect");
        echo["uses"] = json!({
            "network": {"hosts": ["api.example.com"]},
            "events": {"on": ["transcribed"]},
        });
        echo["settings"] = json!([{"key": "who", "label": "Who", "type": "string"}]);
        let mut both = echo.clone();
        both["connect"] = json!({"min": "3.1.0", "features": ["recording"]});

        let plain = parsed(&echo.to_string());
        let m = parsed(&both.to_string());
        assert_eq!(m.settings[0].key, "who");
        assert_eq!(m.uses, plain.uses);
        let lines = sheet(&m).unwrap();
        // "Turns on" first, then the `uses` lines word for word as without the block.
        assert_eq!(lines[0].key, "feature:recording");
        assert_eq!(lines[1..], sheet(&plain).unwrap()[..]);
    }
}
