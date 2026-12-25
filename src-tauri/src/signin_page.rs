//! The page a browser shows after a sign-in, the same for Microsoft and for CodeMie. It loads
//! nothing. Its words are Connect's own, never somebody else's, and they are escaped all the same.

const TEMPLATE: &str = include_str!("signin_page.html");

/// The styles show the one that fits the state.
const TICK_AND_CROSS: &str = r#"<svg class="icon-success" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round" stroke-linejoin="round"><path d="M5 12.5l4.5 4.5L19 7.5"/></svg>
    <svg class="icon-error" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M7 7l10 10M17 7L7 17"/></svg>"#;
const INFO: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.4" stroke-linecap="round"><path d="M12 11v6M12 7h.01"/></svg>"#;
const NEUTRAL_STYLE: &str = r#"
[data-state="neutral"] .status { background: rgba(127,127,127,.14); color: var(--muted); }"#;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum State {
    Success,
    Error,
    /// Neither: with an icon in grey.
    Neutral,
}

/// A few words in a frame under the text.
pub(crate) struct Hint {
    /// `hint-success` or `hint-error`: not shown in the other state.
    pub class: &'static str,
    /// An `<svg>`.
    pub icon: &'static str,
    pub text: &'static str,
}

/// After a sign-in that didn't work.
pub(crate) const UNCHANGED: Hint = Hint {
    class: "hint-error",
    icon: r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M12 8v5M12 16.5h.01"/><circle cx="12" cy="12" r="9.5"/></svg>"#,
    text: "Nothing was changed in your account",
};

pub(crate) struct Page<'a> {
    pub state: State,
    pub title: &'static str,
    pub message: &'static str,
    pub hints: &'a [Hint],
    pub footer: &'static str,
    /// Its script, if it has one, and the nonce that lets this and the styles through its policy.
    pub script: Option<(&'a str, &'static str)>,
}

pub(crate) fn html(page: &Page<'_>) -> String {
    let (state, icons, style) = match page.state {
        State::Success => ("success", TICK_AND_CROSS, ""),
        State::Error => ("error", TICK_AND_CROSS, ""),
        State::Neutral => ("neutral", INFO, NEUTRAL_STYLE),
    };
    let hints = page.hints.iter().map(|hint| {
        let Hint { class, icon, text } = hint;
        format!(r#"<div class="hint {class}">{icon}{}</div>"#, escaped(text))
    });
    let (nonce, script) = match page.script {
        Some((nonce, script)) => {
            let nonce = format!(r#" nonce="{}""#, escaped(nonce));
            let script = format!("<script{nonce}>\n{script}\n</script>\n");
            (nonce, script)
        }
        None => Default::default(),
    };
    // Title and message go last so their text can never introduce another placeholder.
    TEMPLATE
        .replace("{{NONCE}}", &nonce)
        .replace("{{STATE}}", state)
        .replace("{{STYLE}}", style)
        .replace("{{ICONS}}", icons)
        .replace("{{HINTS}}", &hints.collect::<Vec<_>>().join("\n  "))
        .replace("{{FOOTER}}", &escaped(page.footer))
        .replace("{{SCRIPT}}", &script)
        .replace("{{TITLE}}", &escaped(page.title))
        .replace("{{MESSAGE}}", &escaped(page.message))
}

fn escaped(v: &str) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_has_a_script_only_when_it_is_given_one_and_every_text_is_escaped() {
        let hints = [Hint {
            class: "hint-success",
            icon: "<svg></svg>",
            text: "<i>'hint'</i>",
        }];
        for state in [State::Success, State::Error, State::Neutral] {
            let mut page = Page {
                state,
                title: "<b>\"title\"</b>",
                message: "<script>a & b</script>",
                hints: &hints,
                footer: "<u>foot</u>",
                script: None,
            };
            let plain = html(&page);
            for text in [
                "<h1>&lt;b&gt;&quot;title&quot;&lt;/b&gt;</h1>",
                "<title>&lt;b&gt;&quot;title&quot;&lt;/b&gt; · CodeMie Connect</title>",
                "<p>&lt;script&gt;a &amp; b&lt;/script&gt;</p>",
                "<svg></svg>&lt;i&gt;&#39;hint&#39;&lt;/i&gt;</div>",
                "<footer>&lt;u&gt;foot&lt;/u&gt;</footer>",
            ] {
                assert!(plain.contains(text), "{text}");
            }
            assert!(
                !plain.contains("<script") && !plain.contains("nonce") && !plain.contains("{{")
            );
            assert_eq!(
                plain.contains("<svg class=\"icon-success\""),
                state != State::Neutral
            );
            page.script = Some(("n-1", "go();"));
            let scripted = html(&page);
            assert!(scripted.contains("<style nonce=\"n-1\">"));
            assert!(scripted.contains("<script nonce=\"n-1\">\ngo();\n</script>\n</body>"));
        }
    }
}
