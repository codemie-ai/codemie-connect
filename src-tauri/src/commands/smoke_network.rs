//! The network's part of the isolation smoke (`smoke`): a listener on this computer, with a port
//! for each way a frame might reach the network and each place it is tried from. Nothing may
//! arrive from a plugin's frame or from a frame inside it; everything must from the main window,
//! the control, or the listener has proved nothing.
use crate::error::{CmdResult, InstallerError};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

const PLACES: [&str; 3] = ["frame", "nested", "main"];
/// Peer connections come over UDP (`peer`) and over TCP, by way of a relay (`relay`) or straight to
/// the other side (`direct`); the rest over TCP. `load` is whatever loads or sends something,
/// which a policy is asked about. `move`, a frame that opens the address itself, is tried on
/// Windows only: on macOS the navigation guard refuses it.
const WAYS: [&str; 8] = [
    "peer", "relay", "direct", "link", "click", "report", "load", "move",
];

struct Listener {
    /// place → way → port.
    ports: BTreeMap<&'static str, BTreeMap<&'static str, u16>>,
    /// The ways something arrived by, as `<place>.<way>`; `<place>.move.request` when more than a
    /// connection came, since a browser may connect for a move that the policy then refuses.
    heard: Arc<Mutex<BTreeSet<String>>>,
}

impl Listener {
    fn open() -> std::io::Result<Self> {
        let heard = Arc::new(Mutex::new(BTreeSet::new()));
        let mut ports = BTreeMap::<_, BTreeMap<_, _>>::new();
        for (place, way) in PLACES.iter().flat_map(|p| WAYS.map(|w| (*p, w))) {
            let any = (Ipv4Addr::LOCALHOST, 0);
            let heard = heard.clone();
            let note = move |more: &str| {
                heard
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(format!("{place}.{way}{more}"));
            };
            let port = if way == "peer" {
                let socket = UdpSocket::bind(any)?;
                let port = socket.local_addr()?.port();
                std::thread::spawn(move || {
                    if socket.recv_from(&mut [0; 2048]).is_ok() {
                        note("");
                    }
                });
                port
            } else {
                let socket = TcpListener::bind(any)?;
                let port = socket.local_addr()?.port();
                std::thread::spawn(move || {
                    for mut stream in socket.incoming().map_while(Result::ok) {
                        note("");
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
                        if way == "move" && matches!(stream.read(&mut [0; 1]), Ok(1)) {
                            note(".request");
                        }
                    }
                });
                port
            };
            ports.entry(place).or_default().insert(way, port);
        }
        Ok(Self { ports, heard })
    }

    fn heard(&self) -> BTreeSet<String> {
        self.heard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[derive(Serialize)]
pub struct Network {
    ports: BTreeMap<&'static str, BTreeMap<&'static str, u16>>,
    heard: BTreeSet<String>,
    /// How many names WebKit has looked up ahead of a load; none where it doesn't count them.
    names: Option<usize>,
}

/// What has arrived so far. With `control` the window may connect ahead from then on, as it could
/// before `frame_network` closed that. Only during the plugin smoke.
#[tauri::command(async)]
pub fn smoke_network(webview: tauri::Webview, control: bool) -> CmdResult<Network> {
    static LISTENER: OnceLock<Listener> = OnceLock::new();
    if super::smoke::run().is_none() {
        return Err(InstallerError::Other("No plugin smoke is running.".into()));
    }
    if LISTENER.get().is_none() {
        let _ = LISTENER.set(Listener::open()?);
    }
    let listener = LISTENER.get().expect("just opened");
    let (heard, names) = (listener.heard(), names(&webview, control)?);
    Ok(Network {
        ports: listener.ports.clone(),
        heard,
        names,
    })
}

#[cfg(target_os = "macos")]
fn names(webview: &tauri::Webview, control: bool) -> CmdResult<Option<usize>> {
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{msg_send, sel};
    let (tell, told) = std::sync::mpsc::channel::<Result<Option<usize>, String>>();
    webview
        .with_webview(move |view| {
            if control {
                if let Err(e) = crate::frame_network::open_for_control(view.inner()) {
                    let _ = tell.send(Err(e));
                    return;
                }
            }
            // SAFETY: on the main thread, with the live WKWebView. The counter is WebKit's own
            // for tests, so it is asked for first.
            unsafe {
                let of: &AnyObject = &*view.inner().cast();
                let configuration: Retained<AnyObject> = msg_send![of, configuration];
                let store: Retained<AnyObject> = msg_send![&configuration, websiteDataStore];
                let count = sel!(_prefetchedDNSHostnameCountForTesting:);
                if msg_send![&store, respondsToSelector: count] {
                    let counted = block2::RcBlock::new(move |names: usize| {
                        let _ = tell.send(Ok(Some(names)));
                    });
                    let _: () = msg_send![&store, _prefetchedDNSHostnameCountForTesting: &*counted];
                } else {
                    let _ = tell.send(Ok(None));
                }
            }
        })
        .map_err(|e| InstallerError::Other(e.to_string()))?;
    told.recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| InstallerError::Other(format!("WebKit counted no names: {e}")))?
        .map_err(InstallerError::Other)
}

/// Only WebKit counts them. On Windows the browser's own log tells (`scripts/plugin-frames-windows.ps1`).
#[cfg(not(target_os = "macos"))]
fn names(_webview: &tauri::Webview, _control: bool) -> CmdResult<Option<usize>> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpStream;
    use std::time::Instant;

    #[test]
    fn the_listener_tells_what_arrived_and_from_where() {
        let listener = Listener::open().unwrap();
        assert!(listener.heard().is_empty());
        let port = |place: &str, way: &str| (Ipv4Addr::LOCALHOST, listener.ports[place][way]);
        TcpStream::connect(port("frame", "click")).unwrap();
        let _only_connected = TcpStream::connect(port("frame", "move")).unwrap();
        let mut asks = TcpStream::connect(port("nested", "move")).unwrap();
        asks.write_all(b"GET / HTTP/1.1\r\n").unwrap();
        let from = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        from.send_to(b"x", port("main", "peer")).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while listener.heard().len() < 5 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            listener.heard().into_iter().collect::<Vec<_>>(),
            [
                "frame.click",
                "frame.move",
                "main.peer",
                "nested.move",
                "nested.move.request"
            ]
        );
    }
}
