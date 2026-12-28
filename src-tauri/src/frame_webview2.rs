//! What closes a plugin's page off on Windows, where WebView2 and wry give a frame less protection
//! than WebKit does (`frame_network` has what both systems share):
//!
//! 1. **No key.** wry runs the window's scripts in every frame, the one that holds Tauri's invoke
//!    key among them. [`INVOKE`] is that script again, and leaves a frame nothing to call with.
//! 2. **No network.** Connect's own pages never need one: wry answers their addresses before the
//!    browser looks anything up. So the browser is started without any ([`browser_args`]), which
//!    covers what no policy, sandbox or guard is asked about.
//! 3. **A guard for frames.** wry asks the navigation guard about the window's own page only;
//!    WebView2 tells of a frame's in another event, which asks `navigation::frame_allowed`.
//!
//! The arguments of 2 are no public API, WebView2 updates by itself, and others can add arguments
//! after Connect's (WebView2's environment variables, a company's policy). So Connect doesn't take
//! them for granted: it asks the browser itself ([`check`]), and a page opens only once that has
//! shown there is no network. Else it stays shut and says so (`frame_network::closed`).
use tauri::Config;

/// Tauri's invoke script, which leaves a frame nothing to call with.
#[cfg(any(windows, test))]
const INVOKE: &str = include_str!("frame_webview2.js");

/// Has Tauri use [`INVOKE`] on Windows. Elsewhere its own script runs in no frame.
pub fn invoke_system<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    #[cfg(windows)]
    let builder = builder.invoke_system(INVOKE);
    builder
}

/// Why pages stay shut in an older WebView2, which hands Connect no request of another site's frame
/// (`ICoreWebView2_22`).
pub const TOO_OLD: &str = "Plugin pages need Microsoft Edge WebView2 122 or newer.";
const FIRST_VERSION: u32 = 122;

/// wry's own arguments, which any others replace (wry 0.57, `webview2/mod.rs`).
const WRY_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";
/// No name and no address leads anywhere, no proxy stands in for them, and peer connections, which
/// ask for neither, may use nothing but a proxy.
const NO_NETWORK: &str = "--no-proxy-server --host-resolver-rules=\"MAP * ~NOTFOUND\" \
                          --webrtc-ip-handling-policy=disable_non_proxied_udp";

/// Whether the installed WebView2 is too old for plugin pages.
pub fn too_old() -> bool {
    cfg!(windows) && tauri::webview_version().is_ok_and(|v| older(&v))
}

fn older(version: &str) -> bool {
    let major = version.split('.').next().and_then(|n| n.parse().ok());
    major.is_some_and(|n: u32| n < FIRST_VERSION)
}

/// The arguments for each of Connect's webviews; `None` leaves wry's. The windows share one
/// browser process, and WebView2 refuses a window whose arguments aren't the others'.
pub fn browser_args(config: &Config) -> Option<String> {
    // Under `cargo tauri dev` Connect's own page does come over the network. Plugin pages stay shut.
    let served = tauri::is_dev() && config.build.dev_url.is_some();
    if !cfg!(windows) || served {
        return None;
    }
    let network = if left_out("wall") { "" } else { NO_NETWORK };
    let log = std::env::var("CODEMIE_PLUGIN_SMOKE_NET_LOG")
        .ok()
        .filter(|path| cfg!(debug_assertions) && !path.is_empty())
        .map(|path| format!("--log-net-log={path}"))
        .unwrap_or_default();
    let args = [WRY_ARGS, network, &log];
    Some(
        args.into_iter()
            .filter(|a| !a.is_empty())
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Gives the windows of Connect's configuration their arguments.
pub fn configure(config: &mut Config) {
    if let Some(args) = browser_args(config) {
        for window in &mut config.app.windows {
            window.additional_browser_args = Some(args.clone());
        }
    }
}

/// Whether this run of the isolation smoke leaves out what `name` closes, to show that the smoke
/// notices: `wall` (the arguments), `check`, `guard`, `key`, `script` (`frame_network::script`).
/// `CODEMIE_PLUGIN_SMOKE_WITHOUT` names them, in a debug build on Windows only.
pub fn left_out(name: &str) -> bool {
    cfg!(all(windows, debug_assertions))
        && crate::commands::smoke::isolation_asked()
        && std::env::var("CODEMIE_PLUGIN_SMOKE_WITHOUT")
            .is_ok_and(|names| names.split(',').any(|n| n == name))
}

/// An address of this computer, where nothing listens. The browser goes by the page's policy here
/// too, so Connect's own names it (`tauri.windows.conf.json`).
#[cfg(any(windows, test))]
pub const ADDRESS: &str = "http://127.0.0.1:65535/";

/// What the browser said about [`ADDRESS`], when that shows it has no network: it doesn't know
/// even an address written in numbers. With a network it tries, and fails in another way.
#[cfg(any(windows, test))]
fn shows_no_network(answer: &serde_json::Value) -> Result<(), String> {
    let resource = &answer["resource"];
    match resource["netErrorName"].as_str() {
        Some("net::ERR_NAME_NOT_RESOLVED") => Ok(()),
        _ => Err(format!("the browser has a network ({resource})")),
    }
}

#[cfg(windows)]
pub use webview::{attach, check, devtools};

#[cfg(windows)]
mod webview {
    use super::{left_out, shows_no_network, ADDRESS, TOO_OLD};
    use crate::frame_network::{log, settle, settled, NOT_CLOSED};
    use serde_json::{json, Value};
    use tauri::{Runtime, Url, Webview};
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2, ICoreWebView2_22};
    use webview2_com::{
        take_pwstr, CallDevToolsProtocolMethodCompletedHandler, NavigationStartingEventHandler,
    };
    use windows::core::{Interface, Result, HSTRING, PWSTR};

    /// Puts the guard on the frames of a webview that was just made.
    pub fn attach<R: Runtime>(webview: &Webview<R>, label: String) {
        let of = label.clone();
        let asked = webview.with_webview(move |view| {
            // SAFETY: on the main thread, with the live webview.
            let attached = unsafe {
                view.controller().CoreWebView2().and_then(|core| {
                    if core.cast::<ICoreWebView2_22>().is_err() {
                        log(&format!("plugin pages stay shut in \"{of}\": {TOO_OLD}"));
                        settle(&of, Some(Err(TOO_OLD)));
                        return Ok(());
                    }
                    guard(&core)
                })
            };
            if let Err(e) = attached {
                shut(&of, &format!("WebView2 took no guard for frames: {e}"));
            }
        });
        if let Err(e) = asked {
            shut(&label, &e.to_string());
        }
    }

    /// # Safety
    /// On the main thread.
    unsafe fn guard(core: &ICoreWebView2) -> Result<()> {
        if left_out("guard") {
            return Ok(());
        }
        let asked = NavigationStartingEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut to = PWSTR::null();
            // SAFETY: the event's own arguments; the address is handed over to be freed.
            let to = unsafe {
                args.Uri(&mut to)?;
                take_pwstr(to)
            };
            if Url::parse(&to).is_ok_and(|url| crate::navigation::frame_allowed(&url)) {
                return Ok(());
            }
            log::warn!("navigation: refused a frame's");
            // SAFETY: as above.
            unsafe { args.SetCancel(true) }
        }));
        let mut token = 0;
        core.add_FrameNavigationStarting(&asked, &mut token)
    }

    /// Has the browser of `webview` show that it has no network, once its page has begun to load.
    /// The first answer stands for as long as the webview does, as the arguments do.
    pub fn check<R: Runtime>(webview: &Webview<R>, label: String) {
        if settled(&label) {
            return;
        }
        if left_out("wall") || left_out("check") {
            return settle(&label, Some(Ok(())));
        }
        let of = label.clone();
        let asked = webview.with_webview(move |view| {
            // SAFETY: on the main thread, with the live webview.
            if let Err(e) =
                unsafe { view.controller().CoreWebView2() }.and_then(|core| ask(core, of.clone()))
            {
                shut(&of, &format!("WebView2 can't be asked: {e}"));
            }
        });
        if let Err(e) = asked {
            shut(&label, &e.to_string());
        }
    }

    fn ask(core: ICoreWebView2, label: String) -> Result<()> {
        let then = core.clone();
        devtools(&core, "Page.getFrameTree", &json!({}), move |tree| {
            let load = json!({
                "frameId": tree.unwrap_or_default()["frameTree"]["frame"]["id"],
                "url": ADDRESS,
                "options": { "disableCache": true, "includeCredentials": false },
            });
            let of = label.clone();
            let asked = devtools(&then, "Network.loadNetworkResource", &load, move |answer| {
                match answer.and_then(|answer| shows_no_network(&answer)) {
                    // What the guard said before stays.
                    Ok(()) if !settled(&of) => settle(&of, Some(Ok(()))),
                    Ok(()) => {}
                    Err(e) => shut(&of, &e),
                }
            });
            if let Err(e) = asked {
                shut(&label, &format!("WebView2 can't be asked: {e}"));
            }
        })
    }

    /// Asks WebView2 by the protocol of its developer tools; `then` gets the answer, on the main
    /// thread, where this must be called too.
    pub fn devtools(
        core: &ICoreWebView2,
        method: &str,
        params: &Value,
        then: impl FnOnce(std::result::Result<Value, String>) + 'static,
    ) -> Result<()> {
        let answered = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
            move |done: Result<()>, answer: String| {
                then(match done {
                    Ok(()) => serde_json::from_str(&answer).map_err(|e| e.to_string()),
                    Err(e) => Err(format!("{e} {answer}")),
                });
                Ok(())
            },
        ));
        let (method, params) = (HSTRING::from(method), HSTRING::from(params.to_string()));
        // SAFETY: on the main thread, with the live webview; both strings outlive the call.
        unsafe { core.CallDevToolsProtocolMethod(&method, &params, &answered) }
    }

    fn shut(label: &str, why: &str) {
        log(&format!("plugin pages stay shut in \"{label}\": {why}"));
        settle(label, Some(Err(NOT_CLOSED)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_invoke_script_was_compared_with_this_version_of_tauri() {
        // Another version: compare `frame_webview2.js` with its `scripts/ipc-protocol.js` and
        // `scripts/process-ipc-message-fn.js`, then change the version here and there.
        assert_eq!(tauri::VERSION, "2.12.6");
        assert!(INVOKE.contains("tauri 2.12.6"));
        // The one place Tauri fills in (`Builder::invoke_system`).
        assert_eq!(INVOKE.matches("__INVOKE_KEY__").count(), 1);
    }

    #[test]
    fn only_a_browser_that_knows_no_address_at_all_has_no_network() {
        let failed = |name: &str| json!({"resource": {"success": false, "netError": -1, "netErrorName": name}});
        assert!(shows_no_network(&failed("net::ERR_NAME_NOT_RESOLVED")).is_ok());
        for other in [
            failed("net::ERR_CONNECTION_REFUSED"),
            failed("net::ERR_PROXY_CONNECTION_FAILED"),
            failed("net::ERR_BLOCKED_BY_LOCAL_NETWORK_ACCESS_CHECKS"),
            json!({"resource": {"success": true, "httpStatusCode": 200}}),
            json!({}),
        ] {
            assert!(shows_no_network(&other).is_err(), "{other}");
        }
        // Written in numbers, or no rule about names would be proved to cover those.
        assert!(ADDRESS.starts_with("http://127.0.0.1:"));
    }

    #[test]
    fn webview2_is_told_too_old_by_its_first_number() {
        for (version, is) in [
            ("121.0.2277.83", true),
            ("122.0.2365.46", false),
            ("158.0.4370.61", false),
            ("", false),
        ] {
            assert_eq!(older(version), is, "{version}");
        }
        assert!(TOO_OLD.contains(&FIRST_VERSION.to_string()));
    }

    #[test]
    fn on_windows_every_window_gets_the_same_arguments_unless_its_page_comes_over_the_network() {
        let mut config = Config::default();
        config.app.windows.push(Default::default());
        configure(&mut config);
        let args = config.app.windows[0].additional_browser_args.take();
        assert_eq!(args, browser_args(&config));
        let wanted = cfg!(windows).then(|| format!("{WRY_ARGS} {NO_NETWORK}"));
        assert_eq!(args, wanted);
        config.build.dev_url = Some(tauri::Url::parse("http://127.0.0.1:1430").unwrap());
        assert_eq!(browser_args(&config), wanted.filter(|_| !tauri::is_dev()));
        assert!(!left_out("wall"));
    }
}
