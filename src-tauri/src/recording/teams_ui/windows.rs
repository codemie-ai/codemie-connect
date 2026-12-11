//! Windows: Teams' window through UI Automation. Teams' WebView2 gives each element's HTML id as
//! its AutomationId and its classes as its ClassName. Elements are found with one search each
//! (Teams' provider walks its own tree) and re-read through a cache request: one cross-process
//! call per element. COM is joined once per thread (multithreaded apartment), never per query.
use super::{muted_from_label, tile_name, timer_text_s, CallWindow, TeamsUi, Tile, MUTE_ID};
use crate::commands::logger::write_line;
use windows::core::Result;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCacheRequest, IUIAutomationCondition,
    IUIAutomationElement, IUIAutomationElementArray, TreeScope_Children, TreeScope_Descendants,
    TreeScope_Subtree, UIA_AutomationIdPropertyId, UIA_ClassNamePropertyId,
    UIA_ControlTypePropertyId, UIA_MenuItemControlTypeId, UIA_NamePropertyId,
    UIA_ProcessIdPropertyId, UIA_TextControlTypeId, UIA_PROPERTY_ID,
};

/// Teams' executables (new Teams, classic Teams), lowercase.
const TEAMS: [&str; 2] = ["ms-teams.exe", "teams.exe"];
/// Per tile, the classes read: the tile and the elements inside it, this deep...
const TILE_DEPTH: usize = 3;
/// ...and this many.
const TILE_ELEMENTS: usize = 6;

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
    /// The class names of an element and everything inside it.
    classes: IUIAutomationCacheRequest,
}

impl Uia {
    fn new() -> Result<Uia> {
        // SAFETY: COM calls on a thread that joined the multithreaded apartment.
        unsafe {
            let auto: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let names = auto.CreateCacheRequest()?;
            names.AddProperty(UIA_NamePropertyId)?;
            let classes = auto.CreateCacheRequest()?;
            classes.AddProperty(UIA_ClassNamePropertyId)?;
            classes.SetTreeScope(TreeScope_Subtree)?;
            Ok(Uia {
                auto,
                names,
                classes,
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
}

/// Teams' window on this PC.
#[derive(Default)]
pub struct WinUi {
    uia: Option<Uia>,
    call: Option<Call>,
    said_label: bool,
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
        let uia = self.uia.as_ref()?;
        let pids = teams_pids();
        let windows = uia.windows(&pids);
        let mute_id = uia
            .equals(UIA_AutomationIdPropertyId, VARIANT::from(MUTE_ID))
            .ok()?;
        for window in &windows {
            // SAFETY: as in `Uia::new`.
            let found =
                unsafe { window.FindFirstBuildCache(TreeScope_Descendants, &mute_id, &uia.names) };
            let Ok(mute) = found else {
                continue;
            };
            let title = cached_name(window).filter(|t| !t.is_empty());
            self.call = Some(Call {
                window: window.clone(),
                mute,
                timer: uia.timer(window),
                tiles: uia.tiles(window).unwrap_or_default(),
                pids,
                windows: windows.len(),
            });
            return Some(CallWindow { title });
        }
        None
    }

    fn muted(&mut self) -> Option<bool> {
        let (uia, call) = (self.uia.as_ref()?, self.call.as_ref()?);
        // SAFETY: as in `Uia::new`.
        let fresh = unsafe { call.mute.BuildUpdatedCache(&uia.names) }.ok()?;
        let muted = muted_from_label(&cached_name(&fresh)?);
        if muted.is_some() && !self.said_label {
            self.said_label = true;
            write_line(
                "Recording: Teams' mute is followed by its English label (no language-neutral state found).",
                "info",
            );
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
        call.tiles = uia.tiles(&call.window)?;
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
        more
    }
}
