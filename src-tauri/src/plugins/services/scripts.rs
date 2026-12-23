//! Running a plugin's declared package scripts (`ctx.scripts.run`, Echo plugin API § Scripts).
use super::{at, bad, io_failed, lock, permission, text, Granted, Services};
use crate::plugins::host::{ErrorCode, HostError};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio_util::sync::CancellationToken;

const MAX_ARGS: usize = 100;
const MAX_ARG_BYTES: usize = 32 * 1024;
const MAX_OUTPUT_BYTES: usize = 1024 * 1024;
const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(2);
const DRAIN_AFTER_KILL: Duration = Duration::from_millis(200);

type ScriptKey = (String, String, String);

pub(crate) struct ActiveRun {
    pub(crate) pid: Option<u32>,
    #[cfg(windows)]
    pub(crate) job: Option<Arc<WinJob>>,
    pub(crate) cancel: CancellationToken,
}

impl ActiveRun {
    fn terminate(&self) {
        self.cancel.cancel();
        #[cfg(windows)]
        if let Some(job) = &self.job {
            job.terminate();
        }
        if let Some(pid) = self.pid {
            kill_pid_sync(pid);
        }
    }
}

/// Tracks in-flight script processes by `(plugin, skill, script)` and serializes non-`readonly`
/// scripts across plugins so interactive sign-in scripts take turns cleanly.
#[derive(Default)]
pub struct ScriptRuns {
    pub(crate) active: Mutex<HashMap<ScriptKey, ActiveRun>>,
    paused: Mutex<HashSet<(String, u64)>>,
    next_pause_token: std::sync::atomic::AtomicU64,
    plugin_counts: Mutex<HashMap<String, usize>>,
    pub(crate) exclusive: tokio::sync::Mutex<()>,
    in_flight: std::sync::atomic::AtomicUsize,
}

impl ScriptRuns {
    pub fn in_flight(&self) -> usize {
        self.in_flight.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn plugin_in_flight(&self, id: &str) -> usize {
        lock(&self.plugin_counts).get(id).copied().unwrap_or(0)
    }

    pub fn is_paused(&self, id: &str) -> bool {
        lock(&self.paused).iter().any(|(pid, _)| pid == id)
    }

    /// Closes script admission for `id` under a unique operation token, kills its running/queued
    /// scripts, and waits briefly for admitted tasks to unwind before package files change.
    pub fn pause_and_drain(&self, id: &str) -> u64 {
        let token = self
            .next_pause_token
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let entries: Vec<ActiveRun> = {
            let mut active = lock(&self.active);
            lock(&self.paused).insert((id.to_string(), token));
            let keys: Vec<ScriptKey> = active
                .keys()
                .filter(|(plugin, _, _)| plugin == id)
                .cloned()
                .collect();
            keys.into_iter().filter_map(|k| active.remove(&k)).collect()
        };
        for entry in entries {
            entry.terminate();
        }
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while self.plugin_in_flight(id) > 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        token
    }

    pub fn resume_plugin(&self, id: &str, token: u64) {
        lock(&self.paused).remove(&(id.to_string(), token));
    }

    pub fn kill_plugin(&self, id: &str) {
        let entries: Vec<ActiveRun> = {
            let mut active = lock(&self.active);
            let keys: Vec<ScriptKey> = active
                .keys()
                .filter(|(plugin, _, _)| plugin == id)
                .cloned()
                .collect();
            keys.into_iter().filter_map(|k| active.remove(&k)).collect()
        };
        for entry in entries {
            entry.terminate();
        }
    }

    pub fn kill_all(&self) {
        let entries: Vec<ActiveRun> = lock(&self.active).drain().map(|(_, e)| e).collect();
        for entry in entries {
            entry.terminate();
        }
    }
}

struct RunClaim<'a> {
    runs: &'a ScriptRuns,
    key: ScriptKey,
    finished: bool,
}

impl Drop for RunClaim<'_> {
    fn drop(&mut self) {
        if let Some(entry) = lock(&self.runs.active).remove(&self.key) {
            if !self.finished {
                entry.terminate();
            }
        }
        {
            let mut counts = lock(&self.runs.plugin_counts);
            if let Some(n) = counts.get_mut(&self.key.0) {
                *n = n.saturating_sub(1);
                if *n == 0 {
                    counts.remove(&self.key.0);
                }
            }
        }
        self.runs
            .in_flight
            .fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Environment for a script run: `base` minus every `CLAUDE*` and `ANTHROPIC*` variable, with
/// `PATH`, `ECHO_PLUGIN_SCRIPT=1`, `ECHO_PLUGIN_CACHE=<cache>` and, when a check plugin passed
/// the Connect-only `checkValue` option, `CONNECT_CHECK_VALUE=<value>` (never put on argv; it is
/// how a `.ps1` check script reads the value, spec Design 1 and 5).
pub fn script_env(
    base: impl Iterator<Item = (OsString, OsString)>,
    cache: &Path,
    path: &OsStr,
    check_value: Option<&str>,
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = base
        .filter(|(k, _)| {
            let name = k.to_string_lossy();
            let upper = name.to_ascii_uppercase();
            !upper.starts_with("CLAUDE")
                && !upper.starts_with("ANTHROPIC")
                && upper != "PATH"
                && upper != "ECHO_PLUGIN_SCRIPT"
                && upper != "ECHO_PLUGIN_CACHE"
                && upper != "CONNECT_CHECK_VALUE"
                && !(cfg!(windows) && upper == "PYTHONUTF8")
        })
        .collect();
    env.push((OsString::from("PATH"), path.to_os_string()));
    env.push((OsString::from("ECHO_PLUGIN_SCRIPT"), OsString::from("1")));
    // Python writes the console's code page to a pipe there; Connect reads UTF-8.
    if cfg!(windows) {
        env.push((OsString::from("PYTHONUTF8"), OsString::from("1")));
    }
    env.push((
        OsString::from("ECHO_PLUGIN_CACHE"),
        cache.as_os_str().to_os_string(),
    ));
    if let Some(value) = check_value {
        env.push((OsString::from("CONNECT_CHECK_VALUE"), OsString::from(value)));
    }
    env
}

/// Builds the `PATH` for a script run:
/// 1. Connect's `codemie` folder,
/// 2. Connect's Node folder,
/// 3. npm's global bin folder,
/// 4. the process `PATH`,
/// 5. `/opt/homebrew/bin`, `/usr/local/bin`, `~/.local/bin`,
/// 6. nvm's newest `bin`.
pub fn script_path_var(
    codemie_dir: Option<&Path>,
    node_dir: Option<&Path>,
    npm_bin: Option<&Path>,
    process_path: &OsStr,
    home: &Path,
) -> OsString {
    let mut ordered: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut push = |p: PathBuf| {
        if !p.as_os_str().is_empty() && seen.insert(p.clone()) {
            ordered.push(p);
        }
    };
    for dir in [codemie_dir, node_dir, npm_bin].into_iter().flatten() {
        push(dir.to_path_buf());
    }
    for dir in std::env::split_paths(process_path) {
        push(dir);
    }
    #[cfg(not(windows))]
    {
        push(PathBuf::from("/opt/homebrew/bin"));
        push(PathBuf::from("/usr/local/bin"));
    }
    if !home.as_os_str().is_empty() {
        push(home.join(".local/bin"));
        if let Some(newest_nvm) = crate::ai::discover::nvm_bins(home).into_iter().next() {
            push(newest_nvm);
        }
    }
    std::env::join_paths(ordered).unwrap_or_default()
}

/// Parses `#!` on the first line of a script: `#!/usr/bin/env <name> [args]` or
/// `#!<absolute path> [args]`.
pub fn interpreter(first_line: &str) -> Option<(String, Vec<String>)> {
    let line = first_line.trim_end_matches(['\r', '\n']);
    let rest = line.strip_prefix("#!")?.trim();
    let mut words = rest.split_whitespace();
    let first = words.next()?;
    if first == "/usr/bin/env" || first == "/bin/env" {
        let mut prog = words.next()?;
        if prog == "-S" {
            prog = words.next()?;
        }
        if prog.is_empty()
            || prog.starts_with('-')
            || prog.contains('/')
            || prog.contains('\\')
            || prog.contains('=')
        {
            return None;
        }
        let args = words.map(str::to_string).collect();
        return Some((prog.to_string(), args));
    }
    if first.starts_with('/') {
        let args = words.map(str::to_string).collect();
        return Some((first.to_string(), args));
    }
    None
}

fn read_first_line(path: &Path) -> Result<String, HostError> {
    let file = std::fs::File::open(path).map_err(|e| io_failed("read the script", &e))?;
    let mut reader = BufReader::new(file.take(1024));
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|e| io_failed("read the script", &e))?;
    Ok(line)
}

fn resolve_on_path(name: &str, path_var: &OsStr) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() || name.contains('/') || (cfg!(windows) && name.contains('\\')) {
        return (p.is_absolute() && is_runnable_file(p)).then(|| p.to_path_buf());
    }
    let candidates: Vec<String> = if cfg!(windows) {
        vec![
            format!("{name}.exe"),
            format!("{name}.cmd"),
            name.to_string(),
        ]
    } else {
        vec![name.to_string()]
    };
    for dir in std::env::split_paths(path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for cand in &candidates {
            let full = dir.join(cand);
            if is_runnable_file(&full) {
                return Some(full);
            }
        }
    }
    None
}

/// The program a `#!` line names, and arguments that go before the line's own.
#[cfg(not(windows))]
fn find_interpreter(name: &str, path_var: &OsStr) -> Option<(PathBuf, Vec<String>)> {
    resolve_on_path(name, path_var).map(|p| (p, Vec::new()))
}

/// The program a `#!` line names, and arguments that go before the line's own. Windows has no
/// `/bin` or `/usr/bin`, so only the name counts: `sh` and `bash` are Git's, and Python is
/// whatever its installer put on the `PATH` (`python`, or the `py` launcher).
#[cfg(windows)]
fn find_interpreter(name: &str, path_var: &OsStr) -> Option<(PathBuf, Vec<String>)> {
    let name = name.rsplit('/').next().unwrap_or(name);
    let on_path = |n: &str| resolve_on_path(n, path_var);
    // What Windows itself puts on the PATH: WSL's bash, which can't read a Windows path, and the
    // Store's stand-ins for a Python that may not be installed.
    let from_windows = |p: &PathBuf| {
        let dir = p.parent().and_then(Path::file_name).unwrap_or_default();
        dir.eq_ignore_ascii_case("System32") || dir.eq_ignore_ascii_case("WindowsApps")
    };
    match name {
        "sh" | "bash" => {
            // `<Git>\cmd\git.exe`, `<Git>\bin\git.exe` or `<Git>\mingw64\bin\git.exe`.
            let git = on_path("git").and_then(|git| {
                git.ancestors()
                    .skip(2)
                    .take(2)
                    .map(|root| root.join("bin").join(format!("{name}.exe")))
                    .find(|p| is_runnable_file(p))
            });
            git.or_else(|| on_path(name).filter(|p| !from_windows(p)))
                .map(|p| (p, Vec::new()))
        }
        "python" | "python3" => ["python3", "python"]
            .iter()
            .filter_map(|n| on_path(n))
            .find(|p| !from_windows(p))
            .map(|p| (p, Vec::new()))
            .or_else(|| on_path("py").map(|p| (p, vec!["-3".to_string()])))
            .or_else(|| on_path(name).map(|p| (p, Vec::new()))),
        _ => on_path(name).map(|p| (p, Vec::new())),
    }
}

fn is_runnable_file(p: &Path) -> bool {
    crate::ai::discover::is_executable(p)
}

fn extra_codemie_dirs(home: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(runtime_cli) = crate::commands::runtime::cli_bin_dir_for_home(home) {
        out.push(runtime_cli);
    }
    out.extend(bundled_extra_dirs());
    out
}

fn bundled_extra_dirs() -> Vec<PathBuf> {
    let Some(exe) = std::env::current_exe().ok() else {
        return Vec::new();
    };
    let Some(dir) = exe.parent() else {
        return Vec::new();
    };
    let mut out = vec![dir.join("bin"), dir.to_path_buf()];
    if let Some(contents) = dir.parent() {
        let res = contents.join("Resources");
        out.push(res.join("bin"));
        out.push(res);
    }
    out
}

fn parse_script_args(val: &Value) -> Result<Vec<String>, HostError> {
    match val {
        Value::Null => Ok(Vec::new()),
        Value::Array(items) => {
            if items.len() > MAX_ARGS {
                return Err(bad(format!("a script takes at most {MAX_ARGS} arguments")));
            }
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let s = item
                    .as_str()
                    .ok_or_else(|| bad("each script argument must be a string"))?;
                if s.len() > MAX_ARG_BYTES {
                    return Err(bad("a script argument is at most 32 KB"));
                }
                if s.contains('\0') {
                    return Err(bad("a script argument cannot contain NUL"));
                }
                out.push(s.to_string());
            }
            Ok(out)
        }
        _ => Err(bad("script arguments must be a list of strings")),
    }
}

fn parse_timeout(opts: &Value, declared_timeout: u64) -> Result<u64, HostError> {
    match opts {
        Value::Null => Ok(declared_timeout),
        Value::Object(map) => match map.get("timeout") {
            None | Some(Value::Null) => Ok(declared_timeout),
            Some(v) => {
                let secs = v
                    .as_u64()
                    .filter(|&t| t >= 1)
                    .ok_or_else(|| bad("\"timeout\" must be a positive integer"))?;
                if secs > declared_timeout {
                    return Err(bad(format!(
                        "\"timeout\" ({secs} s) exceeds the declared {} s",
                        declared_timeout
                    )));
                }
                Ok(secs)
            }
        },
        _ => Err(bad("script options must be an object")),
    }
}

const MAX_CHECK_VALUE_CHARS: usize = 200;

/// Parses the Connect-only `checkValue` option: a string of at most 200 characters with no NUL. It
/// never reaches argv; `run_with_env` folds it into the stripped env as `CONNECT_CHECK_VALUE`.
fn parse_check_value(opts: &Value) -> Result<Option<String>, HostError> {
    match opts {
        Value::Null => Ok(None),
        Value::Object(map) => match map.get("checkValue") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => {
                if s.chars().count() > MAX_CHECK_VALUE_CHARS {
                    return Err(bad("\"checkValue\" is at most 200 characters"));
                }
                if s.contains('\0') {
                    return Err(bad("\"checkValue\" cannot contain NUL"));
                }
                Ok(Some(s.clone()))
            }
            Some(_) => Err(bad("\"checkValue\" must be a string")),
        },
        _ => Err(bad("script options must be an object")),
    }
}

pub(crate) fn kill_pid_sync(pid: u32) {
    #[cfg(unix)]
    // SAFETY: each script run leads its own process group (`process_group(0)`).
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .status();
    }
}

#[cfg(unix)]
fn kill_surviving_group(pid: u32) {
    let pgid = pid as libc::pid_t;
    if pgid > 0 {
        // SAFETY: signal 0 checks whether any member remains in the script's process group
        // (`pgid == pid`); POSIX reserves `pid` until the whole group exits.
        unsafe {
            if libc::killpg(pgid, 0) == 0 {
                libc::killpg(pgid, libc::SIGKILL);
            }
        }
    }
}

#[cfg(windows)]
pub(crate) struct WinJob(isize);

#[cfg(windows)]
impl WinJob {
    fn create_kill_on_close() -> Result<Arc<Self>, std::io::Error> {
        #[repr(C)]
        struct BasicLimits {
            per_process_user_time_limit: i64,
            per_job_user_time_limit: i64,
            limit_flags: u32,
            minimum_working_set_size: usize,
            maximum_working_set_size: usize,
            active_process_limit: u32,
            affinity: usize,
            priority_class: u32,
            scheduling_class: u32,
        }
        #[repr(C)]
        struct IoCounters {
            read_operation_count: u64,
            write_operation_count: u64,
            other_operation_count: u64,
            read_transfer_count: u64,
            write_transfer_count: u64,
            other_transfer_count: u64,
        }
        #[repr(C)]
        struct ExtendedLimits {
            basic: BasicLimits,
            io_info: IoCounters,
            process_memory_limit: usize,
            job_memory_limit: usize,
            peak_process_memory_used: usize,
            peak_job_memory_used: usize,
        }
        #[link(name = "Kernel32")]
        extern "system" {
            fn CreateJobObjectW(attrs: *mut std::ffi::c_void, name: *const u16) -> isize;
            fn SetInformationJobObject(
                job: isize,
                class: i32,
                info: *const std::ffi::c_void,
                len: u32,
            ) -> i32;
        }
        const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;
        const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
        // SAFETY: standard Win32 Job Object creation with zeroed extended limits struct.
        unsafe {
            let h = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            if h == 0 {
                return Err(std::io::Error::last_os_error());
            }
            let job = Arc::new(Self(h));
            let mut info: ExtendedLimits = std::mem::zeroed();
            info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                h,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                (&info as *const ExtendedLimits).cast(),
                std::mem::size_of::<ExtendedLimits>() as u32,
            );
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(job)
        }
    }

    fn assign(&self, raw_process: std::os::windows::io::RawHandle) -> Result<(), std::io::Error> {
        #[link(name = "Kernel32")]
        extern "system" {
            fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
        }
        // SAFETY: `self.0` is a valid job handle and `raw_process` is the spawned child handle.
        let ok = unsafe { AssignProcessToJobObject(self.0, raw_process as isize) };
        if ok == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    }

    pub(crate) fn terminate(&self) {
        #[link(name = "Kernel32")]
        extern "system" {
            fn TerminateJobObject(job: isize, exit_code: u32) -> i32;
        }
        if self.0 != 0 {
            // SAFETY: terminating an already-empty or terminated job is a benign no-op.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }
}

#[cfg(windows)]
impl Drop for WinJob {
    fn drop(&mut self) {
        #[link(name = "Kernel32")]
        extern "system" {
            fn CloseHandle(handle: isize) -> i32;
        }
        if self.0 != 0 {
            self.terminate();
            // SAFETY: owned job handle created by `CreateJobObjectW`.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn resume_suspended_process(pid: u32) -> Result<(), std::io::Error> {
    #[repr(C)]
    struct ThreadEntry32 {
        dw_size: u32,
        cnt_usage: u32,
        th32_thread_id: u32,
        th32_owner_process_id: u32,
        tp_base_pri: i32,
        tp_delta_pri: i32,
        dw_flags: u32,
    }
    #[link(name = "Kernel32")]
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Thread32First(snap: isize, entry: *mut ThreadEntry32) -> i32;
        fn Thread32Next(snap: isize, entry: *mut ThreadEntry32) -> i32;
        fn OpenThread(access: u32, inherit: i32, tid: u32) -> isize;
        fn ResumeThread(thread: isize) -> u32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
    const THREAD_SUSPEND_RESUME: u32 = 0x0002;
    const INVALID_HANDLE_VALUE: isize = -1;
    // SAFETY: enumerates threads of `pid` created with `CREATE_SUSPENDED` and resumes them after
    // `AssignProcessToJobObject` has bound the process into the kill-on-close Job Object.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE || snap == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mut entry: ThreadEntry32 = std::mem::zeroed();
        entry.dw_size = std::mem::size_of::<ThreadEntry32>() as u32;
        let mut resumed = 0usize;
        let mut has = Thread32First(snap, &mut entry);
        while has != 0 {
            if entry.th32_owner_process_id == pid {
                let th = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32_thread_id);
                if th != 0 {
                    let prev = ResumeThread(th);
                    CloseHandle(th);
                    if prev != u32::MAX {
                        resumed += 1;
                    }
                }
            }
            has = Thread32Next(snap, &mut entry);
        }
        CloseHandle(snap);
        if resumed == 0 {
            Err(std::io::Error::other("could not resume script process"))
        } else {
            Ok(())
        }
    }
}

type PipeBuffer = Arc<Mutex<(Vec<u8>, bool)>>;

fn spawn_capped_reader<R>(pipe: Option<R>) -> (PipeBuffer, tokio::task::JoinHandle<()>)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    let buf = Arc::new(Mutex::new((Vec::new(), false)));
    let shared = buf.clone();
    let handle = tokio::spawn(async move {
        let Some(mut pipe) = pipe else { return };
        let mut chunk = [0u8; 8192];
        while let Ok(n) = pipe.read(&mut chunk).await {
            if n == 0 {
                break;
            }
            let mut guard = lock(&shared);
            let room = MAX_OUTPUT_BYTES.saturating_sub(guard.0.len());
            if room > 0 {
                let take = room.min(n);
                guard.0.extend_from_slice(&chunk[..take]);
                if take < n {
                    guard.1 = true;
                }
            } else {
                guard.1 = true;
            }
        }
    });
    (buf, handle)
}

pub async fn run(s: &Services, p: &Granted, args: &Value) -> Result<Value, HostError> {
    let env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    run_with_env(s, p, args, env).await
}

pub(crate) async fn run_with_env(
    s: &Services,
    p: &Granted,
    args: &Value,
    collected: Vec<(OsString, OsString)>,
) -> Result<Value, HostError> {
    let raw_scripts = p.needs("scripts", "run programs from its package")?;
    let skill = text(args, 0, "a skill name")?;
    let script = text(args, 1, "a script path")?;
    let decls = crate::plugins::scripts::declared(raw_scripts).map_err(bad)?;
    let Some(decl) = decls
        .iter()
        .find(|d| d.skill == skill && d.script == script)
    else {
        return Err(permission(format!(
            "{} didn't declare {skill}/{script} in uses.scripts",
            p.id
        )));
    };
    let user_args = parse_script_args(at(args, 2))?;
    let timeout_secs = parse_timeout(at(args, 3), decl.timeout)?;
    let check_value = parse_check_value(at(args, 3))?;
    s.writable()?;

    let cwd = crate::plugins::scripts::skill_dir(&p.dir, &decl.skill)
        .ok_or_else(|| bad(format!("skill {} isn't in the package", decl.skill)))?;
    let script_file = crate::plugins::scripts::locate(&p.dir, decl).ok_or_else(|| {
        bad(format!(
            "{}/{} isn't in the package",
            decl.skill, decl.script
        ))
    })?;

    let find_var = |want: &str| -> Option<OsString> {
        collected
            .iter()
            .find(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case(want))
            .map(|(_, v)| v.clone())
    };
    let process_path = find_var("PATH").unwrap_or_default();
    let home = find_var(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|h| !h.as_os_str().is_empty())
        .unwrap_or_else(crate::ai::discover::home_dir);

    let extra = extra_codemie_dirs(&home);
    let codemie_dir = crate::ai::discover::find_codemie_program_in(
        "codemie",
        &process_path.to_string_lossy(),
        &home,
        &extra,
    )
    .and_then(|bin| bin.parent().map(Path::to_path_buf));
    let node_dir = crate::commands::runtime::node_bin_dir();
    let npm_env = crate::commands::npm_env::npm_env_for(&home.to_string_lossy(), cfg!(windows));
    let npm_bin = (!npm_env.bin_dir.is_empty()).then(|| PathBuf::from(&npm_env.bin_dir));
    let path_var = script_path_var(
        codemie_dir.as_deref(),
        node_dir.as_deref(),
        npm_bin.as_deref(),
        &process_path,
        &home,
    );

    let is_win_ps1 = cfg!(windows)
        && script_file
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("ps1"));
    let (interp_name, interp_args) = if is_win_ps1 {
        (
            "powershell".to_string(),
            vec![
                "-NoProfile".to_string(),
                "-ExecutionPolicy".to_string(),
                "Bypass".to_string(),
                "-File".to_string(),
            ],
        )
    } else {
        let first_line = read_first_line(&script_file)?;
        interpreter(&first_line).ok_or_else(|| {
            bad(format!(
                "{}/{} has no #! interpreter line",
                decl.skill, decl.script
            ))
        })?
    };

    let (program, first_args) = find_interpreter(&interp_name, &path_var).ok_or_else(|| {
        bad(format!(
            "{}/{} needs {interp_name}, which isn't on this computer",
            decl.skill, decl.script
        ))
    })?;

    let cache = s.paths.data_of(&p.id).join("store").join("cache");
    std::fs::create_dir_all(&cache).map_err(|e| io_failed("prepare the script cache", &e))?;
    let envs = script_env(
        collected.into_iter(),
        &cache,
        &path_var,
        check_value.as_deref(),
    );

    let generation_current = || {
        s.granted(&p.id)
            .is_ok_and(|cur| cur.version == p.version && cur.dir == p.dir)
    };
    let key = (p.id.clone(), decl.skill.clone(), decl.script.clone());
    let cancel = CancellationToken::new();
    {
        let mut active = lock(&s.scripts.active);
        if s.scripts.is_paused(&p.id) || !generation_current() {
            return Err(HostError::new(
                ErrorCode::NotFound,
                format!("{} was unloaded", p.id),
            ));
        }
        if active.contains_key(&key) {
            return Err(HostError::new(
                ErrorCode::Limit,
                format!("{}/{} is already running", decl.skill, decl.script),
            ));
        }
        *lock(&s.scripts.plugin_counts)
            .entry(p.id.clone())
            .or_insert(0) += 1;
        active.insert(
            key.clone(),
            ActiveRun {
                pid: None,
                #[cfg(windows)]
                job: None,
                cancel: cancel.clone(),
            },
        );
    }
    s.scripts
        .in_flight
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let mut claim = RunClaim {
        runs: &s.scripts,
        key: key.clone(),
        finished: false,
    };
    // Checked after counting `in_flight` so `Core::quiesce` and `RunClaim` always see each other.
    s.writable()?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
    let _exclusive_guard = if !decl.readonly {
        tokio::select! {
            guard = s.scripts.exclusive.lock() => Some(guard),
            _ = tokio::time::sleep_until(deadline) => {
                claim.finished = true;
                let mut result = Map::new();
                result.insert("status".into(), Value::Null);
                result.insert("stdout".into(), Value::String(String::new()));
                result.insert("stderr".into(), Value::String(String::new()));
                result.insert("timed_out".into(), Value::Bool(true));
                return Ok(Value::Object(result));
            }
            _ = cancel.cancelled() => {
                claim.finished = true;
                let mut result = Map::new();
                result.insert("status".into(), Value::Null);
                result.insert("stdout".into(), Value::String(String::new()));
                result.insert("stderr".into(), Value::String(String::new()));
                return Ok(Value::Object(result));
            }
        }
    } else {
        None
    };
    if cancel.is_cancelled() {
        claim.finished = true;
        let mut result = Map::new();
        result.insert("status".into(), Value::Null);
        result.insert("stdout".into(), Value::String(String::new()));
        result.insert("stderr".into(), Value::String(String::new()));
        return Ok(Value::Object(result));
    }
    if s.scripts.is_paused(&p.id) || !generation_current() {
        return Err(HostError::new(
            ErrorCode::NotFound,
            format!("{} was unloaded", p.id),
        ));
    }
    s.writable()?;

    #[cfg(windows)]
    let win_job =
        WinJob::create_kill_on_close().map_err(|e| io_failed("prepare the script job", &e))?;

    let mut cmd = Command::new(&program);
    cmd.args(&first_args)
        .args(&interp_args)
        .arg(&script_file)
        .args(&user_args)
        .current_dir(&cwd)
        .env_clear()
        .envs(envs)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    #[cfg(windows)]
    // CREATE_NO_WINDOW | CREATE_SUSPENDED: assigned to the kill-on-close Job Object before its
    // primary thread executes any instruction.
    cmd.creation_flags(0x0800_0000 | 0x0000_0004);

    let mut child = cmd.spawn().map_err(|e| io_failed("start the script", &e))?;
    let pid = child.id();
    #[cfg(windows)]
    {
        let assigned = child
            .raw_handle()
            .ok_or_else(|| std::io::Error::other("missing child handle"))
            .and_then(|h| win_job.assign(h));
        if let Err(e) = assigned {
            if let Some(pid) = pid {
                kill_pid_sync(pid);
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(io_failed("assign the script to its job", &e));
        }
    }
    if let Some(pid) = pid {
        let still_claimed = {
            let mut active = lock(&s.scripts.active);
            let blocked = s.scripts.is_paused(&p.id) || !generation_current();
            match active.get_mut(&key) {
                Some(slot) if !blocked && !slot.cancel.is_cancelled() => {
                    slot.pid = Some(pid);
                    #[cfg(windows)]
                    {
                        slot.job = Some(win_job.clone());
                    }
                    true
                }
                _ => false,
            }
        };
        if !still_claimed {
            #[cfg(windows)]
            win_job.terminate();
            kill_pid_sync(pid);
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(HostError::new(
                ErrorCode::NotFound,
                format!("{} was unloaded", p.id),
            ));
        }
        #[cfg(windows)]
        if let Err(e) = resume_suspended_process(pid) {
            win_job.terminate();
            kill_pid_sync(pid);
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(io_failed("start the script", &e));
        }
    }

    let (out_buf, out_task) = spawn_capped_reader(child.stdout.take());
    let (err_buf, err_task) = spawn_capped_reader(child.stderr.take());

    let wait_res = tokio::time::timeout_at(deadline, child.wait()).await;
    let clear_stored_handles = || {
        if let Some(slot) = lock(&s.scripts.active).get_mut(&key) {
            slot.pid = None;
            #[cfg(windows)]
            {
                slot.job = None;
            }
        }
    };
    let terminate_surviving_tree = || {
        #[cfg(unix)]
        if let Some(pid) = pid {
            kill_surviving_group(pid);
        }
        #[cfg(windows)]
        win_job.terminate();
    };
    let (status_val, timed_out, drain_limit) = match wait_res {
        Ok(Ok(status)) => {
            let code = if cancel.is_cancelled() {
                Value::Null
            } else {
                status.code().map_or(Value::Null, Value::from)
            };
            (code, false, DRAIN_AFTER_EXIT)
        }
        Ok(Err(e)) => {
            terminate_surviving_tree();
            clear_stored_handles();
            claim.finished = true;
            out_task.abort();
            err_task.abort();
            return Err(io_failed("wait for the script", &e));
        }
        Err(_) => {
            terminate_surviving_tree();
            if let Some(pid) = pid {
                kill_pid_sync(pid);
            }
            let _ = child.kill().await;
            let _ = child.wait().await;
            clear_stored_handles();
            claim.finished = true;
            (Value::Null, true, DRAIN_AFTER_KILL)
        }
    };

    for mut task in [out_task, err_task] {
        if tokio::time::timeout(drain_limit, &mut task).await.is_err() {
            task.abort();
        }
    }
    terminate_surviving_tree();
    clear_stored_handles();
    claim.finished = true;

    let (out_bytes, out_trunc) = std::mem::take(&mut *lock(&out_buf));
    let (err_bytes, err_trunc) = std::mem::take(&mut *lock(&err_buf));
    let stdout = String::from_utf8_lossy(&out_bytes).into_owned();
    let stderr = String::from_utf8_lossy(&err_bytes).into_owned();

    let mut result = Map::new();
    result.insert("status".into(), status_val);
    result.insert("stdout".into(), Value::String(stdout));
    result.insert("stderr".into(), Value::String(stderr));
    if out_trunc || err_trunc {
        result.insert("truncated".into(), Value::Bool(true));
    }
    if timed_out {
        result.insert("timed_out".into(), Value::Bool(true));
    }
    Ok(Value::Object(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::host::{ErrorCode, Grants, Limits, PluginHost};
    use crate::plugins::services::testing::Env;
    use serde_json::json;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn setup_plugin(
        env: &Env,
        scripts_uses: Value,
        files: &[(&str, &str)],
    ) -> std::sync::Arc<Granted> {
        env.plugin_with(
            "reader",
            json!({ "scripts": scripts_uses }),
            json!([]),
            json!([]),
            files,
        )
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn runs_with_args_and_answers_echos_shape() {
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "reader", "script": "scripts/read.sh", "timeout": 30}]),
            &[(
                "agent/skills/reader/scripts/read.sh",
                "#!/bin/sh\nprintf '%s|%s\\n' \"$1\" \"$2\"\nprintf '{\"ok\":true}\\n'\n",
            )],
        );
        let res = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["reader", "scripts/read.sh", ["a b", "--all"]]),
            )
            .await
            .unwrap();
        assert_eq!(res["status"], json!(0));
        assert_eq!(res["stderr"], json!(""));
        assert_eq!(res.get("truncated"), None);
        assert_eq!(res.get("timed_out"), None);
        let lines: Vec<&str> = res["stdout"].as_str().unwrap().lines().collect();
        assert_eq!(lines, ["a b|--all", "{\"ok\":true}"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn env_has_the_cache_and_no_claude_keys() {
        let env = Env::new();
        let granted = setup_plugin(
            &env,
            json!([{"skill": "reader", "script": "scripts/env.sh", "timeout": 30}]),
            &[(
                "agent/skills/reader/scripts/env.sh",
                "#!/bin/sh\npwd\nprintf '%s\\n' \"$ECHO_PLUGIN_CACHE\"\nprintf '%s\\n' \"$ECHO_PLUGIN_SCRIPT\"\nprintf '%s\\n' \"$CODEMIE_BIN\"\nenv | grep -E '^(CLAUDE|ANTHROPIC)' || true\n",
            )],
        );
        let parent_env: Vec<(OsString, OsString)> = std::env::vars_os()
            .chain([
                (OsString::from("CLAUDE_CODE_X"), OsString::from("1")),
                (OsString::from("ANTHROPIC_API_KEY"), OsString::from("k")),
                (OsString::from("CODEMIE_BIN"), OsString::from("/x")),
            ])
            .collect();
        let res = run_with_env(
            &env.services,
            &granted,
            &json!(["reader", "scripts/env.sh", []]),
            parent_env,
        )
        .await
        .unwrap();
        assert_eq!(res["status"], json!(0));
        let lines: Vec<&str> = res["stdout"].as_str().unwrap().lines().collect();
        assert_eq!(lines.len(), 4, "unexpected lines (leaked env?): {lines:?}");
        assert!(
            lines[0].ends_with("agent/skills/reader"),
            "pwd was {}",
            lines[0]
        );
        let expected_cache = env
            .services
            .paths
            .data_of("reader")
            .join("store")
            .join("cache");
        assert!(expected_cache.is_dir());
        assert_eq!(
            dunce::canonicalize(lines[1]).unwrap(),
            dunce::canonicalize(&expected_cache).unwrap()
        );
        assert_eq!(lines[2], "1");
        assert_eq!(lines[3], "/x");
    }

    #[test]
    fn path_puts_connects_codemie_and_node_first() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        std::fs::create_dir_all(home.join(".nvm/versions/node/v20.1.0/bin")).unwrap();
        std::fs::create_dir_all(home.join(".nvm/versions/node/v22.3.0/bin")).unwrap();

        let cm = Path::new("/app/codemie/bin");
        let node = Path::new("/app/runtime/node/bin");
        let npm = Path::new("/users/me/.codemie/agents/bin");
        let proc_path = std::env::join_paths(["/usr/bin", "/bin"]).unwrap();

        let built = script_path_var(Some(cm), Some(node), Some(npm), &proc_path, home);
        let parts: Vec<PathBuf> = std::env::split_paths(&built).collect();
        let mut expected = vec![
            PathBuf::from("/app/codemie/bin"),
            PathBuf::from("/app/runtime/node/bin"),
            PathBuf::from("/users/me/.codemie/agents/bin"),
            PathBuf::from("/usr/bin"),
            PathBuf::from("/bin"),
        ];
        #[cfg(not(windows))]
        {
            expected.push(PathBuf::from("/opt/homebrew/bin"));
            expected.push(PathBuf::from("/usr/local/bin"));
        }
        expected.push(home.join(".local/bin"));
        expected.push(home.join(".nvm/versions/node/v22.3.0/bin"));
        assert_eq!(parts, expected);
    }

    #[test]
    fn interpreter_from_shebang() {
        assert_eq!(
            interpreter("#!/usr/bin/env node\n"),
            Some(("node".into(), vec![]))
        );
        assert_eq!(
            interpreter("#!/bin/sh -e\r\n"),
            Some(("/bin/sh".into(), vec!["-e".into()]))
        );
        assert_eq!(interpreter("console.log('hi')\n"), None);
    }

    #[cfg(windows)]
    #[test]
    fn interpreters_are_found_where_windows_keeps_them() {
        let d = tempfile::tempdir().unwrap();
        let put = |rel: &str| {
            let p = d.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "").unwrap();
            p
        };
        let find = |name: &str, dirs: &[&str]| {
            let path = std::env::join_paths(dirs.iter().map(|x| d.path().join(x))).unwrap();
            find_interpreter(name, &path)
        };
        // WSL's bash and the Store's Python stand-in come first on the PATH and are passed over.
        let wsl = put("System32/bash.exe");
        let store = put("WindowsApps/python3.exe");
        assert_eq!(find("/bin/bash", &["System32"]), None);
        put("Git/cmd/git.exe");
        let bash = put("Git/bin/bash.exe");
        let sh = put("Git/bin/sh.exe");
        let dirs = ["System32", "WindowsApps", "Git/cmd", "Python"];
        assert_eq!(find("/bin/bash", &dirs), Some((bash, vec![])));
        assert_eq!(find("sh", &dirs), Some((sh, vec![])));
        assert!(wsl.exists());
        // Only the stand-in: it says itself how to get Python.
        assert_eq!(find("python3", &dirs), Some((store, vec![])));
        let py = put("Launcher/py.exe");
        let with_py = [&dirs[..], &["Launcher"]].concat();
        assert_eq!(
            find("/usr/bin/python3", &with_py),
            Some((py, vec!["-3".to_string()]))
        );
        let python = put("Python/python.exe");
        assert_eq!(find("python3", &with_py), Some((python, vec![])));
        assert_eq!(find("/opt/tool", &dirs), None);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn node_script_runs() {
        let has_node = std::process::Command::new("node")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());
        if !has_node {
            eprintln!("skipped: no node found on PATH");
            return;
        }
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "reader", "script": "scripts/echo.mjs", "timeout": 30}]),
            &[(
                "agent/skills/reader/scripts/echo.mjs",
                "#!/usr/bin/env node\nconsole.log(process.argv[2]);\n",
            )],
        );
        let res = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["reader", "scripts/echo.mjs", ["hello-from-node"]]),
            )
            .await
            .unwrap();
        assert_eq!(res["status"], json!(0));
        assert_eq!(res["stdout"].as_str().unwrap().trim(), "hello-from-node");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn timeout_kills_the_group() {
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "reader", "script": "scripts/hang.sh", "timeout": 30}]),
            &[(
                "agent/skills/reader/scripts/hang.sh",
                "#!/bin/sh\nsleep 30 &\necho $! >> \"$ECHO_PLUGIN_CACHE/pids\"\nsleep 30 &\necho $! >> \"$ECHO_PLUGIN_CACHE/pids\"\nwait\n",
            )],
        );
        let res = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["reader", "scripts/hang.sh", [], {"timeout": 1}]),
            )
            .await
            .unwrap();
        assert_eq!(res["status"], Value::Null);
        assert_eq!(res["timed_out"], json!(true));

        let pids_file = env
            .services
            .paths
            .data_of("reader")
            .join("store/cache/pids");
        let pids: Vec<i32> = std::fs::read_to_string(&pids_file)
            .unwrap()
            .lines()
            .map(|l| l.trim().parse::<i32>().unwrap())
            .collect();
        assert_eq!(pids.len(), 2);

        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let alive = pids.iter().any(|&pid| unsafe { libc::kill(pid, 0) } == 0);
            if !alive {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "background sleep pids still alive: {pids:?}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn output_is_capped() {
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "reader", "script": "scripts/flood.sh", "timeout": 30}]),
            &[(
                "agent/skills/reader/scripts/flood.sh",
                "#!/bin/sh\ndd if=/dev/zero bs=1024 count=2048 2>/dev/null | tr '\\0' 'a'\n",
            )],
        );
        let res = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["reader", "scripts/flood.sh", []]),
            )
            .await
            .unwrap();
        assert_eq!(res["status"], json!(0));
        assert_eq!(res["stdout"].as_str().unwrap().len(), 1024 * 1024);
        assert_eq!(res["truncated"], json!(true));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn second_run_is_already_running() {
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "reader", "script": "scripts/slow.sh", "timeout": 30}]),
            &[(
                "agent/skills/reader/scripts/slow.sh",
                "#!/bin/sh\n: > \"$ECHO_PLUGIN_CACHE/started\"\nsleep 1\n",
            )],
        );
        let started_marker = env
            .services
            .paths
            .data_of("reader")
            .join("store/cache/started");
        let s1 = env.services.clone();
        let first = tokio::spawn(async move {
            use crate::plugins::host::HostServices;
            s1.spawn_async(
                "reader",
                "scripts.run",
                json!(["reader", "scripts/slow.sh", []]),
            )
            .await
        });
        let wait_deadline = Instant::now() + Duration::from_secs(3);
        while !started_marker.exists() {
            assert!(Instant::now() < wait_deadline, "first script never started");
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let second = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["reader", "scripts/slow.sh", []]),
            )
            .await
            .unwrap_err();
        assert!(
            second
                .message
                .contains("reader/scripts/slow.sh is already running"),
            "got: {second:?}"
        );
        let first_res = first.await.unwrap().unwrap();
        assert_eq!(first_res["status"], json!(0));
    }

    #[tokio::test]
    async fn undeclared_script_is_refused() {
        let env = Env::new();
        env.plugin("plain", json!({}), json!([]));
        let e = env
            .call_async("plain", "scripts.run", json!(["plain", "scripts/x.sh", []]))
            .await
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::Permission);
        assert!(e.message.contains("uses.scripts"), "got: {e:?}");

        env.plugin_with(
            "reader",
            json!({"scripts": [{"skill": "reader", "script": "scripts/allowed.sh"}]}),
            json!([]),
            json!([]),
            &[("agent/skills/reader/scripts/other.sh", "#!/bin/sh\n")],
        );
        let e2 = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["reader", "scripts/other.sh", []]),
            )
            .await
            .unwrap_err();
        assert_eq!(e2.code, ErrorCode::Permission);
        assert!(e2.message.contains("uses.scripts"), "got: {e2:?}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn longer_timeout_is_refused() {
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "reader", "script": "scripts/read.sh", "timeout": 600}]),
            &[("agent/skills/reader/scripts/read.sh", "#!/bin/sh\nexit 0\n")],
        );
        let e = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["reader", "scripts/read.sh", [], {"timeout": 601}]),
            )
            .await
            .unwrap_err();
        assert_eq!(e.code, ErrorCode::PluginError);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn missing_interpreter_is_said() {
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "reader", "script": "scripts/missing.sh", "timeout": 30}]),
            &[(
                "agent/skills/reader/scripts/missing.sh",
                "#!/usr/bin/env no-such-interpreter-connect-test\n",
            )],
        );
        let e = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["reader", "scripts/missing.sh", []]),
            )
            .await
            .unwrap_err();
        assert_eq!(
            e.message,
            "reader/scripts/missing.sh needs no-such-interpreter-connect-test, which isn't on this computer"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_call_waiting_on_a_long_script_is_not_stopped() {
        assert_eq!(Limits::default().host_wait, Duration::from_secs(61 * 60));

        let env = Env::new();
        let main_js = r#"
            export function apply(ctx) {
              ctx.command('slow', () => ctx.scripts.run('reader', 'scripts/wait.sh', []))
              ctx.command('ping', () => 'pong')
            }
        "#;
        let granted = setup_plugin(
            &env,
            json!([{"skill": "reader", "script": "scripts/wait.sh", "timeout": 5}]),
            &[
                ("main.js", main_js),
                (
                    "agent/skills/reader/scripts/wait.sh",
                    "#!/bin/sh\nsleep 1\nprintf 'done'\n",
                ),
            ],
        );
        let limits = Limits {
            call: Duration::from_millis(200),
            host_wait: Duration::from_secs(2),
            ..Limits::default()
        };
        let host = std::sync::Arc::new(PluginHost::with_limits(env.services.clone(), limits));
        env.services.set_host(&host);
        host.load("reader", &granted.dir.join("main.js"), Grants::default())
            .await
            .unwrap();

        let res = host.call("reader", "slow", Value::Null).await.unwrap();
        assert_eq!(res["status"], json!(0));
        assert_eq!(res["stdout"], json!("done"));
        assert_eq!(
            host.call("reader", "ping", Value::Null).await.unwrap(),
            json!("pong")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kill_all_kills_every_run() {
        let env = Env::new();
        for id in ["alpha", "beta"] {
            env.plugin_with(
                id,
                json!({"scripts": [{"skill": "s", "script": "hold.sh", "readonly": true, "timeout": 30}]}),
                json!([]),
                json!([]),
                &[(
                    "agent/skills/s/hold.sh",
                    "#!/bin/sh\nsleep 30 &\necho $! > \"$ECHO_PLUGIN_CACHE/pid\"\nwait\n",
                )],
            );
        }
        let s_a = env.services.clone();
        let run_a = tokio::spawn(async move {
            use crate::plugins::host::HostServices;
            s_a.spawn_async("alpha", "scripts.run", json!(["s", "hold.sh", []]))
                .await
        });
        let s_b = env.services.clone();
        let run_b = tokio::spawn(async move {
            use crate::plugins::host::HostServices;
            s_b.spawn_async("beta", "scripts.run", json!(["s", "hold.sh", []]))
                .await
        });

        let pid_a_file = env.services.paths.data_of("alpha").join("store/cache/pid");
        let pid_b_file = env.services.paths.data_of("beta").join("store/cache/pid");
        let read_pid = |p: &Path| {
            std::fs::read_to_string(p)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
        };
        let start_deadline = Instant::now() + Duration::from_secs(3);
        let (pid_a, pid_b) = loop {
            if let (Some(a), Some(b)) = (read_pid(&pid_a_file), read_pid(&pid_b_file)) {
                break (a, b);
            }
            assert!(Instant::now() < start_deadline, "scripts did not start");
            tokio::time::sleep(Duration::from_millis(15)).await;
        };

        env.services.scripts.kill_all();

        let kill_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let alive = [pid_a, pid_b]
                .iter()
                .any(|&pid| unsafe { libc::kill(pid, 0) } == 0);
            if !alive {
                break;
            }
            assert!(
                Instant::now() < kill_deadline,
                "pids still alive after kill_all: {pid_a}, {pid_b}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let _ = tokio::time::timeout(Duration::from_secs(1), run_a).await;
        let _ = tokio::time::timeout(Duration::from_secs(1), run_b).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn non_readonly_scripts_take_turns_across_plugins_and_cancel_while_queued() {
        let env = Env::new();
        let timeline = env.services.paths.root.join("timeline.log");
        let script = format!(
            "#!/bin/sh\nprintf 'start:%s\\n' \"$1\" >> \"{}\"\n: > \"$ECHO_PLUGIN_CACHE/started\"\nsleep 0.35\nprintf 'end:%s\\n' \"$1\" >> \"{}\"\n",
            timeline.display(),
            timeline.display(),
        );
        for id in ["alpha", "beta", "gamma"] {
            env.plugin_with(
                id,
                json!({"scripts": [{"skill": "s", "script": "signin.sh", "timeout": 30}]}),
                json!([]),
                json!([]),
                &[("agent/skills/s/signin.sh", &script)],
            );
        }

        let s_a = env.services.clone();
        let run_a = tokio::spawn(async move {
            use crate::plugins::host::HostServices;
            s_a.spawn_async("alpha", "scripts.run", json!(["s", "signin.sh", ["alpha"]]))
                .await
        });
        let started_a = env
            .services
            .paths
            .data_of("alpha")
            .join("store/cache/started");
        let wait_a = Instant::now() + Duration::from_secs(3);
        while !started_a.exists() {
            assert!(Instant::now() < wait_a, "alpha never started");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let s_b = env.services.clone();
        let run_b = tokio::spawn(async move {
            use crate::plugins::host::HostServices;
            s_b.spawn_async("beta", "scripts.run", json!(["s", "signin.sh", ["beta"]]))
                .await
        });
        let s_g = env.services.clone();
        let run_g = tokio::spawn(async move {
            use crate::plugins::host::HostServices;
            s_g.spawn_async("gamma", "scripts.run", json!(["s", "signin.sh", ["gamma"]]))
                .await
        });

        let wait_queued = Instant::now() + Duration::from_secs(2);
        while {
            let active = lock(&env.services.scripts.active);
            !active.contains_key(&("beta".into(), "s".into(), "signin.sh".into()))
                || !active.contains_key(&("gamma".into(), "s".into(), "signin.sh".into()))
        } {
            assert!(Instant::now() < wait_queued, "queued runs not registered");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        // Duplicate call while queued is still refused as "already running".
        let dup = env
            .call_async("beta", "scripts.run", json!(["s", "signin.sh", ["dup"]]))
            .await
            .unwrap_err();
        assert!(dup.message.contains("already running"), "got: {dup:?}");

        // Unloading gamma while queued cancels it without ever spawning its script.
        env.services.scripts.kill_plugin("gamma");
        let res_g = tokio::time::timeout(Duration::from_secs(1), run_g)
            .await
            .expect("queued gamma must cancel promptly")
            .unwrap()
            .unwrap();
        assert_eq!(res_g["status"], Value::Null);

        let res_a = run_a.await.unwrap().unwrap();
        let res_b = run_b.await.unwrap().unwrap();
        assert_eq!(res_a["status"], json!(0));
        assert_eq!(res_b["status"], json!(0));

        let lines: Vec<String> = std::fs::read_to_string(&timeline)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(
            lines,
            vec!["start:alpha", "end:alpha", "start:beta", "end:beta"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn runtime_cli_dir_is_searched_so_newer_managed_codemie_wins() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let stale_bin = tmp.path().join("stale-bin");
        let stale_pkg = tmp.path().join("stale-pkg");
        let managed_pkg = crate::commands::runtime::cli_bin_dir_for_home(&home)
            .unwrap()
            .parent()
            .unwrap()
            .join("@codemieai/code");
        let managed_bin = crate::commands::runtime::cli_bin_dir_for_home(&home).unwrap();

        for (pkg, bin_dir, ver) in [
            (&stale_pkg, &stale_bin, "0.15.0"),
            (&managed_pkg, &managed_bin, "0.17.6"),
        ] {
            let entry = pkg.join("bin/codemie.js");
            std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
            std::fs::write(&entry, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&entry, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::write(
                pkg.join("package.json"),
                format!(r#"{{"name":"@codemieai/code","version":"{ver}"}}"#),
            )
            .unwrap();
            std::fs::create_dir_all(bin_dir).unwrap();
            std::os::unix::fs::symlink(&entry, bin_dir.join("codemie")).unwrap();
        }

        let extra = extra_codemie_dirs(&home);
        let found = crate::ai::discover::find_codemie_program_in(
            "codemie",
            stale_bin.to_str().unwrap(),
            &home,
            &extra,
        );
        assert_eq!(found, Some(managed_bin.join("codemie")));
    }

    #[test]
    fn shebang_env_rejects_flags_paths_and_env_assignments() {
        assert_eq!(
            interpreter("#!/usr/bin/env node --input-type=module"),
            Some(("node".into(), vec!["--input-type=module".into()]))
        );
        assert_eq!(
            interpreter("#!/usr/bin/env -S node --no-warnings"),
            Some(("node".into(), vec!["--no-warnings".into()]))
        );
        for bad_shebang in [
            "#!/usr/bin/env -i",
            "#!/usr/bin/env ./helper",
            "#!/usr/bin/env ../bin/node",
            "#!/usr/bin/env FOO=bar",
            "#!/usr/bin/env C:\\tools\\node.exe",
            "#!relative/bin/sh",
        ] {
            assert_eq!(interpreter(bad_shebang), None, "accepted {bad_shebang}");
        }
        assert_eq!(resolve_on_path("./relative", OsStr::new("")), None);
    }

    /// Role contract (spec Design 1, 5): a check script forwards the value after `--` to any
    /// program it calls, with no shell in between, so shell metacharacters in a mail value never
    /// run. `check.sh` forwards its own args to `second.sh`, which echoes each argv entry on its
    /// own line.
    #[cfg(unix)]
    #[tokio::test]
    async fn check_value_reaches_script_as_one_operand() {
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "check", "script": "scripts/check.sh", "readonly": true, "timeout": 30}]),
            &[
                (
                    "agent/skills/check/scripts/check.sh",
                    "#!/bin/sh\nsh \"$(dirname \"$0\")/second.sh\" \"$@\"\n",
                ),
                (
                    "agent/skills/check/scripts/second.sh",
                    "#!/bin/sh\nfor a in \"$@\"; do\n  printf '%s\\n' \"$a\"\ndone\n",
                ),
            ],
        );

        let marker_dir = tempfile::tempdir().unwrap();
        let marker_value = format!("$(touch {}/pwn); x", marker_dir.path().display());
        for value in [
            "--config=/x",
            "a b \"c\"",
            marker_value.as_str(),
            "-n",
            "`id`",
        ] {
            let res = env
                .call_async(
                    "reader",
                    "scripts.run",
                    json!(["check", "scripts/check.sh", ["--", value]]),
                )
                .await
                .unwrap();
            assert_eq!(res["status"], json!(0), "value {value:?}: {res:?}");
            let lines: Vec<&str> = res["stdout"].as_str().unwrap().lines().collect();
            assert_eq!(lines, ["--", value], "value {value:?}");
        }
        assert!(
            !marker_dir.path().join("pwn").exists(),
            "the shell-injection value must never run as a command"
        );
    }

    /// The Connect-only `checkValue` option sets `CONNECT_CHECK_VALUE` in the script's env and
    /// never touches argv (spec Design 1, 5: the `.ps1` value path).
    #[cfg(unix)]
    #[tokio::test]
    async fn check_value_option_sets_env_not_argv() {
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "check", "script": "scripts/env_check.sh", "readonly": true, "timeout": 30}]),
            &[(
                "agent/skills/check/scripts/env_check.sh",
                "#!/bin/sh\nprintf 'argc=%s\\n' \"$#\"\nprintf 'val=%s\\n' \"$CONNECT_CHECK_VALUE\"\n",
            )],
        );
        let res = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["check", "scripts/env_check.sh", [], {"checkValue": "v"}]),
            )
            .await
            .unwrap();
        assert_eq!(res["status"], json!(0));
        let lines: Vec<&str> = res["stdout"].as_str().unwrap().lines().collect();
        assert_eq!(lines, ["argc=0", "val=v"]);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn check_value_option_rejects_long_or_nul() {
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "check", "script": "scripts/noop.sh", "readonly": true, "timeout": 30}]),
            &[("agent/skills/check/scripts/noop.sh", "#!/bin/sh\nexit 0\n")],
        );
        // 200 characters of more than one byte each are within the limit.
        let wide = json!({"checkValue": "ж".repeat(200)});
        assert!(super::parse_check_value(&wide).is_ok());
        let long = "x".repeat(201);
        let e = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["check", "scripts/noop.sh", [], {"checkValue": long}]),
            )
            .await
            .unwrap_err();
        assert!(e.message.contains("200 characters"), "got: {e:?}");

        let e2 = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["check", "scripts/noop.sh", [], {"checkValue": "a\0b"}]),
            )
            .await
            .unwrap_err();
        assert!(e2.message.contains("NUL"), "got: {e2:?}");
    }

    /// Windows-only value path: a `.ps1` check script reads `CONNECT_CHECK_VALUE` instead of
    /// argv (spec Design 1, 5). Not run on this platform; kept compile-correct by inspection.
    #[cfg(windows)]
    #[tokio::test]
    async fn ps1_check_reads_connect_check_value() {
        let env = Env::new();
        setup_plugin(
            &env,
            json!([{"skill": "check", "script": "scripts/check.ps1", "readonly": true, "timeout": 30}]),
            &[(
                "agent/skills/check/scripts/check.ps1",
                "Write-Output $env:CONNECT_CHECK_VALUE\n",
            )],
        );
        let res = env
            .call_async(
                "reader",
                "scripts.run",
                json!(["check", "scripts/check.ps1", [], {"checkValue": "v"}]),
            )
            .await
            .unwrap();
        assert_eq!(res["status"], json!(0));
        assert_eq!(res["stdout"].as_str().unwrap().trim(), "v");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kills_surviving_background_helper_on_exit_and_blocks_admission_while_paused() {
        let env = Env::new();
        let pid_file = env.dir.path().join("bg-helper.pid");
        let bg_script = format!(
            "#!/bin/sh\n(sleep 30 </dev/null >/dev/null 2>&1) &\necho $! > '{}'\nprintf 'done\\n'\n",
            pid_file.display()
        );
        setup_plugin(
            &env,
            json!([{"skill": "reader", "script": "spawn.sh", "readonly": true}]),
            &[("agent/skills/reader/spawn.sh", &bg_script)],
        );
        let out = env
            .call_async("reader", "scripts.run", json!(["reader", "spawn.sh", []]))
            .await
            .unwrap();
        assert_eq!(out["status"], json!(0));
        let bg_pid: libc::pid_t = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while unsafe { libc::kill(bg_pid, 0) == 0 } && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_ne!(
            unsafe { libc::kill(bg_pid, 0) },
            0,
            "background helper in script process group must be terminated on completion"
        );

        // Closing admission via pause_and_drain blocks new starts (even across independent tokens)
        // until every pause token is released.
        let tok1 = env.services.scripts.pause_and_drain("reader");
        let tok2 = env.services.scripts.pause_and_drain("reader");
        let blocked = env
            .call_async("reader", "scripts.run", json!(["reader", "spawn.sh", []]))
            .await
            .unwrap_err();
        assert_eq!(blocked.code, ErrorCode::NotFound);

        env.services.scripts.resume_plugin("reader", tok1);
        assert!(
            env.services.scripts.is_paused("reader"),
            "second pause token must keep admission closed"
        );
        env.services.scripts.resume_plugin("reader", tok2);
        let after = env
            .call_async("reader", "scripts.run", json!(["reader", "spawn.sh", []]))
            .await
            .unwrap();
        assert_eq!(after["status"], json!(0));
    }
}
