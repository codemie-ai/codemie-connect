//! Windows: Teams' window through UI Automation. Teams' WebView2 gives each element's HTML id as
//! its AutomationId and its classes as its ClassName. Elements are found with one search each
//! (Teams' provider walks its own tree) and re-read through a cache request: one cross-process
//! call per element. COM is joined once per thread (multithreaded apartment), never per query.
//! One call waits at most [`TRANSACTION_TIMEOUT_MS`] for Teams; `locate` stops looking after
//! [`SEARCH_FOR`], or when the reader stops.
use super::{
    muted_from_label, tile_name, timer_text_s, CallWindow, Look, TeamsUi, Tile, Turns,
    ENGLISH_MUTE, MUTE_ID, SEARCH_CUT,
};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{Interface, Result};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest,
    IUIAutomationCondition, IUIAutomationElement, IUIAutomationElementArray,
    IUIAutomationTreeWalker, TreeScope, TreeScope_Children, TreeScope_Descendants,
    TreeScope_Element, UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId,
    UIA_ControlTypePropertyId, UIA_IsDialogPropertyId, UIA_MenuItemControlTypeId,
    UIA_NamePropertyId, UIA_ProcessIdPropertyId, UIA_TextControlTypeId, UIA_PROPERTY_ID,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Teams' executables (new Teams, classic Teams), lowercase.
const TEAMS: [&str; 2] = ["ms-teams.exe", "teams.exe"];
/// Per tile, the classes read: the tile and its children (the cache request holds no deeper)...
const TILE_DEPTH: usize = 1;
/// ...and this many.
const TILE_ELEMENTS: usize = 6;
/// How long UI Automation waits for Teams to connect, and to answer one call (ms).
const CONNECTION_TIMEOUT_MS: u32 = 250;
const TRANSACTION_TIMEOUT_MS: u32 = 500;
/// `locate` looks this long at most; what it missed is found later.
const SEARCH_FOR: Duration = Duration::from_secs(1);
/// The focused element and this many ancestors are looked at for a dialog.
const DIALOG_DEPTH: usize = 8;

/// This thread's place in the multithreaded apartment, joined on first use and left when the
/// thread ends (after the reader, and its UI Automation objects, are gone).
struct Com(bool);

impl Com {
    fn join() -> Com {
        // SAFETY: joins this thread to the multithreaded apartment; balanced in `drop`.
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances this thread's successful `CoInitializeEx`.
            unsafe { CoUninitialize() }
        }
    }
}

thread_local! {
    static COM: Com = Com::join();
}

/// UI Automation and the cache requests, made once.
struct Uia {
    auto: IUIAutomation,
    /// An element's name.
    names: IUIAutomationCacheRequest,
    /// The class names of an element and its children.
    classes: IUIAutomationCacheRequest,
    /// Whether an element is a dialog (Windows 10 1809 and later).
    dialog: Option<IUIAutomationCacheRequest>,
    walker: IUIAutomationTreeWalker,
}

impl Uia {
    fn new() -> Result<Uia> {
        // SAFETY: COM calls on a thread that joined the multithreaded apartment.
        unsafe {
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            // A busy or hung Teams: calls give up rather than hold the reader (Windows 8.1+).
            if let Ok(auto2) = auto.cast::<IUIAutomation2>() {
                let _ = auto2.SetConnectionTimeout(CONNECTION_TIMEOUT_MS);
                let _ = auto2.SetTransactionTimeout(TRANSACTION_TIMEOUT_MS);
            }
            let names = auto.CreateCacheRequest()?;
            names.AddProperty(UIA_NamePropertyId)?;
            let classes = auto.CreateCacheRequest()?;
            classes.AddProperty(UIA_ClassNamePropertyId)?;
            classes.SetTreeScope(TreeScope(TreeScope_Element.0 | TreeScope_Children.0))?;
            let dialog = auto.CreateCacheRequest()?;
            let dialog = dialog
                .AddProperty(UIA_IsDialogPropertyId)
                .is_ok()
                .then_some(dialog);
            Ok(Uia {
                walker: auto.ControlViewWalker()?,
                auto,
                names,
                classes,
                dialog,
            })
        }
    }

    fn equals(&self, property: UIA_PROPERTY_ID, value: VARIANT) -> Result<IUIAutomationCondition> {
        // SAFETY: as in `new`.
        unsafe { self.auto.CreatePropertyCondition(property, &value) }
    }

    /// The top-level windows of processes `pids`.
    fn windows(&self, pids: &[u32]) -> Vec<IUIAutomationElement> {
        // SAFETY: as in `new`.
        let Ok(root) = (unsafe { self.auto.GetRootElement() }) else {
            return Vec::new();
        };
        pids.iter()
            .filter_map(|&pid| {
                let cond = self
                    .equals(UIA_ProcessIdPropertyId, VARIANT::from(pid as i32))
                    .ok()?;
                // SAFETY: as in `new`.
                unsafe { root.FindAllBuildCache(TreeScope_Children, &cond, &self.names) }.ok()
            })
            .flat_map(|all| elements(&all))
            .collect()
    }

    /// The tiles under `scope`: menu items labelled with a name. `None`: `scope` is gone.
    fn tiles(&self, scope: &IUIAutomationElement) -> Option<Vec<(String, IUIAutomationElement)>> {
        let cond = self
            .equals(
                UIA_ControlTypePropertyId,
                VARIANT::from(UIA_MenuItemControlTypeId.0),
            )
            .ok()?;
        // SAFETY: as in `new`.
        let all =
            unsafe { scope.FindAllBuildCache(TreeScope_Descendants, &cond, &self.names) }.ok()?;
        Some(
            elements(&all)
                .into_iter()
                .filter_map(|el| Some((tile_name(&cached_name(&el)?)?, el)))
                .collect(),
        )
    }

    /// Teams' call timer under `scope`: the text reading like one ("36:28").
    fn timer(&self, scope: &IUIAutomationElement) -> Option<IUIAutomationElement> {
        let cond = self
            .equals(
                UIA_ControlTypePropertyId,
                VARIANT::from(UIA_TextControlTypeId.0),
            )
            .ok()?;
        // SAFETY: as in `new`.
        let all =
            unsafe { scope.FindAllBuildCache(TreeScope_Descendants, &cond, &self.names) }.ok()?;
        elements(&all)
            .into_iter()
            .find(|el| cached_name(el).is_some_and(|n| timer_text_s(&n).is_some()))
    }

    /// Whether `el` (fetched with `dialog`) or one of its nearest ancestors below a top-level
    /// window is a dialog.
    fn in_dialog(&self, dialog: &IUIAutomationCacheRequest, mut el: IUIAutomationElement) -> bool {
        // SAFETY: as in `new`; `el` and its parents are fetched with `dialog`.
        unsafe {
            let Ok(root) = self.auto.GetRootElement() else {
                return false;
            };
            for _ in 0..DIALOG_DEPTH {
                let is = el.GetCachedPropertyValue(UIA_IsDialogPropertyId);
                if is.is_ok_and(|v| bool::try_from(&v) == Ok(true)) {
                    return true;
                }
                let Ok(parent) = self.walker.GetParentElementBuildCache(&el, dialog) else {
                    return false;
                };
                if self
                    .auto
                    .CompareElements(&parent, &root)
                    .is_ok_and(|top| top.as_bool())
                {
                    return false;
                }
                el = parent;
            }
        }
        false
    }
}

fn elements(all: &IUIAutomationElementArray) -> Vec<IUIAutomationElement> {
    // SAFETY: indexes stay below the array's length.
    unsafe {
        let n = all.Length().unwrap_or(0);
        (0..n).filter_map(|i| all.GetElement(i).ok()).collect()
    }
}

fn cached_name(el: &IUIAutomationElement) -> Option<String> {
    // SAFETY: reads a property cached by the request the element was fetched with.
    unsafe { el.CachedName() }.ok().map(|n| n.to_string())
}

/// The class names of a fetched subtree (the cached children), nearest first.
fn classes(el: &IUIAutomationElement, depth: usize, out: &mut Vec<String>, left: &mut usize) {
    if *left == 0 {
        return;
    }
    *left -= 1;
    // SAFETY: cached reads of an element fetched with the class-names request.
    unsafe {
        if let Ok(names) = el.CachedClassName() {
            for class in names.to_string().split_whitespace() {
                if !out.iter().any(|c| c == class) {
                    out.push(class.to_string());
                }
            }
        }
        if depth >= TILE_DEPTH {
            return;
        }
        if let Ok(children) = el.GetCachedChildren() {
            for child in elements(&children) {
                classes(&child, depth + 1, out, left);
            }
        }
    }
}

/// The ids of Teams' running processes.
fn teams_pids() -> Vec<u32> {
    let mut pids = Vec::new();
    // SAFETY: a process snapshot walked with a correctly sized entry, then closed.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return pids;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut entry).is_ok();
        while more {
            let len = entry
                .szExeFile
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(entry.szExeFile.len());
            let exe = String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase();
            if TEAMS.contains(&exe.as_str()) {
                pids.push(entry.th32ProcessID);
            }
            more = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    pids
}

/// The call window's cached elements.
struct Call {
    window: IUIAutomationElement,
    mute: IUIAutomationElement,
    timer: Option<IUIAutomationElement>,
    tiles: Vec<(String, IUIAutomationElement)>,
    pids: Vec<u32>,
    /// How many windows Teams had at the last look (a new one: a share starting).
    windows: usize,
    /// Teams' focused element at the last look, and whether it was in a dialog.
    focused: Option<IUIAutomationElement>,
    in_dialog: bool,
    /// The tiles are as `locate` just found them: the next people read needs no search.
    fresh: bool,
}

/// Teams' window on this PC.
#[derive(Default)]
pub struct WinUi {
    uia: Option<Uia>,
    call: Option<Call>,
    /// For the reader to log (once a call).
    notes: Vec<&'static str>,
    stop: Arc<AtomicBool>,
    /// Which window `locate` searches first (one call each: nothing to go on with).
    turns: Turns<IUIAutomationElement, ()>,
}

// SAFETY: the UI Automation objects are made on first use by the thread that calls (the
// reader's), which joined the multithreaded apartment, where their pointers are free-threaded;
// one thread uses a `WinUi` at a time.
unsafe impl Send for WinUi {}

impl WinUi {
    /// Joins COM on this thread and makes UI Automation, once.
    fn ready(&mut self) -> bool {
        COM.with(|_| {});
        if self.uia.is_none() {
            self.uia = Uia::new().ok();
        }
        self.uia.is_some()
    }
}

impl TeamsUi for WinUi {
    fn locate(&mut self) -> Option<CallWindow> {
        self.call = None;
        if !self.ready() {
            return None;
        }
        let until = Instant::now() + SEARCH_FOR;
        let stop = &self.stop;
        let over = || Instant::now() >= until || stop.load(Relaxed);
        let uia = self.uia.as_ref()?;
        let pids = teams_pids();
        let windows = uia.windows(&pids);
        let mute_id = uia
            .equals(UIA_AutomationIdPropertyId, VARIANT::from(MUTE_ID))
            .ok()?;
        // One second for all the windows, each first in its turn.
        let mut cut = false;
        let found = self.turns.find(
            &windows,
            |_, _| false,
            |_| (),
            |window, ()| {
                if over() {
                    cut = true;
                    return Look::NotHere;
                }
                // SAFETY: as in `Uia::new`.
                let found = unsafe {
                    window.FindFirstBuildCache(TreeScope_Descendants, &mute_id, &uia.names)
                };
                found.map_or(Look::NotHere, |mute| Look::Found((window.clone(), mute)))
            },
        );
        let Some((window, mute)) = found else {
            if cut {
                self.notes.push(SEARCH_CUT);
            }
            return None;
        };
        let title = cached_name(&window).filter(|t| !t.is_empty());
        // The timer and the tiles while there's time (people reads find the tiles later).
        let timer = if over() {
            cut = true;
            None
        } else {
            uia.timer(&window)
        };
        let tiles = if over() {
            cut = true;
            None
        } else {
            uia.tiles(&window)
        };
        if cut {
            self.notes.push(SEARCH_CUT);
        }
        self.call = Some(Call {
            window,
            mute,
            timer,
            fresh: tiles.as_ref().is_some_and(|t| !t.is_empty()),
            tiles: tiles.unwrap_or_default(),
            pids,
            windows: windows.len(),
            focused: None,
            in_dialog: false,
        });
        Some(CallWindow { title })
    }

    fn muted(&mut self) -> Option<bool> {
        let (uia, call) = (self.uia.as_ref()?, self.call.as_ref()?);
        // SAFETY: as in `Uia::new`.
        let fresh = unsafe { call.mute.BuildUpdatedCache(&uia.names) }.ok()?;
        let muted = muted_from_label(&cached_name(&fresh)?);
        if muted.is_some() {
            self.notes.push(ENGLISH_MUTE);
        }
        muted
    }

    fn speaking(&mut self) -> Option<Vec<Tile>> {
        let (uia, call) = (self.uia.as_ref()?, self.call.as_ref()?);
        let tiles: Vec<Tile> = call
            .tiles
            .iter()
            .filter_map(|(name, el)| {
                // SAFETY: as in `Uia::new`.
                let fresh = unsafe { el.BuildUpdatedCache(&uia.classes) }.ok()?;
                let (mut found, mut left) = (Vec::new(), TILE_ELEMENTS);
                classes(&fresh, 0, &mut found, &mut left);
                Some(Tile {
                    name: name.clone(),
                    classes: found,
                })
            })
            .collect();
        (!tiles.is_empty()).then_some(tiles)
    }

    fn people(&mut self) -> Option<Vec<String>> {
        let (uia, call) = (self.uia.as_ref()?, self.call.as_mut()?);
        if !std::mem::take(&mut call.fresh) {
            call.tiles = uia.tiles(&call.window)?;
        }
        Some(call.tiles.iter().map(|(name, _)| name.clone()).collect())
    }

    fn timer_s(&mut self) -> Option<u32> {
        let (uia, call) = (self.uia.as_ref()?, self.call.as_ref()?);
        // SAFETY: as in `Uia::new`.
        let fresh = unsafe { call.timer.as_ref()?.BuildUpdatedCache(&uia.names) }.ok()?;
        timer_text_s(&cached_name(&fresh)?)
    }

    fn sharing(&mut self) -> bool {
        let (Some(uia), Some(call)) = (self.uia.as_ref(), self.call.as_mut()) else {
            return false;
        };
        // A new window of Teams' (the share picker, the sharing toolbar). Top-level windows are
        // listed by the system, not by Teams.
        let n = uia.windows(&call.pids).len();
        let more = n > call.windows;
        call.windows = n;
        if more {
            return true;
        }
        // The focus in a dialog in Teams' window (the share tray); its ancestors are read only
        // when it moves, and not at all while another app is in front.
        let mut front = 0u32;
        // SAFETY: plain queries of the foreground window and its process.
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut front)) };
        let Some(dialog) = uia.dialog.as_ref().filter(|_| call.pids.contains(&front)) else {
            (call.focused, call.in_dialog) = (None, false);
            return false;
        };
        // SAFETY: as in `Uia::new`.
        let Ok(focused) = (unsafe { uia.auto.GetFocusedElementBuildCache(dialog) }) else {
            (call.focused, call.in_dialog) = (None, false);
            return false;
        };
        let same = call.focused.as_ref().is_some_and(|before| {
            // SAFETY: as in `Uia::new`.
            unsafe { uia.auto.CompareElements(before, &focused) }.is_ok_and(|same| same.as_bool())
        });
        if !same {
            call.in_dialog = uia.in_dialog(dialog, focused.clone());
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
