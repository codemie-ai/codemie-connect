//! Which stored entry is the answer that Connect follows.
//!
//! When an answer ends, the last pair of its turn goes at the server, whoever's that is, and the
//! finished one comes to the end of the list. So neither its turn nor its place tells it from one
//! that is given to somebody else, but its key does (`Answer::key`), once its entry was seen;
//! before, it is known only while nobody else asked the same thing there. Whatever has another key
//! isn't it.
use super::streams::About;
use super::*;
use crate::plugins::services::cas::sha_hex;

#[derive(Clone)]
pub(super) struct Spot {
    turn: usize,
    /// What tells its question from others, as hashes: its words, which a guardrail can change on
    /// their way, and what Connect sent beside them (`User::raw`).
    asked: String,
    raw: String,
    /// The keys of the answers in this turn that were there before.
    before: Vec<String>,
    /// Its own one, once it was seen.
    key: Option<String>,
    /// `Answer::stamp`, as it was stored when it was seen last.
    stamp: Option<String>,
}

impl Spot {
    pub fn new(about: &About) -> Spot {
        Spot {
            turn: about.turn.index,
            asked: sha_hex(about.asked.as_bytes()),
            raw: sha_hex(history::html(&about.asked).as_bytes()),
            before: keys(&about.turn),
            key: about.key.clone(),
            stamp: None,
        }
    }

    /// The answer goes on after a decision of Connect's, and has another key from then on, and the
    /// words of its question that are stored now (`asked`). `turn`: with the other answers.
    pub fn goes_on(&mut self, turn: &Turn, asked: &str) {
        self.asked = sha_hex(asked.as_bytes());
        self.before = keys(turn);
        self.before.extend(self.key.take());
        self.stamp = None;
    }

    /// This answer in its chat, with its turn. `None`: it isn't there, or nobody can say which it is.
    pub fn look<'a>(&self, chat: &'a Chat) -> Option<(&'a Turn, &'a Answer)> {
        if self.key.is_some() {
            // The last one: an entry that was left behind without an end can stand in front of it.
            let own = chat.answers().filter(|(_, a)| a.key == self.key);
            return own.max_by_key(|(_, a)| a.at);
        }
        let turn = chat.turn(self.turn)?;
        let is_new = |a: &&Answer| a.key.as_ref().is_some_and(|key| !self.before.contains(key));
        let new = turn.answers.iter().filter(is_new);
        let is_own = |a: &&Answer| a.raw == self.raw || sha_hex(a.asked.as_bytes()) == self.asked;
        let mut own = new.filter(is_own);
        let last = own.next_back()?;
        own.all(|a| a.key == last.key).then_some((turn, last))
    }

    /// The same in a chat that was read as a whole: from then on it is known.
    pub fn find<'a>(&mut self, chat: &'a Chat) -> Option<(&'a Turn, &'a Answer)> {
        let own = self.look(chat)?;
        self.key.clone_from(&own.1.key);
        self.stamp.clone_from(&own.1.stamp);
        Some(own)
    }

    pub fn stamp(&self) -> Option<String> {
        self.stamp.clone()
    }

    pub fn is(&self, key: &Option<String>) -> bool {
        key.is_some() && self.key == *key
    }
}

fn keys(turn: &Turn) -> Vec<String> {
    turn.answers.iter().filter_map(|a| a.key.clone()).collect()
}
