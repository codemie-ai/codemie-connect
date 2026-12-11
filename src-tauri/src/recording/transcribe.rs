//! The speech thread (spec §7): one at a time, at the lowest priority, never on tokio's pool or
//! the watcher (`speech::lower_priority` sets the thread's class for good). It owns the one
//! [`Transcriber`], so the live pass and the final passes share its models.
//!
//! - While a part records and the settings and this computer allow it, it runs the live pass
//!   ([`LiveRun`]) every [`LIVE_EVERY`], when the CPU is idle enough and Teams isn't sharing.
//! - Final passes queue ([`Recorder::transcribe`]) and run one after the other. A pass yields to
//!   a new recording: it waits between utterances while one is on (running the live pass of the
//!   new part meanwhile) and goes on after.
//! - A pass that ends tells `Transcribed`; a failed one wrote `transcribe.error` and is never
//!   tried again by itself. The live probe runs after a pass, when it was never run and no call
//!   records.
//!
//! Nothing runs while the `recording` feature is off: queued passes wait.
use super::capture;
use super::finish::{self, Pass};
use super::live::{self, CpuIdle, LivePolicy, LiveRun};
use super::settings::Live;
use super::speech::{self, Transcriber};
use super::voices::NamingInput;
use super::{lock, LiveState, PauseWhy, Recorder, RecorderEvent};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock};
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
    /// The pass under way: stamp, meeting and progress.
    current: Mutex<Option<(String, String, f32)>>,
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

    /// The next job when the feature is on; else waits a while for one (or a poke).
    fn next_job(&self) -> Option<Job> {
        let mut q = lock(&self.speech.queue);
        if self.sink.active() && !self.quitting() {
            if let Some(job) = q.jobs.pop_front() {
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
        let sharing = self.sharing();
        if !policy.run_now(cpu.idle(), sharing) {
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
            if let Err(e) = r.step(tx) {
                capture::note(&format!("the live transcript stopped: {}", e.message));
                self.set_live(LiveState::After);
                *run = None;
                return false;
            }
        }
        true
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

    /// Part `job`'s final pass, if it still waits for one.
    fn final_pass(
        &self,
        job: Job,
        tx: &mut Transcriber,
        run: &mut Option<LiveRun>,
        cpu: &mut CpuIdle,
    ) {
        let Some(root) = self.capture.get().map(|c| c.root.clone()) else {
            return;
        };
        let work = capture::work_dir(&root, &job.stamp);
        if !finish::waiting(&work) {
            return;
        }
        *lock(&self.speech.current) = Some((job.stamp.clone(), job.meeting_id.clone(), 0.0));
        self.sink.emit(RecorderEvent::Changed);
        let s = self.sink.settings();
        let naming = NamingInput {
            me: self.sink.my_name(),
            ..Default::default()
        };
        let mut yield_to = |share: f32, tx: &mut Transcriber| {
            self.set_progress(share);
            while self.recording() && !self.quitting() {
                if !self.live_tick(tx, run, cpu) {
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
                std::thread::sleep(LIVE_EVERY);
            }
        };
        let out = match self.sink.meeting_dir(&job.meeting_id) {
            Ok(dir) => finish::transcribe_part(
                &work,
                &dir,
                tx,
                &naming,
                &mut Pass {
                    keep_audio: s.keep_audio,
                    aec: s.aec,
                    yield_to: &mut yield_to,
                },
            )
            .map(|_| ()),
            Err(e) => {
                finish::fail(&work, &e);
                Err(e)
            }
        };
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
        // First use: is this computer live-capable? Never while a call records.
        if s.live == Live::Adaptive && s.live_capable.is_none() && !self.recording() {
            let stored = live::probe_and_store(tx, |v| self.sink.set_live_capable(v));
            if let Err(e) = stored {
                capture::note(&format!("the live probe didn't run: {}", e.message));
            }
        }
    }
}

/// The speech thread: live while a part records, else the queued final passes, else it waits
/// (the models unload after two minutes unused).
fn run(me: std::sync::Weak<Recorder>) {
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
        let tx = tx.get_or_insert_with(make);
        if rec.live_tick(tx, &mut live, &mut cpu) {
            drop(rec);
            std::thread::sleep(LIVE_EVERY);
            continue;
        }
        if let Some(job) = rec.next_job() {
            rec.final_pass(job, tx, &mut live, &mut cpu);
        }
        tx.unload_idle(Instant::now());
    }
}
