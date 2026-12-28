//! The main window shows only Connect's own pages. Anything else (a link Claude wrote, a drag of
//! a link, "Open Link" in a context menu) must never replace the app in its window; external
//! links open in the browser through the workspace's `open_source` path instead.
use crate::frame_network;
use tauri::{plugin::TauriPlugin, webview::PageLoadEvent, Runtime, Url};

/// Whether a navigation stays inside the app: Connect's own page (`plugins::caller::is_app_page`:
/// `tauri://localhost` on macOS, `http(s)://tauri.localhost` on Windows, and under
/// `cargo tauri dev` the CLI's dev server), `about:blank`, and the plugin frame shim.
///
/// wry asks this for subframe navigations too and can't say which frame is navigating, so the
/// main frame could also open the shim (a dropped link, say). That is why only the shim page is
/// allowed, never a plugin's own HTML or SVG: the shim is Connect's code and runs a plugin only
/// inside a frame, and `plugins::caller` refuses commands while the window shows anything but
/// Connect's page. `about:srcdoc` stays refused, so plugin frames are always loaded by `src`.
/// On Windows wry asks this for the window's own page only, so the shim is refused in either form
/// of its address; frames have [`frame_allowed`].
pub fn allowed(url: &Url) -> bool {
    use crate::plugins::protocol::{is_shim_page, SCHEME};
    match url.scheme() {
        s if s == SCHEME => cfg!(target_os = "macos") && is_shim_page(url, false),
        "about" => url.path() == "blank",
        _ => crate::plugins::caller::is_app_page(url),
    }
}

/// Whether a frame may go there on Windows, where WebView2 tells frames from the window
/// (`frame_webview2`): the shim page of a plugin, and a frame without an address of its own, which
/// has the sandbox and the policy of the page around it (an Outlook message's, `about:blank`).
/// WebView2 doesn't let `about:srcdoc` be refused.
#[cfg(any(windows, test))]
pub fn frame_allowed(url: &Url) -> bool {
    match url.scheme() {
        "about" => matches!(url.path(), "blank" | "srcdoc"),
        _ => crate::plugins::protocol::is_shim_page(url, true),
    }
}

/// The isolation smoke on Windows, once more without this guard, shows by its own window's links that
/// it notices when a program is about to start (`commands::smoke_webview2` then keeps it from that).
fn smoke_control(url: &Url) -> bool {
    crate::frame_webview2::left_out("guard") && matches!(url.scheme(), "mailto" | "ms-settings")
}

/// The scheme of a link in an Outlook message the Inbox shows (`workspace::message_html`). The
/// message is drawn in a frame that runs no script, so the window can't catch a click on its
/// links; each link opens a new window (`target="_blank"`) instead, which reaches this guard as a
/// navigation to `connect-link://open?k=<key>&u=<address>`. The guard opens the address in the
/// browser and refuses the navigation. The key is this run's own, known only to Connect's page
/// (plugin frames are other origins and get no message HTML), so no other frame can open links
/// this way: a plugin's link still goes through Connect's confirmation (`open_link`).
pub const LINK_SCHEME: &str = "connect-link";

/// This run's key for [`LINK_SCHEME`] links.
fn link_key() -> &'static str {
    static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    KEY.get_or_init(|| uuid::Uuid::new_v4().simple().to_string())
}

/// The [`LINK_SCHEME`] link that opens `target` (an `https`, `http` or `mailto` address).
pub fn link_href(target: &str) -> String {
    let mut link = Url::parse(&format!("{LINK_SCHEME}://open")).expect("a valid link");
    link.query_pairs_mut()
        .append_pair("k", link_key())
        .append_pair("u", target);
    link.into()
}

/// The address a [`LINK_SCHEME`] link opens: only with this run's key, and only an `https`,
/// `http` or `mailto` address without a user name or password.
pub fn link_target(url: &Url) -> Option<String> {
    if url.scheme() != LINK_SCHEME || url.host_str() != Some("open") {
        return None;
    }
    let pair = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    };
    if pair("k").as_deref() != Some(link_key()) {
        return None;
    }
    let target = Url::parse(&pair("u")?).ok()?;
    (matches!(target.scheme(), "https" | "http" | "mailto")
        && target.username().is_empty()
        && target.password().is_none())
    .then(|| target.into())
}

/// A plugin that refuses (and logs) every navigation of any webview that leaves the app; a
/// message's link ([`LINK_SCHEME`]) opens in the browser instead. It also closes to plugin frames
/// what the browser does over the network without a navigation (`frame_network`).
pub fn guard<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::new("navigation-guard")
        .js_init_script_on_all_frames(frame_network::script())
        .on_webview_ready(frame_network::close)
        .on_page_load(|webview, page| {
            if page.event() == PageLoadEvent::Started {
                frame_network::page_started(webview);
            }
        })
        .on_navigation(|_, url| {
            if let Some(target) = link_target(url) {
                // `open` waits for Launch Services: off the main thread, which asks this.
                std::thread::spawn(move || {
                    if let Err(e) = crate::workspace::graph::launch_url(&target) {
                        log::warn!("navigation: a message link didn't open ({})", e.code);
                    }
                });
                return false;
            }
            let ok = allowed(url) || smoke_control(url);
            if !ok {
                log::warn!(
                    "navigation: refused {}://{}",
                    url.scheme(),
                    url.host_str().unwrap_or("")
                );
            }
            ok
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_stays_inside_the_app() {
        let ok = |u: &str| allowed(&Url::parse(u).unwrap());
        // Connect's page is `tauri://localhost` on macOS and `http(s)://tauri.localhost` on Windows.
        let mac = [
            "tauri://localhost/index.html",
            "tauri://localhost/index.html#/automations/runs",
        ];
        let windows = [
            "http://tauri.localhost/index.html",
            "https://tauri.localhost/index.html",
        ];
        let (own, other) = if cfg!(windows) {
            (windows, mac)
        } else {
            (mac, windows)
        };
        for inside in own.into_iter().chain(["about:blank"]) {
            assert!(ok(inside), "{inside}");
        }
        for outside in other.into_iter().chain([
            "https://example.test/plan",
            "http://example.test/old",
            "https://tauri.localhost.evil.test/",
            "tauri://evil/index.html",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,<p>x</p>",
            "about:srcdoc",
        ]) {
            assert!(!ok(outside), "{outside}");
        }
    }

    #[test]
    fn a_message_link_opens_its_address_only_with_this_runs_key() {
        let target = |u: &str| link_target(&Url::parse(u).unwrap());
        let href = link_href("https://example.test/plan?a=1&b=2#x");
        assert!(href.starts_with("connect-link://open?k="), "{href}");
        assert_eq!(
            target(&href).as_deref(),
            Some("https://example.test/plan?a=1&b=2#x")
        );
        assert_eq!(
            target(&link_href("mailto:ann@example.test")).as_deref(),
            Some("mailto:ann@example.test")
        );
        // Never navigated, whatever it carries.
        assert!(!allowed(&Url::parse(&href).unwrap()));
        for refused in [
            link_href("javascript:alert(1)"),
            link_href("file:///etc/passwd"),
            link_href("tauri://localhost/index.html"),
            link_href("https://user:pw@example.test/"),
            link_href("not a url"),
            "connect-link://open?k=guess&u=https%3A%2F%2Fexample.test".into(),
            "connect-link://open?u=https%3A%2F%2Fexample.test".into(),
            href.replace("://open?", "://other?"),
            "https://example.test/".into(),
        ] {
            assert_eq!(target(&refused), None, "{refused}");
        }
    }

    #[test]
    fn the_guard_puts_the_frame_script_into_every_frame() {
        use tauri::plugin::Plugin;
        let script = guard::<tauri::Wry>().initialization_script_2().unwrap();
        assert_eq!(script.script, frame_network::SCRIPT);
        assert!(!script.for_main_frame_only);
    }

    #[test]
    fn plugin_frames_may_open_only_the_shim_page() {
        let ok = |u: &str| allowed(&Url::parse(u).unwrap());
        for shim in [
            "connect-plugin://github/__host/frame.html",
            "connect-plugin://isolation-probe/__host/frame.html?probe=1",
            "connect-plugin://github/__host/frame.html#x",
        ] {
            assert_eq!(ok(shim), cfg!(target_os = "macos"), "{shim}");
        }
        // A plugin's own documents (HTML, SVG, XML) would run its code as a page; only the shim,
        // Connect's code, may be one. Its scripts and images load as subresources.
        for refused in [
            "connect-plugin://github/client.js",
            "connect-plugin://github/page.html",
            "connect-plugin://github/icon.svg",
            "connect-plugin://github/__host/probe.js",
            "connect-plugin://github/__host/frame.html/x",
            "connect-plugin://github/sub/__host/frame.html",
            "connect-plugin://Github/__host/frame.html",
            "connect-plugin://__host/frame.html",
            "connect-plugin://user@github/__host/frame.html",
            "connect-plugin://github:80/__host/frame.html",
            // The form of the address in WebView2, where this guards the window's own page.
            "http://connect-plugin.github.plugin.localhost/__host/frame.html",
            "http://evil.localhost/github/__host/frame.html",
        ] {
            assert!(!ok(refused), "{refused}");
        }
    }

    #[test]
    fn on_windows_a_frame_may_open_only_the_shim_page_or_nothing() {
        let ok = |u: &str| frame_allowed(&Url::parse(u).unwrap());
        for inside in [
            "http://connect-plugin.github.plugin.localhost/__host/frame.html",
            "http://connect-plugin.isolation-probe.plugin.localhost/__host/frame.html?probe=1#x",
            "about:blank",
            "about:srcdoc",
        ] {
            assert!(ok(inside), "{inside}");
        }
        for refused in [
            "http://connect-plugin.github.plugin.localhost/page.html",
            "http://connect-plugin.github.plugin.localhost/__host/probe.js",
            "http://connect-plugin.github.plugin.localhost:81/__host/frame.html",
            "http://user@connect-plugin.github.plugin.localhost/__host/frame.html",
            "https://connect-plugin.github.plugin.localhost/__host/frame.html",
            "http://connect-plugin.a.b.plugin.localhost/__host/frame.html",
            "http://connect-plugin.github.plugin.localhost.test/__host/frame.html",
            "http://github.plugin.localhost/__host/frame.html",
            "connect-plugin://github/__host/frame.html",
            // Connect's own page and its calls are for the window.
            "http://tauri.localhost/index.html",
            "http://ipc.localhost/smoke_emit",
            "http://127.0.0.1:8080/",
            "https://example.test/",
            "data:text/html,x",
            "blob:null/x",
        ] {
            assert!(!ok(refused), "{refused}");
        }
    }
}
