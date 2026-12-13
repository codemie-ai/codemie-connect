//! Windows (build 19041+): Teams holds the microphone when an active audio session on a capture
//! endpoint belongs to a process in Teams' tree (`ms-teams.exe` or `teams.exe` and everything they
//! started, their WebView2 children among them). The tree is kept [`TREE_FOR`] and the answers
//! [`ANSWER_FOR`], process-wide, so every caller shares one query. [`mic_apps`] asks the same of
//! every process but Connect's own.
use super::CallDetector;
use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::{
    eCapture, AudioSessionStateActive, EDataFlow, IAudioSessionControl2, IAudioSessionManager2,
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};

/// Teams' executables (new Teams, classic Teams), lowercase.
const TEAMS: [&str; 2] = ["ms-teams.exe", "teams.exe"];
/// How long Teams' process tree is kept.
const TREE_FOR: Duration = Duration::from_secs(2);
/// How long an answer is kept for the next caller.
const ANSWER_FOR: Duration = Duration::from_millis(750);
/// How long the endpoint Teams uses is kept (asked by each track's health check, 4 times a
/// second).
const ENDPOINT_FOR: Duration = Duration::from_millis(1_500);

/// Every process: its id, its parent's id and its executable, lowercase.
fn processes() -> Vec<(u32, u32, String)> {
    let mut all: Vec<(u32, u32, String)> = Vec::new();
    // SAFETY: a process snapshot walked with a correctly sized entry, then closed.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return all;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut entry).is_ok();
        while more {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
            all.push((entry.th32ProcessID, entry.th32ParentProcessID, exe));
            more = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    all
}

/// Teams' processes and every process they started, by id.
fn teams_tree() -> HashSet<u32> {
    let all = processes();
    let mut tree: HashSet<u32> = all
        .iter()
        .filter(|(_, _, exe)| TEAMS.contains(&exe.as_str()))
        .map(|(pid, _, _)| *pid)
        .collect();
    loop {
        let before = tree.len();
        for (pid, parent, _) in &all {
            if tree.contains(parent) {
                tree.insert(*pid);
            }
        }
        if tree.len() == before {
            return tree;
        }
    }
}

/// This thread in COM's multithreaded apartment: joined once, left when the thread ends.
struct Com(bool);

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances this thread's successful CoInitializeEx.
            unsafe { CoUninitialize() };
        }
    }
}

thread_local! {
    // SAFETY: joins this thread to the multithreaded apartment.
    static COM: Com = Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok());
}

/// Joins this thread to COM's multithreaded apartment, once (left when the thread ends).
pub fn com() {
    COM.with(|_| ());
}

/// Every audio session on the active endpoints of `flow`: its endpoint's id, its process's id,
/// and whether it is active. An endpoint or session that can't be read (one unplugged as it's
/// asked, say) is skipped, so the others still answer.
fn all_sessions(flow: EDataFlow) -> windows::core::Result<Vec<(String, u32, bool)>> {
    com();
    let mut found = Vec::new();
    // SAFETY: COM calls on this thread's apartment, joined above.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoints = devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        for i in 0..endpoints.GetCount()? {
            if let Ok(endpoint) = endpoints.Item(i) {
                let _ = endpoint_sessions(&endpoint, &mut found);
            }
        }
    }
    Ok(found)
}

/// [`all_sessions`] of one endpoint, added to `found`; called on a thread in COM's apartment.
fn endpoint_sessions(
    endpoint: &IMMDevice,
    found: &mut Vec<(String, u32, bool)>,
) -> windows::core::Result<()> {
    // SAFETY: COM calls on the caller's apartment; the id string COM allocates is copied, then
    // freed.
    unsafe {
        let raw = endpoint.GetId()?;
        let id = raw.to_string();
        CoTaskMemFree(Some(raw.0 as *const _));
        let Ok(id) = id else {
            return Ok(());
        };
        let manager: IAudioSessionManager2 = endpoint.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        for j in 0..list.GetCount()? {
            let Ok(session) = list.GetSession(j) else {
                continue;
            };
            let Ok(control) = session.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let (Ok(pid), Ok(state)) = (control.GetProcessId(), session.GetState()) else {
                continue;
            };
            found.push((id.clone(), pid, state == AudioSessionStateActive));
        }
    }
    Ok(())
}

/// The endpoints of `flow` with an audio session of a process in `tree`, by endpoint id, and
/// whether that session is active.
fn sessions(flow: EDataFlow, tree: &HashSet<u32>) -> windows::core::Result<Vec<(String, bool)>> {
    Ok(all_sessions(flow)?
        .into_iter()
        .filter(|(_, pid, _)| tree.contains(pid))
        .map(|(id, _, active)| (id, active))
        .collect())
}

/// Whether an active capture session belongs to a process in `tree`.
fn capturing(tree: &HashSet<u32>) -> windows::core::Result<bool> {
    Ok(sessions(eCapture, tree)?.iter().any(|(_, active)| *active))
}

/// The endpoint of `flow` Teams uses (`eCapture`: its mic, `eRender`: where it plays), by id: one
/// with an active session of Teams', else any with a session of Teams'.
pub fn teams_endpoint(flow: EDataFlow) -> Option<String> {
    let now = Instant::now();
    let tree = {
        let mut guard = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        let s = guard.get_or_insert_with(Shared::default);
        if let Some((_, _, id)) = s
            .endpoints
            .iter()
            .find(|(f, at, _)| *f == flow.0 && now.duration_since(*at) < ENDPOINT_FOR)
        {
            return id.clone();
        }
        if s.listed.is_none_or(|at| now.duration_since(at) >= TREE_FOR) {
            s.tree = teams_tree();
            s.listed = Some(now);
        }
        s.tree.clone()
    };
    let found = if tree.is_empty() {
        Vec::new()
    } else {
        sessions(flow, &tree).unwrap_or_default()
    };
    let id = found
        .iter()
        .find(|(_, active)| *active)
        .or(found.first())
        .map(|(id, _)| id.clone());
    let mut guard = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    let s = guard.get_or_insert_with(Shared::default);
    s.endpoints.retain(|(f, _, _)| *f != flow.0);
    s.endpoints.push((flow.0, now, id.clone()));
    id
}

#[derive(Default)]
struct Shared {
    /// The endpoint Teams uses per data flow, and when it was found.
    endpoints: Vec<(i32, Instant, Option<String>)>,
    tree: HashSet<u32>,
    listed: Option<Instant>,
    answer: Option<(Instant, bool)>,
    /// [`mic_apps`]'s answer.
    apps: Option<(Instant, Vec<Option<String>>)>,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

/// Whether a process of Teams' captures audio now (kept [`ANSWER_FOR`] for every caller).
pub fn teams_mic() -> bool {
    let mut guard = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    let s = guard.get_or_insert_with(Shared::default);
    let now = Instant::now();
    if let Some((at, held)) = s.answer {
        if now.duration_since(at) < ANSWER_FOR {
            return held;
        }
    }
    if s.listed.is_none_or(|at| now.duration_since(at) >= TREE_FOR) {
        s.tree = teams_tree();
        s.listed = Some(now);
    }
    let held = !s.tree.is_empty() && capturing(&s.tree).unwrap_or(false);
    s.answer = Some((now, held));
    held
}

/// The executables of the processes other than Connect with an active capture session.
fn mic_holders() -> windows::core::Result<Vec<String>> {
    let own = std::process::id();
    let pids: HashSet<u32> = all_sessions(eCapture)?
        .into_iter()
        .filter(|&(_, pid, active)| active && pid != own)
        .map(|(_, pid, _)| pid)
        .collect();
    if pids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(processes()
        .into_iter()
        .filter(|(pid, _, _)| pids.contains(pid))
        .map(|(_, _, exe)| exe)
        .collect())
}

/// The apps other than Connect capturing audio now, by executable ([`super::mic_apps`]; kept
/// [`ANSWER_FOR`] for every caller).
pub fn mic_apps() -> Vec<Option<String>> {
    let mut guard = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    let s = guard.get_or_insert_with(Shared::default);
    let now = Instant::now();
    if let Some((at, apps)) = &s.apps {
        if now.duration_since(*at) < ANSWER_FOR {
            return apps.clone();
        }
    }
    let apps = super::apps(mic_holders().unwrap_or_default());
    s.apps = Some((now, apps.clone()));
    apps
}

/// The detector the watcher uses: the shared query above.
pub struct WinDetector;

impl CallDetector for WinDetector {
    fn teams_mic(&mut self) -> bool {
        teams_mic()
    }
}
