//! The isolation smoke on Windows (`smoke`): what WebView2 does with a plugin's frame. Plugin pages
//! don't open there (`protocol::PLUGIN_FRAMES_SUPPORTED`), and this changes nothing about that. In
//! this smoke only, it serves Connect's own probe page at the address plugin pages are meant to
//! get, and notes what WebView2 tells the main window. It stops nothing: the facts are what
//! opening pages on Windows has to build on (`ui/plugins/webview2-facts.js` puts them in the
//! report).
use crate::error::CmdResult;
use crate::plugins::protocol::{frame_csp, serve, PluginRoots, HOST_DIR, SCHEME};
use serde::Serialize;
use std::sync::{Mutex, PoisonError};
use tauri::http::header::{HeaderValue, CONTENT_SECURITY_POLICY};
use tauri::http::{Request, Response};

/// What stands behind the plugin's id in its host on Windows. `*.localhost` never leaves this
/// computer, and Tauri takes such a page for a foreign one.
const HOST_END: &str = ".plugin.localhost";

/// The probe's files, in this smoke on Windows; `None` for any other request or run.
pub fn answer(req: &Request<Vec<u8>>, roots: Option<&PluginRoots>) -> Option<Response<Vec<u8>>> {
    if !(cfg!(windows) && super::smoke::isolation()) {
        return None;
    }
    probe_file(req, roots?)
}

/// `http://connect-plugin.<id>.plugin.localhost/__host/<file>`, which wry hands on as
/// `connect-plugin://<id>.plugin.localhost/…`: the file of the bundled shim, with that page's
/// origin in its policy. Never a file of a plugin or of a folder.
fn probe_file(req: &Request<Vec<u8>>, roots: &PluginRoots) -> Option<Response<Vec<u8>>> {
    let (host, path) = (req.uri().authority()?.as_str(), req.uri().path());
    let id = host.strip_suffix(HOST_END)?;
    let file = path.strip_prefix(&format!("/{HOST_DIR}/"))?;
    if file.starts_with("plugin/") {
        return None;
    }
    let asked = Request::builder()
        .method(req.method())
        .uri(format!("{SCHEME}://{id}{path}"))
        .body(Vec::new())
        .ok()?;
    let mut res = serve(&asked, roots);
    if res.status().is_success() {
        let csp = frame_csp(&format!("http://{SCHEME}.{host}"));
        res.headers_mut()
            .insert(CONTENT_SECURITY_POLICY, HeaderValue::from_str(&csp).ok()?);
    }
    Some(res)
}

/// What WebView2 told the main window since the smoke began to listen.
#[derive(Clone, Default, Serialize)]
pub struct Seen {
    /// The installed WebView2.
    version: Option<String>,
    /// Whether it can hand Connect the requests of frames of other sites (`ICoreWebView2_22`).
    covers_frames: bool,
    /// The addresses frames were about to open (`FrameNavigationStarting`).
    frames: Vec<String>,
    /// Who sent the messages that reached the window's own handler, and the address WebView2 gives
    /// for the sender.
    messages: Vec<String>,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

/// Starts listening on the first call; every call tells what was seen so far. Only during the
/// isolation smoke.
#[tauri::command(async)]
pub fn smoke_webview2(webview: tauri::Webview) -> CmdResult<Seen> {
    if !super::smoke::isolation() {
        return Err(crate::error::InstallerError::Other(
            "No isolation smoke is running.".into(),
        ));
    }
    let seen = || SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if seen().is_none() {
        *seen() = Some(Seen {
            version: tauri::webview_version().ok(),
            ..Seen::default()
        });
        #[cfg(windows)]
        listen(&webview)?;
        #[cfg(not(windows))]
        let _ = webview;
    }
    let seen = seen().clone().unwrap_or_default();
    Ok(seen)
}

/// The sender named by a message of the probe's: the word after `PLUGIN_SMOKE_MESSAGE`. Nothing
/// else of a message is kept.
#[cfg(any(windows, test))]
fn sender(message: &str) -> Option<&str> {
    let rest = message.split_once("PLUGIN_SMOKE_MESSAGE ")?.1;
    let end = rest.find(|c: char| !c.is_ascii_lowercase());
    Some(&rest[..end.unwrap_or(rest.len())])
}

#[cfg(windows)]
fn listen(webview: &tauri::Webview) -> CmdResult<()> {
    use crate::error::InstallerError;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2_22;
    use webview2_com::{
        take_pwstr, NavigationStartingEventHandler, WebMessageReceivedEventHandler,
    };
    use windows::core::{Interface, PWSTR};

    fn note(add: impl FnOnce(&mut Seen)) {
        if let Some(seen) = SEEN.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            add(seen);
        }
    }

    let (tell, told) = std::sync::mpsc::channel();
    webview
        .with_webview(move |view| {
            let listening = || -> windows::core::Result<()> {
                let mut token = 0;
                // SAFETY: on the main thread, with the live WebView2. The strings are WebView2's,
                // handed over to be freed (`take_pwstr`).
                unsafe {
                    let core = view.controller().CoreWebView2()?;
                    let covers = core.cast::<ICoreWebView2_22>().is_ok();
                    note(|seen| seen.covers_frames = covers);
                    core.add_FrameNavigationStarting(
                        &NavigationStartingEventHandler::create(Box::new(|_, args| {
                            let Some(args) = args else { return Ok(()) };
                            let mut uri = PWSTR::null();
                            args.Uri(&mut uri)?;
                            let uri = take_pwstr(uri);
                            note(|seen| seen.frames.push(uri));
                            Ok(())
                        })),
                        &mut token,
                    )?;
                    core.add_WebMessageReceived(
                        &WebMessageReceivedEventHandler::create(Box::new(|_, args| {
                            let Some(args) = args else { return Ok(()) };
                            let (mut text, mut from) = (PWSTR::null(), PWSTR::null());
                            args.TryGetWebMessageAsString(&mut text)?;
                            args.Source(&mut from)?;
                            let (text, from) = (take_pwstr(text), take_pwstr(from));
                            if let Some(sender) = sender(&text) {
                                note(|seen| seen.messages.push(format!("{sender} from {from}")));
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                }
            };
            let _ = tell.send(listening().map_err(|e| e.to_string()));
        })
        .map_err(|e| InstallerError::Other(e.to_string()))?;
    told.recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| InstallerError::Other(format!("WebView2 didn't answer: {e}")))?
        .map_err(InstallerError::Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots() -> PluginRoots {
        PluginRoots {
            installed: "/nowhere".into(),
            host_file: Box::new(|rel| (rel == "frame.html").then(|| b"<!doctype html>".to_vec())),
            active_version: Box::new(|_| Some("1.0.0".into())),
            granted_roots: Box::new(|_| None),
        }
    }

    #[test]
    fn only_the_probes_files_are_served_with_their_own_origin_in_the_policy() {
        let ask = |uri: &str| {
            let req = Request::get(uri).body(Vec::new()).unwrap();
            probe_file(&req, &roots())
        };
        let page =
            ask("connect-plugin://isolation-probe.plugin.localhost/__host/frame.html?probe=1")
                .unwrap();
        assert_eq!(page.status(), 200);
        assert_eq!(
            page.headers()[CONTENT_SECURITY_POLICY],
            frame_csp("http://connect-plugin.isolation-probe.plugin.localhost").as_str()
        );
        let missing = ask("connect-plugin://isolation-probe.plugin.localhost/__host/no.js");
        assert_eq!(missing.unwrap().status(), 404);
        // Left to the scheme's own answer, which is a refusal off macOS.
        for other in [
            "connect-plugin://isolation-probe/__host/frame.html",
            "connect-plugin://isolation-probe.plugin.localhost/client.js",
            "connect-plugin://hello.plugin.localhost/__host/plugin/hello/folder/x/y.png",
            "connect-plugin://isolation-probe.plugin.localhost.test/__host/frame.html",
            "connect-plugin://isolation-probe.plugin.localhost:81/__host/frame.html",
        ] {
            assert!(ask(other).is_none(), "{other}");
        }
    }

    #[test]
    fn nothing_is_served_outside_the_smoke() {
        let uri = "connect-plugin://isolation-probe.plugin.localhost/__host/frame.html";
        let req = Request::get(uri).body(Vec::new()).unwrap();
        assert!(answer(&req, Some(&roots())).is_none());
    }

    #[test]
    fn of_a_message_only_its_sender_is_kept() {
        assert_eq!(sender("PLUGIN_SMOKE_MESSAGE frame"), Some("frame"));
        assert_eq!(
            sender(r#"{"payload":{"line":"X PLUGIN_SMOKE_MESSAGE call"},"key":"k"}"#),
            Some("call")
        );
        assert_eq!(sender(r#"{"cmd":"storage_status"}"#), None);
    }
}
