//! Cuts a track into utterances with an adaptive energy detector, no model (spike: it matched
//! Silero VAD on the fixtures). 30 ms frames; the noise floor falls to a quieter frame at once and
//! rises 0.05 dB a frame (2 dB a frame after digital silence, until it reaches the sound again);
//! a frame is speech above floor + 12 dB. An utterance ends after
//! [`SILENCE_S`] without speech and is cut at [`FORCE_S`]; each gets [`PAD_S`] of context, and
//! speech shorter than [`MIN_S`] is dropped.
use std::ops::Range;

pub const FRAME_S: f64 = 0.03;
pub const SILENCE_S: f64 = 0.8;
pub const FORCE_S: f64 = 25.0;
pub const PAD_S: f64 = 0.2;
pub const MIN_S: f64 = 0.25;
const ABOVE_FLOOR_DB: f32 = 12.0;
const FLOOR_RISE_DB: f32 = 0.05;
const FLOOR_MIN_DB: f32 = -90.0;
/// Below this a frame is digital silence (a mute's zeros), not a quiet room.
const SILENT_DB: f32 = -85.0;
/// How fast the floor rises after digital silence, until a frame isn't above it as speech is.
const CATCH_UP_DB: f32 = 2.0;

/// The utterances of `pcm` (mono at `rate`), as sample ranges in order. Pieces cut at
/// [`FORCE_S`] follow each other with no gap and no overlap.
pub fn utterances(pcm: &[f32], rate: u32) -> Vec<Range<usize>> {
    let mut vad = Vad::new(rate);
    vad.push(pcm);
    vad.finish()
}

/// [`utterances`] of a track fed a piece at a time (a whole track needn't be in memory): the
/// same cuts however it is split.
pub struct Vad {
    rate: u32,
    frame: usize,
    hangover: usize,
    force: usize,
    min: usize,
    /// The samples of a frame not yet complete.
    part: Vec<f32>,
    /// Frames seen, and samples.
    frames: usize,
    len: usize,
    floor: Option<f32>,
    /// Digital silence set the floor and no frame since has been short of speech: it rises at
    /// [`CATCH_UP_DB`].
    catching_up: bool,
    open: Option<usize>,
    last: usize,
    /// Frame spans [first, end) of speech, and whether each ended by force.
    spans: Vec<(usize, usize, bool)>,
}

impl Vad {
    pub fn new(rate: u32) -> Vad {
        let frames = |s: f64| (s / FRAME_S).ceil() as usize;
        Vad {
            rate,
            frame: ((f64::from(rate) * FRAME_S) as usize).max(1),
            hangover: frames(SILENCE_S),
            force: frames(FORCE_S),
            min: frames(MIN_S),
            part: Vec::new(),
            frames: 0,
            len: 0,
            floor: None,
            catching_up: false,
            open: None,
            last: 0,
            spans: Vec::new(),
        }
    }

    /// The track's next samples.
    pub fn push(&mut self, mut pcm: &[f32]) {
        self.len += pcm.len();
        if !self.part.is_empty() {
            let take = (self.frame - self.part.len()).min(pcm.len());
            self.part.extend_from_slice(&pcm[..take]);
            pcm = &pcm[take..];
            if self.part.len() < self.frame {
                return;
            }
            let part = std::mem::take(&mut self.part);
            self.step(&part);
        }
        let mut frames = pcm.chunks_exact(self.frame);
        for f in frames.by_ref() {
            self.step(f);
        }
        self.part.extend_from_slice(frames.remainder());
    }

    /// One whole frame.
    fn step(&mut self, f: &[f32]) {
        let i = self.frames;
        self.frames += 1;
        let db = 10.0 * (f.iter().map(|x| x * x).sum::<f32>() / f.len() as f32 + 1e-10).log10();
        // After a mute's zeros the room's noise would count as speech for about 20 s while the
        // floor climbs back: it catches up fast until a frame is short of speech.
        let rise = if self.catching_up {
            CATCH_UP_DB
        } else {
            FLOOR_RISE_DB
        };
        let fl = match self.floor {
            Some(fl) if db > fl => db.min(fl + rise),
            _ => db,
        }
        .max(FLOOR_MIN_DB);
        if db < SILENT_DB {
            self.catching_up = true;
        } else if db <= fl + ABOVE_FLOOR_DB {
            self.catching_up = false;
        }
        self.floor = Some(fl);
        if db > fl + ABOVE_FLOOR_DB {
            self.open.get_or_insert(i);
            self.last = i;
        }
        if let Some(first) = self.open {
            if i - self.last >= self.hangover {
                self.spans.push((first, self.last + 1, false));
                self.open = None;
            } else if i + 1 - first >= self.force {
                self.spans.push((first, i + 1, true));
                self.open = None;
            }
        }
    }

    /// The utterances of everything pushed (a last frame left incomplete isn't looked at).
    pub fn finish(mut self) -> Vec<Range<usize>> {
        if let Some(first) = self.open {
            self.spans.push((first, self.last + 1, false));
        }
        let pad = (PAD_S * f64::from(self.rate)) as usize;
        let frame = self.frame;
        let mut out: Vec<Range<usize>> = Vec::new();
        for (first, end, forced) in self.spans.into_iter().filter(|s| s.1 - s.0 >= self.min) {
            let floor = out.last().map_or(0, |r| r.end);
            let start = (first * frame).saturating_sub(pad).max(floor);
            let end = if forced {
                end * frame
            } else {
                (end * frame + pad).min(self.len)
            };
            out.push(start..end);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16_000;

    fn silence(s: f64) -> Vec<f32> {
        vec![0.0; (s * f64::from(RATE)) as usize]
    }

    /// Speech-like: 200 ms syllables of a tone with 100 ms gaps.
    fn talk(s: f64) -> Vec<f32> {
        (0..(s * f64::from(RATE)) as usize)
            .map(|i| {
                let t = i as f64 / f64::from(RATE);
                if (t % 0.3) < 0.2 {
                    (0.3 * (t * 2.0 * std::f64::consts::PI * 220.0).sin()) as f32
                } else {
                    0.0
                }
            })
            .collect()
    }

    fn secs(r: &Range<usize>) -> (f64, f64) {
        (
            r.start as f64 / f64::from(RATE),
            r.end as f64 / f64::from(RATE),
        )
    }

    fn near(got: f64, want: f64) -> bool {
        (got - want).abs() <= 0.1
    }

    /// Room noise at about -50 dB.
    fn room(s: f64) -> Vec<f32> {
        let mut x = 0x1234_5678_u32;
        (0..(s * f64::from(RATE)) as usize)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.011
            })
            .collect()
    }

    /// The mic muted (zeros) and unmuted at 15 s: the room's noise after it is taken for speech
    /// for a moment at most (it was until the end, 25 s); the words at 25 s are found.
    #[test]
    fn room_noise_after_an_unmute_is_not_speech() {
        let pcm = [room(5.0), silence(10.0), room(10.0), talk(2.0), room(3.0)].concat();
        let cuts: Vec<(f64, f64)> = utterances(&pcm, RATE).iter().map(secs).collect();
        assert!(
            cuts.iter().all(|c| c.0 >= 24.0 || c.1 <= 16.0),
            "the room after the unmute: {cuts:?}"
        );
        let words = cuts.iter().find(|c| c.0 >= 24.0).expect("the words");
        assert!(near(words.0, 24.8) && words.1 <= 27.5, "{cuts:?}");
    }

    #[test]
    fn utterance_cut_on_0_8s_silence_and_forced_at_25s() {
        // 0.5 s of silence doesn't cut, 1 s does; a 0.1 s blip is dropped.
        let pcm = [
            silence(1.0),
            talk(2.0),
            silence(0.5),
            talk(2.0),
            silence(1.0),
            talk(2.0),
            silence(2.0),
            talk(0.1),
            silence(1.0),
        ]
        .concat();
        let cuts: Vec<(f64, f64)> = utterances(&pcm, RATE).iter().map(secs).collect();
        assert_eq!(cuts.len(), 2, "{cuts:?}");
        assert!(near(cuts[0].0, 0.8) && near(cuts[0].1, 5.7), "{cuts:?}");
        assert!(near(cuts[1].0, 6.3) && near(cuts[1].1, 8.7), "{cuts:?}");

        // 30 s without a pause: cut at 25 s, the rest follows at once.
        let pcm = [silence(1.0), talk(30.0), silence(1.0)].concat();
        let cuts = utterances(&pcm, RATE);
        assert_eq!(cuts.len(), 2, "{cuts:?}");
        let (first, second) = (secs(&cuts[0]), secs(&cuts[1]));
        assert!(near(first.0, 0.8), "{first:?}");
        assert!((first.1 - 1.0 - FORCE_S).abs() <= 0.1, "{first:?}");
        assert_eq!(cuts[0].end, cuts[1].start);
        assert!(near(second.1, 31.1), "{second:?}");
    }

    /// Fed in pieces that split frames (1 sample, a frame less one, a frame and one, a prime),
    /// the VAD cuts exactly as in one pass: a pause, a forced cut at 25 s, a dropped blip, a
    /// trailing part of a frame, and speech running to the end.
    #[test]
    fn pieces_cut_exactly_as_one_pass() {
        let pcm = [
            silence(1.0),
            talk(2.0),
            silence(1.0),
            talk(30.0),
            silence(2.0),
            talk(0.1),
            silence(1.5),
            talk(3.0),
            vec![0.0; 7],
            talk(1.0),
        ]
        .concat();
        let whole = utterances(&pcm, RATE);
        assert!(whole.len() >= 4, "{whole:?}");
        for sizes in [
            vec![1],
            vec![479],
            vec![481],
            vec![7919],
            vec![1, 480, 959, 13, 160_000],
        ] {
            let mut vad = Vad::new(RATE);
            let (mut at, mut k) = (0, 0);
            while at < pcm.len() {
                let to = (at + sizes[k % sizes.len()]).min(pcm.len());
                vad.push(&pcm[at..to]);
                (at, k) = (to, k + 1);
            }
            assert_eq!(vad.finish(), whole, "pieces of {sizes:?}");
        }
    }

    #[test]
    fn silence_and_empty_input_have_no_utterances() {
        assert!(utterances(&[], RATE).is_empty());
        assert!(utterances(&silence(5.0), RATE).is_empty());
    }
}
