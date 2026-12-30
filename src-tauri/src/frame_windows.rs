//! What a plugin's frame needs around it in WebView2 (Windows), where it has less than in WebKit:
//!
//! 1. **No key.** wry runs the window's scripts in every frame, Tauri's invoke key with them.
//!    [`INVOKE`] is Tauri's script again, and leaves a frame nothing to call Rust with.
//! 2. **No network.** The browser does a few things over the network that no policy is asked about,
//!    such as looking up a name ahead of a click. Connect's own pages come from Tauri and need no
//!    network, so the browser is started without one ([`NO_NETWORK`]).
//! 3. **A guard.** wry asks `navigation::allowed` about the window's own page only. [`guard`] asks
//!    `navigation::frame_allowed` about a frame's.
//! 4. **Its share of the processor.** A plugin runs in its page's frame also while that isn't on
//!    screen, and Chromium gives the process of such a frame what others leave: on a busy computer,
//!    as when Connect has just started, its page took seconds or never came. [`KEEP_PACE`].
//!
//! The arguments of 2 are the browser's, not WebView2's: an update could drop them, and a policy or
//! an environment variable can add others behind them. So Connect has the browser show that it has
//! no network ([`prove`]), and a plugin's page opens only after that (`frame_network::closed`).
use tauri::Config;

/// Tauri's script with the invoke key, for the window's own page alone.
#[cfg(any(windows, test))]
const INVOKE: &str = include_str!("invoke_windows.js");

/// Has Tauri use [`INVOKE`] on Windows. Elsewhere its own script reaches no frame.
pub fn invoke_system<R: tauri::Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    #[cfg(windows)]
    let builder = builder.invoke_system(INVOKE);
    builder
}

/// What wry gives the browser itself, which any other arguments replace (wry 0.57, `webview2/mod.rs`).
const WRYS_OWN: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";
/// The process of a frame that isn't on screen keeps its priority.
const KEEP_PACE: &str = "--disable-renderer-backgrounding";
/// No name and no address is found, and no proxy finds them instead. Peer connections don't look for
/// one: they may use nothing but a proxy.
const NO_NETWORK: &str = "--no-proxy-server --host-resolver-rules=\"MAP * ~NOTFOUND\" \
                          --webrtc-ip-handling-policy=disable_non_proxied_udp";

/// The browser's arguments, for each of Connect's webviews: they share one browser, and WebView2
/// makes no webview whose arguments aren't the others'. `None` off Windows.
pub fn browser_args(config: &Config) -> Option<String> {
    // Under `cargo tauri dev` Connect's own page comes from a server (a plain debug build brings it
    // along), so there is a network, and plugin pages stay shut. The isolation smoke can leave it
    // open too, to show that it notices.
    let served = tauri::is_dev() && config.build.dev_url.is_some();
    let open = served || crate::commands::smoke::network_left_open();
    cfg!(windows).then(|| arguments(open))
}

fn arguments(network: bool) -> String {
    let network = if network { "" } else { NO_NETWORK };
    format!("{WRYS_OWN} {KEEP_PACE} {network}").trim().into()
}

/// Gives the windows of Connect's configuration their arguments.
pub fn configure(config: &mut Config) {
    if let Some(args) = browser_args(config) {
        for window in &mut config.app.windows {
            window.additional_browser_args = Some(args.clone());
        }
    }
}

/// What the browser is asked for: Connect's own address, but over https, where wry doesn't answer.
/// Connect's page policy allows it, and with a network it leads to this computer.
#[cfg(any(windows, test))]
const ASKED: &str = "https://tauri.localhost/";

/// Whether the browser's answer about [`ASKED`] shows that it has no network: it finds not even this
/// computer. With a network it does, and fails in another way or not at all.
#[cfg(any(windows, test))]
fn has_no_network(answer: &serde_json::Value) -> bool {
    answer["resource"]["netErrorName"] == "net::ERR_NAME_NOT_RESOLVED"
}

#[cfg(windows)]
pub use webview::{guard, prove};

#[cfg(windows)]
mod webview {
    use super::{has_no_network, ASKED};
    use crate::frame_network::{log, settle, settle_closed, NOT_CLOSED};
    use serde_json::{json, Value};
    use tauri::{Runtime, Url, Webview};
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2;
    use webview2_com::{
        take_pwstr, CallDevToolsProtocolMethodCompletedHandler, NavigationStartingEventHandler,
    };
    use windows::core::{Result, HSTRING, PWSTR};

    fn shut(label: &str, why: &str) {
        log(&format!("plugin pages stay shut in \"{label}\": {why}"));
        settle(label, Some(Err(NOT_CLOSED)));
    }

    /// Runs `ask` on the main thread with the WebView2 of `webview`; pages stay shut when it fails.
    fn with_core<R: Runtime>(
        webview: &Webview<R>,
        ask: impl FnOnce(&ICoreWebView2, String) -> Result<()> + Send + 'static,
    ) {
        let label = webview.label().to_string();
        let of = label.clone();
        let asked = webview.with_webview(move |view| {
            // SAFETY: on the main thread, with the live webview.
            let core = unsafe { view.controller().CoreWebView2() };
            if let Err(e) = core.and_then(|core| ask(&core, of.clone())) {
                shut(&of, &format!("WebView2 failed: {e}"));
            }
        });
        if let Err(e) = asked {
            shut(&label, &e.to_string());
        }
    }

    /// Puts the guard on the frames of a webview that was just made.
    pub fn guard<R: Runtime>(webview: &Webview<R>) {
        with_core(webview, |core, _| {
            let asked = NavigationStartingEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut to = PWSTR::null();
                // SAFETY: the event's own arguments; `take_pwstr` frees the address.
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
            // SAFETY: on the main thread, with the live webview.
            unsafe { core.add_FrameNavigationStarting(&asked, &mut token) }
        });
    }

    /// Has the browser show that it has no network, and settles by that whether plugin pages open in
    /// `webview`. Its page must have begun to load.
    pub fn prove<R: Runtime>(webview: &Webview<R>) {
        if crate::commands::smoke::network_left_open() {
            return settle_closed(webview.label());
        }
        with_core(webview, |core, label| {
            let then = core.clone();
            ask(core, "Page.getFrameTree", &json!({}), move |tree| {
                let load = json!({
                    "frameId": tree.unwrap_or_default()["frameTree"]["frame"]["id"],
                    "url": ASKED,
                    "options": { "disableCache": true, "includeCredentials": false },
                });
                let of = label.clone();
                let asked =
                    ask(
                        &then,
                        "Network.loadNetworkResource",
                        &load,
                        move |answer| match answer {
                            // Without a guard they stay shut all the same.
                            Ok(answer) if has_no_network(&answer) => settle_closed(&of),
                            Ok(answer) => {
                                shut(&of, &format!("the browser has a network ({answer})"))
                            }
                            Err(e) => shut(&of, &format!("the browser didn't answer: {e}")),
                        },
                    );
                if let Err(e) = asked {
                    shut(&label, &format!("WebView2 failed: {e}"));
                }
            })
        });
    }

    /// Asks the browser by the protocol of its developer tools, on the main thread; `then` gets the
    /// answer there.
    fn ask(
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Tauri's own script as `Builder::new` fills it in for Windows, from the source this build used.
    fn tauris_own() -> Option<String> {
        let home = std::env::var_os("CARGO_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| crate::ai::discover::home_dir().join(".cargo"));
        let sources = std::fs::read_dir(home.join("registry/src")).ok()?;
        let scripts = sources
            .flatten()
            .map(|index| {
                index
                    .path()
                    .join(format!("tauri-{}/scripts", tauri::VERSION))
            })
            .find(|scripts| scripts.is_dir())?;
        let read = |name: &str| {
            let text = std::fs::read_to_string(scripts.join(name)).unwrap();
            text.replace("\r\n", "\n")
        };
        let script = read("ipc-protocol.js")
            .replace(
                "__RAW_process_ipc_message_fn__",
                &read("process-ipc-message-fn.js"),
            )
            .replace("__TEMPLATE_os_name__", "\"windows\"")
            .replace(
                "__TEMPLATE_fetch_channel_data_command__",
                "\"plugin:__TAURI_CHANNEL__|fetch\"",
            )
            .replace("__TEMPLATE_invoke_key__", "__INVOKE_KEY__");
        Some(script)
    }

    #[test]
    fn the_windows_own_page_gets_tauris_script_word_for_word() {
        // Another version of Tauri: make the file again from its scripts, as its comment says.
        assert!(INVOKE.contains(&format!("tauri {}", tauri::VERSION)));
        if let Some(own) = tauris_own() {
            assert!(!own.contains("__TEMPLATE_") && !own.contains("__RAW_"));
            let (_, rest) = INVOKE.split_once("} else {\n").unwrap();
            assert_eq!(rest, format!("{own}}}\n"));
        }
        // The one place `Builder::invoke_system` puts the key in, which no frame gets to.
        assert_eq!(INVOKE.matches("__INVOKE_KEY__").count(), 1);
        let frame = INVOKE.split("} else {").next().unwrap();
        assert!(frame.contains("if (window !== window.top) {"));
        assert!(!frame.contains("__INVOKE_KEY__"));
    }

    #[test]
    fn only_a_browser_that_finds_nothing_at_all_has_no_network() {
        let failed = |name: &str| json!({"resource": {"success": false, "netErrorName": name}});
        assert!(has_no_network(&failed("net::ERR_NAME_NOT_RESOLVED")));
        for other in [
            failed("net::ERR_CONNECTION_REFUSED"),
            failed("net::ERR_CERT_AUTHORITY_INVALID"),
            failed("net::ERR_PROXY_CONNECTION_FAILED"),
            json!({"resource": {"success": true, "httpStatusCode": 200}}),
            json!({}),
        ] {
            assert!(!has_no_network(&other), "{other}");
        }
        // Connect's page policy has to allow the question, or the browser never looks.
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.windows.conf.json")).unwrap();
        let csp = conf["app"]["security"]["csp"].as_str().unwrap();
        assert!(csp.contains("connect-src 'self' "), "{csp}");
        assert!(ASKED.starts_with("https://tauri.localhost/"));
    }

    #[test]
    fn every_window_gets_the_same_arguments_and_only_on_windows() {
        assert_eq!(
            arguments(false),
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
             --disable-renderer-backgrounding --no-proxy-server \
             --host-resolver-rules=\"MAP * ~NOTFOUND\" \
             --webrtc-ip-handling-policy=disable_non_proxied_udp"
        );
        assert_eq!(arguments(true), format!("{WRYS_OWN} {KEEP_PACE}"));
        let mut config = Config::default();
        config.app.windows.push(Default::default());
        configure(&mut config);
        let args = config.app.windows[0].additional_browser_args.take();
        assert_eq!(args, cfg!(windows).then(|| arguments(false)));
        assert_eq!(args, browser_args(&config));
        // A page from `cargo tauri dev`'s server needs the network.
        config.build.dev_url = Some(tauri::Url::parse("http://127.0.0.1:1430").unwrap());
        let served = cfg!(windows).then(|| arguments(tauri::is_dev()));
        assert_eq!(browser_args(&config), served);
    }
}
