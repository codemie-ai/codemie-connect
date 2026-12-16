//! An Outlook message as the Inbox reading pane draws it: its own HTML (`uniqueBody`), reduced
//! to safe formatting (paragraphs, bold and italic, lists, tables, quotes, links) and cut short
//! like [`message_text::for_ai`] cuts its text: no signature, legal disclaimer or "Sent from…"
//! line, and no pictures at all (a remote one is a tracker, an inline `cid:` one can't load).
//! The window draws it in a frame that runs no script (`ui/workspace/mail-frame.js`).
use super::mail_html::{self, Node};
use super::message_text;
use dom_query::{Document, NodeRef};
use url::Url;

/// Whether the window draws messages' HTML: where a link's click in its frame is known to reach
/// the navigation guard (WebKit, macOS). Elsewhere the reading pane shows the short text.
pub const SUPPORTED: bool = cfg!(target_os = "macos");

/// The longest message HTML kept and drawn; a longer one shows as text.
pub const HTML_MAX: usize = 1_000_000;

/// Elements kept with their allowed attributes; any other element is replaced by its content.
const KEPT: &[&str] = &[
    "p",
    "div",
    "span",
    "br",
    "b",
    "strong",
    "i",
    "em",
    "u",
    "s",
    "strike",
    "del",
    "sub",
    "sup",
    "blockquote",
    "ul",
    "ol",
    "li",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "td",
    "th",
    "caption",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "pre",
    "code",
    "a",
];

/// Elements dropped with everything in them: script and style, embedded and active content,
/// forms, and every kind of picture.
const DROPPED: &[&str] = &[
    "script", "style", "link", "meta", "base", "head", "title", "iframe", "frame", "frameset",
    "object", "embed", "applet", "param", "noscript", "template", "form", "input", "button",
    "textarea", "select", "option", "optgroup", "label", "svg", "math", "img", "picture", "source",
    "image", "map", "area", "audio", "video", "track", "canvas", "xml", "dialog",
];

/// Attributes kept per element (besides `style` everywhere and `href` on links).
fn layout_attr(element: &str, attr: &str) -> bool {
    match element {
        "td" | "th" => matches!(attr, "colspan" | "rowspan" | "align" | "valign"),
        "table" => matches!(attr, "border" | "cellpadding" | "cellspacing" | "align"),
        "tr" => matches!(attr, "align" | "valign"),
        "ol" => matches!(attr, "start" | "type"),
        "ul" => attr == "type",
        "li" => attr == "value",
        "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => attr == "align",
        _ => false,
    }
}

/// Inline style properties kept: colour, weight, slant, decoration, alignment, size and the box
/// (margin, padding, border). Never position, display, a background picture or `behavior`.
fn style_property(name: &str) -> bool {
    matches!(
        name,
        "color"
            | "background-color"
            | "font-weight"
            | "font-style"
            | "text-decoration"
            | "text-decoration-line"
            | "text-align"
            | "text-indent"
            | "vertical-align"
            | "font-size"
            | "border-collapse"
    ) || ["margin", "padding", "border"]
        .iter()
        .any(|p| name == *p || name.starts_with(&format!("{p}-")))
        && !name.starts_with("border-image")
}

/// A style value without a way to load or run anything: no `url(…)`, `expression(…)`, escapes,
/// comments or `!important`; the only functions are colours.
fn style_value(value: &str) -> bool {
    let lower = value.to_lowercase();
    if lower.is_empty()
        || lower.contains(['\\', '<', '>', '@', '!', '"', '\'', ';', '{', '}'])
        || lower.contains("/*")
        || lower.contains("javascript")
        || lower.contains("expression")
    {
        return false;
    }
    let mut rest = lower.as_str();
    while let Some(open) = rest.find('(') {
        let name = rest[..open]
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .next()
            .unwrap_or("");
        if !matches!(name, "rgb" | "rgba" | "hsl" | "hsla") {
            return false;
        }
        rest = &rest[open + 1..];
    }
    true
}

/// `style` with only the kept properties and safe values; empty when none is left.
fn clean_style(style: &str) -> String {
    style
        .split(';')
        .filter_map(|d| {
            let (name, value) = d.split_once(':')?;
            let name = name.trim().to_lowercase();
            let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
            (style_property(&name) && style_value(&value)).then(|| format!("{name}:{value}"))
        })
        .collect::<Vec<_>>()
        .join(";")
}

/// The real address behind an Outlook safe link
/// (`https://<region>.safelinks.protection.outlook.com/?url=<address>&data=…`); any other address
/// as it is.
fn unwrap_safelink(href: &str) -> String {
    let Ok(url) = Url::parse(href.trim()) else {
        return href.trim().to_string();
    };
    let safelink = url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|h| h.ends_with(".safelinks.protection.outlook.com"));
    if safelink {
        if let Some((_, target)) = url.query_pairs().find(|(k, _)| k == "url") {
            return target.trim().to_string();
        }
    }
    href.trim().to_string()
}

/// A link's address when it may be one: `https`, `http` or `mailto`, a safe link unwrapped.
fn link_address(href: &str) -> Option<String> {
    let address = unwrap_safelink(href);
    (mail_html::safe_url(&address, &["https://", "http://", "mailto:"])
        && !address.chars().any(char::is_control))
    .then_some(address)
}

fn attrs_of(n: &NodeRef, name: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for a in n.attrs() {
        let key = a.name.local.to_lowercase();
        let value = a.value.to_string();
        match key.as_str() {
            "style" => {
                let style = clean_style(&value);
                if !style.is_empty() {
                    out.push((key, style));
                }
            }
            "href" if name == "a" => {
                if let Some(address) = link_address(&value) {
                    out.push((key, address));
                }
            }
            k if layout_attr(name, k) && !value.contains(['<', '>']) => {
                out.push((key, value.trim().to_string()));
            }
            _ => {}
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
        // Comments (Outlook's `<!--[if mso]>` blocks among them) and anything else not an element.
        let Some(name) = child.node_name() else {
            continue;
        };
        let name = name.to_lowercase();
        if DROPPED.contains(&name.as_str()) {
            continue;
        }
        let attrs = attrs_of(&child, &name);
        // A link without an address it may have is its text.
        if !KEPT.contains(&name.as_str())
            || (name == "a" && !attrs.iter().any(|(k, _)| k == "href"))
        {
            walk(&child, out);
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

/// Elements that start a line of their own; a table's cells share their row's line.
const BLOCKS: &[&str] = &[
    "p",
    "div",
    "li",
    "ul",
    "ol",
    "table",
    "thead",
    "tbody",
    "tfoot",
    "tr",
    "caption",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "blockquote",
    "pre",
    "hr",
];

/// The text lines of a message's HTML, as Outlook's text of it has them, each with the path (child
/// indexes from the top) of the node it starts at.
#[derive(Default)]
struct Lines {
    lines: Vec<(String, Vec<usize>)>,
    text: String,
    start: Option<Vec<usize>>,
}

impl Lines {
    fn open(&mut self, path: &[usize]) {
        if self.start.is_none() {
            self.start = Some(path.to_vec());
        }
    }
    /// Ends the line: kept when it has text (a non-breaking space counts, as in an Outlook empty
    /// paragraph) or ended at a line break, so empty lines stay where Outlook has them.
    fn end(&mut self, at_break: bool) {
        if let Some(start) = self.start.take() {
            let shows = self.text.chars().any(|c| !c.is_ascii_whitespace());
            if shows || at_break {
                let line = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
                self.lines.push((line, start));
            }
        }
        self.text.clear();
    }
    fn collect(&mut self, nodes: &[Node], path: &mut Vec<usize>) {
        for (i, n) in nodes.iter().enumerate() {
            path.push(i);
            match n {
                Node::Text(t) => {
                    self.open(path);
                    self.text.push_str(t);
                }
                Node::Element { name, .. } if name == "br" => {
                    self.open(path);
                    self.end(true);
                    self.open(path);
                }
                Node::Element { name, children, .. } if BLOCKS.contains(&name.as_str()) => {
                    self.end(false);
                    self.open(path);
                    self.collect(children, path);
                    self.end(false);
                }
                Node::Element { name, children, .. } => {
                    if matches!(name.as_str(), "td" | "th") && !self.text.is_empty() {
                        self.text.push(' ');
                    }
                    self.open(path);
                    self.collect(children, path);
                }
            }
            path.pop();
        }
    }
}

/// Removes the node at `path` and everything after it in document order.
fn cut_at(nodes: &mut Vec<Node>, path: &[usize]) {
    let Some((&first, rest)) = path.split_first() else {
        return;
    };
    if rest.is_empty() {
        nodes.truncate(first);
        return;
    }
    nodes.truncate(first + 1);
    if let Some(Node::Element { children, .. }) = nodes.get_mut(first) {
        cut_at(children, rest);
    }
}

/// Where the message's own text ends, as a path into `nodes`: the first line of its signature,
/// legal disclaimer or trailing "Sent from…" lines, found as [`message_text::for_ai`] finds them.
fn short_end(nodes: &[Node]) -> Option<Vec<usize>> {
    let mut lines = Lines::default();
    lines.collect(nodes, &mut Vec::new());
    lines.end(false);
    let lines = lines.lines;
    let junk = |l: &str| message_text::is_sent_from(l) || message_text::is_image_placeholder(l);
    let own: Vec<usize> = (0..lines.len()).filter(|&i| !junk(&lines[i].0)).collect();
    let texts: Vec<&str> = own.iter().map(|&i| lines[i].0.as_str()).collect();
    let kept = message_text::kept_lines(&texts);
    let mut end = own.get(kept).copied().unwrap_or(lines.len());
    // Empty and "Sent from…" lines just before the cut go with it.
    while end > 0 && (lines[end - 1].0.trim().is_empty() || junk(&lines[end - 1].0)) {
        end -= 1;
    }
    lines.get(end).map(|(_, path)| path.clone())
}

/// An `<a>` with its address as `link(address)` gives it, opening in a new window, the real
/// address as its tooltip.
fn finish_links(nodes: &mut [Node], link: &dyn Fn(&str) -> String) {
    for n in nodes {
        if let Node::Element {
            name,
            attrs,
            children,
        } = n
        {
            if name == "a" {
                if let Some(i) = attrs.iter().position(|(k, _)| k == "href") {
                    let address = attrs[i].1.clone();
                    attrs[i].1 = link(&address);
                    attrs.push(("title".into(), address));
                    attrs.push(("target".into(), "_blank".into()));
                    attrs.push(("rel".into(), "noopener noreferrer".into()));
                }
            }
            finish_links(children, link);
        }
    }
}

/// `html` (an Outlook message's `uniqueBody`) as the reading pane draws it: safe formatting only,
/// cut before the signature and disclaimer, each link's address made by `link`. `None` when
/// nothing shows (or the HTML is too long to draw).
pub fn reading_html(html: &str, link: &dyn Fn(&str) -> String) -> Option<String> {
    if html.trim().is_empty() || html.len() > HTML_MAX {
        return None;
    }
    let doc = Document::fragment(html);
    let mut nodes = Vec::new();
    walk(&doc.root(), &mut nodes);
    if let Some(end) = short_end(&nodes) {
        cut_at(&mut nodes, &end);
    }
    mail_html::trim(&mut nodes, true);
    mail_html::trim(&mut nodes, false);
    finish_links(&mut nodes, link);
    let mut out = String::new();
    mail_html::render(&nodes, &mut out);
    (!out.trim().is_empty() && nodes.iter().any(|n| !mail_html::blank(n))).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(address: &str) -> String {
        address.to_string()
    }

    fn short(html: &str) -> String {
        reading_html(html, &same).unwrap_or_default()
    }

    /// Outlook desktop's HTML: `MsoNormal` paragraphs in a `WordSection1` div, an `<o:p>` in each,
    /// a list, a table, a signature in a layout table with a logo, then the company's notice.
    const OUTLOOK: &str = r##"<html xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office"><head><meta http-equiv="Content-Type" content="text/html; charset=utf-8"><style><!--
p.MsoNormal {margin:0cm; font-size:11.0pt; font-family:"Calibri",sans-serif;}
--></style><!--[if gte mso 9]><xml><o:shapedefaults v:ext="edit" spidmax="1026" /></xml><![endif]--><script>alert(1)</script></head>
<body lang="EN-US" link="#0563C1" style="word-wrap:break-word" onload="steal()">
<div class="WordSection1">
<p class="MsoNormal">Hi Nikita,<o:p></o:p></p>
<p class="MsoNormal"><o:p>&nbsp;</o:p></p>
<p class="MsoNormal">Please approve the budget for <b>ABCD-EFGH</b>, details in the <a href="https://eur01.safelinks.protection.outlook.com/?url=https%3A%2F%2Fexample.com%2Fdeck%3Fv%3D2&amp;data=05%7C02%7C&amp;reserved=0" onclick="steal()">deck</a>.<o:p></o:p></p>
<ul style="margin-top:0cm" type="disc">
<li class="MsoListParagraph" style="margin-left:0cm;mso-list:l0 level1 lfo1">Licenses: <i>20 seats</i><o:p></o:p></li>
<li class="MsoListParagraph" style="margin-left:0cm;mso-list:l0 level1 lfo1">Hosting<o:p></o:p></li>
</ul>
<table class="MsoTableGrid" border="1" cellspacing="0" cellpadding="0" style="border-collapse:collapse;border:none;position:absolute;background-image:url(https://tracker.example/t.gif)">
<tr><td width="200" valign="top" style="border:solid windowtext 1.0pt;padding:0cm 5.4pt 0cm 5.4pt"><p class="MsoNormal"><b>Item</b><o:p></o:p></p></td><td valign="top"><p class="MsoNormal"><b>Cost</b><o:p></o:p></p></td></tr>
<tr><td valign="top"><p class="MsoNormal">Licenses<o:p></o:p></p></td><td valign="top"><p class="MsoNormal">$12,000<o:p></o:p></p></td></tr>
</table>
<p class="MsoNormal"><o:p>&nbsp;</o:p></p>
<p class="MsoNormal">Thanks,<o:p></o:p></p>
<p class="MsoNormal">Ilya<o:p></o:p></p>
<p class="MsoNormal"><o:p>&nbsp;</o:p></p>
<table class="MsoNormalTable" border="0" cellspacing="0" cellpadding="0"><tr><td style="padding:0cm 0cm 0cm 0cm">
<p class="MsoNormal"><b><span style="font-size:10.0pt;color:#39C2D7">ILYA BOYKO</span></b><o:p></o:p></p>
<p class="MsoNormal"><span style="font-size:9.0pt">Senior Solution Architect</span><o:p></o:p></p>
</td></tr><tr><td>
<p class="MsoNormal"><span style="font-size:9.0pt">Office: +49 69 332-961-44 &nbsp; Cell: +49 171 3138 204</span><o:p></o:p></p>
<p class="MsoNormal"><span style="font-size:9.0pt">Email: <a href="mailto:ilya@example.com">ilya@example.com</a></span><o:p></o:p></p>
<p class="MsoNormal"><a href="https://teams.microsoft.com/l/chat/0/0?users=ilya@example.com">Call On Teams</a><o:p></o:p></p>
</td></tr></table>
<p class="MsoNormal"><img width="148" height="40" src="cid:image002.png@01DCC6A7.02B92B40" alt="logo"><img src="https://tracker.example/open.gif"><o:p></o:p></p>
<p class="MsoNormal"><o:p>&nbsp;</o:p></p>
<p class="MsoNormal"><b>CONFIDENTIALITY CAUTION AND DISCLAIMER</b><o:p></o:p></p>
<p class="MsoNormal">This message is intended only for the use of the individual(s) or entity(ies) to which it is addressed.<o:p></o:p></p>
</div></body></html>"##;

    #[test]
    fn an_outlook_mail_keeps_its_formatting_and_ends_before_the_signature() {
        let html = short(OUTLOOK);
        // Formatting stays: bold, italic, the list and the table.
        assert!(html.contains("<b>ABCD-EFGH</b>"), "{html}");
        assert!(html.contains("<li"), "{html}");
        assert!(html.contains("<i>20 seats</i>"), "{html}");
        assert!(
            html.contains(r#"<table border="1" cellspacing="0" cellpadding="0" style="border-collapse:collapse;border:none">"#),
            "{html}"
        );
        assert!(html.contains("<td valign=\"top\" style=\"border:solid windowtext 1.0pt;padding:0cm 5.4pt 0cm 5.4pt\"><p><b>Item</b></p></td>"), "{html}");
        assert!(html.contains("$12,000"));
        // The safe link is unwrapped to its real address, and opens in a new window.
        assert!(
            html.contains(r#"<a href="https://example.com/deck?v=2" title="https://example.com/deck?v=2" target="_blank" rel="noopener noreferrer">deck</a>"#),
            "{html}"
        );
        // It ends with the table: no closing, signature, logo or notice.
        assert!(html.ends_with("</tbody></table></div>"), "{html}");
        for gone in [
            "Thanks,",
            "ILYA BOYKO",
            "Office:",
            "ilya@example.com",
            "CONFIDENTIALITY",
            "intended only",
        ] {
            assert!(!html.contains(gone), "{gone} in {html}");
        }
        // Nothing that runs, loads or positions.
        for gone in [
            "<script",
            "alert",
            "onclick",
            "onload",
            "steal",
            "<img",
            "cid:",
            "tracker",
            "<style",
            "MsoNormal",
            "position",
            "url(",
            "mso-",
            "<o:p",
            "class=",
            "width=",
            "<html",
            "<body",
        ] {
            assert!(!html.contains(gone), "{gone} in {html}");
        }
        assert!(html.starts_with("<div><p>Hi Nikita,</p>"), "{html}");
    }

    #[test]
    fn a_new_outlook_mail_with_a_signature_div_and_get_outlook_line_is_short() {
        let html = r#"<div class="elementToProof" style="font-family: Aptos, Aptos_EmbeddedFont, Calibri, Helvetica, sans-serif; font-size: 12pt; color: rgb(0, 0, 0);">Hi Ann,</div>
<div class="elementToProof" style="font-size: 12pt;"><br></div>
<div class="elementToProof" style="font-size: 12pt; color: rgb(0, 0, 0);">The numbers look right, see the <a href="https://example.com/q3" data-auth="NotApplicable" id="LPlnk1">Q3 plan</a>. <u>Approved</u> as sent.</div>
<div class="elementToProof"><br></div>
<div id="Signature"><div>Best regards,</div><div>Ann Lee</div><div>Finance Manager | +1 555 0100 | ann@example.com</div></div>
<div><br></div>
<div id="ms-outlook-mobile-signature">Get <a href="https://aka.ms/o0ukef">Outlook for iOS</a></div>"#;
        let short = short(html);
        assert_eq!(
            short,
            r#"<div style="font-size:12pt;color:rgb(0, 0, 0)">Hi Ann,</div>
<div style="font-size:12pt"><br></div>
<div style="font-size:12pt;color:rgb(0, 0, 0)">The numbers look right, see the <a href="https://example.com/q3" title="https://example.com/q3" target="_blank" rel="noopener noreferrer">Q3 plan</a>. <u>Approved</u> as sent.</div>"#
        );
    }

    #[test]
    fn a_closing_inside_one_paragraph_is_cut_at_its_line_break() {
        let html = "<p>Can you send the Q3 report by Friday? We need it for the review.<br><br>Best regards,<br>Ann Lee<br>+1 555 0100</p><p>Sent from my iPhone</p>";
        assert_eq!(
            short(html),
            "<p>Can you send the Q3 report by Friday? We need it for the review.</p>"
        );
        // A trailing "Sent from…" line goes even without a signature.
        assert_eq!(
            short("<div>Approved.</div><div><br></div><div>Sent from my iPhone</div>"),
            "<div>Approved.</div>"
        );
    }

    #[test]
    fn a_mail_that_is_all_closing_and_one_without_a_signature_stay_whole() {
        assert_eq!(short("<p>Thanks!<br>Bob</p>"), "<p>Thanks!<br>Bob</p>");
        let quote = "<p>See below:</p><blockquote><p>Can we <em>meet</em> on <s>Monday</s> Tuesday?</p></blockquote><pre><code>x = 1</code></pre><h2>Plan</h2><ol start=\"3\"><li>One</li></ol><hr>";
        assert_eq!(short(quote), quote.replace("<hr>", ""));
    }

    #[test]
    fn scripts_handlers_forms_frames_and_unsafe_links_go() {
        let html = r#"<p onclick="x()" onmouseover="y()">Hi <a href="javascript:alert(1)">click</a> <a href=" JAVASCRIPT:alert(1)">two</a> <a href="data:text/html,x">three</a> <a href="file:///etc/passwd">four</a> <a href="https://eur01.safelinks.protection.outlook.com/?url=javascript%3Aalert(1)">five</a> <a href="mailto:ann@example.com">Ann</a></p>
<iframe src="https://evil.example"></iframe><object data="x"></object><embed src="x"><form action="https://evil.example"><input name="pw"><button>Go</button></form>
<svg><script>alert(1)</script></svg><math><mi>x</mi></math><picture><source srcset="https://t.example/a.png"><img src="https://t.example/a.png"></picture>
<div style="background:url(https://t.example/b.png);color:red;behavior:url(x.htc);width:expression(alert(1));font-size:12pt !important;color:rgb(1,2,3);margin:0 0 0 1em;-moz-binding:url(x)">styled</div>
<table background="https://t.example/c.png"><tr><td background="https://t.example/d.png">cell</td></tr></table>"#;
        let out = short(html);
        for gone in [
            "onclick",
            "onmouseover",
            "javascript",
            "JAVASCRIPT",
            "data:",
            "file:",
            "iframe",
            "evil",
            "<object",
            "<embed",
            "<form",
            "<input",
            "<button",
            "<svg",
            "<math",
            "alert",
            "<img",
            "<source",
            "t.example",
            "background",
            "behavior",
            "expression",
            "important",
            "binding",
        ] {
            assert!(!out.contains(gone), "{gone} in {out}");
        }
        assert!(
            out.contains(r#"<p>Hi click two three four five <a href="mailto:ann@example.com""#),
            "{out}"
        );
        assert!(
            out.contains(
                r#"<div style="color:red;color:rgb(1,2,3);margin:0 0 0 1em">styled</div>"#
            ),
            "{out}"
        );
        assert!(out.contains("<td>cell</td>"), "{out}");
    }

    #[test]
    fn links_are_made_by_the_caller_and_text_is_escaped() {
        let html = r#"<p>&lt;script&gt; &amp; <a href="https://example.com/?a=1&amp;b=&quot;2&quot;">x</a></p>"#;
        let out = reading_html(html, &|a| format!("connect-link://open?u={}", a.len())).unwrap();
        assert_eq!(
            out,
            r#"<p>&lt;script&gt; &amp; <a href="connect-link://open?u=30" title="https://example.com/?a=1&amp;b=&quot;2&quot;" target="_blank" rel="noopener noreferrer">x</a></p>"#
        );
    }

    #[test]
    fn nothing_to_show_is_none() {
        assert_eq!(reading_html("", &same), None);
        assert_eq!(
            reading_html("<p>&nbsp;</p><img src=\"cid:x\">", &same),
            None
        );
        assert_eq!(
            reading_html("<style>p{}</style><script>x</script>", &same),
            None
        );
        assert_eq!(
            reading_html(&format!("<p>{}</p>", "a".repeat(HTML_MAX)), &same),
            None
        );
    }

    #[test]
    fn safelinks_are_unwrapped_only_on_outlook_hosts() {
        assert_eq!(
            unwrap_safelink("https://nam12.safelinks.protection.outlook.com/?url=https%3A%2F%2Fexample.com%2Fa%3Fb%3D1&data=05"),
            "https://example.com/a?b=1"
        );
        let other =
            "https://safelinks.protection.outlook.com.evil.test/?url=https%3A%2F%2Fexample.com";
        assert_eq!(unwrap_safelink(other), other);
        assert_eq!(
            unwrap_safelink("https://example.com/?url=https%3A%2F%2Fx.test"),
            "https://example.com/?url=https%3A%2F%2Fx.test"
        );
    }
}
