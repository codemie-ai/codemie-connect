# Meeting recording — speech runtime spike (plan task 1)

Date: 2026-12-11 · Status: decision record · Design: `2026-12-11-meeting-recording-design.md` §7, §13 · Scratch (not committed): `$TMPDIR/rec-spike/`

**Decision: NeMo-Speech.cpp 0.3.1 with Parakeet TDT 0.6B v3 (q8_0 GGUF) for speech and Streaming Sortformer v2 for speaker turns. Utterance cuts come from an adaptive energy detector in Rust (no model).**

## Setup

| Item | Value |
|---|---|
| Machine | Apple M4 Pro (10 P + 4 E cores), 48 GB, macOS 27.2.1. Busy during runs: load average 15–33 from other builds and Chrome, so RTF and CPU numbers are upper bounds |
| Windows | Not measured, because no Windows machine was available. Build routes below are taken from each project's release assets |
| Timing | RTF = decode wall time / track length (whole track, silences included). CPU % = (user + sys) / wall. Peak RSS comes from `getrusage` on the process. Each run is one process per track, model load included, except sherpa, which loads once and is timed per track |
| WER | Text normalized (NFKC, lower case, ё→е, apostrophes and punctuation dropped), then word-level Levenshtein |
| DER | 10 ms frames, best one-to-one speaker mapping, no collar |

## Fixtures (TTS)

macOS `say` voices, rendered to 16 kHz mono s16 WAV. ru and uk have one system voice each, so their two remote voices are the same voice pitch-shifted ×0.84 and ×1.12 with ffmpeg (`asetrate` + `atempo`). Common Voice and LibriSpeech were skipped because downloading them needs a sign-in. **TTS speech is clean and evenly paced, so it flatters WER. Treat the numbers as a ranking, not as expected accuracy on real calls.**

| Fixture | Length | Me (mic) | Remote (2 voices) | Words me / remote |
|---|---|---|---|---|
| en | 132.8 s | Samantha | Reed (US), Shelley (US) | 133 / 226 |
| ru | 127.8 s | Milena | Milena ×0.84, Milena ×1.12 | 108 / 160 |
| uk | 142.4 s | Lesya | Lesya ×0.84, Lesya ×1.12 | 105 / 157 |
| mixed | 145.1 s | Lesya (uk) | Reed, Shelley (en) | 105 / 226 |
| en speakers | 132.8 s | en mic + remote at −12 dB, 120 ms late | — | 133 |

The reference text is kept next to the WAVs (`fixtures/<fx>/ref_*.txt`, `turns.json`).

## Results

Three candidates were measured: (a) sherpa-onnx 2.0.4 with Parakeet v3 int8 ONNX; (b) whisper.cpp at master 1cffd26 (lib 1.9.6) with large-v3-turbo q5_0; (c) NeMo-Speech.cpp 0.3.1 with Parakeet v3 q8_0. The brief named NeMo-Speech.cpp 0.2.0, but 0.3.1 is the current release and has prebuilt binaries.

Except where a row says otherwise, every candidate decoded the **same Silero VAD utterances**: 0.8 s silence, 25 s max, one decode per utterance. This matches the live pass in spec §7. (c) got the cut WAVs through `nemo-speech transcribe <dir>`.

### WER (mic + remote pooled; "speakers" = the en mic with echo)

| Candidate | en | ru | uk | mixed | **all 1220 words** | en speakers (mic) |
|---|---|---|---|---|---|---|
| (a) sherpa-onnx, Parakeet int8 | 3.6% | 3.7% | 6.5% | 6.6% | **5.1%** | 39.9% (52 inserted echo words) |
| (c) NeMo-Speech.cpp, Parakeet q8_0 | 1.9% | 1.9% | 6.1% | 2.7% | **3.0%** | 38.4% (50 inserted) |
| (b) whisper.cpp turbo q5_0 + its own VAD | 4.2% | 22.4% | 13.7% | 3.6% | **10.1%** | 146.6% (195 inserted) |
| (b) whisper.cpp, whole file, no VAD | 17.5% | 16.0% | 12.6% | 9.7% | 14.0% | 143.6% |
| (c) NeMo, whole file in one decode | 30.6% | 1.1% | 7.3% | 19.6% | 16.1% | 171.4% |

- Whisper's errors are mostly deleted sentences: 37 of 108 words on the ru mic, 25 of 157 on the uk remote. Its 30 s windowing skips utterances. It also transcribes −12 dB echo in full.
- NeMo decoding a whole 2–3 min file in one pass (full attention) deletes whole sentences in en (63 of 133 words on the en mic). **Cutting into utterances is required.**
- Echo on the mic adds about 50 words for both Parakeet runtimes. That confirms the design: AEC3 and the echo guard are both needed.

### Speed, CPU and memory (M4 Pro, CPU only unless the row says Metal)

| Candidate | RTF @2 threads | RTF @4 threads | CPU % @4 | Peak RSS | Download |
|---|---|---|---|---|---|
| (a) sherpa-onnx Parakeet int8 | 0.014–0.023 | 0.010–0.017 | 350–390 | **1.70 GB after load**, 2.0–2.4 GB while decoding | model 670 MB (tar.bz2 487 MB) + runtime 22 MB static lib |
| (c) NeMo Parakeet q8_0 | 0.015–0.022 | 0.012–0.017 | 250–275 | **0.78–0.88 GB** | model 714 MB + runtime 6.9 MB (mac CPU) / 8.7 MB (win x64 CPU) |
| (c) NeMo Parakeet, Metal | — | 0.008 (warm), 0.17 on the first run (shader compile) | 2–28 | 0.26 GB | + 7.3 MB runtime |
| (b) whisper turbo q5_0 + VAD | 0.11–0.26 | 0.07–0.14 | 300–350 | 1.24 GB | model 574 MB, built from source |
| (b) whisper turbo, Metal + VAD | — | 0.03 | 60–75 | 0.9 GB | — |

Ranges cover the 9 tracks. One sherpa @2 outlier (mixed remote, 0.057 at 98% CPU) was caused by machine load and is left out of the range. NeMo rows include model load, about 1 s per run.

### Speaker turns (remote track, 2 real speakers)

| Diarizer | Speakers found | DER en / mixed / ru / uk | Confusion | RTF (CPU @4) | Peak RSS | Download |
|---|---|---|---|---|---|---|
| Sortformer 4spk v2 q8_0 (NeMo) | 2 of 2, all 4 fixtures | 8.7% / 9.0% / 4.3% / 3.8% | 0 | 0.07–0.10 (Metal 0.028) | 255 MB (Metal 189 MB) | 147 MB |
| pyannote-seg-3.0 + ERes2Net (sherpa) | 2 of 2, all 4 fixtures | 8.1% / 8.2% / 3.5% / 2.9% | 0 | 0.05–0.09 | 370 MB | 6 + 40 MB |

Both find the speakers correctly. Their DER is boundary miss and false alarm only (no collar), and the two are equal on these fixtures. Sortformer v2 tracks **at most 4 speakers**. Its V3 successor, Nemotron-3-Diarization (8 speakers, 102 MB, OpenMDW-1.1 license), was not measured.

### Utterance cutter (NeMo Parakeet, WER on the same tracks)

| Cutter | en mic | en remote | ru mic | uk mic | uk remote | mixed remote |
|---|---|---|---|---|---|---|
| Silero VAD (sherpa build) | 0.8% | 2.6% | 2.8% | 2.9% | 8.3% | 2.2% |
| Adaptive energy (30 ms frames, floor+12 dB, 0.8 s hangover, 0.2 s pad) | 0.8% | 1.3% | 2.8% | 3.8% | 5.1% | 1.3% |
| Same, white noise added at −50 dBFS | 0.8% | 2.2% | 4.6% | 3.8% | 4.5% | 3.5% |

Parakeet decodes whole utterances, so the cutter only has to find pauses of 0.8 s or more. A detector with no model does that as well as Silero here. Stationary noise is the only noise tested, so real rooms are a check for task 7.

## Choice

Rule from the brief: the best WER at RTF ≤ 0.15 on Apple Silicon **and RTF ≤ 0.5 on a Windows laptop CPU**; ties go to the simpler Windows build. **The Windows half is unverified: no Windows machine was available.** The pick below rests on the Apple Silicon half only.

**Version note: the brief named NeMo-Speech.cpp 0.2.0. Everything here was measured on 0.3.1, the current release.**

| | (a) sherpa-onnx | (b) whisper.cpp | (c) NeMo-Speech.cpp |
|---|---|---|---|
| RTF ≤ 0.15 @2 threads | yes (≤ 0.023) | **no** on 6 of 9 tracks (0.11–0.26) | yes (≤ 0.022) |
| WER, all words | 5.1% | 10.1% | **3.0%** |
| §13 memory ≤ 1.2 GB | **no** (1.7 GB resident) | no (1.24 GB peak) | yes (0.88 GB) |
| RTF ≤ 0.5 on the Windows CPU | unverified | unverified | unverified |
| Rust route | official crate `sherpa-onnx` | `whisper-rs` crate (builds whisper.cpp from source) | none: our own FFI to a stable C ABI (checked, see below) |

**Picked: (c) NeMo-Speech.cpp.** Its WER is better in all four languages. It's not a tie: 37 against 62 errors, on the same audio and the same utterance cuts. Both Parakeet runtimes have the same speed. Only (c) fits the 1.2 GB memory budget. The tie rule therefore doesn't apply. (c)'s Windows story (prebuilt DLLs, no crate) is an **assumption read from release assets, not a finding**. It is accepted as a cost, with fallback triggers in the Windows section below. Spec §7 then makes the diarizer **Sortformer**.

Whisper (b) remains the optional model for languages Parakeet lacks (spec §7). It isn't the main engine: its WER is 3× worse on ru and uk, and it misses RTF 0.15 on CPU at 2 threads.

Not measured: sherpa-onnx with the fp16 Parakeet (`csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-fp16`). It might close the WER gap. It also needs more memory than the int8 model, which already misses the budget, so whether it would change the pick is open.

## "Live-capable" (spec §7)

| Check | Value |
|---|---|
| Rule | Apple Silicon or a GPU backend; otherwise a setup test passes. In both cases, ≥ 30% idle CPU over the last 10 s |
| Setup test | Decode a bundled 30 s clip, already cut, after one warm-up decode, at the library's thread count (the FFI can't set 2 threads; see Threads). Pass if wall time ≤ 4.5 s (RTF ≤ 0.15) **and** decode CPU time ≤ 9 s (0.3 CPU-s per audio second, which is RTF 0.15 on 2 threads). The CPU-time half keeps the spec's "2 threads" intent |
| Measured here | RTF 0.015–0.022 @2 threads on CPU, about 7× under the line. Metal RTF 0.008 |
| Live cost | At the FFI's default of about 4 threads: 13.4 CPU-s for the en + uk remote tracks (275 s of track, load included). That is about 4.9% of one core per track, about 10% for both, within the §13 limit of 15%. Through the CLI at 2 threads it was about 6.6% for both tracks. Measured CPU per audio second: 0.09 CPU-s, against the 0.3 limit |
| Final pass, 1 h call (estimate) | Speech at 4 threads: 2 tracks × 3600 s × 0.015 ≈ 1.8 min. Sortformer on Metal ≈ 1.7 min (total ≈ 3.5 min); on CPU ≈ 4.2–6 min (total ≈ 6–8 min). **Apple Silicon meets the 5 min budget only with Sortformer on Metal**; see the Diarizer row for the CPU fallback |
| First Metal decode | Compiles shaders for about 20 s. Warm the engine at model load, before the call needs it |

## Memory against §13 (≤ 1.2 GB peak)

| Configuration | Engine | Diarizer | Peak |
|---|---|---|---|
| CPU, both loaded at once | 0.88–0.90 GB | 0.25 GB | **≈ 1.14 GB** (sum of separate runs), with almost no headroom |
| **CPU, sequential (the rule)** | 0.88–0.90 GB | 0.25 GB | **≈ 0.90 GB** |
| Metal, both loaded at once | 0.26 GB | 0.19 GB | ≈ 0.45 GB |

Rule for task 7: the live pass loads only the engine. The final pass decodes both tracks, **unloads the engine**, then loads the diarizer. The 1.2 GB claim rests on this sequential CPU case. With both loaded on CPU it would be ≈ 1.14 GB: still inside the limit, but with almost no headroom. Metal is far smaller. Windows memory is expected to match macOS CPU, since the weights dominate, but that is unverified.

## Engine row (task 7 builds this)

| Field | Value |
|---|---|
| Runtime | NeMo-Speech.cpp **0.3.1**, Apache-2.0 (NVIDIA). Third-party code bundled in its archives: ggml (MIT), llama.cpp (MIT), sentencepiece (Apache-2.0), openfst (Apache-2.0), sparrowhawk (Apache-2.0), miniaudio (MIT-0 / public domain). Notices are in `share/licenses/nemo-speech/` |
| Rust binding | No crate exists on crates.io. Write our own `-sys` FFI to `include/nemo_speech/asr.h` and `diar.h` (bindgen or hand-written; the C structs carry a `size` field for versioning). Link `nemo_speech_asr_c` and ship its dylibs/DLLs. Checked in the spike: a hand-written FFI of about 60 lines builds with cargo and decodes Parakeet on CPU |
| Prebuilt libs | `https://github.com/NVIDIA/NeMo-Speech.cpp/releases/download/v0.3.1/` + `nemo-speech-0.3.1-macos-aarch64-metal.tar.gz` (SHA-256 `97f776f7dfb2c17c591105b1fab5125908ce7ac235d8d34fe0193e47595df326`), `nemo-speech-0.3.1-macos-aarch64-cpu.tar.gz` (`d829fedaf29a397c7ce2ff86761c465323efdeab1c61851e2b249cf8e8f85122`), `nemo-speech-0.3.1-windows-x86_64-cpu.zip` (`18b422adc6866fcc0778c6505a5ea0bd5d4e10e4916cde6b8687b63ac25ae3c8`), `nemo-speech-0.3.1-windows-x86_64-vulkan.zip` (`3427c6c73003fbb68faa6ff1c0a71adabf22a1814688da6bde05ed8a144a91ea`). Windows hashes are taken from the release's `SHA256SUMS`; those archives were not downloaded |
| Model | `https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3/resolve/541d1f99c6b0c3cd0b11a95167540bb8edefd82b/parakeet-tdt-0.6b-v3.q8_0.gguf`, 713,975,456 bytes, SHA-256 `e3880d0aaaaf2c308ea2c35016b2b895c423eb3fda924c1b463d1c19b7f4d32e`. **CC-BY-4.0**: attribution goes in Settings and THIRD-PARTY-NOTICES |
| Utterance cutter | Adaptive energy detector in Rust: 30 ms frames; noise floor falls at once and rises 0.05 dB per frame; speech is above floor + 12 dB; cut after 0.8 s; force a cut at 25 s; pad 0.2 s; drop pieces under 0.25 s. No model |
| `Engine::decode(&mut self, pcm16k: &[f32], hint: Option<&str>) -> Result<Vec<Piece>>` | Options from `nemo_speech_asr_recognition_options_default()`, with `enable_word_time_offsets = true` and `enable_automatic_punctuation = true`. **Task 7 checks** that the latter restores Parakeet's own punctuation and casing through the FFI; this is not verified here. If `hint` is set, add one `nemo_speech_asr_speech_context { phrases, boost }` (glossary words; it boosts decoding and is not verified on TDT). Then `nemo_speech_asr_recognize_f32(rec, &opts, pcm16k.as_ptr(), pcm16k.len(), 16000, &mut res)`. Build a `Piece` for each `i < nemo_speech_asr_result_word_count(res, 0)` from `word_text`, `word_start_time`, `word_end_time` and `word_confidence`. Language comes from `nemo_speech_asr_result_language_code(res, 0, 0)`. Finish with `nemo_speech_asr_result_destroy(res)`; errors come from `nemo_speech_asr_last_error()` |
| Create | `nemo_speech_asr_create(&cfg, &mut rec)`, where `cfg.backend.gpu` is −1 for CPU and 0 for Metal on Apple Silicon or Vulkan on Windows; `cfg.model.path` is the GGUF path. The CLI output had punctuation and casing, but the bare FFI check with default options didn't (see the task 7 check above). `cfg.postproc` is only for ITN grammars, a separate PnC model, and profanity lists |
| Threads | **The C ABI has no thread control in 0.3.1.** The FFI check was run on 150.8 s of segments with no env var, with `NEMO_SPEECH_ASR_BACKEND_THREADS=1`, with `=8`, and with `OMP_NUM_THREADS=1 GGML_N_THREADS=1`. Every run gave the same result: about 380% CPU and RTF 0.022. The library's default is about 4 threads. No `NEMO_SPEECH_*` config variable appears in the libraries' strings; that environment route belongs to the `nemo-speech` executable's config tree, which is the only verified mechanism (`--asr.backend.threads`: @2 about 180% CPU, @4 about 255%). **Decision: run in-process at the default of about 4 threads for both passes.** The live average stays at about 10% of a core (see Live cost). Each utterance briefly uses up to 4 cores for 0.1–0.3 s. **Fallbacks**, if task 10 finds those bursts disturb Teams: (1) run the bundled `nemo-speech serve` on loopback as a sidecar with `--asr.backend.threads 2`, which also gives process priority and unload-by-exit; (2) ask upstream for a `threads` field in the size-versioned `nemo_speech_asr_backend_config`. Whether QoS utility (or below-normal priority on Windows) carries over to ggml's worker threads is a task 7 check |
| Warm-up | One dummy decode after load (Metal shader compile). Unload 2 min after last use (spec §7) |

## Diarizer row

| Field | Value |
|---|---|
| Runtime | The same NeMo-Speech.cpp 0.3.1 library (`diar.h`) |
| Model | `https://huggingface.co/nvidia/diar_streaming_sortformer_4spk-v2/resolve/5240a64075176943f677d30fa2171c780229f341/diar_streaming_sortformer_4spk-v2.q8_0.gguf`, 147,075,776 bytes, SHA-256 `0679cfeb1ce356d0dea9470b31274f4bfc7eb927497d82005483770666da998a`. **CC-BY-4.0**. The pinned URL was checked with a HEAD request: 302 to the HF CDN, `X-Linked-Size` 147075776, `X-Linked-ETag` equal to this SHA-256 |
| `Diarizer::turns(&mut self, remote: &[f32]) -> Result<Vec<Turn>>` | Create with `nemo_speech_diar_create(&cfg, &mut model)` (`cfg.model_path` = GGUF). Then `nemo_speech_diar_stream_open(model, &mut s)`, `nemo_speech_diar_stream_push_f32(s, remote.as_ptr(), remote.len(), 16000)`, `nemo_speech_diar_stream_finish(s)`, and `nemo_speech_diar_segments(s, null, null, 0, &mut n)` followed by a second call with a buffer of `n` (two-call pattern; sorted by start). Map each segment to `Turn { start, end, speaker }` and finish with `nemo_speech_diar_stream_close(s)`. The spike ran this through `nemo-speech diarize --format rttm`, not through the C calls. Device: Metal on Apple Silicon (RTF 0.028, against 0.07–0.10 on CPU) |
| Metal caveat | The 5 min Apple Silicon final-pass budget holds **only on Metal**. On CPU it is ≈ 6–8 min per call-hour. If Metal is unavailable, or `nemo_speech_diar_create` with `gpu = 0` fails: retry once on CPU (`gpu = -1`), write "diarized on CPU" to the part's transcribe log, and accept the slower pass. That is not an error, and the transcript is never failed for it. The engine follows the same rule |
| Limits | 4 speakers at most. More than 4 remote voices merge. Task 7 should measure Nemotron-3-Diarization (V3, 8 speakers) before release, and its license (OpenMDW-1.1, per its HF model card) needs review |
| Fallback | sherpa-onnx pyannote-seg-3.0 + 3D-Speaker ERes2Net was measured equal here (MIT + Apache-2.0, any number of speakers). It needs ONNX Runtime: `libonnxruntime.dylib` is 29 MB on macOS arm64, and the sherpa-onnx Windows static MT archive is 124 MB |

## Windows: expectations and fallback triggers (assumptions, not measured)

| Item | Expected | Basis |
|---|---|---|
| Speech RTF, laptop x64 CPU, about 4 threads | ≈ 0.05–0.08 | Assumed 3–5× slower than M4 Pro P-cores for ggml q8_0 on AVX2 |
| Final pass per call-hour | speech ≈ 6–10 min, plus Sortformer on CPU ≈ 12–30 min | Same 3–5× applied to the measured 0.015 and 0.07–0.10 |
| Peak RSS | ≈ 0.9 GB, sequential | Weights dominate, as on macOS CPU |

So on Windows CPU, **speech fits the 15 min per call-hour budget but Sortformer probably doesn't.** Triggers, checked on the Windows laptop in task 10 (and in task 7 if a Windows runner is available):

| If measured | Then |
|---|---|
| Speech + diarization > 15 min per call-hour, and speech alone ≤ 15 | Move diarization to the Vulkan build (`-vulkan.zip`), or to the sherpa-onnx pyannote fallback (0.05–0.09 RTF here) |
| Speech RTF > 0.5, or speech alone > 15 min per call-hour | Switch the engine to the sherpa-onnx fallback. That is also unmeasured on Windows and costs 1.7 GB RSS, so §13 memory would need a decision |
| Peak RSS > 1.2 GB with sequential loading | Treat it as a blocker for task 10 |

## Windows build routes (from the docs, not run)

| Candidate | Route |
|---|---|
| NeMo-Speech.cpp (picked) | Prebuilt `windows-x86_64-cpu.zip` (8.7 MB) and `-vulkan.zip` (22.4 MB): DLLs, import libs, C headers and a CMake package. No CMake in our build: `build.rs` links the import lib, and the DLLs ship next to `connect.exe`. A source build needs CMake ≥ 3.26, Ninja, MSVC C++17 and SentencePiece |
| sherpa-onnx | Crate `sherpa-onnx` 2.0.4 (Apache-2.0). Its `build.rs` downloads `sherpa-onnx-v2.0.4-win-x64-static-MT-Release-lib.tar.bz2` (124 MB) from GitHub (or reads `SHERPA_ONNX_LIB_DIR` / `SHERPA_ONNX_ARCHIVE_DIR`). No CMake. The simplest of the three |
| whisper.cpp | Crate `whisper-rs` 0.16.0 (Unlicense) and `whisper-rs-sys` 0.15.0. Builds whisper.cpp with the `cmake` crate (needs CMake + MSVC), and runs bindgen (needs libclang) unless pre-generated bindings are used |

## Licenses

| Part | License |
|---|---|
| NeMo-Speech.cpp | Apache-2.0, plus bundled MIT / Apache notices |
| Parakeet TDT 0.6B v3 (all formats) | CC-BY-4.0, attribution required |
| Sortformer 4spk v2 | CC-BY-4.0, attribution required |
| Nemotron-3-Diarization (not used yet) | OpenMDW-1.1 per its HF model card (`license: openmdw-1.1`). NeMo-Speech's model index labels it "NVIDIA Open Model License (OpenMDW 1.1)", but that is a different license name, so legal should read the card |
| sherpa-onnx (code) / pyannote-seg-3.0 / 3D-Speaker ERes2Net / Silero VAD | Apache-2.0 / MIT / Apache-2.0 / MIT |
| whisper.cpp / whisper large-v3-turbo / whisper-rs | MIT / MIT / Unlicense |

No Echo code was read or copied for this spike.

## Deferred

| Item | Where it gets measured |
|---|---|
| Windows numbers (RTF ≤ 0.5 on a laptop CPU, final pass per call-hour, peak RSS, DLL load), checked against the triggers above, and a Windows build of the FFI | Task 7 (Windows CI build) and task 10 (Windows laptop, by-eye run) |
| Thread cap: whether QoS or priority carries over to ggml workers, and whether 4-thread bursts disturb Teams | Task 7 (QoS) and task 10 (Teams audio) |
| Capture proof (Core Audio process tap records only Teams; Teams' "running input" polled once a second, plus coreaudiod CPU; WASAPI loopback and the capture-session read) | Task 4, then the by-eye run with a live Teams call and the permission (TCC) prompts |
| Window-reader cost (AX mute and tiles on macOS, UIA on Windows; Teams CPU at 500 ms reads against no reads, over 5 min) | Task 6, with acceptance in task 10 (§13: Teams CPU ≤ +3%) |
| Real speech (non-TTS) WER, room noise for the energy cutter, more than 4 remote speakers | Task 7, using one recorded call |
| Glossary hint through `speech_context` on TDT (the "keep a hinted decode only when it agrees" guard) | Task 7 |
