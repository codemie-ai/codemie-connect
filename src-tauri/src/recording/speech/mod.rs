//! Speech on this computer (spec §7). Audio never leaves it; only the models are downloaded
//! ([`models`]). An [`Engine`] turns 16 kHz mono audio into [`Piece`]s of text and a [`Diarizer`]
//! finds who spoke when on the remote track; [`nemo`] runs both on NeMo-Speech.cpp. [`vad`] cuts a
//! track into utterances, [`aec`] removes the remote's echo from the mic track after the call, and
//! [`guards`] drop lines that aren't speech.
//!
//! The [`Transcriber`] holds at most one model in memory: the engine is unloaded before the
//! diarizer loads (on CPU both together come close to spec §13's 1.2 GB), and whichever is loaded
//! goes after [`models::UNLOAD_AFTER_S`] unused.
#![allow(dead_code)] // The live loop and the final pass (plan task 7b) drive this module.
pub mod aec;
pub mod guards;
pub mod models;
pub mod nemo;
pub mod vad;

use crate::workspace::models::{Result, WorkspaceError};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The sample rate every engine and track uses.
pub const RATE: u32 = 16_000;

/// Decoded text. Times are seconds from the start of the audio given to [`Engine::decode`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Piece {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// The language the engine detected (`en`, `uk`, ...), when it says.
    pub lang: Option<String>,
}

/// Speech to text. `hint` is the glossary as a bare vocabulary list (comma or line separated).
pub trait Engine: Send {
    fn decode(&mut self, pcm16k: &[f32], hint: Option<&str>) -> Result<Vec<Piece>>;
    /// True when it runs on Metal or Vulkan rather than the CPU.
    fn gpu(&self) -> bool {
        false
    }
}

/// One stretch of one remote voice. Times are seconds from the start of the track; `voice` counts
/// from 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    pub start: f64,
    pub end: f64,
    pub voice: u8,
}

/// A track handed over a block at a time, from its start, each time it is called: each block
/// goes to the function it is given, in order. A whole track needn't be in memory.
pub type Blocks<'a> = dyn FnMut(&mut Block<'_>) -> Result<()> + 'a;

/// What a [`Blocks`] hands each block to.
pub type Block<'a> = dyn FnMut(&[f32]) -> Result<()> + 'a;

/// [`Blocks`] of a track already in memory, in one block.
#[cfg(test)]
pub fn whole(pcm: &[f32]) -> impl FnMut(&mut Block<'_>) -> Result<()> + '_ {
    move |each| each(pcm)
}

/// Who spoke when on the remote track.
pub trait Diarizer: Send {
    /// The turns of the track `remote` hands over (once per call, from its start).
    fn turns(&mut self, remote: &mut Blocks<'_>) -> Result<Vec<Turn>>;
    /// True when it runs on Metal or Vulkan rather than the CPU.
    fn gpu(&self) -> bool {
        false
    }
}

/// The code of the speech library's own failures (`nemo.rs`): only these can be the GPU's.
const LIBRARY_FAILED: &str = "speech_failed";

/// Builds a model; the flag says whether it may use the GPU.
type Loader<T> = Box<dyn FnMut(bool) -> Result<Box<T>> + Send>;

/// Loads the engine and the diarizer when asked, one at a time, and unloads whichever is loaded
/// once it has gone unused for [`models::UNLOAD_AFTER_S`]. A model that the speech library fails
/// on the GPU (`speech_failed`; a track that can't be read is not the GPU's) is rebuilt on the
/// CPU and the call made once more; both load on the CPU until the models unload for being idle,
/// and the next load tries the GPU again.
pub struct Transcriber {
    load_engine: Loader<dyn Engine>,
    load_diarizer: Loader<dyn Diarizer>,
    engine: Option<Box<dyn Engine>>,
    diarizer: Option<Box<dyn Diarizer>>,
    used: Instant,
    cpu_only: bool,
}

impl Transcriber {
    pub fn new(load_engine: Loader<dyn Engine>, load_diarizer: Loader<dyn Diarizer>) -> Self {
        Transcriber {
            load_engine,
            load_diarizer,
            engine: None,
            diarizer: None,
            used: Instant::now(),
            cpu_only: false,
        }
    }

    /// Parakeet and Sortformer on NeMo-Speech.cpp, from the models downloaded into `models_dir`.
    pub fn nemo(models_dir: &Path) -> Self {
        let model = |id: &'static str| {
            let dir = models_dir.to_path_buf();
            move || -> Result<PathBuf> {
                models::path(&dir, id).ok_or_else(|| {
                    WorkspaceError::new(
                        "speech_unavailable",
                        "The speech models aren't downloaded. Set up Meeting Recorder again.",
                    )
                })
            }
        };
        let (engine, diarizer) = (model(models::PARAKEET), model(models::SORTFORMER));
        Transcriber::new(
            Box::new(move |gpu| {
                Ok(Box::new(nemo::NemoEngine::load(&engine()?, gpu)?) as Box<dyn Engine>)
            }),
            Box::new(move |gpu| {
                Ok(Box::new(nemo::NemoDiarizer::load(&diarizer()?, gpu)?) as Box<dyn Diarizer>)
            }),
        )
    }

    /// The engine, loaded now if it isn't (the diarizer is unloaded first).
    pub fn engine(&mut self) -> Result<&mut dyn Engine> {
        self.used = Instant::now();
        if self.engine.is_none() {
            self.diarizer = None;
            self.engine = Some((self.load_engine)(!self.cpu_only)?);
        }
        Ok(self.engine.as_deref_mut().expect("loaded above"))
    }

    /// Decodes with the engine (see [`Engine::decode`]); on a GPU failure, once more on the CPU.
    pub fn decode(&mut self, pcm16k: &[f32], hint: Option<&str>) -> Result<Vec<Piece>> {
        let mut out = self.engine()?.decode(pcm16k, hint);
        if let Err(e) = &out {
            if e.code == LIBRARY_FAILED && self.engine.as_ref().is_some_and(|m| m.gpu()) {
                self.gpu_failed("speech model", e);
                out = self.engine()?.decode(pcm16k, hint);
            }
        }
        self.used = Instant::now();
        out
    }

    /// The remote track's turns from the diarizer (see [`Diarizer::turns`]); on a GPU failure,
    /// once more on the CPU (`remote` is read again). A read of `remote` that fails is its own
    /// error, not the GPU's: it isn't retried.
    pub fn turns(&mut self, remote: &mut Blocks<'_>) -> Result<Vec<Turn>> {
        let mut out = self.diarizer()?.turns(remote);
        if let Err(e) = &out {
            if e.code == LIBRARY_FAILED && self.diarizer.as_ref().is_some_and(|m| m.gpu()) {
                self.gpu_failed("speaker model", e);
                out = self.diarizer()?.turns(remote);
            }
        }
        self.used = Instant::now();
        out
    }

    /// Drops the models and loads them on the CPU until they unload for being idle.
    fn gpu_failed(&mut self, what: &str, e: &WorkspaceError) {
        note_cpu(what, &e.message);
        self.cpu_only = true;
        (self.engine, self.diarizer) = (None, None);
    }

    /// The diarizer, loaded now if it isn't (the engine is unloaded first).
    fn diarizer(&mut self) -> Result<&mut dyn Diarizer> {
        self.used = Instant::now();
        if self.diarizer.is_none() {
            self.engine = None;
            self.diarizer = Some((self.load_diarizer)(!self.cpu_only)?);
        }
        Ok(self.diarizer.as_deref_mut().expect("loaded above"))
    }

    /// Whether the engine runs on a GPU; `false` while none is loaded (nothing is loaded to ask).
    pub fn on_gpu(&self) -> bool {
        self.engine.as_ref().is_some_and(|m| m.gpu())
    }

    /// Unloads both models now (the final pass, before it holds whole tracks in memory).
    pub fn unload(&mut self) {
        (self.engine, self.diarizer) = (None, None);
    }

    /// Unloads whatever has gone unused for [`models::UNLOAD_AFTER_S`] at `now`; the next load
    /// tries the GPU again (a failure there may have been passing, as after a sleep). True when
    /// something was unloaded.
    pub fn unload_idle(&mut self, now: Instant) -> bool {
        let loaded = self.engine.is_some() || self.diarizer.is_some();
        if !loaded
            || now.saturating_duration_since(self.used)
                < Duration::from_secs(models::UNLOAD_AFTER_S)
        {
            return false;
        }
        (self.engine, self.diarizer) = (None, None);
        self.cpu_only = false;
        true
    }
}

/// Logs once per process that a model runs on the CPU because the GPU failed it.
fn note_cpu(what: &str, why: &str) {
    static NOTED: AtomicBool = AtomicBool::new(false);
    if !NOTED.swap(true, Ordering::Relaxed) {
        crate::commands::logger::write_line(
            &format!("Recording: the {what} runs on the CPU (slower): the GPU failed: {why}"),
            "stderr",
        );
    }
}

/// Speech work yields to the person's: QoS utility on macOS, below normal on Windows. It applies to
/// the calling thread, so call it only on a thread that does speech work. On macOS the CPU
/// workers NeMo-Speech.cpp starts from this thread inherit the class (measured: they run at base
/// priority 20 with it); a Windows thread's priority is not inherited by the threads it starts.
pub fn lower_priority() {
    #[cfg(target_os = "macos")]
    // SAFETY: sets this thread's own QoS class.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    #[cfg(windows)]
    // SAFETY: lowers this thread's own priority.
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(test)]
pub mod fake {
    //! A scripted engine and diarizer for the live and final-pass tests.
    use super::*;
    use std::collections::VecDeque;

    #[derive(Default)]
    pub struct FakeEngine {
        /// What each decode returns, in order; an empty script decodes to nothing.
        pub script: VecDeque<Vec<Piece>>,
        /// Seconds of wall time each second of audio takes to decode.
        pub rtf: f64,
        pub gpu: bool,
        /// Every decode fails, as a GPU that went away would.
        pub fail: bool,
        pub decodes: usize,
    }

    impl Engine for FakeEngine {
        fn decode(&mut self, pcm16k: &[f32], _hint: Option<&str>) -> Result<Vec<Piece>> {
            self.decodes += 1;
            if self.fail {
                return Err(WorkspaceError::new("speech_failed", "fake failure"));
            }
            let seconds = pcm16k.len() as f64 / f64::from(RATE);
            std::thread::sleep(Duration::from_secs_f64(seconds * self.rtf));
            Ok(self.script.pop_front().unwrap_or_default())
        }

        fn gpu(&self) -> bool {
            self.gpu
        }
    }

    #[derive(Default)]
    pub struct FakeDiarizer {
        pub turns: Vec<Turn>,
        pub gpu: bool,
        /// Every call fails, as a GPU that went away would.
        pub fail: bool,
    }

    impl Diarizer for FakeDiarizer {
        fn turns(&mut self, remote: &mut Blocks<'_>) -> Result<Vec<Turn>> {
            // Fed the whole track, as the real diarizer is.
            remote(&mut |_block| Ok(()))?;
            if self.fail {
                return Err(WorkspaceError::new("speech_failed", "fake failure"));
            }
            Ok(self.turns.clone())
        }

        fn gpu(&self) -> bool {
            self.gpu
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{FakeDiarizer, FakeEngine};
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    /// Counts the models in memory: a loader adds one, a drop takes it away.
    struct Counted<T> {
        inner: T,
        live: Arc<AtomicUsize>,
    }

    impl<T> Drop for Counted<T> {
        fn drop(&mut self) {
            self.live.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl Engine for Counted<FakeEngine> {
        fn decode(&mut self, pcm16k: &[f32], hint: Option<&str>) -> Result<Vec<Piece>> {
            self.inner.decode(pcm16k, hint)
        }
    }

    impl Diarizer for Counted<FakeDiarizer> {
        fn turns(&mut self, remote: &mut Blocks<'_>) -> Result<Vec<Turn>> {
            self.inner.turns(remote)
        }
    }

    #[test]
    fn engine_and_diarizer_take_turns_in_memory_and_unload_when_idle() {
        let live = Arc::new(AtomicUsize::new(0));
        let (a, b) = (live.clone(), live.clone());
        let mut t = Transcriber::new(
            Box::new(move |_gpu| {
                a.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Counted {
                    inner: FakeEngine::default(),
                    live: a.clone(),
                }) as Box<dyn Engine>)
            }),
            Box::new(move |_gpu| {
                b.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Counted {
                    inner: FakeDiarizer::default(),
                    live: b.clone(),
                }) as Box<dyn Diarizer>)
            }),
        );
        t.decode(&[0.0; 160], None).unwrap();
        assert_eq!(live.load(Ordering::SeqCst), 1);
        t.turns(&mut whole(&[0.0; 160])).unwrap();
        assert_eq!(live.load(Ordering::SeqCst), 1, "the engine went first");
        t.engine().unwrap();
        assert_eq!(live.load(Ordering::SeqCst), 1, "the diarizer went first");

        let soon = Instant::now() + Duration::from_secs(models::UNLOAD_AFTER_S - 5);
        assert!(!t.unload_idle(soon));
        assert_eq!(live.load(Ordering::SeqCst), 1);
        let later = Instant::now() + Duration::from_secs(models::UNLOAD_AFTER_S + 1);
        assert!(t.unload_idle(later));
        assert_eq!(live.load(Ordering::SeqCst), 0);
    }

    type Loads = Arc<Mutex<Vec<(&'static str, bool)>>>;

    /// A transcriber whose models run on the GPU when allowed and `gpu_there`, fail there, and
    /// fail on the CPU too when `cpu_fails`; with the (model, GPU allowed) of every load.
    fn flaky(gpu_there: bool, cpu_fails: bool) -> (Transcriber, Loads) {
        let loads = Loads::default();
        let (a, b) = (loads.clone(), loads.clone());
        let t = Transcriber::new(
            Box::new(move |gpu| {
                a.lock().unwrap().push(("engine", gpu));
                let gpu = gpu && gpu_there;
                Ok(Box::new(FakeEngine {
                    script: vec![vec![said()]; 4].into(),
                    gpu,
                    fail: gpu || cpu_fails,
                    ..FakeEngine::default()
                }) as Box<dyn Engine>)
            }),
            Box::new(move |gpu| {
                b.lock().unwrap().push(("diarizer", gpu));
                let gpu = gpu && gpu_there;
                Ok(Box::new(FakeDiarizer {
                    turns: vec![TURN],
                    gpu,
                    fail: gpu || cpu_fails,
                }) as Box<dyn Diarizer>)
            }),
        );
        (t, loads)
    }

    const TURN: Turn = Turn {
        start: 0.0,
        end: 1.0,
        voice: 1,
    };

    fn said() -> Piece {
        Piece {
            start: 0.0,
            end: 1.0,
            text: "Hello.".into(),
            lang: None,
        }
    }

    #[test]
    fn a_gpu_failure_mid_work_is_retried_once_on_the_cpu() {
        // The engine fails on the GPU: that call is redone on the CPU, and from then on both
        // models load on the CPU.
        let (mut t, loads) = flaky(true, false);
        assert_eq!(t.decode(&[0.0; 160], None).unwrap(), [said()]);
        assert_eq!(t.decode(&[0.0; 160], None).unwrap(), [said()]);
        assert_eq!(t.turns(&mut whole(&[0.0; 160])).unwrap(), [TURN]);
        assert_eq!(
            *loads.lock().unwrap(),
            [("engine", true), ("engine", false), ("diarizer", false)]
        );

        // The same for the diarizer.
        let (mut t, loads) = flaky(true, false);
        assert_eq!(t.turns(&mut whole(&[0.0; 160])).unwrap(), [TURN]);
        assert_eq!(
            *loads.lock().unwrap(),
            [("diarizer", true), ("diarizer", false)]
        );

        // A failure on the CPU is an error, not retried.
        let (mut t, loads) = flaky(false, true);
        assert_eq!(
            t.decode(&[0.0; 160], None).unwrap_err().code,
            "speech_failed"
        );
        assert_eq!(*loads.lock().unwrap(), [("engine", true)]);

        // Retried once only.
        let (mut t, loads) = flaky(true, true);
        assert!(t.decode(&[0.0; 160], None).is_err());
        assert_eq!(
            *loads.lock().unwrap(),
            [("engine", true), ("engine", false)]
        );
    }

    /// A track that can't be read fails the diarizer with its own error: not retried on the CPU,
    /// not read again, and the GPU model stays.
    #[test]
    fn a_read_error_on_a_gpu_model_is_not_retried_on_the_cpu() {
        let loads = Loads::default();
        let b = loads.clone();
        let mut t = Transcriber::new(
            Box::new(|gpu| {
                Ok(Box::new(FakeEngine {
                    gpu,
                    ..FakeEngine::default()
                }) as Box<dyn Engine>)
            }),
            Box::new(move |gpu| {
                b.lock().unwrap().push(("diarizer", gpu));
                Ok(Box::new(FakeDiarizer {
                    gpu,
                    ..FakeDiarizer::default()
                }) as Box<dyn Diarizer>)
            }),
        );
        let mut reads = 0;
        let mut unread = |_each: &mut Block<'_>| -> Result<()> {
            reads += 1;
            Err(WorkspaceError::new(
                "transcribe_failed",
                "The recording couldn't be read.",
            ))
        };
        assert_eq!(t.turns(&mut unread).unwrap_err().code, "transcribe_failed");
        assert_eq!(reads, 1, "not read again");
        assert_eq!(
            *loads.lock().unwrap(),
            [("diarizer", true)],
            "no CPU rebuild"
        );
        assert!(t.turns(&mut whole(&[0.0; 160])).is_ok());
        assert_eq!(
            *loads.lock().unwrap(),
            [("diarizer", true)],
            "the GPU model stays"
        );
    }

    /// After a GPU failure the models load on the CPU until they unload for being idle; the next
    /// load tries the GPU again.
    #[test]
    fn the_gpu_is_tried_again_after_an_idle_unload() {
        let (mut t, loads) = flaky(true, false);
        t.decode(&[0.0; 160], None).unwrap();
        t.decode(&[0.0; 160], None).unwrap();
        assert_eq!(
            *loads.lock().unwrap(),
            [("engine", true), ("engine", false)]
        );
        let later = Instant::now() + Duration::from_secs(models::UNLOAD_AFTER_S + 1);
        assert!(t.unload_idle(later));
        t.decode(&[0.0; 160], None).unwrap();
        assert_eq!(
            *loads.lock().unwrap(),
            [
                ("engine", true),
                ("engine", false),
                ("engine", true),
                ("engine", false)
            ],
            "tried on the GPU again"
        );
    }

    #[test]
    fn idle_time_counts_from_the_end_of_a_call() {
        let mut t = Transcriber::new(
            Box::new(|_| {
                Ok(Box::new(FakeEngine {
                    rtf: 0.5,
                    ..FakeEngine::default()
                }) as Box<dyn Engine>)
            }),
            Box::new(|_| Ok(Box::new(FakeDiarizer::default()) as Box<dyn Diarizer>)),
        );
        let started = Instant::now();
        // 0.1 s of audio at RTF 0.5: the call takes 50 ms.
        t.decode(&[0.0; 1_600], None).unwrap();
        let idle = Duration::from_secs(models::UNLOAD_AFTER_S);
        assert!(!t.unload_idle(started + idle + Duration::from_millis(20)));
        assert!(t.unload_idle(Instant::now() + idle));
    }
}
