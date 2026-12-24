//! A folder that is held open, so that a change goes where it was meant to.
//!
//! Whoever can write into a project, a container that has nothing else for one, can put a link in the
//! place of a folder at any moment, also between a look and what follows from it. So Connect opens
//! the folder once and does everything through that: whatever comes to its path meanwhile, this is
//! still the same folder. What is inside is reached from it part by part, and never through a link.
//! And a file is opened once too: what was read is told by its number, and only that is deleted or
//! moved.
//!
//! Nothing else of the skills changes the disk in a project or in the user's home.
//!
//! On Windows, where the pages of plugins don't open yet, the same calls go by the path, and look at
//! each folder on the way right before: there a moment stays between the two.
use super::*;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::path::Component;

/// What the system tells a file or a folder by, whatever name it has. `None` on Windows.
pub(super) type Id = Option<(u64, u64)>;

/// What is at a path. A file or a folder is open; `None`: Connect may not open it.
pub(super) enum What {
    File(Option<File>),
    Folder(Option<Held>),
    /// Where it leads.
    Link(PathBuf),
    Other,
}

pub(super) struct Thing {
    pub what: What,
    pub id: Id,
}

enum Sort {
    File,
    Folder,
    Link,
    Other,
}

/// All paths are relative to it, and none leads out of it. With it goes how many folders it is below
/// the first one that was opened.
pub(super) struct Held(sys::Dir, usize);

/// Somebody can make folders in folders without an end. Connect goes no deeper than this.
const DEEPEST: usize = 32;

/// Before each single thing Connect does in a folder, with the name it is about. A test puts a link
/// in the way then.
#[cfg(not(test))]
fn before(_: &Held, _: &OsStr) {}

#[cfg(test)]
fn before(dir: &Held, name: &OsStr) {
    BEFORE.with_borrow_mut(|swap| swap.iter_mut().for_each(|swap| swap(dir, name)));
}

#[cfg(test)]
type Swap = Box<dyn FnMut(&Held, &OsStr)>;

#[cfg(test)]
thread_local! {
    pub(super) static BEFORE: std::cell::RefCell<Option<Swap>> =
        const { std::cell::RefCell::new(None) };
}

fn parts(path: &Path) -> impl Iterator<Item = io::Result<&OsStr>> {
    path.components().map(|part| match part {
        Component::Normal(name) => Ok(name),
        _ => Err(ErrorKind::InvalidInput.into()),
    })
}

/// `None` for what Connect may not open.
fn allowed<T>(opened: io::Result<T>) -> io::Result<Option<T>> {
    match opened {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Ok(None),
        opened => opened.map(Some),
    }
}

/// Whether the real path of a folder is the one that was chosen. Most Macs take a name in upper and
/// lower case, so a folder that is only spelled in another way since then is still the same one.
fn is_chosen(real: &Path, chosen: &Path) -> bool {
    #[cfg(target_os = "macos")]
    if let (Some(real), Some(chosen)) = (real.to_str(), chosen.to_str()) {
        return super::package::folded(real) == super::package::folded(chosen);
    }
    real == chosen
}

/// Fails when something else has this name by now.
fn same(dir: &Held, name: &OsStr, id: Id) -> io::Result<()> {
    before(dir, name);
    match sys::seen(&dir.0, name)?.1 == id {
        true => Ok(()),
        false => Err(io::Error::other("something else has this name by now")),
    }
}

impl Held {
    /// The folder at a path that had no link in it when it was chosen: when one is on the way now, it
    /// leads to another folder.
    pub(super) fn open(path: &Path) -> io::Result<Held> {
        let held = Held(sys::open(path)?, 0);
        match is_chosen(&dunce::canonicalize(path)?, path) {
            true => Ok(held),
            false => Err(ErrorKind::NotADirectory.into()),
        }
    }

    /// The folder that a path of the user's own leads to. `make`: with all that isn't there yet.
    pub(super) fn led_to(path: &Path, make: bool) -> io::Result<Held> {
        if make {
            std::fs::create_dir_all(path)?;
        }
        Held::open(&dunce::canonicalize(path)?)
    }

    pub(super) fn id(&self) -> Id {
        sys::id(&self.0)
    }

    fn enter(&self, name: &OsStr) -> io::Result<Held> {
        if self.1 == DEEPEST {
            return Err(ErrorKind::PermissionDenied.into());
        }
        before(self, name);
        Ok(Held(sys::inside(&self.0, name)?, self.1 + 1))
    }

    pub(super) fn inside(&self, path: &Path) -> io::Result<Held> {
        self.walk(path, false)
    }

    /// The same, made where it isn't there.
    pub(super) fn made(&self, path: &Path) -> io::Result<Held> {
        self.walk(path, true)
    }

    fn walk(&self, path: &Path, make: bool) -> io::Result<Held> {
        let mut at: Option<Held> = None;
        for part in parts(path) {
            let (dir, name) = (at.as_ref().unwrap_or(self), part?);
            if make {
                before(dir, name);
                match sys::make(&dir.0, name) {
                    Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e),
                    _ => {}
                }
            }
            let next = dir.enter(name)?;
            at = Some(next);
        }
        at.ok_or_else(|| ErrorKind::InvalidInput.into())
    }

    /// Makes the folders above this path that aren't there.
    pub(super) fn room_for(&self, path: &Path) -> io::Result<()> {
        match path.parent().filter(|up| !up.as_os_str().is_empty()) {
            Some(up) => self.made(up).map(drop),
            None => Ok(()),
        }
    }

    /// Does `work` with the folder that holds what is at this path, and its name there.
    fn at<T>(
        &self,
        path: &Path,
        work: impl FnOnce(&Held, &OsStr) -> io::Result<T>,
    ) -> io::Result<T> {
        let none = || Err(ErrorKind::InvalidInput.into());
        let name = parts(path).last().unwrap_or_else(none)?;
        let up = path.parent().filter(|up| !up.as_os_str().is_empty());
        let holder = up.map(|up| self.inside(up)).transpose()?;
        let holder = holder.as_ref().unwrap_or(self);
        before(holder, name);
        work(holder, name)
    }

    /// A new folder.
    pub(super) fn make(&self, path: &Path) -> io::Result<Held> {
        self.at(path, |dir, name| {
            sys::make(&dir.0, name)?;
            dir.enter(name)
        })
    }

    /// The names of all that is in it, in one order on every disk.
    pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
        before(self, OsStr::new(""));
        let mut names = sys::names(&self.0)?;
        names.sort();
        Ok(names)
    }

    pub(super) fn look(&self, path: &Path) -> io::Result<Thing> {
        self.at(path, |dir, name| {
            let (sort, seen) = sys::seen(&dir.0, name)?;
            // Another one can have come there just now: what is open counts.
            let (what, id) = match sort {
                Sort::File => {
                    before(dir, name);
                    let file = allowed(sys::read(&dir.0, name))?;
                    let id = file.as_ref().map(sys::id);
                    (What::File(file), id)
                }
                Sort::Folder => {
                    let folder = allowed(dir.enter(name))?;
                    let id = folder.as_ref().map(Held::id);
                    (What::Folder(folder), id)
                }
                Sort::Link => {
                    before(dir, name);
                    (What::Link(sys::leads(&dir.0, name)?), None)
                }
                Sort::Other => (What::Other, None),
            };
            let id = id.unwrap_or(seen);
            Ok(Thing { what, id })
        })
    }

    /// Whether a folder is there, one that Connect may not open too.
    pub(super) fn has_folder(&self, path: &Path) -> bool {
        let seen = self.at(path, |dir, name| sys::seen(&dir.0, name));
        seen.is_ok_and(|(sort, _)| matches!(sort, Sort::Folder))
    }

    /// Whether nothing has this name. When that can't be told, somebody's file can have it.
    pub(super) fn is_free(&self, path: &Path) -> io::Result<bool> {
        match self.at(path, |dir, name| sys::seen(&dir.0, name)) {
            Ok(_) => Ok(false),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(true),
            Err(e) => Err(e),
        }
    }

    /// Writes a file by somebody else, where none is yet. Nobody may run it, as with every file made
    /// without saying so.
    pub(super) fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.at(path, |dir, name| {
            let mut file = sys::create(&dir.0, name)?;
            file.write_all(bytes)?;
            before(dir, name);
            sys::mark(&dir.0, name, &file)
        })
    }

    /// Writes a copy of this file, where none is yet.
    pub(super) fn copy(&self, path: &Path, mut file: &File) -> io::Result<()> {
        self.at(path, |dir, name| {
            let seen = file.metadata()?;
            let mut copy = sys::create(&dir.0, name)?;
            io::copy(&mut file, &mut copy)?;
            before(dir, name);
            sys::mark(&dir.0, name, &copy)?;
            // A long file is told by its size and its date (`print`). On Windows the mark is written
            // into the file, so the date comes last.
            let _ = seen.modified().and_then(|date| copy.set_modified(date));
            copy.set_permissions(seen.permissions())
        })
    }

    /// Makes `path` the same as the path `there` of another folder, which stays. A file is the same
    /// one under a second name, so that not even a word is lost that goes into it while the folders
    /// change; where a disk can't do that, a copy.
    pub(super) fn also(&self, path: &Path, from: &Held, there: &Path) -> io::Result<()> {
        let it = from.look(there)?;
        match it.what {
            What::Folder(Some(folder)) => {
                let here = self.make(path)?;
                for name in folder.names()? {
                    let name = Path::new(&name);
                    here.also(name, &folder, name)?;
                }
                before(&here, OsStr::new(""));
                sys::rights(&here.0, &folder.0)
            }
            What::Link(leads) => from.at(there, |dir, name| {
                self.at(path, |to, new| sys::link(&dir.0, name, &leads, &to.0, new))
            }),
            What::File(Some(file)) => {
                let twin = self.twin(path, from, there, it.id);
                twin.or_else(|_| self.copy(path, &file))
            }
            // Of a folder there is no second name: this fails.
            _ => self.twin(path, from, there, it.id),
        }
    }

    fn twin(&self, path: &Path, from: &Held, there: &Path, id: Id) -> io::Result<()> {
        from.at(there, |dir, name| {
            self.at(path, |to, new| {
                same(dir, name, id)?;
                before(dir, name);
                before(to, new);
                sys::twin(&dir.0, name, &to.0, new)
            })
        })
    }

    /// Moves what has this number to where nothing is.
    pub(super) fn rename(&self, path: &Path, id: Id, to: &Held, there: &Path) -> io::Result<()> {
        self.at(path, |dir, name| {
            to.at(there, |to, new| {
                same(dir, name, id)?;
                before(dir, name);
                before(to, new);
                sys::rename(&dir.0, name, &to.0, new)
            })
        })
    }

    /// Deletes what has this number: a file, or a link itself.
    pub(super) fn remove(&self, path: &Path, id: Id) -> io::Result<()> {
        self.at(path, |dir, name| {
            same(dir, name, id)?;
            before(dir, name);
            sys::remove(&dir.0, name)
        })
    }

    /// Removes a folder with nothing in it.
    pub(super) fn remove_folder(&self, path: &Path) -> io::Result<()> {
        self.at(path, |dir, name| sys::remove_folder(&dir.0, name))
    }
}

/// One thing each, on what has a name in an open folder.
#[cfg(unix)]
mod sys {
    use super::{Id, Sort};
    use rustix::fs::{self as at, AtFlags, FileType, Mode, OFlags, RenameFlags};
    use rustix::io::Errno;
    use std::ffi::{OsStr, OsString};
    use std::fs::File;
    use std::io::{self, ErrorKind};
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    pub(super) type Dir = File;

    const ITSELF: OFlags = OFlags::NOFOLLOW.union(OFlags::CLOEXEC);
    const FOLDER: OFlags = OFlags::RDONLY.union(OFlags::DIRECTORY).union(ITSELF);
    /// A pipe that somebody puts there holds nobody up.
    const READ: OFlags = OFlags::RDONLY.union(OFlags::NONBLOCK).union(ITSELF);
    const NEW: OFlags = OFlags::WRONLY
        .union(OFlags::CREATE)
        .union(OFlags::EXCL)
        .union(ITSELF);

    fn no_folder(e: Errno) -> io::Error {
        match e {
            Errno::LOOP => ErrorKind::NotADirectory.into(),
            e => e.into(),
        }
    }

    /// Fails when any part of the way is a link, from macOS 11 on.
    #[cfg(target_os = "macos")]
    const WAY: OFlags = OFlags::from_bits_retain(libc::O_NOFOLLOW_ANY as u32);
    #[cfg(not(target_os = "macos"))]
    const WAY: OFlags = OFlags::NOFOLLOW;

    pub(super) fn open(path: &Path) -> io::Result<Dir> {
        // The system takes only one of the two.
        let flags = FOLDER.difference(OFlags::NOFOLLOW).union(WAY);
        let dir = at::open(path, flags, Mode::empty()).map_err(no_folder)?;
        Ok(dir.into())
    }

    pub(super) fn inside(dir: &Dir, name: &OsStr) -> io::Result<Dir> {
        let dir = at::openat(dir, name, FOLDER, Mode::empty()).map_err(no_folder)?;
        Ok(dir.into())
    }

    pub(super) fn id(it: &File) -> Id {
        it.metadata().ok().map(|m| (m.dev(), m.ino()))
    }

    pub(super) fn seen(dir: &Dir, name: &OsStr) -> io::Result<(Sort, Id)> {
        let seen = at::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
        let sort = match FileType::from_raw_mode(seen.st_mode) {
            FileType::RegularFile => Sort::File,
            FileType::Directory => Sort::Folder,
            FileType::Symlink => Sort::Link,
            _ => Sort::Other,
        };
        // As `id` has them; how long they are is another thing on each system.
        #[allow(clippy::unnecessary_cast)]
        let id = (seen.st_dev as u64, seen.st_ino as u64);
        Ok((sort, Some(id)))
    }

    pub(super) fn names(dir: &Dir) -> io::Result<Vec<OsString>> {
        let mut all = Vec::new();
        for entry in at::Dir::read_from(dir)? {
            let name = entry?.file_name().to_bytes().to_vec();
            if name != b"." && name != b".." {
                all.push(OsString::from_vec(name));
            }
        }
        Ok(all)
    }

    pub(super) fn read(dir: &Dir, name: &OsStr) -> io::Result<File> {
        let file = File::from(at::openat(dir, name, READ, Mode::empty())?);
        match file.metadata()?.is_file() {
            true => Ok(file),
            false => Err(io::Error::other("not a file")),
        }
    }

    pub(super) fn leads(dir: &Dir, name: &OsStr) -> io::Result<PathBuf> {
        let leads = at::readlinkat(dir, name, Vec::<u8>::new())?;
        Ok(OsString::from_vec(leads.into_bytes()).into())
    }

    pub(super) fn make(dir: &Dir, name: &OsStr) -> io::Result<()> {
        at::mkdirat(dir, name, Mode::from_raw_mode(0o777)).map_err(io::Error::from)
    }

    pub(super) fn create(dir: &Dir, name: &OsStr) -> io::Result<File> {
        let file = at::openat(dir, name, NEW, Mode::from_raw_mode(0o666))?;
        Ok(file.into())
    }

    #[cfg(target_os = "macos")]
    pub(super) fn mark(_: &Dir, _: &OsStr, file: &File) -> io::Result<()> {
        use super::disk;
        let value = disk::quarantine();
        let flags = at::XattrFlags::empty();
        let done = at::fsetxattr(file, disk::QUARANTINE, value.as_bytes(), flags);
        disk::or_unmarked(done.map_err(io::Error::from))
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn mark(_: &Dir, _: &OsStr, _: &File) -> io::Result<()> {
        Ok(())
    }

    /// Gives one folder the rights of another.
    pub(super) fn rights(dir: &Dir, other: &Dir) -> io::Result<()> {
        dir.set_permissions(other.metadata()?.permissions())
    }

    pub(super) fn twin(dir: &Dir, name: &OsStr, to: &Dir, new: &OsStr) -> io::Result<()> {
        at::linkat(dir, name, to, new, AtFlags::empty()).map_err(io::Error::from)
    }

    /// Makes a link like the one at `name`, which leads to `leads`.
    pub(super) fn link(
        _dir: &Dir,
        _name: &OsStr,
        leads: &Path,
        to: &Dir,
        new: &OsStr,
    ) -> io::Result<()> {
        at::symlinkat(leads, to, new).map_err(io::Error::from)
    }

    /// Never over something that is there.
    pub(super) fn rename(dir: &Dir, name: &OsStr, to: &Dir, new: &OsStr) -> io::Result<()> {
        let done = match at::renameat_with(dir, name, to, new, RenameFlags::NOREPLACE) {
            // A disk that can't promise that: a look right before has to do.
            Err(Errno::NOTSUP | Errno::INVAL | Errno::NOSYS) => match seen(to, new) {
                Err(e) if e.kind() == ErrorKind::NotFound => at::renameat(dir, name, to, new),
                Err(e) => return Err(e),
                Ok(_) => Err(Errno::EXIST),
            },
            done => done,
        };
        done.map_err(io::Error::from)
    }

    pub(super) fn remove(dir: &Dir, name: &OsStr) -> io::Result<()> {
        at::unlinkat(dir, name, AtFlags::empty()).map_err(io::Error::from)
    }

    pub(super) fn remove_folder(dir: &Dir, name: &OsStr) -> io::Result<()> {
        at::unlinkat(dir, name, AtFlags::REMOVEDIR).map_err(io::Error::from)
    }
}

/// The same by the path, when each folder on the way is a real one just now.
#[cfg(not(unix))]
mod sys {
    use super::{disk, Id, Sort};
    use crate::plugins::tree::open_plain;
    use crate::storage::rename_folder;
    use std::ffi::{OsStr, OsString};
    use std::fs::{self, File};
    use std::io::{self, ErrorKind};
    use std::path::{Path, PathBuf};

    pub(super) struct Dir {
        at: PathBuf,
        /// From the one that was opened first.
        above: Vec<PathBuf>,
    }

    impl Dir {
        fn now(&self) -> io::Result<&Path> {
            for at in self.above.iter().chain([&self.at]) {
                if !at.symlink_metadata()?.is_dir() {
                    return Err(ErrorKind::NotADirectory.into());
                }
            }
            Ok(&self.at)
        }

        fn join(&self, name: &OsStr) -> io::Result<PathBuf> {
            Ok(self.now()?.join(name))
        }
    }

    fn opened(at: PathBuf, above: Vec<PathBuf>) -> io::Result<Dir> {
        let dir = Dir { at, above };
        fs::read_dir(dir.now()?).map(drop)?;
        Ok(dir)
    }

    pub(super) fn open(path: &Path) -> io::Result<Dir> {
        opened(path.into(), Vec::new())
    }

    pub(super) fn inside(dir: &Dir, name: &OsStr) -> io::Result<Dir> {
        let above = dir.above.iter().chain([&dir.at]).cloned();
        opened(dir.at.join(name), above.collect())
    }

    pub(super) fn id<T>(_: &T) -> Id {
        None
    }

    pub(super) fn seen(dir: &Dir, name: &OsStr) -> io::Result<(Sort, Id)> {
        let sort = match dir.join(name)?.symlink_metadata()?.file_type() {
            sort if sort.is_symlink() => Sort::Link,
            sort if sort.is_dir() => Sort::Folder,
            sort if sort.is_file() => Sort::File,
            _ => Sort::Other,
        };
        Ok((sort, None))
    }

    pub(super) fn names(dir: &Dir) -> io::Result<Vec<OsString>> {
        let all = fs::read_dir(dir.now()?)?;
        all.map(|entry| Ok(entry?.file_name())).collect()
    }

    pub(super) fn read(dir: &Dir, name: &OsStr) -> io::Result<File> {
        open_plain(&dir.join(name)?)
    }

    pub(super) fn leads(dir: &Dir, name: &OsStr) -> io::Result<PathBuf> {
        fs::read_link(dir.join(name)?)
    }

    pub(super) fn make(dir: &Dir, name: &OsStr) -> io::Result<()> {
        fs::create_dir(dir.join(name)?)
    }

    pub(super) fn create(dir: &Dir, name: &OsStr) -> io::Result<File> {
        disk::create(&dir.join(name)?)
    }

    pub(super) fn mark(dir: &Dir, name: &OsStr, _: &File) -> io::Result<()> {
        disk::mark(&dir.join(name)?)
    }

    pub(super) fn rights(dir: &Dir, other: &Dir) -> io::Result<()> {
        let rights = other.now()?.metadata()?.permissions();
        fs::set_permissions(dir.now()?, rights)
    }

    pub(super) fn twin(dir: &Dir, name: &OsStr, to: &Dir, new: &OsStr) -> io::Result<()> {
        fs::hard_link(dir.join(name)?, to.join(new)?)
    }

    pub(super) fn link(
        dir: &Dir,
        name: &OsStr,
        leads: &Path,
        to: &Dir,
        new: &OsStr,
    ) -> io::Result<()> {
        use std::os::windows::fs::{symlink_dir, symlink_file};
        match dir.join(name)?.metadata().is_ok_and(|m| m.is_dir()) {
            true => symlink_dir(leads, to.join(new)?),
            false => symlink_file(leads, to.join(new)?),
        }
    }

    pub(super) fn rename(dir: &Dir, name: &OsStr, to: &Dir, new: &OsStr) -> io::Result<()> {
        match seen(to, new) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                rename_folder(&dir.join(name)?, &to.join(new)?)
            }
            Err(e) => Err(e),
            Ok(_) => Err(ErrorKind::AlreadyExists.into()),
        }
    }

    pub(super) fn remove(dir: &Dir, name: &OsStr) -> io::Result<()> {
        fs::remove_file(dir.join(name)?)
    }

    pub(super) fn remove_folder(dir: &Dir, name: &OsStr) -> io::Result<()> {
        fs::remove_dir(dir.join(name)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A folder without a link on the way to it.
    fn temporary() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        (dir, root)
    }

    #[test]
    fn a_file_is_never_written_over() {
        let (_dir, root) = temporary();
        let held = Held::open(&root).unwrap();
        let file = Path::new("a.md");
        held.write(file, b"first").unwrap();
        assert!(held.write(file, b"second").is_err());
        let copy = File::open(root.join(file)).unwrap();
        assert!(held.copy(file, &copy).is_err());
        held.write(Path::new("c.md"), b"third").unwrap();
        let it = held.look(Path::new("c.md")).unwrap();
        let moved = held.rename(Path::new("c.md"), it.id, &held, file);
        assert_eq!(moved.unwrap_err().kind(), ErrorKind::AlreadyExists);
        assert!(held.is_free(Path::new("d.md")).unwrap());
        assert!(!held.is_free(file).unwrap());
        assert_eq!(fs::read(root.join(file)).unwrap(), b"first");
        #[cfg(any(target_os = "macos", windows))]
        {
            held.copy(Path::new("b.md"), &copy).unwrap();
            for name in ["a.md", "b.md"] {
                let file = root.join(name);
                assert!(super::super::super::testing::is_marked(&file), "{name}");
            }
        }
    }

    #[test]
    fn no_path_leads_out() {
        let (_dir, root) = temporary();
        fs::create_dir(root.join("in")).unwrap();
        fs::write(root.join("a.md"), "a").unwrap();
        let held = Held::open(&root.join("in")).unwrap();
        let whole = root.join("a.md");
        for path in ["", "..", "../a.md", "x/../../a.md", whole.to_str().unwrap()] {
            let path = Path::new(path);
            assert!(held.look(path).is_err(), "{path:?}");
            assert!(held.inside(path).is_err(), "{path:?}");
            assert!(held.made(path).is_err(), "{path:?}");
            assert!(held.write(path, b"x").is_err(), "{path:?}");
            assert!(held.remove(path, None).is_err(), "{path:?}");
        }
        assert_eq!(fs::read(whole).unwrap(), b"a");
    }

    #[test]
    fn a_folder_is_only_so_deep() {
        let (_dir, root) = temporary();
        let held = Held::open(&root).unwrap();
        let deep: PathBuf = std::iter::repeat_n("d", DEEPEST).collect();
        let deeper = deep.join("d");
        held.made(&deep).unwrap();
        fs::create_dir(root.join(&deeper)).unwrap();
        assert!(held.inside(&deeper).is_err());
        let it = held.look(&deeper).unwrap();
        assert!(matches!(it.what, What::Folder(None)));
    }

    /// The folder is the one that was opened, wherever it is by now, and what was looked at is what
    /// goes.
    #[cfg(unix)]
    #[test]
    fn another_one_with_the_same_name_is_another_one() {
        let (_dir, root) = temporary();
        let at = |path: &str| root.join(path);
        fs::create_dir_all(at("skill/docs")).unwrap();
        fs::create_dir(at("away")).unwrap();
        fs::write(at("skill/docs/a.md"), "a").unwrap();
        fs::write(at("away/a.md"), "a").unwrap();
        let held = Held::open(&at("skill")).unwrap();
        let file = Path::new("docs/a.md");
        let it = held.look(file).unwrap();
        // An editor writes the file anew.
        fs::write(at("skill/docs/new"), "a").unwrap();
        fs::rename(at("skill/docs/new"), at("skill/docs/a.md")).unwrap();
        assert!(held.remove(file, it.id).is_err());
        assert!(held.rename(file, it.id, &held, Path::new("b.md")).is_err());
        // Somebody puts links in the way.
        fs::rename(at("skill/docs"), at("skill/was")).unwrap();
        std::os::unix::fs::symlink(at("away"), at("skill/docs")).unwrap();
        fs::rename(at("skill"), at("moved")).unwrap();
        std::os::unix::fs::symlink(at("away"), at("skill")).unwrap();
        assert!(held.look(file).is_err());
        assert!(held.write(Path::new("docs/b.md"), b"b").is_err());
        assert!(held.made(Path::new("docs/deep")).is_err());
        assert!(matches!(
            held.look(Path::new("docs")).unwrap().what,
            What::Link(_)
        ));
        held.write(Path::new("here.md"), b"x").unwrap();
        assert!(at("moved/here.md").is_file());
        assert!(Held::open(&at("skill")).is_err());
        assert_eq!(fs::read_dir(at("away")).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_above_a_folder_leads_to_another_one() {
        let (_dir, root) = temporary();
        fs::create_dir_all(root.join("work/harbor")).unwrap();
        fs::create_dir_all(root.join("home/harbor")).unwrap();
        assert!(Held::open(&root.join("work/harbor")).is_ok());
        fs::rename(root.join("work"), root.join("was")).unwrap();
        std::os::unix::fs::symlink("home", root.join("work")).unwrap();
        assert!(Held::open(&root.join("work/harbor")).is_err());
        let led = Held::led_to(&root.join("work/harbor"), false).unwrap();
        let home = Held::open(&root.join("home/harbor")).unwrap();
        assert_eq!(led.id(), home.id());
    }

    /// Whatever changes a skill's folder goes through a folder that is held.
    #[test]
    fn nothing_else_here_changes_the_disk() {
        for (name, source) in [
            ("install.rs", include_str!("../install.rs")),
            ("change.rs", include_str!("change.rs")),
            ("loads.rs", include_str!("loads.rs")),
            ("package.rs", include_str!("package.rs")),
            ("place.rs", include_str!("place.rs")),
            ("record.rs", include_str!("record.rs")),
            ("takes.rs", include_str!("takes.rs")),
        ] {
            let own = source.split("#[cfg(test)]\nmod tests").next().unwrap();
            for way in [
                "fs::rename",
                "fs::remove_",
                "fs::create_dir",
                "fs::write",
                "fs::copy",
                "fs::hard_link",
                "fs::symlink(",
                "fs::set_permissions",
                "OpenOptions",
                "File::create",
                "disk::create",
                "disk::mark",
                "disk::write_into",
            ] {
                assert!(!own.contains(way), "{name} has {way}");
            }
        }
    }
}
