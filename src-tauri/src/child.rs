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

/// The arguments `pid` was started with, its program first, as the system has them.
#[cfg(windows)]
pub(crate) fn arguments_of(pid: u32) -> std::io::Result<Vec<String>> {
    use std::io::Error;
    use windows_sys::Wdk::System::Threading::{
        NtQueryInformationProcess, ProcessCommandLineInformation,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, UNICODE_STRING};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::Shell::CommandLineToArgvW;

    // A `UNICODE_STRING` and, behind it, the longest text one can have; in `u64`s, to be aligned.
    let mut room = vec![0u64; (size_of::<UNICODE_STRING>() + usize::from(u16::MAX)) / 8 + 1];
    let size = u32::try_from(room.len() * 8).expect("a small number");
    // SAFETY: `room` is as large as the call is told, and the handle is closed right after.
    let status = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(Error::last_os_error());
        }
        let (kind, to) = (ProcessCommandLineInformation, room.as_mut_ptr().cast());
        let status = NtQueryInformationProcess(process, kind, to, size, &mut 0);
        CloseHandle(process);
        status
    };
    // SAFETY: the system has filled in the string, whose text lies in `room` too.
    let mut line = unsafe {
        let line = &*room.as_ptr().cast::<UNICODE_STRING>();
        if status < 0 || line.Buffer.is_null() || line.Length == 0 {
            return Err(Error::other(format!("no command line ({status:#x})")));
        }
        std::slice::from_raw_parts(line.Buffer, usize::from(line.Length) / 2).to_vec()
    };
    line.push(0);
    // SAFETY: `line` ends in 0, and so does each of the `count` texts that come back, in one piece of
    // memory that is freed once they are copied.
    unsafe {
        let mut count = 0;
        let args = CommandLineToArgvW(line.as_ptr(), &mut count);
        if args.is_null() {
            return Err(Error::last_os_error());
        }
        let all = (0..usize::try_from(count).unwrap_or(0)).map(|n| {
            let arg = *args.add(n);
            let length = (0..).take_while(|i| *arg.add(*i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(arg, length))
        });
        let all = all.collect();
        LocalFree(args.cast());
        Ok(all)
    }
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
    fn the_arguments_of_another_program_are_read_as_it_was_given_them() {
        // It waits for its next command, so it still runs when it is asked about.
        let given = ["/d", "/k", "rem", "--a=MAP * ~B", "ü"];
        let mut child = Command::new("cmd.exe")
            .args(given)
            .no_window()
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let read = arguments_of(child.id());
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(read.unwrap()[1..], given);
        // Its own, too, and none of a program that isn't there.
        assert_eq!(
            arguments_of(std::process::id()).unwrap().len(),
            std::env::args().count()
        );
        assert!(arguments_of(u32::MAX - 3).is_err());
    }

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
