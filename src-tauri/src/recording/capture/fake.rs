//! Test sources: stages of scripted chunks (sines or silence at chosen rates and times). A reopen
//! moves to the next stage; what they did is read from their [`Seen`].
use super::{clock_us, now_us, Chunk, Result, Source, SourceHealth};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Seen {
    pub reopens: AtomicUsize,
    /// The last stage was drained.
    pub done: AtomicBool,
    /// It hangs now (a device that stopped answering).
    pub hanging: AtomicBool,
}

pub struct Fake {
    stages: VecDeque<Vec<Chunk>>,
    pending: Vec<Chunk>,
    /// What `poll` says once a stage is used up and another waits.
    pub between: SourceHealth,
    /// After the last stage, `drain` hangs this long.
    pub hang: Option<Duration>,
    /// Epochs are offsets from the first drain (a source the test can't give `t0`).
    pub live: bool,
    pub seen: Arc<Seen>,
}

impl Fake {
    pub fn new(stages: Vec<Vec<Chunk>>) -> Fake {
        let mut stages: VecDeque<Vec<Chunk>> = stages.into();
        let pending = stages.pop_front().unwrap_or_default();
        Fake {
            stages,
            pending,
            between: SourceHealth::Reopen,
            hang: None,
            live: false,
            seen: Arc::default(),
        }
    }

    /// One stage whose epochs count from its first drain.
    pub fn live(chunks: Vec<Chunk>) -> Fake {
        let mut f = Fake::new(vec![chunks]);
        f.live = true;
        f
    }
}

impl Source for Fake {
    fn poll(&mut self) -> SourceHealth {
        if self.pending.is_empty() && !self.stages.is_empty() {
            self.between.clone()
        } else {
            SourceHealth::Ok
        }
    }

    fn drain(&mut self, out: &mut Vec<Chunk>) {
        if self.seen.done.load(Ordering::SeqCst) {
            if let Some(h) = self.hang.take() {
                self.seen.hanging.store(true, Ordering::SeqCst);
                std::thread::sleep(h);
            }
        }
        if self.live && !self.pending.is_empty() {
            let base = now_us();
            for c in &mut self.pending {
                c.epoch += base;
            }
            self.live = false;
        }
        out.append(&mut self.pending);
        if self.stages.is_empty() {
            self.seen.done.store(true, Ordering::SeqCst);
        }
    }

    fn reopen(&mut self) -> Result<()> {
        self.seen.reopens.fetch_add(1, Ordering::SeqCst);
        if let Some(s) = self.stages.pop_front() {
            self.pending = s;
        }
        Ok(())
    }
}

/// `secs` of a 440 Hz sine at `amp`, at `rate`, in `chunk_ms` chunks, starting `from_ms` after
/// `t0` (or after the first drain, for a [`Fake::live`] source: pass `None`).
pub fn sine(
    t0: Option<Instant>,
    from_ms: f64,
    secs: f64,
    rate: u32,
    chunk_ms: f64,
    amp: f32,
) -> Vec<Chunk> {
    let base = t0.map_or(0, clock_us) as f64 + from_ms * 1000.0;
    let per = (rate as f64 * chunk_ms / 1000.0).round() as usize;
    let total = (rate as f64 * secs).round() as usize;
    let mut chunks = Vec::new();
    let mut at = 0;
    while at < total {
        let n = per.min(total - at);
        let samples = (at..at + n)
            .map(|i| amp * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin())
            .collect();
        chunks.push(Chunk {
            epoch: (base + at as f64 * 1e6 / rate as f64) as u64,
            rate,
            samples,
        });
        at += n;
    }
    chunks
}

/// `secs` of digital silence at `rate` in 1 s chunks from `from_ms` after `t0`.
pub fn zeros(t0: Instant, from_ms: f64, secs: usize, rate: u32) -> Vec<Chunk> {
    (0..secs)
        .map(|s| Chunk {
            epoch: clock_us(t0) + (from_ms * 1000.0) as u64 + s as u64 * 1_000_000,
            rate,
            samples: vec![0.0; rate as usize],
        })
        .collect()
}

/// Waits (up to 10 s) until `what` holds.
pub fn until(what: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !what() {
        assert!(Instant::now() < deadline, "timed out waiting");
        std::thread::sleep(Duration::from_millis(10));
    }
}
