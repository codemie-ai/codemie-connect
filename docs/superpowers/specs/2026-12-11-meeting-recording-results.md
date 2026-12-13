# Meeting recording: results

Spec: `2026-12-11-meeting-recording-design.md` (§13 budgets). Plan: `docs/superpowers/plans/2026-12-11-meeting-recording.md`, Task 10. Branch `feat/meeting-recording`.

## Budgets (Mac, measured)

**Machine.** Apple M4 Pro (10 performance and 4 efficiency cores), 48 GB, macOS 27.2.1. Release build.

**How it was measured.** The `#[ignore]` tests in `src-tauri/src/recording/perf_tests.rs`, run with:

```sh
cd src-tauri
cargo test --release --lib rec_perf -- --ignored --nocapture --test-threads=1
```

They need the sandbox off. With the real engine, set `CODEMIE_SPEECH_LIB_DIR=<repo>/assets/macos/speech` and `SPEECH_TEST_MODELS=<folder with both GGUFs>`.

- The two-track call is the 145 s mixed fixture (`mic.wav`, `remote.wav`) looped: 10 minutes by default, 60 minutes (`REC_PERF_MINUTES=60`) for the final-pass and memory rows below.
- It goes through the paths that need no device:
  - the capture threads' work: 10 ms chunks at 48 kHz, resampled to 16 kHz and written as the WAV tracks;
  - the live pass every 2 s of call as the tracks grow (live on);
  - then the whole final pass: echo cancelling, utterances, decode, diarizer, naming, writing.
- Connect's CPU is the process's user and system time from `getrusage` around each step. That covers the whole process, so the speech library's threads are included.
- Peak memory is the process's maximum RSS. The test writes the call to WAVs once and feeds it from disk a chunk at a time, so it holds no copy of the call and the peak is Connect's (round 1's runs held one, about 460 MB at 60 min). `[mem]` lines print the memory at each model load and after each phase.
- A number the test doesn't read prints `-`, never a verdict.
- "% of a core" is Activity Monitor's scale: 100% is one core busy.

Runs:
- With the real engine, Parakeet and Sortformer q8_0 on Metal (`backend=MTL0`).
- With headphones (`mic.wav`) and with speakers (`REC_PERF_MIC=mic_speakers.wav`, so echo cancelling runs).
- Live off and live on, at 10 minutes (headphones and speakers) and once at 60 minutes (headphones). After round 2's memory fixes: 60 minutes live off and live on, and 180 minutes live on (headphones).
- The fake engine once more, for Connect's own work without the models.

| §13 row | Budget | Measured | |
|---|---|---|---|
| Idle, feature on (detection only) | ≤ 0.5% CPU | 0.196% of a core. The real CoreAudio look at Teams' audio, once a second for 15 s; Teams not in a call | within |
| Recording, transcript after | Connect ≤ 2% CPU | 0.18% of a core for Connect's capture work: resampling and writing both tracks (every run). Not in it: CoreAudio's callbacks, the process tap, Connect's side of the window reader (held to `teams_ui::BUDGET_SHARE`, 2% of wall time), the watcher. By eye below | partial (capture work) |
| Recording with the window reader | Teams CPU ≤ +3% | by eye (below) | – |
| Live transcription, Apple Silicon | ≤ 15% of one core on average | 0.4% of a core with headphones, 0.6% with speakers: 2.4–3.4 s of CPU and 6.9–10.9 s of decoding over a 600 s call. The decoding runs on the GPU, so its GPU time isn't in this number | within |
| Final pass, 1 h call | ≤ 5 min | A 60 min call, headphones: 2.7 min live off (161.0 s, model load and Metal warm-up inside the timing), 2.0 min live on (119.8 s; the pass decodes only what live didn't cover). A 180 min call, live on: 5.6 min (335.2 s), 1.9 min per call-hour. Round 1 measured 2.5 and 1.8 min at 60 min. Scaled from 10 min: live off 4.8 min with headphones, 3.3 min with speakers; live on 1.8 and 2.9 min | within |
| Memory | ≤ 1.2 GB peak while transcribing | A 60 min call, headphones: 299 MB live on, 255 MB live off. A 180 min call, live on: 277 MB. Peak RSS of the whole test process, which feeds the call from disk and holds no copy of it. Before round 2's fixes the same test measured 885 MB live on and 478 MB live off at 60 min; round 1's 1396 and 1036 MB also held the test's own copy of the call. Models unloading 2 min after use is by design (`UNLOAD_AFTER_S`), not measured here | within |
| Popup for an ad-hoc call | ≤ 2.5 s | by eye (below) | – |

The fake engine (no models, the headphones fixture), for Connect's own work:

| Row | Measured |
|---|---|
| Capture work | 0.18% of a core |
| Live pass | 0.1% of a core |
| Final pass | 0.6–0.7 s for 10 min, about 4 s per call-hour. Echo cancelling finds no echo with headphones and is skipped; with speakers it adds about 51 s per call-hour (Task 10a) |
| Peak memory | 43–52 MB (round 2; round 1's 203–239 MB held the test's copy of the call and the whole-track reads) |

**Run to run.**
- Scaled from 10 min, the live-off final pass varied from 3.3 min (speakers) to 4.8 min (headphones) per call-hour. The 4.8 min run loaded the models cold inside its timing.
- Measured on a real 60 min call it took 2.5–2.8 min over three runs, so the 10 min runs overstate it: the model load and warm-up are a bigger share of a short call.
- In round 1 peak memory grew with the call, which the 10 min runs hid: the whole-track VAD and diarizer reads, and the test's own copy of the call. The final pass now reads both tracks a block at a time and keeps the engine the live pass loaded instead of loading it a second time. Live on, the peak was 299 MB at 60 min and 277 MB at 180 min: it no longer grows with the call.

What these numbers don't include:
- CoreAudio's own callbacks and the process tap: the capture row is Connect's work on the audio once it has it.
- Connect's side of the window reader, and the watcher during a recording.
- Teams' load, and the window reader's cost on Teams.
- The popup's delay.
- GPU time: on Metal the decoding runs on the GPU, so the live and final-pass CPU numbers leave it out.

Those are by-eye checks below.

**Numbers from Task 10a** (same machine), for comparison:

| What | Measured |
|---|---|
| Echo cancelling, a generated 3 h call, release | 152 s (51 s per call-hour), peak RSS 34 MB. The old whole-track code held about 690 MB per hour |
| Real-model final pass, the 145 s fixture, debug build, models loaded inside the timing | 10.0–12.7 s (RTF 0.069–0.088), peak RSS 338–363 MB, 26 segments (11 me), voices {1, 2} |
| The macOS .app with the speech runtime (Task 10b) | 28 MB |

## Budgets (Windows, to measure)

On the Windows laptop, with the installer CI builds:
- `cargo test --release --lib rec_perf -- --ignored --nocapture --test-threads=1`, with the fake engine first. CPU (`GetProcessTimes`) and peak memory (the peak working set) are read on Windows too; a number that isn't read prints `-`, never a verdict.
- For the real engine, stage with `scripts\stage-speech.ps1` and set `CODEMIE_SPEECH_LIB_DIR=<repo>\assets\windows\speech` and `SPEECH_TEST_MODELS`. A release build reads the DLLs only beside its exe, so the test copies that folder, `cpu\` included, to `src-tauri\target\release\deps\speech\` next to the test binary. From there it loads the Vulkan build, or `speech\cpu\` without a Vulkan loader.
- Each §13 row as above. The final pass budget there is ≤ 15 min per call-hour.
- Which build loads: Vulkan in `speech\`, or the CPU build in `speech\cpu\` without a Vulkan loader. Check the log line, and Try it's `gpu`.
- Peak RSS on CPU. The spike expected about 0.9 GB, sequential.
- The spike's triggers still apply. Speech plus diarization over 15 min per call-hour moves diarization to Vulkan or the fallback, and a peak over 1.2 GB is a blocker.
- The installer size against `build-installer.ps1`'s 40 MB limit. The speech DLLs add about 9 MB compressed for both folders (xz -9 estimate; 8.1 MB Vulkan plus 3.7 MB CPU compressed apart).

## By-eye checks (to do with the owner)

In a debug build with a throwaway data folder (`CODEMIE_WORKSPACE_TEST_DIR`), macOS first, then Windows:

- [ ] Install Meeting Recorder from a local folder marketplace (Settings → Plugins → Add marketplace, the plugins checkout's full path).
- [ ] Setup: permissions, model download, Try it (and that it stores `liveCapable` and `liveMic`).
- [ ] A real 1:1 call, a 5-person meeting, an ad-hoc call, Join & record.
- [ ] Headphones vs speakers (echo cancelling on the mic track).
- [ ] An AirPods switch during a recording.
- [ ] Mute, in Teams and in Connect.
- [ ] A screen share during recording works first try.
- [ ] Sleep during a recording.
- [ ] Quit while recording: the part is closed, and transcribed at the next start.
- [ ] Best of both on a meeting that also has a Teams transcript.
- [ ] A real recorded meeting's Transcript tab: the Teams, Recording and Best of both sources.
- [ ] Tasks are not duplicated between the sources.
- [ ] The Teams window reader:
  - its real ids (title, people, mute, speaking ring) on today's Teams;
  - its CPU cost on Teams, within +3%. Restart Teams between the reader-on and reader-off runs.
- [ ] `cpal`'s `set_physical_format` and Teams' mic format: compare Audio MIDI Setup before and after a recording.
- [ ] The popup for an ad-hoc call appears within 2.5 s of Teams taking the mic.
- [ ] Connect's total CPU in Activity Monitor during a real recording with the window reader on: within 2% (the recording row above measures only the capture work).
- [ ] No audio glitches in Teams, either way, during a recording.
- [ ] Live transcription pauses while sharing the screen, and goes on after.
- [ ] Launch on macOS 14.1 or older: Connect starts, and recording says it needs 14.2. CoreAudio is weak-linked; the import table is checked by `scripts/check-speech-bundle.sh`.
- [ ] Screenshots of both themes go into this doc.

## Known limits

- **A computer probed before `liveMic` existed** is re-probed after its next final pass, in Adaptive and During. Until then its CPU-only mic waits for the final pass.
- **The notarization secure timestamp** on the bundled speech libraries is to be confirmed on the first Developer ID release. Tauri signs them with the app's identity, and the release's `check-speech-bundle.sh --signed` checks the Team ID. If notarytool's log names a library without a timestamp, the notarize step fails loudly.
- **The real installer sizes** are to be confirmed on the first CI build: the macOS DMG under `build-installer.sh`'s 20 MB, and the Windows installer under `build-installer.ps1`'s 40 MB.
- **Tray refusals are only logged.** Record or Join & record from the tray during the start's recovery (at most a few seconds after launch) writes a log line and does nothing visible.
- **Windows loads the CPU build when `vulkan-1.dll` doesn't load.** A computer whose Vulkan loader loads but whose GPU fails is handled at run time: the engine and diarizer are created again on the CPU.
- **A `vulkan-1.dll` that loads but is too old for `ggml-vulkan.dll`** makes the Vulkan build fail to load, and there's no fallback to the CPU build: transcription is off, and the log says the speech library didn't load.
- **Every measured Mac row is within budget.** The recording row is partial (capture work only), and the window reader and the popup are by eye. Windows is still to measure.
