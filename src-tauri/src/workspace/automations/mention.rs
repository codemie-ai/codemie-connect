//! Converts plain reply text into the Outlook HTML body an outcome reply sends, with exactly
//! one fixed @mention anchor (story AC7, AC14). Pure: no I/O; the only randomness is the
//! anchor id, drawn once per approval by the caller.
use super::rules::Mention;
use rand::RngCore;

/// A fresh Outlook mention-anchor id: `OWAAM` followed by 32 uppercase hex digits, the form
/// the user's current assistant has used in real sent mail.
pub fn new_anchor_id() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
    format!("OWAAM{hex}")
}

/// Turns `text` into the HTML body Outlook sends: one `<p>` per paragraph (paragraphs are
/// split on a blank line), with a single newline inside a paragraph becoming `<br>`.
/// Everything is HTML-escaped except the mention anchor: the first exact, literal occurrence
/// of `@<mention.name>` becomes `<a href="mailto:<email>" id="<anchor_id>">@<Name></a>`
/// (name and email escaped); any later occurrence, and any other `@text` such as
/// `@Other Person`, is left as escaped plain text. If the mention never appears verbatim and
/// a mention was given, a first paragraph holding only the anchor is added ahead of the rest.
pub fn reply_html(text: &str, mention: Option<&Mention>, anchor_id: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let needle = mention.map(|m| format!("@{}", m.name));
    let mut used = false;
    let mut body = String::new();
    for para in split_paragraphs(&text) {
        body.push_str("<p>");
        body.push_str(&render_paragraph(
            para,
            &mut used,
            needle.as_deref(),
            mention,
            anchor_id,
        ));
        body.push_str("</p>");
    }
    match (used, mention) {
        (false, Some(m)) => format!("<p>{}</p>{body}", anchor_html(m, anchor_id)),
        _ => body,
    }
}

/// Renders one paragraph, converting the mention in place the first time `needle` is found
/// (while `*used` is still false) and escaping everything else.
fn render_paragraph(
    para: &str,
    used: &mut bool,
    needle: Option<&str>,
    mention: Option<&Mention>,
    anchor_id: &str,
) -> String {
    if !*used {
        if let (Some(needle), Some(m)) = (needle, mention) {
            // Only the whole name: "@Jane Doe" inside "@Jane Doerr" is someone else.
            let exact = para.match_indices(needle).map(|(pos, _)| pos).find(|&pos| {
                !para[pos + needle.len()..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric)
            });
            if let Some(pos) = exact {
                *used = true;
                let before = escape_with_breaks(&para[..pos]);
                let after = escape_with_breaks(&para[pos + needle.len()..]);
                return format!("{before}{}{after}", anchor_html(m, anchor_id));
            }
        }
    }
    escape_with_breaks(para)
}

fn anchor_html(mention: &Mention, anchor_id: &str) -> String {
    format!(
        r#"<a href="mailto:{}" id="{}">@{}</a>"#,
        escape_html(&mention.email),
        escape_html(anchor_id),
        escape_html(&mention.name),
    )
}

fn escape_with_breaks(s: &str) -> String {
    escape_html(s).replace('\n', "<br>")
}

fn escape_html(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for ch in v.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Splits on a blank line (a run of two or more newlines); each paragraph keeps its
/// internal single newlines. Empty paragraphs (leading/trailing/extra blank lines) drop out.
fn split_paragraphs(text: &str) -> Vec<&str> {
    text.split("\n\n")
        .map(|p| p.trim_matches('\n'))
        .filter(|p| !p.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mention() -> Mention {
        Mention {
            name: "Jane Doe".into(),
            email: "jane.doe@example.com".into(),
        }
    }

    const ANCHOR_ID: &str = "OWAAM0123456789ABCDEF0123456789ABCDEF";

    #[test]
    fn windows_and_old_mac_line_endings_read_as_newlines() {
        assert_eq!(
            reply_html("Hi,\r\n\r\none\r\ntwo\rthree", None, ANCHOR_ID),
            "<p>Hi,</p><p>one<br>two<br>three</p>"
        );
    }

    #[test]
    fn new_anchor_id_has_the_owaam_hex_form() {
        let id = new_anchor_id();
        assert!(id.starts_with("OWAAM"), "{id}");
        let hex = &id["OWAAM".len()..];
        assert_eq!(hex.len(), 32, "{id}");
        assert!(
            hex.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase()),
            "{id}"
        );
        assert_ne!(id, new_anchor_id(), "two ids in a row should not collide");
    }

    #[test]
    fn reproduces_the_sent_body_fixture_byte_for_byte() {
        let text = "Thanks for flagging this, <script>alert(1)</script> & \"quotes\" included.\nSecond line of the same paragraph.\n\nLooping in @Jane Doe for approval. Note: @Other Person is not the right contact.";
        let got = reply_html(text, Some(&mention()), ANCHOR_ID);
        let want = include_str!("testdata/outcome-reply.html");
        assert_eq!(got, want);
    }

    #[test]
    fn only_the_first_exact_occurrence_becomes_the_anchor() {
        let text = "cc @Jane Doe and also @Jane Doe again";
        let got = reply_html(text, Some(&mention()), ANCHOR_ID);
        let anchor = anchor_html(&mention(), ANCHOR_ID);
        assert_eq!(got.matches("<a ").count(), 1, "{got}");
        assert_eq!(got, format!("<p>cc {anchor} and also @Jane Doe again</p>"));
    }

    #[test]
    fn a_longer_name_starting_with_the_mention_is_not_the_mention() {
        let anchor = anchor_html(&mention(), ANCHOR_ID);
        let got = reply_html(
            "Thanks @Jane Doerr.\n\nLooping in @Jane Doe.",
            Some(&mention()),
            ANCHOR_ID,
        );
        assert_eq!(
            got,
            format!("<p>Thanks @Jane Doerr.</p><p>Looping in {anchor}.</p>")
        );
        let only_longer = reply_html("Ask @Jane Does today", Some(&mention()), ANCHOR_ID);
        assert_eq!(
            only_longer,
            format!("<p>{anchor}</p><p>Ask @Jane Does today</p>")
        );
        let same_paragraph = reply_html("@Jane Doerr and @Jane Doe", Some(&mention()), ANCHOR_ID);
        assert_eq!(same_paragraph, format!("<p>@Jane Doerr and {anchor}</p>"));
    }

    #[test]
    fn text_without_the_mention_gets_a_leading_anchor_paragraph() {
        let got = reply_html("No mention in here at all.", Some(&mention()), ANCHOR_ID);
        let anchor = anchor_html(&mention(), ANCHOR_ID);
        assert_eq!(
            got,
            format!("<p>{anchor}</p><p>No mention in here at all.</p>")
        );
    }

    #[test]
    fn no_mention_given_just_escapes_and_paragraphs() {
        let got = reply_html(
            "Line one\nLine two\n\nSecond paragraph & more.",
            None,
            ANCHOR_ID,
        );
        assert_eq!(
            got,
            "<p>Line one<br>Line two</p><p>Second paragraph &amp; more.</p>"
        );
    }

    #[test]
    fn the_mention_name_is_escaped_in_the_anchor() {
        let m = Mention {
            name: "A & <B>".into(),
            email: "a@example.com".into(),
        };
        let got = reply_html("Hi @A & <B> there", Some(&m), ANCHOR_ID);
        assert_eq!(
            got,
            format!(
                r#"<p>Hi <a href="mailto:a@example.com" id="{ANCHOR_ID}">@A &amp; &lt;B&gt;</a> there</p>"#
            )
        );
    }
}
