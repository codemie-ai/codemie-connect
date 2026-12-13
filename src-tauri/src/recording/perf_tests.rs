//! Spec §13's budgets measured on this computer, run by hand outside the sandbox:
//! `cargo test --release --lib rec_perf -- --ignored --nocapture --test-threads=1`
//! (one test alone, e.g. `--exact recording::perf_tests::rec_perf_live_on`, keeps its peak memory
//! its own).
//!
//! A two-track call of `REC_PERF_MINUTES` (default 10) goes through the paths that need no device:
//! the capture threads' work (10 ms chunks at 48 kHz, resampled and written as the tracks), the
//! live pass every `LIVE_EVERY` of call as the tracks grow (live on), then the final pass. Connect's
//! own CPU is read with getrusage around each step (the whole process: the speech library's
//! threads included), its peak memory at the end. With `CODEMIE_SPEECH_LIB_DIR` and
//! `SPEECH_TEST_MODELS` set the real engine decodes; otherwise the scripted fake engine does, which
//! measures Connect's own work without the models'. The call is `SPEECH_TEST_FIXTURE`'s `mic.wav`
//! (or `REC_PERF_MIC`, e.g. `mic_speakers.wav` for a call without headphones, which echo
//! cancelling works on) and `remote.wav` looped when it is set, else generated talk.
use super::capture::{self, dsp::Resampler, Audio, SessionMeta, TrackStats, TrackWriter, RATE};
use super::finish::{self, testkit, Pass};
use super::live::LiveRun;
use super::speech::Transcriber;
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
    #[cfg(not(unix))]
    f64::NAN
}

fn row(situation: &str, budget: &str, measured: String, within: Option<bool>) {
    let verdict = match within {
        Some(true) => "within",
        Some(false) => "OVER",
        None => "-",
    };
    println!("| {situation} | {budget} | {measured} | {verdict} |");
}

fn env_path(k: &str) -> Option<PathBuf> {
    std::env::var_os(k).map(PathBuf::from)
}

/// A release build reads the library only beside the app (`<exe>/../Frameworks` on macOS): the
/// test binary gets a link there to `CODEMIE_SPEECH_LIB_DIR`.
fn link_library(lib: &Path) {
    #[cfg(target_os = "macos")]
    if !cfg!(debug_assertions) {
        let exe = std::env::current_exe().unwrap();
        let frameworks = exe.parent().unwrap().join("../Frameworks");
        if !frameworks.exists() {
            std::os::unix::fs::symlink(lib, &frameworks).unwrap();
        }
    }
    let _ = lib;
}

/// The engine: real with the library and the models, else the scripted fake.
fn transcriber() -> (Transcriber, &'static str) {
    match (
        env_path("CODEMIE_SPEECH_LIB_DIR"),
        env_path("SPEECH_TEST_MODELS"),
    ) {
        (Some(lib), Some(models)) => {
            link_library(&lib);
            (Transcriber::nemo(&models), "real engine (NeMo-Speech.cpp)")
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

/// The call's two tracks, `minutes` long: the fixture looped, or generated talk (the remote
/// talks 4 s in 5.5, the mic 2 s in 5.5 while it is quiet).
fn call(minutes: f64) -> (Vec<f32>, Vec<f32>, &'static str) {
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
    let looped = |t: Vec<f32>| t.iter().cycle().take(len).copied().collect::<Vec<f32>>();
    (looped(mic), looped(remote), what)
}

/// One call through capture, live (when `live`) and the final pass, printing §13's rows.
fn scenario(live: bool) {
    let minutes: f64 = std::env::var("REC_PERF_MINUTES")
        .ok()
        .and_then(|m| m.parse().ok())
        .unwrap_or(10.0);
    let (mut tx, engine) = transcriber();
    let (mic, remote, source) = call(minutes);
    let secs = mic.len() as f64 / f64::from(RATE);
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
    for at in (0..mic.len()).step_by(chunk) {
        let c0 = cpu_s();
        for (i, track) in [&mic, &remote].into_iter().enumerate() {
            let piece = &track[at..(at + chunk).min(track.len())];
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
        },
    );
    let (final_wall, final_cpu) = (t0.elapsed().as_secs_f64(), cpu_s() - c0);
    match &segments {
        Ok(s) => println!("final pass: {} segments", s.len()),
        Err(e) => println!("final pass: {}: {}", e.code, e.message),
    }
    let per_hour = 3600.0 / secs;

    println!("| Situation | Budget | Measured | |\n|---|---|---|---|");
    let capture_pct = 100.0 * capture_cpu / secs;
    row(
        "Recording, transcript after (capture work)",
        "Connect ≤ 2% CPU",
        format!("{capture_pct:.2}% of a core (resampling and writing both tracks)"),
        Some(capture_pct <= 2.0),
    );
    if live {
        let live_pct = 100.0 * live_cpu / secs;
        row(
            "Live transcription",
            "≤ 15% of one core on average",
            format!(
                "{live_pct:.1}% of a core ({live_cpu:.1} s CPU, {:.1} s wall over {secs:.0} s of call)",
                live_wall.as_secs_f64()
            ),
            Some(live_pct <= 15.0),
        );
    }
    let hour = final_wall * per_hour;
    row(
        "Final pass, 1 h call",
        "≤ 5 min (Apple Silicon)",
        format!(
            "{:.1} min ({final_wall:.1} s wall, {final_cpu:.1} s CPU for {secs:.0} s, scaled to 1 h)",
            hour / 60.0
        ),
        Some(hour <= 300.0),
    );
    let peak = testkit::peak_rss_mb();
    row(
        "Memory",
        "≤ 1.2 GB peak while transcribing",
        format!("{peak:?} MB peak (the whole test process)"),
        peak.map(|mb| mb <= 1200),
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
        std::thread::sleep(Duration::from_secs(1));
    }
    let pct = 100.0 * (cpu_s() - c0) / t0.elapsed().as_secs_f64();
    println!("\nrec_perf: idle, detection only, {secs} s");
    println!("| Situation | Budget | Measured | |\n|---|---|---|---|");
    row(
        "Idle, feature on (detection only)",
        "≤ 0.5% CPU",
        format!("{pct:.3}% of a core (Teams' audio looked at once a second)"),
        Some(pct <= 0.5),
    );
    row(
        "Recording with the window reader",
        "Teams CPU ≤ +3%",
        "by eye, with Teams in a call".into(),
        None,
    );
    row("Popup for an ad-hoc call", "≤ 2.5 s", "by eye".into(), None);
}

#[test]
#[ignore = "measures this computer; run by hand"]
fn rec_perf_live_off() {
    scenario(false);
}

#[test]
#[ignore = "measures this computer; run by hand"]
fn rec_perf_live_on() {
    scenario(true);
}
