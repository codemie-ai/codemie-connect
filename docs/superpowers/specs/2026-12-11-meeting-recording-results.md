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
- [ ] The mic's device keeps its physical format (Audio MIDI Setup, before, during and after a recording) on the built-in mic, a USB headset and AirPods. Per device, as the default input: `cargo test --lib mic_open_keeps_the_device_format -- --ignored --nocapture` (outside the sandbox; the built-in mic passed on 2026-12-13, 48 kHz float mono before, during and after).
- [ ] The popup for an ad-hoc call appears within 2.5 s of Teams taking the mic.
- [ ] Connect's total CPU in Activity Monitor during a real recording with the window reader on: within 2% (the recording row above measures only the capture work).
- [ ] No audio glitches in Teams, either way, during a recording.
- [ ] Live transcription pauses while sharing the screen, and goes on after.
- [ ] Launch on macOS 14.1 or older: Connect starts, and recording says it needs 14.2. CoreAudio is weak-linked; the import table is checked by `scripts/check-speech-bundle.sh`.
- [ ] Screenshots of both themes go into this doc.
- [ ] The window at its minimum size, 1000×700, in both themes: the recording controls in the top bar, the Meetings page and Settings › Recording.
- [ ] The final pass on the slowest supported Apple Silicon (an M1 or M2 with 8 GB): time per call-hour and peak memory against §13.
- [ ] A final pass waits while any Teams call is on (recorded or not), inside the diarizer too, and goes on when the call ends; a part recorded meanwhile shows its live transcript as paused.
- [ ] Windows: Vulkan on an integrated GPU during a live call (choose During: Adaptive stays after the call on Windows). Teams' audio and video stay smooth.
- [ ] Windows: a user name with Cyrillic letters (the data folder, so the model paths, aren't ASCII): the models load.
- [ ] The GPU marker: with Connect quit, create an empty `<data>/models/gpu.attempt`; at the next start speech runs on the CPU, the log says so once, and the file stays. Delete it and the GPU is used again. Also kill Connect while a model loads on the GPU (the first seconds of a recorded call's live transcript): the file is left, as a crash would.
- [ ] A recording-only meeting reaches Knowledge: `transcribed` names its folder, and Knowledge reads it.
- [ ] Record now (spec addendum 2026-12-13), from the top bar's Record menu, Record a call in the Meetings list's header (only its dot in a narrow list) and the tray:
  - in a Zoom call: the meeting is "Zoom call · HH:MM" (or the calendar meeting on now), and both your mic and the others are in the transcript;
  - in a Google Meet in a browser: the meeting is "Call · HH:MM", and the others are heard;
  - with nothing else on: it records at once, and keeps recording until Stop.
- [ ] A meeting in the room (2026-12-15): Record now with no app on the mic records your Mac mic from the first second, and goes on until Stop even after another app takes the mic and lets it go.
- [ ] The any-call recording started during a call stops by itself about 60 s after you leave the call (the app lets go of the mic), and the part ends with `call_ended`. A Teams call starting and ending meanwhile doesn't stop it.
- [ ] The Record button's hint: it shows once after setup, under the Record button, and never again after Got it or after the Record menu has been opened (also after a restart). It doesn't show while a call records or Connect waits for the next Teams call, nor under the Set up recording sheet or a dialog.

**Checked on 2026-12-13** in a test copy of the app (its own bundle id and empty data, no Microsoft 365 account; before the fix wave a31481b..f99f1a1):
- Install, setup, both permission prompts (named for the test copy) and the model download.
- The labelled Record button, its hint (gone once the menu was opened) and its menu.
- Record now from the menu and from Record a call in the Meetings list's header. With nothing else on, it records at once and keeps recording until Stop.
- System sound is recorded; your mic stays silent while no app holds it.
- Stop, the pass, a right `transcript.md`, and the audio deleted after transcription.
- Zoom holding the mic (its Settings › Audio mic test, no meeting) gave "Zoom call · HH:MM". Once Zoom let go, the recording stopped by itself, and its end was set to the moment of release.
- Both themes.

**Checked in the browser on 2026-12-15** (the browser run's test bridge, both themes, not the real app): Settings › Recording (a model download, a setting saved, Check again, Allow), Set up again through every step to done, a recorded Teams meeting's Best of both, Teams and Recording sources with Who's this?, a ready recorded transcript with Meeting Recorder off (readable, no controls), and Delete recordings… on a calendar meeting (the part goes) and on a call (the call goes).

Still open:
- real Zoom and Google Meet calls with other people;
- the tray;
- a Teams call during an any-call recording;
- the copy fixes, which have only been checked in the browser run.

## Known limits

- **A computer probed before `liveMic` existed** is re-probed after its next final pass, in Adaptive and During. Until then its CPU-only mic waits for the final pass.
- **The notarization secure timestamp** on the bundled speech libraries is to be confirmed on the first Developer ID release. Tauri signs them with the app's identity, and the release's `check-speech-bundle.sh --signed` checks the Team ID. If notarytool's log names a library without a timestamp, the notarize step fails loudly.
- **The real installer sizes** are to be confirmed on the first CI build: the macOS DMG under `build-installer.sh`'s 20 MB, and the Windows installer under `build-installer.ps1`'s 40 MB.
- **Tray refusals are only logged.** Record or Join & record from the tray during the start's recovery (at most a few seconds after launch) writes a log line and does nothing visible.
- **Windows loads the CPU build when `vulkan-1.dll` doesn't load.** A computer whose Vulkan loader loads but whose GPU fails is handled at run time: the engine and diarizer are created again on the CPU.
- **A `vulkan-1.dll` that loads but is too old for `ggml-vulkan.dll`** makes the Vulkan build fail to load, and there's no fallback to the CPU build: transcription is off, and the log says the speech library didn't load.
- **No Language setting (R37).** Parakeet v3 detects the language itself, and no engine takes a fixed one, so Settings › Recording has no Language control. A language an earlier build stored is ignored.
- **Try it is a probe on a synthetic clip (R38).** It times the speech model on a built-in clip; it doesn't record the mic or Teams' audio or show text. The real devices are checked by eye above.
- **A mic whose current physical format cpal can't keep isn't recorded (R39).** cpal 0.18 writes a device's physical format when the first format it lists for the samples asked for isn't the current one. The mic opens in a format shown to write nothing (its default samples at the device's nominal rate, else its current physical format); a device with neither is skipped and the log says so. The built-in mic answers no physical format list to cpal, so nothing is written there.
- **The GPU marker (`gpu.attempt`) is shared by Try it and the speech thread and isn't counted.** One can take the other's marker for a crash, and an unrelated crash or force-quit while a pass is held on the GPU keeps speech on the CPU until the file is deleted.
- **With the feature off, a final pass held in echo cancelling, utterance cutting or the diarizer keeps its models loaded** (up to about 1.3 GB) until the feature turns on again or Connect quits.
- **With the feature off and a part still recording, the tray's Join & record items do nothing** until that part stops.
- **Adaptive keeps the transcript to the end of the call on Windows** until the speech threads' priority there is measured (the library's worker threads keep normal priority). During still runs it live.
- **A GPU that took Connect down stays off on that computer** until `<data>/models/gpu.attempt` is deleted: the models run on the CPU (slower; on Apple Silicon the final pass is then over budget). A GPU failure that returns an error only moves to the CPU until the models next unload for being idle.
- **A final pass waits for the whole of a Teams call**, recorded or not, inside the diarizer too: a long day of calls back to back leaves the transcripts for after the last one. A part recorded while a pass holds the models has no live transcript (it says paused) and gets its transcript after the call.
- **Plugins hear `transcribed` twice for a recorded part**: once with the part's stamp (as `recording_started` names it), and once with the meeting folder each time transcript.md is rewritten. Both resolve through `echo.read('source')`: a part's stamp reads as the meeting it was recorded into.
- **Minor findings of the final review still open** (fixed later, or ruled on):
  - a queued part with no `meta.json` is dropped without a `Transcribed`, so it shows "transcribing" until the next start (B-M10);
  - a live pass that failed is tried again every tick for the rest of the call (B-M3);
  - the models aren't unloaded after 2 min unused while live is paused or a pass waits (B-M2);
  - Try it can run beside a final pass or an unrecorded call (a second model in memory, and a probe that counts the pass's CPU), and it lowers a pooled worker thread's priority (B-M4, B-M5);
  - a downloaded model isn't synced to disk before its rename, nor checked again after a power loss (B-M6);
  - the person's own tile can win a remote voice's name or a live "who" (B-M7);
  - with the feature off, the tray still reads the calendar every 30 s and the watcher wakes 4 times a second (A-M6);
  - the window reader leaves Teams' accessibility tree on after recording (A-M4);
  - the Teams input device is looked up through the HAL at every 4 Hz mic poll (A-M3);
  - Windows session enumeration (A-M2); a record read error taken for a missing record (A-M8);
  - the notes prompt adds the recording's schema field and board sentence for Teams-only runs (C-M1); `features()` reads the plugin registry from disk on every snapshot (C-M2); the tray's title lookup scans every record each second while recording (C-M4); a voice name may hold newlines (C-M6); the recording controls may overflow at 1000 px (C-M3);
  - setup status doesn't say whether the speech library loads (B-M13); stale `#![allow(dead_code)]`s and comments (B-M8, A-M1, B-M9); the quality gates guide overclaims the SHA-256 check (C-M8); a redundant model unload before the diarizer.
- **All system sound is recorded during an any-call recording.** Record now records everything the computer plays except Connect, so notification sounds or music during the call are in the recording too.
- **A browser call is titled "Call".** Only a call app from the addendum's table names the meeting; a browser, or several apps holding the mic, gives "Call · HH:MM".
- **An app that holds the microphone all the time** (a noise-removal tool, say) keeps an any-call recording going until you press Stop.
- **Without Microsoft 365 connected, a Record now call can't be opened in Connect** (RA17). The meeting read needs a Microsoft connection, so the live and the finished transcript show nothing, though the meeting folder's files are right. Either hide Record now when signed out, or let local calls be read without a connection.
- **An any-call recording keeps the minute after the call** (RA21). The part's end is set back to when the app let go of the mic, but both tracks run until the stop 60 s later, so room or system sound from that minute can reach the transcript's tail. A sketch of the cut: `close` sets a new `SessionMeta.cut: Option<i64>` for `ArmBy::Any` with `CallEnded`, so crash recovery sees it. Then the speech thread's `finish`, before anything else (cutting in `close` would race the live pass), truncates both WAVs through a destructive variant of `capture/wav.rs::repair_wav` and drops the `live.jsonl` lines past the cut.
- **A call transcribed after a switch to another workspace or account** keeps its recorded transcript, but gets no automatic notes, and plugins don't hear `transcribed` for it: both look the meeting up in the active workspace. Make notes for it from its page after switching back.
- **Plugins see Record now calls as Teams calls** (RA20). The plugin read API reports app and channel "teams" for every ad-hoc call, so Knowledge files them as Teams calls. This was left for compatibility.
- **A Record now part that joins a calendar meeting** still writes "teams" and "Source: Microsoft Teams" in that meeting's folder files, because a meeting doesn't store its parts' kind.
- **A Record now meeting whose recording failed or recorded nothing** explains Teams transcripts on its page (RA18).
- **On Windows, a Record now audio problem names Teams' speaker** (RA19), as the Windows text was kept.
- **A brief mic hold starts the 60 s countdown** (RA14). The any-call stop counts from any app letting go of the mic. So a dictation or a mic test held for a moment while nothing else holds the mic, before the call starts, stops a Record now recording 60 s later. A minimum hold would change the spec's simple rule.
- **Record now isn't offered while Connect waits for the next Teams call** (RA15). Only Cancel shows then, so it takes Cancel and then Record now.
- **Webex and FaceTime calls are titled "Call"** (RA16). Their app ids aren't in the addendum's table yet; Webex's is likely `Cisco-Systems.Spark`.
- **Telling calls apart reads the Teams window title** (2026-12-15, `2026-12-15-telling-calls-apart-design.md`). A Teams version that titles its call windows otherwise falls back to the old behaviour, by time. Teams' own pages ("Chat | …", "Calendar | …") count as unreadable; the list is in `matching::TEAMS_PAGES`.
- **A window switch with the mic held is seen late.** The reader re-finds the window only after the old call's mute button stops answering, and trusts a timer only once it ticks, so a call that follows another without Teams letting go of the mic is cut 1–2 minutes in. That stretch stays in the first call's recording: the part's end time is when the new call began, but its audio isn't cut.
- **Record from the meeting popup doesn't ask.** The popup offers a call that was already matched when it started.
- **Every measured Mac row is within budget.** The recording row is partial (capture work only), and the window reader and the popup are by eye. Windows is still to measure.
