//! Pictures that lie elsewhere than on the CodeMie server, at an address the author of an assistant
//! wrote. That author, the site and the plugin that asks are all taken for enemies: what they may
//! never get is a request into the user's own network, or anything that says who asks.
//!
//! - The address: `https` on its usual port, without a name and password in it, and not the CodeMie
//!   server's own host.
//! - Where it leads: a public address only. The request goes through a resolver of its own
//!   (`Checked`), which looks a name up once, refuses the whole name when one of its addresses isn't
//!   public, and hands on what it has checked. So nothing is looked up between the check and the
//!   connection. An IP address in the place of a name never comes to a resolver, so `allowed` looks
//!   at that.
//! - A redirect is a new address and passes all of this again.
//! - The request carries no sign-in, cookie or referrer, and no version of anything.
//!
//! With a proxy of the system it is the proxy that looks names up, and `reqwest` doesn't say whether
//! there is one. A public name that leads into the user's network can't be told there; `LOCAL` and
//! IP addresses still are.
use super::super::api::{self, Fail};
use futures_util::future::BoxFuture;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{ACCEPT, LOCATION};
use reqwest::{Client, Response};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, OnceLock};
use url::{Host, Url};

/// The longest address, and how many redirects are followed.
const LONGEST: usize = 2000;
const REDIRECTS: usize = 3;
/// The pictures Connect knows. Some sites make another kind for who takes any.
const KINDS: &str = "image/png, image/jpeg, image/webp, image/gif, image/svg+xml";
/// Ends of names that the public network doesn't have.
const LOCAL: [&str; 10] = [
    "localhost",
    "local",
    "localdomain",
    "internal",
    "intranet",
    "private",
    "lan",
    "home",
    "corp",
    "home.arpa",
];

/// Looks a name up.
pub type Names = Arc<dyn Fn(String) -> BoxFuture<'static, io::Result<Vec<IpAddr>>> + Send + Sync>;

/// The way to other sites: the system's in the app, a stand-in in tests.
#[derive(Clone)]
pub struct Web {
    pub names: Names,
    /// A port of this computer that plays every site, without TLS, once the address and what its
    /// name leads to were found good.
    #[cfg(any(test, feature = "test-support"))]
    pub played_by: Option<Arc<std::sync::atomic::AtomicU16>>,
}

impl Default for Web {
    fn default() -> Web {
        Web {
            names: Arc::new(|name| {
                Box::pin(async move {
                    let found = tokio::net::lookup_host((name, 0)).await?;
                    Ok(found.map(|at| at.ip()).collect())
                })
            }),
            #[cfg(any(test, feature = "test-support"))]
            played_by: None,
        }
    }
}

tokio::task_local! {
    /// The host of the request that is being sent.
    static ASKED: String;
}

/// The resolver of `Outside`'s client.
struct Checked(Web);

impl Resolve for Checked {
    fn resolve(&self, name: Name) -> Resolving {
        let name = name.as_str().to_string();
        // Another name than the one asked for is the system's proxy, which the user chose. Without
        // a pool the client connects within the request itself; were that ever to change, no name
        // would be found any more.
        let is_site = ASKED.try_with(|asked| *asked == name);
        let web = self.0.clone();
        Box::pin(async move {
            let is_site = is_site?;
            let found = (web.names)(name).await?;
            if is_site && (found.is_empty() || !found.iter().all(is_public)) {
                return Err("not a public address".into());
            }
            #[cfg(any(test, feature = "test-support"))]
            if let Some(port) = &web.played_by {
                let port = port.load(std::sync::atomic::Ordering::SeqCst);
                let here = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
                return Ok(Box::new(std::iter::once(here)) as Addrs);
            }
            // Port 0: the usual one.
            Ok(Box::new(found.into_iter().map(|ip| SocketAddr::new(ip, 0))) as Addrs)
        })
    }
}

/// The client for other sites. It never meets the sign-in.
pub(super) struct Outside {
    web: Web,
    client: OnceLock<Client>,
}

impl Outside {
    pub fn new(web: Web) -> Outside {
        Outside {
            web,
            client: OnceLock::new(),
        }
    }

    fn client(&self) -> Result<Client, Fail> {
        if let Some(client) = self.client.get() {
            return Ok(client.clone());
        }
        let base = Client::builder()
            .dns_resolver(Arc::new(Checked(self.web.clone())))
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .pool_max_idle_per_host(0)
            .user_agent("CodeMie-Connect");
        #[cfg(any(test, feature = "test-support"))]
        let base = match self.web.played_by {
            Some(_) => base.no_proxy(),
            None => base.https_only(true),
        };
        #[cfg(not(any(test, feature = "test-support")))]
        let base = base.https_only(true);
        let client = base.build().map_err(|e| api::unreached(&e))?;
        Ok(self.client.get_or_init(|| client).clone())
    }

    /// What is at `url`, `limit` bytes at most. `own` is the host of the CodeMie server. The caller
    /// sets the time.
    pub async fn get(&self, url: &Url, own: &str, limit: usize) -> Result<Vec<u8>, Fail> {
        let mut at = url.clone();
        for _ in 0..=REDIRECTS {
            let response = self.ask(&at, own).await?;
            let status = response.status();
            if status.is_success() {
                return api::read(response, limit).await;
            }
            let next = response.headers().get(LOCATION);
            let next = next.filter(|_| matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308));
            let next = next.and_then(|to| to.to_str().ok());
            at = next
                .and_then(|to| at.join(to).ok())
                .ok_or_else(|| Fail::of("not_found"))?;
        }
        Err(Fail::of("limit"))
    }

    /// Asks one address, when that may be asked.
    async fn ask(&self, url: &Url, own: &str) -> Result<Response, Fail> {
        let url = allowed(url.clone(), own).ok_or_else(|| Fail::of("permission"))?;
        let host = url.host_str().unwrap_or_default().to_string();
        #[cfg(any(test, feature = "test-support"))]
        let url = self.played(url);
        let request = self.client()?.get(url).header(ACCEPT, KINDS);
        let sent = ASKED.scope(host, request.send()).await;
        sent.map_err(|e| api::unreached(&e))
    }

    #[cfg(any(test, feature = "test-support"))]
    fn played(&self, mut url: Url) -> Url {
        if self.web.played_by.is_some() {
            let _ = url.set_scheme("http");
        }
        url
    }
}

/// The address, when Connect asks such a one at all: by its looks, whatever its name leads to.
/// `own` is the host of the CodeMie server.
pub(super) fn allowed(mut url: Url, own: &str) -> Option<Url> {
    url.set_fragment(None);
    let plain = url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.as_str().len() <= LONGEST
        && url.host_str() != Some(own);
    let public = match url.host()? {
        Host::Domain(name) => is_public_name(name),
        Host::Ipv4(ip) => is_public(&ip.into()),
        Host::Ipv6(ip) => is_public(&ip.into()),
    };
    (plain && public).then_some(url)
}

/// Reads an address, unless it is so long that none of it can be meant.
pub(super) fn read(text: &str) -> Option<Url> {
    (text.len() <= LONGEST).then(|| Url::parse(text).ok())?
}

/// Whether the public network could have this name. The user's own resolver or proxy completes one
/// without a dot, and may know the others. One with a dot at its end is the same host under another
/// spelling.
fn is_public_name(name: &str) -> bool {
    let under = |end: &&str| {
        let rest = name.strip_suffix(*end);
        rest.is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    name.contains('.') && !name.ends_with('.') && !LOCAL.iter().any(under)
}

/// Whether this is an address of the public network. What isn't surely one counts as none.
fn is_public(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(*ip),
        IpAddr::V6(ip) => is_public_v6(*ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !matches!(
        (a, b, c),
        (0 | 10 | 127, _, _)            // this network, private, loopback
            | (100, 64..=127, _)        // shared by a provider's customers
            | (169, 254, _)             // link-local, with the clouds' metadata
            | (172, 16..=31, _)         // private
            | (192, 0, 0 | 2)           // protocols, documentation
            | (192, 88, 99)             // 6to4 relays
            | (192, 168, _)             // private
            | (198, 18 | 19, _)         // measurements
            | (198, 51, 100)            // documentation
            | (203, 0, 113)             // documentation
            | (224.., _, _) // multicast, reserved, broadcast
    )
}

/// 2000::/3 without the parts of it that carry another address or are nobody's. All else (loopback,
/// unique-local, link-local, multicast, an IPv4 address in another form) isn't public, but for the
/// form a network without IPv4 gives to those: it counts as the address in it.
fn is_public_v6(ip: Ipv6Addr) -> bool {
    match ip.segments() {
        [0x64, 0xff9b, 0, 0, 0, 0, ..] => {
            let [.., a, b, c, d] = ip.octets();
            is_public_v4(Ipv4Addr::new(a, b, c, d))
        }
        // Teredo, ORCHID, measurements and the like; documentation; 6to4; documentation.
        [0x2001, 0..=0x1ff, ..] | [0x2001, 0xdb8, ..] | [0x2002, ..] => false,
        [0x3fff, 0..=0xfff, ..] => false,
        [first, ..] => first & 0xe000 == 0x2000,
    }
}

#[cfg(test)]
mod tests;
