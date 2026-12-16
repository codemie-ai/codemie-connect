//! The HTML body of an Outlook reply sent from Connect. Graph reads `comment` as HTML and adds no
//! signature, so plain text arrived as one line: each paragraph becomes an Outlook-style `<div>`,
//! links and `@Full Name` mentions become anchors, and the signature from Settings › Microsoft 365
//! (`mailSignature`, sanitized) goes after it.
use super::{models::*, Core};
use dom_query::{Document, NodeRef};
use serde_json::{json, Value};

/// The style Outlook on the web gives a new message's text.
const PARAGRAPH: &str = r#"<div style="font-family:Aptos,Calibri,Arial,Helvetica,sans-serif;font-size:12pt;color:rgb(0,0,0)">"#;
const GAP: &str = "<div><br></div>";
const SIGNATURE_ID: &str = r#"<div id="connect-signature">"#;
/// The longest signature Settings keeps.
pub const SIGNATURE_MAX: usize = 20_000;

/// What an outgoing mail body is made from besides its text: the saved signature and the people
/// whose `@Full Name` becomes a mention.
#[derive(Debug, Default, Clone)]
pub struct MailFormat {
    pub signature: String,
    pub people: Vec<Value>,
}

/// An outgoing body, and the people it mentions (Graph recipient objects, each address once).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Composed {
    pub html: String,
    pub mentioned: Vec<Value>,
}

impl MailFormat {
    pub fn compose(&self, text: &str) -> Composed {
        compose(text, &self.people, &self.signature)
    }
}

impl Core {
    /// The signature saved in Settings and the people a reply to `source` can mention: its sender,
    /// To and Cc, then `extra` (recipient objects), never the user.
    pub(super) fn mail_format(&self, source: &Value, me: &str, extra: &[Value]) -> MailFormat {
        let signature = self
            .repo()
            .and_then(|r| r.settings())
            .map(|s| s.mail_signature)
            .unwrap_or_default();
        MailFormat {
            signature,
            people: known_people(source, extra, me),
        }
    }
}

fn recipient(name: &str, address: &str) -> Value {
    json!({"emailAddress": {"name": name, "address": address}})
}

fn name_and_address(entry: &Value) -> Option<(&str, &str)> {
    let name = entry["emailAddress"]["name"].as_str()?.trim();
    let address = entry["emailAddress"]["address"].as_str()?.trim();
    (!name.is_empty() && address.contains('@')).then_some((name, address))
}

/// The named people with an address on a message record (`from`/`fromAddress`, `to`, `cc`) and
/// in `extra`, each address once, the user's own left out.
pub fn known_people(source: &Value, extra: &[Value], me: &str) -> Vec<Value> {
    let me = me.trim();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    let sender = match (source["from"].as_str(), source["fromAddress"].as_str()) {
        (Some(name), Some(address)) => Some(recipient(name.trim(), address.trim())),
        _ => None,
    };
    let lists = ["to", "cc"]
        .iter()
        .filter_map(|k| source[*k].as_array())
        .flatten()
        .cloned();
    for entry in sender.into_iter().chain(lists).chain(extra.iter().cloned()) {
        if let Some((name, address)) = name_and_address(&entry) {
            if !address.eq_ignore_ascii_case(me) && seen.insert(address.to_lowercase()) {
                out.push(recipient(name, address));
            }
        }
    }
    out
}

/// The people in `mentioned` whose address is not among `recipients`.
pub fn not_among(mentioned: &[Value], recipients: &[Value]) -> Vec<Value> {
    let has = |m: &Value| {
        let a = m["emailAddress"]["address"].as_str().unwrap_or("");
        recipients.iter().any(|r| {
            r["emailAddress"]["address"]
                .as_str()
                .is_some_and(|b| b.trim().eq_ignore_ascii_case(a))
        })
    };
    mentioned.iter().filter(|m| !has(m)).cloned().collect()
}

pub(super) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// The body of `text` as Outlook writes one, then `signature` (sanitized) when there is one.
pub fn compose(text: &str, people: &[Value], signature: &str) -> Composed {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut paragraphs: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if !current.is_empty() {
                paragraphs.push(std::mem::take(&mut current));
            }
        } else {
            current.push(line.trim_end());
        }
    }
    if !current.is_empty() {
        paragraphs.push(current);
    }
    let mut mentioned = Vec::new();
    let body = paragraphs
        .iter()
        .map(|lines| {
            let inner = lines
                .iter()
                .map(|line| inline(line, people, &mut mentioned))
                .collect::<Vec<_>>()
                .join("<br>");
            format!("{PARAGRAPH}{inner}</div>")
        })
        .collect::<Vec<_>>()
        .join(GAP);
    Composed {
        html: with_signature(&body, signature),
        mentioned,
    }
}

/// How many bytes of `rest` spell `name` (letters compared without case), when the name ends
/// there at a word's end.
fn spells(rest: &str, name: &str) -> Option<usize> {
    let mut chars = rest.char_indices();
    for n in name.chars() {
        let (_, c) = chars.next()?;
        if !c.to_lowercase().eq(n.to_lowercase()) {
            return None;
        }
    }
    let end = chars.next().map_or(rest.len(), |(i, _)| i);
    match rest[end..].chars().next() {
        Some(c) if c.is_alphanumeric() || c == '_' => None,
        _ => Some(end),
    }
}

/// The person `@…` at the start of `rest` names: the longest whole name that matches, and only
/// when no other address has that name.
fn mention<'p>(rest: &str, people: &'p [Value]) -> Option<(usize, &'p Value)> {
    let mut best: Option<(usize, &Value, bool)> = None;
    for p in people {
        let Some((name, address)) = name_and_address(p) else {
            continue;
        };
        let Some(len) = spells(rest, name) else {
            continue;
        };
        match best {
            Some((l, _, _)) if l > len => {}
            Some((l, other, _)) if l == len => {
                let same = other["emailAddress"]["address"]
                    .as_str()
                    .is_some_and(|a| a.eq_ignore_ascii_case(address));
                best = Some((l, other, !same));
            }
            _ => best = Some((len, p, false)),
        }
    }
    best.filter(|(_, _, ambiguous)| !ambiguous)
        .map(|(l, p, _)| (l, p))
}

/// A link's length at the start of `rest`, without the punctuation that ends a sentence.
fn link(rest: &str) -> Option<usize> {
    if !(rest.starts_with("https://") || rest.starts_with("http://")) {
        return None;
    }
    let mut end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"'))
        .unwrap_or(rest.len());
    while let Some(c) = rest[..end].chars().last() {
        let open = |o| rest[..end].matches(o).count();
        let unbalanced = match c {
            ')' => open('(') < open(')'),
            ']' => open('[') < open(']'),
            _ => false,
        };
        if matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | '\'') || unbalanced {
            end -= c.len_utf8();
        } else {
            break;
        }
    }
    let scheme = if rest.starts_with("https://") { 8 } else { 7 };
    (end > scheme).then_some(end)
}

fn inline(line: &str, people: &[Value], mentioned: &mut Vec<Value>) -> String {
    let mut out = String::new();
    let mut i = 0;
    let mut prev: Option<char> = None;
    while i < line.len() {
        let rest = &line[i..];
        let at_word_start = !prev.is_some_and(|c| c.is_alphanumeric() || c == '_');
        if at_word_start {
            if let Some(len) = link(rest) {
                let url = escape(&rest[..len]);
                out.push_str(&format!(r#"<a href="{url}">{url}</a>"#));
                prev = rest[..len].chars().last();
                i += len;
                continue;
            }
            if let Some(after) = rest.strip_prefix('@') {
                if let Some((len, person)) = mention(after, people) {
                    let address = person["emailAddress"]["address"].as_str().unwrap_or("");
                    let id = uuid::Uuid::new_v4().simple().to_string().to_uppercase();
                    out.push_str(&format!(
                        r#"<a href="mailto:{}" id="OWAAM{id}">@{}</a>"#,
                        escape(address),
                        escape(&after[..len])
                    ));
                    if not_among(std::slice::from_ref(person), mentioned).len() == 1 {
                        mentioned.push(person.clone());
                    }
                    prev = after[..len].chars().last();
                    i += 1 + len;
                    continue;
                }
            }
        }
        let c = rest.chars().next().unwrap_or(' ');
        out.push_str(&escape(c.encode_utf8(&mut [0; 4])));
        prev = Some(c);
        i += c.len_utf8();
    }
    out
}

/// `body`, then one empty line and the sanitized `signature` in `#connect-signature`; `body` as it
/// is when it already has one or the signature is empty.
pub fn with_signature(body: &str, signature: &str) -> String {
    let signature = sanitize_signature(signature);
    if signature.is_empty() || body.contains(SIGNATURE_ID) {
        return body.to_string();
    }
    format!("{body}{GAP}{SIGNATURE_ID}{signature}</div>")
}

/// Elements kept with their allowed attributes.
const KEPT: &[&str] = &[
    "div", "p", "span", "br", "b", "strong", "i", "em", "u", "a", "img", "table", "thead", "tbody",
    "tfoot", "tr", "td", "th",
];
/// Elements dropped with everything in them; any other element is replaced by its content.
const DROPPED: &[&str] = &[
    "script", "style", "iframe", "frame", "frameset", "object", "embed", "applet", "noscript",
    "template", "head", "title", "meta", "link", "base", "svg", "math", "form", "input", "button",
    "textarea", "select", "option", "audio", "video", "canvas", "xml",
];
const LAYOUT_ATTRS: &[&str] = &[
    "width",
    "height",
    "align",
    "valign",
    "border",
    "cellpadding",
    "cellspacing",
    "colspan",
    "rowspan",
    "alt",
];

#[derive(Debug)]
pub(super) enum Node {
    Text(String),
    Element {
        name: String,
        attrs: Vec<(String, String)>,
        children: Vec<Node>,
    },
}

fn safe_style(style: &str) -> bool {
    let squeezed: String = style
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    ![
        "expression(",
        "javascript:",
        "vbscript:",
        "url(javascript",
        "behavior:",
        "-moz-binding",
    ]
    .iter()
    .any(|bad| squeezed.contains(bad))
}

pub(super) fn safe_url(url: &str, schemes: &[&str]) -> bool {
    let lower = url.trim().to_lowercase();
    schemes.iter().any(|s| lower.starts_with(s)) && !url.contains(['<', '>'])
}

fn attrs_of(n: &NodeRef, name: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for a in n.attrs() {
        let key = a.name.local.to_lowercase();
        let value = a.value.to_string();
        let keep = match key.as_str() {
            "style" => safe_style(&value),
            "href" => name == "a" && safe_url(&value, &["https://", "http://", "mailto:"]),
            "src" => name == "img" && safe_url(&value, &["https://"]),
            k => LAYOUT_ATTRS.contains(&k),
        };
        if keep {
            out.push((key, value.trim().to_string()));
        }
    }
    out
}

fn walk(n: &NodeRef, out: &mut Vec<Node>) {
    for child in n.children_it(false) {
        if child.is_text() {
            out.push(Node::Text(child.text().to_string()));
            continue;
        }
        let Some(name) = child.node_name() else {
            continue;
        };
        let name = name.to_lowercase();
        if DROPPED.contains(&name.as_str()) {
            continue;
        }
        if !KEPT.contains(&name.as_str()) {
            walk(&child, out);
            continue;
        }
        let attrs = attrs_of(&child, &name);
        if name == "img" && !attrs.iter().any(|(k, _)| k == "src") {
            continue;
        }
        let mut children = Vec::new();
        walk(&child, &mut children);
        out.push(Node::Element {
            name,
            attrs,
            children,
        });
    }
}

/// Whether a node shows nothing: blank text (non-breaking spaces too), `<br>`, or a block of
/// only such nodes. A picture or a table always shows.
pub(super) fn blank(n: &Node) -> bool {
    match n {
        Node::Text(t) => t.chars().all(|c| c.is_whitespace() || c == '\u{a0}'),
        Node::Element { name, children, .. } => match name.as_str() {
            "br" => true,
            "img" | "table" => false,
            _ => children.iter().all(blank),
        },
    }
}

pub(super) fn trim(nodes: &mut Vec<Node>, front: bool) {
    loop {
        let edge = if front { nodes.first() } else { nodes.last() };
        match edge {
            Some(n) if blank(n) => {
                if front {
                    nodes.remove(0);
                } else {
                    nodes.pop();
                }
            }
            _ => break,
        }
    }
    let edge = if front {
        nodes.first_mut()
    } else {
        nodes.last_mut()
    };
    if let Some(Node::Element { name, children, .. }) = edge {
        if !matches!(name.as_str(), "table" | "img") {
            trim(children, front);
        }
    }
}

pub(super) fn render(nodes: &[Node], out: &mut String) {
    for n in nodes {
        match n {
            Node::Text(t) => out.push_str(&escape(t).replace('\u{a0}', "&nbsp;")),
            Node::Element {
                name,
                attrs,
                children,
            } => {
                out.push('<');
                out.push_str(name);
                for (k, v) in attrs {
                    out.push_str(&format!(r#" {k}="{}""#, escape(v)));
                }
                out.push('>');
                if matches!(name.as_str(), "br" | "img" | "hr") {
                    continue;
                }
                render(children, out);
                out.push_str(&format!("</{name}>"));
            }
        }
    }
}

/// A pasted signature reduced to safe HTML: only formatting elements, `https`/`http`/`mailto`
/// links, `https` pictures and inline styles without script; no empty lines at either end.
pub fn sanitize_signature(html: &str) -> String {
    if html.trim().is_empty() {
        return String::new();
    }
    let doc = Document::fragment(html);
    let mut nodes = Vec::new();
    walk(&doc.root(), &mut nodes);
    trim(&mut nodes, true);
    trim(&mut nodes, false);
    let mut out = String::new();
    render(&nodes, &mut out);
    out
}

/// `mailSignature` as Settings saves it: at most `SIGNATURE_MAX` bytes, sanitized.
pub fn signature_setting(value: &Value) -> Result<String> {
    let raw = value
        .as_str()
        .ok_or_else(|| WorkspaceError::new("validation", "The Outlook signature must be text."))?;
    if raw.len() > SIGNATURE_MAX {
        let mut e = WorkspaceError::new(
            "validation",
            "The Outlook signature is too long. Keep it under 20 KB.",
        );
        e.field = Some("mailSignature".into());
        return Err(e);
    }
    Ok(sanitize_signature(raw))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(inner: &str) -> String {
        format!("{PARAGRAPH}{inner}</div>")
    }

    fn person(name: &str, address: &str) -> Value {
        recipient(name, address)
    }

    #[test]
    fn paragraphs_become_divs_with_an_empty_line_between() {
        let html = compose("Hi Sam,\n\nConfirmed.\r\n\r\n\n  \nThanks", &[], "").html;
        assert_eq!(
            html,
            [p("Hi Sam,"), p("Confirmed."), p("Thanks")].join("<div><br></div>")
        );
    }

    #[test]
    fn single_newlines_inside_a_paragraph_become_line_breaks() {
        let html = compose("Best,\nAlex", &[], "").html;
        assert_eq!(html, p("Best,<br>Alex"));
    }

    #[test]
    fn text_is_escaped() {
        let html = compose("<script>alert('x')</script> & \"q\"", &[], "").html;
        assert_eq!(
            html,
            p("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; &amp; &quot;q&quot;")
        );
        assert!(!html.contains("<script"));
    }

    #[test]
    fn empty_text_is_an_empty_body() {
        assert_eq!(compose("", &[], "").html, "");
        assert_eq!(compose(" \n\n ", &[], "").html, "");
    }

    #[test]
    fn http_and_https_addresses_become_links() {
        let html = compose(
            "See https://example.test/a?b=1&c=2. Or (http://x.test/y) javascript:alert(1)",
            &[],
            "",
        )
        .html;
        assert_eq!(
            html,
            p(concat!(
                r#"See <a href="https://example.test/a?b=1&amp;c=2">https://example.test/a?b=1&amp;c=2</a>. "#,
                r#"Or (<a href="http://x.test/y">http://x.test/y</a>) javascript:alert(1)"#
            ))
        );
        // A link inside a word, or a bare scheme, stays text.
        assert_eq!(
            compose("xhttps://a.test https://", &[], "").html,
            p("xhttps://a.test https://")
        );
    }

    #[test]
    fn a_mention_of_a_known_person_becomes_an_outlook_mention() {
        let people = [
            person("Oleksandr Taruraiev", "o.t@example.test"),
            person("Anna", "anna@example.test"),
        ];
        let out = compose("@oleksandr taruraiev, please check.", &people, "");
        let anchor = regex_anchor(&out.html);
        assert_eq!(anchor.0, "mailto:o.t@example.test");
        assert!(
            anchor.1.starts_with("OWAAM") && anchor.1.len() == 37,
            "{}",
            anchor.1
        );
        assert!(anchor.1[5..]
            .chars()
            .all(|c| c.is_ascii_digit() || c.is_ascii_uppercase()));
        assert!(out
            .html
            .contains(">@oleksandr taruraiev</a>, please check."));
        assert_eq!(out.mentioned, vec![people[0].clone()]);
    }

    #[test]
    fn names_that_match_nobody_or_only_part_of_a_word_stay_text() {
        let people = [person("Anna", "anna@example.test")];
        for text in ["@Annabel hi", "@Bob hi", "mail anna@Anna.test", "@ Anna"] {
            let out = compose(text, &people, "");
            assert!(!out.html.contains("OWAAM"), "{text}: {}", out.html);
            assert!(out.mentioned.is_empty());
        }
    }

    #[test]
    fn a_name_two_addresses_share_is_not_guessed() {
        let people = [
            person("Sam Lee", "sam1@example.test"),
            person("Sam Lee", "sam2@example.test"),
        ];
        let out = compose("@Sam Lee see above", &people, "");
        assert!(!out.html.contains("OWAAM"));
        assert!(out.mentioned.is_empty());
    }

    #[test]
    fn the_longest_whole_name_wins_and_each_person_counts_once() {
        let people = [
            person("Anna", "anna@example.test"),
            person("Anna Smith", "smith@example.test"),
        ];
        let out = compose("@Anna Smith and @Anna, then @anna smith again", &people, "");
        assert_eq!(out.html.matches("OWAAM").count(), 3);
        assert_eq!(out.mentioned, vec![people[1].clone(), people[0].clone()]);
    }

    #[test]
    fn known_people_come_from_the_message_and_never_include_you() {
        let source = json!({
            "from": "Sam", "fromAddress": "sam@example.test",
            "to": [{"emailAddress": {"name": "Me", "address": "ME@example.test"}},
                   {"emailAddress": {"name": "Casey", "address": "casey@example.test"}}],
            "cc": [{"emailAddress": {"address": "noname@example.test"}}]
        });
        let extra = [
            person("Sam again", "SAM@example.test"),
            person("Robin", "robin@example.test"),
        ];
        let people = known_people(&source, &extra, "me@example.test");
        assert_eq!(
            people,
            vec![
                person("Sam", "sam@example.test"),
                person("Casey", "casey@example.test"),
                person("Robin", "robin@example.test")
            ]
        );
        assert_eq!(
            not_among(&people, &[person("x", "Casey@example.test")]),
            vec![people[0].clone(), people[2].clone()]
        );
    }

    #[test]
    fn the_signature_drops_scripts_handlers_and_unsafe_links() {
        let sig = sanitize_signature(concat!(
            r#"<div onclick="x()" style="color:red"><b>Alex</b><script>alert(1)</script></div>"#,
            r#"<a href="javascript:alert(1)">bad</a> <a href="https://ok.test" target="_blank">ok</a>"#,
            r#"<a href="mailto:a@b.test">mail</a><img src="http://x.test/a.png"><img src="https://x.test/b.png" onerror="y()" width="10">"#,
            r#"<span style="background:url(javascript:alert(1))">s</span><span style="width: expression(alert(1))">e</span>"#,
            r#"<iframe src="https://x.test"></iframe><style>p{}</style><font face="Arial">font</font><o:p></o:p>"#,
            r#"<table style="border:0"><tbody><tr><td colspan="2" style="padding:0">cell</td></tr></tbody></table>"#
        ));
        assert_eq!(
            sig,
            concat!(
                r#"<div style="color:red"><b>Alex</b></div>"#,
                r#"<a>bad</a> <a href="https://ok.test">ok</a>"#,
                r#"<a href="mailto:a@b.test">mail</a><img src="https://x.test/b.png" width="10">"#,
                r#"<span>s</span><span>e</span>"#,
                r#"font"#,
                r#"<table style="border:0"><tbody><tr><td colspan="2" style="padding:0">cell</td></tr></tbody></table>"#
            )
        );
        for bad in [
            "script",
            "onclick",
            "onerror",
            "javascript",
            "expression",
            "iframe",
            "<style",
        ] {
            assert!(!sig.contains(bad), "{bad} in {sig}");
        }
        // Sanitizing again changes nothing.
        assert_eq!(sanitize_signature(&sig), sig);
    }

    #[test]
    fn the_signature_loses_empty_lines_at_either_end() {
        let sig = sanitize_signature(
            "<br><p>&nbsp;</p><div><div><br></div><div>Alex Taylor</div><div>&nbsp;</div></div><p></p><br> ",
        );
        assert_eq!(sig, "<div><div>Alex Taylor</div></div>");
        assert_eq!(sanitize_signature("<p>&nbsp;</p><br>"), "");
    }

    #[test]
    fn the_signature_follows_one_empty_line_once() {
        let out = compose("Thanks", &[], "<br><div>Alex</div><script>x</script>");
        let expected = format!(
            r#"{}<div><br></div><div id="connect-signature"><div>Alex</div></div>"#,
            p("Thanks")
        );
        assert_eq!(out.html, expected);
        assert_eq!(with_signature(&out.html, "<div>Alex</div>"), expected);
        // No signature saved: none is added.
        assert_eq!(compose("Thanks", &[], "  ").html, p("Thanks"));
    }

    #[test]
    fn the_setting_is_capped_and_sanitized() {
        assert_eq!(
            signature_setting(&json!("<div>Alex<script>x</script></div>")).unwrap(),
            "<div>Alex</div>"
        );
        let long = "a".repeat(SIGNATURE_MAX + 1);
        let e = signature_setting(&json!(long)).unwrap_err();
        assert_eq!(
            (e.code.as_str(), e.field.as_deref()),
            ("validation", Some("mailSignature"))
        );
        assert_eq!(signature_setting(&json!(1)).unwrap_err().code, "validation");
    }

    /// The `href` and `id` of the first mention anchor.
    fn regex_anchor(html: &str) -> (String, String) {
        let start = html.find("<a href=\"").unwrap() + 9;
        let href_end = start + html[start..].find('"').unwrap();
        let id_start = href_end + html[href_end..].find("id=\"").unwrap() + 4;
        let id_end = id_start + html[id_start..].find('"').unwrap();
        (
            html[start..href_end].to_string(),
            html[id_start..id_end].to_string(),
        )
    }
}
