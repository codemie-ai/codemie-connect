use reqwest::Client;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::error::{CmdResult, InstallerError};

/// Connect's own update refuses with these (spec §6.6), before it downloads anything.
const BUSY: &str = "Connect is installing CodeMie tools. Update when that finishes.";
/// … and with this when the new app isn't signed by the running app's team.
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

/// Launches the installer and lets the NSIS installer handle the rest (including uninstall).
#[cfg(target_os = "windows")]
fn launch_installer(installer_path: &Path, _team: Option<&str>) -> CmdResult<()> {
    eprintln!(
        "[app-updater] Launching installer: {}",
        installer_path.display()
    );

    Command::new(installer_path)
        .spawn()
        .map_err(|e| InstallerError::Other(format!("Failed to spawn installer: {e}")))?;

    Ok(())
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
/// 8 000 characters, `None` when blank). A manifest with a bad version or no entry for this
/// platform offers no update.
fn parse_manifest(text: &str, platform: &str) -> CmdResult<(String, String, Option<String>)> {
    let manifest: Manifest = serde_json::from_str(text)
        .map_err(|e| InstallerError::Other(format!("Failed to parse manifest: {e}")))?;
    if !is_valid_version(&manifest.version) {
        return Err(InstallerError::Other(format!(
            "Invalid version in manifest: {}",
            manifest.version
        )));
    }
    let entry = manifest.platforms.get(platform).ok_or_else(|| {
        InstallerError::Other(format!("No installer available for platform '{platform}'"))
    })?;
    let notes = manifest
        .notes
        .map(|n| n.trim().chars().take(NOTES_LIMIT).collect::<String>())
        .filter(|n| !n.is_empty());
    Ok((manifest.version, entry.url.clone(), notes))
}

pub(crate) async fn fetch_manifest(
    client: &Client,
    url: &str,
) -> CmdResult<(String, String, Option<String>)> {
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
    parse_manifest(&text, platform_key())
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
fn download_client(limits: &Limits) -> CmdResult<Client> {
    Client::builder()
        .connect_timeout(limits.connect)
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
    /// `Core.installer_busy`: setup or a CLI install runs. The update holds it from the download
    /// until Connect quits, so neither starts under it and quitting asks first.
    pub busy: &'a AtomicBool,
    /// `Core.quitting_for_update`: set once the new app is in place, so Connect may quit while
    /// the update still holds `busy` (`crate::workspace::exit_allowed`).
    pub quitting: &'a AtomicBool,
    /// `installable` for this copy.
    pub installable: bool,
    /// The newest release the last check found, which the refusal names.
    pub latest: Option<String>,
}

/// Holds `installer_busy` for the update; lets it go when dropped unless `kept`.
struct Hold<'a>(Option<&'a AtomicBool>);

impl<'a> Hold<'a> {
    /// Takes it in one step, so no install starts between the look and the take.
    fn take(busy: &'a AtomicBool) -> Option<Self> {
        busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self(Some(busy)))
    }

    /// Connect quits holding it.
    fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for Hold<'_> {
    fn drop(&mut self) {
        if let Some(busy) = self.0 {
            busy.store(false, Ordering::SeqCst);
        }
    }
}

/// Connect's own update up to the swap. Refuses first, asking nothing of the network, when this
/// copy isn't installable or CodeMie tools are installing; then reads the manifest, downloads
/// this platform's installer into `dir` and hands it to `install` (off the async runtime). A
/// failure lets `busy` go and removes the installer; success keeps it and sets `quitting`, so
/// Connect can quit to finish the update.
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
    let hold = Hold::take(gate.busy).ok_or_else(|| InstallerError::Other(BUSY.into()))?;
    let (version, url, _) = fetch_manifest(&manifest_client(limits)?, manifest_url).await?;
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
    // No workspace opened: nothing CodeMie runs, nothing to hold, and nothing stops the quit.
    let (free, quits) = (AtomicBool::new(false), AtomicBool::new(false));
    let busy = core.as_ref().map_or(&free, |core| &core.installer_busy);
    let quitting = core
        .as_ref()
        .map_or(&quits, |core| &core.quitting_for_update);
    let team = updates.team();
    let gate = Gate {
        busy,
        quitting,
        installable: updates.installable(),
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

    // Give the installer a moment to start
    tokio::time::sleep(Duration::from_millis(500)).await;

    // Exit the app to release file locks and allow installer to proceed
    eprintln!("[app-updater] Exiting app to release file locks. Installer will proceed...");
    app.exit(0);

    Ok(())
}

/// Called after `download_and_install` succeeded, which set `quitting_for_update`, so the quit
/// handler lets this exit through while the update still holds `installer_busy`.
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
        let (v, url, _) = parse_manifest(MANIFEST, "darwin-aarch64").unwrap();
        assert_eq!(v, "2.1.1");
        assert!(url.ends_with("/CodeMie-Connect-2.1.1-aarch64.dmg"));
        let (_, url, _) = parse_manifest(MANIFEST, "windows-x86_64").unwrap();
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
        assert_eq!(parse_manifest(MANIFEST, "darwin-aarch64").unwrap().2, None);
        let (v, _, notes) = parse_manifest(
            &with("\n## Faster settings\n- Check now checks.\n  "),
            "darwin-aarch64",
        )
        .unwrap();
        assert_eq!(v, "2.1.1");
        assert_eq!(
            notes.as_deref(),
            Some("## Faster settings\n- Check now checks.")
        );
        // Blank notes are no notes.
        assert_eq!(
            parse_manifest(&with(" \n\t"), "darwin-aarch64").unwrap().2,
            None
        );
        // At most 8 000 characters, cut between characters.
        let long = parse_manifest(&with(&"é".repeat(9000)), "darwin-aarch64")
            .unwrap()
            .2
            .unwrap();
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
        let swapped = Swapped::default();
        let into = swapped.clone();
        (swapped, move |installer: PathBuf| {
            let bytes = std::fs::read(&installer).unwrap_or_default();
            into.lock().unwrap().push((installer, bytes));
            answer
        })
    }

    fn gate<'a>(busy: &'a AtomicBool, quitting: &'a AtomicBool, installable: bool) -> Gate<'a> {
        Gate {
            busy,
            quitting,
            installable,
            latest: Some("3.1.0".into()),
        }
    }

    #[tokio::test]
    async fn install_refuses_when_not_installable() {
        let (base, hits) = release(Installer::Sized(vec![1; 1024])).await;
        let dir = tempfile::tempdir().unwrap();
        let (busy, quitting) = (AtomicBool::new(false), AtomicBool::new(false));
        let (swapped, install) = swap(Ok(()));
        let err = update_app(
            gate(&busy, &quitting, false),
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
        assert!(!busy.load(SeqCst));
        assert!(!quitting.load(SeqCst));
    }

    #[tokio::test]
    async fn install_refuses_while_busy() {
        let (base, hits) = release(Installer::Sized(vec![1; 1024])).await;
        let dir = tempfile::tempdir().unwrap();
        // Setup or a CLI install holds it.
        let (busy, quitting) = (AtomicBool::new(true), AtomicBool::new(false));
        let (swapped, install) = swap(Ok(()));
        let err = update_app(
            gate(&busy, &quitting, true),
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
            "Connect is installing CodeMie tools. Update when that finishes."
        );
        assert_eq!(hits.load(SeqCst), 0, "nothing was asked of the network");
        assert!(swapped.lock().unwrap().is_empty(), "nothing was swapped");
        assert!(files_in(dir.path()).is_empty());
        assert!(busy.load(SeqCst), "the install that holds it keeps it");
        assert!(
            !crate::workspace::exit_allowed(busy.load(SeqCst), quitting.load(SeqCst)),
            "the install still keeps Connect open"
        );
    }

    #[test]
    fn exit_waits_for_an_install_but_not_for_an_installed_update() {
        use crate::workspace::exit_allowed;
        assert!(exit_allowed(false, false));
        assert!(
            !exit_allowed(true, false),
            "setup or a CLI install keeps Connect open"
        );
        assert!(
            exit_allowed(true, true),
            "an installed update quits holding installer_busy"
        );
        assert!(exit_allowed(false, true));
    }

    #[tokio::test]
    async fn a_finished_update_lets_connect_quit_still_holding_busy() {
        let body = vec![9u8; 200 * 1024];
        let (base, _) = release(Installer::Sized(body.clone())).await;
        let dir = tempfile::tempdir().unwrap();
        let (busy, quitting) = (AtomicBool::new(false), AtomicBool::new(false));
        let (swapped, install) = swap(Ok(()));
        let mut seen = Vec::new();
        update_app(
            gate(&busy, &quitting, true),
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
        assert!(busy.load(SeqCst), "no install starts before Connect quits");
        assert!(quitting.load(SeqCst));
        assert!(
            crate::workspace::exit_allowed(busy.load(SeqCst), quitting.load(SeqCst)),
            "Connect may quit to finish the update"
        );

        // A swap that refuses lets it go, leaves no installer behind and doesn't quit.
        let (busy, quitting) = (AtomicBool::new(false), AtomicBool::new(false));
        let (_, install) = swap(Err(InstallerError::Other(TEAM_MISMATCH.into())));
        let err = update_app(
            gate(&busy, &quitting, true),
            &Limits::default(),
            &format!("{base}/manifest.json"),
            dir.path(),
            |_| {},
            install,
        )
        .await
        .unwrap_err();
        assert_eq!(err.to_string(), TEAM_MISMATCH);
        assert!(!busy.load(SeqCst));
        assert!(!quitting.load(SeqCst));
        assert_eq!(files_in(dir.path()).len(), 1, "only the first one's");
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
        assert!(parse_manifest(MANIFEST, "darwin-x86_64").is_err());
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
