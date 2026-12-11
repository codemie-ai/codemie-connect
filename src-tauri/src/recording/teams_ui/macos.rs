//! macOS: Teams' window through the Accessibility C API (ApplicationServices). Reading another
//! app's elements needs the Accessibility permission; without it nothing is found and the reader
//! goes on without (it never prompts). Teams' web view gives each element's HTML id
//! (`AXDOMIdentifier`) and classes (`AXDOMClassList`); `AXManualAccessibility` turns the tree on in
//! a Chromium-based build. One AX call waits at most [`AX_TIMEOUT_S`] for Teams, and one search
//! at most [`SEARCH_FOR`] (it ends early when the reader stops).
use super::{
    muted_from_label, tile_name, timer_text_s, CallWindow, Look, TeamsUi, Tile, Turns,
    ENGLISH_MUTE, MUTE_ID, SEARCH_CUT,
};
use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CStr};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Ref = *const c_void;

/// How long one AX call may wait for Teams (set for all of Connect's AX calls).
const AX_TIMEOUT_S: f32 = 0.25;
/// A search (all of `locate`'s, or a people read) stops after this long with what it found; what
/// it missed is searched again later.
const SEARCH_FOR: Duration = Duration::from_secs(1);
/// A window search reads at most this many elements...
const SEARCH_MAX: usize = 6_000;
/// ...this deep.
const DEPTH_MAX: usize = 60;
/// A people read searches the tiles' stage, at most this many elements.
const STAGE_MAX: usize = 1_500;
/// Per tile, the elements whose classes are read: the tile and those inside it, this deep...
const TILE_DEPTH: u8 = 3;
/// ...and this many (nearest first).
const TILE_ELEMENTS: usize = 6;
/// A dialog's subrole: Teams' share tray ("Share content") is one.
const DIALOG: &str = "AXApplicationDialog";
const UTF8: u32 = 0x0800_0100;
/// AX errors that mean "no such value" rather than "the element or Teams is gone".
const NO_VALUE: [i32; 2] = [-25212, -25205];

/// What a search reads of each element, in one call: indexes into [`NODE`].
const NODE: [&str; 7] = [
    "AXRole",
    "AXDOMIdentifier",
    "AXDOMClassList",
    "AXTitle",
    "AXDescription",
    "AXValue",
    "AXChildren",
];
const ROLE: usize = 0;
const ID: usize = 1;
const TITLE: usize = 3;
const DESCRIPTION: usize = 4;
const VALUE: usize = 5;
const CHILDREN: usize = 6;

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> u8;
    fn AXUIElementCreateApplication(pid: i32) -> Ref;
    fn AXUIElementCreateSystemWide() -> Ref;
    fn AXUIElementCopyAttributeValue(element: Ref, attribute: Ref, value: *mut Ref) -> i32;
    fn AXUIElementCopyMultipleAttributeValues(
        element: Ref,
        attributes: Ref,
        options: u32,
        values: *mut Ref,
    ) -> i32;
    fn AXUIElementSetAttributeValue(element: Ref, attribute: Ref, value: Ref) -> i32;
    fn AXUIElementSetMessagingTimeout(element: Ref, timeout: f32) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFBooleanTrue: Ref;
    static kCFTypeArrayCallBacks: [usize; 5];
    fn CFRelease(cf: Ref);
    fn CFRetain(cf: Ref) -> Ref;
    fn CFEqual(a: Ref, b: Ref) -> u8;
    fn CFGetTypeID(cf: Ref) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFArrayGetTypeID() -> usize;
    fn CFStringCreateWithBytes(
        alloc: Ref,
        bytes: *const u8,
        len: isize,
        encoding: u32,
        external: u8,
    ) -> Ref;
    fn CFStringGetLength(s: Ref) -> isize;
    fn CFStringGetCString(s: Ref, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFArrayCreate(alloc: Ref, values: *const Ref, count: isize, callbacks: *const c_void)
        -> Ref;
    fn CFArrayGetCount(array: Ref) -> isize;
    fn CFArrayGetValueAtIndex(array: Ref, index: isize) -> Ref;
}

/// An owned Core Foundation object (an AX element among them), released when dropped.
struct Cf(Ref);

impl Cf {
    /// Owns a +1 reference.
    fn take(r: Ref) -> Option<Cf> {
        (!r.is_null()).then_some(Cf(r))
    }

    /// Retains a reference borrowed from a container that is still held.
    fn retain(r: Ref) -> Option<Cf> {
        // SAFETY: `r` is a live CF object (checked non-null).
        (!r.is_null()).then(|| Cf(unsafe { CFRetain(r) }))
    }

    fn string(s: &str) -> Option<Cf> {
        // SAFETY: the bytes and their length are passed; Core Foundation copies them.
        Cf::take(unsafe { CFStringCreateWithBytes(null(), s.as_ptr(), s.len() as isize, UTF8, 0) })
    }

    fn array(items: &[Cf]) -> Option<Cf> {
        let refs: Vec<Ref> = items.iter().map(|c| c.0).collect();
        // SAFETY: `refs` holds live CF objects; the standard callbacks retain them.
        Cf::take(unsafe {
            CFArrayCreate(
                null(),
                refs.as_ptr(),
                refs.len() as isize,
                std::ptr::addr_of!(kCFTypeArrayCallBacks).cast(),
            )
        })
    }
}

impl Clone for Cf {
    fn clone(&self) -> Cf {
        // SAFETY: `self.0` is live while `self` is.
        Cf(unsafe { CFRetain(self.0) })
    }
}

impl Drop for Cf {
    fn drop(&mut self) {
        // SAFETY: `self` owns one reference.
        unsafe { CFRelease(self.0) }
    }
}

/// A CFString's text.
fn text(r: Ref) -> Option<String> {
    // SAFETY: `r` is checked to be a live CFString; the buffer's length is passed and CF writes a
    // NUL-terminated string into it (a UTF-16 unit is at most 3 UTF-8 bytes).
    unsafe {
        if r.is_null() || CFGetTypeID(r) != CFStringGetTypeID() {
            return None;
        }
        let mut buf = vec![0 as c_char; CFStringGetLength(r) as usize * 3 + 1];
        if CFStringGetCString(r, buf.as_mut_ptr(), buf.len() as isize, UTF8) == 0 {
            return None;
        }
        Some(CStr::from_ptr(buf.as_ptr()).to_string_lossy().into_owned())
    }
}

/// A CFArray's items, borrowed (valid while the array is held); none for anything else.
fn items(r: Ref) -> Vec<Ref> {
    // SAFETY: `r` is checked to be a live CFArray; indexes stay below its count.
    unsafe {
        if r.is_null() || CFGetTypeID(r) != CFArrayGetTypeID() {
            return Vec::new();
        }
        (0..CFArrayGetCount(r))
            .map(|i| CFArrayGetValueAtIndex(r, i))
            .collect()
    }
}

/// One attribute of `el`: `Ok(None)` when it has no such value, `Err` when the element is gone
/// or Teams didn't answer.
fn copy(el: &Cf, attr: &Cf) -> Result<Option<Cf>, i32> {
    let mut value: Ref = null();
    // SAFETY: `el` and `attr` are live; AX writes a +1 reference into `value` on success.
    let err = unsafe { AXUIElementCopyAttributeValue(el.0, attr.0, &mut value) };
    match err {
        0 => Ok(Cf::take(value)),
        e if NO_VALUE.contains(&e) => Ok(None),
        e => Err(e),
    }
}

/// Several attributes of `el` in one call: a CFArray in `attrs`' order (an error value stands
/// for a missing one).
fn copy_many(el: &Cf, attrs: &Cf) -> Option<Cf> {
    let mut values: Ref = null();
    // SAFETY: as in `copy`.
    let err = unsafe { AXUIElementCopyMultipleAttributeValues(el.0, attrs.0, 0, &mut values) };
    if err == 0 {
        Cf::take(values)
    } else {
        None
    }
}

/// The attribute names, made once.
struct Keys {
    windows: Cf,
    title: Cf,
    value: Cf,
    subrole: Cf,
    parent: Cf,
    focused: Cf,
    classes: Cf,
    manual: Cf,
    /// [`NODE`], as one array.
    node: Cf,
    /// The mute button's labels: title, description.
    labels: Cf,
}

impl Keys {
    fn new() -> Option<Keys> {
        let node: Option<Vec<Cf>> = NODE.iter().map(|k| Cf::string(k)).collect();
        Some(Keys {
            windows: Cf::string("AXWindows")?,
            title: Cf::string("AXTitle")?,
            value: Cf::string("AXValue")?,
            subrole: Cf::string("AXSubrole")?,
            parent: Cf::string("AXParent")?,
            focused: Cf::string("AXFocusedUIElement")?,
            classes: Cf::string("AXDOMClassList")?,
            manual: Cf::string("AXManualAccessibility")?,
            node: Cf::array(&node?)?,
            labels: Cf::array(&[Cf::string("AXTitle")?, Cf::string("AXDescription")?])?,
        })
    }
}

/// A tile: the person's name and the elements whose classes are read.
struct TileEls {
    name: String,
    els: Vec<Cf>,
}

#[derive(Default)]
struct Found {
    /// How many elements answered (none: the root is gone).
    read: usize,
    /// It stopped at its time or the reader's stop, before reading all.
    cut: bool,
    mute: Option<Cf>,
    timer: Option<Cf>,
    tiles: Vec<TileEls>,
    stage: Option<Cf>,
}

/// An element to read: (element, its parent's index, depth, (its tile, depth below the tile)).
type Next = (Cf, usize, usize, Option<(usize, u8)>);

/// A breadth-first read of a tree, one AX call per element, that can stop at a time and go on
/// where it stopped.
struct Search {
    found: Found,
    /// Each element read and its parent's index (for the tiles' stage).
    nodes: Vec<(Cf, usize)>,
    tile_at: Vec<usize>,
    queue: VecDeque<Next>,
}

impl Search {
    fn new(root: &Cf) -> Search {
        Search {
            found: Found::default(),
            nodes: Vec::new(),
            tile_at: Vec::new(),
            queue: VecDeque::from([(root.clone(), usize::MAX, 0, None)]),
        }
    }

    /// Reads on, at most `max` elements in all, until the tree is read (`true`), `until` or
    /// `stop`: the mute button and the call timer (with `controls`), and the tiles (menu items
    /// labelled with a name), each with its nearest elements inside.
    fn run(
        &mut self,
        keys: &Keys,
        max: usize,
        controls: bool,
        until: Instant,
        stop: &AtomicBool,
    ) -> bool {
        let (found, nodes, queue) = (&mut self.found, &mut self.nodes, &mut self.queue);
        while !queue.is_empty() {
            if Instant::now() >= until || stop.load(Relaxed) {
                return false;
            }
            let Some((el, parent, depth, mut tile)) = queue.pop_front() else {
                break;
            };
            let Some(answer) = copy_many(&el, &keys.node) else {
                continue;
            };
            let values = items(answer.0);
            let get = |i: usize| values.get(i).copied().unwrap_or(null());
            let role = text(get(ROLE));
            let at = nodes.len();
            if controls {
                if found.mute.is_none() && text(get(ID)).as_deref() == Some(MUTE_ID) {
                    found.mute = Some(el.clone());
                }
                if found.timer.is_none()
                    && role.as_deref() == Some("AXStaticText")
                    && text(get(VALUE)).is_some_and(|v| timer_text_s(&v).is_some())
                {
                    found.timer = Some(el.clone());
                }
            }
            if tile.is_none() && role.as_deref() == Some("AXMenuItem") {
                let label = [TITLE, DESCRIPTION, VALUE]
                    .iter()
                    .find_map(|&i| text(get(i)).filter(|s| !s.trim().is_empty()));
                if let Some(name) = label.as_deref().and_then(tile_name) {
                    found.tiles.push(TileEls {
                        name,
                        els: Vec::new(),
                    });
                    self.tile_at.push(at);
                    tile = Some((found.tiles.len() - 1, 0));
                }
            }
            if let Some((i, below)) = tile {
                let els = &mut found.tiles[i].els;
                if below <= TILE_DEPTH && els.len() < TILE_ELEMENTS {
                    els.push(el.clone());
                }
            }
            if depth < DEPTH_MAX {
                let inside = tile.map(|(i, below)| (i, below.saturating_add(1)));
                for child in items(get(CHILDREN)).into_iter().filter_map(Cf::retain) {
                    if nodes.len() + queue.len() + 1 >= max {
                        break;
                    }
                    queue.push_back((child, at, depth + 1, inside));
                }
            }
            nodes.push((el, parent));
        }
        true
    }

    /// What was found so far.
    fn found(&mut self, cut: bool) -> Found {
        Found {
            read: self.nodes.len(),
            cut,
            stage: stage(&self.tile_at, &self.nodes),
            ..std::mem::take(&mut self.found)
        }
    }
}

/// Reads `root`'s tree (see [`Search::run`]) in one go.
fn search(
    keys: &Keys,
    root: &Cf,
    max: usize,
    controls: bool,
    until: Instant,
    stop: &AtomicBool,
) -> Found {
    let mut search = Search::new(root);
    let done = search.run(keys, max, controls, until, stop);
    search.found(!done)
}

/// The tiles' nearest common ancestor; for one tile, its grandparent (where another would show).
fn stage(tiles: &[usize], nodes: &[(Cf, usize)]) -> Option<Cf> {
    let up = |mut i: usize| {
        let mut chain = Vec::new();
        while i != usize::MAX {
            chain.push(i);
            i = nodes[i].1;
        }
        chain
    };
    let mut common = up(*tiles.first()?);
    for &t in &tiles[1..] {
        let other = up(t);
        common.retain(|a| other.contains(a));
    }
    let at = if tiles.len() == 1 {
        common.get(2).or(common.last())
    } else {
        common.first()
    };
    at.map(|&i| nodes[i].0.clone())
}

/// Whether `el` or one of its nearest ancestors is a dialog.
fn in_dialog(keys: &Keys, el: &Cf) -> bool {
    let mut el = el.clone();
    for _ in 0..8 {
        let subrole = copy(&el, &keys.subrole).ok().flatten();
        if subrole.and_then(|s| text(s.0)).as_deref() == Some(DIALOG) {
            return true;
        }
        match copy(&el, &keys.parent) {
            Ok(Some(parent)) => el = parent,
            _ => return false,
        }
    }
    false
}

/// Teams' main process: the executable of a top-level `Microsoft Teams….app` bundle (new Teams
/// or classic), not one of its helpers.
fn teams_pid() -> Option<i32> {
    // SAFETY: libproc calls with buffers of the stated sizes.
    unsafe {
        let n = libc::proc_listallpids(std::ptr::null_mut(), 0);
        if n <= 0 {
            return None;
        }
        let mut pids = vec![0i32; n as usize + 64];
        let n = libc::proc_listallpids(
            pids.as_mut_ptr().cast(),
            (pids.len() * std::mem::size_of::<i32>()) as i32,
        );
        pids.truncate(n.max(0) as usize);
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        pids.into_iter().find(|&pid| {
            let len = libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32);
            len > 0 && is_teams_app(&String::from_utf8_lossy(&path[..len as usize]))
        })
    }
}

fn is_teams_app(exe: &str) -> bool {
    exe.rsplit_once("/Contents/MacOS/")
        .is_some_and(|(bundle, _)| {
            let name = bundle.rsplit('/').next().unwrap_or_default();
            !bundle.contains(".app/")
                && name.starts_with("Microsoft Teams")
                && name.ends_with(".app")
        })
}

/// The call window's cached elements.
struct Call {
    mute: Cf,
    timer: Option<Cf>,
    tiles: Vec<TileEls>,
    /// Where people reads search: the tiles' stage, or the window.
    stage: Cf,
    /// How many windows Teams had at the last look (a new one: a share starting).
    windows: usize,
    /// Teams' focused element at the last look, and whether it was in a dialog.
    focused: Option<Cf>,
    in_dialog: bool,
    /// The tiles are as `locate` just found them: the next people read needs no search.
    fresh: bool,
}

/// Teams' window on this Mac.
pub struct MacUi {
    keys: Option<Keys>,
    app: Option<(i32, Cf)>,
    call: Option<Call>,
    /// For the reader to log (once a call).
    notes: Vec<&'static str>,
    stop: Arc<AtomicBool>,
    /// Which window `locate` searches first, and the searches it cut short.
    turns: Turns<Cf, Search>,
}

// SAFETY: Core Foundation objects are reference-counted thread-safely and AX calls may be made
// from any thread; a `MacUi` is used by one thread at a time (the reader's).
unsafe impl Send for MacUi {}

impl Default for MacUi {
    fn default() -> MacUi {
        // SAFETY: the system-wide element is created, given Connect's AX timeout, and released.
        unsafe {
            if let Some(all) = Cf::take(AXUIElementCreateSystemWide()) {
                AXUIElementSetMessagingTimeout(all.0, AX_TIMEOUT_S);
            }
        }
        MacUi {
            keys: Keys::new(),
            app: None,
            call: None,
            notes: Vec::new(),
            stop: Arc::default(),
            turns: Turns::default(),
        }
    }
}

impl TeamsUi for MacUi {
    fn locate(&mut self) -> Option<CallWindow> {
        self.call = None;
        // SAFETY: a plain query of this process's Accessibility permission (no prompt).
        if unsafe { AXIsProcessTrusted() } == 0 {
            self.notes.push(
                "Recording: Connect has no Accessibility permission, so Teams' window isn't read.",
            );
            return None;
        }
        let keys = self.keys.as_ref()?;
        let pid = teams_pid()?;
        if self.app.as_ref().is_none_or(|(p, _)| *p != pid) {
            // SAFETY: an element for Teams' process; the attribute set is a plain AX call.
            let app = Cf::take(unsafe { AXUIElementCreateApplication(pid) })?;
            unsafe { AXUIElementSetAttributeValue(app.0, keys.manual.0, kCFBooleanTrue) };
            self.app = Some((pid, app));
        }
        let app = &self.app.as_ref()?.1;
        let windows = copy(app, &keys.windows).ok()??;
        let windows: Vec<Cf> = items(windows.0)
            .into_iter()
            .filter_map(Cf::retain)
            .collect();
        // One second for all the windows, each first in its turn; a cut search goes on later.
        let until = Instant::now() + SEARCH_FOR;
        let (stop, notes) = (&self.stop, &mut self.notes);
        let (window, found) = self.turns.find(
            &windows,
            // SAFETY: both are live AX elements; CFEqual compares them without asking Teams.
            |a, b| unsafe { CFEqual(a.0, b.0) } != 0,
            Search::new,
            |window, search| {
                let done = search.run(keys, SEARCH_MAX, true, until, stop);
                if !done {
                    notes.push(SEARCH_CUT);
                }
                match (search.found.mute.is_some(), done) {
                    (true, _) => Look::Found((window.clone(), search.found(!done))),
                    (false, true) => Look::NotHere,
                    (false, false) => Look::Paused,
                }
            },
        )?;
        let mute = found.mute?;
        let title = copy(&window, &keys.title)
            .ok()
            .flatten()
            .and_then(|t| text(t.0))
            .filter(|t| !t.is_empty());
        self.call = Some(Call {
            mute,
            timer: found.timer,
            fresh: !found.cut && !found.tiles.is_empty(),
            tiles: found.tiles,
            stage: found.stage.unwrap_or_else(|| window.clone()),
            windows: windows.len(),
            focused: None,
            in_dialog: false,
        });
        Some(CallWindow { title })
    }

    fn muted(&mut self) -> Option<bool> {
        let keys = self.keys.as_ref()?;
        let values = copy_many(&self.call.as_ref()?.mute, &keys.labels)?;
        let muted = items(values.0)
            .into_iter()
            .find_map(|r| text(r).and_then(|label| muted_from_label(&label)));
        if muted.is_some() {
            self.notes.push(ENGLISH_MUTE);
        }
        muted
    }

    fn speaking(&mut self) -> Option<Vec<Tile>> {
        let keys = self.keys.as_ref()?;
        let mut tiles = Vec::new();
        for tile in &self.call.as_ref()?.tiles {
            let mut alive = false;
            let mut classes: Vec<String> = Vec::new();
            for el in &tile.els {
                let Ok(list) = copy(el, &keys.classes) else {
                    continue;
                };
                alive = true;
                for class in list.iter().flat_map(|l| items(l.0)).filter_map(text) {
                    if !classes.contains(&class) {
                        classes.push(class);
                    }
                }
            }
            if alive {
                tiles.push(Tile {
                    name: tile.name.clone(),
                    classes,
                });
            }
        }
        (!tiles.is_empty()).then_some(tiles)
    }

    fn people(&mut self) -> Option<Vec<String>> {
        let keys = self.keys.as_ref()?;
        let call = self.call.as_mut()?;
        if std::mem::take(&mut call.fresh) {
            return Some(call.tiles.iter().map(|t| t.name.clone()).collect());
        }
        let until = Instant::now() + SEARCH_FOR;
        let found = search(keys, &call.stage, STAGE_MAX, false, until, &self.stop);
        if found.read == 0 {
            return None;
        }
        let names = found.tiles.iter().map(|t| t.name.clone()).collect();
        if found.cut {
            self.notes.push(SEARCH_CUT);
        } else {
            call.tiles = found.tiles;
        }
        Some(names)
    }

    fn timer_s(&mut self) -> Option<u32> {
        let keys = self.keys.as_ref()?;
        let value = copy(self.call.as_ref()?.timer.as_ref()?, &keys.value).ok()??;
        timer_text_s(&text(value.0)?)
    }

    fn sharing(&mut self) -> bool {
        let (Some(keys), Some((_, app)), Some(call)) =
            (self.keys.as_ref(), self.app.as_ref(), self.call.as_mut())
        else {
            return false;
        };
        // A new window of Teams' (the share picker, the sharing toolbar).
        if let Ok(Some(windows)) = copy(app, &keys.windows) {
            let n = items(windows.0).len();
            let more = n > call.windows;
            call.windows = n;
            if more {
                return true;
            }
        }
        // The focus in a dialog (the share tray); its ancestors are read only when it moves.
        let Ok(Some(focused)) = copy(app, &keys.focused) else {
            call.focused = None;
            return false;
        };
        // SAFETY: both are live AX elements; CFEqual compares them without asking Teams.
        let same = call
            .focused
            .as_ref()
            .is_some_and(|f| unsafe { CFEqual(f.0, focused.0) } != 0);
        if !same {
            call.in_dialog = in_dialog(keys, &focused);
            call.focused = Some(focused);
        }
        call.in_dialog
    }

    fn notes(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.notes)
    }

    fn stop_with(&mut self, stop: Arc<AtomicBool>) {
        self.stop = stop;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn teams_main_bundles_are_teams() {
        assert!(is_teams_app(
            "/Applications/Microsoft Teams.app/Contents/MacOS/MSTeams"
        ));
        assert!(is_teams_app(
            "/Applications/Microsoft Teams classic.app/Contents/MacOS/Teams"
        ));
        assert!(!is_teams_app(
            "/Applications/Microsoft Teams.app/Contents/Helpers/Microsoft Teams WebView.app/Contents/MacOS/Microsoft Teams WebView"
        ));
        assert!(!is_teams_app(
            "/Applications/Microsoft Outlook.app/Contents/MacOS/Microsoft Outlook"
        ));
    }

    /// The reader on this Mac's Teams, never prompting: whether this process may read it
    /// (Accessibility), then each window's search and an attribute re-read, timed. No call is
    /// needed (without one no call window is found, and the searches are still timed).
    /// `cargo test recording::teams_ui::macos -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_teams_window_on_this_mac() {
        // SAFETY: a plain query, no prompt.
        if unsafe { AXIsProcessTrusted() } == 0 {
            println!("not trusted, skipped");
            return;
        }
        let pid = teams_pid();
        println!("Teams pid: {pid:?}");
        let mut ui = MacUi::default();
        let at = Instant::now();
        let window = ui.locate();
        println!("locate: {window:?} in {:?}", at.elapsed());
        let (Some(keys), Some((_, app))) = (ui.keys.as_ref(), ui.app.as_ref()) else {
            return;
        };
        let windows = copy(app, &keys.windows).ok().flatten();
        for w in windows
            .iter()
            .flat_map(|w| items(w.0))
            .filter_map(Cf::retain)
        {
            let at = Instant::now();
            let found = search(keys, &w, SEARCH_MAX, true, at + SEARCH_FOR, &ui.stop);
            let took = at.elapsed();
            let at = Instant::now();
            let title = copy(&w, &keys.title).ok().flatten().and_then(|t| text(t.0));
            let reread = at.elapsed();
            println!(
                "window {title:?}: search {took:?} over {} elements (cut {}, mute {}, timer {}, {} tiles); title re-read {reread:?}",
                found.read,
                found.cut,
                found.mute.is_some(),
                found.timer.is_some(),
                found.tiles.len()
            );
        }
        let at = Instant::now();
        let sharing = ui.sharing();
        println!("sharing() = {sharing} in {:?}", at.elapsed());
    }
}
