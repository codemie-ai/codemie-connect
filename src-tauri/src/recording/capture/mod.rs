//! Capture (spec §5): your microphone and Teams' audio as two tracks, `mic.wav` and `remote.wav`,
//! mono [`RATE`] 16-bit, sharing one start time `t0` and padded with zeros so they stay
//! sample-aligned across reopens. They go to the part's own work folder ([`work_dir`]), never to
//! the meetings folder, and nothing of them enters the snapshot.
//!
//! A [`Source`] (the microphone Teams uses, Teams' audio) is fed by its device's callback, which
//! only copies into a lock-free ring buffer. Each track has a thread at low priority
//! ([`priority`]) that drains its source every [`TICK`], resamples to [`RATE`], places each chunk
//! by its time and writes it, and asks the source's health every [`HEALTH_EVERY`]: planned
//! reopens (a new device or rate) are immediate, failures back off ([`BACKOFF`], [`Supervisor`]).
//! Minutes of digital zeros (a revoked permission on macOS) restart the track. A device that
//! hangs holds only its own track: Stop waits at most [`STOP_WAIT`] for it. Teams' own audio is
//! never muted or rerouted.
//!
//! The part's `meta.json` ([`SessionMeta`]) is written when it starts and when it stops; a part a
//! crash left open is closed and its WAV headers repaired at the next start ([`recover`]).
pub mod dsp;
#[cfg(test)]
pub(crate) mod fake;
#[cfg(windows)]
pub mod loopback_windows;
#[cfg(any(target_os = "macos", windows))]
pub mod mic;
pub mod priority;
#[cfg(target_os = "macos")]
pub mod tap_macos;
#[cfg(test)]
mod tests;
pub mod wav;

pub use wav::{repair_wav, samples_in, TrackWriter};

use super::StopReason;
use dsp::{Resampler, Voice};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs;
use std::io;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The tracks' rate (Hz).
pub const RATE: u32 = 16_000;
/// A chunk this much later (or earlier) than its stream's last one starts the stream again at its
/// own time: the silence between is padded with zeros. Less is jitter, written on.
pub const GAP_TOLERANCE_MS: u64 = 200;
/// Within a stream, its clock drifting from the capture clock (±100 ppm is 0.36 s an hour) is
/// followed once the smoothed difference reaches this: that much is padded or dropped, the
/// resampler going on. Not a gap.
pub const DRIFT_STEP_MS: u64 = 20;
/// How much of each chunk's timing error the smoothed difference takes in (about 1 s of 50 ms
/// chunks): enough to ride out the jitter of when chunks are drained.
const DRIFT_SMOOTHING: f64 = 0.05;
/// A failed source is reopened after the first, doubling each time up to the last.
pub const BACKOFF: RangeInclusive<Duration> = Duration::from_secs(1)..=Duration::from_secs(30);
/// Planned reopens allowed per [`PLANNED_WINDOW`] before they back off as failures do.
pub const PLANNED_MAX: usize = 3;
pub const PLANNED_WINDOW: Duration = Duration::from_secs(30);
/// This long of digital zeros restarts a track...
pub const ZEROS_RESTART_S: u64 = 300;
/// ...this many times a session.
pub const ZEROS_RESTARTS_MAX: u32 = 10;
/// With no Teams microphone found this long, the default input is recorded.
pub const MIC_FALLBACK_S: u64 = 10;
/// How often a track drains its source.
pub const TICK: Duration = Duration::from_millis(50);
/// How often a track asks its source's health.
pub const HEALTH_EVERY: Duration = Duration::from_millis(250);
/// How long Stop waits for a track whose device hangs. Longer in tests: their fakes give seconds of
/// audio at once, which the unoptimised resampler needs a while for on a busy machine.
pub const STOP_WAIT: Duration = Duration::from_secs(if cfg!(test) { 6 } else { 2 });
/// Written into a part's work folder when transcribing it failed: it isn't tried again.
pub const TRANSCRIBE_ERROR: &str = "transcribe.error";
/// A part's cut, in its work folder: Unix ms past which its audio belongs to no meeting of the
/// part (the call ended, or the next one began, before the recording stopped).
pub const UNTIL: &str = "until.ms";
/// The tracks, in the order [`SessionMeta::tracks`] lists them.
pub(crate) const TRACKS: [&str; 2] = ["mic", "remote"];

/// A capture failure, said as a sentence for the session log and the part's `meta.json`.
pub type Result<T> = std::result::Result<T, String>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A line in the session log (the tests' go to stderr).
pub(crate) fn note(text: &str) {
    #[cfg(not(test))]
    crate::commands::logger::write_line(&format!("Recording: {text}"), "info");
    #[cfg(test)]
    eprintln!("Recording: {text}");
}

static BASE: OnceLock<Instant> = OnceLock::new();

/// `t` in microseconds on the capture clock, the monotonic clock chunks and sessions share.
pub fn clock_us(t: Instant) -> u64 {
    let base = *BASE.get_or_init(|| {
        // An hour back, so an instant taken a little before the first use reads right.
        let now = Instant::now();
        now.checked_sub(Duration::from_secs(3600)).unwrap_or(now)
    });
    t.saturating_duration_since(base).as_micros() as u64
}

/// Now on the capture clock.
pub fn now_us() -> u64 {
    clock_us(Instant::now())
}

/// Mono audio a source captured.
#[derive(Debug, Clone, PartialEq)]
pub struct Chunk {
    /// When its first sample was captured, in microseconds on the capture clock ([`clock_us`]).
    pub epoch: u64,
    /// Its sample rate (Hz).
    pub rate: u32,
    pub samples: Vec<f32>,
}

/// What a source's health check asks of its track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceHealth {
    Ok,
    /// A planned reopen: the device or its format changed (or it isn't open yet).
    Reopen,
    /// It failed, for this reason.
    Restart(String),
}

/// A device a track records from. Called from the track's own thread only.
pub trait Source: Send {
    /// Cheap: asked every [`HEALTH_EVERY`].
    fn poll(&mut self) -> SourceHealth;
    /// Moves what was captured since the last call into `out`.
    fn drain(&mut self, out: &mut Vec<Chunk>);
    /// (Re)opens the device; a failure is backed off.
    fn reopen(&mut self) -> Result<()>;
}

pub struct Sources {
    pub mic: Box<dyn Source>,
    pub remote: Box<dyn Source>,
}

/// How a track went.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TrackStats {
    /// `mic` or `remote`.
    pub name: String,
    /// Samples written, at [`RATE`].
    pub samples: u64,
    /// Silences over [`GAP_TOLERANCE_MS`] padded with zeros.
    pub gaps: u32,
    /// Reopens after a failure or minutes of digital zeros.
    pub restarts: u32,
    /// What went wrong with it, as the meeting shows ("Your microphone wasn't captured: …").
    pub error: Option<String>,
    /// Why its device didn't open the last time it was tried; cleared once it opens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_error: Option<String>,
}

/// Where the part's audio is: still in the work folder until transcribed, then kept or deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Audio {
    #[default]
    Present,
    Kept,
    Deleted,
}

/// A part's `meta.json` in its work folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionMeta {
    /// Unix ms of `t0`, the tracks' first sample.
    pub start: i64,
    /// Unix ms it stopped; `None` while it records, or after a crash until [`recover`].
    pub end: Option<i64>,
    /// Why it stopped ([`StopReason::as_str`]).
    pub reason: Option<String>,
    pub tracks: Vec<TrackStats>,
    pub audio: Audio,
}

/// The part's folder: `<data>/recordings/<stamp>/`. Local only, never reused, and never in the
/// meetings folder (which may be synced).
pub fn work_dir(data_root: &Path, stamp: &str) -> PathBuf {
    data_root.join("recordings").join(stamp)
}

const META: &str = "meta.json";

pub(crate) fn write_meta(dir: &Path, meta: &SessionMeta) -> io::Result<()> {
    write_synced(&dir.join(META), &serde_json::to_vec_pretty(meta)?)
}

/// Writes `bytes` to `path` through a temporary file that is synced to disk before it takes the
/// name; then the folder is synced, so the new name is on disk too.
pub(crate) fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("no file name"))?
        .to_string_lossy()
        .to_string();
    let tmp = path.with_file_name(format!("{name}.tmp"));
    let written = fs::File::create(&tmp)
        .and_then(|mut f| f.write_all(bytes).and_then(|_| f.sync_all()))
        .and_then(|_| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written?;
    // Best effort: some file systems (FUSE, network mounts) refuse to sync a folder, and the
    // file itself is written and named already.
    if let Some(Err(e)) = path.parent().map(sync_dir) {
        static TOLD: AtomicBool = AtomicBool::new(false);
        if !TOLD.swap(true, Ordering::SeqCst) {
            note(&format!("folders aren't synced here: {e}"));
        }
    }
    Ok(())
}

#[cfg(test)]
thread_local! {
    /// Tests: folder syncs fail, as on a file system that refuses them.
    pub(crate) static DIR_SYNC_FAILS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Syncs folder `dir`'s entries (a rename in it) to disk. Windows has no such call (NTFS logs
/// the rename itself).
fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(test)]
    if DIR_SYNC_FAILS.with(std::cell::Cell::get) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "folders can't be synced",
        ));
    }
    #[cfg(unix)]
    {
        fs::File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

pub(crate) fn read_meta(dir: &Path) -> Option<SessionMeta> {
    serde_json::from_slice(&fs::read(dir.join(META)).ok()?).ok()
}

/// Writes part `dir`'s cut ([`UNTIL`]) at `until` (Unix ms), when that is over a second before
/// `meta` says it stopped.
pub(crate) fn cut_at(dir: &Path, meta: &SessionMeta, until: i64) {
    if meta.end.is_none_or(|end| until + 1000 >= end) {
        return;
    }
    if let Err(e) = write_synced(&dir.join(UNTIL), until.to_string().as_bytes()) {
        note(&format!("{}'s cut wasn't written: {e}", dir.display()));
    }
}

/// Part `dir`'s cut ([`UNTIL`]), when it has one.
pub(crate) fn cut_of(dir: &Path) -> Option<i64> {
    fs::read_to_string(dir.join(UNTIL))
        .ok()?
        .trim()
        .parse()
        .ok()
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// A track's file and how it went, shared by its thread and [`Session::stop`]. The thread takes
/// the lock only to write, so Stop can finish the file of a track whose device hangs.
struct Out {
    writer: Option<TrackWriter>,
    stats: TrackStats,
}

struct Shared {
    stop: AtomicBool,
    out: Mutex<Out>,
}

/// The stream being written: its resampler, where its next chunk should start, and how far its
/// chunks arrive from there, smoothed (its clock's drift).
struct Run {
    rs: Resampler,
    next_us: f64,
    drift_us: f64,
}

/// One track's thread state.
struct Track {
    source: Box<dyn Source>,
    shared: Arc<Shared>,
    t0_us: u64,
    run: Option<Run>,
    /// Output of the run to drop: it starts before what's written.
    skip: u64,
    /// Something was placed: later silences count as gaps.
    begun: bool,
    /// The mic's: zeros are written while set.
    mute: Option<Arc<AtomicBool>>,
    /// The remote track's speech flag.
    voice: Option<Voice>,
    /// The remote track has heard sound (which confirms System Audio Recording).
    heard: bool,
    supervisor: Supervisor,
    /// Digital zeros in a row from the source.
    zeros: u64,
    zero_restarts: u32,
    /// A restart the zeros asked for, done at the next health check.
    restart: Option<String>,
    scratch: Vec<f32>,
}

impl Track {
    fn new(source: Box<dyn Source>, shared: Arc<Shared>, t0_us: u64) -> Track {
        Track {
            source,
            shared,
            t0_us,
            run: None,
            skip: 0,
            begun: false,
            mute: None,
            voice: None,
            heard: false,
            supervisor: Supervisor::default(),
            zeros: 0,
            zero_restarts: 0,
            restart: None,
            scratch: Vec::new(),
        }
    }

    fn name(&self) -> String {
        lock(&self.shared.out).stats.name.clone()
    }

    /// The thread: drains, places and writes until Stop or a write failure.
    fn run(mut self) {
        priority::lower_current_thread();
        let mut chunks = Vec::new();
        let mut checked: Option<Instant> = None;
        loop {
            let stopping = self.shared.stop.load(Ordering::SeqCst);
            let now = Instant::now();
            if !stopping && checked.is_none_or(|t| now.duration_since(t) >= HEALTH_EVERY) {
                checked = Some(now);
                if !self.check(now) {
                    return;
                }
            }
            self.source.drain(&mut chunks);
            for c in chunks.drain(..) {
                if !self.place(c) {
                    return;
                }
            }
            if stopping {
                self.end_run();
                return;
            }
            std::thread::sleep(TICK);
        }
    }

    /// Asks the source's health and reopens it when due; false when the track is over.
    fn check(&mut self, now: Instant) -> bool {
        if let Some(why) = self.restart.take() {
            return self.reopen(false, &why);
        }
        let health = self.source.poll();
        if let Decision::Reopen { planned } = self.supervisor.decide(&health, now) {
            let why = match health {
                SourceHealth::Restart(why) => why,
                _ => "a new device or format".into(),
            };
            return self.reopen(planned, &why);
        }
        true
    }

    /// Ends the stream and reopens the source; false when the stream's end couldn't be written.
    fn reopen(&mut self, planned: bool, why: &str) -> bool {
        if !self.end_run() {
            return false;
        }
        if !planned {
            lock(&self.shared.out).stats.restarts += 1;
            note(&format!("the {} track restarts: {why}", self.name()));
        }
        match self.source.reopen() {
            Ok(()) => lock(&self.shared.out).stats.open_error = None,
            Err(e) => {
                note(&format!("the {} track didn't open: {e}", self.name()));
                lock(&self.shared.out).stats.open_error = Some(e);
                self.supervisor.failed(Instant::now());
            }
        }
        true
    }

    /// Writes `f`'s change to the file; false when it failed or Stop took the file.
    fn write(&mut self, f: impl FnOnce(&mut TrackWriter) -> io::Result<()>) -> bool {
        let mut out = lock(&self.shared.out);
        let out = &mut *out;
        let Some(w) = out.writer.as_mut() else {
            return false;
        };
        match f(w) {
            Ok(()) => {
                out.stats.samples = w.samples();
                true
            }
            Err(e) => {
                note(&format!("the {} track stops: {e}", out.stats.name));
                out.stats.error = Some(format!("couldn't write the audio: {e}"));
                false
            }
        }
    }

    fn written(&self) -> u64 {
        lock(&self.shared.out)
            .writer
            .as_ref()
            .map_or(0, TrackWriter::samples)
    }

    /// Places `chunk` on the track by its time and writes it; false when the track is over.
    fn place(&mut self, chunk: Chunk) -> bool {
        if chunk.rate == 0 || chunk.samples.is_empty() {
            return true;
        }
        let tolerance = (GAP_TOLERANCE_MS * 1000) as f64;
        let continues = self.run.as_ref().is_some_and(|r| {
            r.rs.from == chunk.rate && (chunk.epoch as f64 - r.next_us).abs() <= tolerance
        });
        if !continues {
            if !self.end_run() {
                return false;
            }
            // Where it belongs, in samples from t0.
            let at =
                (chunk.epoch.saturating_sub(self.t0_us) as u128 * RATE as u128 / 1_000_000) as u64;
            let written = self.written();
            if at > written {
                self.skip = 0;
                let gap = at - written;
                if self.begun && gap > GAP_TOLERANCE_MS * RATE as u64 / 1000 {
                    lock(&self.shared.out).stats.gaps += 1;
                }
                if !self.write(|w| w.pad(gap)) {
                    return false;
                }
            } else {
                self.skip = written - at;
            }
            self.run = Some(Run {
                rs: Resampler::new(chunk.rate),
                next_us: chunk.epoch as f64,
                drift_us: 0.0,
            });
        } else if !self.follow_drift(chunk.epoch) {
            return false;
        }
        self.begun = true;
        let mut out = std::mem::take(&mut self.scratch);
        if let Some(run) = self.run.as_mut() {
            run.next_us += chunk.samples.len() as f64 * 1e6 / chunk.rate as f64;
            run.rs.process(&chunk.samples, &mut out);
        }
        self.emit(out)
    }

    /// Follows the stream's clock drift: once its chunks arrive [`DRIFT_STEP_MS`] off where it
    /// would place them (smoothed), that much is padded (a slow clock) or dropped (a fast one).
    /// False when the padding couldn't be written.
    fn follow_drift(&mut self, epoch: u64) -> bool {
        let Some(run) = self.run.as_mut() else {
            return true;
        };
        run.drift_us += (epoch as f64 - run.next_us - run.drift_us) * DRIFT_SMOOTHING;
        if run.drift_us.abs() < (DRIFT_STEP_MS * 1000) as f64 {
            return true;
        }
        let step = run.drift_us;
        run.next_us += step;
        run.drift_us = 0.0;
        let n = (step.abs() * RATE as f64 / 1e6).round() as u64;
        if step < 0.0 {
            self.skip += n;
            return true;
        }
        // Owed output samples are taken from the padding first.
        let owed = n.min(self.skip);
        self.skip -= owed;
        n == owed || self.write(|w| w.pad(n - owed))
    }

    /// Writes the end of the stream being written.
    fn end_run(&mut self) -> bool {
        let Some(mut run) = self.run.take() else {
            return true;
        };
        let mut out = std::mem::take(&mut self.scratch);
        run.rs.flush(&mut out);
        self.emit(out)
    }

    /// Writes resampled `out` (mute, zeros and voice applied).
    fn emit(&mut self, mut out: Vec<f32>) -> bool {
        let skip = (self.skip as usize).min(out.len());
        out.drain(..skip);
        self.skip -= skip as u64;
        let ok = out.is_empty() || {
            self.count_zeros(&out);
            if self
                .mute
                .as_ref()
                .is_some_and(|m| m.load(Ordering::Relaxed))
            {
                out.fill(0.0);
            }
            if let Some(v) = self.voice.as_mut() {
                v.push(&out);
                if !self.heard && out.iter().any(|s| *s != 0.0) {
                    self.heard = true;
                    super::permissions::confirm_system_audio();
                }
            }
            self.write(|w| w.write(&out))
        };
        out.clear();
        self.scratch = out;
        ok
    }

    fn count_zeros(&mut self, s: &[f32]) {
        match s.iter().rposition(|v| *v != 0.0) {
            Some(i) => self.zeros = (s.len() - 1 - i) as u64,
            None => self.zeros += s.len() as u64,
        }
        if self.zeros < ZEROS_RESTART_S * RATE as u64 {
            return;
        }
        self.zeros = 0;
        if self.zero_restarts < ZEROS_RESTARTS_MAX {
            self.zero_restarts += 1;
            self.restart = Some(format!(
                "only digital silence for {} minutes",
                ZEROS_RESTART_S / 60
            ));
        } else if self.zero_restarts == ZEROS_RESTARTS_MAX {
            self.zero_restarts += 1;
            note(&format!(
                "the {} track gives only silence; it isn't restarted again",
                self.name()
            ));
        }
    }
}

struct Handle {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// A part being recorded: both tracks' threads, writing into its work folder.
pub struct Session {
    work: PathBuf,
    start: i64,
    tracks: Vec<Handle>,
    voice: Arc<AtomicBool>,
}

impl Session {
    /// Starts recording `sources` into `work` (made here: never reused), both tracks counted from
    /// `t0`. The mic writes zeros while `mute` is set.
    pub fn start(
        work: &Path,
        sources: Sources,
        mute: Arc<AtomicBool>,
        t0: Instant,
    ) -> Result<Session> {
        Session::start_with(work, sources, mute, t0, &|p| TrackWriter::create(p))
    }

    /// [`Session::start`], each track's file made by `open` (tests make one that fails).
    fn start_with(
        work: &Path,
        sources: Sources,
        mute: Arc<AtomicBool>,
        t0: Instant,
        open: &dyn Fn(&Path) -> io::Result<TrackWriter>,
    ) -> Result<Session> {
        let made = |e: io::Error| format!("couldn't make the folder {}: {e}", work.display());
        if let Some(parent) = work.parent() {
            fs::create_dir_all(parent).map_err(made)?;
        }
        fs::create_dir(work).map_err(made)?;
        let mut writers = Vec::new();
        for name in TRACKS {
            let w = open(&work.join(format!("{name}.wav")))
                .map_err(|e| format!("couldn't make {name}.wav: {e}"))?;
            writers.push(w);
        }
        let mut session = Session {
            work: work.to_path_buf(),
            start: now_ms() - t0.elapsed().as_millis() as i64,
            tracks: Vec::new(),
            voice: Arc::new(AtomicBool::new(false)),
        };
        let sources = [sources.mic, sources.remote];
        for ((name, writer), source) in TRACKS.into_iter().zip(writers).zip(sources) {
            let shared = Arc::new(Shared {
                stop: AtomicBool::new(false),
                out: Mutex::new(Out {
                    writer: Some(writer),
                    stats: TrackStats {
                        name: name.into(),
                        ..Default::default()
                    },
                }),
            });
            let mut track = Track::new(source, shared.clone(), clock_us(t0));
            track.mute = (name == "mic").then(|| mute.clone());
            track.voice = (name == "remote").then(|| Voice::new(session.voice.clone()));
            // A failure here drops `session`, which stops the track started before.
            let thread = std::thread::Builder::new()
                .name(format!("recorder-{name}"))
                .spawn(move || track.run())
                .map_err(|e| format!("the {name} track didn't start: {e}"))?;
            session.tracks.push(Handle {
                shared,
                thread: Some(thread),
            });
        }
        let meta = SessionMeta {
            start: session.start,
            tracks: session.stats(),
            ..Default::default()
        };
        if let Err(e) = write_meta(work, &meta) {
            note(&format!("meta.json wasn't written: {e}"));
        }
        Ok(session)
    }

    /// "The remote track has speech now", for the Teams window reader.
    pub fn voice(&self) -> Arc<AtomicBool> {
        self.voice.clone()
    }

    fn stats(&self) -> Vec<TrackStats> {
        self.tracks
            .iter()
            .map(|t| lock(&t.shared.out).stats.clone())
            .collect()
    }

    /// Stops both tracks, then finishes each file, even when another failed; a track whose device
    /// hangs is waited for at most [`STOP_WAIT`]. Writes and answers the part's `meta.json`.
    pub fn stop(mut self, reason: StopReason) -> SessionMeta {
        let tracks = std::mem::take(&mut self.tracks);
        for t in &tracks {
            t.shared.stop.store(true, Ordering::SeqCst);
        }
        let deadline = Instant::now() + STOP_WAIT;
        let mut ended = Vec::new();
        for t in &tracks {
            let thread = t.thread.as_ref();
            while thread.is_some_and(|h| !h.is_finished()) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            ended.push(thread.is_none_or(JoinHandle::is_finished));
        }
        let mut stats = Vec::new();
        for (mut t, ended) in tracks.into_iter().zip(ended) {
            let panicked = ended && t.thread.take().is_some_and(|h| h.join().is_err());
            let mut out = lock(&t.shared.out);
            if let Some(w) = out.writer.take() {
                out.stats.samples = w.samples();
                if let Err(e) = w.finish() {
                    out.stats
                        .error
                        .get_or_insert(format!("couldn't finish the audio file: {e}"));
                }
            }
            if !ended {
                out.stats
                    .error
                    .get_or_insert("its device stopped answering".into());
            } else if panicked {
                out.stats
                    .error
                    .get_or_insert("its recording thread failed".into());
            }
            if let Some(e) = &out.stats.error {
                note(&format!("the {} track: {e}", out.stats.name));
            }
            stats.push(out.stats.clone());
        }
        let meta = SessionMeta {
            start: self.start,
            end: Some(now_ms()),
            reason: Some(reason.as_str().into()),
            tracks: stats,
            audio: Audio::Present,
        };
        if let Err(e) = write_meta(&self.work, &meta) {
            note(&format!("meta.json wasn't written: {e}"));
        }
        meta
    }
}

impl Drop for Session {
    /// A session dropped without [`Session::stop`] still ends its threads.
    fn drop(&mut self) {
        for t in &self.tracks {
            t.shared.stop.store(true, Ordering::SeqCst);
        }
    }
}

/// What a track does about its source's health.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Decision {
    Wait,
    Reopen { planned: bool },
}

/// When a track reopens its source: planned reopens at once ([`PLANNED_MAX`] per
/// [`PLANNED_WINDOW`]), failures after [`BACKOFF`], doubling each time.
#[derive(Default)]
pub(crate) struct Supervisor {
    /// Failures since the source last stayed healthy.
    failures: u32,
    /// When the last failure came.
    failed_at: Option<Instant>,
    /// No reopen before this.
    retry_at: Option<Instant>,
    /// Planned reopens in the last [`PLANNED_WINDOW`].
    planned: VecDeque<Instant>,
}

impl Supervisor {
    pub(crate) fn decide(&mut self, health: &SourceHealth, now: Instant) -> Decision {
        match health {
            SourceHealth::Ok => {
                if self.retry_at.is_none()
                    && self
                        .failed_at
                        .is_some_and(|t| now.duration_since(t) >= PLANNED_WINDOW)
                {
                    self.failures = 0;
                    self.failed_at = None;
                }
                Decision::Wait
            }
            SourceHealth::Reopen => {
                while self
                    .planned
                    .front()
                    .is_some_and(|t| now.duration_since(*t) >= PLANNED_WINDOW)
                {
                    self.planned.pop_front();
                }
                if self.retry_at.is_none() && self.planned.len() < PLANNED_MAX {
                    self.planned.push_back(now);
                    return Decision::Reopen { planned: true };
                }
                self.failure(now)
            }
            SourceHealth::Restart(_) => self.failure(now),
        }
    }

    fn failure(&mut self, now: Instant) -> Decision {
        match self.retry_at {
            None => {
                self.failed(now);
                Decision::Wait
            }
            Some(at) if now >= at => {
                self.retry_at = None;
                Decision::Reopen { planned: false }
            }
            Some(_) => Decision::Wait,
        }
    }

    /// A failure at `now`: the next reopen waits.
    pub(crate) fn failed(&mut self, now: Instant) {
        let wait = (*BACKOFF.start() * 2u32.pow(self.failures.min(5))).min(*BACKOFF.end());
        self.retry_at = Some(now + wait);
        self.failed_at = Some(now);
        self.failures += 1;
    }
}

/// When part `stamp` (`YYYY-MM-DD_HHMMSS`, local time) started, in Unix ms.
fn stamp_ms(stamp: &str) -> Option<i64> {
    use chrono::TimeZone;
    let t = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d_%H%M%S").ok()?;
    Some(
        chrono::Local
            .from_local_datetime(&t)
            .earliest()?
            .timestamp_millis(),
    )
}

/// At start: repairs the WAV headers of every part under `<home>/recordings/` and closes the
/// `meta.json` a crash or force quit left open (reason `quit`, ended where its audio ends).
/// Answers the parts to transcribe: audio present, no transcript yet, no `transcribe.error`.
pub fn recover(home: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(home.join("recordings")) else {
        return Vec::new();
    };
    let mut parts: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    parts.sort();
    parts.retain(|dir| recover_part(dir));
    parts
}

fn recover_part(dir: &Path) -> bool {
    let mut tracks = Vec::new();
    for name in TRACKS {
        let p = dir.join(format!("{name}.wav"));
        if !p.exists() {
            continue;
        }
        match repair_wav(&p) {
            Ok(true) => note(&format!("repaired {}", p.display())),
            Ok(false) => {}
            Err(e) => {
                note(&format!("{} can't be read: {e}", p.display()));
                continue;
            }
        }
        tracks.push(TrackStats {
            name: name.into(),
            samples: wav::samples_in(&p),
            ..Default::default()
        });
    }
    let longest = tracks.iter().map(|t| t.samples).max().unwrap_or(0);
    let mut meta = read_meta(dir).unwrap_or_else(|| SessionMeta {
        start: dir
            .file_name()
            .and_then(|n| stamp_ms(&n.to_string_lossy()))
            .unwrap_or(0),
        ..Default::default()
    });
    if meta.end.is_none() {
        meta.end = Some(meta.start + (longest * 1000 / RATE as u64) as i64);
        meta.reason = Some(StopReason::Quit.as_str().into());
        meta.tracks = tracks;
        if let Err(e) = write_meta(dir, &meta) {
            note(&format!(
                "{}'s meta.json wasn't written: {e}",
                dir.display()
            ));
        }
    }
    // A pass that wrote its text and said so but stopped before the audio went.
    if meta.audio != Audio::Present {
        super::finish::remove_audio(dir, meta.audio == Audio::Kept);
        super::finish::end_attempt(dir);
    }
    let waits = longest > 0 && meta.audio == Audio::Present && !dir.join(TRANSCRIBE_ERROR).exists();
    // Its passes stopped Connect (a panic, a kill, out of memory) twice: it isn't tried again
    // by itself, and its audio stays for Retry.
    if waits && super::finish::attempts(dir) >= super::finish::MAX_ATTEMPTS {
        super::finish::fail(dir, &super::finish::crashed());
        return false;
    }
    waits
}

/// The microphone Teams uses and Teams' audio, on this computer.
pub fn system_sources() -> Result<Sources> {
    #[cfg(target_os = "macos")]
    {
        if !super::permissions::taps_supported() {
            return Err("Recording needs macOS 14.2 or later.".into());
        }
        Ok(Sources {
            mic: Box::new(mic::Mic::new()),
            remote: Box::new(tap_macos::TeamsTap::new()),
        })
    }
    #[cfg(windows)]
    {
        Ok(Sources {
            mic: Box::new(mic::Mic::new()),
            remote: Box::new(loopback_windows::Loopback::teams()),
        })
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Err("Recording needs macOS or Windows.".into())
    }
}

/// Record now's sources for any call: the microphone and what the computer plays. On macOS a
/// global tap that leaves Connect's own process out; on Windows the default output's loopback,
/// Connect's own output included (it plays none). `room`: a meeting in the room, whose mic is
/// recorded all the time, whatever app holds a microphone.
pub fn any_sources(room: bool) -> Result<Sources> {
    #[cfg(target_os = "macos")]
    {
        if !super::permissions::taps_supported() {
            return Err("Recording needs macOS 14.2 or later.".into());
        }
        Ok(Sources {
            mic: Box::new(mic::Mic::any(room)),
            remote: Box::new(tap_macos::SystemTap::new()),
        })
    }
    #[cfg(windows)]
    {
        Ok(Sources {
            mic: Box::new(mic::Mic::any(room)),
            remote: Box::new(loopback_windows::Loopback::system()),
        })
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = room;
        Err("Recording needs macOS or Windows.".into())
    }
}
