//! Spec §13's budgets measured on this computer, run by hand outside the sandbox:
//! `cargo test --release --lib rec_perf -- --ignored --nocapture --test-threads=1`
//! (one test alone, e.g. `--exact recording::perf_tests::rec_perf_with_live`, keeps its peak
//! memory its own). The names avoid `live_`, which `cargo test live_` (the hand-run Claude tests)
//! would pick up.
//!
//! A two-track call of `REC_PERF_MINUTES` (default 10) goes through the paths that need no device:
//! the capture threads' work (10 ms chunks at 48 kHz, resampled and written as the tracks), the
//! live pass every `LIVE_EVERY` of call as the tracks grow (live on), then the final pass. Connect's
//! own CPU is read around each step (getrusage; GetProcessTimes on Windows: the whole process, the
//! speech library's threads included), its peak memory at the end. A number that isn't read prints
//! "-", never a verdict. With `CODEMIE_SPEECH_LIB_DIR` and
//! `SPEECH_TEST_MODELS` set the real engine decodes; otherwise the scripted fake engine does, which
//! measures Connect's own work without the models'. The call is `SPEECH_TEST_FIXTURE`'s `mic.wav`
//! (or `REC_PERF_MIC`, e.g. `mic_speakers.wav` for a call without headphones, which echo
//! cancelling works on) and `remote.wav` looped when it is set, else generated talk. It is written
//! to WAVs once and fed from them a chunk at a time, so the test holds no copy of the call and the
//! peak memory is Connect's. `[mem]` lines give the memory at each model load and after each phase.
use super::capture::{self, dsp::Resampler, Audio, SessionMeta, TrackStats, TrackWriter, RATE};
use super::finish::{self, testkit, Pass};
use super::live::LiveRun;
use super::speech::{models, nemo, Diarizer, Engine, Transcriber};
use super::transcribe::LIVE_EVERY;
use super::voices::NamingInput;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// This process's CPU time so far (user + system), seconds; NaN where it isn't read.
fn cpu_s() -> f64 {
    #[cfg(unix)]
    {
        // SAFETY: getrusage fills the struct it is given.
        let mut u: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
        let s = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 / 1e6;
        s(u.ru_utime) + s(u.ru_stime)
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
        let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
        // SAFETY: fills the four times it is given, for this process.
        let read = unsafe {
            GetProcessTimes(
                GetCurrentProcess(),
                &mut created,
                &mut exited,
                &mut kernel,
                &mut user,
            )
        };
        // 100 ns units.
        let s = |t: FILETIME| {
            ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64 / 1e7
        };
        read.map_or(f64::NAN, |()| s(kernel) + s(user))
    }
    #[cfg(not(any(unix, windows)))]
    f64::NAN
}

/// One §13 row: `value` against `limit` (lower is better). A value that wasn't read (an error, or
/// NaN) prints "-" and no verdict; a `partial` one, which leaves out part of what the budget covers,
/// is only ever "partial" or "OVER".
fn row(
    situation: &str,
    budget: &str,
    (value, limit, partial): (Result<f64, String>, f64, bool),
    measured: impl FnOnce(f64) -> String,
) {
    let (measured, verdict) = match value {
        Ok(v) if v.is_nan() => ("- (not read on this platform)".to_string(), "-"),
        Ok(v) if v > limit => (measured(v), "OVER"),
        Ok(v) => (measured(v), if partial { "partial" } else { "within" }),
        Err(why) => (format!("- ({why})"), "-"),
    };
    println!("| {situation} | {budget} | {measured} | {verdict} |");
}

/// A row this test doesn't measure.
fn by_eye(situation: &str, budget: &str, how: &str) {
    println!("| {situation} | {budget} | {how} | - |");
}

fn env_path(k: &str) -> Option<PathBuf> {
    std::env::var_os(k).map(PathBuf::from)
}

/// A release build reads the library only beside the app (a debug build reads
/// `CODEMIE_SPEECH_LIB_DIR` itself), so the test binary (`target/release/deps/`) gets it there:
/// on macOS a link `target/release/Frameworks` to `CODEMIE_SPEECH_LIB_DIR` (`assets/macos/speech`),
/// replaced when it points elsewhere or nowhere; on Windows a fresh copy of the folder
/// (`assets\windows\speech`, with its `cpu\`) as `target\release\deps\speech\`.
fn place_library(lib: &Path) {
    if cfg!(debug_assertions) {
        return;
    }
    let exe_dir = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    #[cfg(target_os = "macos")]
    {
        let link = exe_dir.join("../Frameworks");
        match std::fs::read_link(&link) {
            Ok(to) if to == lib => return,
            Ok(_) => std::fs::remove_file(&link).unwrap(),
            Err(_) if link.symlink_metadata().is_ok() => {
                panic!("{} isn't a link; move it away", link.display())
            }
            Err(_) => {}
        }
        std::os::unix::fs::symlink(lib, &link).unwrap();
    }
    #[cfg(windows)]
    {
        let speech = exe_dir.join("speech");
        if speech.exists() {
            std::fs::remove_dir_all(&speech).unwrap();
        }
        copy_dir(lib, &speech);
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = (lib, exe_dir);
}

#[cfg(windows)]
fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let dest = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_dir(&path, &dest);
        } else {
            std::fs::copy(&path, &dest).unwrap();
        }
    }
}

/// This process's resident memory now, MB (macOS); `None` elsewhere.
fn rss_now_mb() -> Option<i64> {
    #[cfg(target_os = "macos")]
    {
        let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
        // SAFETY: fills the `size` bytes of task info it is given, for this process.
        let got = unsafe {
            libc::proc_pidinfo(
                libc::getpid(),
                libc::PROC_PIDTASKINFO,
                0,
                (&mut info as *mut libc::proc_taskinfo).cast(),
                size,
            )
        };
        (got == size).then_some((info.pti_resident_size / (1024 * 1024)) as i64)
    }
    #[cfg(not(target_os = "macos"))]
    None
}

/// Prints the memory now and the peak so far, after `what`.
fn mem(what: &str) {
    println!(
        "[mem] {what}: now {:?} MB, peak {:?} MB",
        rss_now_mb(),
        testkit::peak_rss_mb()
    );
}

/// [`Transcriber::nemo`]'s models, each load printed with the memory before and after it.
fn nemo_counted(models_dir: &Path) -> Transcriber {
    let model = |id| models::path(models_dir, id).expect("the speech models");
    let (engine, diarizer) = (model(models::PARAKEET), model(models::SORTFORMER));
    let (mut engines, mut diarizers) = (0, 0);
    Transcriber::new(
        Box::new(move |gpu| {
            engines += 1;
            mem(&format!("engine load {engines} (gpu {gpu}), before"));
            let e = nemo::NemoEngine::load(&engine, gpu)?;
            mem(&format!("engine load {engines}, after"));
            Ok(Box::new(e) as Box<dyn Engine>)
        }),
        Box::new(move |gpu| {
            diarizers += 1;
            mem(&format!("diarizer load {diarizers} (gpu {gpu}), before"));
            let d = nemo::NemoDiarizer::load(&diarizer, gpu)?;
            mem(&format!("diarizer load {diarizers}, after"));
            Ok(Box::new(d) as Box<dyn Diarizer>)
        }),
    )
}

/// The engine: real with the library and the models, else the scripted fake.
fn transcriber() -> (Transcriber, &'static str) {
    match (
        env_path("CODEMIE_SPEECH_LIB_DIR"),
        env_path("SPEECH_TEST_MODELS"),
    ) {
        (Some(lib), Some(models)) => {
            place_library(&lib);
            (nemo_counted(&models), "real engine (NeMo-Speech.cpp)")
        }
        _ => (
            testkit::transcriber(
                &Arc::new(testkit::Script::default()),
                &testkit::Log::default(),
            ),
            "fake engine (scripted, no models)",
        ),
    }
}

/// The call's two tracks, `minutes` long, written once as `mic.wav` and `remote.wav` in `dir`:
/// the fixture looped, or generated talk (the remote talks 4 s in 5.5, the mic 2 s in 5.5 while it
/// is quiet). Only the fixture is held while writing, never the call. Returns the tracks' paths
/// and their length in samples.
fn call(dir: &Path, minutes: f64) -> ([PathBuf; 2], usize, &'static str) {
    let len = (minutes * 60.0 * f64::from(RATE)) as usize;
    let (mic, remote, what) = match env_path("SPEECH_TEST_FIXTURE") {
        Some(dir) => (
            finish::read_all(
                &dir.join(std::env::var("REC_PERF_MIC").unwrap_or_else(|_| "mic.wav".into())),
            )
            .unwrap(),
            finish::read_all(&dir.join("remote.wav")).unwrap(),
            "the fixture looped",
        ),
        None => {
            let mut mic = testkit::quiet(3.0);
            mic.extend(testkit::talk(2.0));
            mic.extend(testkit::quiet(0.5));
            let remote = testkit::utterances(1, 4.0, 0.75);
            (mic, remote, "generated talk")
        }
    };
    let paths = ["mic", "remote"].map(|n| dir.join(format!("{n}.wav")));
    for (path, base) in paths.iter().zip([mic, remote]) {
        let mut w = TrackWriter::create(path).unwrap();
        let mut left = len;
        while left > 0 {
            let n = left.min(base.len());
            w.write(&base[..n]).unwrap();
            left -= n;
        }
        w.finish().unwrap();
    }
    (paths, len, what)
}

/// One call through capture, live (when `live`) and the final pass, printing §13's rows.
fn scenario(live: bool) {
    let minutes: f64 = std::env::var("REC_PERF_MINUTES")
        .ok()
        .and_then(|m| m.parse().ok())
        .unwrap_or(10.0);
    let (mut tx, engine) = transcriber();
    let source_dir = tempfile::tempdir().unwrap();
    let (sources, len, source) = call(source_dir.path(), minutes);
    let secs = len as f64 / f64::from(RATE);
    println!(
        "\nrec_perf: live {}, {engine}, a {minutes} min call of {source}",
        if live { "on" } else { "off" }
    );

    let home = tempfile::tempdir().unwrap();
    let work = capture::work_dir(home.path(), "2027-01-15_100000");
    std::fs::create_dir_all(&work).unwrap();
    let mut writers =
        ["mic", "remote"].map(|n| TrackWriter::create(&work.join(format!("{n}.wav"))).unwrap());
    let mut resamplers = [Resampler::new(48_000), Resampler::new(48_000)];
    let mut run = live.then(|| LiveRun::new(&work));
    let (mut capture_cpu, mut live_cpu, mut live_wall) = (0.0, 0.0, Duration::ZERO);
    let chunk = RATE as usize / 100;
    let every = (LIVE_EVERY.as_secs_f64() * f64::from(RATE)) as usize;
    let (mut next_live, mut up, mut out) = (every, Vec::new(), Vec::new());
    let mut readers = sources.map(|p| hound::WavReader::open(p).unwrap().into_samples::<i16>());
    let mut pieces = [Vec::with_capacity(chunk), Vec::with_capacity(chunk)];
    mem("before capture");
    for at in (0..len).step_by(chunk) {
        for (piece, reader) in pieces.iter_mut().zip(&mut readers) {
            piece.clear();
            piece.extend(
                reader
                    .by_ref()
                    .take(chunk)
                    .map(|s| f32::from(s.unwrap()) / 32768.0),
            );
        }
        let c0 = cpu_s();
        for (i, piece) in pieces.iter().enumerate() {
            // What the device hands: 48 kHz, each sample three times.
            up.clear();
            up.extend(piece.iter().flat_map(|&s| [s; 3]));
            out.clear();
            resamplers[i].process(&up, &mut out);
            writers[i].write(&out).unwrap();
        }
        capture_cpu += cpu_s() - c0;
        if let Some(run) = run.as_mut() {
            if at + chunk >= next_live {
                next_live += every;
                let (c0, t0) = (cpu_s(), Instant::now());
                run.step(&mut tx).unwrap();
                live_cpu += cpu_s() - c0;
                live_wall += t0.elapsed();
            }
        }
    }
    mem(if live {
        "after capture and live"
    } else {
        "after capture"
    });
    let mut tracks = Vec::new();
    for ((name, mut w), mut r) in ["mic", "remote"].into_iter().zip(writers).zip(resamplers) {
        out.clear();
        r.flush(&mut out);
        w.write(&out).unwrap();
        tracks.push(TrackStats {
            name: name.into(),
            samples: w.samples(),
            ..Default::default()
        });
        w.finish().unwrap();
    }
    capture::write_meta(
        &work,
        &SessionMeta {
            start: testkit::START_MS,
            end: Some(testkit::START_MS + (secs * 1000.0) as i64),
            reason: Some("call_ended".into()),
            tracks,
            audio: Audio::Present,
        },
    )
    .unwrap();

    finish::begin_attempt(&work).unwrap();
    let meeting = home.path().join("meeting");
    let (c0, t0) = (cpu_s(), Instant::now());
    let segments = finish::transcribe_part(
        &work,
        &meeting,
        &mut tx,
        &NamingInput {
            me: "Taylor Morgan".into(),
            ..Default::default()
        },
        &mut Pass {
            keep_audio: false,
            aec: true,
            yield_to: &mut |_, _| {},
            hold: &|| {},
        },
    );
    let (final_wall, final_cpu) = (t0.elapsed().as_secs_f64(), cpu_s() - c0);
    let peak = testkit::peak_rss_mb();
    mem("after the final pass");
    match &segments {
        Ok(s) => println!("final pass: {} segments", s.len()),
        Err(e) => println!("final pass FAILED: {}: {}", e.code, e.message),
    }
    // Asked after the measuring: whether the engine loads, and where.
    match tx.engine() {
        Ok(e) => println!(
            "engine: {engine} loaded, on the {}",
            if e.gpu() { "GPU" } else { "CPU" }
        ),
        Err(e) => println!("engine: {engine} DIDN'T LOAD: {}", e.message),
    }

    println!("| Situation | Budget | Measured | |\n|---|---|---|---|");
    let capture_pct = 100.0 * capture_cpu / secs;
    row(
        "Recording, transcript after (capture work only)",
        "Connect ≤ 2% CPU",
        (Ok(capture_pct), 2.0, true),
        |pct| {
            format!(
                "{pct:.2}% of a core resampling and writing both tracks (not the audio callbacks, \
                 the tap, the window reader or the watcher)"
            )
        },
    );
    if live {
        row(
            "Live transcription",
            "≤ 15% of one core on average",
            (Ok(100.0 * live_cpu / secs), 15.0, false),
            |pct| {
                format!(
                    "{pct:.1}% of a core ({live_cpu:.1} s CPU, {:.1} s wall over {secs:.0} s of call)",
                    live_wall.as_secs_f64()
                )
            },
        );
    }
    let (budget, limit) = if cfg!(windows) {
        ("≤ 15 min (Windows)", 900.0)
    } else {
        ("≤ 5 min (Apple Silicon)", 300.0)
    };
    let scaled = if (secs - 3600.0).abs() < 1.0 {
        String::new()
    } else {
        format!(", scaled from {:.0} min", secs / 60.0)
    };
    row(
        "Final pass, 1 h call",
        budget,
        (
            segments
                .as_ref()
                .map(|_| final_wall * 3600.0 / secs)
                .map_err(|e| format!("the final pass failed: {}", e.code)),
            limit,
            false,
        ),
        |hour| {
            format!(
                "{:.1} min ({final_wall:.1} s wall, {final_cpu:.1} s CPU for {secs:.0} s of call{scaled})",
                hour / 60.0
            )
        },
    );
    row(
        "Memory",
        "≤ 1.2 GB peak while transcribing",
        (
            peak.map(|mb| mb as f64)
                .ok_or_else(|| "not read on this platform".to_string()),
            1200.0,
            false,
        ),
        |mb| format!("{mb:.0} MB peak (the whole test process)"),
    );
}

/// Detection only (the feature on, no call): the watcher's look at Teams' audio, once a second.
#[test]
#[ignore = "measures this computer; run by hand"]
fn rec_perf_idle_detection() {
    let secs = 15;
    let (c0, t0) = (cpu_s(), Instant::now());
    for _ in 0..secs {
        #[cfg(target_os = "macos")]
        let _ = super::detect::macos::teams_mic();
        #[cfg(windows)]
        let _ = super::detect::windows::teams_mic();
        std::thread::sleep(Duration::from_secs(1));
    }
    let pct = 100.0 * (cpu_s() - c0) / t0.elapsed().as_secs_f64();
    println!("\nrec_perf: idle, detection only, {secs} s");
    println!("| Situation | Budget | Measured | |\n|---|---|---|---|");
    row(
        "Idle, feature on (detection only)",
        "≤ 0.5% CPU",
        (Ok(pct), 0.5, false),
        |pct| format!("{pct:.3}% of a core (Teams' audio looked at once a second)"),
    );
    by_eye(
        "Recording with the window reader",
        "Teams CPU ≤ +3%",
        "by eye, with Teams in a call",
    );
    by_eye("Popup for an ad-hoc call", "≤ 2.5 s", "by eye");
}

#[test]
#[ignore = "measures this computer; run by hand"]
fn rec_perf_without_live() {
    scenario(false);
}

#[test]
#[ignore = "measures this computer; run by hand"]
fn rec_perf_with_live() {
    scenario(true);
}
