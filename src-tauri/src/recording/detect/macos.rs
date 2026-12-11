//! macOS (14.2+): Teams holds the microphone when one of its Core Audio process objects (bundle id
//! `com.microsoft.teams2` or `com.microsoft.teams`, or one of their helpers) runs audio input. Reading
//! the process object list and "running input" needs no permission. The list of Teams' objects is
//! kept [`LIST_FOR`] and the answer [`ANSWER_FOR`], process-wide, so every caller shares one query.
//! Called through the C API directly (two Core Audio and two Core Foundation functions).
use super::CallDetector;
use std::ffi::{c_char, c_void};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Teams' bundle ids; their helpers' ids extend them (`com.microsoft.teams2.helper…`).
const TEAMS: [&str; 2] = ["com.microsoft.teams2", "com.microsoft.teams"];
/// How long the list of Teams' process objects is kept.
const LIST_FOR: Duration = Duration::from_secs(2);
/// How long an answer is kept for the next caller.
const ANSWER_FOR: Duration = Duration::from_millis(750);

const fn four_cc(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}
const SYSTEM_OBJECT: u32 = 1;
const PROCESS_OBJECT_LIST: u32 = four_cc(b"prs#");
const PROCESS_BUNDLE_ID: u32 = four_cc(b"pbid");
const PROCESS_RUNNING_INPUT: u32 = four_cc(b"piri");
const SCOPE_GLOBAL: u32 = four_cc(b"glob");
const ELEMENT_MAIN: u32 = 0;
const UTF8: u32 = 0x0800_0100;

#[repr(C)]
struct Address {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectGetPropertyDataSize(
        id: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioObjectGetPropertyData(
        id: u32,
        address: *const Address,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringGetCString(s: *const c_void, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
    fn CFRelease(cf: *const c_void);
}

fn address(selector: u32) -> Address {
    Address {
        selector,
        scope: SCOPE_GLOBAL,
        element: ELEMENT_MAIN,
    }
}

/// A fixed-size property of object `id`.
fn get<T: Copy + Default>(id: u32, selector: u32) -> Option<T> {
    let mut value = T::default();
    let mut size = std::mem::size_of::<T>() as u32;
    // SAFETY: `value` is a `T` of `size` bytes that Core Audio writes at most `size` bytes into.
    let status = unsafe {
        AudioObjectGetPropertyData(
            id,
            &address(selector),
            0,
            std::ptr::null(),
            &mut size,
            (&mut value as *mut T).cast(),
        )
    };
    (status == 0 && size as usize == std::mem::size_of::<T>()).then_some(value)
}

/// Every Core Audio client process object.
fn process_objects() -> Vec<u32> {
    let addr = address(PROCESS_OBJECT_LIST);
    let mut size = 0u32;
    // SAFETY: Core Audio writes the list's byte size into `size`.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(SYSTEM_OBJECT, &addr, 0, std::ptr::null(), &mut size)
    };
    if status != 0 || size == 0 {
        return Vec::new();
    }
    let mut ids = vec![0u32; size as usize / std::mem::size_of::<u32>()];
    let mut size = (ids.len() * std::mem::size_of::<u32>()) as u32;
    // SAFETY: `ids` has room for `size` bytes; Core Audio says how many it wrote.
    let status = unsafe {
        AudioObjectGetPropertyData(
            SYSTEM_OBJECT,
            &addr,
            0,
            std::ptr::null(),
            &mut size,
            ids.as_mut_ptr().cast(),
        )
    };
    if status != 0 {
        return Vec::new();
    }
    ids.truncate(size as usize / std::mem::size_of::<u32>());
    ids
}

/// The bundle id of process object `id`, when it has one.
fn bundle_id(id: u32) -> Option<String> {
    let cf: usize = get(id, PROCESS_BUNDLE_ID)?;
    if cf == 0 {
        return None;
    }
    let cf = cf as *const c_void;
    let mut buf = [0 as c_char; 256];
    // SAFETY: `cf` is the CFString Core Audio returned (released here, as its docs ask); the
    // buffer's length is passed.
    let ok = unsafe {
        let ok = CFStringGetCString(cf, buf.as_mut_ptr(), buf.len() as isize, UTF8);
        CFRelease(cf);
        ok
    };
    if ok == 0 {
        return None;
    }
    // SAFETY: CFStringGetCString wrote a NUL-terminated string into `buf`.
    let s = unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) };
    Some(s.to_string_lossy().into_owned())
}

fn is_teams(bundle: &str) -> bool {
    TEAMS.iter().any(|t| {
        bundle == *t
            || bundle
                .strip_prefix(t)
                .is_some_and(|rest| rest.starts_with('.'))
    })
}

#[derive(Default)]
struct Shared {
    teams: Vec<u32>,
    listed: Option<Instant>,
    answer: Option<(Instant, bool)>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    teams: Vec::new(),
    listed: None,
    answer: None,
});

/// Lists Teams' process objects again once the list is [`LIST_FOR`] old.
fn list(s: &mut Shared, now: Instant) {
    if s.listed.is_none_or(|at| now.duration_since(at) >= LIST_FOR) {
        s.teams = process_objects()
            .into_iter()
            .filter(|&id| bundle_id(id).is_some_and(|b| is_teams(&b)))
            .collect();
        s.teams.sort_unstable();
        s.listed = Some(now);
    }
}

/// Teams' Core Audio process objects, sorted (the list shared with [`teams_mic`]).
pub fn teams_objects() -> Vec<u32> {
    let mut s = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    list(&mut s, Instant::now());
    s.teams.clone()
}

/// Whether one of Teams' processes runs audio input now (kept [`ANSWER_FOR`] for every caller).
pub fn teams_mic() -> bool {
    let mut s = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    if let Some((at, held)) = s.answer {
        if now.duration_since(at) < ANSWER_FOR {
            return held;
        }
    }
    list(&mut s, now);
    let held = s
        .teams
        .iter()
        .any(|&id| get::<u32>(id, PROCESS_RUNNING_INPUT).is_some_and(|v| v != 0));
    s.answer = Some((now, held));
    held
}

/// The detector the watcher uses: the shared query above.
pub struct MacDetector;

impl CallDetector for MacDetector {
    fn teams_mic(&mut self) -> bool {
        teams_mic()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teams_and_its_helpers_are_teams() {
        assert!(is_teams("com.microsoft.teams2"));
        assert!(is_teams("com.microsoft.teams2.helper.renderer"));
        assert!(is_teams("com.microsoft.teams"));
        assert!(!is_teams("com.microsoft.teamsfoo"));
        assert!(!is_teams("com.microsoft.Outlook"));
    }

    /// The real query on this Mac, once a second for a few seconds (no call needed: Teams
    /// answers `false` without one). Prints what it saw and what a query costs.
    /// `cargo test recording::detect::macos -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe_teams_mic_on_this_mac() {
        let objects = process_objects();
        let teams: Vec<(u32, String)> = objects
            .iter()
            .filter_map(|&id| bundle_id(id).map(|b| (id, b)))
            .filter(|(_, b)| is_teams(b))
            .collect();
        println!("{} process objects, Teams': {teams:?}", objects.len());
        for &id in &objects {
            if get::<u32>(id, PROCESS_RUNNING_INPUT).is_some_and(|v| v != 0) {
                println!("running input: {id} {:?}", bundle_id(id));
            }
        }
        for _ in 0..5 {
            *SHARED.lock().unwrap() = Shared::default();
            let at = Instant::now();
            let held = teams_mic();
            let full = at.elapsed();
            let at = Instant::now();
            let _ = teams_mic();
            let cached = at.elapsed();
            SHARED.lock().unwrap().answer = None;
            let at = Instant::now();
            let _ = teams_mic();
            let input = at.elapsed();
            println!(
                "teams_mic() = {held}; full query {full:?}, input only {input:?}, cached {cached:?}"
            );
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}
