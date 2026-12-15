//! The speech thread (spec §7): one at a time, at the lowest priority, never on tokio's pool or
//! the watcher (`speech::lower_priority` sets the thread's class for good). It owns the one
//! [`Transcriber`], so the live pass and the final passes share its models.
//!
//! - While a part records and the settings and this computer allow it, it runs the live pass
//!   ([`LiveRun`]) every [`LIVE_EVERY`], when the CPU is idle enough and Teams isn't sharing.
//! - Final passes queue ([`Recorder::transcribe`]) and run one after the other. A pass yields to
//!   a Teams call, recorded or not: it waits between utterances while one is on (running the live
//!   pass of a new part meanwhile), and between the blocks the echo canceller, the utterance
//!   cutter and the diarizer read (with the models busy, so the live pass waits too); it goes on
//!   after.
//! - A pass that ends tells `Transcribed`; a failed one wrote `transcribe.error` and is never
//!   tried again by itself. The live probe runs after a pass, when it was never run and no call
//!   records.
//!
//! Nothing runs while the `recording` feature is off: queued passes wait, and a pass under way
//! waits with its models let go. No final pass starts while a call is on. A pass that panics
//! fails its part (`speech_failed`) and the thread goes on.
use super::capture;
use super::finish::{self, Pass};
use super::live::{self, CpuIdle, LivePolicy, LiveRun};
use super::settings::Live;
use super::speech::{self, Transcriber};
use super::voices::NamingInput;
use super::{lock, LiveState, PauseWhy, Recorder, RecorderEvent};
use crate::workspace::models::WorkspaceError;
use std::collections::VecDeque;
use std::panic::{self, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

/// Makes the transcriber (the app's: NeMo-Speech.cpp over the downloaded models).
pub type TxMaker = Box<dyn Fn() -> Transcriber + Send + Sync>;

/// How often the live pass looks at the growing remote track.
pub const LIVE_EVERY: Duration = Duration::from_secs(2);
/// How long the idle thread sleeps between looks (models unload after 2 minutes unused).
const IDLE_WAIT: Duration = Duration::from_secs(30);
/// Progress is told in steps of this share.
const PROGRESS_STEP: f32 = 0.1;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Job {
    stamp: String,
    meeting_id: String,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// Something to look at (a job, or a part started): the thread doesn't wait.
    poked: bool,
    started: bool,
}

#[derive(Default)]
pub(super) struct Speech {
    queue: Mutex<Queue>,
    wake: Condvar,
    /// The pass under way: stamp, meeting and progress. Set when its job is taken from the
    /// queue, under the queue's lock, so a part is always either queued or under way.
    current: Mutex<Option<(String, String, f32)>>,
    /// The part whose pass is counted in its `transcribe.attempt` now. A quit takes the count
    /// back under this lock, and a pass counts itself under it only while Connect isn't quitting.
    attempt: Mutex<Option<String>>,
    make: OnceLock<TxMaker>,
}

impl Speech {
    /// The pass under way, for the recorder's state.
    pub(super) fn current(&self) -> Option<(String, String, f32)> {
        lock(&self.current).clone()
    }
}

impl Recorder {
    /// Where the speech thread gets its transcriber, set once when the app starts. Without it
    /// nothing is transcribed (parts wait in `transcribing`).
    pub fn set_transcriber(&self, make: TxMaker) {
        if self.speech.make.set(make).is_err() {
            log::warn!("recording: the transcriber was set already");
        }
    }

    /// Queues part `stamp`'s final pass (of meeting `meeting_id`): once, whoever asks again.
    pub fn transcribe(&self, stamp: String, meeting_id: String) {
        let job = Job { stamp, meeting_id };
        {
            let mut q = lock(&self.speech.queue);
            let running = lock(&self.speech.current)
                .as_ref()
                .is_some_and(|c| c.0 == job.stamp);
            if !running && !q.jobs.contains(&job) {
                q.jobs.push_back(job);
            }
        }
        self.poke_speech();
    }

    /// Retry (the meeting's): part `stamp`'s error and its count of passes that never ended are
    /// cleared, and its pass queued. A part queued or under way already is left as it is. An
    /// error that can't be cleared is told, and nothing is queued.
    pub fn retry(&self, stamp: String, meeting_id: String) -> Result<(), WorkspaceError> {
        {
            // Under the queue's lock: the speech thread takes a job and marks it under way
            // under it too, so the part can't start between the look and the clearing.
            let q = lock(&self.speech.queue);
            let running = lock(&self.speech.current)
                .as_ref()
                .is_some_and(|c| c.0 == stamp);
            let queued = q.jobs.iter().any(|j| j.stamp == stamp);
            if let (false, false, Some(c)) = (running, queued, self.capture.get()) {
                let work = capture::work_dir(&c.root, &stamp);
                match std::fs::remove_file(work.join(capture::TRANSCRIBE_ERROR)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(_) => {
                        return Err(WorkspaceError::new(
                            "validation",
                            "Connect can’t clear this part’s error.",
                        ))
                    }
                }
                finish::end_attempt(&work);
            }
        }
        self.transcribe(stamp, meeting_id);
        Ok(())
    }

    /// Whether part `stamp`'s final pass is queued or under way (under the queue's lock, as the
    /// speech thread takes a job and marks it under way).
    pub fn transcribes(&self, stamp: &str) -> bool {
        let q = lock(&self.speech.queue);
        let running = lock(&self.speech.current)
            .as_ref()
            .is_some_and(|c| c.0 == stamp);
        running || q.jobs.iter().any(|j| j.stamp == stamp)
    }

    /// Whether part `stamp` waits in the queue.
    #[cfg(test)]
    pub(crate) fn is_queued(&self, stamp: &str) -> bool {
        lock(&self.speech.queue)
            .jobs
            .iter()
            .any(|j| j.stamp == stamp)
    }

    /// Connect quits: the pass under way, cut off by the quit, doesn't count as one that took
    /// Connect down.
    pub(super) fn quit_speech(&self) {
        let mut attempt = lock(&self.speech.attempt);
        if let (Some(stamp), Some(c)) = (attempt.take(), self.capture.get()) {
            finish::undo_attempt(&capture::work_dir(&c.root, &stamp));
        }
        // Nor the GPU work it cut off (the speech thread's models share the data folder).
        if let Some(c) = self.capture.get() {
            speech::quit_gpu_work(&speech::models::models_dir(&c.root));
        }
    }

    /// Wakes the speech thread when final passes are queued: the call they waited for ended.
    pub(super) fn wake_waiting(&self) {
        let waiting = !lock(&self.speech.queue).jobs.is_empty();
        if waiting {
            self.poke_speech();
        }
    }

    /// Wakes the speech thread (started now if it isn't): a job came, or a part started.
    pub(super) fn poke_speech(&self) {
        if self.speech.make.get().is_none() {
            return;
        }
        let mut q = lock(&self.speech.queue);
        q.poked = true;
        if !q.started {
            let me = self.me.clone();
            let spawned = std::thread::Builder::new()
                .name("speech".into())
                .spawn(move || run(me));
            match spawned {
                Ok(_) => q.started = true,
                Err(e) => capture::note(&format!("the speech thread didn't start: {e}")),
            }
        }
        self.speech.wake.notify_all();
    }

    /// Whether a final pass waits now: a Teams call is on (recorded or not) or the feature is
    /// off. Never while Connect quits.
    fn speech_held(&self) -> bool {
        let busy = self.recording() || lock(&self.inner).call.is_some() || !self.sink.active();
        busy && !self.quitting()
    }

    /// The next job when the feature is on and no call is on; else waits a while for one (or a
    /// poke).
    fn next_job(&self) -> Option<Job> {
        let free = !self.speech_held() && !self.quitting();
        let mut q = lock(&self.speech.queue);
        if free {
            if let Some(job) = q.jobs.pop_front() {
                *lock(&self.speech.current) =
                    Some((job.stamp.clone(), job.meeting_id.clone(), 0.0));
                return Some(job);
            }
        }
        if !q.poked {
            q = self
                .speech
                .wake
                .wait_timeout(q, IDLE_WAIT)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        q.poked = false;
        None
    }

    /// The part being recorded and its work folder, when it is captured and the feature is on.
    fn live_part(&self) -> Option<PathBuf> {
        let stamp = lock(&self.inner).part.as_ref()?.stamp.clone();
        let root = &self.capture.get()?.root;
        self.sink.active().then(|| capture::work_dir(root, &stamp))
    }

    /// Teams' share tray or picker is up (the window reader holds off).
    fn sharing(&self) -> bool {
        lock(&self.reader)
            .as_ref()
            .is_some_and(|r| r.wiring.sharing.load(std::sync::atomic::Ordering::SeqCst))
    }

    /// Sets the live transcript's state of the part being recorded; the window hears a change.
    fn set_live(&self, live: LiveState) {
        let changed = {
            let mut inner = lock(&self.inner);
            match inner.part.as_mut() {
                Some(p) if p.live != live => {
                    p.live = live;
                    true
                }
                _ => false,
            }
        };
        if changed {
            self.sink.emit(RecorderEvent::Changed);
        }
    }

    /// One look of the live pass at the part being recorded. False when there is none, or the
    /// settings or this computer leave the transcript to the end of the call.
    fn live_tick(
        &self,
        tx: &mut Transcriber,
        run: &mut Option<LiveRun>,
        cpu: &mut CpuIdle,
    ) -> bool {
        let Some(work) = self.live_part() else {
            *run = None;
            return false;
        };
        let policy = LivePolicy::of(&self.sink.settings()).filter(|p| p.capable);
        let Some(policy) = policy else {
            self.set_live(LiveState::After);
            return false;
        };
        cpu.sample();
        // One sample says nothing yet: the state stays as it is until a second.
        let Some(idle) = cpu.idle() else {
            return true;
        };
        let sharing = self.sharing();
        let paused = lock(&self.inner)
            .part
            .as_ref()
            .is_some_and(|p| p.live == LiveState::Paused(PauseWhy::Busy));
        if live::too_busy(idle, paused) || !policy.run_now(idle, sharing) {
            let why = if sharing {
                PauseWhy::Sharing
            } else {
                PauseWhy::Busy
            };
            self.set_live(LiveState::Paused(why));
            return true;
        }
        self.set_live(LiveState::Live);
        if run.as_ref().is_none_or(|r| r.work != work) {
            *run = Some(LiveRun::new(&work));
        }
        if let Some(r) = run.as_mut() {
            r.mic = policy.mic;
            match r.step(tx) {
                Ok(says) => self.tell_live(&work, says),
                Err(e) => {
                    capture::note(&format!("the live transcript stopped: {}", e.message));
                    self.set_live(LiveState::After);
                    *run = None;
                    return false;
                }
            }
        }
        true
    }

    /// The new live lines of part `work` go to the window (text only), when `work` is the part
    /// being recorded now.
    pub(super) fn tell_live(&self, work: &std::path::Path, lines: Vec<live::Say>) {
        let part = lock(&self.inner)
            .part
            .as_ref()
            .map(|p| (p.stamp.clone(), p.meeting_id.clone()));
        let Some((stamp, meeting_id)) = part else {
            return;
        };
        if lines.is_empty() || work.file_name().and_then(|n| n.to_str()) != Some(stamp.as_str()) {
            return;
        }
        self.sink.emit(RecorderEvent::Live {
            stamp,
            meeting_id,
            lines,
        });
    }

    /// The progress of the pass under way; the window hears it in [`PROGRESS_STEP`]s.
    fn set_progress(&self, share: f32) {
        let tell = {
            let mut current = lock(&self.speech.current);
            match current.as_mut() {
                Some(c) if share >= c.2 + PROGRESS_STEP || share >= 1.0 && c.2 < 1.0 => {
                    c.2 = share;
                    true
                }
                _ => false,
            }
        };
        if tell {
            self.sink.emit(RecorderEvent::Changed);
        }
    }

    /// A final pass that panicked: its part fails (`speech_failed`) like any failed pass,
    /// unless its text was written already.
    fn pass_crashed(&self, job: Job) {
        capture::note(&format!("part {}'s pass panicked", job.stamp));
        *lock(&self.speech.attempt) = None;
        // The pass told its end already: the panic came after it (the probe's).
        if lock(&self.speech.current).take().is_none() {
            return;
        }
        let work = self
            .capture
            .get()
            .map(|c| capture::work_dir(&c.root, &job.stamp));
        let done = work.as_deref().and_then(finish::outcome) == Some(Ok(()));
        let error = (!done).then(|| {
            let e = WorkspaceError::new(
                "speech_failed",
                "The transcription stopped unexpectedly. Try again.",
            );
            if let Some(w) = &work {
                finish::fail(w, &e);
            }
            (e.code, e.message)
        });
        self.sink.emit(RecorderEvent::Transcribed {
            stamp: job.stamp,
            meeting_id: job.meeting_id,
            ok: done,
            error,
        });
    }

    /// Part `job`'s final pass, if it still waits for one.
    fn final_pass(
        &self,
        job: Job,
        tx: &mut Transcriber,
        run: &mut Option<LiveRun>,
        cpu: &mut CpuIdle,
    ) {
        let work = self
            .capture
            .get()
            .map(|c| capture::work_dir(&c.root, &job.stamp));
        // Its files are gone (the meeting or its folder was removed): it can never finish.
        if work.as_deref().is_some_and(|w| !w.is_dir()) {
            *lock(&self.speech.current) = None;
            let e = finish::files_gone();
            capture::note(&format!("part {}'s files are gone", job.stamp));
            self.sink.emit(RecorderEvent::Transcribed {
                stamp: job.stamp,
                meeting_id: job.meeting_id,
                ok: false,
                error: Some((e.code, e.message)),
            });
            return;
        }
        let Some(work) = work.filter(|w| finish::waiting(w)) else {
            *lock(&self.speech.current) = None;
            return;
        };
        let s = self.sink.settings();
        let naming = NamingInput {
            me: self.sink.my_name(),
            ..Default::default()
        };
        let mut yield_to = |share: f32, tx: &mut Transcriber| {
            self.set_progress(share);
            // A call is on, or the feature was turned off: wait (with no model in memory while
            // off), running a new part's live pass.
            while self.speech_held() {
                if !self.sink.active() {
                    tx.unload();
                }
                if !self.live_tick(tx, run, cpu) {
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
                std::thread::sleep(LIVE_EVERY);
            }
        };
        // Within the echo canceller, the utterance cutter and the diarizer the models are busy:
        // the wait runs no live pass, and a part recording meanwhile says its live transcript is
        // paused while this computer is busy.
        let hold = || {
            while self.speech_held() {
                let live = lock(&self.inner).part.as_ref().map(|p| p.live);
                if live == Some(LiveState::Live) {
                    self.set_live(LiveState::Paused(PauseWhy::Busy));
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        };
        // A pass waiting behind a recording isn't an attempt yet: it is counted once it can
        // start, unless Connect quits (then it doesn't start).
        yield_to(0.0, tx);
        let begun = {
            let mut attempt = lock(&self.speech.attempt);
            if self.quitting() {
                *lock(&self.speech.current) = None;
                return;
            }
            let begun = finish::begin_attempt(&work);
            if begun.is_ok() {
                *attempt = Some(job.stamp.clone());
            }
            begun
        };
        self.sink.emit(RecorderEvent::Changed);
        let out = match begun.and_then(|()| self.sink.meeting_dir(&job.meeting_id)) {
            Ok(dir) => finish::transcribe_part(
                &work,
                &dir,
                tx,
                &naming,
                &mut Pass {
                    keep_audio: s.keep_audio,
                    aec: s.aec,
                    yield_to: &mut yield_to,
                    hold: &hold,
                },
            )
            .map(|_| ()),
            Err(e) => {
                finish::fail(&work, &e);
                Err(e)
            }
        };
        *lock(&self.speech.attempt) = None;
        *lock(&self.speech.current) = None;
        if let Err(e) = &out {
            capture::note(&format!(
                "part {} wasn't transcribed: {}",
                job.stamp, e.message
            ));
        }
        self.sink.emit(RecorderEvent::Transcribed {
            stamp: job.stamp,
            meeting_id: job.meeting_id,
            ok: out.is_ok(),
            error: out.err().map(|e| (e.code, e.message)),
        });
        // First use: is this computer live-capable, and for the mic too (a computer probed before
        // the mic's rule has only the first)? Adaptive and During both read the mic's answer.
        // Only while the feature is on and no call is on (recorded or not: the probe counts the
        // whole process's CPU).
        let calm = self.sink.active() && lock(&self.inner).call.is_none() && !self.recording();
        let unknown = s.live_capable.is_none() || s.live_mic.is_none();
        if matches!(s.live, Live::Adaptive | Live::During) && unknown && calm {
            let stored = live::probe_and_store(tx, |v, mic| self.sink.set_live_capable(v, mic));
            if let Err(e) = stored {
                capture::note(&format!("the live probe didn't run: {}", e.message));
            }
        }
    }
}

/// The speech thread's end, a panic's included: the next poke starts another.
struct Ended(Weak<Recorder>);

impl Drop for Ended {
    fn drop(&mut self) {
        if let Some(rec) = self.0.upgrade() {
            lock(&rec.speech.queue).started = false;
        }
    }
}

/// The speech thread: live while a part records, else the queued final passes, else it waits
/// (the models unload after two minutes unused).
fn run(me: Weak<Recorder>) {
    let _ended = Ended(me.clone());
    speech::lower_priority();
    let mut tx: Option<Transcriber> = None;
    let mut live: Option<LiveRun> = None;
    let mut cpu = CpuIdle::default();
    loop {
        let Some(rec) = me.upgrade() else {
            return;
        };
        let Some(make) = rec.speech.make.get() else {
            return;
        };
        let t = tx.get_or_insert_with(make);
        if rec.live_tick(t, &mut live, &mut cpu) {
            drop(rec);
            std::thread::sleep(LIVE_EVERY);
            continue;
        }
        if let Some(job) = rec.next_job() {
            let again = job.clone();
            let pass = panic::catch_unwind(AssertUnwindSafe(|| {
                rec.final_pass(job, t, &mut live, &mut cpu);
            }));
            if pass.is_err() {
                // The models may be in any state: a new transcriber for what comes next.
                tx = None;
                live = None;
                rec.pass_crashed(again);
                continue;
            }
        }
        t.unload_idle(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::super::testkit::recorder;
    use super::super::{finish, Capture};
    use super::*;
    use crate::recording::finish::testkit::{part, transcriber, utterances, Log, Script};
    use std::sync::Arc;

    /// A recorder whose parts live under `dir`, with no speech thread (the test takes the jobs).
    fn idle(dir: &std::path::Path) -> Arc<Recorder> {
        let (_, rec, _) = recorder(1_800_007_200_000);
        rec.set_capture(Capture {
            root: dir.into(),
            open: Box::new(|| Err("no devices in this test".into())),
            open_any: Box::new(|_| Err("no devices in this test".into())),
        });
        rec
    }

    /// A job taken from the queue is under way at once: Retry in between neither queues it again
    /// nor clears the count of the pass about to start.
    #[test]
    fn a_job_taken_is_under_way_for_retry() {
        let dir = tempfile::tempdir().unwrap();
        let rec = idle(dir.path());
        let speech = utterances(1, 1.0, 1.0);
        let work = part(dir.path(), "2027-01-15_090000", &speech, &speech);
        std::fs::write(work.join(finish::ATTEMPT), "1\n").unwrap();
        rec.transcribe("2027-01-15_090000".into(), "sync".into());
        let job = rec.next_job().unwrap();
        assert_eq!(job.stamp, "2027-01-15_090000");
        rec.retry("2027-01-15_090000".into(), "sync".into())
            .unwrap();
        assert!(lock(&rec.speech.queue).jobs.is_empty(), "not queued again");
        assert_eq!(finish::attempts(&work), 1, "the count stays");
    }

    /// A quit between taking a job and counting its pass: the pass doesn't start and the count a
    /// crash left stays as it was.
    #[test]
    fn a_quit_before_a_pass_counts_leaves_the_count() {
        let dir = tempfile::tempdir().unwrap();
        let rec = idle(dir.path());
        let speech = utterances(1, 1.0, 1.0);
        let work = part(dir.path(), "2027-01-15_090000", &speech, &speech);
        std::fs::write(work.join(finish::ATTEMPT), "1\n").unwrap();
        rec.transcribe("2027-01-15_090000".into(), "sync".into());
        let job = rec.next_job().unwrap();
        rec.quit();
        assert_eq!(finish::attempts(&work), 1, "the quit took nothing back");
        let log = Log::default();
        let mut tx = transcriber(&Arc::new(Script::default()), &log);
        rec.final_pass(job, &mut tx, &mut None, &mut CpuIdle::default());
        assert_eq!(finish::attempts(&work), 1, "the pass didn't start");
        assert!(log.lock().unwrap().is_empty());
        assert!(rec.speech.current().is_none());
    }

    /// A pass taken from the queue and then waiting (a recording started, or the feature was
    /// turned off) isn't an attempt yet: a crash while it waits would use up the part's tries. It
    /// is counted once it starts.
    #[test]
    fn a_pass_waiting_to_start_is_not_an_attempt_yet() {
        let dir = tempfile::tempdir().unwrap();
        let (sink, rec, _) = recorder(1_800_007_200_000);
        rec.set_capture(Capture {
            root: dir.path().into(),
            open: Box::new(|| Err("no devices in this test".into())),
            open_any: Box::new(|_| Err("no devices in this test".into())),
        });
        let speech = utterances(1, 1.0, 1.0);
        let work = part(dir.path(), "2027-01-15_090000", &speech, &speech);
        rec.transcribe("2027-01-15_090000".into(), "sync".into());
        let job = rec.next_job().unwrap();
        sink.on.store(false, std::sync::atomic::Ordering::SeqCst);
        let log = Log::default();
        let mut tx = transcriber(&Arc::new(Script::default()), &log);
        let passing = rec.clone();
        let pass = std::thread::spawn(move || {
            passing.final_pass(job, &mut tx, &mut None, &mut CpuIdle::default());
        });
        std::thread::sleep(Duration::from_millis(1_200));
        assert_eq!(finish::attempts(&work), 0, "not counted while it waits");
        sink.on.store(true, std::sync::atomic::Ordering::SeqCst);
        pass.join().unwrap();
        assert!(log.lock().unwrap().iter().any(|l| l == "decode"), "it ran");
        assert_eq!(finish::attempts(&work), 0, "an ended pass clears its count");
    }

    /// A queued pass doesn't start while a Teams call is on, recorded or not.
    #[test]
    fn a_queued_pass_waits_for_an_unrecorded_call() {
        let dir = tempfile::tempdir().unwrap();
        let rec = idle(dir.path());
        let speech = utterances(1, 1.0, 1.0);
        part(dir.path(), "2027-01-15_090000", &speech, &speech);
        rec.transcribe("2027-01-15_090000".into(), "sync".into());
        rec.call_started(1_800_010_800);
        lock(&rec.speech.queue).poked = true;
        assert!(rec.next_job().is_none(), "not while the call is on");
        rec.call_ended(1_800_010_860);
        assert!(rec.next_job().is_some(), "once it ends");
    }

    /// The diarizer (as the echo canceller and the utterance cutter) waits between the blocks it
    /// reads while a Teams call is on: a call that starts mid-diarizer, unrecorded and then
    /// recorded, stops its progress until it ends; the part recorded meanwhile says its live
    /// transcript is paused.
    #[test]
    fn the_diarizer_waits_while_a_call_is_on() {
        use crate::recording::capture::{self, fake::sine, fake::Fake};
        use crate::recording::finish::testkit::said;
        use crate::recording::speech::fake::FakeEngine;
        use crate::recording::speech::{Blocks, Diarizer, Engine, Turn};
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        use std::sync::mpsc;

        /// Counts the blocks it is fed; after the first it waits for the test's go.
        struct Counting(Arc<AtomicUsize>, mpsc::Sender<()>, mpsc::Receiver<()>);
        impl Diarizer for Counting {
            fn turns(
                &mut self,
                remote: &mut Blocks<'_>,
            ) -> crate::workspace::models::Result<Vec<Turn>> {
                remote(&mut |_| {
                    if self.0.fetch_add(1, SeqCst) == 0 {
                        self.1.send(()).unwrap();
                        self.2.recv().unwrap();
                    }
                    Ok(())
                })?;
                Ok(Vec::new())
            }
        }

        let dir = tempfile::tempdir().unwrap();
        let (sink, rec, _) = recorder(1_800_010_800_000);
        rec.set_capture(Capture {
            root: dir.path().into(),
            open: Box::new(|| {
                Ok(capture::Sources {
                    mic: Box::new(Fake::live(sine(None, 0.0, 0.5, 48_000, 2.0, 0.5))),
                    remote: Box::new(Fake::live(sine(None, 0.0, 0.5, 48_000, 2.0, 0.5))),
                })
            }),
            open_any: Box::new(|_| Err("no devices in this test".into())),
        });
        *lock(&sink.meetings) = Some(dir.path().join("meetings"));
        // Three blocks of the remote track (83 s), three utterances decoded; no mic.
        part(
            dir.path(),
            "2027-01-15_090000",
            &[],
            &utterances(3, 1.0, 20.0),
        );
        rec.transcribe("2027-01-15_090000".into(), "sync".into());
        let job = rec.next_job().unwrap();
        let blocks = Arc::new(AtomicUsize::new(0));
        let (first_tx, first) = mpsc::channel();
        let (go, go_rx) = mpsc::channel();
        let mut diarizer = Some(Counting(blocks.clone(), first_tx, go_rx));
        let mut tx = Transcriber::new(
            Box::new(|_gpu| {
                Ok(Box::new(FakeEngine {
                    script: (0..3).map(|_| said("Hello there.")).collect(),
                    ..Default::default()
                }) as Box<dyn Engine>)
            }),
            Box::new(move |_gpu| {
                Ok(Box::new(diarizer.take().expect("loaded once")) as Box<dyn Diarizer>)
            }),
        );
        let passing = rec.clone();
        let pass = std::thread::spawn(move || {
            passing.final_pass(job, &mut tx, &mut None, &mut CpuIdle::default());
        });
        first
            .recv_timeout(Duration::from_secs(10))
            .expect("the diarizer started");
        rec.call_started(1_800_010_800);
        go.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(
            blocks.load(SeqCst),
            1,
            "no progress while an unrecorded call is on"
        );
        rec.record_now(None).unwrap();
        assert!(rec.recording());
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(blocks.load(SeqCst), 1, "no progress while it records");
        assert_eq!(
            lock(&rec.inner).part.as_ref().map(|p| p.live),
            Some(LiveState::Paused(PauseWhy::Busy)),
            "its live transcript is paused"
        );
        rec.stop();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(
            blocks.load(SeqCst),
            1,
            "nor after its Stop while the call goes on"
        );
        rec.call_ended(1_800_010_900);
        pass.join().unwrap();
        assert_eq!(
            blocks.load(SeqCst),
            3,
            "the whole track once the call ended"
        );
        assert!(lock(&sink.emitted).iter().any(|e| matches!(
            e,
            RecorderEvent::Transcribed { stamp, ok: true, .. } if stamp == "2027-01-15_090000"
        )));
    }
}
