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

/// Who spoke when on the remote track.
pub trait Diarizer: Send {
    fn turns(&mut self, remote: &[f32]) -> Result<Vec<Turn>>;
    /// True when it runs on Metal or Vulkan rather than the CPU.
    fn gpu(&self) -> bool {
        false
    }
}

type Loader<T> = Box<dyn FnMut() -> Result<Box<T>> + Send>;

/// Loads the engine and the diarizer when asked, one at a time, and unloads whichever is loaded
/// once it has gone unused for [`models::UNLOAD_AFTER_S`].
pub struct Transcriber {
    load_engine: Loader<dyn Engine>,
    load_diarizer: Loader<dyn Diarizer>,
    engine: Option<Box<dyn Engine>>,
    diarizer: Option<Box<dyn Diarizer>>,
    used: Instant,
}

impl Transcriber {
    pub fn new(load_engine: Loader<dyn Engine>, load_diarizer: Loader<dyn Diarizer>) -> Self {
        Transcriber {
            load_engine,
            load_diarizer,
            engine: None,
            diarizer: None,
            used: Instant::now(),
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
            Box::new(move || Ok(Box::new(nemo::NemoEngine::load(&engine()?)?) as Box<dyn Engine>)),
            Box::new(move || {
                Ok(Box::new(nemo::NemoDiarizer::load(&diarizer()?)?) as Box<dyn Diarizer>)
            }),
        )
    }

    /// The engine, loaded now if it isn't (the diarizer is unloaded first).
    pub fn engine(&mut self) -> Result<&mut dyn Engine> {
        self.used = Instant::now();
        if self.engine.is_none() {
            self.diarizer = None;
            self.engine = Some((self.load_engine)()?);
        }
        Ok(self.engine.as_deref_mut().expect("loaded above"))
    }

    /// The diarizer, loaded now if it isn't (the engine is unloaded first).
    pub fn diarizer(&mut self) -> Result<&mut dyn Diarizer> {
        self.used = Instant::now();
        if self.diarizer.is_none() {
            self.engine = None;
            self.diarizer = Some((self.load_diarizer)()?);
        }
        Ok(self.diarizer.as_deref_mut().expect("loaded above"))
    }

    /// Unloads whatever has gone unused for [`models::UNLOAD_AFTER_S`] at `now`. True when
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
        true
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
        pub decodes: usize,
    }

    impl Engine for FakeEngine {
        fn decode(&mut self, pcm16k: &[f32], _hint: Option<&str>) -> Result<Vec<Piece>> {
            self.decodes += 1;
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
    }

    impl Diarizer for FakeDiarizer {
        fn turns(&mut self, _remote: &[f32]) -> Result<Vec<Turn>> {
            Ok(self.turns.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::{FakeDiarizer, FakeEngine};
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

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
        fn turns(&mut self, remote: &[f32]) -> Result<Vec<Turn>> {
            self.inner.turns(remote)
        }
    }

    #[test]
    fn engine_and_diarizer_take_turns_in_memory_and_unload_when_idle() {
        let live = Arc::new(AtomicUsize::new(0));
        let (a, b) = (live.clone(), live.clone());
        let mut t = Transcriber::new(
            Box::new(move || {
                a.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Counted {
                    inner: FakeEngine::default(),
                    live: a.clone(),
                }) as Box<dyn Engine>)
            }),
            Box::new(move || {
                b.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Counted {
                    inner: FakeDiarizer::default(),
                    live: b.clone(),
                }) as Box<dyn Diarizer>)
            }),
        );
        t.engine().unwrap().decode(&[0.0; 160], None).unwrap();
        assert_eq!(live.load(Ordering::SeqCst), 1);
        t.diarizer().unwrap().turns(&[0.0; 160]).unwrap();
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
}
