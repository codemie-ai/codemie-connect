// Node and the CLI are not inside the app; they are installed on first launch.
// macOS: ~/Library/Application Support/CodeMie/runtime, `node`/`cli` symlinks
// into versioned dirs. Windows: %LOCALAPPDATA%\CodeMie\runtime\<key>\ (one
// dir per CLI+Node version, no symlinks, which need Developer Mode or admin).
// Both download Node from nodejs.org (pinned SHA-256) and install the pinned
// CLI from npm; the update schedule (`crate::updates`) moves it to newer ones.
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::AppHandle;

use crate::error::{CmdResult, InstallerError};

#[cfg(not(windows))]
use mac as imp;
#[cfg(windows)]
use win as imp;

pub(crate) use shared::REGISTRY_LATEST;

/// True when nothing has to be installed before the app can run the CLI.
#[tauri::command]
pub fn runtime_ready(state: tauri::State<'_, crate::state::AppState>) -> CmdResult<bool> {
    imp::runtime_ready(state.existing_cli_detected)
}

/// First launch (or an app update that pins a newer Node or CLI): installs what
/// is missing. Emits `runtime:progress`.
#[tauri::command]
pub async fn ensure_runtime(
    app: AppHandle,
    state: tauri::State<'_, crate::state::AppState>,
    updates: tauri::State<'_, crate::updates::Updates>,
) -> CmdResult<()> {
    let _guard = RUNTIME_OPERATION_LOCK.lock().await;
    let result = imp::ensure_runtime(app).await;
    match &result {
        Err(e) => {
            crate::commands::logger::write_line(&format!("runtime install failed: {e}"), "stderr")
        }
        // The update schedule learns the version from the install itself: no CLI run, no check.
        Ok(()) if !state.existing_cli_detected => {
            if let Some(version) = imp::installed_cli_version() {
                updates.record_cli(version);
            }
        }
        Ok(()) => {}
    }
    result
}

/// Installs a newer CLI from npm, if there is one ("too old → Update").
/// Returns the version it moved to.
#[tauri::command]
pub async fn update_cli(
    state: tauri::State<'_, crate::state::AppState>,
    updates: tauri::State<'_, crate::updates::Updates>,
) -> CmdResult<Option<String>> {
    let _guard = RUNTIME_OPERATION_LOCK.lock().await;
    let result = imp::update_cli(state.existing_cli_detected).await;
    match &result {
        Ok(Some(version)) => updates.record_cli(version.clone()),
        // Windows: installed beside the CLI in use; the schedule switches to it once it's free.
        Err(InstallerError::SwitchPending { version, message }) => {
            updates.switch_waits(version.clone(), message.clone())
        }
        _ => {}
    }
    result
}

/// Installs `version` of Connect's own CLI copy and switches to it; the update schedule calls
/// this after a check found that version. Returns the version that runs now.
pub(crate) async fn install_cli_version(version: &str) -> CmdResult<String> {
    let _guard = RUNTIME_OPERATION_LOCK.lock().await;
    let result = imp::install_cli_version(version).await;
    match &result {
        Ok(v) => {
            crate::commands::logger::write_line(&format!("CodeMie CLI updated to {v}"), "info")
        }
        // Logged where it waits, with why.
        Err(InstallerError::SwitchPending { .. }) => {}
        Err(e) => crate::commands::logger::write_line(
            &format!("CodeMie CLI update to {version} failed: {e}"),
            "stderr",
        ),
    }
    result
}

/// At launch, before anything uses the CLI: finishes a switch to a new CLI version that stopped
/// half-way or couldn't run (Windows), also when the person has their own CLI. Answers the
/// version it switched to, or `SwitchPending` when the CLI is still in use; `None` when there was
/// nothing to switch. Only renames, so it is quick; `remove_stale_at_launch` deletes later.
pub(crate) fn recover_at_launch() -> Option<CmdResult<String>> {
    // Nothing else runs this early, and the main thread never waits for this lock.
    let _guard = RUNTIME_OPERATION_LOCK.try_lock().ok()?;
    imp::recover_at_launch()
}

/// At launch: removes what earlier updates replaced and what an install quit half-way left, also
/// when the person has their own CLI. Never while an install runs.
pub(crate) async fn remove_stale_at_launch() {
    let _guard = RUNTIME_OPERATION_LOCK.lock().await;
    imp::remove_stale_at_launch().await;
}

/// The folder holding Connect's own Node binary (`runtime/node/bin` on macOS, `runtime/<key>/node`
/// on Windows), for subprocesses that need Node even when the machine has no system Node.
pub(crate) fn node_bin_dir() -> Option<std::path::PathBuf> {
    #[cfg(not(windows))]
    {
        let home = crate::ai::discover::home_dir();
        (!home.as_os_str().is_empty()).then(|| mac::runtime_base(&home).join("node").join("bin"))
    }
    #[cfg(windows)]
    {
        win::runtime_dir().ok().map(|d| win::node_dir(&d))
    }
}

/// The folder holding Connect's own `codemie` shims (`runtime/cli/node_modules/.bin` on macOS,
/// `runtime/<key>/cli/node_modules/.bin` on Windows), so `find_codemie_program_in` compares
/// Connect's managed CLI version alongside any user-installed CLI.
pub(crate) fn cli_bin_dir_for_home(home: &std::path::Path) -> Option<std::path::PathBuf> {
    #[cfg(not(windows))]
    {
        (!home.as_os_str().is_empty()).then(|| {
            mac::runtime_base(home)
                .join("cli")
                .join("node_modules")
                .join(".bin")
        })
    }
    #[cfg(windows)]
    {
        let _ = home;
        win::runtime_dir()
            .ok()
            .map(|d| d.join("cli").join("node_modules").join(".bin"))
    }
}

static RUNTIME_OPERATION_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The folders with what Connect starts or loads as a program itself, apart from the hidden ones in
/// the home folder: its Node and CLI (on Windows with the `bin` and `npm-prefix` beside them), the
/// scripts it has Terminal open (`terminal_launch.rs`), and the app with its speech library.
pub(crate) fn program_dirs() -> Vec<std::path::PathBuf> {
    #[cfg(not(windows))]
    let (runtime, scripts) = {
        let home = crate::ai::discover::home_dir();
        let home = Some(home.as_path()).filter(|home| !home.as_os_str().is_empty());
        let scripts =
            |home: &std::path::Path| home.join("Library/Caches/com.epam.codemie.installer");
        (home.map(mac::runtime_base), home.map(scripts))
    };
    #[cfg(windows)]
    let (runtime, scripts) = (win::runtime_base().ok(), None);
    // A development build lies in its repository, which its developer may give to a plugin.
    let exe = std::env::current_exe().ok();
    let app = exe.filter(|_| !cfg!(debug_assertions));
    let runtime = runtime.and_then(|base| Some(base.parent()?.to_path_buf()));
    let all = [runtime, scripts, app.and_then(|exe| app_dir(&exe))];
    all.into_iter().flatten().collect()
}

/// The app that `exe` belongs to: its bundle on macOS, else the folder it was installed to.
fn app_dir(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let is_bundle = |p: &&std::path::Path| p.extension().is_some_and(|ending| ending == "app");
    let dir = exe.ancestors().find(is_bundle).or_else(|| exe.parent())?;
    Some(dir.into())
}

/// Windows: the renames that switch Connect's CLI copy to a new version run (`swap`), for
/// milliseconds unless a virus scanner holds the files. Quit and close wait for them, and
/// data-folder restarts refuse meanwhile (`workspace::switch_holds`). Never set on macOS.
static CLI_SWITCHING: AtomicBool = AtomicBool::new(false);

/// A CLI switch's renames run now.
pub(crate) fn cli_switching() -> bool {
    CLI_SWITCHING.load(Ordering::SeqCst)
}

/// Waits up to `limit` for a CLI switch's renames to end. True when none runs.
pub(crate) fn wait_for_switch(limit: Duration) -> bool {
    wait_until_clear(&CLI_SWITCHING, limit)
}

fn wait_until_clear(flag: &AtomicBool, limit: Duration) -> bool {
    let until = std::time::Instant::now() + limit;
    while flag.load(Ordering::SeqCst) {
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[cfg(test)]
mod switching_tests {
    use super::*;

    #[test]
    fn the_app_is_its_bundle_or_the_folder_of_its_program() {
        for (exe, dir) in [
            (
                "/Applications/Connect.app/Contents/MacOS/connect",
                "/Applications/Connect.app",
            ),
            ("/opt/connect/connect", "/opt/connect"),
        ] {
            assert_eq!(app_dir(exe.as_ref()).unwrap(), std::path::Path::new(dir));
        }
    }

    #[test]
    fn the_wait_ends_when_the_renames_do_or_at_its_limit() {
        static FLAG: AtomicBool = AtomicBool::new(false);
        assert!(
            wait_until_clear(&FLAG, Duration::ZERO),
            "nothing to wait for"
        );
        FLAG.store(true, Ordering::SeqCst);
        let clears = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(60));
            FLAG.store(false, Ordering::SeqCst);
        });
        assert!(wait_until_clear(&FLAG, Duration::from_secs(10)));
        clears.join().unwrap();
        FLAG.store(true, Ordering::SeqCst);
        let started = std::time::Instant::now();
        assert!(!wait_until_clear(&FLAG, Duration::from_millis(50)));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}

/// Version helpers both platforms use to decide and verify a CLI update.
mod shared {
    pub(crate) const REGISTRY_LATEST: &str = "https://registry.npmjs.org/@codemieai/code/latest";

    /// The last non-empty line of `codemie --version` is the version; a first run
    /// in a new HOME prints migration notes above it.
    pub(super) fn reports_version(stdout: &str, version: &str) -> bool {
        stdout.lines().rev().map(str::trim).find(|l| !l.is_empty()) == Some(version)
    }

    /// `a` is newer than `b`, comparing dot-separated numbers.
    pub(super) fn newer(a: &str, b: &str) -> bool {
        let parse =
            |v: &str| -> Vec<u64> { v.split('.').map(|p| p.parse().unwrap_or(0)).collect() };
        parse(a) > parse(b)
    }
}

/// Connect's CLI copy on Windows is `<runtime dir>\cli`, with no links to switch. A new version
/// is installed into a stage beside the runtime dir (`<base>\.update-<version>-…\cli`), started
/// once, marked validated, then switched in with two renames: the live folder aside to
/// `.old-cli`, the new one in. A folder a process still uses can't be renamed, and Connect can
/// stop between the renames, so a validated stage is kept until its switch lands, and `.old-cli`
/// is only ever deleted next to a complete `cli`. Switching only renames, so it is quick at
/// launch too; `remove_leftovers` deletes what it left. Compiled everywhere so its tests run on
/// every platform; only the Windows runtime uses it.
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
mod swap {
    use std::cmp::Ordering;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;

    use super::shared::newer;
    use crate::error::{CmdResult, InstallerError};
    use crate::updates::Holding;

    /// Written into a stage once its CLI ran and printed its version: that version.
    const VALIDATED: &str = ".validated";
    /// How a stage's name starts, beside the runtime dir.
    const STAGE: &str = ".update-";
    /// Where the live CLI goes during a switch; it stays there while a process still uses it.
    const ASIDE: &str = ".old-cli";
    /// How the name of a folder in the runtime dir starts once nothing needs it: an incomplete
    /// `cli` that `.old-cli` replaced, or a `.old-cli` an earlier switch left. `remove_leftovers`
    /// deletes them.
    const TRASH: &str = ".removing-";

    /// A new name for a folder `remove_leftovers` deletes.
    fn trash(dir: &Path) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        dir.join(format!("{TRASH}{}-{nanos}", std::process::id()))
    }

    /// A rename; `retry` lets it wait out a virus scanner that holds the files (`rename_retry`).
    pub type Rename<'a> = &'a dyn Fn(&Path, &Path, bool) -> std::io::Result<()>;

    /// The rename the runtime uses: once, or with `rename_retry`'s waits.
    pub fn rename(from: &Path, to: &Path, retry: bool) -> std::io::Result<()> {
        if retry {
            rename_retry(from, to)
        } else {
            std::fs::rename(from, to)
        }
    }

    /// Renames with retries for virus-scanner hold windows.
    pub fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
        let mut last = None;
        for i in 0..5 {
            match std::fs::rename(from, to) {
                Ok(()) => return Ok(()),
                Err(e) => last = Some(e),
            }
            std::thread::sleep(Duration::from_millis(200 * (i + 1)));
        }
        Err(last.unwrap())
    }

    /// The CLI's entry file in a `cli` folder.
    pub fn entry(cli: &Path) -> PathBuf {
        package(cli).join("bin").join("codemie.js")
    }

    fn package(cli: &Path) -> PathBuf {
        cli.join("node_modules").join("@codemieai").join("code")
    }

    /// A `cli` folder npm finished: its entry file is there.
    fn complete(cli: &Path) -> bool {
        entry(cli).is_file()
    }

    /// The CLI version installed in the runtime `dir`.
    pub fn installed_version(dir: &Path) -> Option<String> {
        version_in(&dir.join("cli"))
    }

    fn version_in(cli: &Path) -> Option<String> {
        std::fs::read_to_string(package(cli).join("package.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| v["version"].as_str().map(str::to_string))
    }

    /// How a switch ended.
    #[derive(Debug, PartialEq)]
    pub enum Switch {
        /// The new CLI runs now. The old one in `.old-cli` and the emptied stage wait for
        /// `remove_leftovers`.
        Done,
        /// The new CLI is still in its stage, validated, and why, for the log: the live one
        /// couldn't be moved (a process uses it), or the new one couldn't be moved in, and the
        /// old one went back or waits in `.old-cli` for `recover`.
        Kept(String),
    }

    /// Puts `.old-cli` back when a switch stopped between its renames (Connect quit or was
    /// killed, or the rollback failed): `cli` missing or incomplete, `.old-cli` complete. Runs
    /// before anything deletes leftovers or switches. Holds `switching` while it renames.
    pub fn recover(dir: &Path, rename: Rename, switching: &AtomicBool) {
        let (live, aside) = (dir.join("cli"), dir.join(ASIDE));
        if complete(&live) || !complete(&aside) {
            return;
        }
        let _holding = Holding::new(switching);
        if live.exists() && rename(&live, &trash(dir), true).is_err() {
            return;
        }
        let _ = rename(&aside, &live, true);
    }

    fn by_version(a: &str, b: &str) -> Ordering {
        if newer(a, b) {
            Ordering::Greater
        } else if newer(b, a) {
            Ordering::Less
        } else {
            Ordering::Equal
        }
    }

    /// The stages beside `dir` whose CLI was installed and started, with their versions.
    fn validated(dir: &Path) -> Vec<(PathBuf, String)> {
        let Some(Ok(entries)) = dir.parent().map(std::fs::read_dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(STAGE))
            .filter_map(|e| {
                let version = std::fs::read_to_string(e.path().join(VALIDATED)).ok()?;
                Some((e.path(), version.trim().to_string()))
            })
            .filter(|(stage, _)| complete(&stage.join("cli")))
            .collect()
    }

    /// The stage validated for `version` beside `dir`, left by a switch that couldn't finish.
    pub fn stage_for(dir: &Path, version: &str) -> Option<PathBuf> {
        validated(dir)
            .into_iter()
            .find(|(_, v)| v == version)
            .map(|(stage, _)| stage)
    }

    /// The newest validated stage newer than the CLI in `dir` (or the one waiting aside, while
    /// it can't be put back): what the next switch moves in. None when `dir` holds no CLI, as
    /// before a new runtime is installed: the stages there belong to another one.
    fn pending(dir: &Path) -> Option<(PathBuf, String)> {
        let current = installed_version(dir).or_else(|| version_in(&dir.join(ASIDE)))?;
        validated(dir)
            .into_iter()
            .filter(|(_, v)| newer(v, &current))
            .max_by(|(_, a), (_, b)| by_version(a, b))
    }

    /// Installs `version` into a new stage beside `dir` (`install`), checks it runs
    /// (`validate`), marks it validated and switches it in. A failed install or check removes
    /// the stage and leaves the live CLI as it was. Only the switch holds `switching`.
    pub fn apply_update(
        dir: &Path,
        version: &str,
        install: impl FnOnce(&Path) -> CmdResult<()>,
        validate: impl FnOnce(&Path) -> bool,
        rename: Rename,
        switching: &AtomicBool,
    ) -> CmdResult<Switch> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let stage = dir.with_file_name(format!("{STAGE}{version}-{}-{nanos}", std::process::id()));
        let staged = (|| {
            let new = stage.join("cli");
            std::fs::create_dir_all(&new).map_err(|e| {
                InstallerError::Other(format!(
                    "create the update folder failed at {}: {e}",
                    new.display()
                ))
            })?;
            install(&stage)?;
            if !validate(&stage) {
                return Err(InstallerError::Other(format!(
                    "the downloaded CLI {version} does not report that version"
                )));
            }
            std::fs::write(stage.join(VALIDATED), version).map_err(|e| {
                InstallerError::Other(format!(
                    "mark the update checked failed at {}: {e}",
                    stage.display()
                ))
            })
        })();
        if let Err(e) = staged {
            let _ = std::fs::remove_dir_all(&stage);
            return Err(e);
        }
        Ok(switch(dir, &stage, rename, switching))
    }

    /// Switches the CLI in `dir` to the validated one in `stage`: the live folder aside, the new
    /// one in. It only renames; `remove_leftovers` deletes the old CLI and the emptied stage. The
    /// first rename is tried once: a folder a process uses can't move, and the next attempt
    /// comes from a later tick, not from waiting here. If the second fails, the old CLI goes
    /// back. Either way the stage stays for another attempt. Holds `switching` from the first
    /// rename to the last, so quit and close wait for them.
    pub fn switch(dir: &Path, stage: &Path, rename: Rename, switching: &AtomicBool) -> Switch {
        recover(dir, rename, switching);
        let (live, aside, new) = (dir.join("cli"), dir.join(ASIDE), stage.join("cli"));
        if !complete(&live) && complete(&aside) {
            // `recover` couldn't put the old one back: it stays aside for the next attempt.
            return Switch::Kept(format!(
                "putting the old CLI back failed at {}",
                aside.display()
            ));
        }
        // What is left aside now is a leftover: out of the way, for `remove_leftovers`.
        if aside.exists() {
            if let Err(e) = rename(&aside, &trash(dir), false) {
                return Switch::Kept(format!(
                    "moving the CLI an earlier update left out of the way failed at {}: {e}",
                    aside.display()
                ));
            }
        }
        let _holding = Holding::new(switching);
        let moved_aside = live.exists();
        if moved_aside {
            if let Err(e) = rename(&live, &aside, false) {
                return Switch::Kept(format!(
                    "moving the CLI in use aside failed at {}: {e}",
                    live.display()
                ));
            }
        }
        if let Err(e) = rename(&new, &live, true) {
            let back = match moved_aside {
                true => rename(&aside, &live, true)
                    .err()
                    .map(|b| format!("; putting the old one back failed too: {b}"))
                    .unwrap_or_default(),
                false => String::new(),
            };
            return Switch::Kept(format!(
                "moving the new CLI into place failed at {}: {e}{back}",
                live.display()
            ));
        }
        Switch::Done
    }

    /// What updates left in and beside `dir`: `.old-cli` once `cli` is complete, what a switch
    /// put out of the way, and every stage but the one the next switch moves in.
    pub fn remove_leftovers(dir: &Path) {
        if complete(&dir.join("cli")) {
            let _ = std::fs::remove_dir_all(dir.join(ASIDE));
        }
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                if e.file_name().to_string_lossy().starts_with(TRASH) {
                    let _ = std::fs::remove_dir_all(e.path());
                }
            }
        }
        let keep = pending(dir).map(|(stage, _)| stage);
        let Some(Ok(entries)) = dir.parent().map(std::fs::read_dir) else {
            return;
        };
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with(STAGE) && Some(e.path()) != keep {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }

    /// At launch, before anything uses the CLI: puts `.old-cli` back after a switch that stopped
    /// half-way, then switches to the stage an earlier switch couldn't move in. Answers that
    /// stage's version and how its switch went; `None` when there was none. Only renames:
    /// `remove_leftovers` deletes afterwards, off the main thread.
    pub fn at_launch(
        dir: &Path,
        rename: Rename,
        switching: &AtomicBool,
    ) -> Option<(String, Switch)> {
        recover(dir, rename, switching);
        let (stage, version) = pending(dir)?;
        Some((version, switch(dir, &stage, rename, switching)))
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::cell::RefCell;
        use std::sync::atomic::Ordering::SeqCst;

        /// The switch flag of the tests that don't look at it.
        static HOLD: AtomicBool = AtomicBool::new(false);

        /// A complete `cli` folder of `version` in `dir`.
        fn cli(dir: &Path, version: &str) {
            let cli = dir.join("cli");
            std::fs::create_dir_all(entry(&cli).parent().unwrap()).unwrap();
            std::fs::write(entry(&cli), "x").unwrap();
            std::fs::write(
                package(&cli).join("package.json"),
                format!(r#"{{"version":"{version}"}}"#),
            )
            .unwrap();
        }

        /// A runtime dir (`<t>\key`) with CLI 0.17.5.
        fn runtime(t: &Path) -> PathBuf {
            let dir = t.join("key");
            cli(&dir, "0.17.5");
            dir
        }

        /// A stage beside `dir` with a complete CLI of `version`, validated or not.
        fn stage(dir: &Path, version: &str, checked: bool) -> PathBuf {
            let stage = dir.with_file_name(format!("{STAGE}{version}-1-1"));
            cli(&stage, version);
            if checked {
                std::fs::write(stage.join(VALIDATED), version).unwrap();
            }
            stage
        }

        fn names(t: &Path) -> Vec<String> {
            let mut names: Vec<_> = std::fs::read_dir(t)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }

        fn real(from: &Path, to: &Path, _: bool) -> std::io::Result<()> {
            std::fs::rename(from, to)
        }

        /// A rename that refuses the moves `refuse` names by folder name (`cli` -> `cli` is the
        /// stage's CLI moving in), as Windows refuses to move a folder a process uses, and
        /// records every attempt (`from`, `to`, `retry`).
        struct Script {
            refuse: Vec<(&'static str, &'static str)>,
            tried: RefCell<Vec<(String, String, bool)>>,
        }

        impl Script {
            fn refusing(refuse: &[(&'static str, &'static str)]) -> Self {
                Self {
                    refuse: refuse.to_vec(),
                    tried: RefCell::default(),
                }
            }

            fn rename(&self, from: &Path, to: &Path, retry: bool) -> std::io::Result<()> {
                let name = |p: &Path| p.file_name().unwrap().to_string_lossy().into_owned();
                let (from_name, to_name) = (name(from), name(to));
                let refused = self
                    .refuse
                    .iter()
                    .any(|(f, t)| from_name == *f && to_name == *t);
                self.tried.borrow_mut().push((from_name, to_name, retry));
                if refused {
                    return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
                }
                std::fs::rename(from, to)
            }
        }

        #[test]
        fn an_update_swaps_in_the_new_cli_and_cleans_up() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            let switched = apply_update(
                &dir,
                "0.18.0",
                |s| {
                    cli(s, "0.18.0");
                    Ok(())
                },
                |_| true,
                &real,
                &HOLD,
            )
            .unwrap();
            assert_eq!(switched, Switch::Done);
            assert_eq!(installed_version(&dir).as_deref(), Some("0.18.0"));
            remove_leftovers(&dir);
            assert_eq!(names(t.path()), ["key"], "no stage left");
            assert_eq!(names(&dir), ["cli"], "no .old-cli left");
        }

        #[test]
        fn a_failed_install_or_check_keeps_the_old_cli_and_drops_the_stage() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            let r = apply_update(
                &dir,
                "0.18.0",
                |_| Err(InstallerError::Other("npm failed".into())),
                |_| true,
                &real,
                &HOLD,
            );
            assert!(r.is_err());
            let r = apply_update(
                &dir,
                "0.18.0",
                |s| {
                    cli(s, "0.18.0");
                    Ok(())
                },
                |_| false,
                &real,
                &HOLD,
            );
            assert!(r.is_err());
            assert_eq!(installed_version(&dir).as_deref(), Some("0.17.5"));
            assert_eq!(names(t.path()), ["key"]);
        }

        /// A3: only the renames hold quit and close, not npm or the check.
        #[test]
        fn only_the_renames_hold_quit() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            let switching = AtomicBool::new(false);
            let held = RefCell::new(Vec::new());
            let switched = apply_update(
                &dir,
                "0.18.0",
                |s| {
                    held.borrow_mut().push(("install", switching.load(SeqCst)));
                    cli(s, "0.18.0");
                    Ok(())
                },
                |_| {
                    held.borrow_mut().push(("check", switching.load(SeqCst)));
                    true
                },
                &|f, to, r| {
                    held.borrow_mut().push(("rename", switching.load(SeqCst)));
                    real(f, to, r)
                },
                &switching,
            )
            .unwrap();
            assert_eq!(switched, Switch::Done);
            assert_eq!(
                *held.borrow(),
                [
                    ("install", false),
                    ("check", false),
                    ("rename", true),
                    ("rename", true)
                ]
            );
            assert!(!switching.load(SeqCst), "let go after the switch");

            // A switch that waits lets go too.
            let new = stage(&dir, "0.18.1", true);
            let in_use = Script::refusing(&[("cli", ASIDE)]);
            let switched = switch(&dir, &new, &|f, to, r| in_use.rename(f, to, r), &switching);
            assert!(matches!(switched, Switch::Kept(_)));
            assert!(!switching.load(SeqCst));
        }

        /// At launch the switch only renames: the old CLI and the emptied stage are deleted after,
        /// off the main thread (`remove_leftovers`).
        #[test]
        fn a_launch_switch_only_renames_and_the_cleanup_deletes_after() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            let new = stage(&dir, "0.18.0", true);
            let (version, switched) = at_launch(&dir, &real, &HOLD).unwrap();
            assert_eq!((version.as_str(), switched), ("0.18.0", Switch::Done));
            assert_eq!(installed_version(&dir).as_deref(), Some("0.18.0"));
            assert_eq!(version_in(&dir.join(ASIDE)).as_deref(), Some("0.17.5"));
            assert!(new.exists(), "the stage is still there");
            assert!(
                at_launch(&dir, &real, &HOLD).is_none(),
                "nothing left to switch"
            );

            remove_leftovers(&dir);
            assert_eq!(installed_version(&dir).as_deref(), Some("0.18.0"));
            assert_eq!(names(&dir), ["cli"]);
            assert_eq!(names(t.path()), ["key"]);
        }

        /// An earlier switch's `.old-cli` is still there (Connect quit before the cleanup): the
        /// launch moves it out of the way instead of deleting it.
        #[test]
        fn a_launch_switch_moves_an_earlier_old_cli_out_of_the_way() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            let older = t.path().join("older");
            cli(&older, "0.17.4");
            std::fs::rename(older.join("cli"), dir.join(ASIDE)).unwrap();
            std::fs::remove_dir(&older).unwrap();
            stage(&dir, "0.18.0", true);
            let (_, switched) = at_launch(&dir, &real, &HOLD).unwrap();
            assert_eq!(switched, Switch::Done);
            assert_eq!(installed_version(&dir).as_deref(), Some("0.18.0"));
            assert_eq!(version_in(&dir.join(ASIDE)).as_deref(), Some("0.17.5"));
            let trashed: Vec<_> = names(&dir)
                .into_iter()
                .filter(|n| n.starts_with(TRASH))
                .collect();
            assert_eq!(trashed.len(), 1, "0.17.4 moved, not deleted");
            assert_eq!(
                version_in(&dir.join(&trashed[0])).as_deref(),
                Some("0.17.4")
            );

            remove_leftovers(&dir);
            assert_eq!(names(&dir), ["cli"]);
            assert_eq!(names(t.path()), ["key"]);
        }

        /// A1: a process uses the CLI, so it can't be moved aside. The checked install is kept,
        /// and the next attempt only switches.
        #[test]
        fn a_cli_in_use_keeps_the_checked_stage_and_the_retry_only_switches() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            let in_use = Script::refusing(&[("cli", ASIDE)]);
            let switched = apply_update(
                &dir,
                "0.18.0",
                |s| {
                    cli(s, "0.18.0");
                    Ok(())
                },
                |_| true,
                &|f, to, r| in_use.rename(f, to, r),
                &HOLD,
            )
            .unwrap();
            assert!(
                matches!(&switched, Switch::Kept(why) if why.contains("moving the CLI in use aside")),
                "{switched:?}"
            );
            assert_eq!(
                *in_use.tried.borrow(),
                [("cli".into(), ASIDE.into(), false)],
                "tried once, without waiting"
            );
            assert_eq!(installed_version(&dir).as_deref(), Some("0.17.5"));
            let kept = stage_for(&dir, "0.18.0").expect("the checked stage is kept");
            assert_eq!(stage_for(&dir, "0.18.1"), None);
            // Nothing removes it while it is the one to switch to.
            remove_leftovers(&dir);
            assert!(kept.exists());

            // Free now: only the switch runs.
            assert_eq!(switch(&dir, &kept, &real, &HOLD), Switch::Done);
            assert_eq!(installed_version(&dir).as_deref(), Some("0.18.0"));
            remove_leftovers(&dir);
            assert_eq!(names(t.path()), ["key"]);
            assert_eq!(names(&dir), ["cli"]);
        }

        /// A2: the new CLI can't be moved in, and neither can the old one be put back. The stage
        /// is kept, and the next launch puts the old one back before switching again.
        #[test]
        fn when_the_new_cli_and_the_rollback_both_fail_nothing_is_lost() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            let stuck = Script::refusing(&[("cli", "cli"), (ASIDE, "cli")]);
            let switched = apply_update(
                &dir,
                "0.18.0",
                |s| {
                    cli(s, "0.18.0");
                    Ok(())
                },
                |_| true,
                &|f, to, r| stuck.rename(f, to, r),
                &HOLD,
            )
            .unwrap();
            assert!(
                matches!(&switched, Switch::Kept(why) if why.contains("putting the old one back failed too")),
                "{switched:?}"
            );
            assert!(!dir.join("cli").exists(), "no CLI in place now");
            assert!(complete(&dir.join(ASIDE)), "the old one waits aside");
            assert!(stage_for(&dir, "0.18.0").is_some(), "the new one is kept");
            // Cleaning up first (as an earlier launch did) deletes neither.
            remove_leftovers(&dir);
            assert!(complete(&dir.join(ASIDE)));
            assert!(stage_for(&dir, "0.18.0").is_some());

            let (version, switched) = at_launch(&dir, &real, &HOLD).expect("a switch to finish");
            assert_eq!((version.as_str(), switched), ("0.18.0", Switch::Done));
            assert_eq!(installed_version(&dir).as_deref(), Some("0.18.0"));
            remove_leftovers(&dir);
            assert_eq!(names(t.path()), ["key"]);
            assert_eq!(names(&dir), ["cli"]);
        }

        /// A2: Connect stopped between the renames (killed, power lost): `cli` is gone, the old
        /// one is aside and the new one still in its stage. The launch finishes the switch.
        #[test]
        fn a_switch_cut_between_its_renames_finishes_at_launch() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            let new = stage(&dir, "0.18.0", true);
            std::fs::rename(dir.join("cli"), dir.join(ASIDE)).unwrap();
            let (version, switched) = at_launch(&dir, &real, &HOLD).unwrap();
            assert_eq!((version.as_str(), switched), ("0.18.0", Switch::Done));
            assert_eq!(installed_version(&dir).as_deref(), Some("0.18.0"));
            remove_leftovers(&dir);
            assert!(!new.exists());
            assert_eq!(names(&dir), ["cli"]);
        }

        /// A2: when the stage can't go in at launch either, the old CLI is back in place.
        #[test]
        fn at_launch_the_old_cli_is_back_even_when_the_switch_waits() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            stage(&dir, "0.18.0", true);
            std::fs::rename(dir.join("cli"), dir.join(ASIDE)).unwrap();
            let in_use = Script::refusing(&[("cli", ASIDE)]);
            let (_, switched) =
                at_launch(&dir, &|f, to, r| in_use.rename(f, to, r), &HOLD).unwrap();
            assert!(matches!(switched, Switch::Kept(_)), "{switched:?}");
            assert_eq!(installed_version(&dir).as_deref(), Some("0.17.5"));
            assert!(stage_for(&dir, "0.18.0").is_some());
        }

        /// A2: `.old-cli` is deleted only once `cli` is complete; an incomplete `cli` gives way to
        /// a complete `.old-cli`.
        #[test]
        fn the_old_cli_is_kept_until_a_complete_one_is_in_place() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            std::fs::rename(dir.join("cli"), dir.join(ASIDE)).unwrap();
            // A `cli` with no entry file: an interrupted copy.
            std::fs::create_dir_all(dir.join("cli").join("node_modules")).unwrap();
            remove_leftovers(&dir);
            assert!(complete(&dir.join(ASIDE)), "kept while `cli` is incomplete");

            // While it can't be put back, a switch leaves it aside too.
            let new = stage(&dir, "0.18.0", true);
            let stuck = Script::refusing(&[(ASIDE, "cli")]);
            let switched = switch(&dir, &new, &|f, to, r| stuck.rename(f, to, r), &HOLD);
            assert!(matches!(switched, Switch::Kept(_)), "{switched:?}");
            assert!(complete(&dir.join(ASIDE)));
            assert!(stage_for(&dir, "0.18.0").is_some());
            std::fs::remove_dir_all(&new).unwrap();

            recover(&dir, &real, &HOLD);
            assert_eq!(installed_version(&dir).as_deref(), Some("0.17.5"));
            assert!(
                names(&dir).iter().any(|n| n.starts_with(TRASH)),
                "the incomplete one waits for the cleanup"
            );
            remove_leftovers(&dir);
            assert_eq!(names(&dir), ["cli"]);
        }

        #[test]
        fn leftovers_keep_only_the_stage_to_switch_to_next() {
            let t = tempfile::tempdir().unwrap();
            let dir = runtime(t.path());
            let older = stage(&dir, "0.17.4", true);
            let unchecked = stage(&dir, "0.18.2", false);
            let next = stage(&dir, "0.18.1", true);
            let superseded = stage(&dir, "0.18.0", true);
            std::fs::create_dir_all(dir.join(ASIDE)).unwrap();
            remove_leftovers(&dir);
            assert!(next.exists(), "the newest checked one");
            for gone in [older, unchecked, superseded] {
                assert!(!gone.exists(), "{}", gone.display());
            }
            assert_eq!(names(&dir), ["cli"]);
            // Nothing to switch to once the CLI runs that version.
            std::fs::remove_dir_all(dir.join("cli")).unwrap();
            cli(&dir, "0.18.1");
            remove_leftovers(&dir);
            assert_eq!(names(t.path()), ["key"]);
            assert!(at_launch(&dir, &real, &HOLD).is_none());
        }

        /// The runtime of a new app version isn't installed yet: an older runtime's stage beside
        /// it is not moved in at launch.
        #[test]
        fn no_switch_at_launch_into_a_runtime_not_installed_yet() {
            let t = tempfile::tempdir().unwrap();
            let dir = t.path().join("new-key");
            let kept = stage(&dir, "0.18.0", true);
            assert!(at_launch(&dir, &real, &HOLD).is_none());
            assert!(kept.exists());
            assert!(!dir.exists());
        }
    }
}

#[cfg(not(windows))]
mod mac {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use futures_util::StreamExt;
    use sha2::{Digest, Sha256};
    use tauri::{AppHandle, Emitter};
    use tokio::io::AsyncWriteExt;

    use crate::error::{CmdResult, InstallerError};

    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_dir as symlink;

    const RUNTIME_JSON: &str = include_str!("../../../runtime.json");
    // The CLI's exact dependency tree, so the first install is what was tested.
    const CLI_PACKAGE_JSON: &str = include_str!("../../../assets/codemie-cli/package.json");
    const CLI_PACKAGE_LOCK: &str = include_str!("../../../assets/codemie-cli/package-lock.json");
    const COMPLETE_MARKER: &str = ".complete";
    // Tells the CLI it is managed by CodeMie Connect, so its own self-update hands
    // over to the app (codemie-code #598, CLI 0.15.7 and later).
    const CONNECT_MARKER: &str = "{ \"managedBy\": \"CodeMie Connect\" }\n";
    use super::shared::{newer, reports_version, REGISTRY_LATEST};

    const NPM_TIMEOUT: Duration = Duration::from_secs(600);
    const CLI_CHECK_TIMEOUT: Duration = Duration::from_secs(60);

    /// The pinned versions from runtime.json.
    #[derive(serde::Deserialize, Clone)]
    #[serde(rename_all = "camelCase")]
    pub struct Pins {
        pub node_version: String,
        pub node_macos_arm64_sha256: String,
        pub cli_version: String,
    }

    pub fn pins() -> Pins {
        serde_json::from_str(RUNTIME_JSON).expect("runtime.json is malformed")
    }

    pub fn runtime_base(home: &Path) -> PathBuf {
        home.join("Library")
            .join("Application Support")
            .join("CodeMie")
            .join("runtime")
    }

    fn node_link(base: &Path) -> PathBuf {
        base.join("node")
    }

    fn cli_link(base: &Path) -> PathBuf {
        base.join("cli")
    }

    fn cli_entry(cli: &Path) -> PathBuf {
        cli.join("node_modules")
            .join("@codemieai")
            .join("code")
            .join("bin")
            .join("codemie.js")
    }

    fn complete(dir: &Path) -> bool {
        dir.join(COMPLETE_MARKER).is_file()
    }

    /// A path no other attempt uses. Quitting the app mid-install leaves its npm
    /// or tar running; with a fixed name the next launch would install into the
    /// same folder at the same time and could mark a half-written CLI complete.
    /// remove_stale drops the old attempt's folder at the next launch.
    fn attempt_path(base: &Path, kind: &str, name: &str, ext: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        base.join(format!(
            ".{kind}-{name}-{}-{nanos}{ext}",
            std::process::id()
        ))
    }

    /// The version of the dir a link points at (`cli-0.15.7` -> `0.15.7`), only
    /// when that dir finished installing.
    fn linked_version(link: &Path, prefix: &str) -> Option<String> {
        let target = std::fs::read_link(link).ok()?;
        let name = target.file_name()?.to_string_lossy().into_owned();
        let version = name.strip_prefix(prefix)?.to_string();
        complete(&link.parent()?.join(&name)).then_some(version)
    }

    /// Ready when both links point at finished installs, Node is the pinned one
    /// and the CLI is at least the pinned one (it may be newer after an update).
    pub fn is_ready(base: &Path, pins: &Pins) -> bool {
        let node_ok =
            linked_version(&node_link(base), "node-").as_deref() == Some(&pins.node_version);
        let cli_ok =
            linked_version(&cli_link(base), "cli-").is_some_and(|v| !newer(&pins.cli_version, &v));
        node_ok && cli_ok
    }

    /// Whether the app can go on without installing: the user has their own CLI,
    /// a smoke launch must never sit on the overlay, Windows still bundles its
    /// runtime, or the runtime is in place.
    fn ready(existing_cli: bool, smoke: bool, dir_ready: bool) -> bool {
        existing_cli || smoke || !cfg!(target_os = "macos") || dir_ready
    }

    fn smoke_mode() -> bool {
        std::env::var_os("CODEMIE_SMOKE").is_some()
            || std::env::var_os("CODEMIE_PROBE_SMOKE").is_some()
    }

    fn home() -> CmdResult<PathBuf> {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| InstallerError::Other("HOME is not set".into()))
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn verify_sha(got_hex: &str, expected: &str) -> CmdResult<()> {
        if got_hex == expected {
            return Ok(());
        }
        Err(InstallerError::Download(format!(
            "the downloaded Node.js is damaged (checksum {got_hex}, expected {expected})"
        )))
    }

    /// Points `link` at `target` (a sibling dir name) in one atomic rename, so the
    /// shim never sees a missing link.
    pub fn switch_link(link: &Path, target: &str) -> CmdResult<()> {
        let tmp = link.with_file_name(format!(
            ".{}.new",
            link.file_name().unwrap_or_default().to_string_lossy()
        ));
        let _ = std::fs::remove_file(&tmp);
        symlink(target, &tmp)?;
        std::fs::rename(&tmp, link)?;
        Ok(())
    }

    /// Removes everything in `base` the links do not point at: Node or CLI dirs a
    /// newer one replaced, and leftovers of a launch quit mid-install. Runs at
    /// launch only, so a CLI replaced during a session (and a proxy started from
    /// it) is never pulled away while in use.
    pub fn remove_stale(base: &Path) {
        let keep: Vec<String> = [node_link(base), cli_link(base)]
            .iter()
            .filter_map(|l| std::fs::read_link(l).ok())
            .filter_map(|t| t.file_name().map(|n| n.to_string_lossy().into_owned()))
            .chain(["node".to_string(), "cli".to_string()])
            .collect();
        let Ok(entries) = std::fs::read_dir(base) else {
            return;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !keep.contains(&name) {
                let p = e.path();
                let _ = std::fs::remove_dir_all(&p).or_else(|_| std::fs::remove_file(&p));
            }
        }
    }

    /// The HTTPS (else HTTP) proxy from the macOS network settings, as a URL npm
    /// understands. npm reads env vars and .npmrc only, not the system settings.
    pub fn mac_proxy(scutil: &str) -> Option<String> {
        let get = |k: &str| {
            scutil.lines().find_map(|l| {
                let (key, val) = l.split_once(" : ")?;
                (key.trim() == k).then(|| val.trim().to_string())
            })
        };
        for scheme in ["HTTPS", "HTTP"] {
            if get(&format!("{scheme}Enable")).as_deref() == Some("1") {
                let host = get(&format!("{scheme}Proxy"))?;
                let port = get(&format!("{scheme}Port")).unwrap_or_else(|| "80".into());
                return Some(format!("http://{host}:{port}"));
            }
        }
        None
    }

    fn client() -> CmdResult<reqwest::Client> {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| InstallerError::Download(e.to_string()))
    }

    fn progress(app: &AppHandle, phase: &str, fraction: f64) {
        let _ = app.emit(
            "runtime:progress",
            serde_json::json!({ "phase": phase, "fraction": fraction }),
        );
    }

    /// True when nothing has to be installed before the app can run the CLI.
    pub fn runtime_ready(existing_cli: bool) -> CmdResult<bool> {
        Ok(ready(
            existing_cli,
            smoke_mode(),
            is_ready(&runtime_base(&home()?), &pins()),
        ))
    }

    /// First launch (or an app update that pins a newer Node or CLI): installs what
    /// is missing and points the links at it. Emits `runtime:progress`.
    pub async fn ensure_runtime(app: AppHandle) -> CmdResult<()> {
        let base = runtime_base(&home()?);
        let pins = pins();
        tokio::fs::create_dir_all(&base).await?;
        let b = base.clone();
        let _ = tokio::task::spawn_blocking(move || remove_stale(&b)).await;

        if linked_version(&node_link(&base), "node-").as_deref() != Some(&pins.node_version) {
            install_node(&app, &base, &pins).await?;
        }
        let cli_ok =
            linked_version(&cli_link(&base), "cli-").is_some_and(|v| !newer(&pins.cli_version, &v));
        if !cli_ok {
            progress(&app, "cli", 0.35);
            install_cli(&base, &pins.cli_version, true).await?;
        }
        Ok(())
    }

    /// Called after the app is up: installs a newer CLI from npm, if there is one,
    /// and switches to it. Returns the version it moved to. The CLI the user had
    /// stays in place until the next launch.
    pub async fn update_cli(existing_cli: bool) -> CmdResult<Option<String>> {
        let result = check_and_update_cli(existing_cli).await;
        match &result {
            Ok(Some(v)) => {
                crate::commands::logger::write_line(&format!("CodeMie CLI updated to {v}"), "info")
            }
            Ok(None) => {}
            Err(e) => crate::commands::logger::write_line(
                &format!("CodeMie CLI update failed: {e}"),
                "warn",
            ),
        }
        result
    }

    /// The CLI version Connect's copy runs: the finished dir the `cli` link points at.
    pub fn installed_cli_version() -> Option<String> {
        linked_version(&cli_link(&runtime_base(&home().ok()?)), "cli-")
    }

    /// Nothing to finish at launch: `switch_link` replaces the `cli` link in one
    /// atomic rename, so no switch stops half-way.
    pub fn recover_at_launch() -> Option<CmdResult<String>> {
        None
    }

    /// At launch: drops what a previous update replaced. ensure_runtime does the
    /// same, but it only runs when something has to be installed. Also when the
    /// person has their own CLI: an earlier launch may have installed Connect's.
    pub async fn remove_stale_at_launch() {
        if !cfg!(target_os = "macos") || smoke_mode() {
            return;
        }
        let Ok(home) = home() else { return };
        let base = runtime_base(&home);
        let _ = tokio::task::spawn_blocking(move || remove_stale(&base)).await;
    }

    /// Installs `version` of the CLI from npm and points the `cli` link at it,
    /// unless the link already points at that version or a newer one. Returns
    /// the version the link points at.
    pub async fn install_cli_version(version: &str) -> CmdResult<String> {
        let base = runtime_base(&home()?);
        if let Some(current) = linked_version(&cli_link(&base), "cli-") {
            if !newer(version, &current) {
                return Ok(current);
            }
        }
        install_cli(&base, version, false).await?;
        Ok(version.to_string())
    }

    async fn check_and_update_cli(existing_cli: bool) -> CmdResult<Option<String>> {
        if existing_cli || !cfg!(target_os = "macos") || smoke_mode() {
            return Ok(None);
        }
        let base = runtime_base(&home()?);
        let Some(current) = linked_version(&cli_link(&base), "cli-") else {
            return Ok(None);
        };
        let latest: serde_json::Value = client()?
            .get(REGISTRY_LATEST)
            .send()
            .await
            .map_err(|e| InstallerError::Download(e.to_string()))?
            .json()
            .await
            .map_err(|e| InstallerError::Download(e.to_string()))?;
        let Some(latest) = latest["version"].as_str().map(str::to_string) else {
            return Ok(None);
        };
        if !newer(&latest, &current) {
            return Ok(None);
        }
        install_cli_version(&latest).await.map(Some)
    }

    async fn install_node(app: &AppHandle, base: &Path, pins: &Pins) -> CmdResult<()> {
        let v = &pins.node_version;
        let name = format!("node-{v}");
        let staging = attempt_path(base, "staging", &name, "");
        let archive = attempt_path(base, "download", &name, ".tar.gz");
        let result = async {
            let url = format!("https://nodejs.org/dist/v{v}/node-v{v}-darwin-arm64.tar.gz");
            let resp = client()?
                .get(&url)
                .send()
                .await
                .map_err(|e| InstallerError::Download(e.to_string()))?;
            if !resp.status().is_success() {
                return Err(InstallerError::Download(format!(
                    "HTTP {} for {url}",
                    resp.status().as_u16()
                )));
            }
            let total = resp.content_length().unwrap_or(0);
            let mut file = tokio::fs::File::create(&archive).await?;
            let mut hasher = Sha256::new();
            let mut done: u64 = 0;
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|e| InstallerError::Download(e.to_string()))?;
                hasher.update(&chunk);
                file.write_all(&chunk).await?;
                done += chunk.len() as u64;
                if total > 0 {
                    let _ = app.emit(
                        "runtime:progress",
                        serde_json::json!({ "phase": "node", "fraction": done as f64 / total as f64 * 0.3, "total": total }),
                    );
                }
            }
            file.flush().await?;
            drop(file);
            verify_sha(&hex(&hasher.finalize()), &pins.node_macos_arm64_sha256)?;

            tokio::fs::create_dir_all(&staging).await?;
            let top = format!("node-v{v}-darwin-arm64");
            let out = tokio::process::Command::new("/usr/bin/tar")
                .arg("-xzf")
                .arg(&archive)
                .arg("-C")
                .arg(&staging)
                .arg("--strip-components=1")
                .arg(format!("{top}/bin"))
                .arg(format!("{top}/lib/node_modules/npm"))
                .output()
                .await?;
            if !out.status.success() || !staging.join("bin").join("node").is_file() {
                return Err(InstallerError::Other(format!(
                    "unpacking Node.js failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )));
            }
            tokio::fs::write(staging.join(COMPLETE_MARKER), v).await?;
            let _ = tokio::fs::remove_dir_all(base.join(&name)).await;
            tokio::fs::rename(&staging, base.join(&name)).await?;
            switch_link(&node_link(base), &name)
        }
        .await;
        let _ = tokio::fs::remove_file(&archive).await;
        if result.is_err() {
            let _ = tokio::fs::remove_dir_all(&staging).await;
        }
        result
    }

    /// Installs `version` of the CLI with the runtime's Node and npm, then points
    /// the `cli` link at it. `locked` uses the shipped lock file (the pinned
    /// version); a newer version resolves its dependencies from npm.
    async fn install_cli(base: &Path, version: &str, locked: bool) -> CmdResult<()> {
        let name = format!("cli-{version}");
        let staging = attempt_path(base, "staging", &name, "");
        let result = async {
            let node = std::fs::canonicalize(node_link(base))?;
            tokio::fs::create_dir_all(&staging).await?;
            let args: &[&str] = if locked {
                tokio::fs::write(staging.join("package.json"), CLI_PACKAGE_JSON).await?;
                tokio::fs::write(staging.join("package-lock.json"), CLI_PACKAGE_LOCK).await?;
                &["ci", "--omit=dev", "--no-audit", "--no-fund", "--loglevel=error"]
            } else {
                tokio::fs::write(
                    staging.join("package.json"),
                    format!(
                        "{{\"name\":\"codemie-cli-bundle\",\"version\":\"0.0.0\",\"private\":true,\"dependencies\":{{\"@codemieai/code\":\"{version}\"}}}}\n"
                    ),
                )
                .await?;
                &["install", "--omit=dev", "--no-audit", "--no-fund", "--loglevel=error"]
            };
            let mut npm = tokio::process::Command::new(node.join("bin").join("node"));
            npm.arg(node.join("lib/node_modules/npm/bin/npm-cli.js"))
                .args(args)
                .current_dir(&staging)
                .env(
                    "PATH",
                    format!("{}:{}", node.join("bin").display(), std::env::var("PATH").unwrap_or_default()),
                )
                .env("npm_config_update_notifier", "false");
            let env_proxy = ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"]
                .iter()
                .any(|k| std::env::var_os(k).is_some());
            if !env_proxy {
                if let Ok(o) = tokio::process::Command::new("/usr/sbin/scutil")
                    .arg("--proxy")
                    .output()
                    .await
                {
                    if let Some(proxy) = mac_proxy(&String::from_utf8_lossy(&o.stdout)) {
                        npm.env("npm_config_https_proxy", &proxy).env("npm_config_proxy", &proxy);
                    }
                }
            }
            // npm retries on its own and can wait many minutes behind a dead proxy;
            // past this limit it is stopped and the user gets Try again.
            npm.kill_on_drop(true);
            let out = tokio::time::timeout(NPM_TIMEOUT, npm.output())
                .await
                .map_err(|_| {
                    InstallerError::Other(
                        "installing the CodeMie CLI from npm took too long; check the network or proxy".into(),
                    )
                })??;
            if !out.status.success() || !cli_entry(&staging).is_file() {
                let err = String::from_utf8_lossy(&out.stderr);
                let lines: Vec<&str> = err.lines().filter(|l| !l.trim().is_empty()).collect();
                return Err(InstallerError::Other(format!(
                    "installing the CodeMie CLI from npm failed: {}",
                    lines[lines.len().saturating_sub(3)..].join(" ")
                )));
            }
            let pkg = cli_entry(&staging).parent().unwrap().parent().unwrap().to_path_buf();
            tokio::fs::write(pkg.join("codemie-connect.json"), CONNECT_MARKER).await?;
            // npm can report success on a tree that does not run. Start the CLI
            // once before it is marked complete; the marker above keeps it from
            // updating itself while doing so.
            let mut check = tokio::process::Command::new(node.join("bin").join("node"));
            check
                .arg(cli_entry(&staging))
                .arg("--version")
                .current_dir("/")
                .kill_on_drop(true);
            let ran = tokio::time::timeout(CLI_CHECK_TIMEOUT, check.output())
                .await
                .map_err(|_| InstallerError::Other("the installed CodeMie CLI did not start".into()))??;
            if !ran.status.success() || !reports_version(&String::from_utf8_lossy(&ran.stdout), version) {
                return Err(InstallerError::Other(format!(
                    "the installed CodeMie CLI does not start: {}",
                    String::from_utf8_lossy(&ran.stderr).lines().find(|l| l.contains("Error")).unwrap_or("").trim()
                )));
            }
            tokio::fs::write(staging.join(COMPLETE_MARKER), version).await?;
            let _ = tokio::fs::remove_dir_all(base.join(&name)).await;
            tokio::fs::rename(&staging, base.join(&name)).await?;
            switch_link(&cli_link(base), &name)
        }
        .await;
        if result.is_err() {
            let _ = tokio::fs::remove_dir_all(&staging).await;
        }
        result
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn pins_for(node: &str, cli: &str) -> Pins {
            Pins {
                node_version: node.into(),
                node_macos_arm64_sha256: "0".repeat(64),
                cli_version: cli.into(),
            }
        }

        /// A finished install named `name` under `base`, linked from `link`.
        #[cfg(unix)]
        fn installed(base: &Path, name: &str, link: &str) {
            std::fs::create_dir_all(base.join(name)).unwrap();
            std::fs::write(base.join(name).join(COMPLETE_MARKER), "x").unwrap();
            switch_link(&base.join(link), name).unwrap();
        }

        #[test]
        fn newer_compares_numbers_not_text() {
            assert!(newer("0.15.10", "0.15.7"));
            assert!(newer("0.16.0", "0.15.7"));
            assert!(!newer("0.15.7", "0.15.7"));
            assert!(!newer("0.15.2", "0.15.7"));
        }

        #[cfg(unix)]
        #[test]
        fn ready_only_when_both_links_point_at_finished_installs() {
            let t = tempfile::tempdir().unwrap();
            let b = t.path();
            let p = pins_for("22.23.2", "0.15.7");
            assert!(!is_ready(b, &p));
            installed(b, "node-22.23.2", "node");
            assert!(!is_ready(b, &p));
            installed(b, "cli-0.15.7", "cli");
            assert!(is_ready(b, &p));
        }

        #[cfg(unix)]
        #[test]
        fn a_dir_without_the_marker_is_never_used() {
            let t = tempfile::tempdir().unwrap();
            let b = t.path();
            installed(b, "node-22.23.2", "node");
            std::fs::create_dir_all(b.join("cli-0.15.7")).unwrap();
            switch_link(&b.join("cli"), "cli-0.15.7").unwrap();
            assert!(!is_ready(b, &pins_for("22.23.2", "0.15.7")));
        }

        #[cfg(unix)]
        #[test]
        fn a_cli_updated_past_the_pin_stays_ready_an_older_one_does_not() {
            let t = tempfile::tempdir().unwrap();
            let b = t.path();
            installed(b, "node-22.23.2", "node");
            installed(b, "cli-0.15.9", "cli");
            assert!(is_ready(b, &pins_for("22.23.2", "0.15.7")));
            assert!(!is_ready(b, &pins_for("22.23.2", "0.16.0")));
        }

        #[cfg(unix)]
        #[test]
        fn a_new_node_pin_is_not_ready_until_installed() {
            let t = tempfile::tempdir().unwrap();
            let b = t.path();
            installed(b, "node-22.23.2", "node");
            installed(b, "cli-0.15.7", "cli");
            assert!(!is_ready(b, &pins_for("24.0.0", "0.15.7")));
        }

        #[cfg(unix)]
        #[test]
        fn switch_link_replaces_the_target() {
            let t = tempfile::tempdir().unwrap();
            let b = t.path();
            installed(b, "cli-0.15.7", "cli");
            installed(b, "cli-0.15.8", "cli");
            assert_eq!(
                linked_version(&b.join("cli"), "cli-").as_deref(),
                Some("0.15.8")
            );
        }

        #[cfg(unix)]
        #[test]
        fn remove_stale_keeps_only_what_the_links_point_at() {
            let t = tempfile::tempdir().unwrap();
            let b = t.path();
            installed(b, "node-22.23.2", "node");
            installed(b, "cli-0.15.7", "cli");
            installed(b, "cli-0.15.8", "cli");
            for d in [
                "node-20.0.0",
                ".staging-cli-0.15.9",
                ".download-node-22.23.2.tar.gz",
            ] {
                std::fs::create_dir_all(b.join(d)).unwrap();
            }
            remove_stale(b);
            let mut left: Vec<_> = std::fs::read_dir(b)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            left.sort();
            assert_eq!(left, vec!["cli", "cli-0.15.8", "node", "node-22.23.2"]);
        }

        #[test]
        fn every_attempt_gets_its_own_folder() {
            let b = Path::new("/rt");
            let first = attempt_path(b, "staging", "cli-0.15.7", "");
            let second = attempt_path(b, "staging", "cli-0.15.7", "");
            assert_ne!(
                first, second,
                "a quit app's npm must never share the next launch's folder"
            );
            let name = first.file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.starts_with(".staging-cli-0.15.7-"), "{name}");
            let archive = attempt_path(b, "download", "node-22.23.2", ".tar.gz");
            assert!(archive.to_string_lossy().ends_with(".tar.gz"));
        }

        #[cfg(unix)]
        #[test]
        fn remove_stale_drops_a_previous_attempts_folder() {
            let t = tempfile::tempdir().unwrap();
            let b = t.path();
            installed(b, "node-22.23.2", "node");
            installed(b, "cli-0.15.7", "cli");
            let old = attempt_path(b, "staging", "cli-0.15.7", "");
            std::fs::create_dir_all(old.join("node_modules")).unwrap();
            remove_stale(b);
            assert!(!old.exists());
            assert!(is_ready(b, &pins_for("22.23.2", "0.15.7")));
        }

        #[test]
        fn reports_version_reads_the_last_line() {
            assert!(reports_version("0.15.7\n", "0.15.7"));
            assert!(reports_version(
                "\n🔄 Running 2 migration(s)...\n[001-config-rename] done\n\n0.15.7\n",
                "0.15.7"
            ));
            assert!(!reports_version("0.15.6\n", "0.15.7"));
            assert!(!reports_version("", "0.15.7"));
        }

        #[test]
        fn ready_when_a_cli_already_exists_even_with_an_empty_dir() {
            assert!(ready(true, false, false));
        }

        #[test]
        fn ready_in_smoke_mode_so_the_overlay_never_blocks_it() {
            assert!(ready(false, true, false));
        }

        #[cfg(target_os = "macos")]
        #[test]
        fn not_ready_on_macos_without_cli_smoke_or_runtime() {
            assert!(!ready(false, false, false));
            assert!(ready(false, false, true));
        }

        #[cfg(not(target_os = "macos"))]
        #[test]
        fn always_ready_off_macos() {
            assert!(ready(false, false, false));
        }

        #[test]
        fn verify_sha_accepts_equal_and_rejects_different() {
            assert!(verify_sha("abc", "abc").is_ok());
            assert!(verify_sha("abc", "abd").is_err());
        }

        #[test]
        fn mac_proxy_prefers_https_then_http() {
            let both = "<dictionary> {\n  HTTPEnable : 1\n  HTTPPort : 8080\n  HTTPProxy : h.example\n  HTTPSEnable : 1\n  HTTPSPort : 3128\n  HTTPSProxy : s.example\n}";
            assert_eq!(mac_proxy(both).as_deref(), Some("http://s.example:3128"));
            let http =
                "<dictionary> {\n  HTTPEnable : 1\n  HTTPPort : 8080\n  HTTPProxy : h.example\n}";
            assert_eq!(mac_proxy(http).as_deref(), Some("http://h.example:8080"));
            assert_eq!(mac_proxy("<dictionary> {\n}"), None);
        }

        #[test]
        fn the_lock_pins_the_same_cli_as_runtime_json() {
            let lock: serde_json::Value = serde_json::from_str(CLI_PACKAGE_LOCK).unwrap();
            let v = &lock["packages"]["node_modules/@codemieai/code"]["version"];
            assert_eq!(v.as_str(), Some(pins().cli_version.as_str()));
            assert_eq!(pins().node_macos_arm64_sha256.len(), 64);
        }

        #[test]
        fn hex_matches_known_sha256() {
            assert_eq!(
                hex(&Sha256::digest(b"hello")),
                "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
            );
        }
    }
}

#[cfg(windows)]
mod win {
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use futures_util::StreamExt;
    use sha2::{Digest, Sha256};
    use tauri::{AppHandle, Emitter};
    use tokio::io::AsyncWriteExt;

    use crate::child::NoWindow;
    use crate::error::{CmdResult, InstallerError};

    use super::shared::{newer, reports_version, REGISTRY_LATEST};
    use super::swap::{self, Switch};

    const RUNTIME_JSON: &str = include_str!("../../../runtime.json");
    const COMPLETE_MARKER: &str = ".complete";
    const CONNECT_JSON: &str = r#"{ "managedBy": "CodeMie Connect" }"#;

    /// Pinned versions from runtime.json, baked in at compile time.
    #[derive(serde::Deserialize, Clone)]
    pub struct Config {
        #[serde(rename = "nodeVersion")]
        pub node_version: String,
        #[serde(rename = "nodeWin64Sha256")]
        pub node_win64_sha256: Option<String>,
        #[serde(rename = "nodeMacosArm64Sha256")]
        #[allow(dead_code)] // used by macOS path added in MR !53
        pub node_macos_arm64_sha256: Option<String>,
        #[serde(rename = "cliPackage")]
        pub cli_package: String,
        #[serde(rename = "cliVersion")]
        pub cli_version: String,
    }

    impl Config {
        pub fn node_sha256(&self) -> &str {
            #[cfg(windows)]
            return self.node_win64_sha256.as_deref().unwrap_or("");
            #[cfg(not(windows))]
            return self.node_macos_arm64_sha256.as_deref().unwrap_or("");
        }
    }

    pub fn config() -> Config {
        serde_json::from_str(RUNTIME_JSON).expect("runtime.json is malformed")
    }

    fn runtime_key(cfg: &Config) -> String {
        format!("{}-node{}", cfg.cli_version, cfg.node_version)
    }

    /// `%LOCALAPPDATA%\CodeMie\runtime`; per-user, no admin rights.
    pub fn runtime_base() -> CmdResult<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .map(|d| PathBuf::from(d).join("CodeMie").join("runtime"))
            .ok_or_else(|| InstallerError::Other("LOCALAPPDATA is not set".into()))
    }

    pub fn runtime_dir() -> CmdResult<PathBuf> {
        Ok(runtime_base()?.join(runtime_key(&config())))
    }

    pub fn node_dir(dir: &Path) -> PathBuf {
        dir.join("node")
    }

    pub fn node_exe(dir: &Path) -> PathBuf {
        node_dir(dir).join(if cfg!(windows) { "node.exe" } else { "node" })
    }

    pub fn cli_entry(dir: &Path) -> PathBuf {
        swap::entry(&dir.join("cli"))
    }

    fn connect_json_path(dir: &Path) -> PathBuf {
        dir.join("cli")
            .join("node_modules")
            .join("@codemieai")
            .join("code")
            .join("codemie-connect.json")
    }

    /// npm-cli.js path inside a staged/installed node tree.
    fn npm_cli(node_dir: &Path) -> PathBuf {
        // Windows: node_modules/npm next to node.exe
        // macOS:   lib/node_modules/npm under the node prefix
        #[cfg(windows)]
        return node_dir
            .join("node_modules")
            .join("npm")
            .join("bin")
            .join("npm-cli.js");
        #[cfg(not(windows))]
        return node_dir
            .join("lib")
            .join("node_modules")
            .join("npm")
            .join("bin")
            .join("npm-cli.js");
    }

    /// Ready only when the last step of an install (the marker) happened, so a
    /// partial download or install is never used. npm.cmd is required so runtimes
    /// installed before it was extracted get reinstalled once.
    pub fn is_ready(dir: &Path) -> bool {
        dir.join(COMPLETE_MARKER).is_file()
            && node_exe(dir).is_file()
            && node_dir(dir).join("npm.cmd").is_file()
            && cli_entry(dir).is_file()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn ready(existing_cli: bool, smoke: bool, dir_ready: bool) -> bool {
        existing_cli || smoke || !cfg!(windows) || dir_ready
    }

    fn smoke_mode() -> bool {
        std::env::var_os("CODEMIE_SMOKE").is_some()
            || std::env::var_os("CODEMIE_PROBE_SMOKE").is_some()
    }

    /// True when nothing has to be downloaded: the runtime is in place, or the
    /// user has their own CLI (EPMCDME-14581).
    pub fn runtime_ready(existing_cli: bool) -> CmdResult<bool> {
        let dir_ready = cfg!(windows) && is_ready(&runtime_dir()?);
        Ok(ready(existing_cli, smoke_mode(), dir_ready))
    }

    /// Names the failing step and path, so a bare OS error ("The system cannot
    /// find the path specified. (os error 3)") says what was being done where.
    /// `Other`, not `Download`: the UI shows its network hint only for downloads.
    fn at<T>(
        step: &str,
        target: impl std::fmt::Display,
        r: Result<T, impl std::fmt::Display>,
    ) -> CmdResult<T> {
        r.map_err(|e| InstallerError::Other(format!("{step} failed at {target}: {e}")))
    }

    /// An error with its causes ("error sending request: ... dns error: no such
    /// host"); reqwest's own Display stops at the outermost layer.
    fn chain(e: &dyn std::error::Error) -> String {
        let mut s = e.to_string();
        let mut cur = e.source();
        while let Some(c) = cur {
            s.push_str(": ");
            s.push_str(&c.to_string());
            cur = c.source();
        }
        s
    }

    pub fn verify_sha(got_hex: &str, expected: &str) -> CmdResult<()> {
        if got_hex == expected {
            return Ok(());
        }
        Err(InstallerError::Download(format!(
            "checksum mismatch (got {got_hex}, expected {expected})"
        )))
    }

    fn tar_exe() -> PathBuf {
        if cfg!(windows) {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            PathBuf::from(root).join("System32").join("tar.exe")
        } else {
            PathBuf::from("tar")
        }
    }

    /// Atomically promotes a verified staging tree into place. The marker is
    /// written inside staging first; an existing `dir` is moved aside before the
    /// rename so a crash never leaves `dir` without a complete runtime.
    pub fn promote(staging: &Path, dir: &Path) -> CmdResult<()> {
        let key = dir.file_name().unwrap_or_default().to_string_lossy();
        let aside = dir.with_file_name(format!(".old-{key}"));
        let marker = staging.join(COMPLETE_MARKER);
        at(
            "write the completion marker",
            marker.display(),
            std::fs::write(&marker, key.as_bytes()),
        )?;
        let _ = std::fs::remove_dir_all(&aside);
        if dir.exists() {
            at(
                "move the old runtime aside",
                dir.display(),
                swap::rename_retry(dir, &aside),
            )?;
        }
        at(
            "move the runtime into place",
            format!("{} -> {}", staging.display(), dir.display()),
            swap::rename_retry(staging, dir),
        )?;
        let _ = std::fs::remove_dir_all(&aside);
        Ok(())
    }

    /// Removes everything under `base` except the current runtime, cleaning up
    /// stale versions and download/staging leftovers.
    pub fn remove_stale(base: &Path, keep: &str) {
        let Ok(entries) = std::fs::read_dir(base) else {
            return;
        };
        for e in entries.flatten() {
            if e.file_name().to_string_lossy() != keep {
                let p = e.path();
                let _ = std::fs::remove_dir_all(&p).or_else(|_| std::fs::remove_file(&p));
            }
        }
    }

    /// Streams `url` into `archive`, verifying the SHA-256 on completion.
    /// On any failure `archive` is removed. `progress(done, total)` per chunk.
    pub async fn download_verified(
        client: &reqwest::Client,
        url: &str,
        archive: &Path,
        expected_sha: &str,
        progress: impl Fn(u64, u64),
    ) -> CmdResult<()> {
        let r = fetch(client, url, archive, expected_sha, progress).await;
        if r.is_err() {
            let _ = tokio::fs::remove_file(archive).await;
        }
        r
    }

    async fn fetch(
        client: &reqwest::Client,
        url: &str,
        archive: &Path,
        expected_sha: &str,
        progress: impl Fn(u64, u64),
    ) -> CmdResult<()> {
        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| InstallerError::Download(chain(&e)))?;
        if !resp.status().is_success() {
            return Err(InstallerError::Download(format!(
                "HTTP {} for {url}",
                resp.status().as_u16()
            )));
        }
        let total = resp.content_length().unwrap_or(0);
        let saving = "save the Node.js download";
        let mut file = at(
            saving,
            archive.display(),
            tokio::fs::File::create(archive).await,
        )?;
        let mut hasher = Sha256::new();
        let mut done: u64 = 0;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| InstallerError::Download(chain(&e)))?;
            hasher.update(&chunk);
            at(saving, archive.display(), file.write_all(&chunk).await)?;
            done += chunk.len() as u64;
            progress(done, total);
        }
        at(saving, archive.display(), file.flush().await)?;
        drop(file);
        if total > 0 && done != total {
            return Err(InstallerError::Download("download was cut short".into()));
        }
        verify_sha(&hex(&hasher.finalize()), expected_sha)
    }

    // ponytail: global lock — one install at a time; per-user app so one instance is typical
    static INSTALL_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// Downloads Node from nodejs.org, then installs the CLI via npm, unless the
    /// runtime is already in place. Emits `runtime:progress` with `{ phase, fraction, total }`.
    pub async fn ensure_runtime(app: AppHandle) -> CmdResult<()> {
        let _guard = INSTALL_LOCK.lock().await;
        let dir = runtime_dir()?;
        if is_ready(&dir) {
            return Ok(());
        }
        let cfg = config();
        let base = runtime_base()?;
        at(
            "create the runtime folder",
            base.display(),
            tokio::fs::create_dir_all(&base).await,
        )?;
        let key = runtime_key(&cfg);
        let zip = base.join(format!(".download-{key}.zip"));
        let staging = base.join(format!(".staging-{key}"));
        let result = install(&app, &cfg, &base, &dir, &zip, &staging).await;
        if result.is_err() {
            let _ = tokio::fs::remove_file(&zip).await;
            let _ = tokio::fs::remove_dir_all(&staging).await;
        }
        result
    }

    #[cfg(windows)]
    async fn install(
        app: &AppHandle,
        cfg: &Config,
        base: &Path,
        dir: &Path,
        zip: &Path,
        staging: &Path,
    ) -> CmdResult<()> {
        // CODEMIE_RUNTIME_URL overrides the nodejs.org download for local testing.
        let url = std::env::var("CODEMIE_RUNTIME_URL").unwrap_or_else(|_| {
            let v = &cfg.node_version;
            format!("https://nodejs.org/dist/v{v}/node-v{v}-win-x64.zip")
        });
        let _ = tokio::fs::remove_file(zip).await;
        let _ = tokio::fs::remove_dir_all(staging).await;

        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| InstallerError::Download(chain(&e)))?;

        download_verified(&client, &url, zip, cfg.node_sha256(), |done, total| {
            if total > 0 {
                let _ = app.emit(
                    "runtime:progress",
                    serde_json::json!({ "phase": "node", "fraction": done as f64 / total as f64 * 0.3, "total": total }),
                );
            }
        })
        .await?;

        // Reuse the "unpack" phase label the UI already knows ("Unpacking…").
        let _ = app.emit(
            "runtime:progress",
            serde_json::json!({ "phase": "cli", "fraction": 0.35 }),
        );

        let (zip, staging, dir, base, key, cfg) = (
            zip.to_path_buf(),
            staging.to_path_buf(),
            dir.to_path_buf(),
            base.to_path_buf(),
            runtime_key(cfg),
            cfg.clone(),
        );
        tokio::task::spawn_blocking(move || {
            let r = install_sync(&cfg, &zip, &staging, &dir);
            let _ = std::fs::remove_file(&zip);
            if r.is_err() {
                let _ = std::fs::remove_dir_all(&staging);
            }
            r?;
            remove_stale(&base, &key);
            Ok(())
        })
        .await
        .map_err(|e| InstallerError::Other(e.to_string()))?
    }

    #[cfg(not(windows))]
    async fn install(
        _app: &AppHandle,
        _cfg: &Config,
        _base: &Path,
        _dir: &Path,
        _zip: &Path,
        _staging: &Path,
    ) -> CmdResult<()> {
        // macOS install path is implemented in MR !53 and will extend this function.
        Ok(())
    }

    /// Synchronous install: extract Node zip then npm-install the pinned CLI.
    #[cfg(windows)]
    fn install_sync(cfg: &Config, zip: &Path, staging: &Path, dir: &Path) -> CmdResult<()> {
        let node_staging = node_dir(staging);
        let cli_staging = staging.join("cli");

        let mk = "create the staging folder";
        at(
            mk,
            node_staging.display(),
            std::fs::create_dir_all(&node_staging),
        )?;
        extract_node_zip(zip, &node_staging, &cfg.node_version)?;

        at(
            mk,
            cli_staging.display(),
            std::fs::create_dir_all(&cli_staging),
        )?;
        npm_install_cli(cfg, &node_staging, &cli_staging, &cfg.cli_version)?;

        // Checked before the write below: if npm installed somewhere else, the
        // package folder is missing and the write would fail with a bare os error 3.
        let entry = cli_entry(staging);
        if !entry.is_file() {
            return Err(InstallerError::Other(format!(
                "npm install finished but the CLI is missing at {}",
                entry.display()
            )));
        }
        let connect = connect_json_path(staging);
        at(
            "write codemie-connect.json",
            connect.display(),
            std::fs::write(&connect, CONNECT_JSON),
        )?;

        promote(staging, dir)
    }

    /// Extracts node.exe and the npm tree from a nodejs.org win-x64 zip.
    /// Uses the in-box bsdtar (Windows 10+) so no extra dependency is needed.
    #[cfg(windows)]
    fn extract_node_zip(zip: &Path, dest: &Path, node_version: &str) -> CmdResult<()> {
        let prefix = format!("node-v{node_version}-win-x64");
        let tar = tar_exe();
        let out = at(
            "start tar to unpack Node.js",
            tar.display(),
            std::process::Command::new(&tar)
                .arg("-xf")
                .arg(zip)
                .arg("--strip-components=1")
                .arg("-C")
                .arg(dest)
                .arg(format!("{prefix}/node.exe"))
                .arg(format!("{prefix}/node_modules/npm"))
                .arg(format!("{prefix}/npm.cmd"))
                .arg(format!("{prefix}/npx.cmd"))
                .no_window()
                .output(),
        )?;
        if !out.status.success() {
            return Err(InstallerError::Other(format!(
                "unpacking Node.js failed ({}) from {} into {}: {}",
                out.status,
                zip.display(),
                dest.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(())
    }

    /// PATH with `node_dir` first, so npm lifecycle scripts (keytar's
    /// `prebuild-install`) find the bundled node.exe.
    #[cfg(windows)]
    fn path_with(node_dir: &Path) -> std::ffi::OsString {
        let mut paths = vec![node_dir.to_path_buf()];
        paths.extend(std::env::split_paths(
            &std::env::var_os("PATH").unwrap_or_default(),
        ));
        std::env::join_paths(paths).unwrap_or_default()
    }

    #[cfg(windows)]
    const NPM_TIMEOUT: Duration = Duration::from_secs(600);
    #[cfg(windows)]
    const CLI_CHECK_TIMEOUT: Duration = Duration::from_secs(60);

    /// `Command::output` that kills the child after `limit` and returns a
    /// TimedOut error, so a hung child cannot hold INSTALL_LOCK forever. The
    /// child gets no console window: Connect is a GUI app, so a console program
    /// it starts (node.exe running npm, its lifecycle scripts, the version
    /// check) would otherwise open a visible one, even with its output piped.
    #[cfg(windows)]
    fn output_timeout(
        cmd: &mut std::process::Command,
        limit: Duration,
    ) -> std::io::Result<std::process::Output> {
        use std::io::Read;
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = cmd
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        fn drain<R: Read + Send + 'static>(r: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                if let Some(mut r) = r {
                    let _ = r.read_to_end(&mut buf);
                }
                buf
            })
        }
        let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
        let start = std::time::Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait()? {
                break s;
            }
            if start.elapsed() >= limit {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    format!("timed out after {}s", limit.as_secs()),
                ));
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        Ok(std::process::Output {
            status,
            stdout: out.join().unwrap_or_default(),
            stderr: err.join().unwrap_or_default(),
        })
    }

    /// Installs the pinned CLI version into `cli_dir` via npm.
    /// Uses the just-extracted node.exe so no system Node is required.
    #[cfg(windows)]
    fn npm_install_cli(
        cfg: &Config,
        node_dir: &Path,
        cli_dir: &Path,
        version: &str,
    ) -> CmdResult<()> {
        let node = node_dir.join("node.exe");
        let npm = npm_cli(node_dir);
        // Exact version pin so the installed CLI is always >= 0.15.7 regardless of
        // whether the lock file has been regenerated for the new version yet.
        let spec = format!("{}@{}", cfg.cli_package, version);
        // Without a package.json npm walks up to the nearest node_modules (e.g. a
        // stray one in the user's home) and installs there instead of here.
        let pkg = cli_dir.join("package.json");
        at(
            "write package.json",
            pkg.display(),
            std::fs::write(&pkg, "{}"),
        )?;
        let out = at(
            "start npm",
            format!("{} (in {})", node.display(), cli_dir.display()),
            output_timeout(
                std::process::Command::new(&node)
                    .arg(&npm)
                    .arg("install")
                    .arg(&spec)
                    .arg("--omit=dev")
                    .arg("--no-audit")
                    .arg("--no-fund")
                    .current_dir(cli_dir)
                    .env("PATH", path_with(node_dir)),
                NPM_TIMEOUT,
            ),
        )?;
        if !out.status.success() {
            crate::commands::logger::write_line(
                &format!(
                    "npm install {spec} exited {}\n{}\n{}",
                    out.status,
                    String::from_utf8_lossy(&out.stdout).trim(),
                    String::from_utf8_lossy(&out.stderr).trim()
                ),
                "stderr",
            );
            return Err(InstallerError::Other(format!(
                "npm install {spec} failed ({}) in {}: {}",
                out.status,
                cli_dir.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            )));
        }
        Ok(())
    }

    /// Called after the app is up: installs a newer CLI from npm into a staging
    /// dir, checks it runs, then swaps it in. Returns the version it moved to.
    /// A failed update leaves the current CLI untouched.
    pub async fn update_cli(existing_cli: bool) -> CmdResult<Option<String>> {
        let result = check_and_update_cli(existing_cli).await;
        match &result {
            Ok(Some(v)) => {
                crate::commands::logger::write_line(&format!("CodeMie CLI updated to {v}"), "info")
            }
            // Logged where it waits, with why.
            Ok(None) | Err(InstallerError::SwitchPending { .. }) => {}
            Err(e) => crate::commands::logger::write_line(
                &format!("CodeMie CLI update failed: {e}"),
                "warn",
            ),
        }
        result
    }

    /// The CLI version Connect's copy runs.
    pub fn installed_cli_version() -> Option<String> {
        swap::installed_version(&runtime_dir().ok()?)
    }

    /// At launch, before anything uses the CLI: puts the old CLI back after a
    /// switch that stopped half-way, then switches to a new version an earlier
    /// switch couldn't move in. Answers the version it switched to, or
    /// `SwitchPending` when it still waits, for the schedule to retry.
    pub fn recover_at_launch() -> Option<CmdResult<String>> {
        if smoke_mode() {
            return None;
        }
        let dir = runtime_dir().ok()?;
        let (version, switched) = swap::at_launch(&dir, &swap::rename, &super::CLI_SWITCHING)?;
        match switched {
            Switch::Done => {
                crate::commands::logger::write_line(
                    &format!("CodeMie CLI updated to {version} at launch"),
                    "info",
                );
                Some(Ok(version))
            }
            Switch::Kept(why) => {
                crate::commands::logger::write_line(
                    &format!("CodeMie CLI {version} still waits for its switch: {why}"),
                    "stderr",
                );
                Some(Err(InstallerError::SwitchPending {
                    message: waits(&version),
                    version,
                }))
            }
        }
    }

    /// At launch: drops what an update stopped half-way left, also when the
    /// person has their own CLI. A new version waiting for its switch stays.
    pub async fn remove_stale_at_launch() {
        if smoke_mode() {
            return;
        }
        let Ok(dir) = runtime_dir() else { return };
        let _ = tokio::task::spawn_blocking(move || swap::remove_leftovers(&dir)).await;
    }

    async fn check_and_update_cli(existing_cli: bool) -> CmdResult<Option<String>> {
        if existing_cli || smoke_mode() {
            return Ok(None);
        }
        let dir = runtime_dir()?;
        swap::recover(&dir, &swap::rename, &super::CLI_SWITCHING);
        if !is_ready(&dir) {
            return Ok(None);
        }
        swap::remove_leftovers(&dir);
        let Some(current) = swap::installed_version(&dir) else {
            return Ok(None);
        };
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| InstallerError::Download(chain(&e)))?;
        let latest: serde_json::Value = client
            .get(REGISTRY_LATEST)
            .send()
            .await
            .map_err(|e| InstallerError::Download(chain(&e)))?
            .json()
            .await
            .map_err(|e| InstallerError::Download(chain(&e)))?;
        let Some(latest) = latest["version"].as_str().map(str::to_string) else {
            return Ok(None);
        };
        if !newer(&latest, &current) {
            return Ok(None);
        }
        install_cli_version(&latest).await.map(Some)
    }

    /// What the window and the schedule hear when a new CLI is installed but the
    /// one in use couldn't be replaced yet.
    fn waits(version: &str) -> String {
        format!(
            "CodeMie CLI {version} is ready, but the current one is in use. Connect switches to it when the CLI is free."
        )
    }

    /// Installs `version` of the CLI from npm into a staging dir, checks it runs,
    /// then swaps it in, unless that version or a newer one is installed already.
    /// Returns the version installed now. A failed update leaves the current CLI
    /// untouched. One that is checked but can't be swapped in yet (the CLI is in
    /// use) is kept, and a later call only swaps it in: `SwitchPending`.
    pub async fn install_cli_version(version: &str) -> CmdResult<String> {
        let dir = runtime_dir()?;
        let _guard = INSTALL_LOCK.lock().await;
        let version = version.to_string();
        tokio::task::spawn_blocking(move || install_cli_sync(&dir, &version))
            .await
            .map_err(|e| InstallerError::Other(e.to_string()))?
    }

    fn install_cli_sync(dir: &Path, version: &str) -> CmdResult<String> {
        // A switch that stopped half-way left no `cli`: the old one goes back first.
        swap::recover(dir, &swap::rename, &super::CLI_SWITCHING);
        if !is_ready(dir) {
            return Err(InstallerError::Other(
                "CodeMie isn't installed on this computer yet".into(),
            ));
        }
        if let Some(current) = swap::installed_version(dir) {
            if !newer(version, &current) {
                return Ok(current);
            }
        }
        let cfg = config();
        let kept = swap::stage_for(dir, version);
        let retry = kept.is_some();
        let switched = match kept {
            // Installed and checked by an earlier call: only its switch is left.
            Some(stage) => swap::switch(dir, &stage, &swap::rename, &super::CLI_SWITCHING),
            None => {
                let node = node_exe(dir);
                swap::apply_update(
                    dir,
                    version,
                    |stage| {
                        npm_install_cli(&cfg, &node_dir(dir), &stage.join("cli"), version)?;
                        let connect = connect_json_path(stage);
                        at(
                            "write codemie-connect.json",
                            connect.display(),
                            std::fs::write(&connect, CONNECT_JSON),
                        )
                    },
                    |stage| {
                        output_timeout(
                            std::process::Command::new(&node)
                                .arg(cli_entry(stage))
                                .arg("--version"),
                            CLI_CHECK_TIMEOUT,
                        )
                        .is_ok_and(|o| {
                            o.status.success()
                                && reports_version(&String::from_utf8_lossy(&o.stdout), version)
                        })
                    },
                    &swap::rename,
                    &super::CLI_SWITCHING,
                )?
            }
        };
        match switched {
            Switch::Done => {
                swap::remove_leftovers(dir);
                if let Ok(base) = runtime_base() {
                    remove_stale(&base, &runtime_key(&cfg));
                }
                Ok(version.to_string())
            }
            Switch::Kept(why) => {
                // Once, not at every retry while the CLI stays in use.
                if !retry {
                    crate::commands::logger::write_line(
                        &format!("CodeMie CLI {version} waits for its switch: {why}"),
                        "stderr",
                    );
                }
                Err(InstallerError::SwitchPending {
                    version: version.to_string(),
                    message: waits(version),
                })
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::io::Write;

        #[cfg(windows)]
        #[test]
        fn output_timeout_kills_a_hung_child_and_reports_timed_out() {
            let mut cmd = std::process::Command::new("cmd");
            cmd.args(["/C", "ping -n 20 127.0.0.1"]);
            let err = output_timeout(&mut cmd, Duration::from_millis(300)).unwrap_err();
            assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
            let mut ok = std::process::Command::new("cmd");
            ok.args(["/C", "echo hi"]);
            let out = output_timeout(&mut ok, Duration::from_secs(10)).unwrap();
            assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("hi"));
        }

        #[test]
        fn path_with_puts_the_runtime_node_first() {
            let p = path_with(Path::new(r"C:\rt\node"));
            let first = std::env::split_paths(&p).next().unwrap();
            assert_eq!(first, Path::new(r"C:\rt\node"));
        }

        #[test]
        fn not_ready_without_marker_even_with_files() {
            let t = tempfile::tempdir().unwrap();
            let d = t.path();
            std::fs::create_dir_all(node_exe(d).parent().unwrap()).unwrap();
            std::fs::write(node_exe(d), "x").unwrap();
            std::fs::create_dir_all(cli_entry(d).parent().unwrap()).unwrap();
            std::fs::write(cli_entry(d), "x").unwrap();
            std::fs::write(node_dir(d).join("npm.cmd"), "x").unwrap();
            assert!(!is_ready(d));
            std::fs::write(d.join(COMPLETE_MARKER), "k").unwrap();
            assert!(is_ready(d));
        }

        #[test]
        fn not_ready_without_npm_cmd() {
            let t = tempfile::tempdir().unwrap();
            let d = t.path();
            std::fs::create_dir_all(node_exe(d).parent().unwrap()).unwrap();
            std::fs::write(node_exe(d), "x").unwrap();
            std::fs::create_dir_all(cli_entry(d).parent().unwrap()).unwrap();
            std::fs::write(cli_entry(d), "x").unwrap();
            std::fs::write(d.join(COMPLETE_MARKER), "k").unwrap();
            assert!(!is_ready(d));
            std::fs::write(node_dir(d).join("npm.cmd"), "x").unwrap();
            assert!(is_ready(d));
        }

        #[test]
        fn ready_when_a_cli_already_exists_even_with_an_empty_dir() {
            assert!(ready(true, false, false));
        }

        #[test]
        fn ready_in_smoke_mode_so_the_overlay_never_blocks_it() {
            assert!(ready(false, true, false));
        }

        #[cfg(windows)]
        #[test]
        fn not_ready_on_windows_without_cli_smoke_or_runtime() {
            assert!(!ready(false, false, false));
            assert!(ready(false, false, true));
        }

        #[cfg(not(windows))]
        #[test]
        fn always_ready_off_windows() {
            assert!(ready(false, false, false));
        }

        #[test]
        fn verify_sha_accepts_equal_and_rejects_different() {
            assert!(verify_sha("abc", "abc").is_ok());
            assert!(verify_sha("abc", "abd").is_err());
        }

        #[test]
        fn hex_matches_known_sha256() {
            assert_eq!(
                hex(&sha2::Sha256::digest(b"hello")),
                "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
            );
        }

        #[test]
        fn promote_makes_the_dir_ready_and_replaces_an_existing_one() {
            let t = tempfile::tempdir().unwrap();
            let staging = t.path().join("staging");
            let node = node_exe(&staging);
            std::fs::create_dir_all(node.parent().unwrap()).unwrap();
            std::fs::write(&node, "x").unwrap();
            let cli = cli_entry(&staging);
            std::fs::create_dir_all(cli.parent().unwrap()).unwrap();
            std::fs::write(&cli, "x").unwrap();
            std::fs::write(node_dir(&staging).join("npm.cmd"), "x").unwrap();

            assert!(!is_ready(&staging));
            let dir = t.path().join("key");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("stale-file"), "old").unwrap();
            promote(&staging, &dir).unwrap();
            assert!(is_ready(&dir));
            assert!(!dir.join("stale-file").exists());
            assert!(!staging.exists());
            assert!(!t.path().join(".old-key").exists());
        }

        #[test]
        fn at_names_the_step_and_path_and_is_not_a_download_error() {
            let e = at::<()>(
                "write x",
                r"C:\p",
                Err(std::io::Error::from_raw_os_error(3)),
            )
            .unwrap_err();
            assert!(matches!(e, InstallerError::Other(_)));
            let s = e.to_string();
            assert!(s.starts_with(r"write x failed at C:\p: "), "{s}");
            assert!(s.contains("os error 3"), "{s}");
        }

        #[test]
        fn promote_into_a_missing_staging_names_the_marker_path() {
            let t = tempfile::tempdir().unwrap();
            let staging = t.path().join("gone");
            let s = promote(&staging, &t.path().join("key"))
                .unwrap_err()
                .to_string();
            assert!(s.contains("completion marker"), "{s}");
            assert!(s.contains("gone"), "{s}");
        }

        #[test]
        fn chain_appends_every_cause() {
            #[derive(Debug)]
            struct E(&'static str, Option<Box<E>>);
            impl std::fmt::Display for E {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str(self.0)
                }
            }
            impl std::error::Error for E {
                fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                    self.1.as_deref().map(|e| e as _)
                }
            }
            let e = E("sending request", Some(Box::new(E("dns error", None))));
            assert_eq!(chain(&e), "sending request: dns error");
        }

        #[test]
        fn remove_stale_deletes_old_runtimes_and_leftovers_but_keeps_the_current_one() {
            let t = tempfile::tempdir().unwrap();
            for d in ["keep", "old-key", ".staging-x", ".old-keep"] {
                std::fs::create_dir_all(t.path().join(d)).unwrap();
            }
            std::fs::write(t.path().join(".download-x.zip"), b"").unwrap();
            remove_stale(t.path(), "keep");
            let mut left: Vec<_> = std::fs::read_dir(t.path())
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            left.sort();
            assert_eq!(left, vec!["keep".to_string()]);
        }

        #[test]
        fn runtime_key_combines_cli_and_node_versions() {
            let cfg = Config {
                node_version: "22.23.2".into(),
                node_win64_sha256: None,
                node_macos_arm64_sha256: None,
                cli_package: "@codemieai/code".into(),
                cli_version: "0.15.7".into(),
            };
            assert_eq!(runtime_key(&cfg), "0.15.7-node22.23.2");
        }

        #[cfg(windows)]
        #[test]
        fn the_config_is_complete() {
            let cfg = config();
            assert!(!cfg.node_version.is_empty(), "nodeVersion must be set");
            assert_eq!(cfg.node_sha256().len(), 64, "SHA-256 must be 64 hex chars");
            assert!(!cfg.cli_package.is_empty(), "cliPackage must be set");
            assert!(!cfg.cli_version.is_empty(), "cliVersion must be set");
        }

        /// Serves `body` once on a local port; returns its URL.
        fn serve_once(body: &'static [u8]) -> String {
            use std::io::Read;
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = l.local_addr().unwrap().port();
            std::thread::spawn(move || {
                if let Ok((mut s, _)) = l.accept() {
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf);
                    let _ = write!(
                        s,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = s.write_all(body);
                }
            });
            format!("http://127.0.0.1:{port}/a.zip")
        }

        fn local_client() -> reqwest::Client {
            reqwest::Client::builder().no_proxy().build().unwrap()
        }

        #[tokio::test]
        async fn a_download_with_the_wrong_sha_is_rejected_and_leaves_no_file() {
            let t = tempfile::tempdir().unwrap();
            let archive = t.path().join(".download-k.zip");
            let url = serve_once(b"hello");
            let r = download_verified(&local_client(), &url, &archive, &"0".repeat(64), |_, _| {})
                .await;
            assert!(r.is_err());
            assert!(!archive.exists());
        }

        #[tokio::test]
        async fn a_download_with_the_right_sha_is_kept() {
            let t = tempfile::tempdir().unwrap();
            let archive = t.path().join("a.zip");
            let url = serve_once(b"hello");
            let sha = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
            download_verified(&local_client(), &url, &archive, sha, |_, _| {})
                .await
                .unwrap();
            assert_eq!(std::fs::read(&archive).unwrap(), b"hello");
        }

        #[tokio::test]
        async fn a_failed_request_leaves_no_file() {
            let t = tempfile::tempdir().unwrap();
            let archive = t.path().join("a.zip");
            let r = download_verified(
                &local_client(),
                "http://127.0.0.1:1/x",
                &archive,
                "0",
                |_, _| {},
            )
            .await;
            assert!(r.is_err());
            assert!(!archive.exists());
        }
    }
}
