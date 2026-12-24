// Shell execution primitives. Port of src/main/runner.js.
// macOS: commands run via `/bin/zsh -lc` (login shell, profile PATH loaded).
// Windows: commands run via `cmd.exe /c`.
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

use crate::error::CmdResult;
use crate::state::AppState;

#[derive(Serialize, Clone)]
pub struct CaptureResult {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// How long a captured CLI call may run before Connect gives up on it.
pub const CAPTURE_LIMIT: Duration = Duration::from_secs(120);
/// How long a streamed CLI call (install, update, sign-in) may run.
pub const STREAM_LIMIT: Duration = Duration::from_secs(15 * 60);
/// The CLI checks npm for a newer copy of itself before many commands; Connect owns updates, so
/// every CLI process Connect starts on its own gets this (name, value).
pub const NO_UPDATE_CHECK: (&str, &str) = ("CODEMIE_UPDATE_CHECK_INTERVAL", "999999999999");
/// After a kill, how long the output readers get to finish before they are cut off.
const DRAIN_LIMIT: Duration = Duration::from_secs(3);
/// Exit code of a call that hit its limit (as `timeout(1)`).
const TIMED_OUT: i32 = 124;

fn timeout_message(limit: Duration) -> String {
    let minutes = ((limit.as_secs() + 30) / 60).max(1);
    format!("CodeMie didn't answer within {minutes} minutes.")
}

/// Kill a timed-out call and everything it started. Unix: the shell leads its own
/// process group (see `shell_cmd_for`), so the whole group gets SIGKILL.
async fn kill_tree(pid: Option<u32>) {
    let Some(pid) = pid else { return };
    #[cfg(unix)]
    unsafe {
        libc::killpg(pid as libc::pid_t, libc::SIGKILL);
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .await;
    }
}

#[derive(Serialize, Clone)]
struct CmdLine {
    id: String,
    text: String,
    tag: String,
}

/// Pure: builds the platform-appropriate shell `Command` for `cmd_str` from
/// an explicit `home` value, with no environment reads. Always compiled on
/// every platform so tests can exercise this without mutating the process
/// environment (`std::env::set_var` on `HOME` is process-global and races
/// with anything else in the test binary that spawns a real child).
fn shell_cmd_for(cmd_str: &str, home: &str, base_path: &str, windows: bool) -> Command {
    let env = crate::commands::npm_env::npm_env_for(home, windows);
    let path = crate::commands::npm_env::path_with_bin_dir_last(&env.bin_dir, base_path);
    #[cfg(not(windows))]
    let mut c = {
        let mut c = Command::new("/bin/zsh");
        c.arg("-lc").arg(cmd_str);
        c
    };
    #[cfg(windows)]
    let mut c = {
        // Without this flag, spawning a console subprocess from this GUI-subsystem
        // app briefly flashes a visible cmd.exe window on screen.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = Command::new("cmd.exe");
        c.args(["/c", cmd_str]).creation_flags(CREATE_NO_WINDOW);
        c
    };
    // An empty prefix is npm_env_for()'s "no override" value (home was
    // unset or empty) — leave npm_config_prefix unset rather than pointing
    // it at a root-relative path.
    if !env.prefix.is_empty() {
        c.env("npm_config_prefix", &env.prefix);
    }
    c.env("PATH", &path);
    // The CLI checks npm for a newer copy of itself before many commands; Connect owns updates.
    c.env(NO_UPDATE_CHECK.0, NO_UPDATE_CHECK.1);
    // A timed-out call is killed with everything it started.
    #[cfg(unix)]
    c.process_group(0);
    c.kill_on_drop(true);
    c
}

/// Build a platform-appropriate shell command. Returns a tokio Command ready to
/// execute `cmd_str` through the OS shell. Reads the platform's home-dir env
/// var and delegates to `shell_cmd_for`.
fn shell_cmd(cmd_str: &str) -> Command {
    #[cfg(not(windows))]
    let home = std::env::var("HOME").unwrap_or_default();
    #[cfg(windows)]
    let home = std::env::var("USERPROFILE").unwrap_or_default();
    let base = std::env::var("PATH").unwrap_or_default();
    shell_cmd_for(cmd_str, &home, &base, cfg!(windows))
}

/// Run a command and capture all output. Mirrors runner.runCapture:
/// spawn error -> code 127; no exit code -> 1.
pub async fn capture(cmd: &str, path_override: Option<String>) -> CaptureResult {
    let mut command = shell_cmd(cmd);
    if let Some(p) = path_override {
        command.env("PATH", p);
    }
    capture_command_within(command, CAPTURE_LIMIT).await
}

async fn capture_command_within(mut command: Command, limit: Duration) -> CaptureResult {
    let mut child = match command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            return CaptureResult {
                code: 127,
                stdout: String::new(),
                stderr: e.to_string(),
            }
        }
    };
    let pid = child.id();
    let started = tokio::time::Instant::now();
    let (out, out_task) = read_all(child.stdout.take());
    let (err, err_task) = read_all(child.stderr.take());
    // The child stays alive here until after `kill_tree`: on Windows `taskkill /T` finds the
    // descendants through their parent, which must still exist.
    let result = match tokio::time::timeout(limit, child.wait()).await {
        Ok(Ok(status)) => {
            // The shell is done. A descendant that kept a pipe open (a daemon the CLI
            // started) must not hold the call: the readers get a short, bounded time,
            // never past the overall limit.
            let drain = DRAIN_LIMIT.min(limit.saturating_sub(started.elapsed()));
            drain_or_abort_all(vec![out_task, err_task], drain).await;
            CaptureResult {
                code: status.code().unwrap_or(1),
                stdout: take_text(&out),
                stderr: take_text(&err),
            }
        }
        Ok(Err(e)) => {
            out_task.abort();
            err_task.abort();
            CaptureResult {
                code: 127,
                stdout: String::new(),
                stderr: e.to_string(),
            }
        }
        Err(_) => {
            kill_tree(pid).await;
            let _ = child.wait().await;
            out_task.abort();
            err_task.abort();
            CaptureResult {
                code: TIMED_OUT,
                stdout: String::new(),
                stderr: timeout_message(limit),
            }
        }
    };
    result
}

async fn drain_or_abort_all(tasks: Vec<tokio::task::JoinHandle<()>>, limit: Duration) {
    let deadline = tokio::time::Instant::now() + limit;
    for mut t in tasks {
        if tokio::time::timeout_at(deadline, &mut t).await.is_err() {
            t.abort();
        }
    }
}

type Buffer = Arc<std::sync::Mutex<Vec<u8>>>;

fn take_text(buf: &Buffer) -> String {
    String::from_utf8_lossy(&buf.lock().unwrap()).to_string()
}

/// Reads a pipe into a shared buffer, so what arrived is kept even if the task is aborted.
fn read_all<R>(reader: Option<R>) -> (Buffer, tokio::task::JoinHandle<()>)
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    let buf: Buffer = Arc::default();
    let sink = buf.clone();
    let task = tokio::spawn(async move {
        let Some(mut r) = reader else { return };
        let mut chunk = [0u8; 8192];
        while let Ok(n) = tokio::io::AsyncReadExt::read(&mut r, &mut chunk).await {
            if n == 0 {
                break;
            }
            sink.lock().unwrap().extend_from_slice(&chunk[..n]);
        }
    });
    (buf, task)
}

#[tauri::command]
pub async fn run_capture(cmd: String) -> CaptureResult {
    capture(&cmd, None).await
}

/// Re-run a command with PATH augmented by candidate dirs + remembered install dirs,
/// so a binary installed during this session is found without restarting the app.
#[tauri::command]
pub async fn run_fresh_env(state: State<'_, AppState>, cmd: String) -> CmdResult<CaptureResult> {
    let remembered = state.remembered.lock().unwrap().clone();
    let path = crate::commands::pathman::fresh_env_path(&remembered);
    Ok(capture(&cmd, Some(path)).await)
}

/// Receives one output line and its tag ("stdout" or "stderr").
type Emit = Arc<dyn Fn(String, &'static str) + Send + Sync>;

/// Run a command, streaming each output line to the frontend via the
/// `engine:cmd-line` event (keyed by `stream_id`). Returns the exit code.
/// The JS bridge emits the `> cmd` prompt line itself, matching runner.runStream.
#[tauri::command]
pub async fn run_stream(app: AppHandle, cmd: String, stream_id: String) -> i32 {
    let emit: Emit = Arc::new(move |text, tag| {
        let _ = app.emit(
            "engine:cmd-line",
            CmdLine {
                id: stream_id.clone(),
                text,
                tag: tag.to_string(),
            },
        );
    });
    stream_command_within(shell_cmd(&cmd), STREAM_LIMIT, emit).await
}

async fn stream_command_within(mut command: Command, limit: Duration, emit: Emit) -> i32 {
    let mut child = match command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            emit(e.to_string(), "stderr");
            return 127;
        }
    };

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let mut handles = Vec::new();
    if let Some(out) = stdout {
        handles.push(pump(emit.clone(), out, "stdout"));
    }
    if let Some(err) = stderr {
        handles.push(pump(emit.clone(), err, "stderr"));
    }

    let pid = child.id();
    match tokio::time::timeout(limit, child.wait()).await {
        Ok(status) => {
            // Same bound as a capture: a descendant holding a pipe must not hold the call.
            drain_or_abort_all(handles, DRAIN_LIMIT).await;
            status.ok().and_then(|s| s.code()).unwrap_or(1)
        }
        Err(_) => {
            kill_tree(pid).await;
            let _ = child.wait().await;
            // Let the lines already in the pipes through, but never wait on a descendant that
            // left the group and still holds a pipe. The sentence goes last: it is what the
            // person reads.
            drain_or_abort_all(handles, DRAIN_LIMIT).await;
            emit(timeout_message(limit), "stderr");
            TIMED_OUT
        }
    }
}

fn pump<R>(emit: Emit, reader: R, tag: &'static str) -> tokio::task::JoinHandle<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            emit(line, tag);
        }
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// `shell_cmd_for` with an empty ZDOTDIR, so the host user's own zsh startup files do not
    /// eat into the one-second limits these tests set.
    fn quiet_shell_cmd(cmd: &str) -> Command {
        let zdotdir = std::env::temp_dir().join("runner-test-empty-zdotdir");
        std::fs::create_dir_all(&zdotdir).unwrap();
        let mut c = shell_cmd_for(cmd, "/Users/test", "", false);
        c.env("ZDOTDIR", zdotdir);
        c
    }

    #[tokio::test]
    async fn shell_cmd_sets_npm_config_prefix_and_agents_path_by_default() {
        let out = shell_cmd_for(
            "echo $npm_config_prefix; echo $PATH",
            "/Users/test",
            "",
            false,
        )
        .output()
        .await
        .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut lines = stdout.lines();
        assert_eq!(lines.next().unwrap(), "/Users/test/.codemie/agents");
        // Not `starts_with`: macOS's system-wide /etc/zprofile runs
        // `path_helper -s` on every login shell, which reorders PATH —
        // system dirs from /etc/paths(.d) first, then the caller's other
        // entries appended in their original order. shell_cmd still sets
        // PATH with the agents bin dir appended; path_helper is what
        // moves it, on every real machine, not just this one. Presence is
        // what functionally matters — the dir is found by `npm`/agents
        // installed there regardless of position.
        let path_line = lines.next().unwrap();
        assert!(
            path_line
                .split(':')
                .any(|p| p == "/Users/test/.codemie/agents/bin"),
            "PATH must contain the agents bin dir: {path_line}"
        );
    }

    // Ported from test/runner.test.js — runs against the real login shell.
    #[tokio::test]
    async fn run_capture_runs_via_shell_and_captures_stdout() {
        let r = capture("echo hi", None).await;
        assert_eq!(r.code, 0);
        assert_eq!(r.stdout.trim(), "hi");
    }

    #[tokio::test]
    async fn run_capture_reports_nonzero_exit() {
        let r = capture("exit 3", None).await;
        assert_eq!(r.code, 3);
    }

    #[tokio::test]
    async fn shell_cmd_sets_update_check_interval() {
        let out = shell_cmd_for(
            "echo $CODEMIE_UPDATE_CHECK_INTERVAL",
            "/Users/test",
            "",
            false,
        )
        .output()
        .await
        .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "999999999999");
    }

    #[tokio::test]
    async fn capture_kills_the_process_group_at_the_limit() {
        let dir = std::env::temp_dir().join(format!("runner-limit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("pid");
        let cmd = format!("sleep 300 & echo $! > {}; sleep 300", pid_file.display());
        let started = std::time::Instant::now();
        let r = capture_command_within(quiet_shell_cmd(&cmd), Duration::from_secs(1)).await;
        assert_eq!(r.code, 124);
        assert!(started.elapsed() < Duration::from_secs(3), "returned late");
        assert!(
            r.stderr
                .ends_with("CodeMie didn't answer within 1 minutes."),
            "{}",
            r.stderr
        );
        let pid = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .to_string();
        assert!(
            gone(&pid).await,
            "background child {pid} survived the limit"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// True once `kill -0 pid` fails; polls up to ~1 s for a process that is still dying.
    async fn gone(pid: &str) -> bool {
        for _ in 0..20 {
            let alive = std::process::Command::new("kill")
                .args(["-0", pid])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success();
            if !alive {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        false
    }

    #[tokio::test]
    async fn stream_timeout_kills_the_group_and_sends_the_sentence_last() {
        let dir = std::env::temp_dir().join(format!("runner-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("pid");
        let cmd = format!(
            "echo before; sleep 300 & echo $! > {}; sleep 300",
            pid_file.display()
        );
        let lines = Arc::new(std::sync::Mutex::new(Vec::<(String, &'static str)>::new()));
        let sink = lines.clone();
        let emit: Emit = Arc::new(move |t, tag| sink.lock().unwrap().push((t, tag)));
        let started = std::time::Instant::now();
        let code = stream_command_within(quiet_shell_cmd(&cmd), Duration::from_secs(1), emit).await;
        assert_eq!(code, 124);
        assert!(started.elapsed() < Duration::from_secs(5), "returned late");
        let got = lines.lock().unwrap().clone();
        assert!(got.iter().any(|(t, _)| t == "before"), "{got:?}");
        let (last, tag) = got.last().unwrap();
        assert_eq!(*tag, "stderr");
        assert!(
            last.ends_with("CodeMie didn't answer within 1 minutes."),
            "{last}"
        );
        let pid = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .to_string();
        assert!(
            gone(&pid).await,
            "background child {pid} survived the limit"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `sleep 300 &` inherits the pipes and outlives the shell; the call must not wait for it.
    const HOLDER: &str = "sleep 300 & echo $! > PIDFILE; echo hi";

    #[tokio::test]
    async fn capture_does_not_wait_for_a_descendant_holding_the_pipe() {
        let dir = std::env::temp_dir().join(format!("runner-holder-c-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("pid");
        let cmd = HOLDER.replace("PIDFILE", &pid_file.display().to_string());
        let started = std::time::Instant::now();
        let r = capture_command_within(quiet_shell_cmd(&cmd), Duration::from_secs(60)).await;
        assert!(
            started.elapsed() < Duration::from_secs(6),
            "waited for the descendant"
        );
        assert_eq!(r.code, 0);
        assert_eq!(r.stdout, "hi\n");
        let pid = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .to_string();
        let _ = std::process::Command::new("kill").arg(&pid).status();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stream_does_not_wait_for_a_descendant_holding_the_pipe() {
        let dir = std::env::temp_dir().join(format!("runner-holder-s-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("pid");
        let cmd = HOLDER.replace("PIDFILE", &pid_file.display().to_string());
        let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = lines.clone();
        let emit: Emit = Arc::new(move |t, _| sink.lock().unwrap().push(t));
        let started = std::time::Instant::now();
        let code =
            stream_command_within(quiet_shell_cmd(&cmd), Duration::from_secs(60), emit).await;
        assert!(
            started.elapsed() < Duration::from_secs(6),
            "waited for the descendant"
        );
        assert_eq!(code, 0);
        assert!(lines.lock().unwrap().iter().any(|l| l == "hi"));
        let pid = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .to_string();
        let _ = std::process::Command::new("kill").arg(&pid).status();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn capture_within_the_limit_is_unchanged() {
        let r = capture_command_within(
            shell_cmd_for("echo hi", "/Users/test", "", false),
            Duration::from_secs(30),
        )
        .await;
        assert_eq!(r.code, 0);
        assert_eq!(r.stdout, "hi\n");
    }
}

#[cfg(all(test, windows))]
mod tests_windows {
    use super::*;

    #[tokio::test]
    async fn run_capture_runs_via_cmd_and_captures_stdout() {
        let r = capture("echo hello_from_cmd", None).await;
        assert_eq!(r.code, 0);
        assert!(r.stdout.trim().contains("hello_from_cmd"));
    }

    // Cannot run on the macOS dev machine; it guards the `taskkill /T` ordering in
    // `capture_command_within` (the child must still exist when taskkill runs).
    #[tokio::test]
    async fn capture_kills_the_process_tree_at_the_limit() {
        let dir = std::env::temp_dir().join(format!("runner-limit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let marker = dir.join("alive.txt");
        // The detached script keeps appending; once the tree is killed the file stops growing.
        // It is a file because `cmd.exe /c` gets the command as one quoted argument, so a
        // command with quotes of its own doesn't reach cmd as written (Connect's never have any).
        let script = dir.join("loop.cmd");
        std::fs::write(
            &script,
            format!(
                "@for /L %%i in (1,1,600) do @(echo x>>\"{}\" & ping -n 2 127.0.0.1 >NUL)\r\n",
                marker.display()
            ),
        )
        .unwrap();
        let cmd = format!("start /B {} & ping -n 300 127.0.0.1 >NUL", script.display());
        // The real PATH: `ping` lives in System32.
        let path = std::env::var("PATH").unwrap_or_default();
        let r = capture_command_within(
            shell_cmd_for(&cmd, "C:\\Users\\test", &path, true),
            Duration::from_secs(2),
        )
        .await;
        assert_eq!(r.code, 124);
        tokio::time::sleep(Duration::from_secs(1)).await;
        let size = std::fs::metadata(&marker).map(|m| m.len()).unwrap_or(0);
        tokio::time::sleep(Duration::from_secs(3)).await;
        let after = std::fs::metadata(&marker).map(|m| m.len()).unwrap_or(0);
        assert_eq!(size, after, "a descendant kept running after the limit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn run_capture_reports_nonzero_exit_windows() {
        let r = capture("exit 3", None).await;
        assert_eq!(r.code, 3);
    }
}
