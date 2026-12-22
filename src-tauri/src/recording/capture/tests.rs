//! Capture over fake sources (sines and silence at chosen rates and times), read back from the
//! WAV files it writes.
use super::fake::{sine, until, zeros, Fake, Seen};
use super::*;
use std::io::{Cursor, Write};
use std::sync::atomic::Ordering;

/// Samples of 16 kHz per millisecond.
const MS: usize = RATE as usize / 1000;

fn wav(dir: &Path, name: &str) -> Vec<i16> {
    hound::WavReader::open(dir.join(format!("{name}.wav")))
        .unwrap()
        .samples::<i16>()
        .map(|s| s.unwrap())
        .collect()
}

/// Where the sound starts.
fn onset(s: &[i16]) -> usize {
    s.iter().position(|v| v.abs() > 1000).expect("no sound")
}

fn near(got: usize, want: usize, by: usize) {
    assert!(
        got.abs_diff(want) <= by,
        "{got} is not within {by} of {want}"
    );
}

/// `chunks` with their times moved back and forth by up to `ms` (the first stays).
fn jitter(mut chunks: Vec<Chunk>, ms: f64) -> Vec<Chunk> {
    for (i, c) in chunks.iter_mut().enumerate() {
        let d = ms * 1000.0 * (i as f64 * 1.7).sin();
        c.epoch = (c.epoch as f64 + d) as u64;
    }
    chunks
}

struct Run {
    dir: tempfile::TempDir,
    session: Session,
    mic: Arc<Seen>,
    remote: Arc<Seen>,
}

impl Run {
    fn work(&self) -> PathBuf {
        self.dir.path().join("recordings").join("2026-12-11_100000")
    }
}

fn start(mic: Fake, remote: Fake, mute: bool, t0: Instant) -> Run {
    start_failing(mic, remote, mute, t0, None)
}

/// A session whose remote track's file fails after `remote_fails_after` bytes.
fn start_failing(
    mic: Fake,
    remote: Fake,
    mute: bool,
    t0: Instant,
    remote_fails_after: Option<usize>,
) -> Run {
    let dir = tempfile::tempdir().unwrap();
    let work = work_dir(dir.path(), "2026-12-11_100000");
    let (seen_mic, seen_remote) = (mic.seen.clone(), remote.seen.clone());
    let open = move |p: &Path| match remote_fails_after {
        Some(after) if p.ends_with("remote.wav") => TrackWriter::new(Box::new(Failing {
            inner: Cursor::new(Vec::new()),
            left: after,
        })),
        _ => TrackWriter::create(p),
    };
    let session = Session::start_with(
        &work,
        Sources {
            mic: Box::new(mic),
            remote: Box::new(remote),
        },
        Arc::new(AtomicBool::new(mute)),
        t0,
        &open,
    )
    .unwrap();
    Run {
        dir,
        session,
        mic: seen_mic,
        remote: seen_remote,
    }
}

/// A file that takes `left` bytes, then fails every write.
struct Failing {
    inner: Cursor<Vec<u8>>,
    left: usize,
}

impl Write for Failing {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.left < buf.len() {
            return Err(io::Error::other("disk full"));
        }
        self.left -= buf.len();
        self.inner.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl io::Seek for Failing {
    fn seek(&mut self, pos: io::SeekFrom) -> io::Result<u64> {
        self.inner.seek(pos)
    }
}

fn both_done(run: &Run) {
    until(|| run.mic.done.load(Ordering::SeqCst) && run.remote.done.load(Ordering::SeqCst));
}

#[test]
fn tracks_share_t0_and_stay_sample_aligned() {
    let t0 = Instant::now();
    // The mic from 100 ms after t0 at 48 kHz, its chunks arriving up to 30 ms early or late;
    // Teams from 300 ms at 44.1 kHz.
    let mic = Fake::new(vec![jitter(
        sine(Some(t0), 100.0, 2.0, 48_000, 10.0, 0.5),
        30.0,
    )]);
    let remote = Fake::new(vec![sine(Some(t0), 300.0, 2.0, 44_100, 10.0, 0.5)]);
    let run = start(mic, remote, false, t0);
    both_done(&run);
    let work = run.work();
    let meta = run.session.stop(StopReason::User);
    let (mic, remote) = (wav(&work, "mic"), wav(&work, "remote"));
    near(onset(&mic), 100 * MS, 8);
    near(onset(&remote), 300 * MS, 8);
    // Jitter under the tolerance pads nothing: each track is its start plus its 2 s.
    near(mic.len(), 100 * MS + 2 * RATE as usize, 2);
    near(remote.len(), 300 * MS + 2 * RATE as usize, 2);
    assert!(meta.tracks.iter().all(|t| t.gaps == 0), "{meta:?}");
    assert_eq!(meta.tracks[0].samples, mic.len() as u64);
}

#[test]
fn gap_over_200ms_is_padded_with_zeros() {
    let t0 = Instant::now();
    let mut remote = sine(Some(t0), 0.0, 1.0, 48_000, 10.0, 0.5);
    remote.extend(sine(Some(t0), 1500.0, 1.0, 48_000, 10.0, 0.5));
    // 100 ms is under the tolerance: no gap; the stream goes on and catches up with its time in
    // steps of about 20 ms.
    let mut mic = sine(Some(t0), 0.0, 1.0, 48_000, 10.0, 0.5);
    mic.extend(sine(Some(t0), 1100.0, 1.0, 48_000, 10.0, 0.5));
    let run = start(Fake::new(vec![mic]), Fake::new(vec![remote]), false, t0);
    both_done(&run);
    let work = run.work();
    let meta = run.session.stop(StopReason::User);
    let remote = wav(&work, "remote");
    near(remote.len(), 2500 * MS, 2);
    assert!(remote[1010 * MS..1490 * MS].iter().all(|v| *v == 0));
    near(onset(&remote[1100 * MS..]) + 1100 * MS, 1500 * MS, 8);
    assert_eq!(meta.tracks[1].gaps, 1);
    let mic = wav(&work, "mic");
    near(mic.len(), 2100 * MS, DRIFT_STEP_MS as usize * MS);
    assert_eq!(meta.tracks[0].gaps, 0);
}

#[test]
fn planned_reopen_at_new_rate_keeps_alignment() {
    let t0 = Instant::now();
    // The mic moves to a 44.1 kHz device after 2 s: a planned reopen.
    let mic = Fake::new(vec![
        sine(Some(t0), 0.0, 2.0, 48_000, 10.0, 0.5),
        sine(Some(t0), 2000.0, 2.0, 44_100, 10.0, 0.5),
    ]);
    let remote = Fake::new(vec![sine(Some(t0), 0.0, 4.0, 48_000, 10.0, 0.5)]);
    let run = start(mic, remote, false, t0);
    both_done(&run);
    let work = run.work();
    let reopens = run.mic.reopens.load(Ordering::SeqCst);
    let meta = run.session.stop(StopReason::User);
    let (mic, remote) = (wav(&work, "mic"), wav(&work, "remote"));
    assert_eq!(reopens, 1);
    near(mic.len(), remote.len(), 10 * MS);
    near(remote.len(), 4 * RATE as usize, 2);
    // A planned reopen is no restart.
    assert_eq!(meta.tracks[0].restarts, 0);
    assert_eq!(meta.tracks[0].gaps, 0);
}

#[test]
fn failures_back_off_planned_reopens_dont() {
    let t = Instant::now();
    let ms = |n: u64| Duration::from_millis(n);
    let mut s = Supervisor::default();
    // Planned reopens are immediate, three in 30 s; a fourth waits as a failure does.
    for i in 0..3 {
        assert_eq!(
            s.decide(&SourceHealth::Reopen, t + ms(i)),
            Decision::Reopen { planned: true }
        );
    }
    assert_eq!(s.decide(&SourceHealth::Reopen, t + ms(3)), Decision::Wait);
    // Failures back off 1 s, 2 s, 4 s… up to 30 s.
    let mut s = Supervisor::default();
    let failed = SourceHealth::Restart("the device went away".into());
    let mut now = t;
    for wait in [1, 2, 4, 8, 16, 30, 30] {
        let wait = Duration::from_secs(wait);
        assert_eq!(s.decide(&failed, now), Decision::Wait);
        assert_eq!(s.decide(&failed, now + wait - ms(1)), Decision::Wait);
        now += wait;
        assert_eq!(s.decide(&failed, now), Decision::Reopen { planned: false });
    }
    // Healthy for 30 s, it starts again from 1 s.
    now += Duration::from_secs(1);
    assert_eq!(s.decide(&SourceHealth::Ok, now), Decision::Wait);
    now += PLANNED_WINDOW;
    assert_eq!(s.decide(&SourceHealth::Ok, now), Decision::Wait);
    assert_eq!(s.decide(&failed, now), Decision::Wait);
    assert_eq!(
        s.decide(&failed, now + *BACKOFF.start()),
        Decision::Reopen { planned: false }
    );
}

#[test]
fn muted_mic_writes_zeros() {
    let t0 = Instant::now();
    let mic = Fake::new(vec![sine(Some(t0), 0.0, 1.0, 48_000, 10.0, 0.5)]);
    let remote = Fake::new(vec![sine(Some(t0), 0.0, 1.0, 48_000, 10.0, 0.5)]);
    let run = start(mic, remote, true, t0);
    both_done(&run);
    let work = run.work();
    run.session.stop(StopReason::User);
    let mic = wav(&work, "mic");
    near(mic.len(), RATE as usize, 2);
    assert!(mic.iter().all(|v| *v == 0));
    // Teams' audio isn't the mic: kept.
    near(onset(&wav(&work, "remote")), 0, 8);
}

#[test]
fn zeros_for_five_minutes_restart_the_track() {
    let t0 = Instant::now();
    // A revoked permission on macOS shows up as digital zeros.
    let secs = ZEROS_RESTART_S as usize + 1;
    let mut mic = Fake::new(vec![
        zeros(t0, 0.0, secs, RATE),
        sine(Some(t0), secs as f64 * 1000.0, 1.0, RATE, 10.0, 0.5),
    ]);
    mic.between = SourceHealth::Ok;
    let remote = Fake::new(vec![sine(Some(t0), 0.0, 1.0, 48_000, 10.0, 0.5)]);
    let run = start(mic, remote, false, t0);
    until(|| run.mic.reopens.load(Ordering::SeqCst) == 1);
    until(|| run.mic.done.load(Ordering::SeqCst));
    let work = run.work();
    let meta = run.session.stop(StopReason::User);
    assert_eq!(meta.tracks[0].restarts, 1);
    // It records on after the restart.
    let mic = wav(&work, "mic");
    near(mic.len(), (secs + 1) * RATE as usize, 2);
    near(onset(&mic), secs * RATE as usize, 8);
}

#[test]
fn write_error_stops_one_track_and_flags_it() {
    let t0 = Instant::now();
    let mic = Fake::new(vec![sine(Some(t0), 0.0, 2.0, 48_000, 10.0, 0.5)]);
    let remote = Fake::new(vec![sine(Some(t0), 0.0, 2.0, 48_000, 10.0, 0.5)]);
    // Teams' file takes its header and half a second.
    let run = start_failing(mic, remote, false, t0, Some(44 + RATE as usize));
    both_done(&run);
    std::thread::sleep(Duration::from_millis(300));
    let work = run.work();
    let meta = run.session.stop(StopReason::User);
    let remote = &meta.tracks[1];
    assert!(
        remote
            .error
            .as_deref()
            .is_some_and(|e| e.contains("disk full")),
        "{remote:?}"
    );
    assert!(remote.samples <= RATE as u64 / 2, "{remote:?}");
    // The mic recorded on to its end.
    assert_eq!(meta.tracks[0].error, None);
    near(wav(&work, "mic").len(), 2 * RATE as usize, 2);
}

#[test]
fn stop_finishes_every_track_even_if_one_failed() {
    let t0 = Instant::now();
    // The mic's device hangs once it has given 1 s; Teams' file fails.
    let mut mic = Fake::new(vec![sine(Some(t0), 0.0, 1.0, 48_000, 10.0, 0.5)]);
    mic.hang = Some(STOP_WAIT + Duration::from_secs(8));
    let remote = Fake::new(vec![sine(Some(t0), 0.0, 1.0, 48_000, 10.0, 0.5)]);
    let run = start_failing(mic, remote, false, t0, Some(44 + 1000));
    until(|| run.mic.hanging.load(Ordering::SeqCst) && run.remote.done.load(Ordering::SeqCst));
    let work = run.work();
    let at = Instant::now();
    let meta = run.session.stop(StopReason::User);
    assert!(at.elapsed() < STOP_WAIT + Duration::from_secs(1));
    // The hung track's file is finished all the same, with what it had (less the resampler's
    // tail, under 1 ms, which only its stuck thread could flush).
    near(wav(&work, "mic").len(), RATE as usize, MS);
    assert!(meta.tracks[0].error.is_some(), "{meta:?}");
    assert!(meta.tracks[1].error.is_some(), "{meta:?}");
    assert_eq!(meta.reason.as_deref(), Some("user"));
    assert_eq!(read_meta(&work), Some(meta));
}

#[test]
fn repair_fixes_a_killed_writers_header() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("mic.wav");
    let mut w = TrackWriter::create(&p).unwrap();
    w.write(&[0.25; 1000]).unwrap();
    w.finish().unwrap();
    // The writer went on for 500 samples, then was killed before the header said so.
    let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
    for _ in 0..500 {
        f.write_all(&(-8192i16).to_le_bytes()).unwrap();
    }
    drop(f);
    assert_eq!(wav(dir.path(), "mic").len(), 1000);
    assert!(repair_wav(&p).unwrap());
    let s = wav(dir.path(), "mic");
    assert_eq!(s.len(), 1500);
    assert_eq!(s[1499], -8192);
    assert!(!repair_wav(&p).unwrap());
    // One killed before its first header update says it holds nothing.
    let mut bytes = std::fs::read(&p).unwrap();
    bytes[4..8].copy_from_slice(&[0; 4]);
    bytes[40..44].copy_from_slice(&[0; 4]);
    std::fs::write(&p, bytes).unwrap();
    assert!(repair_wav(&p).unwrap());
    assert_eq!(wav(dir.path(), "mic").len(), 1500);
}

/// A part folder with `mic.wav` holding `secs` of sound and `meta`.
fn part(home: &Path, stamp: &str, secs: usize, meta: Option<SessionMeta>) -> PathBuf {
    let dir = work_dir(home, stamp);
    std::fs::create_dir_all(&dir).unwrap();
    let mut w = TrackWriter::create(&dir.join("mic.wav")).unwrap();
    w.write(&vec![0.25; secs * RATE as usize]).unwrap();
    w.finish().unwrap();
    if let Some(meta) = meta {
        write_meta(&dir, &meta).unwrap();
    }
    dir
}

#[test]
fn recovery_transcribes_once() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let started = SessionMeta {
        start: 1_800_000_000_000,
        ..Default::default()
    };
    let stopped = SessionMeta {
        end: Some(1_800_000_002_000),
        reason: Some("user".into()),
        ..started.clone()
    };
    let done = part(home, "2026-12-11_100000", 2, Some(stopped.clone()));
    // Connect was killed while it recorded: its header says nothing, and its meta has no end.
    let killed = part(home, "2026-12-11_110000", 3, Some(started.clone()));
    let mut bytes = std::fs::read(killed.join("mic.wav")).unwrap();
    bytes[40..44].copy_from_slice(&[0; 4]);
    std::fs::write(killed.join("mic.wav"), bytes).unwrap();
    // Transcribing one failed; another has its transcript (and its audio deleted).
    let failed = part(home, "2026-12-11_120000", 1, Some(stopped.clone()));
    std::fs::write(failed.join(TRANSCRIBE_ERROR), "the model crashed").unwrap();
    let transcribed = part(
        home,
        "2026-12-11_130000",
        1,
        Some(SessionMeta {
            audio: Audio::Kept,
            ..stopped.clone()
        }),
    );
    assert_eq!(recover(home), [done.clone(), killed.clone()]);
    let meta = read_meta(&killed).unwrap();
    assert_eq!(meta.end, Some(started.start + 3_000));
    assert_eq!(meta.reason.as_deref(), Some("quit"));
    assert_eq!(meta.tracks[0].samples, 3 * RATE as u64);
    assert_eq!(wav(&killed, "mic").len(), 3 * RATE as usize);
    // Once transcribed (or failed), a part is never handed out again.
    write_meta(
        &done,
        &SessionMeta {
            audio: Audio::Deleted,
            ..stopped
        },
    )
    .unwrap();
    std::fs::write(killed.join(TRANSCRIBE_ERROR), "no speech").unwrap();
    assert_eq!(recover(home), Vec::<PathBuf>::new());
    assert!(transcribed.exists());
}

#[test]
fn remote_voice_flag_follows_speech() {
    let flag = Arc::new(AtomicBool::new(false));
    let mut v = dsp::Voice::new(flag.clone());
    let noise: Vec<f32> = (0..2 * RATE as usize)
        .map(|i| 0.001 * ((i * 7919 % 13) as f32 - 6.0) / 6.0)
        .collect();
    v.push(&noise);
    assert!(!flag.load(Ordering::SeqCst));
    let speech: Vec<f32> = (0..RATE as usize)
        .map(|i| 0.3 * (i as f32 * 0.17).sin())
        .collect();
    v.push(&speech);
    assert!(flag.load(Ordering::SeqCst));
    // Still set 0.5 s after; cleared 0.8 s after.
    v.push(&noise[..RATE as usize / 2]);
    assert!(flag.load(Ordering::SeqCst));
    v.push(&noise[..RATE as usize / 2]);
    assert!(!flag.load(Ordering::SeqCst));
}

/// A file that only keeps its length (an hour of audio costs no disk).
#[derive(Default)]
struct Null {
    pos: u64,
    len: u64,
}

impl Write for Null {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.pos += b.len() as u64;
        self.len = self.len.max(self.pos);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl std::io::Seek for Null {
    fn seek(&mut self, to: std::io::SeekFrom) -> io::Result<u64> {
        self.pos = match to {
            std::io::SeekFrom::Start(n) => n,
            std::io::SeekFrom::End(d) => (self.len as i64 + d) as u64,
            std::io::SeekFrom::Current(d) => (self.pos as i64 + d) as u64,
        };
        Ok(self.pos)
    }
}

/// A track driven by hand (no thread, no device), writing into a [`Null`].
fn bare_track(t0_us: u64) -> Track {
    let shared = Arc::new(Shared {
        stop: AtomicBool::new(false),
        out: Mutex::new(Out {
            writer: Some(TrackWriter::new(Box::new(Null::default())).unwrap()),
            stats: TrackStats::default(),
        }),
    });
    Track::new(Box::new(Fake::new(vec![])), shared, t0_us)
}

/// A device clock ±100 ppm off the capture clock (USB and Bluetooth are), for an hour, its
/// chunks drained up to 5 ms early or late: the track stays within 30 ms of true time, without
/// a "gap", and no correction pads or drops more than about 20 ms.
#[test]
fn clock_drift_is_followed_in_small_steps() {
    for ppm in [100.0, -100.0] {
        let t0 = 1_000_000_000u64;
        let mut track = bare_track(t0);
        // Each chunk is 1 s of the device's samples, which takes 1/(1+ppm) s of true time.
        let real_s = 1.0 / (1.0 + ppm * 1e-6);
        let mut last = 0i64;
        let mut worst = 0i64;
        for i in 0..3600u64 {
            let true_us = i as f64 * real_s * 1e6;
            let jitter = 5_000.0 * (i as f64 * 1.7).sin();
            let chunk = Chunk {
                epoch: t0 + (true_us + jitter).max(0.0) as u64,
                rate: RATE,
                samples: vec![0.1; RATE as usize],
            };
            assert!(track.place(chunk));
            // Where the track is (owed drops taken off), against where this chunk truly ends.
            let at = track.written() as i64 - track.skip as i64;
            let truth = ((true_us + real_s * 1e6) * RATE as f64 / 1e6) as i64;
            worst = worst.max((at - truth).abs());
            let step = at - last - RATE as i64;
            assert!(
                step.abs() <= 21 * MS as i64,
                "{ppm} ppm: chunk {i} moved by {step} samples"
            );
            last = at;
        }
        assert!(
            worst <= 30 * MS as i64,
            "{ppm} ppm: {worst} samples off true time"
        );
        assert_eq!(lock(&track.shared.out).stats.gaps, 0, "{ppm} ppm");
    }
}

/// System Audio Recording a probe couldn't confirm (silence) is granted once a recording's
/// remote track carries sound.
#[test]
fn a_remote_track_with_sound_confirms_system_audio() {
    use crate::recording::permissions::{probed, set_unconfirmed, Probe};
    set_unconfirmed();
    let t0 = Instant::now();
    let mic = Fake::new(vec![zeros(t0, 0.0, 1, 48_000)]);
    let remote = Fake::new(vec![sine(Some(t0), 0.0, 0.5, 48_000, 10.0, 0.5)]);
    let run = start(mic, remote, false, t0);
    both_done(&run);
    run.session.stop(StopReason::User);
    assert_eq!(probed(), Some(Probe::Granted));
}

/// A file system that refuses to sync folders (FUSE, network mounts) doesn't fail the write: the
/// file is written and named already.
#[test]
fn a_folder_that_cant_be_synced_still_takes_the_write() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("meta.json");
    DIR_SYNC_FAILS.with(|f| f.set(true));
    let written = write_synced(&path, b"{}");
    DIR_SYNC_FAILS.with(|f| f.set(false));
    written.unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"{}");
    assert!(!dir.path().join("meta.json.tmp").exists());
}
