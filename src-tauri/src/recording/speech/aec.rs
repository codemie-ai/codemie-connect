//! Echo cancellation of the mic track after the call (spec §7), with the remote track as the
//! reference: the `aec3` crate (WebRTC AEC3 in Rust). It runs only when the remote's echo is
//! found on the mic; with headphones there is none, and the mic track is left as it is.
use super::{vad, RATE};

/// The best delay's normalized correlation between remote and mic must reach this...
pub const MIN_CORRELATION: f32 = 0.35;
/// ...and the echo's gain (mic over remote at that delay) this...
pub const MIN_GAIN: f32 = 0.05;
/// ...with at least this much remote talk (s) to judge by.
pub const MIN_REMOTE_TALK_S: f64 = 5.0;
/// The longest speaker-to-mic delay searched (ms).
pub const MAX_DELAY_MS: usize = 500;

/// The mic track with the remote's echo removed, or `None` when no echo is found (delay
/// correlation under [`MIN_CORRELATION`], gain under [`MIN_GAIN`], or under [`MIN_REMOTE_TALK_S`]
/// of remote talk). Both tracks are 16 kHz mono and start together.
pub fn cancel(mic: &[f32], remote: &[f32]) -> Option<Vec<f32>> {
    let delay_ms = echo_delay_ms(mic, remote)?;
    match run_aec3(mic, remote, delay_ms) {
        Ok(out) => Some(out),
        Err(e) => {
            crate::commands::logger::write_line(
                &format!(
                    "Recording: echo cancellation failed, the mic track is used as it is: {e}"
                ),
                "stderr",
            );
            None
        }
    }
}

/// The delay search runs on audio decimated to 4 kHz...
const DECIMATE: usize = 4;
/// ...over at most this much remote talk (s).
const SEARCH_S: f64 = 20.0;

/// The speaker-to-mic delay (ms) when the remote's echo is on the mic.
fn echo_delay_ms(mic: &[f32], remote: &[f32]) -> Option<i32> {
    let talk = vad::utterances(remote, RATE);
    let rate = f64::from(RATE);
    if talk.iter().map(|r| r.len()).sum::<usize>() < (MIN_REMOTE_TALK_S * rate) as usize {
        return None;
    }
    let down = |x: &[f32]| -> Vec<f32> {
        x.chunks(DECIMATE)
            .map(|c| c.iter().sum::<f32>() / c.len() as f32)
            .collect()
    };
    let (m, r) = (down(mic), down(remote));
    let max_lag = MAX_DELAY_MS * RATE as usize / 1000 / DECIMATE;
    // Remote talk to search, in decimated samples, leaving room for the longest delay.
    let mut spans = Vec::new();
    let mut budget = (SEARCH_S * rate) as usize / DECIMATE;
    for t in &talk {
        let (a, b) = (
            t.start / DECIMATE,
            (t.end / DECIMATE).min(m.len().saturating_sub(max_lag)),
        );
        if a >= b || budget == 0 {
            continue;
        }
        let b = b.min(a + budget);
        budget -= b - a;
        spans.push(a..b);
    }
    let xx: f32 = spans
        .iter()
        .flat_map(|s| &r[s.clone()])
        .map(|v| v * v)
        .sum();
    let (mut best, mut best_xy, mut best_corr) = (0, 0.0f32, 0.0f32);
    for lag in 0..=max_lag {
        let (mut xy, mut yy) = (0.0f32, 0.0f32);
        for s in &spans {
            for t in s.clone() {
                let y = m[t + lag];
                xy += r[t] * y;
                yy += y * y;
            }
        }
        let corr = xy.abs() / (xx * yy).sqrt().max(f32::MIN_POSITIVE);
        if corr > best_corr {
            (best, best_xy, best_corr) = (lag, xy, corr);
        }
    }
    let gain = best_xy.abs() / xx.max(f32::MIN_POSITIVE);
    (best_corr >= MIN_CORRELATION && gain >= MIN_GAIN)
        .then(|| (best * DECIMATE * 1000 / RATE as usize) as i32)
}

/// WebRTC AEC3 over the whole call, 10 ms at a time, with its high-pass filter on and noise
/// suppression and gain control off: the result is for speech recognition, not for listening.
fn run_aec3(mic: &[f32], remote: &[f32], delay_ms: i32) -> Result<Vec<f32>, String> {
    use aec3::nodes::audio::AudioFormat;
    use aec3::pipelines::linear;
    let format = AudioFormat::ten_ms(RATE, 1);
    let mut aec = linear::builder(format, format)
        .initial_delay_ms(delay_ms)
        .enable_noise_suppression(false)
        .enable_gain_controller2(false)
        .build()
        .map_err(|e| format!("{e:?}"))?;
    let n = format.sample_count();
    let frame = |x: &[f32], at: usize| -> Vec<f32> {
        let mut f = vec![0.0; n];
        if at < x.len() {
            let k = (x.len() - at).min(n);
            f[..k].copy_from_slice(&x[at..at + k]);
        }
        f
    };
    let mut out = Vec::with_capacity(mic.len());
    let mut processed = vec![0.0; n];
    for at in (0..mic.len()).step_by(n) {
        aec.handle_render_frame(&frame(remote, at))
            .map_err(|e| format!("{e:?}"))?;
        let k = (mic.len() - at).min(n);
        if aec
            .process_capture_frame(&frame(mic, at), &mut processed)
            .map_err(|e| format!("{e:?}"))?
        {
            out.extend_from_slice(&processed[..k]);
        } else {
            out.extend(std::iter::repeat_n(0.0, k));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic speech-like noise: 200 ms syllables, 100 ms gaps.
    fn talk(seconds: f64, seed: u32) -> Vec<f32> {
        let mut x = seed;
        (0..(seconds * f64::from(RATE)) as usize)
            .map(|i| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
                let t = i as f64 / f64::from(RATE);
                if (t % 0.3) < 0.2 {
                    noise * 0.5
                } else {
                    0.0
                }
            })
            .collect()
    }

    fn delayed(x: &[f32], samples: usize, gain: f32) -> Vec<f32> {
        let mut out = vec![0.0; x.len()];
        for (i, v) in x.iter().enumerate() {
            if let Some(o) = out.get_mut(i + samples) {
                *o = v * gain;
            }
        }
        out
    }

    fn mix(a: &[f32], b: &[f32]) -> Vec<f32> {
        a.iter().zip(b).map(|(x, y)| x + y).collect()
    }

    fn energy(x: &[f32]) -> f32 {
        x.iter().map(|v| v * v).sum()
    }

    #[test]
    fn no_echo_found_returns_none() {
        let remote = talk(8.0, 1);
        // Headphones: the mic hears only the person.
        assert!(cancel(&talk(8.0, 2), &remote).is_none());
        // Too little remote talk to judge.
        let short = [talk(3.0, 1), vec![0.0; 5 * RATE as usize]].concat();
        let mic = mix(&delayed(&short, 1_600, 0.5), &talk(8.0, 2));
        assert!(cancel(&mic, &short).is_none());
        // An echo too faint to matter (gain 0.03).
        assert!(cancel(&delayed(&remote, 1_600, 0.03), &remote).is_none());
    }

    #[test]
    fn found_echo_is_cancelled() {
        let remote = talk(8.0, 1);
        let mic = delayed(&remote, 1_600, 0.5);
        let out = cancel(&mic, &remote).expect("the echo is found");
        assert_eq!(out.len(), mic.len());
        let tail = mic.len() / 2;
        assert!(
            energy(&out[tail..]) < energy(&mic[tail..]) * 0.1,
            "{} vs {}",
            energy(&out[tail..]),
            energy(&mic[tail..])
        );
    }
}
