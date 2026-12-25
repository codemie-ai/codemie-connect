//! The isolation smoke on Windows (`smoke`): what WebView2 tells the main window about a plugin's
//! frame, and the hand the smoke's page needs there (`ui/plugins/webview2-facts.js`). Plugin pages
//! don't open on Windows outside this smoke (`protocol::PLUGIN_FRAMES_SUPPORTED`).
use crate::error::{CmdResult, InstallerError};
use serde::Serialize;
use std::sync::{Mutex, PoisonError};

/// What WebView2 told the main window since the smoke began to listen.
#[derive(Clone, Default, Serialize)]
pub struct Seen {
    /// The installed WebView2.
    version: Option<String>,
    /// The address by which Connect asks the browser whether it has a network.
    address: String,
    /// The addresses frames were about to open (`FrameNavigationStarting`), refused ones too.
    frames: Vec<String>,
    /// Who sent the messages that reached the window's own handler, and the address WebView2 gives
    /// for the sender.
    messages: Vec<String>,
}

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn during_the_smoke() -> CmdResult<()> {
    if cfg!(windows) && super::smoke::isolation() {
        return Ok(());
    }
    Err(InstallerError::Other(
        "No isolation smoke is running on Windows.".into(),
    ))
}

/// Starts listening on the first call; every call tells what was seen so far.
#[tauri::command(async)]
pub fn smoke_webview2(webview: tauri::Webview) -> CmdResult<Seen> {
    during_the_smoke()?;
    let seen = || SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    if seen().is_none() {
        *seen() = Some(Seen {
            version: tauri::webview_version().ok(),
            #[cfg(windows)]
            address: crate::frame_webview2::ADDRESS.into(),
            ..Seen::default()
        });
        #[cfg(windows)]
        on_the_page(&webview, |core, tell| {
            let _ = tell.send(listen(&core).map(|()| Default::default()));
        })?;
        #[cfg(not(windows))]
        let _ = webview;
    }
    let seen = seen().clone().unwrap_or_default();
    Ok(seen)
}

/// Whether a message of a frame's has reached the window's own handler, where Tauri takes calls.
pub fn heard_a_frame() -> bool {
    let seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    seen.as_ref()
        .is_some_and(|seen| from_a_frame(&seen.messages))
}

fn from_a_frame(messages: &[String]) -> bool {
    messages.iter().any(|m| !m.starts_with("main "))
}

/// Presses the mouse in the window or has the browser load an address, by the protocol of its
/// developer tools: what no page can do by itself.
#[tauri::command(async)]
pub fn smoke_devtools(
    webview: tauri::Webview,
    method: String,
    params: serde_json::Value,
) -> CmdResult<serde_json::Value> {
    during_the_smoke()?;
    #[cfg(windows)]
    return on_the_page(&webview, move |core, tell| {
        let then = tell.clone();
        let asked = crate::frame_webview2::devtools(&core, &method, &params, move |answer| {
            let _ = then.send(answer);
        });
        if let Err(e) = asked {
            let _ = tell.send(Err(e.to_string()));
        }
    });
    #[cfg(not(windows))]
    {
        let _ = (webview, method);
        Ok(params)
    }
}

/// Opens the meeting popup beside the main window, whose browser it shares, and takes it away
/// again. WebView2 refuses a window whose arguments aren't the other's.
#[tauri::command(async)]
pub fn smoke_popup(app: tauri::AppHandle) -> CmdResult<()> {
    use crate::workspace::meeting_alert::{open_window, LABEL};
    use tauri::Manager;
    during_the_smoke()?;
    open_window(&app).map_err(|e| InstallerError::Other(e.to_string()))?;
    // Said once its page has begun to load (`frame_webview2::check`).
    let opened = crate::frame_network::closed(LABEL);
    if let Some(popup) = app.get_webview_window(LABEL) {
        let _ = popup.destroy();
    }
    opened.map_err(|why| InstallerError::Other(why.into()))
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
type Told = std::result::Result<serde_json::Value, String>;

/// Runs `ask` on the main thread with the webview's WebView2 and waits for what it tells.
#[cfg(windows)]
fn on_the_page(
    webview: &tauri::Webview,
    ask: impl FnOnce(
            webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
            std::sync::mpsc::Sender<Told>,
        ) + Send
        + 'static,
) -> CmdResult<serde_json::Value> {
    let (tell, told) = std::sync::mpsc::channel::<Told>();
    webview
        .with_webview(move |view| {
            // SAFETY: on the main thread, with the live webview.
            match unsafe { view.controller().CoreWebView2() } {
                Ok(core) => ask(core, tell),
                Err(e) => {
                    let _ = tell.send(Err(e.to_string()));
                }
            }
        })
        .map_err(|e| InstallerError::Other(e.to_string()))?;
    told.recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| InstallerError::Other(format!("WebView2 didn't answer: {e}")))?
        .map_err(InstallerError::Other)
}

/// On the main thread.
#[cfg(windows)]
fn listen(
    core: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
) -> std::result::Result<(), String> {
    use webview2_com::{
        take_pwstr, NavigationStartingEventHandler, WebMessageReceivedEventHandler,
    };
    use windows::core::PWSTR;

    fn note(add: impl FnOnce(&mut Seen)) {
        if let Some(seen) = SEEN.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            add(seen);
        }
    }

    let navigating = NavigationStartingEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut uri = PWSTR::null();
        // SAFETY: the event's own arguments; the string is handed over to be freed.
        let uri = unsafe {
            args.Uri(&mut uri)?;
            take_pwstr(uri)
        };
        note(|seen| seen.frames.push(uri));
        Ok(())
    }));
    let received = WebMessageReceivedEventHandler::create(Box::new(|_, args| {
        let Some(args) = args else { return Ok(()) };
        let (mut text, mut from) = (PWSTR::null(), PWSTR::null());
        // SAFETY: as above.
        let (text, from) = unsafe {
            args.TryGetWebMessageAsString(&mut text)?;
            args.Source(&mut from)?;
            (take_pwstr(text), take_pwstr(from))
        };
        if let Some(sender) = sender(&text) {
            note(|seen| seen.messages.push(format!("{sender} from {from}")));
        }
        Ok(())
    }));
    let mut token = 0;
    // SAFETY: on the main thread, with the live webview.
    unsafe {
        core.add_FrameNavigationStarting(&navigating, &mut token)
            .and_then(|()| core.add_WebMessageReceived(&received, &mut token))
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_a_message_only_its_sender_is_kept() {
        assert_eq!(sender("PLUGIN_SMOKE_MESSAGE frame"), Some("frame"));
        assert_eq!(
            sender(r#"{"payload":{"line":"X PLUGIN_SMOKE_MESSAGE call"},"key":"k"}"#),
            Some("call")
        );
        assert_eq!(sender(r#"{"cmd":"storage_status"}"#), None);
    }

    #[test]
    fn a_message_is_a_frames_unless_the_window_sent_it() {
        let from = |senders: &[&str]| {
            let messages = senders
                .iter()
                .map(|s| format!("{s} from http://x.localhost/"));
            from_a_frame(&messages.collect::<Vec<_>>())
        };
        assert!(!from(&[]));
        assert!(!from(&["main", "main"]));
        for frame in ["frame", "nested", "srcdoc", "call"] {
            assert!(from(&["main", frame]), "{frame}");
        }
    }
}
