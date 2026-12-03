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

/// Connect itself: the version that runs and the newest release.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppVersions {
    pub current: Option<String>,
    pub latest: Option<String>,
    /// This platform's installer in that release.
    pub url: Option<String>,
    /// The release notes the manifest carries, for "What's new".
    pub notes: Option<String>,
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
    /// The last check that worked.
    pub checked_at: Option<i64>,
    /// The last check, whatever came of it.
    pub attempted_at: Option<i64>,
    /// Checks that failed in a row.
    pub failures: u32,
    /// Why the last check failed; a check that works clears it.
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
            },
            cli: CliVersions {
                current: Some("0.17.6".into()),
                latest: Some("0.17.6".into()),
                own: false,
                updated_from: Some("0.17.5".into()),
                updated_at: Some(LAUNCH + 40),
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
