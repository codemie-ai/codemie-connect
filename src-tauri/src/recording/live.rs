//! When the live pass may run (spec §7). A machine is live-capable on Apple Silicon or a GPU
//! backend, or when [`probe`] shows decoding fast enough; even then the live pass runs only with
//! [`IDLE_MIN`] of the CPU idle and while Teams isn't sharing the screen, and catches up later.
#![allow(dead_code)] // The live loop (plan task 7b) asks it.
use super::speech::{Engine, RATE};
use crate::workspace::models::Result;
use std::time::Instant;

/// The share of CPU that must have been idle over the last 10 s.
pub const IDLE_MIN: f32 = 0.30;
/// The probe's real-time factor at most, counted as if on 2 threads.
pub const CAPABLE_RTF: f32 = 0.15;
/// Seconds of audio the probe decodes.
pub const PROBE_S: usize = 10;
/// The spec's live budget is 2 threads; NeMo-Speech.cpp 0.3.1 can't be told, so the probe counts
/// CPU time over this many threads instead.
const PROBE_THREADS: f64 = 2.0;
const APPLE_SILICON: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LivePolicy {
    pub capable: bool,
}

impl LivePolicy {
    /// Live-capable without a test on Apple Silicon or with a GPU backend; otherwise when
    /// [`probe`] is at most [`CAPABLE_RTF`].
    pub fn decide(engine: &mut dyn Engine) -> Result<LivePolicy> {
        let capable = APPLE_SILICON || engine.gpu() || probe(engine)? <= CAPABLE_RTF;
        Ok(LivePolicy { capable })
    }

    /// Whether the live pass runs now, given the idle share of the CPU over the last 10 s and
    /// whether Teams is sharing the screen.
    pub fn run_now(&self, cpu_idle: f32, sharing: bool) -> bool {
        self.capable && cpu_idle >= IDLE_MIN && !sharing
    }
}

/// The real-time factor of decoding [`PROBE_S`] seconds of speech-like audio after a warm-up:
/// the larger of wall time and CPU time over [`PROBE_THREADS`], per second of audio. So ≤ 0.15
/// means both the spike's setup-test halves pass (wall RTF ≤ 0.15 and ≤ 0.3 CPU-s per second).
pub fn probe(engine: &mut dyn Engine) -> Result<f32> {
    engine.decode(&clip(1), None)?;
    let audio = clip(PROBE_S);
    let (wall, cpu) = (Instant::now(), cpu_seconds());
    engine.decode(&audio, None)?;
    let (wall, cpu) = (wall.elapsed().as_secs_f64(), cpu_seconds() - cpu);
    Ok((wall.max(cpu / PROBE_THREADS) / PROBE_S as f64) as f32)
}

/// Deterministic speech-like audio: noise in 200 ms syllables with 100 ms gaps. The encoder's
/// cost, most of a decode, doesn't depend on what is said.
fn clip(seconds: usize) -> Vec<f32> {
    let mut x = 0x2545_f491_u32;
    (0..seconds * RATE as usize)
        .map(|i| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let syllable = (i % (RATE as usize * 3 / 10)) < RATE as usize / 5;
            if syllable {
                ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.3
            } else {
                0.0
            }
        })
        .collect()
}

/// This process's CPU time (user + system) so far, in seconds.
fn cpu_seconds() -> f64 {
    #[cfg(unix)]
    {
        // SAFETY: getrusage fills the struct it is given.
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) } != 0 {
            return 0.0;
        }
        let tv = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        tv(u.ru_utime) + tv(u.ru_stime)
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let (mut a, mut b, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: reads this process's own times into the four structs given.
        if unsafe { GetProcessTimes(GetCurrentProcess(), &mut a, &mut b, &mut kernel, &mut user) }
            .is_err()
        {
            return 0.0;
        }
        let secs = |t: FILETIME| {
            ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7
        };
        secs(kernel) + secs(user)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::speech::fake::FakeEngine;

    #[test]
    fn live_runs_only_when_capable_idle_and_not_sharing() {
        let capable = LivePolicy { capable: true };
        assert!(capable.run_now(0.5, false));
        assert!(capable.run_now(IDLE_MIN, false));
        assert!(!capable.run_now(0.29, false), "busy");
        assert!(!capable.run_now(0.9, true), "sharing");
        assert!(!LivePolicy { capable: false }.run_now(1.0, false));

        // A GPU engine is capable without a probe.
        let mut gpu = FakeEngine {
            gpu: true,
            ..FakeEngine::default()
        };
        assert!(LivePolicy::decide(&mut gpu).unwrap().capable);
        assert_eq!(gpu.decodes, 0);

        // A slow engine fails the probe: 0.2 s of wall time per second of audio.
        let mut slow = FakeEngine {
            rtf: 0.2,
            ..FakeEngine::default()
        };
        let rtf = probe(&mut slow).unwrap();
        assert!(rtf > CAPABLE_RTF, "{rtf}");
        assert_eq!(slow.decodes, 2, "one warm-up, one timed");
        assert!(probe(&mut FakeEngine::default()).unwrap() <= CAPABLE_RTF);
    }
}
