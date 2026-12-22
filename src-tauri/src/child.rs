//! Child programs on Windows: started without a console window, and ended with everything they
//! started. On macOS a run needs neither: it has no console and leads its own process group.

/// Keeps a console program started by this GUI app from opening a console window (Windows).
pub(crate) trait NoWindow {
    fn no_window(&mut self) -> &mut Self;
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

impl NoWindow for std::process::Command {
    fn no_window(&mut self) -> &mut Self {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            self.creation_flags(CREATE_NO_WINDOW);
        }
        self
    }
}

impl NoWindow for tokio::process::Command {
    fn no_window(&mut self) -> &mut Self {
        #[cfg(windows)]
        self.creation_flags(CREATE_NO_WINDOW);
        self
    }
}

/// The File Explorer command line that opens `path`, or with `select` shows it selected in its
/// folder. The quotes go around the path alone: Explorer reads `"/select,C:\My folder"`, quoted
/// whole as `Command::arg` does for a space, as nothing and opens Documents.
#[cfg(windows)]
fn explorer_line(path: &std::path::Path, select: bool) -> std::ffi::OsString {
    let mut line = std::ffi::OsString::from(if select { "/select,\"" } else { "\"" });
    line.push(path);
    line.push("\"");
    line
}

/// Opens `path` in File Explorer (`explorer_line`). Explorer answers 1 even when it worked, so
/// only a failed start is an error.
#[cfg(windows)]
pub(crate) fn explorer(path: &std::path::Path, select: bool) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("explorer.exe")
        .raw_arg(explorer_line(path, select))
        .status()
        .map(drop)
}

/// Ends `pid` and everything it started, blocking until that is done. `pid` must still run:
/// `taskkill /T` finds the others through it (a `.cmd` shim's `node`, `git.exe`'s own `git`).
#[cfg(windows)]
pub(crate) fn kill_tree(pid: u32) {
    use std::process::Stdio;
    let _ = std::process::Command::new("taskkill")
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .no_window()
        .status();
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::process::{Command, Stdio};

    #[test]
    fn explorer_gets_the_quotes_around_the_path_alone() {
        let path = std::path::Path::new(r"C:\Users\Taylor Reed\Notes, 2026");
        assert_eq!(
            explorer_line(path, true),
            r#"/select,"C:\Users\Taylor Reed\Notes, 2026""#
        );
        assert_eq!(
            explorer_line(path, false),
            r#""C:\Users\Taylor Reed\Notes, 2026""#
        );
    }

    #[test]
    fn kill_tree_ends_the_program_a_shim_started() {
        // As an npm shim does: cmd.exe starts the real program, which holds the pipe open.
        let mut child = Command::new("cmd")
            .args(["/c", "ping -n 60 127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .no_window()
            .spawn()
            .unwrap();
        let mut out = std::io::BufReader::new(child.stdout.take().unwrap());
        // Its first line says ping runs.
        let mut line = String::new();
        while line.trim().is_empty() {
            assert!(std::io::BufRead::read_line(&mut out, &mut line).unwrap() > 0);
        }
        let (done, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut out, &mut std::io::sink());
            let _ = done.send(());
        });
        kill_tree(child.id());
        child.wait().unwrap();
        // The pipe closes only once ping has ended too.
        ended
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("ping still runs");
    }
}
