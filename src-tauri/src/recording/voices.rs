//! Naming the recording's remote voices (spec §8). Per voice the first answer wins: a name the
//! person picked, the Teams transcript's votes, the Teams window's speaking-ring votes, the other
//! person of a 1:1 call, then "Speaker N". The mic track is always the person ([`NameFrom::Me`]).
#![allow(dead_code)] // The final pass (plan task 7b) names the voices.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// A Teams-transcript name needs this share of the voice's matched lines...
pub const TEAMS_MIN_SHARE: f32 = 0.6;
/// ...and this many of them.
pub const TEAMS_MIN_LINES: usize = 3;

/// How a line's speaker name was found, as the transcript shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NameFrom {
    Me,
    Picked,
    TeamsTranscript,
    TeamsWindow,
    OneToOne,
    Unknown,
}

#[derive(Debug, Clone, Default)]
pub struct NamingInput {
    /// The person's own name: the mic track.
    pub me: String,
    /// The remote voices the diarizer found (from 1). Only these are named.
    pub voices: BTreeSet<u8>,
    pub picked: BTreeMap<u8, String>,
    /// Per voice: the Teams name its lines matched most, that name's share of its matched lines,
    /// and how many lines matched.
    pub teams_votes: BTreeMap<u8, (String, f32, usize)>,
    /// Per voice: how often Teams lit each name's tile while it spoke.
    pub ring_votes: BTreeMap<u8, BTreeMap<String, usize>>,
    /// The other person, when the call was one to one.
    pub one_to_one: Option<String>,
}

/// A name for each voice in `input.voices`, and how it was found.
pub fn name_voices(input: &NamingInput) -> BTreeMap<u8, (String, NameFrom)> {
    input
        .voices
        .iter()
        .map(|&v| {
            let picked = input.picked.get(&v).map(|n| (n.clone(), NameFrom::Picked));
            let teams = input
                .teams_votes
                .get(&v)
                .filter(|(_, share, lines)| *share >= TEAMS_MIN_SHARE && *lines >= TEAMS_MIN_LINES)
                .map(|(n, ..)| (n.clone(), NameFrom::TeamsTranscript));
            let ring = input
                .ring_votes
                .get(&v)
                .and_then(top)
                .map(|n| (n, NameFrom::TeamsWindow));
            let one = input.one_to_one.clone().map(|n| (n, NameFrom::OneToOne));
            let name = picked
                .or(teams)
                .or(ring)
                .or(one)
                .unwrap_or_else(|| (format!("Speaker {v}"), NameFrom::Unknown));
            (v, name)
        })
        .collect()
}

/// The name with the most votes, unless another has as many.
fn top(votes: &BTreeMap<String, usize>) -> Option<String> {
    let most = *votes.values().max()?;
    let mut at_most = votes.iter().filter(|(_, &n)| n == most);
    match (at_most.next(), at_most.next()) {
        (Some((name, _)), None) if most > 0 => Some(name.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &str) -> String {
        v.to_string()
    }

    #[test]
    fn naming_order_picked_beats_teams_beats_ring_beats_one_to_one() {
        let mut input = NamingInput {
            me: s("Taylor"),
            voices: [1, 2, 3, 4].into(),
            picked: [(1, s("Ann"))].into(),
            teams_votes: [
                (1, (s("Bob"), 0.9, 5)),
                (2, (s("Bob"), 0.7, 3)),
                // Under 60% of the matched lines, or under 3 lines: no answer.
                (3, (s("Dan"), 0.5, 10)),
                (4, (s("Gus"), 0.9, 2)),
            ]
            .into(),
            ring_votes: [
                (1, [(s("Cid"), 4)].into()),
                (2, [(s("Cid"), 3)].into()),
                (3, [(s("Eve"), 2), (s("Fay"), 1)].into()),
                // A tie: no answer.
                (4, [(s("Hal"), 1), (s("Ian"), 1)].into()),
            ]
            .into(),
            one_to_one: Some(s("Joe")),
        };
        let names = name_voices(&input);
        assert_eq!(names[&1], (s("Ann"), NameFrom::Picked));
        assert_eq!(names[&2], (s("Bob"), NameFrom::TeamsTranscript));
        assert_eq!(names[&3], (s("Eve"), NameFrom::TeamsWindow));
        assert_eq!(names[&4], (s("Joe"), NameFrom::OneToOne));
        assert_eq!(names.len(), 4);

        input.one_to_one = None;
        assert_eq!(name_voices(&input)[&4], (s("Speaker 4"), NameFrom::Unknown));
    }
}
