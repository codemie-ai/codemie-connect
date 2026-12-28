//! Which answers a page was given, by the places it names them with.
//!
//! A page names an answer by its turn and its number there, and the server takes its place in the
//! chat. Either can have another answer by now: somebody answers again or clears the chat in
//! CodeMie's own window. So what is done with one at the server (a rating, a document) is done only
//! when the answer that stands there now is the one the page was given last.
use super::*;
use crate::plugins::services::cas::sha_hex;

/// The most chats that are remembered, each for one plugin.
const MANY: usize = 50;

/// A turn's index, and what tells its answers from others.
pub(super) type Marks = (usize, Vec<String>);

/// What the pages were given.
#[derive(Default)]
pub(in super::super) struct Given(VecDeque<Pages>);

/// A chat as the pages of one plugin know it.
struct Pages {
    plugin: String,
    chat: String,
    turns: HashMap<usize, Vec<String>>,
}

impl Given {
    /// The plugin gets these turns now.
    pub fn note(&mut self, plugin: &str, chat: &str, turns: impl IntoIterator<Item = Marks>) {
        let is = |p: &Pages| p.plugin == plugin && p.chat == chat;
        let known = self.0.iter().position(is).and_then(|at| self.0.remove(at));
        let mut pages = known.unwrap_or_else(|| Pages {
            plugin: plugin.into(),
            chat: chat.into(),
            turns: HashMap::new(),
        });
        pages.turns.extend(turns);
        self.0.push_back(pages);
        if self.0.len() > MANY {
            self.0.pop_front();
        }
    }

    /// Whether the plugin was given this answer at this place.
    fn is(&self, plugin: &str, chat: &str, (turn, number): (usize, usize), now: &Answer) -> bool {
        let mut all = self.0.iter();
        let pages = all.find(|p| p.plugin == plugin && p.chat == chat);
        let turn = pages.and_then(|p| p.turns.get(&turn));
        turn.and_then(|t| t.get(number)) == Some(&mark(now))
    }
}

pub(super) fn marks(turn: &Turn) -> Marks {
    (turn.index, turn.answers.iter().map(mark).collect())
}

/// An old server says nothing that tells an answer from others: then its words do.
fn mark(answer: &Answer) -> String {
    let own = answer.key.as_deref().unwrap_or(&answer.text);
    sha_hex(own.as_bytes())
}

/// Something of the answer that a page names by its turn and number, in the chat as it is now.
/// `chat` is checked.
pub(in super::super) async fn find<T>(
    c: &Codemie,
    who: &Caller,
    chat: &str,
    under: u64,
    place: (usize, usize),
    find: impl Fn(&Chat, &Answer) -> Option<T>,
) -> Result<T, Fail> {
    let gone = || Fail::of("not_found");
    let now = read(c, chat, under).await?;
    let answer = now.answer(place.0, place.1).ok_or_else(gone)?;
    if !c.held().chats.given.is(&who.p.id, chat, place, answer) {
        return Err(Fail::new(
            "not_found",
            "This answer has changed in CodeMie since you opened the chat. Open the chat again",
        ));
    }
    find(&now, answer).ok_or_else(gone)
}
