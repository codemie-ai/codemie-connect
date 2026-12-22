//! Installs Connect's own plugins (the `codemie-connect-plugins` repository) from a checkout, as
//! the user would from a folder marketplace; nothing of them is copied into this repository.
//!
//! - `CONNECT_CODEMIE_PLUGINS_DIR`: the checkout (the folder with `marketplace.json`). When
//!   it is unset, the test prints `skipped:` and passes.
//!
//! Meeting Recorder is installed into a temp data root with every line of its sheet agreed to,
//! turned on, and loaded by the real `PluginManager` over a real `Core`, which must then say
//! that recording is on; turned off, it is off again.
use app_lib::plugins::git::CliGit;
use app_lib::plugins::host::Limits;
use app_lib::plugins::install::{self, sheet_hash, Agreement, Outcome};
use app_lib::plugins::manager::PluginManager;
use app_lib::plugins::market;
use app_lib::plugins::registry::PluginPaths;
use app_lib::plugins::services::Outside;
use app_lib::testing::{self, FakeGh, FakeRunner, HttpClient, Opened, Picked};
use std::sync::Arc;

#[tokio::test]
async fn meeting_recorder_turns_recording_on() {
    let Some(dir) = std::env::var("CONNECT_CODEMIE_PLUGINS_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
    else {
        eprintln!("skipped: set CONNECT_CODEMIE_PLUGINS_DIR to a codemie-connect-plugins checkout");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let core = testing::core(
        &tmp.path().join("data"),
        Arc::new(FakeRunner::new(Vec::new())),
        vec![],
    );
    let paths = PluginPaths::new(&core.paths.data, &core.paths.private);
    // A folder is read where it is: nothing is fetched.
    let m = market::add(&paths, &CliGit::default(), &dir).unwrap();

    let offer = install::offer(&paths, &m, "meeting-recorder").unwrap();
    assert!(offer.refusal.is_none(), "refused: {:?}", offer.refusal);
    assert_eq!(offer.sheet[0].key, "feature:recording", "{:?}", offer.sheet);
    let keys: Vec<String> = offer.sheet.iter().map(|l| l.key.clone()).collect();
    let hash = sheet_hash(&offer.sheet);
    let agreement = Agreement {
        keys: &keys,
        sheet_hash: &hash,
    };
    let out = install::install(&paths, &m.name, "meeting-recorder", agreement).unwrap();
    assert!(matches!(out, Outcome::Installed(ref id) if id == "meeting-recorder"));
    install::set_enabled(&paths, "meeting-recorder", true).unwrap();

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
        "didn't load: {:?}",
        manager.problems()
    );
    assert!(core.feature_active("recording"));

    install::set_enabled(&paths, "meeting-recorder", false).unwrap();
    assert!(!core.feature_active("recording"));
}
