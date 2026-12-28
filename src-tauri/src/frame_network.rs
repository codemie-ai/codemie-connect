//! What keeps the network closed to plugin frames. A frame's CSP, its sandbox and the navigation
//! guard hold back whatever loads something or leads somewhere. WebKit does a few things that none
//! of them is asked about, so this closes those in every webview the guard covers:
//!
//! 1. Peer connections: [`SCRIPT`] takes them away in every frame, a nested one too, before the
//!    frame's own scripts run. It runs in WebView2 as well.
//! 2. Connecting to a site, or looking up its name, ahead of a load, and a policy's reports:
//!    [`RULES`] refuse them to child frames.
//! 3. Connecting ahead of a click on a link: settings of WebKit's that aren't public API
//!    (`mac::ahead`).
//!
//! On Windows 1 is the same, and the browser has no network at all (`frame_webview2`).
//!
//! A frame gets its page only once this is done for its webview ([`closed`]). Until then, and for
//! good where it can't be done, the page stays shut and says why ([`shut_page`]). There is one
//! exception, [`may_open`]; what stays open with it is in the spec's risks
//! (docs/superpowers/specs/2026-12-23-codemie-plugin-design.md, "What is left to risk").
//!
//! The microphone and the camera need nothing here: a frame of another origin has neither unless
//! its `<iframe>` says so with `allow` (the default of Permissions Policy), and Connect's doesn't.
use crate::commands::logger::write_line;
use crate::frame_webview2;
use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;
use tauri::{Runtime, Webview};

/// Runs in every frame of every webview before the frame's own scripts.
pub const SCRIPT: &str = include_str!("frame_network.js");

/// What the guard puts into every frame: [`SCRIPT`].
pub fn script() -> &'static str {
    if frame_webview2::left_out("script") {
        "// left out"
    } else {
        SCRIPT
    }
}

/// Why a plugin's page stays shut, in the words its place in the window shows. They stand in a
/// quoted string of [`shut_page`]'s script.
pub type Why = &'static str;
pub const NOT_CLOSED: Why = "Connect couldn’t close the network to plugin pages, so they stay shut. Connect’s log says why.";
/// The first system whose WebKit has the settings `mac::ahead` needs.
#[cfg(any(target_os = "macos", test))]
const TOO_OLD: Why = "Plugin pages need macOS 13.3 or newer.";

/// The page a plugin's frame gets while the network isn't closed to it.
pub fn shut_page(why: &str) -> String {
    include_str!("frame_shut.html").replace("{why}", why)
}

/// WebKit's content rules: nothing over the web for a child frame. Connect's own page isn't one,
/// so `cargo tauri dev`, whose page comes over http, needs no exception.
#[cfg(any(target_os = "macos", test))]
const RULES: &str = r#"[
  {"trigger": {"url-filter": "^https?:", "load-context": ["child-frame"]}, "action": {"type": "block"}},
  {"trigger": {"url-filter": "^wss?:", "load-context": ["child-frame"]}, "action": {"type": "block"}}
]"#;

/// Whether the network is closed, or why not, by webview label; no entry while that is being done.
static CLOSED: Mutex<BTreeMap<String, Result<(), Why>>> = Mutex::new(BTreeMap::new());
static SETTLED: Condvar = Condvar::new();

/// How long a frame's page waits while nobody has said whether the network is closed. That takes
/// milliseconds, but on a computer that is busy starting much longer, and a page that was shut
/// stays shut: nothing opens it again. The window shows an empty page meanwhile.
const WAIT: Duration = Duration::from_secs(60);

/// Whether the network is closed to the frames of webview `label`, or why not. Waits while that is
/// being done, so never call it on the main thread, where WebKit does it.
pub fn closed(label: &str) -> Result<(), Why> {
    closed_within(label, WAIT).unwrap_or_else(|| {
        log(&format!(
            "a page stays shut in \"{label}\": after {} s nobody has said whether the network is closed",
            WAIT.as_secs()
        ));
        Err(NOT_CLOSED)
    })
}

/// `None` when nobody has said so within `wait`.
fn closed_within(label: &str, wait: Duration) -> Option<Result<(), Why>> {
    let closed = CLOSED.lock().unwrap_or_else(PoisonError::into_inner);
    let (closed, _) = SETTLED
        .wait_timeout_while(closed, wait, |closed| !closed.contains_key(label))
        .unwrap_or_else(PoisonError::into_inner);
    closed.get(label).copied()
}

/// Whether plugin pages open where WebKit has or lacks the settings for connecting ahead. Without
/// them they open only when the system's rules cover links and names, so that an update which
/// takes the settings away can't shut everybody's plugins; that is logged.
#[cfg(any(target_os = "macos", test))]
fn may_open(settings: bool, rules_cover_links: bool) -> bool {
    settings || rules_cover_links
}

/// In the session log, which a release build keeps too.
pub fn log(text: &str) {
    write_line(&format!("Plugin frames: {text}"), "stderr");
}

/// Notes whether the network is closed in webview `label`; `None`, that it is being closed.
pub fn settle(label: &str, is: Option<Result<(), Why>>) {
    let mut closed = CLOSED.lock().unwrap_or_else(PoisonError::into_inner);
    match is {
        Some(is) => closed.insert(label.to_string(), is),
        None => closed.remove(label),
    };
    SETTLED.notify_all();
}

/// Whether somebody has said so already.
#[cfg(any(windows, test))]
pub fn settled(label: &str) -> bool {
    let closed = CLOSED.lock().unwrap_or_else(PoisonError::into_inner);
    closed.contains_key(label)
}

/// Closes the network to the frames of a webview that was just made (the guard's
/// `on_webview_ready`). On Linux, where plugin pages don't open, only [`SCRIPT`] is there.
pub fn close<R: Runtime>(webview: Webview<R>) {
    let label = webview.label().to_string();
    // An earlier webview may have had this label (the meeting popup's).
    settle(&label, None);
    #[cfg(target_os = "macos")]
    mac::close(&webview, label);
    #[cfg(windows)]
    frame_webview2::attach(&webview, label);
}

/// The page of a webview has begun to load, so on Windows its browser can be asked whether the
/// network is closed.
pub fn page_started<R: Runtime>(webview: &Webview<R>) {
    #[cfg(windows)]
    frame_webview2::check(webview, webview.label().to_string());
    #[cfg(not(windows))]
    let _ = webview;
}

/// Lets `webview` connect ahead again, which the isolation smoke's control needs. Nothing else
/// may call it.
#[cfg(target_os = "macos")]
pub fn open_for_control(view: *mut std::ffi::c_void) -> Result<(), String> {
    // SAFETY: the smoke calls it inside `with_webview`, with that webview's WKWebView.
    unsafe { mac::ahead(&*view.cast(), true) }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::{log, may_open, settle, NOT_CLOSED, RULES, TOO_OLD};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Sel};
    use objc2::{available, class, msg_send, sel};
    use objc2_foundation::{ns_string, NSArray, NSString};
    use tauri::{Runtime, Webview};

    pub fn close<R: Runtime>(webview: &Webview<R>, label: String) {
        let of = label.clone();
        let asked = webview.with_webview(move |view| {
            // SAFETY: `with_webview` runs on the main thread with the live WKWebView and its
            // WKUserContentController.
            unsafe {
                let settings = ahead(&*view.inner().cast(), false);
                if let Err(e) = &settings {
                    log(&format!(
                        "this WebKit can't be kept from connecting ahead: {e}"
                    ));
                }
                // From this version on WebKit asks the rules about links and names too.
                if !may_open(settings.is_ok(), available!(macos = 15.4)) {
                    log(&format!("plugin pages stay shut in \"{of}\": {TOO_OLD}"));
                    return settle(&of, Some(Err(TOO_OLD)));
                }
                let controller = Retained::retain(view.controller().cast::<AnyObject>());
                add_rules(controller, move |made| {
                    if let Err(e) = &made {
                        log(&format!("plugin pages stay shut in \"{of}\": {e}"));
                    }
                    settle(&of, Some(made.map_err(|_| NOT_CLOSED)));
                });
            }
        });
        if let Err(e) = asked {
            log(&format!("plugin pages stay shut in \"{label}\": {e}"));
            settle(&label, Some(Err(NOT_CLOSED)));
        }
    }

    fn knows(object: &AnyObject, selector: Sel) -> bool {
        // SAFETY: every object answers `respondsToSelector:`.
        unsafe { msg_send![object, respondsToSelector: selector] }
    }

    /// Lets the frames of `view` connect and look up names ahead of a load or a click, or not:
    /// WebKit's settings, which aren't public API, so each selector is asked for first. `Err`
    /// says what this system's WebKit doesn't have.
    ///
    /// # Safety
    /// On the main thread, with a live WKWebView.
    pub unsafe fn ahead(view: &AnyObject, on: bool) -> Result<(), String> {
        let configuration: Retained<AnyObject> = msg_send![view, configuration];
        let settings: Retained<AnyObject> = msg_send![&configuration, preferences];
        // Names. WebKit goes by this or, on newer systems, by the rules.
        let names = knows(&settings, sel!(_setDNSPrefetchingEnabled:));
        if names {
            let _: () = msg_send![&settings, _setDNSPrefetchingEnabled: on];
        }
        let class: &AnyObject = class!(WKPreferences).as_ref();
        if !knows(class, sel!(_features)) || !knows(&settings, sel!(_setEnabled:forFeature:)) {
            return Err("no list of features".into());
        }
        let features: Retained<NSArray<AnyObject>> = msg_send![class, _features];
        let feature = features.to_vec().into_iter().find(|feature| {
            knows(feature, sel!(key)) && {
                let key: Option<Retained<NSString>> = msg_send![feature, key];
                key.is_some_and(|key| &*key == ns_string!("LinkPreconnect"))
            }
        });
        let Some(feature) = feature else {
            return Err("no LinkPreconnect".into());
        };
        let _: () = msg_send![&settings, _setEnabled: on, forFeature: &*feature];
        names.then_some(()).ok_or("no setting for names".into())
    }

    /// Makes [`RULES`] and adds them to a webview; `done` hears, on the main thread, that they
    /// are in force, or why not.
    ///
    /// # Safety
    /// On the main thread, with a WKUserContentController or none.
    unsafe fn add_rules(
        controller: Option<Retained<AnyObject>>,
        done: impl Fn(Result<(), String>) + 'static,
    ) {
        let store: Option<Retained<AnyObject>> =
            msg_send![class!(WKContentRuleListStore), defaultStore];
        let (Some(controller), Some(store)) = (controller, store) else {
            return done(Err("WebKit gave no place for content rules".into()));
        };
        let made = block2::RcBlock::new(move |rules: *mut AnyObject, error: *mut AnyObject| {
            // SAFETY: WebKit hands over the rules or the error, live during the call.
            let (rules, error) = unsafe { (rules.as_ref(), error.as_ref()) };
            done(match rules {
                Some(rules) => {
                    // SAFETY: the controller's own method, with a WKContentRuleList.
                    let _: () = unsafe { msg_send![&controller, addContentRuleList: rules] };
                    Ok(())
                }
                None => Err(match error {
                    // SAFETY: an NSError. Only its description says what was wrong with the rules.
                    Some(error) => unsafe {
                        let text: Retained<NSString> = msg_send![error, description];
                        text.to_string()
                    },
                    None => "WebKit made no content rules and didn't say why".into(),
                }),
            });
        });
        let _: () = msg_send![
            &store,
            compileContentRuleListForIdentifier: ns_string!("plugin-frames"),
            encodedContentRuleList: &*NSString::from_str(RULES),
            completionHandler: &*made,
        ];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    const MOMENT: Duration = Duration::from_millis(30);

    #[test]
    fn the_rules_refuse_child_frames_every_web_address_and_nothing_else() {
        let rules: serde_json::Value = serde_json::from_str(RULES).unwrap();
        let filters: Vec<_> = rules
            .as_array()
            .unwrap()
            .iter()
            .map(|rule| {
                assert_eq!(rule["action"], serde_json::json!({ "type": "block" }));
                // Without it Connect's own page couldn't load under `cargo tauri dev`.
                assert_eq!(
                    rule["trigger"]["load-context"],
                    serde_json::json!(["child-frame"])
                );
                rule["trigger"]["url-filter"].as_str().unwrap()
            })
            .collect();
        assert_eq!(filters, ["^https?:", "^wss?:"]);
    }

    #[test]
    fn a_page_waits_for_the_rules_and_opens_only_once_they_are_in_force() {
        settle("waits", None);
        assert_eq!(closed_within("waits", MOMENT), None);
        assert!(!settled("waits"));
        let page = std::thread::spawn(|| closed_within("waits", Duration::from_secs(20)));
        std::thread::sleep(MOMENT);
        assert!(!page.is_finished());
        settle("waits", Some(Ok(())));
        assert_eq!(page.join().unwrap(), Some(Ok(())));
        assert!(settled("waits"));
        // A new webview under the same label starts over.
        settle("waits", None);
        assert_eq!(closed_within("waits", MOMENT), None);
    }

    #[test]
    fn a_late_answer_still_opens_the_page() {
        settle("late", None);
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(5500));
            settle("late", Some(Ok(())));
        });
        assert_eq!(closed("late"), Ok(()));
    }

    #[test]
    fn where_the_rules_cant_be_made_pages_stay_shut_and_nobody_waits() {
        settle("fails", Some(Err(TOO_OLD)));
        let asked = Instant::now();
        assert_eq!(closed("fails"), Err(TOO_OLD));
        assert!(asked.elapsed() < WAIT);
        // One webview says nothing about another.
        settle("other", Some(Ok(())));
        assert_eq!(closed("fails"), Err(TOO_OLD));
        assert_eq!(closed_within("never made", MOMENT), None);
    }

    #[test]
    fn a_system_that_cant_be_closed_keeps_its_pages_shut_and_an_update_doesnt_shut_them() {
        assert!(may_open(true, false));
        assert!(may_open(true, true));
        assert!(!may_open(false, false));
        assert!(may_open(false, true));
    }

    #[test]
    fn the_shut_page_carries_the_reason_as_it_is() {
        for why in [NOT_CLOSED, TOO_OLD] {
            assert!(!why.contains(['\'', '\\', '<', '\n']), "{why}");
            assert!(shut_page(why).contains(&format!("message: '{why}'")));
        }
        assert!(!shut_page(TOO_OLD).contains("{why}"));
    }
}
