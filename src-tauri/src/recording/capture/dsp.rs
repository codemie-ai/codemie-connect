//! A track's signal work on its writer thread: resampling a device's rate to [`RATE`], and the
//! remote track's voice flag.
use super::RATE;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Input samples on each side of an output sample.
const HALF: usize = 16;
/// Fractional positions the filter is tabulated at.
const PHASES: usize = 64;

/// Windowed-sinc resampling from `from` Hz to [`RATE`], low-passed below the lower Nyquist rate.
/// Output sample `k` is the input at time `k / RATE` from the first input sample, so a run of `n`
/// input samples gives `n * RATE / from` output samples once [`Resampler::flush`]ed.
pub struct Resampler {
    pub from: u32,
    /// Input samples per output sample.
    step: f64,
    /// Where the next output sample lies in `buf`.
    pos: f64,
    /// Input, with [`HALF`] samples of history before `pos`.
    buf: Vec<f32>,
    /// `PHASES + 1` rows of `2 * HALF` taps.
    taps: Vec<f32>,
}

impl Resampler {
    pub fn new(from: u32) -> Resampler {
        let from = from.max(1);
        let step = from as f64 / RATE as f64;
        // Cut-off in cycles per input sample: 90% of the lower Nyquist frequency.
        let cut = 0.45 * from.min(RATE) as f64 / from as f64;
        let mut taps = Vec::with_capacity((PHASES + 1) * 2 * HALF);
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            let row: Vec<f64> = (0..2 * HALF)
                .map(|j| {
                    let x = j as f64 - (HALF - 1) as f64 - frac;
                    let sinc = if x == 0.0 {
                        1.0
                    } else {
                        (std::f64::consts::PI * 2.0 * cut * x).sin()
                            / (std::f64::consts::PI * 2.0 * cut * x)
                    };
                    // Hann window over the filter's span.
                    let w = 0.5 + 0.5 * (std::f64::consts::PI * x / HALF as f64).cos();
                    sinc * w
                })
                .collect();
            let sum: f64 = row.iter().sum();
            taps.extend(row.iter().map(|v| (v / sum) as f32));
        }
        Resampler {
            from,
            step,
            pos: HALF as f64,
            buf: vec![0.0; HALF],
            taps,
        }
    }

    /// Appends `input` and the output samples it completes to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.from == RATE {
            out.extend_from_slice(input);
            return;
        }
        self.buf.extend_from_slice(input);
        while (self.pos as usize) + HALF < self.buf.len() {
            let i = self.pos as usize;
            let frac = self.pos - i as f64;
            let p = (frac * PHASES as f64).round() as usize;
            let row = &self.taps[p * 2 * HALF..(p + 1) * 2 * HALF];
            let window = &self.buf[i + 1 - HALF..=i + HALF];
            out.push(row.iter().zip(window).map(|(t, s)| t * s).sum());
            self.pos += self.step;
        }
        // Keep HALF samples of history before the next position.
        let drop = (self.pos as usize).saturating_sub(HALF);
        if drop > 0 {
            self.buf.drain(..drop);
            self.pos -= drop as f64;
        }
    }

    /// The output still owed for the input given so far (the input ends with silence).
    pub fn flush(&mut self, out: &mut Vec<f32>) {
        if self.from == RATE {
            return;
        }
        let end = self.buf.len() as f64;
        self.buf.extend(std::iter::repeat_n(0.0, HALF + 1));
        while self.pos < end {
            let i = self.pos as usize;
            let frac = self.pos - i as f64;
            let p = (frac * PHASES as f64).round() as usize;
            let row = &self.taps[p * 2 * HALF..(p + 1) * 2 * HALF];
            let window = &self.buf[i + 1 - HALF..=i + HALF];
            out.push(row.iter().zip(window).map(|(t, s)| t * s).sum());
            self.pos += self.step;
        }
        self.buf.clear();
        self.buf.resize(HALF, 0.0);
        self.pos = HALF as f64;
    }
}

/// Samples per energy frame: 30 ms.
const FRAME: usize = RATE as usize * 30 / 1000;
/// Speech is this far over the floor: +12 dB.
const OVER_FLOOR: f32 = 3.98;
/// Quiet frames before the flag clears: 0.8 s.
const HANG: u32 = 27;
/// The floor never goes below −80 dBFS, so digital silence makes no speech of a little noise.
const FLOOR_MIN: f32 = 1e-4;
/// The floor rises ~3 dB per 10 s of louder frames, and drops at once to a quieter one.
const FLOOR_RISE: f32 = 1.001;

/// "The remote track has speech now": RMS over 30 ms frames above an adaptive floor + 12 dB, kept
/// 0.8 s after the last such frame. The Teams window reader reads who speaks only while it's set.
pub struct Voice {
    flag: Arc<AtomicBool>,
    frame: Vec<f32>,
    floor: f32,
    quiet: u32,
}

impl Voice {
    pub fn new(flag: Arc<AtomicBool>) -> Voice {
        Voice {
            flag,
            frame: Vec::with_capacity(FRAME),
            floor: FLOOR_MIN * 10.0,
            quiet: HANG,
        }
    }

    pub fn push(&mut self, samples: &[f32]) {
        for &s in samples {
            self.frame.push(s);
            if self.frame.len() < FRAME {
                continue;
            }
            let rms = (self.frame.iter().map(|v| v * v).sum::<f32>() / FRAME as f32).sqrt();
            self.frame.clear();
            if rms > self.floor * OVER_FLOOR {
                self.quiet = 0;
                self.flag.store(true, Ordering::Relaxed);
            } else if self.quiet < HANG {
                self.quiet += 1;
                if self.quiet == HANG {
                    self.flag.store(false, Ordering::Relaxed);
                }
            }
            self.floor = if rms < self.floor {
                rms.max(FLOOR_MIN)
            } else {
                self.floor * FLOOR_RISE
            };
        }
    }
}
