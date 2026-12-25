//! Which addresses are asked, and which connections made.
use super::*;

const OWN: &str = "codemie.example.com";

fn is_allowed(text: &str) -> bool {
    read(text).and_then(|url| allowed(url, OWN)).is_some()
}

#[test]
fn an_address_is_judged_by_its_looks() {
    for good in [
        "https://icons.example.net/compass.png",
        "https://icons.example.net:443/a?size=2#part",
        "HTTPS://Icons.Example.NET/",
        "https://93.184.216.34/compass.png",
        "https://[2606:2800:220:1::1]/",
        "https://localhost.example.net/",
        "https://xn--e1afmkfd.example/",
    ] {
        assert!(is_allowed(good), "{good}");
    }
    let long = format!("https://icons.example.net/{}", "a".repeat(LONGEST));
    // Short as it is written, and long as it is sent.
    let grows = format!("https://icons.example.net/{}", " a".repeat(700));
    for bad in [
        "",
        "compass.png",
        "//icons.example.net/compass.png",
        "http://icons.example.net/compass.png",
        "ftp://icons.example.net/compass.png",
        "file:///etc/passwd",
        "data:image/png;base64,iVBORw0KGgo=",
        "javascript:alert(1)",
        "https://icons.example.net:8443/compass.png",
        "https://icons.example.net:80/compass.png",
        "https://mira@icons.example.net/",
        "https://mira:secret@icons.example.net/",
        "https://:secret@icons.example.net/",
        // The server Connect is signed in to.
        "https://codemie.example.com/compass.png",
        "https://CodeMie.Example.com/compass.png",
        "https://codemie.example.com./compass.png",
        "https://codemie%2eexample.com/compass.png",
        // Names of the user's own network.
        "https://localhost/",
        "https://LOCALHOST./",
        "https://app.localhost/",
        "https://printer/",
        "https://printer.local/",
        "https://printer.lan/",
        "https://metadata.google.internal/",
        "https://router.home.arpa/",
        "https://wiki.corp/",
        "https://icons.example.net./",
        // Addresses of it, however they are written.
        "https://127.0.0.1/",
        "https://127.1/",
        "https://2130706433/",
        "https://0x7f000001/",
        "https://0177.0.0.1/",
        "https://\u{ff11}27.0.0.1/",
        "https://0/",
        "https://10.0.0.1/",
        "https://169.254.169.254/latest/meta-data",
        "https://[::1]/",
        "https://[::]/",
        "https://[::ffff:127.0.0.1]/",
        "https://[64:ff9b::a00:1]/",
        "https://[2002:a00:1::]/",
        "https://[fd00::1]/",
        "https://[fe80::1]/",
        &long,
        &grows,
    ] {
        assert!(!is_allowed(bad), "{bad}");
    }
}

#[test]
fn only_public_addresses_count_as_public() {
    let is = |ip: &str| is_public(&ip.parse().unwrap());
    for public in [
        "1.1.1.1",
        "9.255.255.255",
        "11.0.0.0",
        "93.184.216.34",
        "100.63.255.255",
        "100.128.0.0",
        "169.253.0.1",
        "172.15.255.255",
        "172.32.0.0",
        "192.0.1.1",
        "192.167.0.1",
        "198.17.0.1",
        "198.20.0.1",
        "223.255.255.255",
        "2001:200::1",
        "2606:4700::1111",
        "2a00:1450::1",
        "3ffe::1",
        // What a network without IPv4 makes of 1.1.1.1.
        "64:ff9b::101:101",
    ] {
        assert!(is(public), "{public}");
    }
    for other in [
        "0.0.0.0",
        "0.1.2.3",
        "10.0.0.1",
        "100.64.0.1",
        "100.127.255.255",
        "127.0.0.1",
        "127.255.255.254",
        "169.254.169.254",
        "172.16.0.1",
        "172.31.255.255",
        "192.0.0.1",
        "192.0.2.1",
        "192.88.99.1",
        "192.168.0.1",
        "198.18.0.1",
        "198.19.255.255",
        "198.51.100.1",
        "203.0.113.1",
        "224.0.0.1",
        "239.255.255.255",
        "240.0.0.1",
        "255.255.255.255",
        "::",
        "::1",
        "::a00:1",
        "::ffff:10.0.0.1",
        "::ffff:1.1.1.1",
        "64:ff9b::a00:1",
        "64:ff9b::7f00:1",
        "64:ff9b:1::101:101",
        "100::1",
        "2001::1",
        "2001:10::1",
        "2001:db8::1",
        "2002:a00:1::1",
        "2002:101:101::1",
        "3fff::1",
        "5f00::1",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "fec0::1",
        "ff02::1",
    ] {
        assert!(!is(other), "{other}");
    }
}

/// What the client's resolver answers for `name` while `asked` is asked for.
async fn found(asked: Option<&str>, name: &str, to: &[&str]) -> Option<Vec<SocketAddr>> {
    let to: Vec<IpAddr> = to.iter().map(|ip| ip.parse().unwrap()).collect();
    let web = Web {
        names: Arc::new(move |_| Box::pin(std::future::ready(Ok(to.clone())))),
        played_by: None,
    };
    let look = async { Checked(web).resolve(name.parse().unwrap()).await };
    let found = match asked {
        Some(asked) => ASKED.scope(asked.into(), look).await,
        None => look.await,
    };
    found.ok().map(Iterator::collect)
}

/// The client connects to what this hands on, and has no other way to an address.
#[tokio::test]
async fn a_connection_goes_to_what_was_checked() {
    let site = "icons.example.net";
    let public = ["93.184.216.34", "2606:2800:220:1::1"];
    let at = |ip: &str| SocketAddr::new(ip.parse().unwrap(), 0);
    assert_eq!(
        found(Some(site), site, &public).await,
        Some(public.map(at).to_vec())
    );
    // One that isn't public spoils the rest.
    assert_eq!(
        found(Some(site), site, &[public[0], "10.0.0.1"]).await,
        None
    );
    assert_eq!(
        found(Some(site), site, &["10.0.0.1", public[0]]).await,
        None
    );
    assert_eq!(found(Some(site), site, &[]).await, None);
    // The system's proxy, which mostly lies in the user's own network.
    assert_eq!(
        found(Some(site), "proxy.example.org", &["10.0.0.1"]).await,
        Some(vec![at("10.0.0.1")])
    );
    // A connection that belongs to no request.
    assert_eq!(found(None, site, &public).await, None);
}
