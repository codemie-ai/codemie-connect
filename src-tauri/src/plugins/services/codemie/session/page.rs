//! What the browser gets from Connect at the end of a sign-in.
use crate::signin_page::{self, Hint, Page, State, UNCHANGED};

/// Takes the browser off the address that holds the session.
pub(super) fn moved(to: &str) -> String {
    format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
}

/// The user still has to say in Connect that this is their account.
const ONE_LEFT: Hint = Hint {
    class: "hint-success",
    icon: r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12h14M13 6l6 6-6 6"/></svg>"#,
    text: "One step left in the app",
};

/// A static page that loads nothing and has no script. It looks like the one of the Microsoft
/// sign-in.
pub(super) fn page(
    status: &str,
    state: State,
    title: &'static str,
    message: &'static str,
) -> String {
    let hints: &[Hint] = match state {
        State::Success => &[ONE_LEFT],
        State::Error => &[UNCHANGED],
        State::Neutral => &[],
    };
    let body = signin_page::html(&Page {
        state,
        title,
        message,
        hints,
        // Its second half stays together, so that no single word stands in the last line.
        footer:
            "Your sign-in stays on this computer, and\u{a0}plugins\u{a0}never\u{a0}see\u{a0}it.",
        script: None,
    });
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
}
