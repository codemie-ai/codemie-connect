# Meeting recording in Connect — design

Date: 2026-12-11 · Status: draft for approval · Area: new `src-tauri/src/recording/`, `src-tauri/src/workspace/meetings/`, `meeting_alert.rs`, `plugins/`, `ui/workspace/` (top bar, popup, Meetings, Settings), new repo `../codemie-connect-plugins`

Prototype: `prototypes/meeting-recording/` (local, git-ignored) · Plan: `docs/superpowers/plans/2026-12-11-meeting-recording.md`

## Why

Connect makes meeting notes and tasks only from Teams transcripts. Many calls have none: nobody pressed Transcribe, the organizer is outside the tenant, transcription started late or stopped, it's an ad-hoc call, or it was set to the wrong spoken language. Echo solves this by recording the call on the computer and transcribing it locally. Connect should do the same, and go further. When Teams has a transcript too, Connect should use both: Teams for named speakers, the recording for what Teams missed. That gives one set of notes and one set of tasks, never duplicated.

Recording is a sensitive feature. Its code ships inside Connect, as you asked (core app), but it stays hidden and inert in a default install. It is turned on by installing a plugin, the **Meeting Recorder**. The plugin lives in a new plugins repository, the start of Connect's own plugin catalog. The repository keeps Echo's packaging, so its plugins install in both apps.

## Goals

- Record Teams calls you choose (calendar meetings and ad-hoc calls) on macOS and Windows. Two tracks: your microphone and Teams' audio.
- Transcribe on this computer. The audio never leaves it. Keep text only by default.
- Name speakers as well as the computer can: you vs. others for sure; others by the Teams window's speaking ring, by matching to the Teams transcript, by a 1:1 call's other person, or by your pick.
- Make notes and tasks from the Teams transcript, the recording, or the best of both, without duplicating tasks.
- Offer recording at the right moment. Add Record and Join & record to the meeting popup. Show a popup for ad-hoc calls within about 2 s of the call starting.
- Show recording state in the top bar and the tray. Show a live transcript during the call when the computer has room.
- Don't hurt the call: no glitches in Teams' audio or screen sharing, a small CPU budget, and work yields to a new call.
- One plugin turns it all on. The plugin's package is valid in Echo too.

## Non-goals (this version)

- Detecting calls in Zoom, Google Meet, Slack or a browser. Popups, Join & record and the window reader stay Teams-only, like the popup. (Recording such a call by hand is in: see the addendum "Record now for any call".)
- Voice memos, screen snapshots, video, live AI notes during the call, a transcription server, cloud speech services.
- Remembering voices across meetings (voice prints). That's a privacy decision for later.
- Pausing a recording. Stop, then Record again, makes a second part of the same meeting.
- Posting "this call is recorded" into the Teams chat (needs chat write scope). Connect reminds you to tell people instead.

## Anti-goals (a failure even if it works)

- Teams stutters, drops audio, or fails to share a window because of Connect. Echo hit this: its window reads broke Teams' share picker until it added a 30 s hold-off.
- A call is recorded that nobody chose.
- The same action item shows up twice because it was heard in both sources.
- Installing the plugin in Echo breaks or confuses Echo.
- Copying Echo code. Echo is AGPL-3.0; Connect is public Apache-2.0. We reuse Echo's approach and the same permissively licensed libraries, never its source, the same clean-room rule as the Knowledge plugin work.

## Decisions

Yours (2026-12-11):

1. **The plugin is a switch; Connect draws the UI natively.** Installing and enabling Meeting Recorder turns the feature on, with its consent sheet. The top bar, popup buttons, Meetings changes and Settings › Recording are Connect's own UI, so they work on Windows (plugin frames are macOS-only today) and stay fast.
2. **Best of both** when a meeting has both sources: the Teams transcript is the base (named speakers), and the recording fills the stretches Teams missed. You can still make notes from either source alone.
3. **Adaptive live transcription:** live during the call when the computer can afford it (Apple Silicon/GPU), after the call otherwise. Live pauses itself when the machine gets busy and catches up later.
4. **Read the Teams window for mute and speaker names**, like Echo, but cheaper (see "Teams window reader"). Each part has its own switch.

Mine (correct any of them):

5. Detection: a call is on when Teams holds the microphone. Same as Echo: cheap, no permission, catches ad-hoc calls. A call that is still ringing can't be seen; the earliest moment is when you answer or start a call.
6. Speech engine: **Parakeet TDT 0.6B v3** as the main model. It covers 25 European languages including English, Ukrainian and Russian, and detects the language itself, so mixed-language calls work without picking a language. **Whisper large-v3-turbo** is an optional download for other languages. The runtime (sherpa-onnx vs NeMo-Speech.cpp vs whisper.cpp) is picked by a measured spike in plan task 1. Criteria are below.
7. Audio is deleted once the transcript is written; a setting keeps it.
8. Activation is declared in the plugin manifest as a top-level `connect` block. Echo ignores unknown top-level fields (no `deny_unknown_fields` in its `Manifest`), so the package stays valid there. A new `uses` key would make Echo refuse the install.
9. The new repo is public, Apache-2.0, and published as `codemie-ai/codemie-connect-plugins`. Connect adds it as a second built-in marketplace, "CodeMie", beside `onetest`. It must be public because Connect's git has no credentials. Creating it on GitHub is your step, or mine on your go-ahead. Until then Connect installs the plugin from the local folder.
10. The capture and speech code is built into every Connect build. The speech runtime's native library is bundled and signed with the app, and loaded at first use (`libloading`), so a missing or broken library turns off only recording. Models are downloaded at setup.
11. **Audio stays out of the meetings folder.** That folder may be in OneDrive or iCloud, and syncing voices would break "audio never leaves". WAVs and live work files live under Connect's data folder, which already refuses cloud and network folders, at `<data>/recordings/<stamp>/`. Only text (segments, speakers, meta) is written into the meeting folder.
12. **Recording needs Connect running.** `background` and `launch_at_login` are off by default, so setup has a "Keep Connect running" step with both switches ticked. If you untick them, Settings › Recording says calls are caught only while the window is open.
13. **What plugins see.** The meeting folder's `transcript.md` (served by `echo.read source`) is written from the best available source: Best of both when there are two, otherwise the one there is. It's rewritten when the source set changes. `transcribed` fires each time it changes, so a recording-only meeting reaches Knowledge too.
14. **Ask at the start.** With the recorder on and "Calendar meetings: Ask", the Join & record card shows at each Teams meeting's start even though the reminder popup is off by default. That card is how you opt in; Manual stops it.

## How it works

### 1. The activation plugin and the plugins repo

**Repo** `../codemie-connect-plugins` follows echo-plugins' layout, so Echo can add it as a marketplace and Connect's existing installer reads it unchanged:

```
echo-marketplace.json          {name:"codemie", featured:["meeting-recorder"], plugins:[{id, source:"plugins/meeting-recorder", categories:["meetings"]}]}
plugins/meeting-recorder/
  echo-plugin.json             the manifest (below)
  icon.svg  README.md
  agent/CLAUDE.md              short: what the plugin does (echo-plugins' check wants it)
tests/                         node --test: manifest rules of both hosts, marketplace consistency
scripts/check.sh               node --check, manifest tests, Echo's `plugin check` when ECHOCTL is set
AGENTS.md  CLAUDE.md  README.md  LICENSE (Apache-2.0)  .ai-run/guides/plugins/plugin-development.md
```

**Manifest** (Echo fields only, plus `connect`):

```json
{
  "id": "meeting-recorder",
  "name": "Meeting Recorder",
  "version": "1.0.0",
  "echo": ">=0.10.7",
  "summary": "Records the Teams calls you choose and turns them into transcripts, notes and tasks in CodeMie Connect. Audio and transcription stay on this computer.",
  "icon": "icon.svg",
  "connect": { "min": "3.1.0", "features": ["recording"] }
}
```

No `main` or `client`: it has nothing to run. In Echo it installs and stays inert. Its README says Echo records calls on its own. Future plugins in this repo are ordinary Echo-format plugins and may use `connect.features` for further Connect features.

**In Connect**
- `plugins/manifest.rs` reads `connect.min` and `connect.features`.
- A `FEATURES` catalog (`recording` and its install-sheet lines) refuses unknown features with "Needs a newer Connect".
- The install sheet shows a "Turns on" block before the `uses` lines: "Meeting recording: records the Teams calls you choose (your microphone and Teams' audio), transcribes on this computer, keeps text only."
- A feature is **active** when its plugin is installed, enabled and agreed, and its `connect.min` is met. `Core::feature_active("recording")` is the one gate. The recorder, popup, top bar, tray, Meetings and Settings all ask it. The UI reads it from the snapshot, not from `installedPlugins`.
- Disabling or removing the plugin stops new offers and arms; a recording in progress finishes normally. On removal Connect asks "Also remove the speech models (0.8 GB)?"
- Turning the feature on opens **Set up recording** (section 9).
- Connect starts sending the recording events Echo plugins know: `call_started`, `call_ended`, `recording_started`, `recording_stopped`; `transcribed` when the recording's transcript is ready. `echo.read recording` reports the real state. Calls are keyed by a `YYYY-MM-DD_HHMMSS` stamp, as in Echo.

### 2. Call detection

- **macOS** (14.2+): Core Audio process objects. Connect finds Teams' processes (bundle ids `com.microsoft.teams2`, `com.microsoft.teams`) and reads their "running input" property.
- **Windows** (build 19041+): audio sessions on capture endpoints whose process is in Teams' process tree (`ms-teams.exe`, `Teams.exe`, its WebView2 children).
- Polled once a second, with results cached (process list 2 s, sessions 1 s). Expected cost is well under 1% CPU. Echo measured 0.55% of coreaudiod per check per second on macOS and shares one query among callers; so will Connect.
- **Call started:** Teams took the mic. **Call ended:** the mic was released for 2 s. The recording closes after a further 10 s grace in case you rejoin.
- **Back-to-back calls:** the window reader's call timer tells two calls apart when Teams keeps the mic between them. Without the reader, they become one recording.
- **Sleep:** a wall-clock jump of more than 30 s closes the recording part with reason "computer slept".
- **Matching a call to a meeting:**
  - It matches a Teams meeting on the selected calendars from 10 min before its start to 30 min after it, or anywhere inside a running meeting shorter than 2 h.
  - If the window reader can read the call window, a title naming the meeting confirms the match. A title naming something else, or a call timer saying the call began more than 10 min before the meeting, means it's a different call.
  - An armed meeting waits for its own call and ignores other calls.
- **No match:** an **ad-hoc call**. It gets a local meeting record (`call:<stamp>`) titled from the window ("Call with Anna Koval") or "Teams call · 14:05". Its people are those read from the window.

### 3. When recording starts (opt-in, arms)

- Recording starts only from your choice:
  - **Record** (popup, top bar, tray, meeting page).
  - **Join & record**.
  - A meeting or series you set to "Always record".
  - Settings › Recording "Calendar meetings: Always".
- Each choice writes an **arm**, under one lock:
  - An arm is single-use, taken before the recording starts, and used up even if the start fails.
  - It expires after 15 min. An arm waiting for its own meeting's call lasts until the meeting ends.
- **Stop** during a call ends the recording only. Nothing re-arms until that call ends. Record again makes a new part of the same meeting.
- **Defaults:**
  - Calendar Teams meetings: **Ask** (the popup offers it).
  - Other Teams calls: **Ask** (the ad-hoc popup).
  - Either can be set to Manual. Calendar meetings can also be set to Always.
- **One recording at a time.** A second Teams call while recording is not recorded.

### 4. The popup

The existing `meeting-alert` window (372 px, top-right, always on top, doesn't take focus) gets recording cards and buttons. They show only while the feature is active.

| Card | When | Buttons |
|---|---|---|
| Meeting, not in its call yet | as today (popup lead time) and, with Ask, at the start even if the reminder popup is off | Close · Join · **Join & record** (primary) |
| Meeting, you're already in its call | the call matched the meeting | Close · **Record** |
| Meeting set to Always | as above | "Recorded when you join · Don't record" line · Close · Join |
| Ad-hoc call | about 2 s after Teams takes the mic, no arm, no match, "Other calls: Ask" | Not now · **Record** |
| Waiting | after Join & record, until the call starts | "Recording starts when you join" · Cancel |
| Recording started | after Record or when an arm starts | "● Recording 00:03 · Let people know you're recording" · Stop; hides after 5 s |

- **Join & record:** opens Teams with the meeting link (existing `graph::open_url`), arms the meeting, and the card turns into Waiting.
- **Ad-hoc card:** shows the call title and initials from the window reader when available. It hides after 2 min without an answer and is offered once per call.
- On Windows the window has no frame, as today.

### 5. Capture

**Tracks:** `mic.wav` (your microphone) and `remote.wav` (Teams' audio), both mono 16 kHz 16-bit, sharing one start time and padded with zeros to stay sample-aligned across reopens. That's about 115 MB per track-hour, deleted after transcription.

**Remote, macOS:** a Core Audio **process tap** on Teams' processes only, mixed down to mono. It's private and unmuted, so you still hear the call. It lives in a private aggregate device the tap clocks, so changing output devices doesn't break it. It reopens when Teams' set of audio processes changes.

**Remote, Windows:** WASAPI **loopback** of the output device Teams plays on, following Teams when it switches device. Per-process loopback returns silence for new Teams (Echo's finding), so device loopback is the default. Other sounds on that device are recorded too, and Settings says so.

**Microphone:**
- Capture the input device **Teams uses**: per-process input device on macOS, Teams' capture session endpoint on Windows. Virtual devices are ignored.
- Fall back to the default input after 10 s with no Teams mic.
- After you leave the call (mic released), write silence, so the room is never recorded.

**Following Teams' mute:** while Teams shows you muted, the mic track writes zeros. The reader fails open: if the button can't be seen for 5 s, the mic is recorded again. Settings shows the setting with that caveat.

**Light on the machine:**
- Audio callbacks only copy into a lock-free ring buffer; encoding and writing happen on a writer thread.
- Writer and supervisor threads run at low priority: macOS QoS utility, Windows below-normal.
- Health is checked every 250 ms.
- Planned reopens (new device, new rate) are immediate. Failures back off 1 s to 30 s.
- A device that hangs (Bluetooth reconnect) never blocks the other track or Stop.
- Digital zeros for 5 min restart the track, since a revoked permission on macOS shows up as zeros.
- A dead track is flagged on the meeting ("Your microphone wasn't captured: …").

**Quit while recording** saves the recording first (tray "Quit (saves the recording)"). After a crash, WAV headers are repaired at the next start and transcription resumes.

### 6. Teams window reader (mute, speaking ring, people)

This uses macOS Accessibility and Windows UI Automation, and only while a Teams call is on. Echo reads Teams' whole window every 3 s; by Echo's own figure that costs Teams 10–20% of its CPU. Connect's reader works within a budget instead.

**Cached references.** The call window, the mute button and the participant tiles are found once and then re-read in place. The whole tree is read again only when a cached element dies, and at most every 30 s.

**Read only when it matters.**
- The mute button is read every 500 ms.
- Speaking tiles are read every 500 ms only while the remote track has speech (the voice detector already runs on it). Nobody talking means no reads.
- Participants are read on start, then every 60 s.

**Self-measured budget.** Each read is timed. If the reader takes more than 2% of wall time over a minute, it stretches its intervals until it fits.

**Share hold-off.** When Teams' share tray or picker appears, or the call window leaves the tree, every reader pauses for 30 s. Echo learned this the hard way: its reads made Teams fail to share a window.

**Language-neutral where possible:** element ids and roles, not English labels. Where only labels work (presenter), the reader says so in the log and does without.

**Output:** `speaking.jsonl` (who was lit, when), `people.json` (who joined), mute spans, and the call timer.

**Target:** at most +3% Teams CPU on average during a call with 5 or more people. Plan task 10 measures it on both OSes before release.

### 7. Transcription

**Engine.** One `Engine` trait behind it, so the runtime can change.
- Parakeet TDT 0.6B v3 is the main model.
- Whisper large-v3-turbo is optional, for languages Parakeet lacks.
- Speaker separation runs on the remote track after the call: Sortformer if NeMo-Speech.cpp wins the spike, else pyannote segmentation plus speaker embeddings through sherpa-onnx.
- Voice activity detection: Silero or an adaptive energy detector, picked in the spike.

**Spike criteria** (plan task 1): word error rate on recorded fixtures (en, uk, ru, mixed, speakers with echo); real-time factor and CPU on an M-series Mac and a Windows laptop with no GPU; peak memory; download size; Windows build effort; model and library licenses. Parakeet is CC-BY-4.0, so it needs attribution in Settings and THIRD-PARTY-NOTICES.

**Models**
- Downloaded on setup from Hugging Face and checked by SHA-256, with resumable downloads and a progress bar.
- Stored under the data folder's `models/`.
- Unloaded from memory 2 min after the last use.

**Live pass (adaptive)**
- Reads the growing WAVs and cuts utterances on 0.8 s of silence (forced at 25 s). Live text is written to `live.jsonl` and shown in the meeting and the top-bar popover.
- Runs when the machine is "live-capable". That means Apple Silicon or a GPU backend, or a setup test showing at most 0.15 real-time factor on 2 threads, and at least 30% idle CPU over the last 10 s.
- Pauses while Teams shares your screen (the reader sees it) or the machine is busy, then catches up. On machines that aren't live-capable, transcription waits for hang-up.

**Final pass**
- Echo cancellation on the mic track uses the remote track as reference. This is the `aec3` crate (WebRTC AEC3 port, MIT/BSD), run offline after the call. It's skipped with headphones, when no echo is found.
- Utterances already decoded live are reused; only audio that echo cancellation changed, or that live didn't reach, is decoded again.
- A part that closed after its call ended keeps nothing said past the end (2026-12-15). A call that ends, Record now's 60 s, a Teams window that turns into the next call and sleep close the part at a time before the stop. That time is written to the part's `until.ms`. The final pass drops every utterance, live or decoded, that starts after it, and so does a pass run after a crash. Audio files kept by Keep audio files still run to the stop.
- Speaker separation and naming follow (section 8).
- Runs at low priority (≤ 4 threads, QoS utility, below-normal on Windows). It yields to a Teams call, recorded or not: it pauses while one is on, between utterances and between the blocks the echo canceller, the utterance cutter and the diarizer read.

**Guards**
- Sentences that are known hallucinations (subtitle credits, "thanks for watching", lone fillers) or word lists are dropped.
- "Me" lines that repeat remote words (≥ 60% overlap within 4 s) are dropped as echo.
- The glossary (Settings › Meetings › Glossary & tags) is passed as a bare vocabulary hint. A hinted decode is kept only when it agrees with a plain decode.

**Language:** detected automatically. There is no Language setting until an engine honours a fixed one; Parakeet v3 detects the language itself.

**Failures** are written to the part's `transcribe.error` and shown on the meeting with Retry. They're never retried on their own.

### 8. Sources, speakers, and Best of both

A meeting now has **sources**:
- **Teams:** today's transcripts, with named speakers.
- **Recording:** one or more parts, each with its segments.
- **Best of both:** built from the two.

**Naming the recording's voices, in this order (first that answers wins, per voice)**
1. **You.** The mic track is always you (your name from Microsoft 365).
2. **Names you picked.** Click "Speaker 2" → pick from attendees and people who joined. Applied to all of that voice's lines in this meeting.
3. **Teams transcript alignment.** Where both sources cover the same minutes, the recording's lines are matched to Teams' named lines by time and text similarity. Each voice takes the name it matches most (at least 60% of its matched lines and 3 lines).
4. **Speaking ring.** A vote of the names Teams lit while that voice spoke. A ring class is accepted only when it lights one tile at a time at least 60% of the time.
5. **1:1 call.** The other person.
6. Otherwise "Speaker N".

The transcript shows how each name was found (picked by you · from Teams transcript · from the Teams window · 1:1).

**Clock alignment:** the Teams transcript's start (`transcriptStart`) is a first guess. The exact offset comes from matching words between the two sources, so the shift is estimated, not trusted.

**Best of both, built deterministically, no AI**
- Teams' **coverage** is each Teams transcript's span from first to last cue, minus gaps where Teams has nothing for more than 30 s while the recording has speech (transcription paused).
- Inside coverage, Teams lines are used. Outside it (before Teams transcription started, after it stopped, during gaps), the recording's lines fill in, marked "from your recording".
- Lines are ordered by time. Line numbers are those of the combined text, so tasks can point at them.
- **Only one source:** that source.

### 9. Notes and tasks

**Which source notes use**
- Notes runs get a `source`: `teams`, `recording` or `combined`. The default follows Settings: **Best of both** (default) / Teams first / Ask me.
- Each notes version records its source ("Made from: Best of both · Teams + 6 min of your recording").
- "Remake notes from ▾" offers each available source.

**When automatic notes run**
- A recorded Teams meeting with transcript permission waits after the recording is transcribed for up to **15 min** (setting) for a Teams transcript, checked through the existing round. If one comes, notes are made from Best of both; if not, from the recording.
- If a Teams transcript arrives after notes were made from the recording alone, the meeting shows "The Teams transcript is here · Remake notes with both". It's never automatic, because you may have edited the notes.

**Tasks are never duplicated**
1. **The model is told what's on the board.** The notes input gets the meeting's current tasks (id, title, owner, due) and tasks deleted from this meeting. The schema gains `sameAs: <taskId>`: "return a task only if it is new; if it is already listed, return it with sameAs".
2. **Deterministic guard after the model.** A new task matching an existing task of the meeting is treated as the same task and not added. A match means: normalized title (NFKC, lower case, punctuation and common en/uk/ru stop words removed) with token-set similarity ≥ 0.6, the same owner or one missing, and compatible due dates. The new quote is added to the existing task's **evidence** ("also heard in the recording at 10:12").
3. **Deletions are respected across sources.** Deleting a task remembers its normalized title as well as its line, so the other source can't bring it back.
4. **Ids:**
   - Teams tasks keep `sha256(meetingId\nline)`, so nothing existing changes.
   - Recording and combined tasks use `sha256(meetingId\nsource\nline)`.
   - Tasks carry `source` (`teams|recording|combined`) and `evidence[]`.
5. **The run log reports matches:** "Matched 2 tasks already on your board; not added again."

### 10. UI

All of this shows only while the feature is active. The prototype shows every state.

**Top bar.** A recorder control in the centre of the 56 px top bar, with an idle mic button in the right group.

| State | What the control shows |
|---|---|
| Idle | Mic button; its menu has "Record next call", upcoming Teams meetings with "Join & record", and "Recording settings" |
| Meeting soon (3 min before to 4 min after) | "10:00 Weekly sync · Join & record" |
| Teams call on, not recording | "Teams call · ● Record" |
| Armed | "Records when the call starts · Cancel" |
| Recording | Red pill: "● 12:34 Weekly sync · Stop". Click opens a popover: last live lines (or "Transcript after the call" when not live-capable), "Mute recording of my mic" (a stopgap when the reader is off), Open meeting, Stop |
| Transcribing | "Transcribing… 62%", which opens the meeting |
| Problem | Amber "Teams audio not captured" with the reason, which opens Settings › Recording |

**Tray**
- Icon gets a red dot while recording and a green dot while armed. Tooltip "CodeMie Connect: ● Recording · Weekly sync · since 10:02".
- Menu: status line, Record this call / Stop recording, upcoming meetings "Join & record", Open, Quit (saves the recording).

**Meetings**
- List rows show the sources: Teams transcript, recording, or both. A live row "● Recording now" sits on top. Ad-hoc calls are tagged "Ad-hoc call".
- The meeting header has a "● Recording 12:34 · Stop" chip while live.
- **Transcript tab:**
  - A source switch: Best of both · Teams · Recording.
  - A speakers bar: chips with names and how each was found; "Speaker 2 · Who's this?" opens a picker.
  - In Best of both, recording-filled stretches are marked with a divider ("From your recording · before Teams transcription started").
  - While recording: live lines and a status line ("Live · on this computer" / "Paused while you share" / "Transcript after the call").
- **Notes tab:** the version's source chip, "Remake from ▾", and the "Teams transcript is here" banner.
- **Tasks tab:** a source chip per task, evidence quotes with a time, and "2 matched tasks already on your board".
- **Files tab:** recording parts, and audio if kept.

**Settings › Meetings › Recording** (new page in the Meetings group)
- **Status:** "On · from Meeting Recorder 1.0.0", and a permissions list with fix buttons.
- **When to record:** Calendar Teams meetings (Ask / Always / Manual); Other Teams calls (Ask / Manual); Remind me to tell people.
- **During a call:** Follow Teams' mute; Name speakers from the Teams window (with its cost note); Live transcript (Adaptive / During the call / After the call).
- **Transcription:** speech models (In use / Recommended / Download size / Remove); Echo cancellation for speakers.
- **Teams transcript and recording:** "When both exist" (Best of both / Teams first / Ask me); "Wait for a Teams transcript" (5 / 15 / 30 min / don't wait).
- **Storage:** Keep audio files (off); where recordings live (the meeting folder).

**Set up recording** (sheet, opened when the feature turns on)
1. **Permissions:** Microphone; Teams audio (System Audio Recording); Accessibility (mute and names, optional). Windows shows only the microphone privacy switch.
2. **Speech model:** Parakeet v3 (about 0.7 GB) and speaker separation (about 0.1 GB), with progress.
3. **Try it:** a 10-second test that records your mic and the computer's sound, shows the text, and measures speed, which sets "live-capable".
4. **Keep Connect running:** "Run in the background" and "Open at login", both ticked (decision 12).
5. **Summary:** your defaults, each linked to its setting.

**Plugins page:** the CodeMie marketplace lists Meeting Recorder. Its install sheet starts with the "Turns on" block. Once installed, its row says "Turns on: Meeting recording · Set up".

### 11. Data

Work folder, local only (`<data>/recordings/<stamp>/`, one per part, under the data folder that refuses cloud and network locations):

```
mic.wav remote.wav        deleted after transcription unless kept ("Keep audio files")
live.jsonl                live utterances
speaking.jsonl people.json mute.jsonl    from the window reader
transcribe.error          when it failed
until.ms                  when the part closed before it stopped: nothing past it is transcribed
```

Meeting folder (existing, `~/CodeMie Connect/Meetings/<folder>/`, text only, may be synced):

```
recording/<stamp>/        one per part
  segments.json           final segments: {start,end (absolute ms), track me|remote, voice, name, nameFrom, text, lang}
  speakers.json           voices → names, how found, votes
  meta.json               start, end, reason, devices, tracks' health, engine, model, audio kept/deleted, work folder
transcript.md             best available source (decision 13), what plugins read
transcript.combined.md    written when notes are made from Best of both (evidence for the run)
```

**Snapshot and record changes**
- `MeetingRecord` gains `recordings[{stamp, start, end, state: recording|transcribing|ready|failed, error, voices}]`, `adhoc`, `waitTeamsUntil`.
- `DocVersion` gains `source`; tasks gain `source` and `evidence`.
- Settings gain `meetings.recording{…}`.
- No audio and no Microsoft tokens enter the snapshot.
- The contract fixtures are regenerated with the change.

### 12. Permissions and packaging

**macOS**
- Info.plist: `NSMicrophoneUsageDescription`, `NSAudioCaptureUsageDescription`; entitlement `com.apple.security.device.audio-input` (hardened runtime). Connect has none of these today.
- System Audio Recording is confirmed by a 1.5 s probe tap.
- Accessibility via `AXIsProcessTrustedWithOptions`.
- Recording needs macOS 14.2+. Connect's minimum stays 10.15, and older systems see "Recording needs macOS 14.2 or later" in setup.

**Windows**
- Microphone privacy switches, read from the registry, with a link to Settings.
- Loopback and UI Automation need no consent.

**Health:** missing permissions show in Settings › Recording and in Health, each with how to fix it.

### 13. Performance budget (acceptance, measured in task 10)

| Situation | Budget |
|---|---|
| Idle, feature on (detection only) | ≤ 0.5% CPU |
| Recording, transcript after the call | Connect ≤ 2% CPU; no Teams audio glitches; screen share works |
| Recording with the window reader | Teams CPU ≤ +3% vs. without it |
| Live transcription, Apple Silicon | Connect ≤ 15% of one core on average; pauses while sharing |
| Final pass, 1 h call | ≤ 5 min on Apple Silicon, ≤ 15 min on a Windows laptop CPU; never while another call records |
| Memory | ≤ 1.2 GB peak while transcribing; models unloaded 2 min after use |
| Popup for an ad-hoc call | ≤ 2.5 s after Teams takes the mic |

### 14. Testing

**Rust:** fake capture sources (sine and WAV fixtures), a fake detector, a fake engine, and a fake window reader. Tests cover:
- the arm lifecycle (single use, expiry, Stop holds);
- call-to-meeting matching;
- track alignment across reopens;
- echo guard and hallucination guard;
- Best of both coverage and filling;
- clock alignment;
- voice naming order;
- task dedupe (model `sameAs`, fuzzy guard, deletions across sources, id stability);
- feature gate from the manifest.

**Contract fixtures:** new snapshot shapes.

**Browser checks** (`ui/test/*.test.mjs`): top-bar states, popup cards, transcript source switch, speaker picker, notes source, task chips, Settings › Recording, and the feature hidden when the plugin is off.

**Plugins repo:** `scripts/check.sh` (manifest valid for Echo's rules and Connect's), and installing it from a local folder marketplace in Connect.

**By hand on macOS and Windows:**
- a real 1:1 call, a 5-person meeting, an ad-hoc call, Join & record;
- headphones vs speakers;
- AirPods switch mid-call;
- mute;
- screen share during recording;
- sleep;
- quit while recording;
- Teams CPU measured with and without the reader.

## Left to the builder

- Which speech runtime wins the spike, and the exact VAD.
- Whether combined segments are cached on disk or rebuilt on each read.
- The exact cache intervals inside the budgets above.
- Wording of the "Turns on" lines and setup screens, within the prototype's meaning.

## Addendum (2026-12-13): Record now for any call, and a Record button people find

**Why.** People also meet in Zoom, Google Meet, Slack and browser calls, which Connect can't detect. They want to record those calls by hand. Testing also showed that the icon-only mic button in the top bar goes unnoticed: someone who doesn't already know about recording never finds it. The owner approved the following on 2026-12-13.

**Record now (any call).**
- **What it records:** it starts at once, with no call detection. It records two tracks: your microphone (the same mic logic as today) and everything the computer plays except Connect itself.
  - macOS: a global process tap that excludes Connect's own process.
  - Windows: a loopback of the default output device, which follows it when the default changes.
  - The cost: notification sounds or music playing during the call are recorded too.
- **With a Teams call on:** Record now records that Teams call, exactly as Record does today.
- **Which meeting it records into:** if a calendar meeting (from any platform, not only Teams) is on now, the recording joins it, picked by calendar time as in R21. Otherwise a new ad-hoc meeting is made, titled "<App> call · 14:05" after the one app holding the mic, or "Call · 14:05" when there is none, several, or only a browser. App names come from a fixed table:

  | Platform | Mic holder | Name |
  |---|---|---|
  | macOS | `us.zoom.xos` | Zoom |
  | macOS | `com.tinyspeck.slackmacgap` | Slack |
  | macOS | `com.microsoft.teams2*` / `com.microsoft.teams*` | Teams |
  | macOS | `com.cisco.webex*` | Webex |
  | macOS | `com.hnc.Discord` | Discord |
  | macOS | `com.apple.FaceTime` | FaceTime |
  | Windows | `zoom.exe` | Zoom |
  | Windows | `slack.exe` | Slack |
  | Windows | `ms-teams.exe` / `teams.exe` | Teams |
  | Windows | `discord.exe` | Discord |
  | Windows | `webex*.exe` / `ciscocollabhost.exe` | Webex |

  Any other app, a browser included, doesn't name the call.
- **Speakers:** "you" for the mic track and "others" for the rest. There is no window reader.
- **A meeting in the room (2026-12-15):** when no app other than Connect holds the microphone at the moment Record now is pressed, there is no call to follow: it records the room. Your mic is recorded all the time (never silence), and only Stop ends it; an app taking the mic and letting it go meanwhile doesn't. With an app on the mic when it is pressed, it is a call, as below.
- **How it ends:** Stop, from the header, the tray or the meeting page. A call's part also ends by itself 60 s after the last app other than Connect lets go of the microphone, but only if some app held it during the part. The reason is `call_ended`. Quit, sleep and the feature turning off end it as they end any part. A Teams call ending doesn't end it.
- **Everything else is the same as other recordings:** one recording at a time, live transcript rules, the final pass, notes and tasks, auto-notes rules, plugin events.
- **`recording_act {action: "record_any"}`** starts it, and the tray item **Record now** starts it too.

**A Record button people find.**
- **Top bar:** while the feature is on and nothing records, the right group shows a labelled **● Record** button instead of the icon-only mic. Its menu:
  - **Record now**, with the line "Any call, or a meeting in the room".
  - **Record next Teams call**.
  - Teams meetings today, each with Join & record.
  - Recording settings.
- While armed or recording, the button keeps today's dot and the recording menu.
- **Meetings page header:** a **Record a call** button (Record now) while the feature is on and nothing records.
- **A one-time hint** under the Record button once setup is done: "New: record any call from here: Zoom, Google Meet, Teams." It has a Got it button, and it never shows again once dismissed or once the menu has been opened.
- **Tray:** "Record now" sits above "Record next Teams call" when no Teams call is on. With a Teams call on, the item stays "Record this call".
- Nothing shows while the feature is off, as decided before: the plugin is the switch.

**Known limits.**
- All system sound is recorded during an any-call recording.
- A browser call is titled "Call".
- An app that holds the microphone all the time (a noise-removal tool, say) keeps the recording going until you press Stop.
- Muting in Zoom, Google Meet or any other app isn't followed, so what you say while muted there is recorded. Use **Mute recording of my mic** in the recording's popover instead.
- A browser that releases the microphone while you're muted (Firefox does) can end the recording 60 s later.
- A Bluetooth headset may switch to its call profile, with lower sound quality, from the moment Record now starts.
