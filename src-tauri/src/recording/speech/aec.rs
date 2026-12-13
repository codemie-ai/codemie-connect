//! Echo cancellation of the mic track after the call (spec §7), with the remote track as the
//! reference: the `aec3` crate (WebRTC AEC3 in Rust). It runs only when the remote's echo is
//! found on the mic; with headphones there is none, and the mic track is left as it is. Both
//! tracks are read from disk a block at a time and the cleaned mic is written as it goes, so
//! memory doesn't grow with the call's length.
use super::{vad, RATE};
use std::ops::Range;

/// The best delay's normalized correlation between remote and mic must reach this...
pub const MIN_CORRELATION: f32 = 0.35;
/// ...and the echo's gain (mic over remote at that delay) this...
pub const MIN_GAIN: f32 = 0.05;
/// ...with at least this much remote talk (s) to judge by.
pub const MIN_REMOTE_TALK_S: f64 = 5.0;
/// The longest speaker-to-mic delay searched (ms).
pub const MAX_DELAY_MS: usize = 500;
/// Samples echo cancellation reads of each track at a time (10 s, a whole number of 10 ms frames).
pub const BLOCK: usize = 10 * RATE as usize;
/// Samples of the remote the delay search cuts into utterances at a time (5 min).
pub const SEARCH_BLOCK: usize = 300 * RATE as usize;
/// Samples in one of the canceller's frames (10 ms).
const FRAME: usize = RATE as usize / 100;
// The blocks must be whole frames and whole decimated samples, or a block's edge would cut a
// frame (or a decimated sample) in two and change the result.
const _: () = assert!(BLOCK.is_multiple_of(FRAME) && SEARCH_BLOCK.is_multiple_of(DECIMATE));

/// A track read a block at a time: its length in samples and a reader of a range of its samples.
pub struct Track<'a> {
    pub len: usize,
    pub read: &'a mut dyn FnMut(Range<usize>) -> Result<Vec<f32>, String>,
}

/// Writes the mic track with the remote's echo removed to `out`, a block at a time, and says
/// whether it did: `false`, with nothing written, when no echo is found (delay correlation under
/// [`MIN_CORRELATION`], gain under [`MIN_GAIN`], or under [`MIN_REMOTE_TALK_S`] of remote talk).
/// Both tracks are 16 kHz mono and start together. An error (a read, a write or the canceller)
/// may come after part of the track was written.
pub fn cancel(
    mic: &mut Track,
    remote: &mut Track,
    out: &mut dyn FnMut(&[f32]) -> Result<(), String>,
) -> Result<bool, String> {
    cancel_in_blocks(mic, remote, out, BLOCK)
}

/// [`cancel`], reading `block` samples (whole frames) at a time.
fn cancel_in_blocks(
    mic: &mut Track,
    remote: &mut Track,
    out: &mut dyn FnMut(&[f32]) -> Result<(), String>,
    block: usize,
) -> Result<bool, String> {
    let Some(delay_ms) = echo_delay_ms(mic, remote)? else {
        return Ok(false);
    };
    run_aec3(mic, remote, delay_ms, out, block)?;
    Ok(true)
}

/// The delay search runs on audio decimated to 4 kHz...
const DECIMATE: usize = 4;
/// ...over at most this much remote talk (s).
const SEARCH_S: f64 = 20.0;

fn down(x: &[f32]) -> Vec<f32> {
    x.chunks(DECIMATE)
        .map(|c| c.iter().sum::<f32>() / c.len() as f32)
        .collect()
}

/// The speaker-to-mic delay (ms) when the remote's echo is on the mic. The remote is cut into
/// utterances [`SEARCH_BLOCK`] at a time until [`SEARCH_S`] of talk is found; only those spans
/// (and the mic beside them) are kept, decimated.
fn echo_delay_ms(mic: &mut Track, remote: &mut Track) -> Result<Option<i32>, String> {
    let rate = f64::from(RATE);
    let max_lag = MAX_DELAY_MS * RATE as usize / 1000 / DECIMATE;
    let mic_len = mic.len.div_ceil(DECIMATE);
    // Remote talk to search, decimated, and the mic from there on with room for the longest delay.
    let mut spans: Vec<(Vec<f32>, Vec<f32>)> = Vec::new();
    let mut budget = (SEARCH_S * rate) as usize / DECIMATE;
    let mut talked = 0usize;
    let mut from = 0;
    while from < remote.len && budget > 0 {
        let to = (from + SEARCH_BLOCK).min(remote.len);
        let pcm = (remote.read)(from..to)?;
        for t in vad::utterances(&pcm, RATE) {
            talked += t.len();
            let (a, b) = (
                (from + t.start) / DECIMATE,
                ((from + t.end) / DECIMATE).min(mic_len.saturating_sub(max_lag)),
            );
            if a >= b || budget == 0 {
                continue;
            }
            let b = b.min(a + budget);
            budget -= b - a;
            let r = down(&pcm[a * DECIMATE - from..b * DECIMATE - from]);
            let m = down(&(mic.read)(a * DECIMATE..(b + max_lag) * DECIMATE)?);
            spans.push((r, m));
        }
        from = to;
    }
    if talked < (MIN_REMOTE_TALK_S * rate) as usize {
        return Ok(None);
    }
    let xx: f32 = spans.iter().flat_map(|(r, _)| r).map(|v| v * v).sum();
    let (mut best, mut best_xy, mut best_corr) = (0, 0.0f32, 0.0f32);
    for lag in 0..=max_lag {
        let (mut xy, mut yy) = (0.0f32, 0.0f32);
        for (r, m) in &spans {
            for (t, x) in r.iter().enumerate() {
                let y = m[t + lag];
                xy += x * y;
                yy += y * y;
            }
        }
        let corr = xy.abs() / (xx * yy).sqrt().max(f32::MIN_POSITIVE);
        if corr > best_corr {
            (best, best_xy, best_corr) = (lag, xy, corr);
        }
    }
    let gain = best_xy.abs() / xx.max(f32::MIN_POSITIVE);
    Ok((best_corr >= MIN_CORRELATION && gain >= MIN_GAIN)
        .then(|| (best * DECIMATE * 1000 / RATE as usize) as i32))
}

/// WebRTC AEC3 over the whole call, 10 ms at a time and `block` samples (whole frames) read at a
/// time, with its high-pass filter on and noise suppression and gain control off: the result is
/// for speech recognition, not for listening.
fn run_aec3(
    mic: &mut Track,
    remote: &mut Track,
    delay_ms: i32,
    out: &mut dyn FnMut(&[f32]) -> Result<(), String>,
    block: usize,
) -> Result<(), String> {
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
    if n != FRAME || !block.is_multiple_of(n) {
        return Err(format!("{block} samples aren't whole {n}-sample frames"));
    }
    let frame = |x: &[f32], at: usize, f: &mut Vec<f32>| {
        f.fill(0.0);
        if at < x.len() {
            let k = (x.len() - at).min(n);
            f[..k].copy_from_slice(&x[at..at + k]);
        }
    };
    let (mut render, mut capture, mut processed) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
    let mut cleaned = Vec::with_capacity(block);
    for start in (0..mic.len).step_by(block) {
        let end = (start + block).min(mic.len);
        let m = (mic.read)(start..end)?;
        let r = if start < remote.len {
            (remote.read)(start..end.min(remote.len))?
        } else {
            Vec::new()
        };
        cleaned.clear();
        for at in (0..end - start).step_by(n) {
            frame(&r, at, &mut render);
            frame(&m, at, &mut capture);
            aec.handle_render_frame(&render)
                .map_err(|e| format!("{e:?}"))?;
            let k = (end - start - at).min(n);
            if aec
                .process_capture_frame(&capture, &mut processed)
                .map_err(|e| format!("{e:?}"))?
            {
                cleaned.extend_from_slice(&processed[..k]);
            } else {
                cleaned.extend(std::iter::repeat_n(0.0, k));
            }
        }
        out(&cleaned)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`cancel`] over two tracks in memory, the cleaned mic collected.
    fn cancel_slices(mic: &[f32], remote: &[f32]) -> Option<Vec<f32>> {
        let cut = |x: &[f32], r: Range<usize>| x[r.start.min(x.len())..r.end.min(x.len())].to_vec();
        let mut read_mic = |r: Range<usize>| Ok(cut(mic, r));
        let mut read_remote = |r: Range<usize>| Ok(cut(remote, r));
        let mut out = Vec::new();
        let found = cancel(
            &mut Track {
                len: mic.len(),
                read: &mut read_mic,
            },
            &mut Track {
                len: remote.len(),
                read: &mut read_remote,
            },
            &mut |x: &[f32]| {
                out.extend_from_slice(x);
                Ok(())
            },
        )
        .unwrap();
        found.then_some(out)
    }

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
        assert!(cancel_slices(&talk(8.0, 2), &remote).is_none());
        // Too little remote talk to judge.
        let short = [talk(3.0, 1), vec![0.0; 5 * RATE as usize]].concat();
        let mic = mix(&delayed(&short, 1_600, 0.5), &talk(8.0, 2));
        assert!(cancel_slices(&mic, &short).is_none());
        // An echo too faint to matter (gain 0.03).
        assert!(cancel_slices(&delayed(&remote, 1_600, 0.03), &remote).is_none());
    }

    /// Read and cleaned a block at a time, the mic comes out as from one pass over the whole call:
    /// the blocks are whole 10 ms frames, so the canceller sees the same frames.
    #[test]
    fn blocks_give_what_one_pass_gives() {
        let remote = talk(8.0, 1);
        // The mic ends 900 samples early: its last frame is a part of one.
        let mic = mix(
            &delayed(&remote, 1_600, 0.5),
            &talk(8.0, 2)[..remote.len() - 900],
        );
        let in_blocks = |block: usize| {
            let cut =
                |x: &[f32], r: Range<usize>| x[r.start.min(x.len())..r.end.min(x.len())].to_vec();
            let mut read_mic = |r: Range<usize>| Ok(cut(&mic, r));
            let mut read_remote = |r: Range<usize>| Ok(cut(&remote, r));
            let (mut out, mut writes) = (Vec::new(), 0);
            let found = cancel_in_blocks(
                &mut Track {
                    len: mic.len(),
                    read: &mut read_mic,
                },
                &mut Track {
                    len: remote.len(),
                    read: &mut read_remote,
                },
                &mut |x: &[f32]| {
                    out.extend_from_slice(x);
                    writes += 1;
                    Ok(())
                },
                block,
            )
            .unwrap();
            assert!(found, "the echo is found");
            (out, writes)
        };
        let (whole, one) = in_blocks(mic.len().next_multiple_of(160));
        assert_eq!(one, 1, "one pass");
        let (blocks, many) = in_blocks(7 * 160);
        assert!(many > 100, "{many} blocks");
        assert_eq!(blocks.len(), mic.len());
        assert!(blocks == whole, "the same samples");
    }

    #[test]
    fn found_echo_is_cancelled() {
        let remote = talk(8.0, 1);
        let mic = delayed(&remote, 1_600, 0.5);
        let out = cancel_slices(&mic, &remote).expect("the echo is found");
        assert_eq!(out.len(), mic.len());
        let tail = mic.len() / 2;
        assert!(
            energy(&out[tail..]) < energy(&mic[tail..]) * 0.1,
            "{} vs {}",
            energy(&out[tail..]),
            energy(&mic[tail..])
        );
    }

    /// Sample `i` of a long speech-like track, made from its index alone (no buffer): noise in
    /// 200 ms syllables with 100 ms gaps.
    fn talk_at(i: usize, seed: u32) -> f32 {
        let x = (i as u32 ^ seed)
            .wrapping_mul(2_654_435_761)
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        if i % 4_800 < 3_200 {
            ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.5
        } else {
            0.0
        }
    }

    /// What [`cancel`] held over a generated call of `len` samples with its echo: the most
    /// samples read at once, the most written at once, and all written.
    fn counted_cancel(len: usize) -> (usize, usize, usize) {
        use std::cell::Cell;
        let (largest, writes, written) = (Cell::new(0), Cell::new(0), Cell::new(0));
        let largest_at = &largest;
        let reader = move |f: fn(usize) -> f32| {
            move |r: Range<usize>| {
                let r = r.start..r.end.min(len);
                largest_at.set(largest_at.get().max(r.len()));
                Ok(r.map(f).collect())
            }
        };
        let mut remote = reader(|i| talk_at(i, 1));
        let mut mic = reader(|i| i.checked_sub(1_600).map_or(0.0, |j| 0.5 * talk_at(j, 1)));
        let found = cancel(
            &mut Track {
                len,
                read: &mut mic,
            },
            &mut Track {
                len,
                read: &mut remote,
            },
            &mut |x: &[f32]| {
                writes.set(writes.get().max(x.len()));
                written.set(written.get() + x.len());
                Ok(())
            },
        )
        .unwrap();
        assert!(found, "the echo is found");
        (largest.get(), writes.get(), written.get())
    }

    /// The tracks are read and the cleaned mic written a block at a time: what is held doesn't
    /// depend on the call's length (whole, the two tracks and the result took ≈690 MB an hour).
    #[test]
    fn a_long_call_is_cancelled_a_block_at_a_time() {
        let len = 25 * RATE as usize;
        let (read, wrote, written) = counted_cancel(len);
        assert_eq!(written, len, "the whole mic is written");
        assert!(read <= SEARCH_BLOCK, "read {read} samples at once");
        assert_eq!(wrote, BLOCK, "written {BLOCK} samples at a time");
    }

    /// A three-hour call through the canceller, its peak memory measured: run by hand in a
    /// release build (debug runs it at ≈3× real time),
    /// `cargo test --release --lib three_hour_call -- --ignored --nocapture`.
    #[test]
    #[ignore = "a three-hour call; run by hand in a release build"]
    fn three_hour_call_stays_within_a_few_blocks_of_memory() {
        let len = 3 * 3_600 * RATE as usize;
        let started = std::time::Instant::now();
        let (read, wrote, written) = counted_cancel(len);
        let peak_mb = crate::recording::finish::testkit::peak_rss_mb();
        println!(
            "3 h call: {:.0} s, largest read {read} samples, largest write {wrote}, peak RSS {peak_mb:?} MB",
            started.elapsed().as_secs_f64()
        );
        assert_eq!(written, len);
        assert!(read <= SEARCH_BLOCK && wrote <= BLOCK);
        assert!(peak_mb.is_none_or(|mb| mb < 150), "peak RSS {peak_mb:?} MB");
    }
}
