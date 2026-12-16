//! What recording needs from the system (spec §12), for Settings › Recording and Health: the
//! microphone, System Audio Recording (the call's audio, macOS 14.2+) and Accessibility (the Teams
//! window reader). [`report`] never asks the person anything; [`request`] may show the system's
//! prompt. System Audio Recording has no status to read, and a refused tap still runs, giving
//! digital silence: it is confirmed only by sound, from a 1.5 s probe tap ([`request`]) or from a
//! recording's remote track ([`confirm_system_audio`]).
use serde::Serialize;
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Permission {
    /// `microphone`, `system_audio` or `accessibility`.
    pub id: &'static str,
    /// `granted`, `denied`, `not_asked`, `unknown` or `unsupported`.
    pub state: &'static str,
    /// How to fix it, when it isn't granted.
    pub fix: Option<String>,
}

pub const IDS: [&str; 3] = ["microphone", "system_audio", "accessibility"];

/// What is known of System Audio Recording.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // Only macOS probes the tap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Probe {
    /// Sound came through a tap.
    Granted,
    /// A tap ran but gave only silence: refused, or nothing was playing.
    Unconfirmed,
    /// A tap gave nothing at all.
    Denied,
}

static PROBED: Mutex<Option<Probe>> = Mutex::new(None);

/// What a probe tap that ran `cycles` IO cycles, with sound or not, says.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // Only macOS probes the tap.
pub(crate) fn probe_result(cycles: u64, heard: bool) -> Probe {
    match (cycles, heard) {
        (_, true) => Probe::Granted,
        (0, false) => Probe::Denied,
        _ => Probe::Unconfirmed,
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // Only macOS probes the tap.
pub(crate) fn probed() -> Option<Probe> {
    *PROBED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Saves a probe's result; silence doesn't undo sound heard before.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // Only macOS probes the tap.
fn set_probed(p: Probe) {
    let mut probed = PROBED.lock().unwrap_or_else(|e| e.into_inner());
    if !(p == Probe::Unconfirmed && *probed == Some(Probe::Granted)) {
        *probed = Some(p);
    }
}

/// Forgets sound heard before (a test starting from a probe that heard silence).
#[cfg(test)]
pub(crate) fn set_unconfirmed() {
    *PROBED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Probe::Unconfirmed);
}

/// A recording's remote track heard sound: System Audio Recording is granted.
pub(crate) fn confirm_system_audio() {
    *PROBED.lock().unwrap_or_else(|e| e.into_inner()) = Some(Probe::Granted);
}

fn permission(id: &'static str, state: &'static str, fix: Option<&str>) -> Permission {
    Permission {
        id,
        state,
        fix: fix.map(String::from),
    }
}

/// `major.minor` of a macOS version string ("14.2.1").
#[cfg_attr(not(target_os = "macos"), allow(dead_code))] // Only macOS probes the tap.
fn version(s: &str) -> Option<(u32, u32)> {
    let mut parts = s.trim().split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().map_or(Some(0), |p| p.parse().ok())?;
    Some((major, minor))
}

/// Process taps exist: macOS 14.2 or later (Connect itself runs from 10.15).
pub fn taps_supported() -> bool {
    #[cfg(target_os = "macos")]
    {
        let mut buf = [0u8; 32];
        let mut len = buf.len();
        // SAFETY: the kernel writes at most `len` bytes of the version string into `buf`.
        let r = unsafe {
            libc::sysctlbyname(
                c"kern.osproductversion".as_ptr(),
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        r == 0
            && std::str::from_utf8(&buf[..len.min(buf.len())])
                .ok()
                .and_then(|s| version(s.trim_end_matches('\0')))
                .is_some_and(|v| v >= (14, 2))
    }
    #[cfg(not(target_os = "macos"))]
    {
        cfg!(windows)
    }
}

/// Each permission recording needs, and how to fix the ones missing. Asks nothing.
pub fn report() -> Vec<Permission> {
    IDS.iter().map(|id| imp::state(id)).collect()
}

/// Asks for permission `id` (the system's prompt, or its settings page when it was refused).
pub fn request(id: &str) -> Result<(), String> {
    if !IDS.contains(&id) {
        return Err(format!("no permission {id}"));
    }
    imp::request(id)
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{
        permission, probe_result, probed, set_probed, taps_supported, Permission, Probe, IDS,
    };
    use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
    use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CFType};
    use std::ffi::c_void;
    use std::time::Duration;

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> u8;
        fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
        static kAXTrustedCheckOptionPrompt: *const c_void;
    }

    const MIC_FIX: &str =
        "Turn on CodeMie Connect in System Settings › Privacy & Security › Microphone.";
    const AUDIO_FIX: &str =
        "Turn on CodeMie Connect in System Settings › Privacy & Security › Screen & System Audio Recording, under System Audio Recording Only.";
    const AX_FIX: &str =
        "Turn on CodeMie Connect in System Settings › Privacy & Security › Accessibility.";

    pub fn state(id: &str) -> Permission {
        let id = IDS.into_iter().find(|i| *i == id).unwrap_or(IDS[0]);
        match id {
            "microphone" => {
                // SAFETY: reads the app's authorization for audio capture; asks nothing.
                let status = unsafe {
                    AVMediaTypeAudio.map(|t| AVCaptureDevice::authorizationStatusForMediaType(t))
                };
                match status {
                    Some(AVAuthorizationStatus::Authorized) => permission(id, "granted", None),
                    Some(AVAuthorizationStatus::NotDetermined) => permission(
                        id,
                        "not_asked",
                        Some("Connect asks when you set up recording."),
                    ),
                    _ => permission(id, "denied", Some(MIC_FIX)),
                }
            }
            "system_audio" if !taps_supported() => permission(
                id,
                "unsupported",
                Some("Recording needs macOS 14.2 or later."),
            ),
            "system_audio" => match probed() {
                Some(Probe::Granted) => permission(id, "granted", None),
                Some(Probe::Denied) => permission(id, "denied", Some(AUDIO_FIX)),
                Some(Probe::Unconfirmed) => permission(
                    id,
                    "unknown",
                    Some(
                        "Connect couldn't confirm it: the check heard nothing. If calls aren't recorded, turn on CodeMie Connect in System Settings › Privacy & Security › Screen & System Audio Recording, under System Audio Recording Only.",
                    ),
                ),
                None => permission(
                    id,
                    "unknown",
                    Some("Connect checks it when you set up recording."),
                ),
            },
            // SAFETY: reads whether the app is trusted for Accessibility; asks nothing.
            _ => match unsafe { AXIsProcessTrusted() } != 0 {
                true => permission(id, "granted", None),
                false => permission(id, "denied", Some(AX_FIX)),
            },
        }
    }

    pub fn request(id: &str) -> Result<(), String> {
        match id {
            "microphone" => {
                let done = block2::RcBlock::new(|_granted: objc2::runtime::Bool| {});
                // SAFETY: shows the system's microphone prompt once; the handler runs later on
                // another queue and does nothing.
                unsafe {
                    if let Some(t) = AVMediaTypeAudio {
                        AVCaptureDevice::requestAccessForMediaType_completionHandler(t, &done);
                    }
                }
                Ok(())
            }
            "system_audio" => {
                if !taps_supported() {
                    return Err("Recording needs macOS 14.2 or later.".into());
                }
                // A tap on every process for 1.5 s: macOS asks the first time. Only sound proves
                // the permission; a refused tap still runs, giving silence.
                let result = match crate::recording::capture::tap_macos::Tap::open_global(&[]) {
                    Ok(tap) => {
                        std::thread::sleep(Duration::from_millis(1_500));
                        let (cycles, heard) = tap.heard();
                        crate::recording::capture::note(&format!(
                            "System Audio Recording probe: {cycles} IO cycles, sound {heard}"
                        ));
                        probe_result(cycles, heard)
                    }
                    Err(e) => {
                        crate::recording::capture::note(&format!(
                            "System Audio Recording probe failed: {e}"
                        ));
                        Probe::Denied
                    }
                };
                set_probed(result);
                Ok(())
            }
            _ => {
                // SAFETY: the prompt option is a CFString constant of ApplicationServices; the
                // dictionary lives across the call.
                unsafe {
                    let key = &*kAXTrustedCheckOptionPrompt.cast::<CFString>();
                    let options = CFDictionary::<CFString, CFType>::from_slices(
                        &[key],
                        &[CFBoolean::new(true)],
                    );
                    AXIsProcessTrustedWithOptions(options.as_opaque() as *const _ as *const c_void);
                }
                Ok(())
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::{permission, Permission, IDS};
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    use winreg::RegKey;

    const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    const MIC_FIX: &str =
        "Turn on Microphone access, and Let desktop apps access your microphone, in Windows Settings › Privacy & security › Microphone.";

    /// A privacy switch: `Deny` when turned off.
    fn denied(root: &RegKey, path: &str) -> bool {
        root.open_subkey(path)
            .and_then(|k| k.get_value::<String, _>("Value"))
            .is_ok_and(|v| v.eq_ignore_ascii_case("Deny"))
    }

    pub fn state(id: &str) -> Permission {
        let id = IDS.into_iter().find(|i| *i == id).unwrap_or(IDS[0]);
        if id != "microphone" {
            // Loopback and UI Automation need no consent.
            return permission(id, "granted", None);
        }
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let machine = RegKey::predef(HKEY_LOCAL_MACHINE);
        let off = denied(&machine, STORE)
            || denied(&user, STORE)
            || denied(&user, &format!(r"{STORE}\NonPackaged"));
        if off {
            permission(id, "denied", Some(MIC_FIX))
        } else {
            permission(id, "granted", None)
        }
    }

    pub fn request(id: &str) -> Result<(), String> {
        if id != "microphone" {
            return Ok(());
        }
        std::process::Command::new("explorer.exe")
            .arg("ms-settings:privacy-microphone")
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Windows Settings didn't open: {e}"))
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    use super::{permission, Permission, IDS};

    pub fn state(id: &str) -> Permission {
        let id = IDS.into_iter().find(|i| *i == id).unwrap_or(IDS[0]);
        permission(id, "unsupported", Some("Recording needs macOS or Windows."))
    }

    pub fn request(_id: &str) -> Result<(), String> {
        Err("Recording needs macOS or Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taps_need_macos_14_2() {
        assert_eq!(version("14.2.1"), Some((14, 2)));
        assert_eq!(version("15.0"), Some((15, 0)));
        assert_eq!(version("26"), Some((26, 0)));
        assert!(version("14.1").unwrap() < (14, 2));
        assert!(version("10.15.7").unwrap() < (14, 2));
        assert_eq!(version("x"), None);
        assert!(request("camera").is_err());
    }

    /// A refused tap still runs, giving digital silence: only sound proves the permission.
    #[test]
    fn system_audio_is_granted_only_by_sound() {
        assert_eq!(probe_result(140, false), Probe::Unconfirmed);
        assert_eq!(probe_result(140, true), Probe::Granted);
        assert_eq!(probe_result(0, false), Probe::Denied);
    }
}
