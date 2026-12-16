//! NeMo-Speech.cpp 0.3.1 (Apache-2.0, NVIDIA) through its C ABI: Parakeet TDT for speech
//! (`include/nemo_speech/asr.h`) and Sortformer for who spoke when (`diar.h`).
//!
//! The libraries ship with the app, signed with it (macOS: `Contents/Frameworks`; Windows: the
//! Vulkan build in `speech\` and the CPU build in `speech\cpu\` beside the exe, one of them picked
//! by [`windows_speech_dir`]), and are loaded at first use, so a missing or broken library turns
//! off only transcription. Debug builds also look in `CODEMIE_SPEECH_LIB_DIR`.
//!
//! Both run on Metal (Apple Silicon) or Vulkan (Windows) when they can; if creating one there
//! fails it is created once more on the CPU, which is slower but not an error (debug builds go
//! straight to the CPU with `CODEMIE_SPEECH_CPU` set). 0.3.1 has no thread setting (it uses about
//! 4); speech threads run at [`super::lower_priority`].
//!
//! The glossary hint isn't passed: 0.3.1 ignores speech contexts on Parakeet TDT ("boosting
//! requires the Flashlight decoder"), so a hinted decode would only repeat the plain one.
use super::{lower_priority, note_cpu, Blocks, Diarizer, Engine, Piece, Turn, RATE};
use crate::workspace::models::{Result, WorkspaceError};
use libloading::Library;
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, OnceLock};

#[cfg(target_os = "macos")]
const LIBRARY: &str = "libnemo_speech_asr_c.2.dylib";
#[cfg(windows)]
const LIBRARY: &str = "nemo_speech_asr_c.dll";
#[cfg(not(any(target_os = "macos", windows)))]
const LIBRARY: &str = "libnemo_speech_asr_c.so.2";

/// Metal on Apple Silicon and Vulkan on Windows are tried first.
fn gpu_first() -> bool {
    let cpu_only = cfg!(debug_assertions) && std::env::var_os("CODEMIE_SPEECH_CPU").is_some();
    cfg!(any(
        all(target_os = "macos", target_arch = "aarch64"),
        windows
    )) && !cpu_only
}

// The C structs (asr.h, diar.h). Each starts with its own size; the library defaults any tail
// fields a smaller size leaves out.
#[repr(C)]
struct BackendConfig {
    size: usize,
    gpu: i32,
}

#[repr(C)]
struct ModelConfig {
    size: usize,
    path: *const c_char,
    name: *const c_char,
}

#[repr(C)]
struct RecognizerConfig {
    size: usize,
    backend: *const BackendConfig,
    model: *const ModelConfig,
    streaming: *const c_void,
    decoder: *const c_void,
    vad: *const c_void,
    endpointing: *const c_void,
    postproc: *const c_void,
    diar: *const c_void,
    batching: *const c_void,
    salm: *const c_void,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RecognitionOptions {
    size: usize,
    request_id: *const c_char,
    language_code: *const c_char,
    interim_results: bool,
    enable_word_time_offsets: bool,
    enable_automatic_punctuation: bool,
    verbatim_transcripts: bool,
    profanity_filter: bool,
    stop_history_eou_ms: i32,
    speech_contexts: *const c_void,
    speech_context_count: usize,
    max_alternatives: i32,
    enable_speaker_diarization: bool,
    max_speaker_count: i32,
}

#[repr(C)]
struct DiarModelConfig {
    size: usize,
    model_path: *const c_char,
    gpu: i32,
    preset: *const c_char,
    chunk_frames: i32,
    right_context_frames: i32,
    left_context_frames: i32,
    fifo_frames: i32,
    spkcache_frames: i32,
    update_period_frames: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DiarSegment {
    start_time: f64,
    end_time: f64,
    speaker: i32,
}

type Handle = *mut c_void;

/// The library's functions, bound once per process. The library stays loaded for the process's
/// life; unloading a model frees its memory.
struct Api {
    options_default: unsafe extern "C" fn() -> RecognitionOptions,
    create: unsafe extern "C" fn(*const RecognizerConfig, *mut Handle) -> i32,
    destroy: unsafe extern "C" fn(Handle),
    recognize: unsafe extern "C" fn(
        Handle,
        *const RecognitionOptions,
        *const f32,
        usize,
        i32,
        *mut Handle,
    ) -> i32,
    transcript: unsafe extern "C" fn(Handle, usize) -> *const c_char,
    word_count: unsafe extern "C" fn(Handle, usize) -> usize,
    word_text: unsafe extern "C" fn(Handle, usize, usize) -> *const c_char,
    word_start: unsafe extern "C" fn(Handle, usize, usize) -> i32,
    word_end: unsafe extern "C" fn(Handle, usize, usize) -> i32,
    language_count: unsafe extern "C" fn(Handle, usize) -> usize,
    language_code: unsafe extern "C" fn(Handle, usize, usize) -> *const c_char,
    result_destroy: unsafe extern "C" fn(Handle),
    last_error: unsafe extern "C" fn() -> *const c_char,
    diar_create: unsafe extern "C" fn(*const DiarModelConfig, *mut Handle) -> i32,
    diar_destroy: unsafe extern "C" fn(Handle),
    diar_open: unsafe extern "C" fn(Handle, *mut Handle) -> i32,
    diar_push: unsafe extern "C" fn(Handle, *const f32, usize, i32) -> i32,
    diar_finish: unsafe extern "C" fn(Handle) -> i32,
    diar_segments:
        unsafe extern "C" fn(Handle, *const c_void, *mut DiarSegment, usize, *mut usize) -> i32,
    diar_close: unsafe extern "C" fn(Handle),
    /// Loaded from the CPU-only build (Windows' `speech\cpu\`): nothing is tried on a GPU.
    cpu_only: bool,
    _library: Library,
}

/// The bound library, loaded on first use. A load that failed is tried again at the next use, so
/// a library put back while Connect runs is found without a restart.
fn api() -> Result<&'static Api> {
    static API: Loader<Api> = Loader::new();
    API.get(load, |why| {
        crate::commands::logger::write_line(
            &format!("Recording: transcription is off, the speech library didn't load: {why}"),
            "stderr",
        );
    })
    .map_err(|why| {
        WorkspaceError::new(
            "speech_unavailable",
            unavailable(&why, cfg!(debug_assertions)),
        )
    })
}

/// Something loaded once and kept, whose failed loads are tried again: [`api`]'s library.
struct Loader<T> {
    loaded: OnceLock<T>,
    /// Why the last load failed, so the same reason is logged once.
    failed: Mutex<Option<String>>,
}

impl<T> Loader<T> {
    const fn new() -> Self {
        Loader {
            loaded: OnceLock::new(),
            failed: Mutex::new(None),
        }
    }

    /// What loaded, or what `load` gives now; `log` hears a failure's reason when it is new.
    fn get<E: std::fmt::Display>(
        &self,
        load: impl FnOnce() -> std::result::Result<T, E>,
        log: impl FnOnce(&str),
    ) -> std::result::Result<&T, E> {
        if let Some(loaded) = self.loaded.get() {
            return Ok(loaded);
        }
        let mut failed = self.failed.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(loaded) = self.loaded.get() {
            return Ok(loaded);
        }
        match load() {
            Ok(loaded) => {
                *failed = None;
                Ok(self.loaded.get_or_init(|| loaded))
            }
            Err(why) => {
                let text = why.to_string();
                if failed.as_deref() != Some(text.as_str()) {
                    log(&text);
                    *failed = Some(text);
                }
                Err(why)
            }
        }
    }
}

/// Why the speech library isn't loaded.
#[derive(Debug)]
enum Unloaded {
    /// No copy of it where Connect looks: this build doesn't include it.
    Missing,
    /// A copy is there but doesn't load or lacks a symbol: the install is damaged.
    Broken(String),
}

impl From<String> for Unloaded {
    fn from(why: String) -> Self {
        Unloaded::Broken(why)
    }
}

impl std::fmt::Display for Unloaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Unloaded::Missing => write!(f, "{LIBRARY} isn't in this build"),
            Unloaded::Broken(why) => f.write_str(why),
        }
    }
}

/// What the person reads when transcription is off for want of the library: only a damaged
/// install is mended by reinstalling. `dev`: a debug build, which can load it from a folder.
fn unavailable(why: &Unloaded, dev: bool) -> String {
    match why {
        Unloaded::Missing if dev => format!(
            "This development build has no speech runtime ({LIBRARY}). `make dev` fetches it; \
             or run scripts/stage-speech.sh and set CODEMIE_SPEECH_LIB_DIR to assets/macos/speech."
        ),
        Unloaded::Missing => "This copy of Connect was built without on-device transcription. \
             Install Connect from its installer to get it."
            .to_string(),
        Unloaded::Broken(why) => format!(
            "Transcription on this computer isn't available: {why}. Reinstall Connect to restore it."
        ),
    }
}

/// Where the library may be, and whether that copy is a CPU-only build: next to the app, and in
/// debug builds `CODEMIE_SPEECH_LIB_DIR`.
fn library_dirs() -> Vec<(PathBuf, bool)> {
    let mut dirs = Vec::new();
    if cfg!(debug_assertions) {
        dirs.extend(std::env::var_os("CODEMIE_SPEECH_LIB_DIR").map(|d| (PathBuf::from(d), false)));
    }
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        dirs.push(if cfg!(windows) {
            windows_speech_dir(&exe_dir, vulkan_loads())
        } else if cfg!(target_os = "macos") {
            (exe_dir.join("../Frameworks"), false)
        } else {
            (exe_dir.join("speech"), false)
        });
    }
    dirs
}

/// Windows ships two builds whose libraries share names (`ggml.dll`, `llama.dll`, …): the Vulkan
/// build in `speech\`, whose `ggml.dll` needs the system's Vulkan loader (`vulkan-1.dll`, from the
/// graphics driver) and doesn't load without it, and the CPU build in `speech\cpu\`. The Vulkan
/// build only when the loader loads; the folder is picked before anything is loaded, so the two
/// never mix in one process. Returns the folder and whether it is the CPU build.
fn windows_speech_dir(exe_dir: &Path, vulkan_loads: bool) -> (PathBuf, bool) {
    let speech = exe_dir.join("speech");
    if vulkan_loads {
        (speech, false)
    } else {
        (speech.join("cpu"), true)
    }
}

/// Whether the system's Vulkan loader loads, searched as the Vulkan build's `ggml-vulkan.dll`
/// would find it (the default folders; `speech\` has no copy). Freed again at once.
#[cfg(windows)]
fn vulkan_loads() -> bool {
    use libloading::os::windows::{Library, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS};
    // SAFETY: the system's Vulkan loader; its initializers only set up its own state.
    unsafe { Library::load_with_flags("vulkan-1.dll", LOAD_LIBRARY_SEARCH_DEFAULT_DIRS) }.is_ok()
}

#[cfg(not(windows))]
fn vulkan_loads() -> bool {
    false
}

fn load() -> std::result::Result<Api, Unloaded> {
    let (path, cpu_only) = library_dirs()
        .into_iter()
        .map(|(d, cpu_only)| (d.join(LIBRARY), cpu_only))
        .find(|(p, _)| p.is_file())
        .ok_or(Unloaded::Missing)?;
    // SAFETY: loads NeMo-Speech.cpp, whose initializers only set up its own state.
    let library = unsafe { open(&path) }.map_err(|e| format!("{}: {e}", path.display()))?;
    crate::commands::logger::write_line(
        &format!(
            "Recording: the speech library loaded from {}{}",
            path.display(),
            if cpu_only {
                " (the CPU build: Vulkan's loader didn't load)"
            } else if cfg!(windows) {
                " (the Vulkan build)"
            } else {
                ""
            }
        ),
        "info",
    );
    // SAFETY: each symbol is bound to its asr.h / diar.h signature.
    unsafe {
        Ok(Api {
            options_default: bind(&library, "nemo_speech_asr_recognition_options_default")?,
            create: bind(&library, "nemo_speech_asr_create")?,
            destroy: bind(&library, "nemo_speech_asr_destroy")?,
            recognize: bind(&library, "nemo_speech_asr_recognize_f32")?,
            transcript: bind(&library, "nemo_speech_asr_result_transcript")?,
            word_count: bind(&library, "nemo_speech_asr_result_word_count")?,
            word_text: bind(&library, "nemo_speech_asr_result_word_text")?,
            word_start: bind(&library, "nemo_speech_asr_result_word_start_time")?,
            word_end: bind(&library, "nemo_speech_asr_result_word_end_time")?,
            language_count: bind(&library, "nemo_speech_asr_result_language_count")?,
            language_code: bind(&library, "nemo_speech_asr_result_language_code")?,
            result_destroy: bind(&library, "nemo_speech_asr_result_destroy")?,
            last_error: bind(&library, "nemo_speech_asr_last_error")?,
            diar_create: bind(&library, "nemo_speech_diar_create")?,
            diar_destroy: bind(&library, "nemo_speech_diar_destroy")?,
            diar_open: bind(&library, "nemo_speech_diar_stream_open")?,
            diar_push: bind(&library, "nemo_speech_diar_stream_push_f32")?,
            diar_finish: bind(&library, "nemo_speech_diar_stream_finish")?,
            diar_segments: bind(&library, "nemo_speech_diar_segments")?,
            diar_close: bind(&library, "nemo_speech_diar_stream_close")?,
            cpu_only,
            _library: library,
        })
    }
}

/// Windows looks for the DLL's own dependencies in its folder, not only the app's.
unsafe fn open(path: &Path) -> std::result::Result<Library, libloading::Error> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{
            Library, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        };
        // Its imports (`ggml.dll`, …) are searched in its own folder first, so they come from the
        // build [`windows_speech_dir`] picked, never from the other one.
        Library::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        )
        .map(Into::into)
    }
    #[cfg(not(windows))]
    {
        Library::new(path)
    }
}

unsafe fn bind<T: Copy>(library: &Library, name: &str) -> std::result::Result<T, String> {
    library
        .get::<T>(name.as_bytes())
        .map(|s| *s)
        .map_err(|e| format!("{name}: {e}"))
}

impl Api {
    /// `Ok` for status 0, else the library's message for the failed call (same thread).
    fn check(&self, status: i32, what: &str) -> Result<()> {
        if status == 0 {
            return Ok(());
        }
        // SAFETY: the library's thread-local message, copied before the next call.
        let why = unsafe { text((self.last_error)()) }.unwrap_or_default();
        Err(WorkspaceError::new(
            "speech_failed",
            format!("The speech engine couldn't {what} (status {status}): {why}"),
        ))
    }
}

/// A C string the library owns, copied.
unsafe fn text(p: *const c_char) -> Option<String> {
    (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
}

fn c_path(p: &Path) -> Result<CString> {
    CString::new(p.to_string_lossy().as_bytes())
        .map_err(|_| WorkspaceError::new("speech_failed", "The model path has a NUL byte."))
}

/// Creates on the GPU when allowed, [`gpu_first`] and not a CPU-only build, else or on failure once
/// on the CPU. Returns the handle, released with `destroy`, and whether it is on the GPU.
fn create_either(
    api: &Api,
    what: &str,
    gpu: bool,
    destroy: unsafe extern "C" fn(Handle),
    mut create: impl FnMut(i32, &mut Handle) -> i32,
) -> Result<(Owned, bool)> {
    if gpu && gpu_first() && !api.cpu_only {
        let mut handle = null_mut();
        let status = create(0, &mut handle);
        let owned = Owned(handle, destroy);
        if status == 0 && !handle.is_null() {
            return Ok((owned, true));
        }
        let why = api.check(status, "start").err().map(|e| e.message);
        drop(owned);
        note_cpu(what, &why.unwrap_or_default());
    }
    let mut handle = null_mut();
    let status = create(-1, &mut handle);
    let owned = Owned(handle, destroy);
    api.check(status, &format!("load the {what}"))?;
    Ok((owned, false))
}

/// Parakeet TDT 0.6B v3 (q8_0 GGUF).
pub struct NemoEngine {
    api: &'static Api,
    recognizer: Owned,
    gpu: bool,
}

// SAFETY: the recognizer is used from one thread at a time (`&mut self`), as asr.h allows.
unsafe impl Send for NemoEngine {}

impl NemoEngine {
    /// Loads the model (on a speech thread: it lowers this thread's priority) and, on the GPU,
    /// decodes a second of silence so the first real decode doesn't wait for shaders. If that
    /// decode fails, the model is loaded on the CPU instead.
    pub fn load(model: &Path, gpu: bool) -> Result<NemoEngine> {
        lower_priority();
        let api = api()?;
        let path = c_path(model)?;
        let build = |gpu| -> Result<NemoEngine> {
            let (recognizer, gpu) =
                create_either(api, "speech model", gpu, api.destroy, |gpu, out| {
                    let backend = BackendConfig {
                        size: size_of::<BackendConfig>(),
                        gpu,
                    };
                    let model = ModelConfig {
                        size: size_of::<ModelConfig>(),
                        path: path.as_ptr(),
                        name: null(),
                    };
                    let config = RecognizerConfig {
                        size: size_of::<RecognizerConfig>(),
                        backend: &backend,
                        model: &model,
                        streaming: null(),
                        decoder: null(),
                        vad: null(),
                        endpointing: null(),
                        postproc: null(),
                        diar: null(),
                        batching: null(),
                        salm: null(),
                    };
                    // SAFETY: the config and the strings it points at outlive the call.
                    unsafe { (api.create)(&config, out) }
                })?;
            Ok(NemoEngine {
                api,
                recognizer,
                gpu,
            })
        };
        let mut engine = build(gpu)?;
        if engine.gpu {
            if let Err(e) = engine.decode(&vec![0.0; RATE as usize], None) {
                drop(engine);
                note_cpu("speech model", &e.message);
                engine = build(false)?;
            }
        }
        Ok(engine)
    }
}

impl Engine for NemoEngine {
    /// One decode of the whole slice; pieces end at sentence punctuation. The hint is ignored
    /// (see the module comment).
    fn decode(&mut self, pcm16k: &[f32], _hint: Option<&str>) -> Result<Vec<Piece>> {
        lower_priority();
        if pcm16k.is_empty() {
            return Ok(Vec::new());
        }
        let api = self.api;
        // SAFETY: returns a struct by value.
        let mut options = unsafe { (api.options_default)() };
        options.enable_word_time_offsets = true;
        options.enable_automatic_punctuation = true;
        let mut result = null_mut();
        // SAFETY: the options and the samples outlive the call.
        let status = unsafe {
            (api.recognize)(
                self.recognizer.0,
                &options,
                pcm16k.as_ptr(),
                pcm16k.len(),
                RATE as i32,
                &mut result,
            )
        };
        let result = Owned(result, api.result_destroy);
        api.check(status, "decode")?;
        // SAFETY: the accessors read the result, which lives until `result` drops.
        unsafe {
            let r = result.0;
            let lang = ((api.language_count)(r, 0) > 0)
                .then(|| text((api.language_code)(r, 0, 0)))
                .flatten()
                .filter(|l| !l.is_empty());
            let words: Vec<(String, f64, f64)> = (0..(api.word_count)(r, 0))
                .filter_map(|i| {
                    let w = text((api.word_text)(r, 0, i))?;
                    let ms = |t: i32| f64::from(t) / 1000.0;
                    Some((
                        w,
                        ms((api.word_start)(r, 0, i)),
                        ms((api.word_end)(r, 0, i)),
                    ))
                })
                .collect();
            if words.is_empty() {
                // No word times: the transcript as one piece.
                let whole = text((api.transcript)(r, 0)).unwrap_or_default();
                let seconds = pcm16k.len() as f64 / f64::from(RATE);
                return Ok((!whole.trim().is_empty())
                    .then(|| Piece {
                        start: 0.0,
                        end: seconds,
                        text: whole.trim().to_string(),
                        lang: lang.clone(),
                    })
                    .into_iter()
                    .collect());
            }
            Ok(sentences(&words, lang))
        }
    }

    fn gpu(&self) -> bool {
        self.gpu
    }
}

/// Words (text, start s, end s) grouped into pieces that end at `.`, `?`, `!` or `…`.
fn sentences(words: &[(String, f64, f64)], lang: Option<String>) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut open: Vec<&(String, f64, f64)> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        open.push(w);
        let ends =
            w.0.trim_end_matches(['"', '\'', ')', '»'])
                .ends_with(['.', '?', '!', '…']);
        if ends || i + 1 == words.len() {
            out.push(Piece {
                start: open[0].1,
                end: w.2,
                text: open
                    .iter()
                    .map(|w| w.0.trim())
                    .collect::<Vec<_>>()
                    .join(" "),
                lang: lang.clone(),
            });
            open.clear();
        }
    }
    out
}

/// A library-owned handle, destroyed on drop.
struct Owned(Handle, unsafe extern "C" fn(Handle));

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the handle came from the library and is released once.
            unsafe { (self.1)(self.0) }
        }
    }
}

/// Streaming Sortformer 4spk v2 (q8_0 GGUF): at most 4 remote voices; more merge.
pub struct NemoDiarizer {
    api: &'static Api,
    model: Owned,
    gpu: bool,
}

// SAFETY: one stream at a time from `&mut self`; diar.h allows streams on any thread.
unsafe impl Send for NemoDiarizer {}

impl NemoDiarizer {
    pub fn load(model: &Path, gpu: bool) -> Result<NemoDiarizer> {
        lower_priority();
        let api = api()?;
        let path = c_path(model)?;
        let (model, gpu) =
            create_either(api, "speaker model", gpu, api.diar_destroy, |gpu, out| {
                let config = DiarModelConfig {
                    size: size_of::<DiarModelConfig>(),
                    model_path: path.as_ptr(),
                    gpu,
                    preset: null(),
                    chunk_frames: 0,
                    right_context_frames: 0,
                    // 0 is a real value here; below 0 keeps the preset's.
                    left_context_frames: -1,
                    fifo_frames: 0,
                    spkcache_frames: 0,
                    update_period_frames: 0,
                };
                // SAFETY: the config and the path outlive the call.
                unsafe { (api.diar_create)(&config, out) }
            })?;
        Ok(NemoDiarizer { api, model, gpu })
    }
}

impl Diarizer for NemoDiarizer {
    fn turns(&mut self, remote: &mut Blocks<'_>) -> Result<Vec<Turn>> {
        lower_priority();
        let api = self.api;
        let mut stream = null_mut();
        // SAFETY: the model outlives the stream, which `Owned` closes.
        let status = unsafe { (api.diar_open)(self.model.0, &mut stream) };
        let stream = Owned(stream, api.diar_close);
        api.check(status, "start speakers")?;
        // The stream takes the track a piece at a time, so it is read a block at a time.
        remote(&mut |block: &[f32]| {
            for chunk in block.chunks(RATE as usize * 10) {
                // SAFETY: the samples outlive the call.
                let status =
                    unsafe { (api.diar_push)(stream.0, chunk.as_ptr(), chunk.len(), RATE as i32) };
                api.check(status, "find speakers")?;
            }
            Ok(())
        })?;
        // SAFETY: the stream is open; the two-call pattern sizes the buffer first.
        unsafe {
            api.check((api.diar_finish)(stream.0), "finish speakers")?;
            let mut n = 0;
            api.check(
                (api.diar_segments)(stream.0, null(), null_mut(), 0, &mut n),
                "read speakers",
            )?;
            let mut segments = vec![DiarSegment::default(); n];
            api.check(
                (api.diar_segments)(stream.0, null(), segments.as_mut_ptr(), n, &mut n),
                "read speakers",
            )?;
            segments.truncate(n);
            Ok(segments
                .into_iter()
                .map(|s| Turn {
                    start: s.start_time,
                    end: s.end_time,
                    voice: s.speaker.clamp(1, i32::from(u8::MAX)) as u8,
                })
                .collect())
        }
    }

    fn gpu(&self) -> bool {
        self.gpu
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording::speech::{models, vad, whole, Transcriber};

    /// Windows' folder choice, checked on every platform (the probe itself is Windows-only).
    #[test]
    fn windows_loads_the_cpu_build_without_a_vulkan_loader() {
        let exe = Path::new("C:/Program Files/CodeMie Connect");
        assert_eq!(windows_speech_dir(exe, true), (exe.join("speech"), false));
        assert_eq!(
            windows_speech_dir(exe, false),
            (exe.join("speech").join("cpu"), true)
        );
    }

    /// A library put back while Connect runs loads at the next use; each new reason is logged once.
    #[test]
    fn a_failed_load_is_tried_again_and_logged_once_per_reason() {
        let loader = Loader::<u32>::new();
        let mut logged = Vec::new();
        assert_eq!(
            loader.get(|| Err("missing"), |why| logged.push(why.to_string())),
            Err("missing")
        );
        assert_eq!(
            loader.get(|| Err("missing"), |why| logged.push(why.to_string())),
            Err("missing")
        );
        assert_eq!(
            loader.get(|| Err("broken"), |why| logged.push(why.to_string())),
            Err("broken")
        );
        assert_eq!(
            loader.get(|| Ok::<u32, &str>(7), |why| logged.push(why.to_string())),
            Ok(&7)
        );
        let again = loader.get(
            || -> std::result::Result<u32, &'static str> { panic!("loaded twice") },
            |_| {},
        );
        assert_eq!(again, Ok(&7));
        assert_eq!(logged, ["missing", "broken"]);
    }

    #[test]
    fn only_a_damaged_install_asks_for_a_reinstall() {
        let shipped_without = unavailable(&Unloaded::Missing, false);
        assert!(
            shipped_without.contains("built without"),
            "{shipped_without}"
        );
        assert!(!shipped_without.contains("Reinstall"), "{shipped_without}");
        let dev = unavailable(&Unloaded::Missing, true);
        assert!(
            dev.contains("make dev") && !dev.contains("Reinstall"),
            "{dev}"
        );
        let broken = unavailable(&Unloaded::Broken("no symbol x".into()), false);
        assert!(
            broken.contains("no symbol x") && broken.contains("Reinstall Connect"),
            "{broken}"
        );
    }

    #[test]
    fn words_group_into_sentences() {
        let w = |t: &str, s: f64| (t.to_string(), s, s + 0.4);
        let words = [
            w("Good", 0.0),
            w("morning.", 0.5),
            w("Ready?", 1.2),
            w("Yes", 2.0),
        ];
        let got = sentences(&words, Some("en".into()));
        let texts: Vec<&str> = got.iter().map(|p| p.text.as_str()).collect();
        assert_eq!(texts, ["Good morning.", "Ready?", "Yes"]);
        assert_eq!((got[0].start, got[0].end), (0.0, 0.9));
        assert_eq!(got[2].lang.as_deref(), Some("en"));
    }

    /// 16-bit PCM mono WAV samples.
    fn read_wav(p: &Path) -> Vec<f32> {
        let b = std::fs::read(p).unwrap();
        let at = b.windows(4).position(|w| w == b"data").unwrap() + 8;
        b[at..]
            .chunks_exact(2)
            .map(|s| f32::from(i16::from_le_bytes([s[0], s[1]])) / 32768.0)
            .collect()
    }

    fn norm(s: &str) -> Vec<String> {
        s.split(|c: char| !(c.is_alphanumeric() || c == '\''))
            .map(|w| w.replace('\'', "").to_lowercase())
            .filter(|w| !w.is_empty())
            .collect()
    }

    /// Word errors (Levenshtein over normalized words) and reference length.
    fn word_errors(reference: &str, hypothesis: &str) -> (usize, usize) {
        let (r, h) = (norm(reference), norm(hypothesis));
        let mut row: Vec<usize> = (0..=h.len()).collect();
        for (i, rw) in r.iter().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, hw) in h.iter().enumerate() {
                let next = (prev + usize::from(rw != hw))
                    .min(row[j] + 1)
                    .min(row[j + 1] + 1);
                prev = row[j + 1];
                row[j + 1] = next;
            }
        }
        (row[h.len()], r.len())
    }

    /// Run by hand with the libraries and both models:
    /// `CODEMIE_SPEECH_LIB_DIR=<lib dir> SPEECH_TEST_MODELS=<dir with both GGUFs>
    /// SPEECH_TEST_FIXTURE=<dir with mic.wav, remote.wav, ref_mic.txt, ref_remote.txt>
    /// cargo test real_model_transcribes_fixture -- --ignored --nocapture`
    #[test]
    #[ignore = "needs NeMo-Speech.cpp and the models; run by hand"]
    fn real_model_transcribes_fixture() {
        let var = |k: &str| PathBuf::from(std::env::var(k).unwrap_or_else(|_| panic!("set {k}")));
        let (models_dir, fixture) = (var("SPEECH_TEST_MODELS"), var("SPEECH_TEST_FIXTURE"));
        let mut t = Transcriber::nemo(&models_dir);
        let (mut errors, mut words, mut audio, mut busy) = (0, 0, 0.0, 0.0);
        for track in ["mic", "remote"] {
            let pcm = read_wav(&fixture.join(format!("{track}.wav")));
            let reference =
                std::fs::read_to_string(fixture.join(format!("ref_{track}.txt"))).unwrap();
            println!("{track}: gpu {}", t.engine().unwrap().gpu());
            let started = std::time::Instant::now();
            let mut said = Vec::new();
            for (k, u) in vad::utterances(&pcm, RATE).into_iter().enumerate() {
                let at = u.start as f64 / f64::from(RATE);
                for p in t.decode(&pcm[u], None).unwrap() {
                    if k < 2 {
                        println!(
                            "  {:.2}-{:.2} [{:?}] {}",
                            at + p.start,
                            at + p.end,
                            p.lang,
                            p.text
                        );
                    }
                    said.push(p.text);
                }
            }
            busy += started.elapsed().as_secs_f64();
            audio += pcm.len() as f64 / f64::from(RATE);
            let (e, n) = word_errors(&reference, &said.join(" "));
            println!("{track}: WER {:.1}% ({e}/{n})", 100.0 * e as f64 / n as f64);
            (errors, words) = (errors + e, words + n);
        }
        let wer = errors as f64 / words as f64;
        println!(
            "pooled: WER {:.2}% ({errors}/{words}), RTF {:.4}",
            100.0 * wer,
            busy / audio
        );
        assert!(wer <= 0.05, "WER {wer}");

        // The diarizer replaces the engine in memory and finds both remote voices.
        let remote = read_wav(&fixture.join("remote.wav"));
        let started = std::time::Instant::now();
        let turns = t.turns(&mut whole(&remote)).unwrap();
        let gpu = t.diarizer().unwrap().gpu();
        let voices: std::collections::BTreeSet<u8> = turns.iter().map(|t| t.voice).collect();
        println!(
            "diarizer: gpu {gpu}, {} turns, voices {voices:?}, {:.1}s",
            turns.len(),
            started.elapsed().as_secs_f64()
        );
        assert_eq!(voices.len(), 2);
        assert!(models::path(&models_dir, models::PARAKEET).is_some());
    }
}
