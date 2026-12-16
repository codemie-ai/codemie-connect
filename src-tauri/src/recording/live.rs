//! When the live pass may run (spec §7). A machine is live-capable on Apple Silicon or a GPU
//! backend, or when [`probe`] shows decoding fast enough; even then the live pass runs only with
//! [`IDLE_MIN`] of the CPU idle and while Teams isn't sharing the screen, and catches up later.
//!
//! [`LiveRun`] is the live pass of one part: on the speech thread, it decodes the tracks'
//! utterances as they end and appends them to `live.jsonl`, which the final pass reuses (the
//! mic's only when the echo canceller left it as it was). The mic is decoded live only where it
//! is cheap (a GPU engine, or a probe at most [`MIC_RTF`]); elsewhere it waits for the final pass,
//! so live costs one track's decoding, not two.
use super::finish::{self, LiveLine, Track};
use super::settings::{Live, RecordingSettings};
use super::speech::{guards, vad, Engine, Piece, Transcriber, RATE};
use crate::workspace::models::{Result, WorkspaceError};
use serde::Serialize;
use std::collections::VecDeque;
use std::fs::OpenOptions;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The share of CPU that must have been idle over the last 10 s.
pub const IDLE_MIN: f32 = 0.30;
/// Once paused for a busy CPU, the share that must be idle before live goes on, so it doesn't
/// flip at [`IDLE_MIN`].
pub const IDLE_RESUME: f32 = 0.40;
/// The probe's real-time factor at most, counted as if on 2 threads.
pub const CAPABLE_RTF: f32 = 0.15;
/// The probe's real-time factor at most for live to decode the mic too, on an engine without a
/// GPU: half of [`CAPABLE_RTF`], as live then decodes two tracks.
pub const MIC_RTF: f32 = 0.075;
/// Seconds of audio the probe decodes.
pub const PROBE_S: usize = 10;
/// The spec's live budget is 2 threads; NeMo-Speech.cpp 0.3.1 can't be told, so the probe counts
/// CPU time over this many threads instead.
const PROBE_THREADS: f64 = 2.0;
pub const APPLE_SILICON: bool = cfg!(all(target_os = "macos", target_arch = "aarch64"));
/// Whether Adaptive may run live on a computer the probe found capable. Not on Windows: the speech
/// library's worker threads keep normal priority there (a thread's priority isn't inherited), so
/// live beside a call waits until that is measured; During still runs it.
const ADAPTIVE_FROM_PROBE: bool = !cfg!(windows);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LivePolicy {
    pub capable: bool,
    /// Live decodes the mic too: the probe was at most [`MIC_RTF`] (or the engine on a GPU).
    pub mic: bool,
}

impl LivePolicy {
    /// Live-capable, the mic too, without a test with a GPU backend; otherwise capable on Apple
    /// Silicon or when [`probe`] is at most [`CAPABLE_RTF`], and the mic too when it is at most
    /// [`MIC_RTF`].
    pub fn decide(engine: &mut dyn Engine) -> Result<LivePolicy> {
        if engine.gpu() {
            return Ok(LivePolicy {
                capable: true,
                mic: true,
            });
        }
        let rtf = probe(engine)?;
        Ok(LivePolicy {
            capable: APPLE_SILICON || rtf <= CAPABLE_RTF,
            mic: rtf <= MIC_RTF,
        })
    }

    /// Whether the live pass runs now, given the idle share of the CPU over the last 10 s and
    /// whether Teams is sharing the screen.
    pub fn run_now(&self, cpu_idle: f32, sharing: bool) -> bool {
        self.capable && cpu_idle >= IDLE_MIN && !sharing
    }

    /// What the settings allow: `None` when the transcript waits for the end of the call. On
    /// Adaptive this computer is capable on Apple Silicon or when [`probe_and_store`] found it
    /// so (not on Windows: [`ADAPTIVE_FROM_PROBE`]); a computer not yet probed waits (the probe
    /// never runs during a call). The mic is decoded live when the probe found it cheap
    /// ([`LiveRun`] also does on a GPU engine).
    pub fn of(s: &RecordingSettings) -> Option<LivePolicy> {
        let mic = s.live_mic == Some(true);
        match s.live {
            Live::After => None,
            Live::During => Some(LivePolicy { capable: true, mic }),
            Live::Adaptive => Some(LivePolicy {
                capable: APPLE_SILICON || ADAPTIVE_FROM_PROBE && s.live_capable == Some(true),
                mic,
            }),
        }
    }
}

/// Whether the CPU is too busy for live: under [`IDLE_MIN`] idle, or under [`IDLE_RESUME`] when
/// live is paused for it already.
pub fn too_busy(idle: f32, paused_busy: bool) -> bool {
    idle < if paused_busy { IDLE_RESUME } else { IDLE_MIN }
}

/// Decides whether this computer keeps up with the live transcript, and with the mic's too
/// (probing it when it must), and hands the answers to `store` (Settings' `liveCapable` and
/// `liveMic`). Run it only while no call records: the probe counts the whole process's CPU time,
/// the capture threads' included.
pub fn probe_and_store(tx: &mut Transcriber, store: impl FnOnce(bool, bool)) -> Result<bool> {
    let policy = LivePolicy::decide(tx.engine()?)?;
    store(policy.capable, policy.mic);
    Ok(policy.capable)
}

/// Audio a live step reads at most: after a pause it catches up a minute at a time.
const WINDOW_S: f64 = 60.0;

/// The tracks live decodes, the remote first so the mic's echo of it can be told.
const LIVE_TRACKS: [Track; 2] = [Track::Remote, Track::Me];

/// The live pass of one part: the tracks' utterances, decoded as they end.
pub struct LiveRun {
    pub work: PathBuf,
    /// The mic is decoded too ([`LivePolicy::mic`]); without it, only on a loaded GPU engine.
    pub mic: bool,
    /// Samples covered so far, per track of [`LIVE_TRACKS`].
    done: [usize; 2],
    /// What the remote said so far (by start), to tell the mic's echo of it.
    heard: Vec<Piece>,
    /// How many lines with words there are in `live.jsonl` (the next [`Say`]'s number).
    said: usize,
    /// Who Teams' window lit, read as `speaking.jsonl` grows.
    speaking: finish::SpeakingTail,
}

impl LiveRun {
    /// Goes on from what `live.jsonl` already covers (read once, here).
    pub fn new(work: &Path) -> LiveRun {
        let live = finish::read_live(work);
        let done = LIVE_TRACKS.map(|t| {
            let to = live
                .iter()
                .filter(|l| l.track == t)
                .map(|l| l.to)
                .fold(0.0, f64::max);
            (to * f64::from(RATE)) as usize
        });
        let mut heard: Vec<Piece> = live
            .iter()
            .filter(|l| l.track == Track::Remote)
            .flat_map(|l| l.pieces.clone())
            .collect();
        heard.sort_by(|a, b| a.start.total_cmp(&b.start));
        LiveRun {
            work: work.to_path_buf(),
            mic: true,
            done,
            heard,
            said: live.iter().filter(|l| text_of(l).is_some()).count(),
            speaking: finish::SpeakingTail::default(),
        }
    }

    /// Decodes the utterances that ended (0.8 s of silence after them) since the last step on
    /// the tracks and appends them to `live.jsonl`; mic pieces that repeat what the remote
    /// said (echo) are dropped. Answers the new lines with words, as the window shows them.
    pub fn step(&mut self, tx: &mut Transcriber) -> Result<Vec<Say>> {
        let mut lines = Vec::new();
        for (i, track) in LIVE_TRACKS.into_iter().enumerate() {
            lines.extend(self.track_step(tx, i, track)?);
        }
        if lines.is_empty() {
            return Ok(Vec::new());
        }
        self.heard.extend(
            lines
                .iter()
                .filter(|l| l.track == Track::Remote)
                .flat_map(|l| l.pieces.clone()),
        );
        self.heard.sort_by(|a, b| a.start.total_cmp(&b.start));
        for l in lines.iter_mut().filter(|l| l.track == Track::Me) {
            l.pieces = guards::drop_echo(std::mem::take(&mut l.pieces), &self.heard);
        }
        append_lines(&self.work.join(finish::LIVE), &lines).map_err(|e| {
            WorkspaceError::new(
                "transcribe_failed",
                format!("The live transcript wasn't written: {e}"),
            )
        })?;
        if lines.iter().any(|l| l.track == Track::Remote) {
            self.speaking.refresh(&self.work);
        }
        let mut says = Vec::new();
        for l in &lines {
            if let Some(say) = say_of(l, self.said, &self.speaking.rows) {
                self.said += 1;
                says.push(say);
            }
        }
        Ok(says)
    }

    /// One track's step: its ended utterances, and how far it is covered.
    fn track_step(
        &mut self,
        tx: &mut Transcriber,
        i: usize,
        track: Track,
    ) -> Result<Vec<LiveLine>> {
        // The mic waits for the final pass where decoding it live would double live's CPU. The
        // engine is asked only once loaded (the remote's decoding loads it), never loaded to ask.
        if track == Track::Me && !self.mic && !tx.on_gpu() {
            return Ok(Vec::new());
        }
        let rate = f64::from(RATE);
        let window = (WINDOW_S * rate) as usize;
        let done = self.done[i];
        // The writer brings the header up to date every 5 s; a torn read is tried again later.
        let Ok(pcm) = finish::read_range(&self.work.join(track.file()), done..done + window) else {
            return Ok(Vec::new());
        };
        let silence = (vad::SILENCE_S * rate) as usize;
        let cuts = vad::utterances(&pcm, RATE);
        let mut lines = Vec::new();
        let mut covered = 0;
        for r in cuts.iter().filter(|r| r.end + silence <= pcm.len()) {
            let off = (done + r.start) as f64 / rate;
            let mut pieces = tx.decode(&pcm[r.clone()], None)?;
            for p in &mut pieces {
                p.start += off;
                p.end += off;
            }
            pieces.retain(finish::keep);
            lines.push(LiveLine {
                track,
                from: off,
                to: (done + r.end) as f64 / rate,
                pieces,
            });
            covered = r.end;
        }
        match cuts.first() {
            // Quiet: all but the last moment, which may start an utterance.
            None if pcm.len() > 2 * silence => covered = pcm.len() - silence,
            // A full window whose only utterance runs to its end (a catch-up after a long
            // quiet stretch): go on from where it starts, so the next window holds it.
            Some(first) if lines.is_empty() => covered = first.start,
            _ => {}
        }
        self.done[i] += covered;
        Ok(lines)
    }
}

/// One line of the live transcript as the window shows it: who, what and when, never audio.
/// `n` counts the lines with words from 0 (so a gap in `n` means a line was missed); `at` is
/// seconds from the part's start.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Say {
    pub n: usize,
    pub who: String,
    pub text: String,
    pub at: f64,
}

/// A live line's words, none when it has none.
fn text_of(l: &LiveLine) -> Option<String> {
    let text = l
        .pieces
        .iter()
        .map(|p| p.text.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty()).then_some(text)
}

/// The window's line for `l`, numbered `n`: "You" on the mic; on the remote track the name
/// Teams' window lit most while it was said, else "Them".
fn say_of(l: &LiveLine, n: usize, speaking: &[(f64, Vec<String>)]) -> Option<Say> {
    let text = text_of(l)?;
    let who = match l.track {
        Track::Me => "You".to_string(),
        Track::Remote => speaker(speaking, l.from, l.to).unwrap_or_else(|| "Them".into()),
    };
    Some(Say {
        n,
        who,
        text,
        at: l.from,
    })
}

/// The live lines of part `work` with words, from the `from`-th line of `live.jsonl` on (read
/// whole: for a read of the meeting, not for each step).
pub fn says(work: &Path, from: usize) -> Vec<Say> {
    let lines = finish::read_live(work);
    let speaking = if lines.iter().skip(from).any(|l| l.track == Track::Remote) {
        finish::read_speaking(work)
    } else {
        Vec::new()
    };
    let mut n = 0;
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if text_of(l).is_none() {
            continue;
        }
        if i >= from {
            out.extend(say_of(l, n, &speaking));
        }
        n += 1;
    }
    out
}

/// The name Teams' window lit most between `from` and `to` seconds (a tile lit alone counts).
fn speaker(speaking: &[(f64, Vec<String>)], from: f64, to: f64) -> Option<String> {
    let mut votes: Vec<(&str, usize)> = Vec::new();
    for (_, names) in speaking.iter().filter(|(t, _)| (from..=to).contains(t)) {
        if let [name] = names.as_slice() {
            match votes.iter_mut().find(|v| v.0 == name) {
                Some(v) => v.1 += 1,
                None => votes.push((name, 1)),
            }
        }
    }
    votes
        .into_iter()
        .max_by_key(|v| v.1)
        .map(|v| v.0.to_string())
}

/// Appends `lines` to the `live.jsonl` at `path`, first ending a line a crash left torn.
fn append_lines(path: &Path, lines: &[LiveLine]) -> io::Result<()> {
    let mut f = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    let mut text = String::new();
    if f.metadata()?.len() > 0 {
        let mut last = [0u8];
        f.seek(SeekFrom::End(-1))?;
        f.read_exact(&mut last)?;
        if last[0] != b'\n' {
            text.push('\n');
        }
    }
    for l in lines {
        text += &serde_json::to_string(l)?;
        text.push('\n');
    }
    f.write_all(text.as_bytes())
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
        if let Some((idle, total)) = cpu_ticks() {
            self.push(Instant::now(), idle, total);
        }
    }

    fn push(&mut self, now: Instant, idle: u64, total: u64) {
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

    /// The idle share between the oldest and newest sample; none until there are two.
    pub fn idle(&self) -> Option<f32> {
        if self.samples.len() < 2 {
            return None;
        }
        let (a, b) = (self.samples.front()?, self.samples.back()?);
        let total = b.2.saturating_sub(a.2);
        if total == 0 {
            return Some(0.0);
        }
        Some(b.1.saturating_sub(a.1) as f32 / total as f32)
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
        let capable = LivePolicy {
            capable: true,
            mic: false,
        };
        assert!(capable.run_now(0.5, false));
        assert!(capable.run_now(IDLE_MIN, false));
        assert!(!capable.run_now(0.29, false), "busy");
        assert!(!capable.run_now(0.9, true), "sharing");
        assert!(!LivePolicy {
            capable: false,
            mic: false,
        }
        .run_now(1.0, false));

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

    /// The window's live lines: "You" for the mic, the lit name for the remote track (else
    /// "Them"), words only, numbered by their place in `live.jsonl`.
    #[test]
    fn says_name_who_spoke_and_leave_audio_out() {
        let home = tempfile::tempdir().unwrap();
        let work = home.path().join("2027-01-15_100000");
        std::fs::create_dir_all(&work).unwrap();
        let line = |track: &str, from: f64, text: &str| {
            let piece = if text.is_empty() {
                "[]".to_string()
            } else {
                format!(r#"[{{"start":{from},"end":{from},"text":"{text}","lang":null}}]"#)
            };
            format!(
                r#"{{"track":"{track}","from":{from},"to":{},"pieces":{piece}}}"#,
                from + 2.0
            )
        };
        std::fs::write(
            work.join(finish::LIVE),
            [
                line("remote", 1.0, "Hello there."),
                line("me", 4.0, "Hi."),
                line("remote", 6.0, ""),
                line("remote", 9.0, "Over to you."),
            ]
            .join("\n")
                + "\n",
        )
        .unwrap();
        // Nobody's name yet: "Them".
        let all = says(&work, 0);
        assert_eq!(
            all.iter()
                .map(|s| (s.n, s.who.as_str()))
                .collect::<Vec<_>>(),
            [(0, "Them"), (1, "You"), (2, "Them")]
        );
        std::fs::write(
            work.join("speaking.jsonl"),
            concat!(
                r#"{"t":1.5,"names":["Anna Koval"]}"#,
                "\n",
                r#"{"t":2.0,"names":["Anna Koval"]}"#,
                "\n",
                r#"{"t":2.5,"names":["Ben Ross"]}"#,
                "\n",
                r#"{"t":9.5,"names":["Ben Ross","Anna Koval"]}"#,
                "\n",
            ),
        )
        .unwrap();
        let named = says(&work, 0);
        assert_eq!(named[0].who, "Anna Koval", "the name lit most");
        assert_eq!(named[2].who, "Them", "two tiles lit say nothing");
        assert_eq!(named[0].text, "Hello there.");
        assert_eq!(named[1].at, 4.0);
        // Only the lines from the `from`-th on.
        let rest = says(&work, 3);
        assert_eq!((rest.len(), rest[0].n), (1, 2), "numbered as in the whole");
        let json = serde_json::to_string(&named).unwrap();
        assert!(!json.contains("wav"), "{json}");
    }

    /// `speaking.jsonl` is parsed from where the last look ended; a line still being written
    /// waits for its end.
    #[test]
    fn speaking_is_read_from_where_it_ended() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("speaking.jsonl");
        let mut tail = finish::SpeakingTail::default();
        tail.refresh(home.path());
        assert!(tail.rows.is_empty(), "no file yet");
        std::fs::write(
            &path,
            "{\"t\":1.0,\"names\":[\"Anna\"]}\n{\"t\":2.0,\"names\":[\"An",
        )
        .unwrap();
        tail.refresh(home.path());
        assert_eq!(tail.rows.len(), 1, "the torn line waits");
        // The file changes under the tail's feet: only the end is read, so the rows already
        // parsed are not parsed again (a row cut from the file's head stays as it was).
        std::fs::write(&path, "{\"t\":1.0,\"names\":[\"Anna\"]}\n{\"t\":2.0,\"names\":[\"Ben\"]}\n{\"t\":3.0,\"names\":[\"Ben\"]}\n").unwrap();
        tail.refresh(home.path());
        assert_eq!(
            tail.rows.iter().map(|r| r.0).collect::<Vec<_>>(),
            [1.0, 2.0, 3.0]
        );
        let again = tail.rows.len();
        tail.refresh(home.path());
        assert_eq!(tail.rows.len(), again, "nothing new, nothing parsed");
    }

    /// `speaking.jsonl` rewritten shorter (replaced): the tail starts over on the new file
    /// instead of waiting past its end for ever.
    #[test]
    fn speaking_starts_over_when_the_file_shrinks() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("speaking.jsonl");
        let mut tail = finish::SpeakingTail::default();
        std::fs::write(
            &path,
            "{\"t\":1.0,\"names\":[\"Anna\"]}\n{\"t\":2.0,\"names\":[\"Anna\"]}\n",
        )
        .unwrap();
        tail.refresh(home.path());
        assert_eq!(tail.rows.len(), 2);
        std::fs::write(&path, "{\"t\":5.0,\"names\":[\"Ben\"]}\n").unwrap();
        tail.refresh(home.path());
        assert_eq!(
            tail.rows,
            [(5.0, vec!["Ben".to_string()])],
            "the new file's lines"
        );
        std::fs::write(
            &path,
            "{\"t\":5.0,\"names\":[\"Ben\"]}\n{\"t\":6.0,\"names\":[\"Cy\"]}\n",
        )
        .unwrap();
        tail.refresh(home.path());
        assert_eq!(tail.rows.len(), 2, "and it grows from there");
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
        let says = run.step(&mut tx).unwrap();
        assert_eq!(
            says.iter()
                .map(|s| (s.n, s.who.as_str(), s.text.as_str()))
                .collect::<Vec<_>>(),
            [(0, "Them", "One here."), (1, "Them", "Two here.")],
            "the step answers its new lines, numbered"
        );
        assert_eq!(run.step(&mut tx).unwrap().len(), 0, "nothing new ended");
        assert_eq!(count(&log, "decode"), 2);
        assert_eq!(finish::read_live(&work).len(), 2);
        // Started again (Connect restarted mid-call): it goes on from live.jsonl.
        assert_eq!(LiveRun::new(&work).step(&mut tx).unwrap().len(), 0);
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
                hold: &|| {},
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
        assert_eq!(
            LivePolicy::of(&s).unwrap().capable,
            !cfg!(windows),
            "Windows waits until the speech threads' priority is measured"
        );
        s.live = Live::During;
        assert!(LivePolicy::of(&s).unwrap().capable, "During runs it anyway");
        s.live = Live::After;
        assert_eq!(LivePolicy::of(&s), None);
    }

    /// A catch-up window of long quiet and then talk running to its end: live moves on to where
    /// the talk starts, and decodes it in the next window (it once read the same window forever).
    #[test]
    fn live_moves_on_after_a_quiet_catch_up() {
        use crate::recording::finish::testkit::{
            part, quiet, said, talk, transcriber, Log, Script,
        };
        use std::sync::Arc;
        let home = tempfile::tempdir().unwrap();
        let mut remote = quiet(40.0);
        remote.extend(talk(30.0));
        let work = part(home.path(), "2027-01-15_100000", &[], &remote);
        let script = Arc::new(Script::default());
        *script.pieces.lock().unwrap() = [said("First half."), said("Second half.")].into();
        let mut tx = transcriber(&script, &Log::default());
        let mut run = LiveRun::new(&work);
        assert_eq!(
            run.step(&mut tx).unwrap().len(),
            0,
            "the talk hasn't ended in this window"
        );
        let first = run.done[0];
        assert!(first >= 39 * RATE as usize, "the quiet is passed: {first}");
        assert_eq!(run.step(&mut tx).unwrap().len(), 1, "the talk's first 25 s");
        assert!(run.done[0] > first);
    }

    /// Live decodes the mic too; the mic's echo of what the remote said is dropped, and a line
    /// a crash left torn doesn't swallow the next one.
    #[test]
    fn live_decodes_the_mic_and_drops_its_echo() {
        use crate::recording::finish::testkit::{
            count, part, said, transcriber, utterances, Log, Script,
        };
        use crate::recording::finish::{transcribe_part, Pass};
        use crate::recording::voices::NamingInput;
        use std::sync::Arc;
        let home = tempfile::tempdir().unwrap();
        let speech = utterances(1, 1.5, 1.0);
        let work = part(home.path(), "2027-01-15_100000", &speech, &speech);
        std::fs::write(work.join(finish::LIVE), "{\"track\":\"remote\",\"fr").unwrap();
        let script = Arc::new(Script::default());
        *script.pieces.lock().unwrap() =
            [said("We ship it on Friday."), said("We ship it on Friday.")].into();
        let log = Log::default();
        let mut tx = transcriber(&script, &log);
        // Two lines are written; the mic's, with nothing left but its echo, says nothing.
        assert_eq!(LiveRun::new(&work).step(&mut tx).unwrap().len(), 1);
        let live = finish::read_live(&work);
        let tracks: Vec<Track> = live.iter().map(|l| l.track).collect();
        assert_eq!(tracks, [Track::Remote, Track::Me]);
        assert_eq!(live[0].pieces.len(), 1);
        assert!(live[1].pieces.is_empty(), "the mic's echo is dropped");
        // The echo canceller found no echo to take out (too little talk): the final pass
        // reuses both tracks' live lines.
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
                hold: &|| {},
            },
        )
        .unwrap();
        assert_eq!(count(&log, "decode"), 2, "nothing decoded again");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].track, Track::Remote);
    }

    /// The mic is decoded live only where it's cheap: on a GPU engine, or after a probe at most
    /// [`MIC_RTF`]; elsewhere live covers the remote track and the mic waits for the final pass.
    #[test]
    fn live_decodes_the_mic_only_on_a_gpu_or_after_a_fast_probe() {
        use crate::recording::finish::testkit::{part, quiet, said, utterances};
        use crate::recording::speech::fake::FakeDiarizer;
        use crate::recording::speech::Diarizer;
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        // A GPU engine: the mic too, with no probe.
        let mut gpu = FakeEngine {
            gpu: true,
            ..FakeEngine::default()
        };
        assert_eq!(
            LivePolicy::decide(&mut gpu).unwrap(),
            LivePolicy {
                capable: true,
                mic: true
            }
        );
        assert_eq!(gpu.decodes, 0);
        // A fast CPU: the mic too.
        assert!(LivePolicy::decide(&mut FakeEngine::default()).unwrap().mic);
        // 0.1 s per second of audio keeps up with one track, not two.
        let mut cpu = FakeEngine {
            rtf: 0.1,
            ..FakeEngine::default()
        };
        assert!(!LivePolicy::decide(&mut cpu).unwrap().mic);
        // What was stored decides.
        let mut s = RecordingSettings {
            live_capable: Some(true),
            ..RecordingSettings::default()
        };
        assert!(!LivePolicy::of(&s).unwrap().mic, "not probed fast");
        s.live_mic = Some(true);
        assert!(LivePolicy::of(&s).unwrap().mic);

        // A step: the mic is decoded with `mic` or on a GPU engine, else left for later.
        for (gpu, mic, tracks) in [
            (false, false, vec![Track::Remote]),
            (true, false, vec![Track::Remote, Track::Me]),
            (false, true, vec![Track::Remote, Track::Me]),
        ] {
            let home = tempfile::tempdir().unwrap();
            let work = part(
                home.path(),
                "2027-01-15_100000",
                &utterances(1, 1.5, 1.0),
                &utterances(1, 1.5, 1.0),
            );
            let mut tx = Transcriber::new(
                Box::new(move |_| {
                    Ok(Box::new(FakeEngine {
                        gpu,
                        script: [said("Remote here."), said("Mic here.")].into(),
                        ..FakeEngine::default()
                    }) as Box<dyn Engine>)
                }),
                Box::new(|_| Ok(Box::new(FakeDiarizer::default()) as Box<dyn Diarizer>)),
            );
            let mut run = LiveRun::new(&work);
            run.mic = mic;
            run.step(&mut tx).unwrap();
            let live: Vec<Track> = finish::read_live(&work).iter().map(|l| l.track).collect();
            assert_eq!(live, tracks, "gpu {gpu}, mic {mic}");
            assert_eq!(
                run.done[1] > 0,
                tracks.len() == 2,
                "the mic covered only when decoded"
            );
        }

        // A quiet call on a computer whose mic waits: the step loads no engine just to ask.
        let home = tempfile::tempdir().unwrap();
        let work = part(home.path(), "2027-01-15_100000", &quiet(5.0), &quiet(5.0));
        let loads = Arc::new(AtomicUsize::new(0));
        let counted = loads.clone();
        let mut tx = Transcriber::new(
            Box::new(move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(FakeEngine::default()) as Box<dyn Engine>)
            }),
            Box::new(|_| Ok(Box::new(FakeDiarizer::default()) as Box<dyn Diarizer>)),
        );
        let mut run = LiveRun::new(&work);
        run.mic = false;
        run.step(&mut tx).unwrap();
        assert_eq!(loads.load(Ordering::SeqCst), 0, "no engine loaded");
    }

    /// One CPU sample decides nothing; once paused for a busy CPU, live waits for 40 % idle,
    /// not 30 %, so it doesn't flip at the line.
    #[test]
    fn live_waits_for_two_cpu_samples_and_resumes_above_the_pause_line() {
        let mut cpu = CpuIdle::default();
        let t0 = Instant::now();
        cpu.push(t0, 0, 0);
        assert_eq!(cpu.idle(), None, "one sample");
        cpu.push(t0 + Duration::from_secs(2), 35, 100);
        assert_eq!(cpu.idle(), Some(0.35));
        assert!(!too_busy(0.35, false), "running: stays on at 35 %");
        assert!(too_busy(0.35, true), "paused: stays paused at 35 %");
        assert!(!too_busy(0.41, true));
        assert!(too_busy(0.29, false));
    }
}
