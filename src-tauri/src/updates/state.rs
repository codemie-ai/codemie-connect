//! What Connect knows about new versions of itself and of the CodeMie CLI, and when it looks
//! again (spec §6.2). Kept in `<default folder>/updates.json`; `super::Updates` reads the clock,
//! the network and the CLI, this file only decides. Times are unix seconds.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// The first check after launch.
pub const FIRST_CHECK_AFTER: i64 = 30;
/// Between checks that worked.
pub const CHECK_EVERY: i64 = 6 * 60 * 60;
/// After one, two, three or more failed checks in a row.
const RETRY_AFTER: [i64; 3] = [15 * 60, 60 * 60, 6 * 60 * 60];

/// Connect itself: the version that runs and the newest release (GitHub).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppVersions {
    pub current: Option<String>,
    pub latest: Option<String>,
    /// This platform's installer in that release.
    pub url: Option<String>,
    /// The release notes the manifest carries, for "What's new".
    pub notes: Option<String>,
    /// The last check that read the release manifest.
    pub checked_at: Option<i64>,
    /// Why the last check couldn't read it; cleared when one does.
    pub error: Option<String>,
}

/// The CodeMie CLI Connect runs: the version on PATH and the newest on npm.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CliVersions {
    pub current: Option<String>,
    pub latest: Option<String>,
    /// The person's own CLI, installed with npm: Connect reports a newer one and never installs it.
    pub own: bool,
    /// Connect's own copy last moved from this version …
    pub updated_from: Option<String>,
    /// … at this time.
    pub updated_at: Option<i64>,
    /// The last check that read npm's latest version.
    pub checked_at: Option<i64>,
    /// Why the last check couldn't read it; cleared when one does.
    pub error: Option<String>,
    /// Windows: why Connect's copy still runs this version though a newer one is installed and
    /// checked beside it (a process uses the CLI), until the switch lands. Not a failed check.
    /// Never read back from `updates.json`: each run of Connect learns it again, from the switch
    /// at launch and then the schedule's.
    #[serde(skip_deserializing)]
    pub waiting: Option<String>,
}

/// "Later" (hidden until a time) or "Skip this version".
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Deferral {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skip: Option<String>,
}

/// `updates.json`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UpdatesFile {
    pub app: AppVersions,
    pub cli: CliVersions,
    /// The last check where every source answered.
    pub checked_at: Option<i64>,
    /// The last check, whatever came of it.
    pub attempted_at: Option<i64>,
    /// Checks in a row where a source failed, in this run of Connect.
    pub failures: u32,
    /// What failed in the last check, a sentence per source; a check that works clears it.
    pub last_error: Option<String>,
    /// Update key -> the version the person was told about.
    pub notified: BTreeMap<String, String>,
    /// Update key -> what the person deferred.
    pub deferred: BTreeMap<String, Deferral>,
}

/// What the window gets: the file without `notified`, and what only the running app knows.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdatesView {
    pub app: AppVersions,
    pub cli: CliVersions,
    pub checked_at: Option<i64>,
    pub attempted_at: Option<i64>,
    pub failures: u32,
    pub last_error: Option<String>,
    pub deferred: BTreeMap<String, Deferral>,
    /// A check runs now.
    pub checking: bool,
    /// When the schedule checks next.
    pub next_check_at: i64,
    /// This copy of Connect can install a new release of itself.
    pub installable: bool,
}

impl UpdatesView {
    pub fn of(f: &UpdatesFile, checking: bool, next_check_at: i64, installable: bool) -> Self {
        Self {
            app: f.app.clone(),
            cli: f.cli.clone(),
            checked_at: f.checked_at,
            attempted_at: f.attempted_at,
            failures: f.failures,
            last_error: f.last_error.clone(),
            deferred: f.deferred.clone(),
            checking,
            next_check_at,
            installable,
        }
    }
}

/// What one check learned from each source, or the sentence saying why it couldn't.
pub struct Answers {
    /// Connect's newest release, this platform's installer and the release notes, from the
    /// manifest on GitHub; `None` when that release has no installer for this platform.
    pub app: Result<Option<(String, String, Option<String>)>, String>,
    /// The CLI's newest version on npm.
    pub cli: Result<String, String>,
    /// The CLI on PATH, when it answered.
    pub cli_current: Option<String>,
}

/// Records a check made `at`: a source that answered updates its own fields even when the other
/// failed. Either failing counts the round as failed for the backoff, and both are checked again
/// together.
pub fn record(f: &mut UpdatesFile, at: i64, answers: &Answers) {
    f.attempted_at = Some(at);
    match &answers.app {
        Ok(release) => {
            // A release with no installer for this platform is no update here: nothing to offer,
            // and the check worked.
            let (latest, url, notes) = release
                .clone()
                .map_or((None, None, None), |(l, u, n)| (Some(l), Some(u), n));
            f.app.latest = latest;
            f.app.url = url;
            // The notes are the latest release's: none when it has none.
            f.app.notes = notes;
            f.app.checked_at = Some(at);
            f.app.error = None;
        }
        Err(e) => f.app.error = Some(e.clone()),
    }
    match &answers.cli {
        Ok(latest) => {
            f.cli.latest = Some(latest.clone());
            f.cli.checked_at = Some(at);
            f.cli.error = None;
        }
        Err(e) => f.cli.error = Some(e.clone()),
    }
    if let Some(current) = &answers.cli_current {
        f.cli.current = Some(current.clone());
    }
    let errors: Vec<&str> = [&f.app.error, &f.cli.error]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect();
    if errors.is_empty() {
        f.checked_at = Some(at);
        f.failures = 0;
        f.last_error = None;
    } else {
        f.failures += 1;
        f.last_error = Some(errors.join(" "));
    }
}

/// The saved state as a launch at `started_at` starts from it: what failed in an earlier run of
/// Connect is history, so the backoff starts at 15 minutes again and no old error shows. A check
/// time after the launch came from a clock that ran ahead: it is dropped, so it can't put the
/// next check off until then.
pub fn for_launch(mut f: UpdatesFile, started_at: i64) -> UpdatesFile {
    for at in [
        &mut f.attempted_at,
        &mut f.checked_at,
        &mut f.app.checked_at,
        &mut f.cli.checked_at,
    ] {
        if at.is_some_and(|t| t > started_at) {
            *at = None;
        }
    }
    if f.attempted_at.is_none_or(|at| at < started_at) {
        f.failures = 0;
        f.last_error = None;
        f.app.error = None;
        f.cli.error = None;
    }
    f
}

/// When the next check is due, for a Connect launched at `started_at`: 30 s after launch, then
/// 6 h after a check that worked, or 15 min, 1 h, then 6 h after failed ones. A Mac that slept
/// past it finds one overdue check, not one per missed slot.
pub fn next_check_at(f: &UpdatesFile, started_at: i64) -> i64 {
    match f.attempted_at.filter(|at| *at >= started_at) {
        None => started_at + FIRST_CHECK_AFTER,
        Some(at) if f.failures == 0 => at + CHECK_EVERY,
        Some(at) => at + RETRY_AFTER[(f.failures as usize).min(RETRY_AFTER.len()) - 1],
    }
}

/// Whether to tell the person about `version` under `key`: not when they were told about it
/// already, nor when they skipped it.
pub fn should_notify(f: &UpdatesFile, key: &str, version: &str) -> bool {
    f.notified.get(key).map(String::as_str) != Some(version)
        && f.deferred.get(key).and_then(|d| d.skip.as_deref()) != Some(version)
}

/// The saved state; a missing, unreadable or wrong-shaped file is no state.
pub fn load(path: &Path) -> UpdatesFile {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Writes the state through a temp file and a rename, so a crash never leaves half a file.
pub fn save(path: &Path, f: &UpdatesFile) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(f)?)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAUNCH: i64 = 1_800_000_000;

    fn checked(at: i64) -> UpdatesFile {
        UpdatesFile {
            checked_at: Some(at),
            attempted_at: Some(at),
            ..Default::default()
        }
    }

    fn failed(at: i64, failures: u32) -> UpdatesFile {
        UpdatesFile {
            checked_at: Some(LAUNCH - 3600),
            attempted_at: Some(at),
            failures,
            last_error: Some("offline".into()),
            ..Default::default()
        }
    }

    #[test]
    fn first_check_is_30_s_after_launch() {
        assert_eq!(next_check_at(&UpdatesFile::default(), LAUNCH), LAUNCH + 30);
        // What an earlier run of Connect checked, however recently and however it went, doesn't
        // move the first check of this one.
        assert_eq!(next_check_at(&checked(LAUNCH - 60), LAUNCH), LAUNCH + 30);
        assert_eq!(next_check_at(&failed(LAUNCH - 60, 3), LAUNCH), LAUNCH + 30);
    }

    #[test]
    fn next_check_is_6_h_after_success() {
        assert_eq!(
            next_check_at(&checked(LAUNCH + 30), LAUNCH),
            LAUNCH + 30 + 6 * 3600
        );
    }

    #[test]
    fn failures_back_off_15_min_1_h_6_h() {
        let at = LAUNCH + 30;
        assert_eq!(next_check_at(&failed(at, 1), LAUNCH), at + 15 * 60);
        assert_eq!(next_check_at(&failed(at, 2), LAUNCH), at + 3600);
        assert_eq!(next_check_at(&failed(at, 3), LAUNCH), at + 6 * 3600);
        assert_eq!(next_check_at(&failed(at, 9), LAUNCH), at + 6 * 3600);
    }

    fn answers(app: bool, cli: bool) -> Answers {
        Answers {
            app: if app {
                Ok(Some((
                    "3.1.0".into(),
                    "https://example.test/3.1.0.dmg".into(),
                    Some("Faster settings.".into()),
                )))
            } else {
                Err("GitHub: offline.".into())
            },
            cli: if cli {
                Ok("0.17.6".into())
            } else {
                Err("npm: offline.".into())
            },
            cli_current: Some("0.17.5".into()),
        }
    }

    #[test]
    fn failures_from_an_earlier_launch_start_the_backoff_over() {
        // Quit offline after three failed checks, launched offline again.
        let mut f = failed(LAUNCH - 60, 3);
        f.cli.error = Some("npm: offline.".into());
        let mut f = for_launch(f, LAUNCH);
        assert_eq!((f.failures, f.last_error.as_deref()), (0, None));
        assert_eq!(f.cli.error, None, "yesterday's error doesn't show");
        assert_eq!(f.checked_at, Some(LAUNCH - 3600), "what was learned stays");
        record(&mut f, LAUNCH + 30, &answers(false, false));
        assert_eq!(f.failures, 1);
        assert_eq!(next_check_at(&f, LAUNCH), LAUNCH + 30 + 15 * 60);
    }

    #[test]
    fn check_times_after_the_launch_are_dropped() {
        // Only a clock that ran ahead in an earlier run leaves them: the first check is 30 s
        // after launch, not a year after that clock's check.
        let year = 365 * 24 * 3600;
        let mut ahead = failed(LAUNCH + year, 2);
        ahead.checked_at = Some(LAUNCH + year);
        ahead.app.checked_at = Some(LAUNCH + year);
        ahead.cli.checked_at = Some(LAUNCH + year);
        let f = for_launch(ahead, LAUNCH);
        assert_eq!((f.attempted_at, f.checked_at), (None, None));
        assert_eq!((f.app.checked_at, f.cli.checked_at), (None, None));
        assert_eq!((f.failures, f.last_error.as_deref()), (0, None));
        assert_eq!(next_check_at(&f, LAUNCH), LAUNCH + 30);
        // Times before the launch stay.
        let f = for_launch(checked(LAUNCH - 60), LAUNCH);
        assert_eq!(f.attempted_at, Some(LAUNCH - 60));
        assert_eq!(f.checked_at, Some(LAUNCH - 60));
    }

    #[test]
    fn a_source_that_answered_is_kept_when_the_other_failed() {
        // The manifest is down, npm answers.
        let mut f = UpdatesFile::default();
        record(&mut f, LAUNCH + 30, &answers(false, true));
        assert_eq!(f.cli.latest.as_deref(), Some("0.17.6"));
        assert_eq!(f.cli.checked_at, Some(LAUNCH + 30));
        assert_eq!(f.cli.error, None);
        assert_eq!(f.app.error.as_deref(), Some("GitHub: offline."));
        assert_eq!(f.app.checked_at, None);
        assert_eq!((f.failures, f.checked_at), (1, None));
        assert_eq!(f.last_error.as_deref(), Some("GitHub: offline."));

        // The reverse, in the next round: each source keeps what it last learned.
        record(&mut f, LAUNCH + 930, &answers(true, false));
        assert_eq!(f.app.latest.as_deref(), Some("3.1.0"));
        assert_eq!(f.app.notes.as_deref(), Some("Faster settings."));
        assert_eq!(f.app.checked_at, Some(LAUNCH + 930));
        assert_eq!(f.app.error, None);
        assert_eq!(f.cli.latest.as_deref(), Some("0.17.6"));
        assert_eq!(f.cli.checked_at, Some(LAUNCH + 30));
        assert_eq!(f.cli.error.as_deref(), Some("npm: offline."));
        assert_eq!((f.failures, f.checked_at), (2, None));

        record(&mut f, LAUNCH + 4530, &answers(true, true));
        assert_eq!((f.failures, f.checked_at), (0, Some(LAUNCH + 4530)));
        assert_eq!((f.last_error, f.cli.error), (None, None));
    }

    #[test]
    fn a_release_with_no_installer_here_is_no_update_and_no_failure() {
        // An earlier check found 3.1.0 for this platform; the newest release has no installer
        // for it (the manifest was made before the Windows one was built).
        let mut f = UpdatesFile::default();
        record(&mut f, LAUNCH + 30, &answers(true, true));
        let none_here = Answers {
            app: Ok(None),
            ..answers(true, true)
        };
        record(&mut f, LAUNCH + 60, &none_here);
        assert_eq!(f.app.latest, None);
        assert_eq!((f.app.url.as_deref(), f.app.notes.as_deref()), (None, None));
        assert_eq!(f.app.checked_at, Some(LAUNCH + 60));
        assert_eq!(f.app.error, None);
        assert_eq!((f.failures, f.last_error.as_deref()), (0, None));
        assert_eq!(f.checked_at, Some(LAUNCH + 60));
        assert_eq!(next_check_at(&f, LAUNCH), LAUNCH + 60 + 6 * 3600);
    }

    #[test]
    fn long_sleep_runs_one_overdue_check() {
        // Checked 30 s after launch, then the Mac slept for three days.
        let mut f = checked(LAUNCH + 30);
        let woke = LAUNCH + 3 * 24 * 3600;
        assert!(woke >= next_check_at(&f, LAUNCH), "the check is overdue");
        // That one check runs; the next is 6 h after it, not one per missed slot.
        f.checked_at = Some(woke + 2);
        f.attempted_at = Some(woke + 2);
        assert_eq!(next_check_at(&f, LAUNCH), woke + 2 + 6 * 3600);
        assert!(woke + 60 < next_check_at(&f, LAUNCH));
    }

    #[test]
    fn should_notify_once_per_version_and_never_for_a_skipped_one() {
        let mut f = UpdatesFile::default();
        assert!(should_notify(&f, "update:app", "3.1.0"));
        f.notified.insert("update:app".into(), "3.1.0".into());
        assert!(!should_notify(&f, "update:app", "3.1.0"));
        assert!(should_notify(&f, "update:app", "3.2.0"));
        f.deferred.insert(
            "update:cli".into(),
            Deferral {
                until: None,
                skip: Some("0.17.6".into()),
            },
        );
        assert!(!should_notify(&f, "update:cli", "0.17.6"));
        assert!(should_notify(&f, "update:cli", "0.17.7"));
    }

    #[test]
    fn bad_state_file_reads_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("updates.json");
        assert_eq!(load(&path), UpdatesFile::default(), "missing");
        for bad in ["not json", r#"{"app": 5}"#] {
            std::fs::write(&path, bad).unwrap();
            assert_eq!(load(&path), UpdatesFile::default(), "{bad}");
        }
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        // The default folder may not be there yet on a first launch.
        let path = dir.path().join("workspace").join("updates.json");
        let f = UpdatesFile {
            app: AppVersions {
                current: Some("3.0.0".into()),
                latest: Some("3.1.0".into()),
                url: Some("https://example.test/CodeMie-Connect-3.1.0-aarch64.dmg".into()),
                notes: Some("Faster CodeMie settings.".into()),
                checked_at: Some(LAUNCH + 30),
                error: None,
            },
            cli: CliVersions {
                current: Some("0.17.6".into()),
                latest: Some("0.17.6".into()),
                own: false,
                updated_from: Some("0.17.5".into()),
                updated_at: Some(LAUNCH + 40),
                checked_at: Some(LAUNCH + 30),
                error: None,
                waiting: None,
            },
            checked_at: Some(LAUNCH + 30),
            attempted_at: Some(LAUNCH + 30),
            failures: 0,
            last_error: None,
            notified: [("update:app".to_string(), "3.1.0".to_string())].into(),
            deferred: [(
                "update:app".to_string(),
                Deferral {
                    until: Some(LAUNCH + 86_400),
                    skip: None,
                },
            )]
            .into(),
        };
        save(&path, &f).unwrap();
        assert_eq!(load(&path), f);
        let text = std::fs::read_to_string(&path).unwrap();
        for key in ["\"checkedAt\"", "\"updatedFrom\"", "\"lastError\""] {
            assert!(text.contains(key), "{key} in {text}");
        }
        // Written through a temp file and a rename: nothing else is left beside it.
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            1
        );
    }
}
