//! Files by somebody else on this computer: what they may be called, that none is written over
//! another or through a link, and the mark every one gets that it came from the internet.
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

/// The longest name Connect offers for a file, in bytes.
const NAME: usize = 200;

/// A character that shows nothing, or turns the words around it, so that a name can look like
/// another one: controls, all that Unicode calls default-ignorable or a format character, and signs
/// that fonts leave out. The window has the same list (`UNSEEN` in `codemie-text.js`).
pub(super) fn is_unseen(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{34f}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}'
            | '\u{890}' | '\u{891}' | '\u{8e2}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
            | '\u{ffa0}' | '\u{fff0}'..='\u{fffc}' | '\u{110b1}' | '\u{110bd}' | '\u{110cd}'
            | '\u{11d45}' | '\u{11d97}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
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
/// hides the file or its ending, or that a system can't store. Many spaces would push the ending out
/// of sight: one stays of them.
pub(super) fn clean_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let seen = last.chars().filter(|c| !is_unseen(*c));
    let mut plain = String::new();
    for c in seen {
        match c {
            c if c.is_whitespace() && plain.ends_with(' ') => {}
            c if c.is_whitespace() => plain.push(' '),
            ':' | '*' | '?' | '"' | '<' | '>' | '|' => plain.push('_'),
            c => plain.push(c),
        }
    }
    let bare = |text: &str| -> String {
        let text = text.trim_start_matches(|c: char| c == '.' || c.is_whitespace());
        text.trim_end_matches(|c: char| c == '.' || c.is_whitespace())
            .into()
    };
    let (stem, ending) = shorter(&bare(&plain), NAME);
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

/// Puts what is in `from` into the file at `to`, which can be there already, as one by somebody else.
/// Never through a link: what that leads to isn't what the user chose.
pub(super) fn write_into(from: &Path, to: &Path) -> io::Result<()> {
    let is_new = match to.symlink_metadata() {
        Ok(there) if there.is_file() => false,
        Ok(_) => return Err(io::ErrorKind::InvalidInput.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(e) => return Err(e),
    };
    let mut from = File::open(from)?;
    let mut file = match is_new {
        true => create(to)?,
        false => OpenOptions::new().write(true).open(to)?,
    };
    let done = (|| {
        mark(to)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = file.metadata()?.permissions().mode() & !0o111;
            file.set_permissions(std::fs::Permissions::from_mode(mode))?;
        }
        file.set_len(0)?;
        io::copy(&mut from, &mut file)?;
        file.sync_all()
    })();
    if done.is_err() && is_new {
        let _ = std::fs::remove_file(to);
    }
    done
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

/// What is to be said of a file by somebody else before its text. Text it always is: a shell or an
/// agent reads one with an odd byte in it too.
#[derive(Clone, Copy)]
pub(super) struct Looks {
    /// Bytes are in it that aren't text, or control characters: a program may read it in another
    /// way than a person.
    pub odd: bool,
    /// So many of them that it is probably a picture or a program.
    pub binary: bool,
}

impl Looks {
    pub(super) fn of(bytes: &[u8]) -> Looks {
        let is_odd = |c: &char| c.is_control() && !matches!(c, '\n' | '\r' | '\t');
        let chunks = bytes.utf8_chunks();
        let odd = chunks.map(|c| c.invalid().len() + c.valid().chars().filter(is_odd).count());
        let odd: usize = odd.sum();
        // Python begins a new line there, a shell doesn't.
        let mut pairs = bytes.windows(2);
        let bare = pairs.any(|w| w[0] == b'\r' && w[1] != b'\n') || bytes.ends_with(b"\r");
        Looks {
            odd: odd > 0 || bare,
            binary: odd * 10 > bytes.len() * 3,
        }
    }
}

/// The most bytes of a file that one look brings.
pub(super) const PAGE: usize = 1024 * 1024;

/// A page of a file for a dialog: its text from the byte `from` on.
pub(super) fn page(bytes: &[u8], from: u64) -> serde_json::Value {
    let start = usize::try_from(from).unwrap_or(usize::MAX);
    let rest = &bytes[start.min(bytes.len())..];
    page_of(rest, from, bytes.len() as u64, Looks::of(bytes))
}

/// The same of a file of `size` bytes, when only the bytes from there on are known, or some more of
/// them than a page has.
pub(super) fn page_of(rest: &[u8], from: u64, size: u64, looks: Looks) -> serde_json::Value {
    let mut end = rest.len().min(PAGE);
    // Not in the middle of a character: a first byte says how many belong to it.
    if end < rest.len() {
        let is_first = |back: &usize| rest[end - back] & 0xc0 != 0x80;
        if let Some(back) = (1..=3).find(is_first) {
            let long = rest[end - back].leading_ones() as usize;
            end -= if (2..=4).contains(&long) && long > back {
                back
            } else {
                0
            };
        }
    }
    let next = Some(from + end as u64).filter(|next| end > 0 && *next < size);
    serde_json::json!({
        "text": String::from_utf8_lossy(&rest[..end]),
        "from": from,
        "next": next,
        "size": size,
        "odd": looks.odd,
        "binary": looks.binary,
    })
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

    #[test]
    fn what_shows_nothing_is_unseen() {
        // By the ends of the ranges; a test of the window compares all of it.
        for c in [
            0xad, 0x34f, 0x61c, 0x115f, 0x1160, 0x17b4, 0x17b5, 0x180b, 0x180f, 0x200b, 0x200f,
            0x202a, 0x202e, 0x2060, 0x206f, 0x2800, 0x3164, 0xfe00, 0xfe0f, 0xfeff, 0xffa0, 0xfff0,
            0xfff8, 0xfffc, 0x600, 0x605, 0x6dd, 0x110b1, 0x11d45, 0x11d97, 0x1343f, 0x1bca0,
            0x1bca3, 0x1d173, 0x1d17a, 0xe0000, 0xe0100, 0xe01ef, 0xe0fff,
        ] {
            assert!(is_unseen(char::from_u32(c).unwrap()), "{c:x}");
        }
        for c in "a é ї 日 가 ᄀ ㅤ ﾡ ☀ ⠁ 𝅘𝅥"
            .chars()
            .filter(|c| *c != '\u{3164}')
        {
            assert!(!is_unseen(c), "{c:?}");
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
