//! When the live pass may run (spec §7). A machine is live-capable on Apple Silicon or a GPU
//! backend, or when [`probe`] shows decoding fast enough; even then the live pass runs only with
//! [`IDLE_MIN`] of the CPU idle and while Teams isn't sharing the screen, and catches up later.
//!
//! [`LiveRun`] is the live pass of one part: on the speech thread, it decodes the remote track's
//! utterances as they end and appends them to `live.jsonl`, which the final pass reuses. The
//! mic is left to the final pass (its echo is taken out after the call).
use super::finish::{self, LiveLine, Track};
use super::settings::{Live, RecordingSettings};
use super::speech::{vad, Engine, Transcriber, RATE};
use crate::workspace::models::Result;
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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

    /// What the settings allow: `None` when the transcript waits for the end of the call. On
    /// Adaptive this computer is capable on Apple Silicon or when [`probe_and_store`] found it
    /// so; a computer not yet probed waits (the probe never runs during a call).
    pub fn of(s: &RecordingSettings) -> Option<LivePolicy> {
        match s.live {
            Live::After => None,
            Live::During => Some(LivePolicy { capable: true }),
            Live::Adaptive => Some(LivePolicy {
                capable: APPLE_SILICON || s.live_capable == Some(true),
            }),
        }
    }
}

/// Decides whether this computer keeps up with the live transcript (probing it when it must) and
/// hands the answer to `store` (Settings' `liveCapable`). Run it only while no call records: the
/// probe counts the whole process's CPU time, the capture threads' included.
pub fn probe_and_store(tx: &mut Transcriber, store: impl FnOnce(bool)) -> Result<bool> {
    let capable = LivePolicy::decide(tx.engine()?)?.capable;
    store(capable);
    Ok(capable)
}

/// Audio a live step reads at most: after a pause it catches up a minute at a time.
const WINDOW_S: f64 = 60.0;

/// The live pass of one part: the remote track's utterances, decoded as they end.
pub struct LiveRun {
    pub work: PathBuf,
    /// Samples of the remote track covered so far.
    done: usize,
}

impl LiveRun {
    /// Goes on from what `live.jsonl` already covers.
    pub fn new(work: &Path) -> LiveRun {
        let to = finish::read_live(work)
            .iter()
            .filter(|l| l.track == Track::Remote)
            .map(|l| l.to)
            .fold(0.0, f64::max);
        LiveRun {
            work: work.to_path_buf(),
            done: (to * f64::from(RATE)) as usize,
        }
    }

    /// Decodes the utterances that ended (0.8 s of silence after them) since the last step and
    /// appends them to `live.jsonl`. Answers how many.
    pub fn step(&mut self, tx: &mut Transcriber) -> Result<usize> {
        let rate = f64::from(RATE);
        let window = (WINDOW_S * rate) as usize;
        // The writer brings the header up to date every 5 s; a torn read is tried again later.
        let Ok(pcm) =
            finish::read_range(&self.work.join("remote.wav"), self.done..self.done + window)
        else {
            return Ok(0);
        };
        let silence = (vad::SILENCE_S * rate) as usize;
        let cuts = vad::utterances(&pcm, RATE);
        let mut lines = Vec::new();
        let mut covered = 0;
        for r in cuts.iter().filter(|r| r.end + silence <= pcm.len()) {
            let off = (self.done + r.start) as f64 / rate;
            let mut pieces = tx.decode(&pcm[r.clone()], None)?;
            for p in &mut pieces {
                p.start += off;
                p.end += off;
            }
            pieces.retain(finish::keep);
            lines.push(LiveLine {
                track: Track::Remote,
                from: off,
                to: (self.done + r.end) as f64 / rate,
                pieces,
            });
            covered = r.end;
        }
        if cuts.is_empty() && pcm.len() > 2 * silence {
            covered = pcm.len() - silence;
        }
        if !lines.is_empty() {
            let text: String = lines
                .iter()
                .filter_map(|l| serde_json::to_string(l).ok())
                .map(|l| l + "\n")
                .collect();
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.work.join(finish::LIVE))
                .and_then(|mut f| f.write_all(text.as_bytes()))
                .map_err(|e| {
                    crate::workspace::models::WorkspaceError::new(
                        "transcribe_failed",
                        format!("The live transcript wasn't written: {e}"),
                    )
                })?;
        }
        self.done += covered;
        Ok(lines.len())
    }
}

/// How long the CPU's idle share is measured over.
const IDLE_OVER: Duration = Duration::from_secs(10);

/// The whole computer's idle CPU share over the last [`IDLE_OVER`], from samples taken on each
/// live tick.
#[derive(Default)]
pub struct CpuIdle {
    samples: VecDeque<(Instant, u64, u64)>,
}

impl CpuIdle {
    pub fn sample(&mut self) {
        let now = Instant::now();
        let Some((idle, total)) = cpu_ticks() else {
            return;
        };
        self.samples.push_back((now, idle, total));
        while self.samples.len() > 2
            && self
                .samples
                .get(1)
                .is_some_and(|s| now.duration_since(s.0) >= IDLE_OVER)
        {
            self.samples.pop_front();
        }
    }

    /// The idle share between the oldest and newest sample; 0 until there are two.
    pub fn idle(&self) -> f32 {
        let (Some(a), Some(b)) = (self.samples.front(), self.samples.back()) else {
            return 0.0;
        };
        let total = b.2.saturating_sub(a.2);
        if total == 0 {
            return 0.0;
        }
        b.1.saturating_sub(a.1) as f32 / total as f32
    }
}

/// The computer's idle and total CPU time so far, in ticks of the platform's unit.
fn cpu_ticks() -> Option<(u64, u64)> {
    #[cfg(target_os = "macos")]
    {
        use std::sync::OnceLock;
        static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
        // SAFETY: the host port of this task; asked once and kept.
        #[allow(deprecated)]
        let host = *HOST.get_or_init(|| unsafe { libc::mach_host_self() });
        // SAFETY: host_statistics fills the struct it is given, `count` integers at most.
        let mut info: libc::host_cpu_load_info = unsafe { std::mem::zeroed() };
        let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
        let r = unsafe {
            libc::host_statistics(
                host,
                libc::HOST_CPU_LOAD_INFO,
                &mut info as *mut _ as libc::host_info_t,
                &mut count,
            )
        };
        if r != libc::KERN_SUCCESS {
            return None;
        }
        let ticks = info.cpu_ticks.map(u64::from);
        Some((ticks[libc::CPU_STATE_IDLE as usize], ticks.iter().sum()))
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::GetSystemTimes;
        let (mut idle, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        // SAFETY: reads the system's times into the three structs given.
        unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
        let n = |t: FILETIME| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime);
        // Kernel time includes the idle time.
        Some((n(idle), n(kernel) + n(user)))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        None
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

    /// Live decodes the remote utterances that ended, once each; the final pass decodes only
    /// the rest. Settings decide whether live runs at all.
    #[test]
    fn live_decodes_ended_utterances_once_and_the_final_pass_the_rest() {
        use crate::recording::finish::testkit::{
            count, part, said, talk, transcriber, utterances, Log, Script,
        };
        use crate::recording::finish::{transcribe_part, Pass};
        use crate::recording::voices::NamingInput;
        use std::sync::Arc;
        let home = tempfile::tempdir().unwrap();
        // Two utterances that ended, then one still being said.
        let mut remote = utterances(2, 1.5, 1.0);
        remote.extend(talk(1.0));
        let work = part(home.path(), "2027-01-15_100000", &[], &remote);
        let script = Arc::new(Script::default());
        *script.pieces.lock().unwrap() =
            [said("One here."), said("Two here."), said("Three here.")].into();
        let log = Log::default();
        let mut tx = transcriber(&script, &log);
        let mut run = LiveRun::new(&work);
        assert_eq!(run.step(&mut tx).unwrap(), 2);
        assert_eq!(run.step(&mut tx).unwrap(), 0, "nothing new ended");
        assert_eq!(count(&log, "decode"), 2);
        assert_eq!(finish::read_live(&work).len(), 2);
        // Started again (Connect restarted mid-call): it goes on from live.jsonl.
        assert_eq!(LiveRun::new(&work).step(&mut tx).unwrap(), 0);
        let mut go = |_: f32, _: &mut Transcriber| {};
        let segments = transcribe_part(
            &work,
            &home.path().join("meeting"),
            &mut tx,
            &NamingInput::default(),
            &mut Pass {
                keep_audio: false,
                aec: true,
                yield_to: &mut go,
            },
        )
        .unwrap();
        assert_eq!(count(&log, "decode"), 3, "only the last utterance again");
        let text: Vec<&str> = segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(text, ["One here.", "Two here.", "Three here."]);

        let mut s = RecordingSettings::default();
        let adaptive = LivePolicy::of(&s).unwrap();
        assert_eq!(adaptive.capable, APPLE_SILICON, "not probed yet");
        s.live_capable = Some(true);
        assert!(LivePolicy::of(&s).unwrap().capable);
        s.live = Live::After;
        assert_eq!(LivePolicy::of(&s), None);
    }
}
