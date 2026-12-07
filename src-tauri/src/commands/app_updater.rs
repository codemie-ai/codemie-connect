use reqwest::Client;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::error::{CmdResult, InstallerError};

/// Connect's own update refuses with these (spec §6.6), before it downloads anything.
const BUSY: &str = "Connect is installing CodeMie tools. Update when that finishes.";
/// … with this when it runs already (a second press, from any page) …
const ALREADY: &str = "Connect is already installing this update.";
/// … with this when the release is no newer than the running copy …
fn up_to_date(current: &str) -> String {
    format!("CodeMie Connect {current} is already up to date.")
}
/// … and says this while the new app waits for a CodeMie operation the window started meanwhile.
#[cfg(not(windows))]
const WAITING: &str = "Installed. Connect restarts when the CodeMie install finishes.";
/// Windows: the installer only runs once Connect quits (`run_pending_installer`).
#[cfg(windows)]
const WAITING: &str =
    "Downloaded. Connect installs it and restarts when the CodeMie install finishes.";
/// Windows: a download that isn't a Windows program is never run.
#[cfg(any(windows, test))]
const NOT_AN_INSTALLER: &str =
    "The downloaded update isn't a Windows installer, so Connect didn't install it.";

/// Connect's own update holds this from before it reads the manifest until it fails, or until
/// Connect quits once the new app is in place. `download_and_install` is its one writer. Process-
/// wide, so it holds on the recovery page too, where no workspace opened.
static UPDATE_HELD: AtomicBool = AtomicBool::new(false);

/// Connect's own update runs: downloading, swapping, or waiting to restart.
pub(crate) fn update_held() -> bool {
    UPDATE_HELD.load(Ordering::SeqCst)
}
/// … and with this when the new app isn't signed by the running app's team (macOS checks it;
/// the tests use it as any refusal).
#[cfg(any(target_os = "macos", test))]
const TEAM_MISMATCH: &str =
    "The downloaded app isn't signed by the same team as this one, so Connect didn't install it.";

fn unsigned(version: &str) -> String {
    format!("This copy of Connect isn't signed, so it can't update itself. Download {version} from the releases page.")
}

/// Release notes past this many characters are cut (as `generate-release-manifest.mjs` does).
const NOTES_LIMIT: usize = 8000;

// System tools by their full path: Connect puts user-writable folders first on its own PATH.
#[cfg(target_os = "macos")]
const CODESIGN: &str = "/usr/bin/codesign";
#[cfg(target_os = "macos")]
const HDIUTIL: &str = "/usr/bin/hdiutil";
#[cfg(target_os = "macos")]
const DITTO: &str = "/usr/bin/ditto";

/// The session log keeps why an update stopped; tests, which make up what they refuse, only
/// print it.
#[cfg(target_os = "macos")]
fn log_line(line: &str) {
    if cfg!(test) {
        eprintln!("{line}");
    } else {
        crate::commands::logger::write_line(line, "stderr");
    }
}

/// Windows: the installer an update downloaded, which runs as Connect exits.
#[cfg(windows)]
static PENDING_INSTALLER: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Windows: only checks the download and keeps it. The NSIS installer closes a running Connect,
/// so it starts as Connect exits (`run_pending_installer`), after `restart_when_free` waited for
/// the CodeMie operations quitting would end.
#[cfg(target_os = "windows")]
fn launch_installer(installer_path: &Path, _team: Option<&str>) -> CmdResult<()> {
    keep_installer(installer_path, &PENDING_INSTALLER)
}

/// Keeps `path` in `pending` if it is a Windows program (it starts with `MZ`).
#[cfg(any(windows, test))]
fn keep_installer(path: &Path, pending: &std::sync::Mutex<Option<PathBuf>>) -> CmdResult<()> {
    use std::io::Read;
    let mut head = [0u8; 2];
    let program = std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && &head == b"MZ";
    if !program {
        return Err(InstallerError::Other(NOT_AN_INSTALLER.into()));
    }
    *pending.lock().unwrap() = Some(path.to_path_buf());
    Ok(())
}

/// The NSIS installer as an in-place update (tauri-bundler's `installer.nsi`, as
/// tauri-plugin-updater runs it): `/UPDATE` skips the old copy's uninstaller, whose hook deletes
/// the CLI runtime, `/P` installs with no pages and closes Connect without asking, `/R` starts
/// the new Connect when it is done.
#[cfg(any(windows, test))]
fn installer_command(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.args(["/UPDATE", "/P", "/R"]);
    cmd
}

/// Windows: starts the installer an update downloaded, if there is one. Called on
/// `RunEvent::Exit`, which nothing refuses, so the installer never closes a Connect that still
/// runs a CodeMie operation.
#[cfg(windows)]
pub(crate) fn run_pending_installer() {
    let Some(installer) = PENDING_INSTALLER.lock().unwrap().take() else {
        return;
    };
    eprintln!("[app-updater] Launching installer: {}", installer.display());
    if let Err(e) = installer_command(&installer).spawn() {
        crate::commands::logger::write_line(
            &format!("The update's installer didn't start: {e}"),
            "stderr",
        );
    }
}

/// A DMG cannot be run like the Windows setup exe. Mount it, swap the running
/// app's bundle for the one inside once it shows the running app's `team`, and
/// start the new app once this process has exited. The DMG goes either way.
#[cfg(target_os = "macos")]
fn launch_installer(installer_path: &Path, team: Option<&str>) -> CmdResult<()> {
    let installed = (|| {
        let team = team.ok_or_else(|| InstallerError::Other(TEAM_MISMATCH.to_string()))?;
        let exe = std::env::current_exe()?;
        let app = app_bundle_of(&exe).ok_or_else(|| {
            InstallerError::Other("CodeMie Connect is not running from an app bundle".to_string())
        })?;
        install_app_from_dmg(installer_path, &app, team).map(|()| app)
    })();
    let _ = std::fs::remove_file(installer_path);
    let app = installed?;

    // Wait for this process to exit, so the new app does not start next to the old one.
    Command::new("/bin/sh")
        .args([
            "-c",
            "while kill -0 \"$1\" 2>/dev/null; do /bin/sleep 0.2; done; /usr/bin/open \"$2\"",
            "sh",
        ])
        .arg(std::process::id().to_string())
        .arg(&app)
        .spawn()?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn app_bundle_of(exe: &Path) -> Option<PathBuf> {
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|ext| ext == "app"))
        .map(Path::to_path_buf)
}

/// Swaps `target` for the app in `dmg` only once its copy passes `verify_same_team`.
#[cfg(target_os = "macos")]
fn install_app_from_dmg(dmg: &Path, target: &Path, team: &str) -> CmdResult<()> {
    swap_in_app_from_dmg(dmg, target, |staged| verify_same_team(staged, team))
}

/// Mounts `dmg` read-only, copies the app in it next to `target`, lets `check` refuse that copy,
/// then replaces `target` with it.
#[cfg(target_os = "macos")]
fn swap_in_app_from_dmg(
    dmg: &Path,
    target: &Path,
    check: impl FnOnce(&Path) -> CmdResult<()>,
) -> CmdResult<()> {
    let mount =
        std::env::temp_dir().join(format!("codemie-update-{}", uuid::Uuid::new_v4().simple()));
    run_tool(
        Command::new(HDIUTIL)
            .args([
                "attach",
                "-nobrowse",
                "-readonly",
                "-noautoopen",
                "-mountpoint",
            ])
            .arg(&mount)
            .arg(dmg),
    )?;
    let result = app_in(&mount).and_then(|new_app| replace_app_bundle(&new_app, target, check));
    detach(&mount);
    result
}

/// Detaches the update's image; a volume still in use is forced off, and a failure is logged.
#[cfg(target_os = "macos")]
fn detach(mount: &Path) {
    if run_tool(Command::new(HDIUTIL).arg("detach").arg(mount)).is_ok() {
        return;
    }
    if let Err(e) = run_tool(Command::new(HDIUTIL).args(["detach", "-force"]).arg(mount)) {
        log_line(&format!(
            "The update's image stays mounted at {}: {e}",
            mount.display()
        ));
    }
}

/// The `.app` folder at the top of the mounted image. A link is refused: it could point anywhere.
#[cfg(target_os = "macos")]
fn app_in(mount: &Path) -> CmdResult<PathBuf> {
    let app = std::fs::read_dir(mount)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .find(|p| p.extension().is_some_and(|ext| ext == "app"))
        .ok_or_else(|| InstallerError::Other("The update has no app in it".to_string()))?;
    if !std::fs::symlink_metadata(&app)?.is_dir() {
        return Err(InstallerError::Other(
            "The update's app isn't a folder in the downloaded image, so Connect didn't install it."
                .to_string(),
        ));
    }
    Ok(app)
}

/// Copies `new_app` next to `target`, lets `check` refuse the copy (removed then), and swaps it in.
/// The copy is what gets installed, so it is what's checked: the image can't change after that.
#[cfg(target_os = "macos")]
fn replace_app_bundle(
    new_app: &Path,
    target: &Path,
    check: impl FnOnce(&Path) -> CmdResult<()>,
) -> CmdResult<()> {
    // Copy next to the installed app first, so a failed copy leaves it untouched.
    let staged = target.with_extension("app-update");
    let old = target.with_extension("app-old");
    let _ = std::fs::remove_dir_all(&staged);
    let _ = std::fs::remove_dir_all(&old);
    if let Err(e) =
        run_tool(Command::new(DITTO).arg(new_app).arg(&staged)).and_then(|()| check(&staged))
    {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(e);
    }

    std::fs::rename(target, &old)?;
    if let Err(e) = std::fs::rename(&staged, target) {
        let _ = std::fs::rename(&old, target);
        return Err(e.into());
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

#[cfg(target_os = "macos")]
fn run_tool(cmd: &mut Command) -> CmdResult<()> {
    let out = cmd.output()?;
    if out.status.success() {
        return Ok(());
    }
    Err(InstallerError::Other(format!(
        "{} failed: {}",
        cmd.get_program().to_string_lossy(),
        String::from_utf8_lossy(&out.stderr).trim()
    )))
}

/// The Team ID in what `codesign -dv` printed to stderr; `None` for an ad-hoc or unsigned app
/// (`TeamIdentifier=not set`), or anything else that isn't one.
#[cfg(target_os = "macos")]
fn parse_team_id(codesign_stderr: &str) -> Option<String> {
    codesign_stderr
        .lines()
        .find_map(|line| line.trim().strip_prefix("TeamIdentifier="))
        .map(str::trim)
        .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(str::to_string)
}

/// The Team ID that signed the running app (`codesign -dv` on its `.app`); `None` for a build
/// that isn't in a team-signed bundle, such as a dev build.
#[cfg(target_os = "macos")]
pub(crate) fn running_team_id() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    team_of(&app_bundle_of(&exe)?)
}

/// Windows updates through its own installer: no team to compare.
#[cfg(not(target_os = "macos"))]
pub(crate) fn running_team_id() -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
fn team_of(app: &Path) -> Option<String> {
    let out = Command::new(CODESIGN)
        .args(["-dv", "--verbose=2"])
        .arg(app)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_team_id(&String::from_utf8_lossy(&out.stderr))
}

/// Whether this copy may install a release of itself: one a team signed on macOS (an unsigned
/// build is never offered an install), any copy elsewhere.
pub(crate) fn installable(team: Option<&str>) -> bool {
    !cfg!(target_os = "macos") || team.is_some()
}

/// Refuses `new_app` unless `codesign --verify --deep --strict` passes it as signed through
/// Apple's certificates for `team`, and `codesign -dv` names the same team. Fails closed: a
/// codesign that can't run, an app with no Team ID or another team all refuse, the reason logged.
#[cfg(target_os = "macos")]
fn verify_same_team(new_app: &Path, team: &str) -> CmdResult<()> {
    let refuse = |why: &str| {
        log_line(&format!("Update refused for {}: {why}", new_app.display()));
        Err(InstallerError::Other(TEAM_MISMATCH.to_string()))
    };
    if team.is_empty() || !team.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return refuse(&format!("{team:?} is no Team ID"));
    }
    // Apple's anchor: a certificate someone made up with this team's name in it doesn't pass.
    let requirement =
        format!("=anchor apple generic and certificate leaf[subject.OU] = \"{team}\"");
    match Command::new(CODESIGN)
        .args(["--verify", "--deep", "--strict", "-R"])
        .arg(&requirement)
        .arg(new_app)
        .output()
    {
        Err(e) => return refuse(&format!("codesign couldn't run: {e}")),
        Ok(out) if !out.status.success() => {
            return refuse(&format!(
                "codesign --verify: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
        Ok(_) => {}
    }
    match team_of(new_app) {
        Some(found) if found == team => Ok(()),
        Some(found) => refuse(&format!("signed by team {found}, this copy by {team}")),
        None => refuse("it has no Team ID"),
    }
}

const DEFAULT_BASE_URL: &str =
    "https://github.com/codemie-ai/codemie-connect/releases/latest/download";

/// Where the update manifest lives (configurable via CODEMIE_INSTALLER_BASE_URL).
fn get_base_url() -> String {
    base_url_from(std::env::var("CODEMIE_INSTALLER_BASE_URL").ok())
}

/// The override when one is set, the latest codemie-connect release otherwise.
/// Split out so the default is tested without touching the process env.
fn base_url_from(override_url: Option<String>) -> String {
    override_url.unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
}

/// One manifest for every platform: the latest version and, per platform,
/// where its installer is.
pub(crate) fn get_manifest_url() -> String {
    format!("{}/manifest.json", get_base_url())
}

#[derive(serde::Deserialize)]
struct PlatformEntry {
    url: String,
}

#[derive(serde::Deserialize)]
struct Manifest {
    version: String,
    platforms: std::collections::HashMap<String, PlatformEntry>,
    /// The release's notes, for "What's new"; older manifests have none.
    #[serde(default)]
    notes: Option<String>,
}

#[cfg(target_os = "windows")]
fn platform_key() -> &'static str {
    "windows-x86_64"
}

#[cfg(not(target_os = "windows"))]
fn platform_key() -> &'static str {
    "darwin-aarch64"
}

/// The latest version, this platform's installer URL and the release notes (trimmed, at most
/// 8 000 characters, `None` when blank). A manifest that can't be read or has a bad version is
/// an error; one with no entry for this platform is `None`: that release has no installer here
/// (the Windows one is built by hand, after the manifest), so there is no update for it.
fn parse_manifest(
    text: &str,
    platform: &str,
) -> CmdResult<Option<(String, String, Option<String>)>> {
    let manifest: Manifest = serde_json::from_str(text)
        .map_err(|e| InstallerError::Other(format!("Failed to parse manifest: {e}")))?;
    if !is_valid_version(&manifest.version) {
        return Err(InstallerError::Other(format!(
            "Invalid version in manifest: {}",
            manifest.version
        )));
    }
    let Some(entry) = manifest.platforms.get(platform) else {
        return Ok(None);
    };
    let notes = manifest
        .notes
        .map(|n| n.trim().chars().take(NOTES_LIMIT).collect::<String>())
        .filter(|n| !n.is_empty());
    Ok(Some((manifest.version, entry.url.clone(), notes)))
}

/// The release manifest's text as the server sent it; the update checks read it this way, so a
/// timeout stays a timeout.
pub(crate) async fn manifest_text(client: &Client, url: &str) -> reqwest::Result<String> {
    client.get(url).send().await?.text().await
}

/// `parse_manifest` for this platform.
pub(crate) fn read_manifest(text: &str) -> CmdResult<Option<(String, String, Option<String>)>> {
    parse_manifest(text, platform_key())
}

/// The release to install: the manifest's, refused when it has no installer for this platform.
async fn fetch_manifest(client: &Client, url: &str) -> CmdResult<(String, String, Option<String>)> {
    let failed = |what: &str, e: reqwest::Error| {
        let why = if e.is_timeout() {
            "it timed out".to_string()
        } else {
            e.to_string()
        };
        InstallerError::Other(format!("Failed to {what} manifest: {why}"))
    };
    let text = client
        .get(url)
        .send()
        .await
        .map_err(|e| failed("fetch", e))?
        .text()
        .await
        .map_err(|e| failed("read", e))?;
    read_manifest(&text)?.ok_or_else(|| {
        InstallerError::Other(format!(
            "No installer available for platform '{}'",
            platform_key()
        ))
    })
}

/// Time limits for the update's network calls; tests lower them.
pub(crate) struct Limits {
    /// To connect to the server.
    pub connect: Duration,
    /// For the whole manifest answer.
    pub manifest: Duration,
    /// For the download's answer to begin, and for each piece of it after that.
    pub chunk: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            manifest: Duration::from_secs(30),
            chunk: Duration::from_secs(30),
        }
    }
}

/// The client for the release manifest: it connects in `connect` and answers in `manifest`.
pub(crate) fn manifest_client(limits: &Limits) -> CmdResult<Client> {
    Client::builder()
        .connect_timeout(limits.connect)
        .timeout(limits.manifest)
        .build()
        .map_err(|e| {
            InstallerError::Other(format!("Connect couldn't set up its network client ({e})."))
        })
}

/// The client for the installer: no limit on the whole download, which `download` times per piece.
/// https only, a redirect included; tests serve theirs over http on this machine.
fn download_client(limits: &Limits) -> CmdResult<Client> {
    Client::builder()
        .connect_timeout(limits.connect)
        .https_only(!cfg!(test))
        .build()
        .map_err(|e| {
            InstallerError::Other(format!("Connect couldn't set up its network client ({e})."))
        })
}

const STALLED: &str = "The update's download stalled. Check your connection and try again.";

/// The installer comes over https only. `loopback_http` lets tests serve theirs over http on
/// this machine; Connect passes `cfg!(test)`.
fn allowed_download_url(url: &str, loopback_http: bool) -> bool {
    match reqwest::Url::parse(url) {
        Ok(url) if url.scheme() == "https" => true,
        Ok(url) if url.scheme() == "http" => {
            loopback_http && matches!(url.host_str(), Some("127.0.0.1" | "localhost"))
        }
        _ => false,
    }
}

/// The installer's file name: the last part of `url`'s path with only `[A-Za-z0-9._-]` kept, so
/// it can't leave the folder it is saved in; `installer` when nothing usable is left.
fn installer_name(url: &str) -> String {
    let last = reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.path_segments()?.next_back().map(str::to_string))
        .unwrap_or_default();
    let name: String = last
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    if name.chars().all(|c| c == '.') {
        "installer".to_string()
    } else {
        name
    }
}

/// Streams `url` into a new file in `dir`, named after the installer, and answers its path. The
/// whole percent is reported when it changes, and 100 at the end; with no length from the
/// server, only the 100. The answer, and each piece after it, must come within `limits.chunk`.
/// On any failure the file is removed. Only an https `url` is downloaded.
async fn download(
    client: &Client,
    url: &str,
    dir: &Path,
    limits: &Limits,
    progress: impl FnMut(u8),
) -> CmdResult<PathBuf> {
    if !allowed_download_url(url, cfg!(test)) {
        return Err(InstallerError::Other(
            "The update's download address isn't https, so Connect didn't download it.".into(),
        ));
    }
    let path = dir.join(format!(
        "{}-{}",
        uuid::Uuid::new_v4().simple(),
        installer_name(url)
    ));
    let result = stream_to(client, url, &path, limits, progress).await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&path).await;
    }
    result.map(|()| path)
}

async fn stream_to(
    client: &Client,
    url: &str,
    path: &Path,
    limits: &Limits,
    mut progress: impl FnMut(u8),
) -> CmdResult<()> {
    use tokio::io::AsyncWriteExt;
    let failed =
        |e: reqwest::Error| InstallerError::Other(format!("Failed to download the update: {e}"));
    let mut response = tokio::time::timeout(limits.chunk, client.get(url).send())
        .await
        .map_err(|_| InstallerError::Other(STALLED.into()))?
        .and_then(reqwest::Response::error_for_status)
        .map_err(failed)?;
    let total = response.content_length().filter(|n| *n > 0);
    // A new file: never one someone left at this path.
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .await?;
    let (mut done, mut told) = (0u64, None);
    while let Some(chunk) = tokio::time::timeout(limits.chunk, response.chunk())
        .await
        .map_err(|_| InstallerError::Other(STALLED.into()))?
        .map_err(failed)?
    {
        file.write_all(&chunk).await?;
        done += chunk.len() as u64;
        if let Some(total) = total {
            let percent = (done.saturating_mul(100) / total).min(100) as u8;
            if told != Some(percent) {
                told = Some(percent);
                progress(percent);
            }
        }
    }
    file.flush().await?;
    if total.is_some_and(|total| done != total) {
        return Err(InstallerError::Other(
            "The update's download was cut short. Try again.".into(),
        ));
    }
    if told != Some(100) {
        progress(100);
    }
    Ok(())
}

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Validate that a version string is a valid semantic version (minimum: N.N.N, e.g., 2.1.0)
/// Also accepts 4+ part versions like N.N.N.N (e.g., 2.1.0.1)
fn is_valid_version(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    // Require at least 3 parts (MAJOR.MINOR.PATCH as minimum)
    if parts.len() < 3 {
        return false;
    }
    // All parts must be non-empty and contain only digits
    parts
        .iter()
        .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// Compare semantic versions: returns true if new_version > current_version
pub(crate) fn is_newer_version(current: &str, new: &str) -> bool {
    let current_parts: Vec<u32> = current.split('.').filter_map(|p| p.parse().ok()).collect();
    let new_parts: Vec<u32> = new.split('.').filter_map(|p| p.parse().ok()).collect();

    for i in 0..new_parts.len().max(current_parts.len()) {
        let new_part = new_parts.get(i).copied().unwrap_or(0);
        let current_part = current_parts.get(i).copied().unwrap_or(0);
        if new_part > current_part {
            return true;
        } else if new_part < current_part {
            return false;
        }
    }
    false
}

/// "Check now": checks at once, whatever the schedule says (`crate::updates`), and answers the
/// newer release, if there is one. When the release manifest couldn't be read, it says why
/// instead of "no update"; npm failing doesn't fail it. Only the legacy installer page asks (the
/// workspace uses `updates_check`).
#[tauri::command]
pub async fn check_for_update(
    call: tauri::ipc::Request<'_>,
    updates: State<'_, crate::updates::Updates>,
) -> CmdResult<Option<String>> {
    crate::plugins::caller::require_main_frame(&call)?;
    let view = updates.check(true).await;
    if let Some(error) = view.app.error {
        return Err(InstallerError::Other(error));
    }
    Ok(view
        .app
        .latest
        .filter(|latest| is_newer_version(APP_VERSION, latest)))
}

/// What decides, before anything is downloaded, whether this copy may update itself now.
pub(crate) struct Gate<'a> {
    /// The update's own hold (`UPDATE_HELD` in the app), which only the update writes. The
    /// schedule's CLI install doesn't start while it is held, and Connect doesn't quit until the
    /// new app is in place (`crate::workspace::exit_allowed`).
    pub update: &'a AtomicBool,
    /// `Core.installer_busy`: the window runs setup or a CodeMie install. Only read here.
    pub window: &'a AtomicBool,
    /// `Updates::cli_installing`: the schedule installs Connect's CLI copy. Only read here.
    pub scheduled: &'a AtomicBool,
    /// `Core.quitting_for_update`: set once the new app is in place, so Connect may quit while
    /// the update still holds `update`.
    pub quitting: &'a AtomicBool,
    /// `installable` for this copy.
    pub installable: bool,
    /// The version that runs: only a newer release is installed.
    pub current: &'a str,
    /// The newest release the last check found, which the refusal names.
    pub latest: Option<String>,
}

/// Holds the update's flag; lets it go when dropped unless `kept`.
struct Hold<'a>(Option<&'a AtomicBool>);

impl<'a> Hold<'a> {
    /// Takes it in one step, so a second update finds it taken.
    fn take(flag: &'a AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self(Some(flag)))
    }

    /// Connect quits holding it.
    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        if let Some(flag) = self.0 {
            flag.store(false, Ordering::SeqCst);
        }
    }
}

/// Connect's own update up to the swap. Refuses first, asking nothing of the network, when this
/// copy isn't installable, the update runs already or CodeMie tools are installing; then reads
/// the manifest, refuses a release no newer than `current`, downloads this platform's installer
/// into `dir` and hands it to `install` (off the async runtime). A failure lets `update` go and
/// removes the installer; success keeps it and sets `quitting`, so Connect can quit to finish the
/// update. It never writes the window's or the schedule's flag.
async fn update_app(
    gate: Gate<'_>,
    limits: &Limits,
    manifest_url: &str,
    dir: &Path,
    progress: impl FnMut(u8),
    install: impl FnOnce(PathBuf) -> CmdResult<()> + Send + 'static,
) -> CmdResult<()> {
    if !gate.installable {
        let version = gate.latest.as_deref().unwrap_or("the new version");
        return Err(InstallerError::Other(unsigned(version)));
    }
    // Its own hold first, in one step; then the others. The schedule takes its flag before it
    // reads this one, so the update and the schedule's install never both start.
    let hold = Hold::take(gate.update).ok_or_else(|| InstallerError::Other(ALREADY.into()))?;
    if gate.window.load(Ordering::SeqCst) || gate.scheduled.load(Ordering::SeqCst) {
        return Err(InstallerError::Other(BUSY.into()));
    }
    let (version, url, _) = fetch_manifest(&manifest_client(limits)?, manifest_url).await?;
    // A manifest rolled back or pointed elsewhere never installs an older or the same build.
    if !is_newer_version(gate.current, &version) {
        return Err(InstallerError::Other(up_to_date(gate.current)));
    }
    eprintln!("[app-updater] Downloading {version} from {url}");
    let installer = download(&download_client(limits)?, &url, dir, limits, progress).await?;
    let path = installer.clone();
    let installed = tokio::task::spawn_blocking(move || install(path))
        .await
        .unwrap_or_else(|e| Err(InstallerError::Other(format!("The update stopped: {e}"))));
    if installed.is_err() {
        let _ = tokio::fs::remove_file(&installer).await;
    }
    installed?;
    gate.quitting.store(true, Ordering::SeqCst);
    hold.keep();
    Ok(())
}

/// After the swap: waits while the window or the schedule runs a CodeMie operation, which
/// quitting would end, calling `waiting` once if it has to. The wait has no time limit: a guided
/// setup (`spawn_pty` under `service.hold`) waits for the person as long as they take, and the
/// update's row reads `WAITING` meanwhile.
async fn wait_until_free(
    window: &AtomicBool,
    scheduled: &AtomicBool,
    poll: Duration,
    waiting: impl FnOnce(),
) {
    let busy = || window.load(Ordering::SeqCst) || scheduled.load(Ordering::SeqCst);
    if !busy() {
        return;
    }
    waiting();
    while busy() {
        tokio::time::sleep(poll).await;
    }
}

/// Restarts Connect once nothing holds it open: waits (`wait_until_free`, saying `waiting` once
/// at most), gives the installer `settle` to start, then asks to quit (`exit`) if nothing started
/// meanwhile. An operation that starts as the quit is asked makes the exit gate refuse it, so it
/// waits again and asks again; only the process ending stops it.
async fn restart_when_free(
    window: &AtomicBool,
    scheduled: &AtomicBool,
    poll: Duration,
    settle: Duration,
    waiting: impl FnOnce(),
    exit: impl Fn(),
) {
    let mut waiting = Some(waiting);
    loop {
        wait_until_free(window, scheduled, poll, || {
            if let Some(say) = waiting.take() {
                say();
            }
        })
        .await;
        tokio::time::sleep(settle).await;
        if !window.load(Ordering::SeqCst) && !scheduled.load(Ordering::SeqCst) {
            exit();
        }
        tokio::time::sleep(poll).await;
    }
}

/// Connect's own update from the window: refuses, downloads and swaps (`update_app`), then
/// restarts Connect once nothing holds it (`restart_when_free`). A failure answers with its
/// error; a successful install ends the process, so it never answers.
#[tauri::command]
pub async fn download_and_install(
    call: tauri::ipc::Request<'_>,
    app: AppHandle,
    updates: State<'_, crate::updates::Updates>,
    id: String,
) -> CmdResult<()> {
    crate::plugins::caller::require_main_frame(&call)?;
    let core = app
        .try_state::<crate::workspace::WorkspaceState>()
        .and_then(|w| w.core.clone());
    // No workspace opened (the recovery page): no window operation to wait for, and nothing
    // stops the quit.
    let (free, quits) = (AtomicBool::new(false), AtomicBool::new(false));
    let window = core.as_ref().map_or(&free, |core| &core.installer_busy);
    let quitting = core
        .as_ref()
        .map_or(&quits, |core| &core.quitting_for_update);
    let team = updates.team();
    let gate = Gate {
        update: &UPDATE_HELD,
        window,
        scheduled: updates.cli_installing(),
        quitting,
        installable: updates.installable(),
        current: APP_VERSION,
        latest: updates.view().app.latest,
    };
    let progress = |percent: u8| {
        let _ = app.emit(
            "engine:update-progress",
            serde_json::json!({ "id": id, "percent": percent }),
        );
    };
    let updated = update_app(
        gate,
        &Limits::default(),
        &get_manifest_url(),
        &std::env::temp_dir(),
        progress,
        move |installer| launch_installer(&installer, team.as_deref()),
    )
    .await;
    if let Err(e) = updated {
        // What waited for the update (a notification) goes on, unless setup or an install holds it.
        if let Some(core) = core.filter(|core| !core.installer_busy.load(Ordering::SeqCst)) {
            core.emit("workspace:installer-settled");
        }
        return Err(e);
    }

    // The new app is in place. A CodeMie operation the window started during the download ends
    // first (quitting would stop it); the update's row says why Connect hasn't restarted yet.
    // Exiting releases file locks so the installer can proceed. The command never answers: the
    // exit ends the process.
    restart_when_free(
        window,
        updates.cli_installing(),
        Duration::from_millis(250),
        Duration::from_millis(500),
        || {
            let _ = app.emit(
                "engine:update-progress",
                serde_json::json!({ "id": id, "message": WAITING }),
            );
        },
        || {
            eprintln!("[app-updater] Exiting app to release file locks. Installer will proceed...");
            app.exit(0);
        },
    )
    .await;

    Ok(())
}

/// Exits Connect. The window calls it after `download_and_install`, but a successful install ends
/// the process itself (`restart_when_free`), so in the app that call is never reached.
#[tauri::command]
pub fn restart_app(app: AppHandle) {
    eprintln!("[app-updater] Exiting app to let installer take over");
    // Don't call app.restart() — it crashes when the installer is running.
    // The NSIS installer will close the old app and launch the new one.
    // Exit via Tauri's API to allow proper cleanup.
    app.exit(0);
}

/// Get the current app version (for version-specific localStorage keys)
#[tauri::command]
pub fn get_app_version() -> String {
    APP_VERSION.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A6: on Windows the update only checks and keeps the installer; it runs as Connect exits.
    #[test]
    fn the_windows_installer_is_kept_for_the_exit_only_if_it_is_a_program() {
        let dir = tempfile::tempdir().unwrap();
        let pending = Mutex::new(None);
        let page = dir.path().join("setup-page.exe");
        std::fs::write(&page, "<html>Not found</html>").unwrap();
        let empty = dir.path().join("setup-empty.exe");
        std::fs::write(&empty, "").unwrap();
        for bad in [&page, &empty, &dir.path().join("gone.exe")] {
            let err = keep_installer(bad, &pending).unwrap_err();
            assert_eq!(err.to_string(), NOT_AN_INSTALLER, "{}", bad.display());
        }
        assert_eq!(*pending.lock().unwrap(), None);
        let setup = dir.path().join("CodeMie-Connect-3.1.0-x64-setup.exe");
        std::fs::write(&setup, b"MZ\x90\x00").unwrap();
        keep_installer(&setup, &pending).unwrap();
        assert_eq!(*pending.lock().unwrap(), Some(setup));
    }

    /// B1: as an in-place update, passive, restarting Connect after.
    #[test]
    fn the_windows_installer_runs_as_an_update() {
        let cmd = installer_command(Path::new("setup.exe"));
        let args: Vec<_> = cmd.get_args().map(|a| a.to_string_lossy()).collect();
        assert_eq!(args, ["/UPDATE", "/P", "/R"]);
    }

    #[test]
    fn version_comparison_basic() {
        assert!(is_newer_version("2.0.1", "2.2.1"));
        assert!(is_newer_version("2.0.1", "2.1.0"));
        assert!(is_newer_version("1.9.9", "2.0.0"));
        assert!(!is_newer_version("2.2.1", "2.0.1"));
        assert!(!is_newer_version("2.2.1", "2.2.1"));
    }

    #[test]
    fn version_comparison_edge_cases() {
        assert!(is_newer_version("1.0.0", "1.0.1"));
        assert!(is_newer_version("1.0.0", "1.1.0"));
        assert!(is_newer_version("0.0.1", "1.0.0"));
        assert!(!is_newer_version("2.0.0", "2.0.0"));
    }

    #[test]
    fn error_serialises_to_string() {
        let e = InstallerError::Other("update failed".to_string());
        assert_eq!(e.to_string(), "update failed");
    }

    const MANIFEST: &str = r#"{
  "version": "2.1.1",
  "platforms": {
    "darwin-aarch64": { "url": "https://github.com/codemie-ai/codemie-connect/releases/download/v2.1.1/CodeMie-Connect-2.1.1-aarch64.dmg" },
    "windows-x86_64": { "url": "https://github.com/codemie-ai/codemie-connect/releases/download/v2.1.1/CodeMie-Connect-2.1.1-x64-setup.exe" }
  }
}"#;

    #[test]
    fn manifest_gives_the_version_and_this_platforms_installer() {
        let (v, url, _) = parse_manifest(MANIFEST, "darwin-aarch64").unwrap().unwrap();
        assert_eq!(v, "2.1.1");
        assert!(url.ends_with("/CodeMie-Connect-2.1.1-aarch64.dmg"));
        let (_, url, _) = parse_manifest(MANIFEST, "windows-x86_64").unwrap().unwrap();
        assert!(url.ends_with("/CodeMie-Connect-2.1.1-x64-setup.exe"));
    }

    #[test]
    fn parse_manifest_reads_optional_notes() {
        let with = |notes: &str| {
            MANIFEST.replacen(
                "\"version\"",
                &format!("\"notes\": {},\n  \"version\"", serde_json::json!(notes)),
                1,
            )
        };
        let notes = |text: &str| parse_manifest(text, "darwin-aarch64").unwrap().unwrap().2;
        assert_eq!(notes(MANIFEST), None);
        assert_eq!(
            notes(&with("\n## Faster settings\n- Check now checks.\n  ")).as_deref(),
            Some("## Faster settings\n- Check now checks.")
        );
        // Blank notes are no notes.
        assert_eq!(notes(&with(" \n\t")), None);
        // At most 8 000 characters, cut between characters.
        let long = notes(&with(&"é".repeat(9000))).unwrap();
        assert_eq!(long, "é".repeat(8000));
    }

    #[tokio::test]
    async fn manifest_fetch_times_out() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        // Takes the connection and never answers.
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((s, _)) = listener.accept().await {
                held.push(s);
            }
        });
        let limits = Limits {
            manifest: Duration::from_millis(300),
            ..Limits::default()
        };
        let started = std::time::Instant::now();
        let err = fetch_manifest(
            &manifest_client(&limits).unwrap(),
            &format!("http://{addr}/manifest.json"),
        )
        .await
        .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(5), "{err}");
        assert!(err.to_string().contains("timed out"), "{err}");
    }

    /// How the test release sends its installer.
    #[derive(Clone)]
    enum Installer {
        /// With its length, in 64 KB pieces.
        Sized(Vec<u8>),
        /// Without a length: the end of the connection ends it.
        Unsized(Vec<u8>),
        /// Says 1 MB comes, sends 10 bytes, then nothing.
        Stalls,
    }

    /// A release on a local port: `/manifest.json` names this server's installers (with notes),
    /// any other path is the installer. Counts the connections.
    async fn release(installer: Installer) -> (String, Arc<AtomicUsize>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let (counted, here) = (hits.clone(), base.clone());
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                counted.fetch_add(1, SeqCst);
                let (installer, base) = (installer.clone(), here.clone());
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    if buf[..n].starts_with(b"GET /manifest.json") {
                        let body = serde_json::json!({
                            "version": "3.1.0",
                            "notes": "Faster settings.",
                            "platforms": {
                                "darwin-aarch64": { "url": format!("{base}/CodeMie-Connect-3.1.0-aarch64.dmg") },
                                "windows-x86_64": { "url": format!("{base}/CodeMie-Connect-3.1.0-x64-setup.exe") },
                            },
                        })
                        .to_string();
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = s.write_all(head.as_bytes()).await;
                        let _ = s.write_all(body.as_bytes()).await;
                        return;
                    }
                    let (length, body, stalls) = match installer {
                        Installer::Sized(b) => (Some(b.len()), b, false),
                        Installer::Unsized(b) => (None, b, false),
                        Installer::Stalls => (Some(1 << 20), vec![0; 10], true),
                    };
                    let head = match length {
                        Some(n) => format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n"
                        ),
                        None => "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_string(),
                    };
                    let _ = s.write_all(head.as_bytes()).await;
                    for piece in body.chunks(64 * 1024) {
                        if s.write_all(piece).await.is_err() {
                            return;
                        }
                        let _ = s.flush().await;
                        tokio::time::sleep(Duration::from_millis(2)).await;
                    }
                    if stalls {
                        tokio::time::sleep(Duration::from_secs(60)).await;
                    }
                });
            }
        });
        (base, hits)
    }

    fn files_in(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect()
    }

    #[tokio::test]
    async fn download_streams_to_a_file_with_percent() {
        let body: Vec<u8> = (0..1_048_576u32).map(|i| (i % 251) as u8).collect();
        let (base, _) = release(Installer::Sized(body.clone())).await;
        let dir = tempfile::tempdir().unwrap();
        let limits = Limits::default();
        let url = format!("{base}/CodeMie-Connect-3.1.0-aarch64.dmg");
        let mut seen = Vec::new();
        let file = download(
            &download_client(&limits).unwrap(),
            &url,
            dir.path(),
            &limits,
            |p| seen.push(p),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), body);
        assert_eq!(file.parent(), Some(dir.path()));
        let name = file.file_name().unwrap().to_string_lossy().to_string();
        assert!(
            name.ends_with("-CodeMie-Connect-3.1.0-aarch64.dmg"),
            "{name}"
        );
        // Whole percents, each once and in order, ending at 100.
        assert!(seen.len() > 2, "{seen:?}");
        assert!(seen.windows(2).all(|w| w[0] < w[1]), "{seen:?}");
        assert_eq!(seen.last(), Some(&100));
        // Another download never writes over this one.
        let again = download(
            &download_client(&limits).unwrap(),
            &url,
            dir.path(),
            &limits,
            |_| {},
        )
        .await
        .unwrap();
        assert_ne!(again, file);
        assert_eq!(files_in(dir.path()).len(), 2);
    }

    #[tokio::test]
    async fn download_without_a_length_says_no_percent_until_it_ends() {
        let body = vec![7u8; 300 * 1024];
        let (base, _) = release(Installer::Unsized(body.clone())).await;
        let dir = tempfile::tempdir().unwrap();
        let limits = Limits::default();
        let mut seen = Vec::new();
        let file = download(
            &download_client(&limits).unwrap(),
            &format!("{base}/CodeMie-Connect-3.1.0-aarch64.dmg"),
            dir.path(),
            &limits,
            |p| seen.push(p),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), body);
        assert_eq!(seen, [100], "no made-up percent while it downloads");
    }

    #[tokio::test]
    async fn stalled_download_stops_and_leaves_no_file() {
        let (base, _) = release(Installer::Stalls).await;
        let dir = tempfile::tempdir().unwrap();
        let limits = Limits {
            chunk: Duration::from_millis(300),
            ..Limits::default()
        };
        let started = std::time::Instant::now();
        let err = download(
            &download_client(&limits).unwrap(),
            &format!("{base}/CodeMie-Connect-3.1.0-aarch64.dmg"),
            dir.path(),
            &limits,
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(5), "{err}");
        assert!(err.to_string().contains("stalled"), "{err}");
        assert!(
            files_in(dir.path()).is_empty(),
            "the partial file is removed"
        );
    }

    /// What `update_app` handed to the swap.
    type Swapped = Arc<Mutex<Vec<(PathBuf, Vec<u8>)>>>;

    /// A swap that records the installer it got, and answers `answer`.
    fn swap(answer: CmdResult<()>) -> (Swapped, impl FnOnce(PathBuf) -> CmdResult<()> + Send) {
        swap_doing(move || answer)
    }

    /// A swap that records the installer it got, then does `then` (what happens meanwhile) and
    /// answers what it answers.
    fn swap_doing(
        then: impl FnOnce() -> CmdResult<()> + Send,
    ) -> (Swapped, impl FnOnce(PathBuf) -> CmdResult<()> + Send) {
        let swapped = Swapped::default();
        let into = swapped.clone();
        (swapped, move |installer: PathBuf| {
            let bytes = std::fs::read(&installer).unwrap_or_default();
            into.lock().unwrap().push((installer, bytes));
            then()
        })
    }

    /// The holders' flags, each with its one writer in the app (the update's `UPDATE_HELD`, the
    /// window's `installer_busy`, the schedule's `cli_installing`, the CLI switch's
    /// `CLI_SWITCHING`), and `quitting_for_update`. Never the app's own: tests run side by side.
    #[derive(Default)]
    struct Flags {
        update: Arc<AtomicBool>,
        window: Arc<AtomicBool>,
        scheduled: Arc<AtomicBool>,
        switching: Arc<AtomicBool>,
        quitting: Arc<AtomicBool>,
    }

    impl Flags {
        fn gate(&self, installable: bool) -> Gate<'_> {
            Gate {
                update: &self.update,
                window: &self.window,
                scheduled: &self.scheduled,
                quitting: &self.quitting,
                installable,
                current: "3.0.0",
                latest: Some("3.1.0".into()),
            }
        }

        /// What the quit and close handlers decide now.
        fn may_exit(&self) -> bool {
            crate::workspace::exit_allowed(crate::workspace::Holds {
                window: self.window.load(SeqCst),
                switching: self.switching.load(SeqCst),
                update: self.update.load(SeqCst),
                quitting: self.quitting.load(SeqCst),
            })
        }
    }

    #[tokio::test]
    async fn install_refuses_when_not_installable() {
        let (base, hits) = release(Installer::Sized(vec![1; 1024])).await;
        let dir = tempfile::tempdir().unwrap();
        let flags = Flags::default();
        let (swapped, install) = swap(Ok(()));
        let err = update_app(
            flags.gate(false),
            &Limits::default(),
            &format!("{base}/manifest.json"),
            dir.path(),
            |_| {},
            install,
        )
        .await
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "This copy of Connect isn't signed, so it can't update itself. Download 3.1.0 from the releases page."
        );
        assert_eq!(hits.load(SeqCst), 0, "nothing was asked of the network");
        assert!(swapped.lock().unwrap().is_empty(), "nothing was swapped");
        assert!(files_in(dir.path()).is_empty());
        assert!(!flags.update.load(SeqCst));
        assert!(!flags.quitting.load(SeqCst));
    }

    #[tokio::test]
    async fn install_refuses_while_codemie_tools_install() {
        let (base, hits) = release(Installer::Sized(vec![1; 1024])).await;
        let dir = tempfile::tempdir().unwrap();
        // Setup or a CLI install in the window; the schedule's CLI install.
        for holder in ["window", "scheduled"] {
            let flags = Flags::default();
            let held = if holder == "window" {
                &flags.window
            } else {
                &flags.scheduled
            };
            held.store(true, SeqCst);
            let (swapped, install) = swap(Ok(()));
            let err = update_app(
                flags.gate(true),
                &Limits::default(),
                &format!("{base}/manifest.json"),
                dir.path(),
                |_| {},
                install,
            )
            .await
            .unwrap_err();
            assert_eq!(err.to_string(), BUSY, "{holder}");
            assert_eq!(hits.load(SeqCst), 0, "nothing was asked of the network");
            assert!(swapped.lock().unwrap().is_empty(), "nothing was swapped");
            assert!(files_in(dir.path()).is_empty());
            assert!(
                !flags.update.load(SeqCst),
                "{holder}: the update let its hold go"
            );
            assert!(
                held.load(SeqCst),
                "{holder}: the install that holds it keeps it"
            );
            // The window's install keeps Connect open; the schedule's npm install doesn't.
            assert_eq!(
                !flags.may_exit(),
                holder == "window",
                "{holder}: whether the install keeps Connect open"
            );
        }
    }

    #[tokio::test]
    async fn a_second_update_is_refused_while_one_runs() {
        let (base, hits) = release(Installer::Sized(vec![1; 1024])).await;
        let dir = tempfile::tempdir().unwrap();
        let flags = Flags::default();
        // The first press downloads.
        flags.update.store(true, SeqCst);
        let (swapped, install) = swap(Ok(()));
        let err = update_app(
            flags.gate(true),
            &Limits::default(),
            &format!("{base}/manifest.json"),
            dir.path(),
            |_| {},
            install,
        )
        .await
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "Connect is already installing this update."
        );
        assert_eq!(hits.load(SeqCst), 0, "nothing was asked of the network");
        assert!(swapped.lock().unwrap().is_empty(), "nothing was swapped");
        assert!(flags.update.load(SeqCst), "the first keeps its hold");
        assert!(!flags.may_exit(), "the first still keeps Connect open");
    }

    #[tokio::test]
    async fn install_refuses_a_release_no_newer_than_this_copy() {
        let (base, hits) = release(Installer::Sized(vec![1; 1024])).await;
        let dir = tempfile::tempdir().unwrap();
        // The release serves 3.1.0: the same build, then an older one than what runs.
        for (n, current) in ["3.1.0", "3.2.0"].into_iter().enumerate() {
            let flags = Flags::default();
            let (swapped, install) = swap(Ok(()));
            let err = update_app(
                Gate {
                    current,
                    ..flags.gate(true)
                },
                &Limits::default(),
                &format!("{base}/manifest.json"),
                dir.path(),
                |_| {},
                install,
            )
            .await
            .unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("CodeMie Connect {current} is already up to date.")
            );
            assert_eq!(hits.load(SeqCst), n + 1, "only the manifest was read");
            assert!(swapped.lock().unwrap().is_empty(), "nothing was swapped");
            assert!(files_in(dir.path()).is_empty(), "nothing was downloaded");
            assert!(!flags.update.load(SeqCst));
            assert!(!flags.quitting.load(SeqCst));
        }
    }

    #[test]
    fn exit_waits_for_codemie_and_for_an_update_until_its_app_is_in_place() {
        use crate::workspace::{exit_allowed, Holds};
        let free = Holds::default();
        assert!(exit_allowed(free));
        assert!(
            !exit_allowed(Holds {
                window: true,
                ..free
            }),
            "setup or a CLI install in the window keeps Connect open"
        );
        assert!(
            !exit_allowed(Holds {
                update: true,
                ..free
            }),
            "an update that downloads or swaps keeps Connect open"
        );
        let installed = Holds {
            update: true,
            quitting: true,
            ..free
        };
        assert!(exit_allowed(installed), "an installed update quits");
        // The update's own quit never ends the window's CodeMie operation.
        assert!(!exit_allowed(Holds {
            window: true,
            ..installed
        }));
    }

    /// On macOS a CLI switch never holds Connect open: the CLI stages in its own folder and
    /// switches with one atomic rename, and the next launch removes what a quit left.
    #[cfg(target_os = "macos")]
    #[test]
    fn on_macos_a_quit_during_a_cli_switch_goes_through() {
        use crate::workspace::{exit_allowed, switch_holds, Holds};
        assert!(!switch_holds(true), "a restart goes through too");
        let switching = Holds {
            switching: true,
            ..Holds::default()
        };
        assert!(exit_allowed(switching), "the person quits");
        assert!(
            exit_allowed(Holds {
                update: true,
                quitting: true,
                ..switching
            }),
            "an installed update restarts"
        );
        assert!(
            !exit_allowed(Holds {
                window: true,
                ..switching
            }),
            "the window's operation still holds it"
        );
    }

    /// Elsewhere the switch's two renames do, for the milliseconds they take: a quit between them
    /// would leave no CLI until the next launch. The npm install before them holds nothing.
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn elsewhere_a_cli_switch_keeps_connect_open() {
        use crate::workspace::{exit_allowed, switch_holds, Holds};
        assert!(switch_holds(true), "and refuses a restart");
        assert!(!switch_holds(false));
        let switching = Holds {
            switching: true,
            ..Holds::default()
        };
        assert!(!exit_allowed(switching));
        assert!(!exit_allowed(Holds {
            update: true,
            quitting: true,
            ..switching
        }));
    }

    #[tokio::test]
    async fn a_finished_update_lets_connect_quit_still_holding_its_flag() {
        let body = vec![9u8; 200 * 1024];
        let (base, _) = release(Installer::Sized(body.clone())).await;
        let dir = tempfile::tempdir().unwrap();
        let flags = Flags::default();
        let (swapped, install) = swap(Ok(()));
        let mut seen = Vec::new();
        update_app(
            flags.gate(true),
            &Limits::default(),
            &format!("{base}/manifest.json"),
            dir.path(),
            |p| seen.push(p),
            install,
        )
        .await
        .unwrap();
        let swapped = swapped.lock().unwrap().clone();
        assert_eq!(swapped.len(), 1);
        assert_eq!(swapped[0].1, body, "the swap got the whole installer");
        assert_eq!(seen.last(), Some(&100));
        assert!(
            flags.update.load(SeqCst),
            "no schedule install starts before Connect quits"
        );
        assert!(flags.quitting.load(SeqCst));
        assert!(
            !flags.window.load(SeqCst) && !flags.scheduled.load(SeqCst),
            "the update writes only its own flag"
        );
        assert!(flags.may_exit(), "Connect may quit to finish the update");

        // A swap that refuses lets it go, leaves no installer behind and doesn't quit.
        let flags = Flags::default();
        let (_, install) = swap(Err(InstallerError::Other(TEAM_MISMATCH.into())));
        let err = update_app(
            flags.gate(true),
            &Limits::default(),
            &format!("{base}/manifest.json"),
            dir.path(),
            |_| {},
            install,
        )
        .await
        .unwrap_err();
        assert_eq!(err.to_string(), TEAM_MISMATCH);
        assert!(!flags.update.load(SeqCst));
        assert!(!flags.quitting.load(SeqCst));
        assert_eq!(files_in(dir.path()).len(), 1, "only the first one's");
    }

    #[tokio::test]
    async fn a_window_operation_ending_mid_update_keeps_the_updates_hold() {
        let (base, _) = release(Installer::Sized(vec![3; 64 * 1024])).await;
        let dir = tempfile::tempdir().unwrap();
        let flags = Flags::default();
        // Mid-update, the window runs a CodeMie operation and ends it, as
        // `workspace_installer_busy(true)` then `(false)` do.
        let (window, update) = (flags.window.clone(), flags.update.clone());
        let during = Arc::new(Mutex::new(None));
        let saw = during.clone();
        let (_, install) = swap_doing(move || {
            window.store(true, SeqCst);
            window.store(false, SeqCst);
            *saw.lock().unwrap() = Some(update.load(SeqCst));
            Ok(())
        });
        update_app(
            flags.gate(true),
            &Limits::default(),
            &format!("{base}/manifest.json"),
            dir.path(),
            |_| {},
            install,
        )
        .await
        .unwrap();
        assert_eq!(
            *during.lock().unwrap(),
            Some(true),
            "the window's write left the update's hold"
        );
        assert!(flags.update.load(SeqCst));
    }

    #[tokio::test]
    async fn a_failed_update_leaves_the_windows_hold() {
        let (base, _) = release(Installer::Sized(vec![3; 64 * 1024])).await;
        let dir = tempfile::tempdir().unwrap();
        let flags = Flags::default();
        // A CodeMie install the window starts during the download; then the swap refuses.
        let window = flags.window.clone();
        let (_, install) = swap_doing(move || {
            window.store(true, SeqCst);
            Err(InstallerError::Other(TEAM_MISMATCH.into()))
        });
        let err = update_app(
            flags.gate(true),
            &Limits::default(),
            &format!("{base}/manifest.json"),
            dir.path(),
            |_| {},
            install,
        )
        .await
        .unwrap_err();
        assert_eq!(err.to_string(), TEAM_MISMATCH);
        assert!(!flags.update.load(SeqCst), "the update let its own go");
        assert!(
            flags.window.load(SeqCst),
            "the window's install still holds"
        );
        assert!(!flags.may_exit(), "quitting still asks first");
    }

    #[tokio::test]
    async fn the_updates_quit_waits_for_a_window_operation_to_end() {
        let (base, _) = release(Installer::Sized(vec![3; 64 * 1024])).await;
        let dir = tempfile::tempdir().unwrap();
        let flags = Flags::default();
        // A CodeMie install the window started during the download still runs at the swap.
        let window = flags.window.clone();
        let (_, install) = swap_doing(move || {
            window.store(true, SeqCst);
            Ok(())
        });
        update_app(
            flags.gate(true),
            &Limits::default(),
            &format!("{base}/manifest.json"),
            dir.path(),
            |_| {},
            install,
        )
        .await
        .unwrap();
        assert!(flags.quitting.load(SeqCst));
        assert!(
            !flags.may_exit(),
            "the update's quit would end the window's install"
        );

        let told = AtomicUsize::new(0);
        let window = flags.window.clone();
        let ends = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            window.store(false, SeqCst);
        });
        wait_until_free(
            &flags.window,
            &flags.scheduled,
            Duration::from_millis(10),
            || {
                told.fetch_add(1, SeqCst);
            },
        )
        .await;
        assert!(
            !flags.window.load(SeqCst),
            "it waited for the install to end"
        );
        assert_eq!(told.load(SeqCst), 1, "the row heard why, once");
        assert!(flags.may_exit(), "then Connect quits to restart");
        ends.await.unwrap();

        // Nothing running: it restarts at once, saying nothing.
        tokio::time::timeout(
            Duration::from_secs(1),
            wait_until_free(
                &flags.window,
                &flags.scheduled,
                Duration::from_secs(60),
                || panic!("nothing to wait for"),
            ),
        )
        .await
        .expect("no wait");
    }

    /// Waits until the restart has asked to quit `n` times.
    async fn asked(quits: &Mutex<Vec<bool>>, n: usize) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while quits.lock().unwrap().len() < n {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the quit was asked");
    }

    #[tokio::test]
    async fn an_operation_starting_as_the_wait_ends_delays_the_restart_but_never_stops_it() {
        let flags = Arc::new(Flags::default());
        // The new app is in place: only a CodeMie operation holds Connect open now.
        flags.update.store(true, SeqCst);
        flags.quitting.store(true, SeqCst);
        // Each quit asked, with what the exit gate answered.
        let quits = Arc::new(Mutex::new(Vec::<bool>::new()));
        let told = Arc::new(AtomicUsize::new(0));
        let restart = tokio::spawn({
            let (flags, quits, told) = (flags.clone(), quits.clone(), told.clone());
            async move {
                let gate = flags.clone();
                restart_when_free(
                    &flags.window,
                    &flags.scheduled,
                    Duration::from_millis(10),
                    Duration::from_millis(200),
                    move || {
                        told.fetch_add(1, SeqCst);
                    },
                    move || {
                        let mut quits = quits.lock().unwrap();
                        // The first quit races an install the window starts as it is asked.
                        if quits.is_empty() {
                            gate.window.store(true, SeqCst);
                        }
                        quits.push(gate.may_exit());
                    },
                )
                .await;
            }
        });

        // An install the window starts while the installer gets its moment: no quit is asked.
        tokio::time::sleep(Duration::from_millis(50)).await;
        flags.window.store(true, SeqCst);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert!(quits.lock().unwrap().is_empty(), "no quit while it runs");
        flags.window.store(false, SeqCst);

        // The quit asked once it ended is refused: another install started as it was asked.
        asked(&quits, 1).await;
        assert_eq!(*quits.lock().unwrap(), [false]);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(quits.lock().unwrap().len(), 1, "it waits again, not stuck");
        flags.window.store(false, SeqCst);

        // That one ends too: Connect quits to restart.
        asked(&quits, 2).await;
        assert_eq!(*quits.lock().unwrap(), [false, true]);
        assert_eq!(told.load(SeqCst), 1, "the row heard why, once");
        restart.abort();
    }

    #[test]
    fn the_installer_is_named_inside_its_folder() {
        for (url, want) in [
            (
                "https://example.test/v3.1.0/CodeMie-Connect-3.1.0-x64-setup.exe?sig=1#x",
                "CodeMie-Connect-3.1.0-x64-setup.exe",
            ),
            // Encoded and raw backslashes, `..`, spaces and quotes never reach the file name.
            (
                "https://example.test/dl/..%5C..%5Cevil.exe",
                "..5C..5Cevil.exe",
            ),
            ("https://example.test/dl\\..\\..\\evil.exe", "evil.exe"),
            (
                "https://example.test/dl/a%2F..%2Fb \"c\".dmg",
                "a2F..2Fb2022c22.dmg",
            ),
            ("https://example.test/dl/..", "installer"),
            ("https://example.test/", "installer"),
            ("https://example.test/%2E%2E", "installer"),
            ("not a url", "installer"),
        ] {
            let name = installer_name(url);
            assert_eq!(name, want, "{url}");
            assert!(!name.contains(['/', '\\']) && name != "..", "{url}");
        }
    }

    #[test]
    fn only_an_https_installer_is_downloaded() {
        let https = "https://github.com/codemie-ai/codemie-connect/releases/download/v3.1.0/x.dmg";
        assert!(allowed_download_url(https, false));
        for url in [
            "http://github.com/codemie-ai/codemie-connect/releases/download/v3.1.0/x.dmg",
            // Connect itself never takes http, even from this machine.
            "http://127.0.0.1:9/x.dmg",
            "http://localhost:9/x.dmg",
            "file:///tmp/x.dmg",
            "ftp://example.test/x.dmg",
            "x.dmg",
        ] {
            assert!(!allowed_download_url(url, false), "{url}");
        }
        // Tests serve their release over http on this machine, and nowhere else.
        assert!(allowed_download_url("http://127.0.0.1:9/x.dmg", true));
        assert!(!allowed_download_url("http://example.test/x.dmg", true));
    }

    #[tokio::test]
    async fn an_http_installer_is_refused_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let limits = Limits::default();
        let err = download(
            &download_client(&limits).unwrap(),
            "http://example.test/CodeMie-Connect-3.1.0-aarch64.dmg",
            dir.path(),
            &limits,
            |_| {},
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("isn't https"), "{err}");
        assert!(files_in(dir.path()).is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn parse_team_id_reads_the_identifier() {
        let signed = "Executable=/Applications/CodeMie Connect.app/Contents/MacOS/app\n\
            Identifier=com.epam.codemie.connect\n\
            Authority=Developer ID Application: Example Corp (ABCDE12345)\n\
            TeamIdentifier=ABCDE12345\n\
            Sealed Resources version=2 rules=13 files=40\n";
        assert_eq!(parse_team_id(signed).as_deref(), Some("ABCDE12345"));
        let adhoc = "Signature=adhoc\nTeamIdentifier=not set\nSealed Resources=none\n";
        assert_eq!(parse_team_id(adhoc), None);
        assert_eq!(parse_team_id("x: code object is not signed at all\n"), None);
        assert_eq!(parse_team_id("TeamIdentifier=\n"), None);
        assert_eq!(parse_team_id("TeamIdentifier=AB\"CD\n"), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_build_outside_a_signed_app_cannot_install() {
        // This test binary runs from target/, not from a signed .app.
        assert_eq!(running_team_id(), None);
        assert!(!installable(None));
        assert!(installable(Some("ABCDE12345")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn verify_same_team_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("New.app");
        std::fs::create_dir_all(app.join("Contents")).unwrap();
        std::fs::write(app.join("Contents/version"), "new").unwrap();
        for (app, team) in [
            (app.clone(), "ABCDE12345"),
            (dir.path().join("Missing.app"), "ABCDE12345"),
            (app.clone(), ""),
            (app, "AB\" or true"),
        ] {
            let err = verify_same_team(&app, team).unwrap_err();
            assert_eq!(err.to_string(), TEAM_MISMATCH, "{} {team}", app.display());
        }
    }

    #[test]
    fn manifest_without_this_platform_offers_no_update() {
        // Read, with nothing for this platform: no update here, not an unreadable manifest.
        assert!(matches!(
            parse_manifest(MANIFEST, "darwin-x86_64"),
            Ok(None)
        ));
    }

    /// The install refuses a release with no installer for this platform, before downloading.
    #[tokio::test]
    async fn the_install_refuses_a_release_with_no_installer_here() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).await;
            let body = r#"{"version":"9.0.0","platforms":{"linux-x86_64":{"url":"https://example.test/x"}}}"#;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            s.write_all(head.as_bytes()).await.unwrap();
            s.write_all(body.as_bytes()).await.unwrap();
        });
        let err = fetch_manifest(&Client::new(), &format!("http://{addr}/manifest.json"))
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .starts_with("No installer available for platform"),
            "{err}"
        );
    }

    #[test]
    fn manifest_with_a_bad_version_or_an_html_page_is_refused() {
        let bad = MANIFEST.replace("\"2.1.1\"", "\"latest\"");
        assert!(parse_manifest(&bad, "darwin-aarch64").is_err());
        assert!(parse_manifest("<!DOCTYPE html><html>404</html>", "darwin-aarch64").is_err());
    }

    #[test]
    fn manifest_is_read_from_the_latest_release_for_every_platform() {
        assert_eq!(
            DEFAULT_BASE_URL,
            "https://github.com/codemie-ai/codemie-connect/releases/latest/download"
        );
        assert_eq!(
            base_url_from(None),
            "https://github.com/codemie-ai/codemie-connect/releases/latest/download"
        );
        assert_eq!(
            base_url_from(Some("http://127.0.0.1:9/install".to_string())),
            "http://127.0.0.1:9/install"
        );
    }

    #[tokio::test]
    async fn manifest_is_fetched_over_http() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf).await;
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                MANIFEST.len()
            );
            s.write_all(head.as_bytes()).await.unwrap();
            s.write_all(MANIFEST.as_bytes()).await.unwrap();
        });
        let url = format!("http://{addr}/manifest.json");
        let (v, installer, _) = fetch_manifest(&Client::new(), &url).await.unwrap();
        assert_eq!(v, "2.1.1");
        assert!(installer.ends_with(&format!(
            "CodeMie-Connect-2.1.1-{}",
            if cfg!(windows) {
                "x64-setup.exe"
            } else {
                "aarch64.dmg"
            }
        )));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn this_mac_build_reads_the_arm64_entry() {
        assert_eq!(platform_key(), "darwin-aarch64");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn finds_the_app_bundle_the_binary_runs_from() {
        assert_eq!(
            app_bundle_of(Path::new(
                "/Applications/CodeMie Connect.app/Contents/MacOS/app"
            )),
            Some(Path::new("/Applications/CodeMie Connect.app").to_path_buf())
        );
        assert_eq!(
            app_bundle_of(Path::new("/repo/src-tauri/target/release/app")),
            None
        );
    }

    /// In a temp folder: `update.dmg` holding an unsigned `New.app`, and the installed
    /// `CodeMie Connect.app` it replaces. Never the real app.
    #[cfg(target_os = "macos")]
    fn dmg_and_installed_app(dir: &Path) -> (PathBuf, PathBuf) {
        let src = dir.join("src");
        std::fs::create_dir_all(src.join("New.app/Contents")).unwrap();
        std::fs::write(src.join("New.app/Contents/version"), "new").unwrap();
        image_and_installed_app(dir, &src)
    }

    /// `update.dmg` made from `src`, and the installed app, in `dir`.
    #[cfg(target_os = "macos")]
    fn image_and_installed_app(dir: &Path, src: &Path) -> (PathBuf, PathBuf) {
        let dmg = dir.join("update.dmg");
        let created = Command::new(HDIUTIL)
            .args([
                "create",
                "-quiet",
                "-fs",
                "HFS+",
                "-volname",
                "Update",
                "-srcfolder",
            ])
            .arg(src)
            .arg(&dmg)
            .status()
            .unwrap();
        assert!(created.success());

        let target = dir.join("CodeMie Connect.app");
        std::fs::create_dir_all(target.join("Contents")).unwrap();
        std::fs::write(target.join("Contents/version"), "old").unwrap();
        std::fs::write(target.join("Contents/stale"), "").unwrap();
        (dmg, target)
    }

    /// What is left in `dir`, sorted, and whether `dmg` is still mounted.
    #[cfg(target_os = "macos")]
    fn left_behind(dir: &Path, dmg: &Path) -> (Vec<std::ffi::OsString>, bool) {
        let mut left: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        let mounted = Command::new(HDIUTIL).arg("info").output().unwrap();
        let canonical = dmg.canonicalize().unwrap();
        let still = String::from_utf8_lossy(&mounted.stdout).contains(canonical.to_str().unwrap());
        (left, still)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn replaces_the_app_bundle_with_the_one_in_the_dmg() {
        let dir = tempfile::tempdir().unwrap();
        let (dmg, target) = dmg_and_installed_app(dir.path());
        let mut checked = None;

        swap_in_app_from_dmg(&dmg, &target, |staged| {
            let version = std::fs::read_to_string(staged.join("Contents/version")).unwrap();
            checked = Some((staged.to_path_buf(), version));
            Ok(())
        })
        .unwrap();

        // The check saw the copy that was then swapped in, not the image.
        let (staged, version) = checked.unwrap();
        assert_eq!(staged, dir.path().join("CodeMie Connect.app-update"));
        assert_eq!(version, "new");
        let version = std::fs::read_to_string(target.join("Contents/version")).unwrap();
        assert_eq!(version, "new");
        assert!(!target.join("Contents/stale").exists());
        let (left, mounted) = left_behind(dir.path(), &dmg);
        assert_eq!(left, ["CodeMie Connect.app", "src", "update.dmg"]);
        assert!(!mounted);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_signed_by_no_team_is_never_swapped_in() {
        let dir = tempfile::tempdir().unwrap();
        let (dmg, target) = dmg_and_installed_app(dir.path());

        let err = install_app_from_dmg(&dmg, &target, "ABCDE12345").unwrap_err();

        assert_eq!(err.to_string(), TEAM_MISMATCH);
        let version = std::fs::read_to_string(target.join("Contents/version")).unwrap();
        assert_eq!(version, "old", "the installed app is untouched");
        assert!(target.join("Contents/stale").exists());
        // The refused copy is gone too.
        let (left, mounted) = left_behind(dir.path(), &dmg);
        assert_eq!(left, ["CodeMie Connect.app", "src", "update.dmg"]);
        assert!(!mounted);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_linked_app_in_the_image_is_never_swapped_in() {
        let dir = tempfile::tempdir().unwrap();
        // The image's New.app only points at an app outside it.
        let elsewhere = dir.path().join("elsewhere/New.app");
        std::fs::create_dir_all(elsewhere.join("Contents")).unwrap();
        std::fs::write(elsewhere.join("Contents/version"), "elsewhere").unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::os::unix::fs::symlink(&elsewhere, src.join("New.app")).unwrap();
        let (dmg, target) = image_and_installed_app(dir.path(), &src);
        let mut checked = false;

        let err = swap_in_app_from_dmg(&dmg, &target, |_| {
            checked = true;
            Ok(())
        })
        .unwrap_err();

        assert!(err.to_string().contains("isn't a folder"), "{err}");
        assert!(!checked, "refused before anything was copied or checked");
        let version = std::fs::read_to_string(target.join("Contents/version")).unwrap();
        assert_eq!(version, "old", "the installed app is untouched");
        let (left, mounted) = left_behind(dir.path(), &dmg);
        assert_eq!(
            left,
            ["CodeMie Connect.app", "elsewhere", "src", "update.dmg"]
        );
        assert!(!mounted);
    }
}
