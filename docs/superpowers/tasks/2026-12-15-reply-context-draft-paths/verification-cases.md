# Verification scenarios — reply-context-draft-paths

13 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| reply-context-draft-paths_TC_001 | Settings > Replies lists the voice layers in order with fixed bottom rows | P1 | e2e_ui | AC2 |
| reply-context-draft-paths_TC_002 | Turning a layer on is saved and survives a reload | P1 | e2e_ui | AC2 |
| reply-context-draft-paths_TC_003 | Dragging the built-in layer above a plugin source reorders and saves | P1 | e2e_ui | AC2 |
| reply-context-draft-paths_TC_004 | A new source and Your messages show a banner until Replies is opened | P1 | e2e_ui | AC3, AC4 |
| reply-context-draft-paths_TC_005 | A private source row explains it is not used and saves its Use for | P2 | e2e_ui | AC5 |
| reply-context-draft-paths_TC_006 | A voice draft shows the Voice line and the per-layer Context list | P1 | e2e_ui | AC10 |
| reply-context-draft-paths_TC_007 | A never-phrase only flags, and Show original shows the pre-cleanup text | P1 | e2e_ui | AC8 |
| reply-context-draft-paths_TC_008 | Source-title citations and old path citations both render as chips | P2 | e2e_ui | AC9 |
| reply-context-draft-paths_TC_009 | Use my voice is offered while a layer is on and unticking sends useVoice false | P1 | e2e_ui | AC11 |
| reply-context-draft-paths_TC_010 | Built-in-only manual draft in the real app keeps today's skill content inside <voice> | P1 | e2e_ui | AC1, AC7 |
| reply-context-draft-paths_TC_011 | Installing a reply-context plugin in the real app adds its sources off, and private sources are never asked | P1 | e2e_ui | AC3, AC5 |
| reply-context-draft-paths_TC_012 | Real draft with Your messages and a slow source stays within budget and deadline | P2 | e2e_ui | AC4, AC6, AC12 |
| reply-context-draft-paths_TC_013 | The layer list survives a real app restart | P2 | e2e_ui | AC2 |

### reply-context-draft-paths_TC_001 — Settings > Replies lists the voice layers in order with fixed bottom rows

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs installBridge) and the voice-layers contract fixture
- signed in, workspace connected

1. open Settings > Replies → the Your voice card lists Team tone, Reply skill (folder), Portfolio notes, Glossary, Your messages, Connect defaults in that order with ranks 1-6
2. inspect the rows → plugin and built-in rows are draggable with a grip; Your messages and Connect defaults are not draggable
3. inspect Connect defaults → its switch is disabled and the row says Always on

- Verification: assert row order, draggable attribute and disabled switch in the DOM
- Disposition: automate — UI path of the feature, runs against the real ui/ modules

### reply-context-draft-paths_TC_002 — Turning a layer on is saved and survives a reload

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs installBridge) and the voice-layers contract fixture
- signed in, workspace connected

1. open Settings > Replies and turn Glossary on → voice_layers_set is sent through mutate with every row, Glossary on
2. reload the window and open Replies again → Glossary is still on and the order is unchanged

- Verification: read the recorded voice_layers_set payload and the switch state after reload
- Disposition: automate — UI path of the feature, runs against the real ui/ modules

### reply-context-draft-paths_TC_003 — Dragging the built-in layer above a plugin source reorders and saves

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs installBridge) and the voice-layers contract fixture
- signed in, workspace connected

1. drag Reply skill (folder) onto Team tone → the list shows Reply skill (folder) first, Team tone second
2. check the saved payload → voice_layers_set carries the new order with Your messages and Connect defaults last
3. reload and open Replies → the new order is kept

- Verification: assert row order before/after reload and the payload order
- Disposition: automate — UI path of the feature, runs against the real ui/ modules

### reply-context-draft-paths_TC_004 — A new source and Your messages show a banner until Replies is opened

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs installBridge) and the voice-layers contract fixture
- signed in, workspace connected

1. open Today with a layer list holding banner rows (Glossary, Your messages) → a banner 'A new voice source is available' with Open Replies is shown
2. click Open Replies → Replies opens and voice_layers_set is sent with seen: true; Glossary and Your messages are off
3. go back to Today → the banner is gone

- Verification: assert banner presence/absence and the seen flag in the payload
- Disposition: automate — UI path of the feature, runs against the real ui/ modules

### reply-context-draft-paths_TC_005 — A private source row explains it is not used and saves its Use for

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs installBridge) and the voice-layers contract fixture
- signed in, workspace connected

1. open Settings > Replies → Portfolio notes shows a Private badge, Use for set to Organisation default, and the note that private sources are not used in drafts yet
2. set Use for to Everyone → voice_layers_set carries useFor everyone for Portfolio notes

- Verification: assert badge, select value, hint text and payload
- Disposition: automate — UI path of the feature, runs against the real ui/ modules

### reply-context-draft-paths_TC_006 — A voice draft shows the Voice line and the per-layer Context list

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs installBridge) and the voice-layers contract fixture
- signed in, workspace connected
- the draft job answers with the draft-ai-voice contract record

1. open a mail and draft with AI → the composer shows 'Voice: Knowledge · Reply skill (folder) · Your messages' (skipped layers left out)
2. open Context → each layer is listed with its rank and parts and ms, Projects as 'skipped: error', plus Playbook, Examples, Facts, Cleaned and Flagged rows

- Verification: assert the voice line text and the context list rows
- Disposition: automate — UI path of the feature, runs against the real ui/ modules

### reply-context-draft-paths_TC_007 — A never-phrase only flags, and Show original shows the pre-cleanup text

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs installBridge) and the voice-layers contract fixture
- signed in, workspace connected
- the draft job answers with the draft-ai-voice contract record

1. draft a mail with AI → the composer shows 'Contains a phrase you never use: Kindly' and the draft text still contains 'Kindly'
2. click Show original → the original text with the em dash is shown and the button reads Hide original
3. click Hide original → the original is hidden again

- Verification: assert flag line, draft box text and the original block visibility
- Disposition: automate — UI path of the feature, runs against the real ui/ modules

### reply-context-draft-paths_TC_008 — Source-title citations and old path citations both render as chips

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs installBridge) and the voice-layers contract fixture
- signed in, workspace connected
- the draft carries two {source,title} citations and one legacy path string

1. draft a mail with AI → chips read 'Knowledge · Q3 limits', 'Reply skill (folder) · formal-stakeholders' and the legacy path as written

- Verification: assert chip texts
- Disposition: automate — UI path of the feature, runs against the real ui/ modules

### reply-context-draft-paths_TC_009 — Use my voice is offered while a layer is on and unticking sends useVoice false

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge (ui/test/browser/workspace-e2e.mjs installBridge) and the voice-layers contract fixture
- signed in, workspace connected

1. open Draft options > More options on a message → the 'Use my voice' box is shown and ticked
2. untick it and draft → the ai_draft request carries useVoice: false
3. turn every layer but Connect defaults off in Replies, then open Draft options > More options → the box is not offered

- Verification: assert checkbox presence and the recorded ai_draft request
- Disposition: automate — UI path of the feature, runs against the real ui/ modules

### reply-context-draft-paths_TC_010 — Built-in-only manual draft in the real app keeps today's skill content inside <voice>

**Preconditions**

- the real Connect app with a Reply skill pack
- a signed-in Claude profile

1. draft a reply with only the built-in layer on → the draft input carries SKILL.md, titled context files, the pinned playbook excerpt and kb hits inside <voice>/<facts> at today's sizes

- Verification: inspect the run input of a real draft
- Disposition: manual-human — a real draft runs Claude (paid) inside the native app window

### reply-context-draft-paths_TC_011 — Installing a reply-context plugin in the real app adds its sources off, and private sources are never asked

**Preconditions**

- the real Connect app
- a reply-context plugin with one open and one private source

1. install the plugin and open Settings > Replies → its sources are off at the bottom of the plugin layers with a banner
2. turn both on and draft → the private source shows skipped: private in provenance and is never asked

- Verification: observe Settings and draft provenance in the native app
- Disposition: manual-human — needs the native Tauri window, a plugin install and a real Claude draft

### reply-context-draft-paths_TC_012 — Real draft with Your messages and a slow source stays within budget and deadline

**Preconditions**

- the real Connect app
- Your messages on
- a reply-context source that answers after 5 s

1. draft a reply to a person with sent history → at most 4 examples of <= 400 chars from the last 180 days; the slow source is skipped by 3.5 s; the draft completes

- Verification: inspect provenance.voice of the real draft
- Disposition: manual-human — a real draft runs Claude (paid) and needs Microsoft data

### reply-context-draft-paths_TC_013 — The layer list survives a real app restart

**Preconditions**

- the real Connect app

1. reorder and toggle layers, quit and relaunch Connect → Settings > Replies shows the same order and on/off state

- Verification: observe Settings after restart
- Disposition: manual-human — needs the native app relaunched; desktop clicks are not allowed in this run

