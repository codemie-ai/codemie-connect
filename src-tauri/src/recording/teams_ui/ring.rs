//! Which of the tiles' classes is Teams' speaking ring, learned per call: Teams' class names are
//! generated and change between versions, so no name is built in.
use super::Tile;
use std::collections::BTreeMap;

/// The ring must follow the remote speech at least this well (F1 of "on some tile" against "voiced").
pub const F1_MIN: f64 = 0.45;
/// The ring is on one tile at a time: a share of its showings with two or more tiles, at least.
pub const EXCLUSIVE_MIN: f64 = 0.6;
/// Seconds of remote speech needed before a class is picked.
pub const SPEECH_MIN_S: u64 = 15;
/// No pick when the runner-up's F1 is this share of the best's, or more.
pub const RUNNER_UP_ABSTAIN: f64 = 0.9;
/// The ring is off in the silences: on in at most this share of the reads without speech.
pub const QUIET_ON_MAX: f64 = 0.5;

/// The ring class, from tile reads (`(t, tiles)`) and the spans `[from, to)` the remote track had
/// speech in (seconds on one clock); `None` while it can't tell.
///
/// Per class, each read says which tiles carry it. A ring candidate must follow the speech (F1
/// of "on some tile" against "voiced" ≥ [`F1_MIN`]) and light one tile at a time (≥
/// [`EXCLUSIVE_MIN`] of its showings, counted where two or more tiles show): a layout class or
/// "video on" is on many. It must move: a class on the same tiles in every read (the user's own
/// tile's) or on in most reads without speech (over [`QUIET_ON_MAX`]) is no ring. Classes that
/// always light the same tiles are one signal (the first name stands for it); a rival signal
/// within [`RUNNER_UP_ABSTAIN`] of the best means no pick.
pub fn calibrate(
    tiles_over_time: &[(f64, Vec<Tile>)],
    voiced_spans: &[(f64, f64)],
) -> Option<String> {
    let speech: f64 = voiced_spans.iter().map(|(a, b)| (b - a).max(0.0)).sum();
    if speech < SPEECH_MIN_S as f64 {
        return None;
    }
    let n = tiles_over_time.len();
    let voiced: Vec<bool> = tiles_over_time
        .iter()
        .map(|(t, _)| voiced_spans.iter().any(|(a, b)| a <= t && t < b))
        .collect();
    // Per class, per read: which tiles (bit i: the read's i-th tile; 64 at most) carry it.
    let mut lit: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
    for (s, (_, tiles)) in tiles_over_time.iter().enumerate() {
        for (i, tile) in tiles.iter().take(64).enumerate() {
            for class in &tile.classes {
                lit.entry(class).or_insert_with(|| vec![0; n])[s] |= 1 << i;
            }
        }
    }
    let mut ranked: Vec<(f64, &str, &Vec<u64>)> = lit
        .iter()
        .filter_map(|(class, on)| {
            let (mut tp, mut fp, mut missed, mut shown, mut alone) = (0u32, 0u32, 0u32, 0u32, 0u32);
            let mut quiet = (0u32, 0u32);
            for (s, &tiles) in on.iter().enumerate() {
                if !voiced[s] {
                    quiet.0 += 1;
                    quiet.1 += u32::from(tiles != 0);
                }
                match (tiles != 0, voiced[s]) {
                    (true, true) => tp += 1,
                    (true, false) => fp += 1,
                    (false, true) => missed += 1,
                    (false, false) => {}
                }
                if tiles != 0 && tiles_over_time[s].1.len() >= 2 {
                    shown += 1;
                    alone += u32::from(tiles.count_ones() == 1);
                }
            }
            let f1 = f64::from(2 * tp) / f64::from((2 * tp + fp + missed).max(1));
            let exclusive = if shown == 0 {
                1.0
            } else {
                f64::from(alone) / f64::from(shown)
            };
            // Who carries it, by name (Teams reorders the tiles).
            let names = |s: usize| {
                let tiles = &tiles_over_time[s].1;
                let mut names: Vec<&str> = (0..tiles.len().min(64))
                    .filter(|i| on[s] >> i & 1 == 1)
                    .map(|i| tiles[i].name.as_str())
                    .collect();
                names.sort_unstable();
                names
            };
            let moves = (1..n).any(|s| names(s) != names(0));
            let quiet_off = f64::from(quiet.1) <= QUIET_ON_MAX * f64::from(quiet.0);
            (f1 >= F1_MIN && exclusive >= EXCLUSIVE_MIN && moves && quiet_off)
                .then_some((f1, *class, on))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
    let mut signals: Vec<(f64, &str, &Vec<u64>)> = Vec::new();
    for r in ranked {
        if !signals.iter().any(|s| s.2 == r.2) {
            signals.push(r);
        }
    }
    let best = signals.first()?;
    if signals
        .get(1)
        .is_some_and(|r| r.0 >= RUNNER_UP_ABSTAIN * best.0)
    {
        return None;
    }
    Some(best.1.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(name: &str, classes: &[&str]) -> Tile {
        Tile {
            name: name.into(),
            classes: classes.iter().map(|c| c.to_string()).collect(),
        }
    }

    type Reads = Vec<(f64, Vec<Tile>)>;

    /// 40 s of reads every 0.5 s with Ann, Bo and Cy on the stage; Ann talks 0–10 s and Bo 20–30 s,
    /// silence between. `extra(t, i, talking)` gives tile `i`'s other classes at time `t`.
    fn call(extra: impl Fn(f64, usize, bool) -> Vec<&'static str>) -> (Reads, Vec<(f64, f64)>) {
        let spans = vec![(0.0, 10.0), (20.0, 30.0)];
        let reads = (0..80)
            .map(|i| {
                let t = i as f64 * 0.5;
                let talking = |who: usize| match who {
                    0 => t < 10.0,
                    1 => (20.0..30.0).contains(&t),
                    _ => false,
                };
                let tiles = ["Ann", "Bo", "Cy"]
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let mut classes = vec!["tile"];
                        classes.extend(extra(t, i, talking(i)));
                        tile(name, &classes)
                    })
                    .collect();
                (t, tiles)
            })
            .collect();
        (reads, spans)
    }

    #[test]
    fn ring_class_needs_one_tile_at_a_time() {
        // "x9a" lights the talker's tile (a beat late); "stage-live" is on every tile while anyone
        // talks: it follows the speech better, but it is no ring.
        let (reads, spans) = call(|t, _, talking| {
            let anyone = t < 10.0 || (20.0..30.0).contains(&t);
            let mut c = Vec::new();
            if talking && !(t < 1.0 || (20.0..21.0).contains(&t)) {
                c.push("x9a");
            }
            if anyone {
                c.push("stage-live");
            }
            c
        });
        assert_eq!(calibrate(&reads, &spans).as_deref(), Some("x9a"));
        // With only the class that is on every tile, there's no ring.
        let (reads, spans) = call(|t, _, _| {
            if t < 10.0 || (20.0..30.0).contains(&t) {
                vec!["stage-live"]
            } else {
                vec![]
            }
        });
        assert_eq!(calibrate(&reads, &spans), None);
        // And too little speech says nothing yet.
        let short: Vec<_> = reads.iter().filter(|(t, _)| *t < 10.0).cloned().collect();
        assert_eq!(calibrate(&short, &[(0.0, 10.0)]), None);
    }

    #[test]
    fn ring_abstains_on_a_close_runner_up() {
        // "x9a" and "q7b" both light the talker's tile, "q7b" missing one read in twenty.
        let (reads, spans) = call(|t, _, talking| {
            let mut c = Vec::new();
            if talking {
                c.push("x9a");
                if (t * 2.0) as i64 % 20 != 3 {
                    c.push("q7b");
                }
            }
            c
        });
        assert_eq!(calibrate(&reads, &spans), None);
        // Two names for one signal (always together) aren't rivals.
        let (reads, spans) = call(|_, _, talking| {
            if talking {
                vec!["x9a", "x9a-anim"]
            } else {
                vec![]
            }
        });
        assert_eq!(calibrate(&reads, &spans).as_deref(), Some("x9a"));
        // A clear winner: "q7b" also lights tiles in the silences.
        let (reads, spans) = call(|t, i, talking| {
            let mut c = Vec::new();
            if talking {
                c.push("x9a");
            }
            if talking || (i == 2 && (10.0..20.0).contains(&t)) {
                c.push("q7b");
            }
            c
        });
        assert_eq!(calibrate(&reads, &spans).as_deref(), Some("x9a"));
    }

    #[test]
    fn a_class_always_on_one_tile_is_no_ring() {
        // Read as the reader reads: every 0.5 s while the remote track has speech (bursts of 2 and
        // 3 s, 4 s apart), and once 1.5 s after each. Teams lights the talker's tile ("ring") 0.7 s
        // late; "self-mirror" is always on the user's own tile, alone.
        let names = ["Me", "Ann", "Bo", "Cy"];
        let (mut reads, mut spans, mut a) = (Reads::new(), Vec::new(), 0.0);
        for burst in 0..12 {
            let b = a + if burst % 2 == 0 { 2.0 } else { 3.0 };
            spans.push((a, b));
            let talker = 1 + burst % 3;
            let mut at: Vec<f64> = (0..)
                .map(|i| a + i as f64 * 0.5)
                .take_while(|t| *t < b)
                .collect();
            at.push(b + 1.5);
            for t in at {
                let tiles = names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let mut classes = vec!["tile"];
                        if i == 0 {
                            classes.push("self-mirror");
                        }
                        if i == talker && (a + 0.7..b + 0.7).contains(&t) {
                            classes.push("ring");
                        }
                        tile(name, &classes)
                    })
                    .collect();
                reads.push((t, tiles));
            }
            a = b + 4.0;
        }
        assert_eq!(calibrate(&reads, &spans).as_deref(), Some("ring"));
    }
}
