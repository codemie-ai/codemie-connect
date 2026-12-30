//! What tells a stored answer from any other that can come to its place.
use super::*;

/// By the server's own number for it. Where that isn't said, by what was stored: when somebody
/// changes an answer's words in CodeMie, the new one has the date of the old one's question. The
/// entry counts as the server has it, however it is shown, and without the answer's own date: that
/// is another one when the same answer is stored once more.
pub(super) fn stamp(e: &Value, question: &User, steps: &[Step]) -> String {
    let own = match text(&e["requestId"]) {
        Some(number) => json!([number]),
        None => {
            let steps: Vec<_> = steps.iter().map(|step| &step.id).collect();
            let (date, asked) = (&question.date, &*question.text);
            json!([date, asked, e["assistantId"], e["message"], steps])
        }
    };
    sha_hex(own.to_string().as_bytes())
}
