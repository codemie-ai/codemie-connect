//! The full text of an Outlook message. Sync keeps only Graph's `bodyPreview` (at most 255
//! characters); the message's own text (`uniqueBody`, without the quoted thread) is read on
//! demand, once, and kept as a `message_text` record beside the message: keyed by the message's
//! id and account, with the message's revision (its `changeKey`) when it was read, so a sync
//! never overwrites it and a changed message is read again. It is message text like the synced
//! preview, never a token. The reading pane shows it whole (`message_text` operation); drafts
//! and summaries give Claude [`for_ai`]'s trimmed copy.
use super::{
    ai_jobs::{body_text, mail_body_url},
    models::*,
    repository::{self, Repository},
    Core,
};
use serde_json::{json, Value};

/// The record kind of a stored message text. Never in a snapshot or a delta: its source is not
/// a synced one (`repository::visible_where`) and `changes_since` skips its log rows.
pub const KIND: &str = "message_text";

/// The stored text of `message`, when it was read from the message as it is now.
pub(super) fn stored(r: &Repository, message: &Record) -> Option<String> {
    let kept = r
        .record(KIND, &message.id, message.connection_id.as_deref(), None)
        .ok()?;
    (kept.revision == message.revision)
        .then(|| kept.data["text"].as_str().map(String::from))
        .flatten()
}

/// Keeps `text` as the full text of `message` as it is now. No revision bump: no view shows
/// the record, and the window asks for it.
pub(super) fn store(r: &mut Repository, message: &Record, text: &str) -> Result<()> {
    r.put_record_unversioned(&Record {
        id: message.id.clone(),
        kind: KIND.into(),
        connection_id: message.connection_id.clone(),
        workspace_id: None,
        source: KIND.into(),
        revision: message.revision.clone(),
        updated_at: now(),
        data: json!({ "text": text }),
    })
}

impl Core {
    /// The full text of the Outlook message `message`: the stored one, else read from Microsoft
    /// now and stored. `Ok(None)` when the message has no text to read (no provider id or an
    /// empty body); an error when it could not be read.
    pub(super) async fn message_full_text(
        &self,
        c: &Connection,
        message: &Record,
    ) -> Result<Option<String>> {
        if let Some(text) = stored(&*self.repo()?, message) {
            return Ok(Some(text));
        }
        let Some(provider_id) = message.data["providerId"]
            .as_str()
            .filter(|p| !p.is_empty())
        else {
            return Ok(None);
        };
        let answer = self
            .graph_reads
            .get(self, c, &mail_body_url(provider_id))
            .await?;
        let text = body_text(&answer);
        if let Some(text) = &text {
            store(&mut *self.repo()?, message, text)?;
        }
        Ok(text)
    }

    /// `message_text {sourceId}` (read-only): the full text of an Outlook message in the active
    /// workspace, `{text}`; `text` is null when the message has none to read. Fails like a
    /// Graph read when Microsoft can't be reached; the window then keeps the preview.
    pub(super) async fn message_text(&self, req: &Request) -> Result<Value> {
        let (w, c) = self.active_workspace(req, true)?;
        let c = c.ok_or_else(|| WorkspaceError::new("needs_login", "Connect Microsoft."))?;
        let rid = required(&req.data, "sourceId", 2000)?;
        let message = self.repo()?.record("message", rid, Some(&c.id), None)?;
        if message.data["channel"] != "mail"
            || !repository::source_available(&message)
            || !repository::record_selected(&message, &w)
            || !repository::source_permitted(&message, &c)
        {
            return Err(WorkspaceError::new(
                "permission_required",
                "This message is not available in this workspace.",
            ));
        }
        let text = self.message_full_text(&c, &message).await?;
        Ok(json!({ "text": text }))
    }
}

/// A message's text as Claude is given it for drafts and summaries: without its signature (from
/// the first clear signature marker to the end) and without "Sent from…" lines and legal
/// disclaimers. When cutting the signature would take more than [`MAX_CUT`] of what is left,
/// only the disclaimers and "Sent from…" lines go, so a short "Regards, X" mail keeps its words.
pub fn for_ai(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !is_sent_from(l)).collect();
    let lines = &lines[..disclaimer_start(&lines).unwrap_or(lines.len())];
    let base = joined(lines);
    let Some(cut) = signature_start(lines) else {
        return base;
    };
    let kept = joined(&lines[..cut]);
    let (all, left) = (weight(&base), weight(&kept));
    if all == 0 || (all - left) as f64 > MAX_CUT * all as f64 {
        base
    } else {
        kept
    }
}

/// The largest share of a message a signature cut may take.
const MAX_CUT: f64 = 0.6;
/// Words a line after a closing may hold and still be a name, title or contact line.
const SIGNATURE_LINE_WORDS: usize = 8;
/// Lines a signature after a closing may hold.
const SIGNATURE_LINES: usize = 10;

/// Closing lines (lowercase, without the trailing comma or full stop) that start a signature.
const CLOSINGS: &[&str] = &[
    "best regards",
    "kind regards",
    "warm regards",
    "warmest regards",
    "regards",
    "with regards",
    "with best regards",
    "with kind regards",
    "many regards",
    "thanks and regards",
    "thanks & regards",
    "thanks and best regards",
    "best wishes",
    "all the best",
    "best",
    "br",
    "kr",
    "cheers",
    "thanks",
    "thank you",
    "many thanks",
    "thanks in advance",
    "sincerely",
    "yours sincerely",
    "yours truly",
    "yours faithfully",
    "respectfully",
    "спасибо",
    "большое спасибо",
    "заранее спасибо",
    "благодарю",
    "с уважением",
    "с наилучшими пожеланиями",
    "всего доброго",
    "всего хорошего",
    "дякую",
    "щиро дякую",
    "наперед дякую",
    "з повагою",
    "з найкращими побажаннями",
    "всього найкращого",
    "всього доброго",
];

/// How legal and confidentiality notices begin (lowercase).
const DISCLAIMERS: &[&str] = &[
    "confidentiality notice",
    "confidentiality note",
    "confidential notice",
    "disclaimer",
    "legal disclaimer",
    "important notice",
    "privileged and confidential",
    "this email and any attachments",
    "this e-mail and any attachments",
    "this email and any files",
    "this e-mail and any files",
    "this message and any attachments",
    "this email (including any attachments)",
    "this e-mail (including any attachments)",
    "this message (including any attachments)",
    "this email is confidential",
    "this e-mail is confidential",
    "this message is confidential",
    "this communication is confidential",
    "this email contains confidential",
    "this e-mail contains confidential",
    "this message contains confidential",
    "this email may contain confidential",
    "this e-mail may contain confidential",
    "this message may contain confidential",
    "the information contained in this",
    "the information in this email",
    "the information in this e-mail",
    "the information in this message",
    "if you are not the intended recipient",
    "конфиденциальн",
    "данное сообщение и",
    "это сообщение и любые",
    "это письмо и любые",
    "информация, содержащаяся в",
    "конфіденційн",
    "це повідомлення та",
    "цей лист та",
    "інформація, що міститься",
];

/// "Sent from my iPhone", "Get Outlook for iOS" and the like, in English, Russian and Ukrainian.
fn is_sent_from(line: &str) -> bool {
    let t = line.trim().to_lowercase();
    let short = t.split_whitespace().count() <= 8;
    short
        && [
            "sent from ",
            "get outlook for ",
            "отправлено с ",
            "отправлено из ",
            "надіслано з ",
            "надіслано із ",
        ]
        .iter()
        .any(|p| t.starts_with(p))
}

/// Where a legal notice begins: a line that opens a paragraph with one of [`DISCLAIMERS`], after
/// some text (a notice before any text is a banner, not a footer).
fn disclaimer_start(lines: &[&str]) -> Option<usize> {
    (1..lines.len()).find(|&i| {
        let t = lines[i].trim().trim_start_matches(['*', '_', '-', ' ']);
        let t = t.to_lowercase();
        lines[i - 1].trim().is_empty()
            && lines[..i].iter().any(|l| !l.trim().is_empty())
            && DISCLAIMERS.iter().any(|d| t.starts_with(d))
    })
}

/// Where the signature begins: a "--" delimiter line, or a closing line followed only by short
/// name, title and contact lines.
fn signature_start(lines: &[&str]) -> Option<usize> {
    (0..lines.len()).find(|&i| {
        let t = lines[i].trim();
        if t == "--" || t == "—" || t == "__" {
            return true;
        }
        is_closing(t) && {
            let after: Vec<&str> = lines[i + 1..]
                .iter()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .collect();
            after.len() <= SIGNATURE_LINES && after.iter().all(|l| is_signature_line(l))
        }
    })
}

/// A closing line: one of [`CLOSINGS`] alone, or with a comma and a short name ("Regards, Ann").
fn is_closing(line: &str) -> bool {
    let t = line.trim_end_matches([',', '.', '!', ' ']).to_lowercase();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if CLOSINGS.contains(&t.as_str()) {
        return true;
    }
    t.split_once(',').is_some_and(|(closing, name)| {
        CLOSINGS.contains(&closing.trim())
            && (1..=3).contains(&name.split_whitespace().count())
            && name.chars().any(char::is_alphabetic)
    })
}

/// A line a signature holds: a name, a title, a company, a phone number, an address or link; not
/// a sentence of more than [`SIGNATURE_LINE_WORDS`] words, and not a list item.
fn is_signature_line(line: &str) -> bool {
    let list_item = line.starts_with(['-', '*', '•'])
        || line.split_once(['.', ')']).is_some_and(|(n, rest)| {
            !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) && rest.starts_with(' ')
        });
    let words = line
        .split(|c: char| c.is_whitespace() || matches!(c, '|' | ',' | ';' | '/'))
        .filter(|w| {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric());
            w.chars().count() > 1
                && w.chars()
                    .all(|c| c.is_alphabetic() || matches!(c, '-' | '\''))
        })
        .count();
    !list_item && words <= SIGNATURE_LINE_WORDS
}

fn joined(lines: &[&str]) -> String {
    lines.join("\n").trim().to_string()
}

/// How much text there is, whitespace not counted.
fn weight(text: &str) -> usize {
    text.chars().filter(|c| !c.is_whitespace()).count()
}

/// Removes stored message texts whose message is gone (a sync dropped it, or an account was
/// signed out of before the cleanup on disconnect existed).
pub(super) fn prune_orphans(db: &rusqlite::Connection) -> rusqlite::Result<usize> {
    db.execute(
        "DELETE FROM records WHERE kind='message_text' AND NOT EXISTS (SELECT 1 FROM records m WHERE m.kind='message' AND m.id=records.id AND m.connection_id=records.connection_id AND m.workspace_id='')",
        [],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_english_signature_with_title_and_contacts_is_cut() {
        let text = "Hi Taylor,\n\nCan you approve the Q3 budget by Friday? The board meets on Monday and we need the final numbers before then.\n\nBest regards,\nAnn Lee\nSenior Finance Manager | EPAM Systems\n+1 555 0100 | ann.lee@example.test\nhttps://example.test";
        assert_eq!(
            for_ai(text),
            "Hi Taylor,\n\nCan you approve the Q3 budget by Friday? The board meets on Monday and we need the final numbers before then."
        );
    }

    #[test]
    fn a_russian_signature_is_cut() {
        let text = "Привет!\n\nПодтверди, пожалуйста, бюджет на третий квартал до пятницы, иначе мы не успеем согласовать закупку с поставщиком.\n\nС уважением,\nАнна Ли\nРуководитель финансового отдела\nтел. +7 900 000 00 00";
        assert_eq!(
            for_ai(text),
            "Привет!\n\nПодтверди, пожалуйста, бюджет на третий квартал до пятницы, иначе мы не успеем согласовать закупку с поставщиком."
        );
    }

    #[test]
    fn a_ukrainian_signature_and_sent_from_line_are_cut() {
        let text = "Доброго дня!\n\nНадішліть, будь ласка, оновлений кошторис проєкту до четверга, щоб ми встигли погодити його з клієнтом.\n\nЗ повагою,\nОлена Коваль\nМенеджер проєкту\n\nНадіслано з iPhone";
        assert_eq!(
            for_ai(text),
            "Доброго дня!\n\nНадішліть, будь ласка, оновлений кошторис проєкту до четверга, щоб ми встигли погодити його з клієнтом."
        );
    }

    #[test]
    fn a_short_regards_mail_keeps_its_content() {
        assert_eq!(for_ai("Approved.\n\nRegards, Bob"), "Approved.");
        assert_eq!(for_ai("Thanks!\nBob"), "Thanks!\nBob");
        // A longer one loses only the sign-off.
        assert_eq!(
            for_ai("Hi Ann, the numbers look right to me and I approve the budget as sent.\n\nRegards, Bob"),
            "Hi Ann, the numbers look right to me and I approve the budget as sent."
        );
    }

    #[test]
    fn a_closing_followed_by_a_sentence_is_not_a_signature() {
        let text = "Hi Ann,\n\nThanks\n\nI looked at the numbers and there is one more thing we should discuss before Friday's review.";
        assert_eq!(for_ai(text), text);
        // Nor one followed by a list.
        let list = "Thanks\n\nAgenda for tomorrow:\n- Budget\n- Hiring plan";
        assert_eq!(for_ai(list), list);
    }

    #[test]
    fn a_dash_dash_delimiter_starts_the_signature() {
        let text = "Can you send the report by Friday? We need it for the quarterly review with the client.\n-- \nAnn Lee\nAnything after the delimiter goes, even a long line like this one here today.";
        assert_eq!(
            for_ai(text),
            "Can you send the report by Friday? We need it for the quarterly review with the client."
        );
    }

    #[test]
    fn a_disclaimer_and_get_outlook_line_go_even_when_the_rest_is_kept() {
        let text = "Approved.\nBob\n\nGet Outlook for iOS\n\nCONFIDENTIALITY NOTICE: This email and any attachments are for the sole use of the intended recipient and may contain confidential information. If you are not the intended recipient, please delete it.";
        assert_eq!(for_ai(text), "Approved.\nBob");
        let ru = "Согласовано, можно закупать.\n\nС уважением,\nИван\n\nДанное сообщение и любые приложения к нему являются конфиденциальными.";
        assert_eq!(for_ai(ru), "Согласовано, можно закупать.");
    }

    #[test]
    fn a_banner_before_the_text_is_not_a_disclaimer() {
        let text = "The information contained in this message came from outside the company.\n\nCan we meet on Tuesday to go over the plan?";
        assert_eq!(for_ai(text), text);
    }

    fn record(kind: &str, id: &str, revision: &str, data: Value) -> Record {
        Record {
            id: id.into(),
            kind: kind.into(),
            connection_id: Some("acct".into()),
            workspace_id: None,
            source: if kind == "message" {
                "mail:inbox"
            } else {
                KIND
            }
            .into(),
            revision: revision.into(),
            updated_at: 1,
            data,
        }
    }

    #[test]
    fn a_stored_text_follows_its_message_and_goes_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let mut r = Repository::open(&path).unwrap();
        let kept = record(
            "message",
            "m1",
            "ck-1",
            json!({"channel": "mail", "text": "Hi"}),
        );
        let gone = record(
            "message",
            "m2",
            "ck-1",
            json!({"channel": "mail", "text": "Bye"}),
        );
        r.put_records(&[kept.clone(), gone.clone()]).unwrap();
        store(&mut r, &kept, "Hi Ann, the whole text.").unwrap();
        store(&mut r, &gone, "Bye, the whole text.").unwrap();
        assert_eq!(
            stored(&r, &kept).as_deref(),
            Some("Hi Ann, the whole text.")
        );
        // A changed message (another changeKey) has no stored text until it is read again.
        let changed = record("message", "m1", "ck-2", json!({}));
        assert_eq!(stored(&r, &changed), None);
        // The text of a message that is gone is removed when the workspace opens.
        r.db_for_tests()
            .execute("DELETE FROM records WHERE kind='message' AND id='m2'", [])
            .unwrap();
        drop(r);
        let r = Repository::open(&path).unwrap();
        assert!(stored(&r, &kept).is_some());
        assert!(r.record(KIND, "m2", Some("acct"), None).is_err());
    }

    #[test]
    fn text_without_a_signature_is_unchanged() {
        let text = "Hi Taylor, can we review the Q3 budget this week?";
        assert_eq!(for_ai(text), text);
        assert_eq!(for_ai(""), "");
    }
}
