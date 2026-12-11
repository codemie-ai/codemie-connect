//! Windows (build 19041+): Teams holds the microphone when an active audio session on a capture
//! endpoint belongs to a process in Teams' tree (`ms-teams.exe` or `teams.exe` and everything they
//! started, their WebView2 children among them). The tree is kept [`TREE_FOR`] and the answer
//! [`ANSWER_FOR`], process-wide, so every caller shares one query.
use super::CallDetector;
use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::{
    eCapture, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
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

/// Teams' processes and every process they started, by id.
fn teams_tree() -> HashSet<u32> {
    let mut all: Vec<(u32, u32, String)> = Vec::new();
    // SAFETY: a process snapshot walked with a correctly sized entry, then closed.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return HashSet::new();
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

/// Whether an active capture session belongs to a process in `tree`.
fn capturing(tree: &HashSet<u32>) -> windows::core::Result<bool> {
    COM.with(|_| ());
    // SAFETY: COM calls on this thread's apartment, joined above.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let endpoints = devices.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        for i in 0..endpoints.GetCount()? {
            let manager: IAudioSessionManager2 = endpoints.Item(i)?.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            for j in 0..sessions.GetCount()? {
                let session = sessions.GetSession(j)?;
                if session.GetState()? != AudioSessionStateActive {
                    continue;
                }
                let Ok(session) = session.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                if session.GetProcessId().is_ok_and(|pid| tree.contains(&pid)) {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
}

struct Shared {
    tree: HashSet<u32>,
    listed: Option<Instant>,
    answer: Option<(Instant, bool)>,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

/// Whether a process of Teams' captures audio now (kept [`ANSWER_FOR`] for every caller).
pub fn teams_mic() -> bool {
    let mut guard = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    let s = guard.get_or_insert_with(|| Shared {
        tree: HashSet::new(),
        listed: None,
        answer: None,
    });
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

/// The detector the watcher uses: the shared query above.
pub struct WinDetector;

impl CallDetector for WinDetector {
    fn teams_mic(&mut self) -> bool {
        teams_mic()
    }
}
