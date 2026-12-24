//! What keeps the network closed to plugin frames. A frame's CSP, its sandbox and the navigation
//! guard hold back whatever loads something or leads somewhere. WebKit does a few things that none
//! of them is asked about, so this closes those in every webview the guard covers:
//!
//! 1. Peer connections: [`SCRIPT`] takes them away in every frame, a nested one too, before the
//!    frame's own scripts run. It runs in WebView2 as well.
//! 2. Connecting to a site, or looking up its name, ahead of a load: [`RULES`] refuse it to child
//!    frames. A frame gets its page only once they are in force for its webview ([`closed`]);
//!    until then, and for good where they can't be made, plugin pages stay shut (`protocol`).
//! 3. Connecting ahead of a click on a link, which rules aren't asked about: a setting of WebKit's
//!    that isn't public API (`mac::ahead`). Where a system's WebKit doesn't have it, that is
//!    logged and plugin pages open all the same. What stays open then: a click can make this
//!    computer connect to a site the page names, and before macOS 15.4, whose rules know only
//!    loads, so can a `<link>`.
//!
//! The microphone and the camera need nothing here: a frame of another origin has neither unless
//! its `<iframe>` says so with `allow` (the default of Permissions Policy), and Connect's doesn't.
use crate::commands::logger::write_line;
use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;
use tauri::{Runtime, Webview};

/// Runs in every frame of every webview before the frame's own scripts.
pub const SCRIPT: &str = include_str!("frame_network.js");

/// The page a plugin's frame gets while the network can't be closed to it.
pub const SHUT: &str = include_str!("frame_shut.html");

/// WebKit's content rules: nothing over the web for a child frame. Connect's own page isn't one,
/// so `cargo tauri dev`, whose page comes over http, needs no exception.
#[cfg(any(target_os = "macos", test))]
const RULES: &str = r#"[
  {"trigger": {"url-filter": "^https?:", "load-context": ["child-frame"]}, "action": {"type": "block"}},
  {"trigger": {"url-filter": "^wss?:", "load-context": ["child-frame"]}, "action": {"type": "block"}}
]"#;

/// Whether the rules are in force, by webview label; no entry while they are being made.
static RULED: Mutex<BTreeMap<String, bool>> = Mutex::new(BTreeMap::new());
static SETTLED: Condvar = Condvar::new();

/// How long a frame's page waits for the rules. They take milliseconds.
const WAIT: Duration = Duration::from_secs(5);

/// Whether the network is closed to the frames of webview `label`. Waits while that is being
/// done, so never call it on the main thread, where WebKit does it.
pub fn closed(label: &str) -> bool {
    closed_within(label, WAIT).unwrap_or_else(|| {
        log(&format!(
            "a page stays shut in \"{label}\": the rules aren't there yet"
        ));
        false
    })
}

/// `None` when nobody has said so within `wait`.
fn closed_within(label: &str, wait: Duration) -> Option<bool> {
    let ruled = RULED.lock().unwrap_or_else(PoisonError::into_inner);
    let (ruled, _) = SETTLED
        .wait_timeout_while(ruled, wait, |ruled| !ruled.contains_key(label))
        .unwrap_or_else(PoisonError::into_inner);
    ruled.get(label).copied()
}

/// In the session log, which a release build keeps too.
fn log(text: &str) {
    write_line(&format!("Plugin frames: {text}"), "stderr");
}

/// Notes whether the rules are in force in webview `label`; `None`, that they are being made.
fn settle(label: &str, in_force: Option<bool>) {
    let mut ruled = RULED.lock().unwrap_or_else(PoisonError::into_inner);
    match in_force {
        Some(yes) => ruled.insert(label.to_string(), yes),
        None => ruled.remove(label),
    };
    SETTLED.notify_all();
}

/// Closes the network to the frames of a webview that was just made (the guard's
/// `on_webview_ready`). Off macOS plugin frames aren't served, and only [`SCRIPT`] is there.
pub fn close<R: Runtime>(webview: Webview<R>) {
    let label = webview.label().to_string();
    // An earlier webview may have had this label (the meeting popup's).
    settle(&label, None);
    #[cfg(target_os = "macos")]
    mac::close(&webview, label);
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
    use super::{log, settle, RULES};
    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, Sel};
    use objc2::{class, msg_send, sel};
    use objc2_foundation::{ns_string, NSArray, NSString};
    use tauri::{Runtime, Webview};

    pub fn close<R: Runtime>(webview: &Webview<R>, label: String) {
        let of = label.clone();
        let asked = webview.with_webview(move |view| {
            // SAFETY: `with_webview` runs on the main thread with the live WKWebView and its
            // WKUserContentController.
            unsafe {
                if let Err(e) = ahead(&*view.inner().cast(), false) {
                    log(&format!(
                        "this WebKit can't be kept from connecting ahead: {e}"
                    ));
                }
                let controller = Retained::retain(view.controller().cast::<AnyObject>());
                add_rules(controller, move |made| {
                    if let Err(e) = &made {
                        log(&format!("plugin pages stay shut in \"{of}\": {e}"));
                    }
                    settle(&of, Some(made.is_ok()));
                });
            }
        });
        if let Err(e) = asked {
            log(&format!("plugin pages stay shut in \"{label}\": {e}"));
            settle(&label, Some(false));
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
        // Names: newer systems go by the rules and ignore this; before macOS 15.4 it is the other
        // way round.
        if knows(&settings, sel!(_setDNSPrefetchingEnabled:)) {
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
        Ok(())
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
        let page = std::thread::spawn(|| closed_within("waits", Duration::from_secs(20)));
        std::thread::sleep(MOMENT);
        assert!(!page.is_finished());
        settle("waits", Some(true));
        assert_eq!(page.join().unwrap(), Some(true));
        // A new webview under the same label starts over.
        settle("waits", None);
        assert_eq!(closed_within("waits", MOMENT), None);
    }

    #[test]
    fn where_the_rules_cant_be_made_pages_stay_shut_and_nobody_waits() {
        settle("fails", Some(false));
        let asked = Instant::now();
        assert!(!closed("fails"));
        assert!(asked.elapsed() < WAIT);
        // One webview says nothing about another.
        settle("other", Some(true));
        assert!(!closed("fails"));
        assert_eq!(closed_within("never made", MOMENT), None);
    }
}
