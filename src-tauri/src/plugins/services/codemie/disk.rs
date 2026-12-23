//! Files by somebody else on this computer: what they may be called, that none is written over
//! another or through a link, and the mark every one gets that it came from the internet.
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// The longest name Connect offers for a file, in bytes.
const NAME: usize = 200;

/// A character that shows nothing, or turns the words around it, so that a name can look like
/// another one.
pub(super) fn is_unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

/// A name that is a device on Windows, whatever its ending: a file can't have it there.
pub(super) fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_uppercase();
    let is_port = |port: &str| {
        let number = stem
            .strip_prefix(port)
            .map(|n| n.chars().collect::<Vec<_>>());
        matches!(number.as_deref(), Some(['0'..='9' | '¹' | '²' | '³']))
    };
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || is_port("COM")
        || is_port("LPT")
}

/// A name that has at most `most` bytes, in two parts: what is before its ending, cut when it has to
/// be, and the ending, which tells what a file is.
pub(super) fn shorter(name: &str, most: usize) -> (String, String) {
    let ending = name.rfind('.').map_or("", |dot| &name[dot..]);
    let ending = if ending.len() > 20 { "" } else { ending };
    let stem = &name[..name.len() - ending.len()];
    let mut end = stem.len().min(most - ending.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    (stem[..end].into(), ending.into())
}

/// Somebody else's words inside a sentence of Connect's: on one line, not too long, and with what
/// isn't seen written out.
pub(super) fn told(words: &str) -> String {
    /// The most characters of them.
    const MOST: usize = 120;
    let mut told = String::new();
    for (n, c) in words.chars().enumerate() {
        match c {
            _ if n == MOST => {
                told.push('…');
                break;
            }
            c if is_unseen(c) => told.extend(c.escape_unicode()),
            c => told.push(c),
        }
    }
    told
}

/// What a file is offered as: the last part of its name, with nothing in it that leads elsewhere,
/// hides the file or its ending, or that a system can't store.
pub(super) fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let seen = last.chars().filter(|c| !is_unseen(*c));
    let seen: String = seen
        .map(|c| if r#":*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    let bare = |text: &str| -> String {
        let text = text.trim_start_matches(|c: char| c == '.' || c.is_whitespace());
        text.trim_end_matches(|c: char| c == '.' || c.is_whitespace())
            .into()
    };
    let (stem, ending) = shorter(&bare(&seen), NAME);
    let name = match ending.is_empty() {
        true => bare(&stem),
        false => format!("{}{ending}", bare(&stem)),
    };
    match name.as_str() {
        "" => "File".into(),
        _ if is_reserved(&name) => format!("_{name}"),
        _ => name,
    }
}

/// A folder itself. A link to one, or a junction, is none.
pub(super) fn is_folder(at: &Path) -> bool {
    at.symlink_metadata().is_ok_and(|m| m.is_dir())
}

/// Makes a file that isn't there yet. Nobody may run it, as with every file made without saying so.
pub(super) fn create(at: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(at)
}

/// Writes a file by somebody else where none is yet.
pub(super) fn write_new(at: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = create(at)?;
    file.write_all(bytes)?;
    drop(file);
    mark(at)
}

/// Marks a file as one from the internet, so that the system asks before it runs it. On a disk that
/// keeps no such marks (some memory sticks and network folders) the file goes without.
pub(super) fn mark(at: &Path) -> io::Result<()> {
    match put_mark(at) {
        Err(e) if is_unsupported(&e) => {
            log::info!("[codemie] this disk can't hold the mark of a download");
            Ok(())
        }
        done => done,
    }
}

#[cfg(target_os = "macos")]
fn put_mark(at: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(at.as_os_str().as_bytes())?;
    let name = c"com.apple.quarantine";
    // Flags (a download, made by an app that marks its files), when, by whom, and an id.
    let now = chrono::Utc::now().timestamp();
    let id = uuid::Uuid::new_v4().to_string().to_uppercase();
    let value = format!("0081;{now:08x};CodeMie Connect;{id}");
    // SAFETY: both strings end with a zero and live until the call is over, and `value` is as long
    // as the call is told.
    let done = unsafe {
        let (from, options) = (value.as_ptr().cast(), libc::XATTR_NOFOLLOW);
        libc::setxattr(path.as_ptr(), name.as_ptr(), from, value.len(), 0, options)
    };
    match done {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[cfg(target_os = "macos")]
fn is_unsupported(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(libc::ENOTSUP | libc::EOPNOTSUPP))
}

#[cfg(windows)]
fn put_mark(at: &Path) -> io::Result<()> {
    let mut stream = at.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n")
}

/// `ERROR_INVALID_NAME`, `ERROR_NOT_SUPPORTED`: a disk without streams.
#[cfg(windows)]
fn is_unsupported(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(50 | 123))
}

#[cfg(not(any(target_os = "macos", windows)))]
fn put_mark(_at: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(not(any(target_os = "macos", windows)))]
fn is_unsupported(_e: &io::Error) -> bool {
    false
}

/// A file for a dialog: its text (`more`: how many bytes of it aren't shown), or that it is none.
pub(super) fn page(bytes: &[u8]) -> serde_json::Value {
    /// The most text one look brings.
    const PAGE: usize = 1024 * 1024;
    match std::str::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => {
            let mut end = text.len().min(PAGE);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            serde_json::json!({"text": &text[..end], "more": text.len() - end})
        }
        _ => serde_json::json!({"binary": true}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_windows_keeps_for_itself() {
        for name in [
            "CON",
            "con",
            "Nul.txt",
            "aux.tar.gz",
            "COM1",
            "com9.log",
            "LPT0",
            "COM²",
            "nul .md",
            "conin$",
            "PRN",
        ] {
            assert!(is_reserved(name), "{name}");
        }
        for name in [
            "console", "com", "COM10", "comma.md", "lpt", "null", "a.con", "",
        ] {
            assert!(!is_reserved(name), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_is_no_folder_and_a_stream_marks_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let (real, way) = (dir.path().join("real"), dir.path().join("way"));
        std::fs::create_dir(&real).unwrap();
        let mut run = std::process::Command::new("cmd");
        let run = run.args(["/C", "mklink", "/J"]).arg(&way).arg(&real);
        assert!(run.output().unwrap().status.success());
        assert!(is_folder(&real));
        assert!(!is_folder(&way));
        let file = real.join("a.txt");
        write_new(&file, b"x").unwrap();
        assert!(super::super::testing::is_marked(&file));
    }

    #[test]
    fn a_file_is_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.md");
        write_new(&file, b"first").unwrap();
        assert!(write_new(&file, b"second").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"first");
    }
}
