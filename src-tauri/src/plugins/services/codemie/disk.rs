//! Files by somebody else on this computer: what they may be called, that none is written over
//! another or through a link, and the mark every one gets that it came from the internet.
use crate::plugins::services::lock;
use crate::storage::flush_file;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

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

/// A file itself. A link to one is none.
pub(super) fn is_file(at: &Path) -> bool {
    at.symlink_metadata().is_ok_and(|m| m.is_file())
}

/// Makes a file that isn't there yet. Nobody may run it, as with every file made without saying so.
pub(super) fn create(at: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create_new(true).open(at)
}

/// The same for the user alone: nobody else can open it.
pub(super) fn create_private(at: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(at)
}

/// The same rights, but nobody may run it.
#[cfg(unix)]
fn without_run(rights: &std::fs::Permissions) -> std::fs::Permissions {
    use std::os::unix::fs::PermissionsExt;
    std::fs::Permissions::from_mode(rights.mode() & !0o111)
}

/// Why a file couldn't be written over.
#[derive(Debug, Default)]
pub(super) struct Unwritten {
    /// What was in it couldn't be put back either, and is in this file.
    pub kept: Option<PathBuf>,
}

impl From<io::Error> for Unwritten {
    fn from(_: io::Error) -> Unwritten {
        Unwritten::default()
    }
}

/// Puts what is in `from` into the file at `to`, which can be there already, as one by somebody else.
/// Never through a link: what that leads to isn't what the user chose. One that is there stays the
/// same file, with its owner, its rights and access list, and its other names. Nobody may run it.
///
/// After a failure it has what it had, or a copy of that stays. If Connect is ended meanwhile, a part
/// of what came can be in it. What it had is then in a folder “CodeMie Connect …” among the system's
/// temporary files, for as long as the system keeps those. Connect doesn't look for it later.
pub(super) fn write_into(from: &Path, to: &Path) -> Result<(), Unwritten> {
    write_over(&mut File::open(from)?, to, &std::env::temp_dir())
}

/// Files are written one after the other. Of two at once over the same file, the second would take
/// what the first has written so far for what the user had there.
static WRITING: Mutex<()> = Mutex::new(());

/// The same; the copy lies in the folder `copies` meanwhile.
fn write_over(from: &mut impl Read, to: &Path, copies: &Path) -> Result<(), Unwritten> {
    let _only = lock(&WRITING);
    let mut file = match open_there(to) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut file = create(to)?;
            let done = mark(to).and_then(|()| fill(&mut file, from));
            if done.is_err() {
                let _ = std::fs::remove_file(to);
            }
            return Ok(done?);
        }
        Err(e) => return Err(e.into()),
    };
    let before = file.metadata()?.permissions();
    let copy = Copy::of(&mut file, to, copies)?;
    let done = (|| {
        mark(to)?;
        // One that somebody else may own, so its rights are left alone where they can stay.
        #[cfg(unix)]
        if without_run(&before) != before {
            file.set_permissions(without_run(&before))?;
        }
        fill(&mut file, from)
    })();
    if done.is_ok() {
        return Ok(());
    }
    let back = File::open(&copy.at).and_then(|mut kept| fill(&mut file, &mut kept));
    let _ = file.set_permissions(before);
    Err(Unwritten {
        kept: back.is_err().then(|| copy.stay()),
    })
}

/// Opens the file at `to` to write over it. A link isn't followed, and what was opened is looked at,
/// not the path before: something else can be there by then.
fn open_there(to: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    // `O_NONBLOCK`: a pipe holds nothing up.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        libc::O_NOFOLLOW | libc::O_NONBLOCK,
    );
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(
        &mut options,
        windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT,
    );
    let file = options.open(to)?;
    match file.metadata()?.is_file() {
        true => Ok(file),
        false => Err(io::Error::other("not a regular file")),
    }
}

/// Makes what is in `from` all that is in `file`.
fn fill(file: &mut File, from: &mut impl Read) -> io::Result<()> {
    file.set_len(0)?;
    file.rewind()?;
    io::copy(from, file)?;
    flush_file(file)
}

/// What was in a file that is written over, by the file's own name in a folder nobody else can open.
/// It goes when this is dropped.
struct Copy {
    at: PathBuf,
}

impl Copy {
    fn of(file: &mut File, name: &Path, copies: &Path) -> io::Result<Copy> {
        let id = uuid::Uuid::new_v4().simple();
        let folder = copies.join(format!("CodeMie Connect {id}"));
        #[cfg_attr(not(unix), allow(unused_mut))] // the mode is set on Unix only
        let mut new = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut new, 0o700);
        new.create(&folder)?;
        let copy = Copy {
            at: folder.join(name.file_name().unwrap_or_default()),
        };
        let mut kept = create_private(&copy.at)?;
        io::copy(file, &mut kept)?;
        flush_file(&kept)?;
        Ok(copy)
    }

    /// Leaves it there, and says where.
    fn stay(mut self) -> PathBuf {
        std::mem::take(&mut self.at)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        if let Some(folder) = self.at.parent() {
            let _ = std::fs::remove_file(&self.at);
            let _ = std::fs::remove_dir(folder);
        }
    }
}

/// Marks a file as one from the internet, so that the system asks before it runs it. On a disk that
/// keeps no such marks (some memory sticks and network folders) the file goes without.
pub(super) fn mark(at: &Path) -> io::Result<()> {
    or_unmarked(put_mark(at))
}

/// What came of a mark, when a disk that keeps none is no failure.
pub(super) fn or_unmarked(done: io::Result<()>) -> io::Result<()> {
    match done {
        Err(e) if is_unsupported(&e) => {
            log::info!("[codemie] this disk can't hold the mark of a download");
            Ok(())
        }
        done => done,
    }
}

#[cfg(target_os = "macos")]
pub(super) const QUARANTINE: &std::ffi::CStr = c"com.apple.quarantine";

/// Flags (a download, made by an app that marks its files), when, by whom, and an id.
#[cfg(target_os = "macos")]
pub(super) fn quarantine() -> String {
    let now = chrono::Utc::now().timestamp();
    let id = uuid::Uuid::new_v4().to_string().to_uppercase();
    format!("0081;{now:08x};CodeMie Connect;{id}")
}

#[cfg(target_os = "macos")]
fn put_mark(at: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(at.as_os_str().as_bytes())?;
    let value = quarantine();
    // SAFETY: both strings end with a zero and live until the call is over, and `value` is as long
    // as the call is told.
    let done = unsafe {
        let (from, options) = (value.as_ptr().cast(), libc::XATTR_NOFOLLOW);
        let name = QUARANTINE.as_ptr();
        libc::setxattr(path.as_ptr(), name, from, value.len(), 0, options)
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

    /// Gives some of a file, then does something and fails, as a full disk does.
    struct Breaks<F: FnMut()>(bool, F);

    impl<F: FnMut()> Read for Breaks<F> {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            if std::mem::replace(&mut self.0, true) {
                (self.1)();
                return Err(io::ErrorKind::StorageFull.into());
            }
            into[..4].copy_from_slice(b"new!");
            Ok(4)
        }
    }

    /// A folder with the user's file, and an empty one for copies.
    fn place(has: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let (to, copies) = (dir.path().join("tides.csv"), dir.path().join("copies"));
        std::fs::write(&to, has).unwrap();
        std::fs::create_dir(&copies).unwrap();
        (dir, to, copies)
    }

    /// The copies of the user's file in this folder.
    fn kept(copies: &Path) -> Vec<PathBuf> {
        let all = std::fs::read_dir(copies).unwrap().flatten();
        all.map(|folder| folder.path().join("tides.csv")).collect()
    }

    fn read(at: &Path) -> String {
        std::fs::read_to_string(at).unwrap()
    }

    #[cfg(unix)]
    fn mode(at: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(at).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    fn may(at: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(at, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_file_keeps_what_it_has_when_writing_over_it_fails() {
        let had = "the user's, and longer than what came";
        let (dir, to, copies) = place(had);
        #[cfg(unix)]
        may(&to, 0o754);
        let mut seen = 0;
        let mut breaks = Breaks(false, || seen = kept(&copies).len());
        let failed = write_over(&mut breaks, &to, &copies);
        assert!(failed.unwrap_err().kept.is_none());
        assert_eq!(seen, 1);
        assert_eq!(read(&to), had);
        #[cfg(unix)]
        assert_eq!(mode(&to), 0o754);
        // A new one goes again, and a copy is there no longer than it is needed.
        let new = dir.path().join("new.csv");
        assert!(write_over(&mut Breaks(false, || ()), &new, &copies).is_err());
        assert!(!new.exists());
        write_over(&mut &b"tides"[..], &to, &copies).unwrap();
        assert_eq!(read(&to), "tides");
        assert!(kept(&copies).is_empty());
    }

    /// Another program can put a link there between a look at the file and the open.
    #[cfg(unix)]
    #[test]
    fn a_link_that_takes_the_place_of_the_file_is_not_written_through() {
        use std::os::unix::fs::symlink;
        use std::sync::atomic::{AtomicBool, Ordering};
        let (dir, to, copies) = place("the user's");
        let (other, next) = (dir.path().join("other.csv"), dir.path().join("next"));
        std::fs::write(&other, "somebody's").unwrap();
        symlink(&other, &next).unwrap();
        assert!(write_over(&mut &b"tides"[..], &next, &copies).is_err());
        std::fs::remove_file(&next).unwrap();
        let is_done = AtomicBool::new(false);
        std::thread::scope(|all| {
            all.spawn(|| {
                while !is_done.load(Ordering::Relaxed) {
                    symlink(&other, &next).unwrap();
                    std::fs::rename(&next, &to).unwrap();
                    std::fs::write(&next, "the user's").unwrap();
                    std::fs::rename(&next, &to).unwrap();
                }
            });
            let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while std::time::Instant::now() < until && read(&other) == "somebody's" {
                let _ = write_over(&mut &b"tides"[..], &to, &copies);
            }
            is_done.store(true, Ordering::Relaxed);
        });
        assert_eq!(read(&other), "somebody's");
    }

    #[cfg(unix)]
    #[test]
    fn what_cannot_be_put_back_stays_in_its_copy() {
        let (_dir, to, copies) = place("the user's");
        may(&to, 0o644);
        // Only the user can read it, and it can't be read when it is needed.
        let shut = || {
            let copy = kept(&copies).remove(0);
            assert_eq!((mode(&copy), mode(copy.parent().unwrap())), (0o600, 0o700));
            may(&copy, 0);
        };
        let failed = write_over(&mut Breaks(false, shut), &to, &copies).unwrap_err();
        let copy = failed.kept.unwrap();
        assert_eq!(kept(&copies), std::slice::from_ref(&copy));
        may(&copy, 0o600);
        assert_eq!(read(&copy), "the user's");
    }

    #[test]
    fn without_a_copy_nothing_is_touched() {
        let (dir, to, _) = place("the user's");
        #[cfg(unix)]
        may(&to, 0o754);
        let nowhere = dir.path().join("nowhere");
        assert!(write_over(&mut &b"tides"[..], &to, &nowhere).is_err());
        assert_eq!(read(&to), "the user's");
        #[cfg(unix)]
        assert_eq!(mode(&to), 0o754);
    }

    /// Gives a file, and does something before its first piece.
    struct After<F: FnMut()>(&'static [u8], F);

    impl<F: FnMut()> Read for After<F> {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            (self.1)();
            self.0.read(into)
        }
    }

    #[test]
    fn two_files_for_one_place_are_written_one_after_the_other() {
        let (_dir, to, copies) = place("the user's");
        let (done, is_done) = std::sync::mpsc::channel();
        let (mut done, mut was_done) = (Some(done), false);
        std::thread::scope(|all| {
            let other = || {
                let Some(done) = done.take() else { return };
                let (to, copies) = (&to, &copies);
                all.spawn(move || {
                    write_over(&mut &b"the second"[..], to, copies).unwrap();
                    let _ = done.send(());
                });
                // Alone it takes a few milliseconds.
                let wait = std::time::Duration::from_millis(300);
                was_done = is_done.recv_timeout(wait).is_ok();
            };
            write_over(&mut After(b"first", other), &to, &copies).unwrap();
        });
        assert_eq!((read(&to).as_str(), was_done), ("the second", false));
        assert!(kept(&copies).is_empty());
    }

    /// The disk has lost what it was given. One that only knows no full flush is no such disk
    /// (`flush_file`).
    #[cfg(unix)]
    #[test]
    fn what_did_not_reach_the_disk_is_not_saved() {
        use crate::storage::FLUSH_FAILURE;
        let (_dir, to, copies) = place("the user's");
        // First the copy is flushed, then the file.
        for at in 0..2 {
            FLUSH_FAILURE.with(|f| f.set(Some((at, libc::EIO))));
            let done = write_over(&mut &b"tides"[..], &to, &copies);
            FLUSH_FAILURE.with(|f| f.set(None));
            assert!(done.unwrap_err().kept.is_none(), "{at}");
            assert_eq!(read(&to), "the user's");
            assert!(kept(&copies).is_empty());
        }
    }

    /// The file system of `/dev` knows only a plain flush, as that of a network folder can.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_disk_without_a_full_flush_can_be_written_to() {
        let there = File::open("/dev").unwrap();
        assert!(there.sync_all().is_err());
        flush_file(&there).unwrap();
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
        std::fs::write(&file, b"x").unwrap();
        mark(&file).unwrap();
        assert!(super::super::testing::is_marked(&file));
    }
}
