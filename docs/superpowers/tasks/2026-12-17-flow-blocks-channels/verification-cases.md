# Verification scenarios — flow-blocks-channels

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| flow-blocks-channels_TC_001 | Replying from the Inbox to a Teams channel post prepares a channel reply | P1 | e2e_ui | AC12, AC1 |
| flow-blocks-channels_TC_002 | Without the channel send permission the reply names that permission | P2 | e2e_ui | AC1 |
| flow-blocks-channels_TC_003 | A channel name rule lists the channels it matches, says when none match and marks channels over the 20-channel cap | P1 | e2e_ui | AC10, AC2, AC4 |
| flow-blocks-channels_TC_004 | The editor's refresh picks up a newly created channel at once | P1 | e2e_ui | AC10, AC3 |
| flow-blocks-channels_TC_005 | With channel access refused the editor names what saving removes and saves the flow without them | P1 | e2e_ui | AC22, AC7 |
| flow-blocks-channels_TC_006 | With channels never turned on the editor offers to turn them on | P2 | e2e_ui | AC7 |
| flow-blocks-channels_TC_007 | The run log names a conversation that was read only in part | P1 | e2e_ui | AC11, AC6 |
| flow-blocks-channels_TC_008 | Editing a flow saved with legacy channel entries keeps those entries working | P1 | e2e_ui | AC10 |
| flow-blocks-channels_TC_009 | Sync watches a name rule's matching channels and refreshes the catalog only when a selector needs it | P1 | e2e_cli | AC10, AC2, AC3 |
| flow-blocks-channels_TC_010 | A channel trigger fires only on the channels its selector covers | P1 | e2e_cli | AC10, AC2 |
| flow-blocks-channels_TC_011 | A flow reads chosen channels and chats in full over its period within the call and message caps | P1 | e2e_cli | AC11, AC5 |
| flow-blocks-channels_TC_012 | A cut read stores a cut line and coverage records only what was shown | P1 | e2e_cli | AC11, AC6 |
| flow-blocks-channels_TC_013 | Microsoft's channel refusal is stored per connection and cleared by a later listing | P2 | e2e_cli | AC22, AC7 |
| flow-blocks-channels_TC_014 | Channel flows refuse automatic sending and bad channel fields, naming the field | P2 | e2e_cli | AC9 |
| flow-blocks-channels_TC_015 | Legacy channel entries keep matching at run time and stay in the watched set | P1 | e2e_cli | AC10 |

### flow-blocks-channels_TC_001 — Replying from the Inbox to a Teams channel post prepares a channel reply

**Preconditions**

- the real ui/ served on loopback against the project's mocked native bridge (no Microsoft tenant, no real sends)
- the connection allows chat_send and channel_send
- the Inbox holds a post from Engineering · #Release

1. open the Inbox and pick the channel post → the reading pane opens with a reply box
2. type a reply and submit it → the review opens ('Review before sending') and the prepared action is kind channel_reply for that post

- Verification: assert the review modal and the recorded action_prepare call (kind, sourceId); spec AC1
- Disposition: automate — run by verification

### flow-blocks-channels_TC_002 — Without the channel send permission the reply names that permission

**Preconditions**

- the real ui/ served on loopback against the project's mocked native bridge (no Microsoft tenant, no real sends)
- the connection allows chat_send only

1. reply to the channel post from the Inbox → no review opens; the error names ChannelMessage.Send, not chat send; the prepared kind is channel_reply

- Verification: assert the error text and the recorded action_prepare kind; spec AC1
- Disposition: automate — run by verification

### flow-blocks-channels_TC_003 — A channel name rule lists the channels it matches, says when none match and marks channels over the 20-channel cap

**Preconditions**

- the real ui/ served on loopback against the project's mocked native bridge (no Microsoft tenant, no real sends)
- channels are turned on; the catalog lists two teams with General, Release, Customer Support, partner-support and 22 bulk *-support channels

1. create a workflow on 'A message in a team channel' and add a name rule → the rule asks for teams
2. choose team Engineering, match 'Name ends with', type 'support' → the preview lists only Engineering's channels ending with support (case ignored), and those past the first 20 are marked 'left out: over the 20-channel limit'
3. change the text to 'zzz' → the preview says 'No channel matches yet'
4. set the text back, tick one exact pick and save → automation_save carries trigger.channels with the pick and trigger.channelPatterns [{teams:[team-eng], match: ends_with, text: support}]

- Verification: assert the preview list and markers and the saved payload; spec AC2, AC4
- Disposition: automate — run by verification

### flow-blocks-channels_TC_004 — The editor's refresh picks up a newly created channel at once

**Preconditions**

- the real ui/ served on loopback against the project's mocked native bridge (no Microsoft tenant, no real sends)
- channels are turned on; the next channel listing returns a new channel 'Escalations-support' in Engineering

1. open a channel workflow with an 'ends with support' rule on Engineering → the new channel is not listed
2. press Refresh list → sources_more {kind: channels} is called and the new channel appears in the pick list and in the rule's preview without reopening the editor

- Verification: assert the sources_more call and the redrawn list and preview; spec AC3
- Disposition: automate — run by verification

### flow-blocks-channels_TC_005 — With channel access refused the editor names what saving removes and saves the flow without them

**Preconditions**

- the real ui/ served on loopback against the project's mocked native bridge (no Microsoft tenant, no real sends)
- the connection records channels as refused
- a saved channel workflow has an exact pick, a name rule and read.channels

1. open the saved workflow → 'Channel flows can't run here' shows and names the pick and the name rule
2. save → automation_save has no trigger channels, no channelPatterns and no read.channels, keeps the name, prompt and other read items, and saves the flow off

- Verification: assert the notice text and the saved payload; spec AC7
- Disposition: automate — run by verification

### flow-blocks-channels_TC_006 — With channels never turned on the editor offers to turn them on

**Preconditions**

- the real ui/ served on loopback against the project's mocked native bridge (no Microsoft tenant, no real sends)
- the connection exists, did not enable channels and was not refused

1. create a workflow on 'A message in a team channel' → the channels section offers channel access ('Teams channels aren't turned on yet') and no refusal notice shows

- Verification: assert the offer and the absence of the refusal notice; spec AC7
- Disposition: automate — run by verification

### flow-blocks-channels_TC_007 — The run log names a conversation that was read only in part

**Preconditions**

- the real ui/ served on loopback against the project's mocked native bridge (no Microsoft tenant, no real sends)
- a stored run carries a readCuts entry (Teams chat cut at the message cap)

1. open Automations > Runs and expand that run → the detail shows a line written by Connect naming the conversation, the time it was read back to and 'message limit reached'

- Verification: assert the run detail text; spec AC6
- Disposition: automate — run by verification

### flow-blocks-channels_TC_008 — Editing a flow saved with legacy channel entries keeps those entries working

**Preconditions**

- the real ui/ served on loopback against the project's mocked native bridge (no Microsoft tenant, no real sends)
- a saved channel workflow has trigger.channels [{teamId, channelId} object, 'Engineering · #Release' full label]
- channels are turned on

1. open the saved workflow in the editor → each legacy entry shows as a channel or a saved name, never as '[object Object]'
2. save without changes → automation_save keeps both entries in a form native resolves: the object as team-eng:chan-design (or the object itself) and the label unchanged; no '[object Object]' entry

- Verification: assert the rendered rows and the saved trigger.channels; user decision CR-023 'keep old entries working', spec AC2 saved plain names
- Disposition: automate — run by verification

### flow-blocks-channels_TC_009 — Sync watches a name rule's matching channels and refreshes the catalog only when a selector needs it

**Preconditions**

- src-tauri builds; the Graph endpoint fake, the fake catalog and FakeRunner stand in for Microsoft 365 and Claude

1. run the native sync tests: watched set via rules with the 20 cap, catalog refresh past 1800 s only when needed, a rule with no catalog discovers and syncs in the same round, a failing team keeps its entries, a refresh adding a match queues one notification → every test passes

- Verification: cargo test over graph.rs sync with the Graph endpoint fake; spec AC2, AC3, Approach 3
- Disposition: automate — run by verification

### flow-blocks-channels_TC_010 — A channel trigger fires only on the channels its selector covers

**Preconditions**

- src-tauri builds; the Graph endpoint fake, the fake catalog and FakeRunner stand in for Microsoft 365 and Claude

1. run the native matching tests: rules-only trigger fires only on rule channels, case-ignoring match kinds, plain names resolved only when unique or within picked teams, empty selector covers all → every test passes

- Verification: cargo test over automations/rules.rs; spec AC2
- Disposition: automate — run by verification

### flow-blocks-channels_TC_011 — A flow reads chosen channels and chats in full over its period within the call and message caps

**Preconditions**

- src-tauri builds; the Graph endpoint fake, the fake catalog and FakeRunner stand in for Microsoft 365 and Claude

1. run the native read tests: 300 newest of 350 kept, 40 calls for 60 roots, older roots with new replies as context, chats and channels as one set, 8 pictures per run, refused channels read as their error → every test passes

- Verification: cargo test over automations/chats.rs and context.rs with the Graph endpoint fake; spec AC5
- Disposition: automate — run by verification

### flow-blocks-channels_TC_012 — A cut read stores a cut line and coverage records only what was shown

**Preconditions**

- src-tauri builds; the Graph endpoint fake, the fake catalog and FakeRunner stand in for Microsoft 365 and Claude

1. run the native cut tests: message cap, call limit, deadline, shared 60,000-character budget, and the read-cuts contract fixture from a real run → every test passes and the fixture is current

- Verification: cargo test over run.rs and context.rs; spec AC6
- Disposition: automate — run by verification

### flow-blocks-channels_TC_013 — Microsoft's channel refusal is stored per connection and cleared by a later listing

**Preconditions**

- src-tauri builds; the Graph endpoint fake, the fake catalog and FakeRunner stand in for Microsoft 365 and Claude

1. run the native refusal tests: refused listing stores the refusal, server error does not, a declined consent counts only when channels were requested, a later listing clears it → every test passes

- Verification: cargo test over graph.rs with the Graph endpoint fake; spec 'New data shapes' refusal
- Disposition: automate — run by verification

### flow-blocks-channels_TC_014 — Channel flows refuse automatic sending and bad channel fields, naming the field

**Preconditions**

- src-tauri builds; the Graph endpoint fake, the fake catalog and FakeRunner stand in for Microsoft 365 and Claude

1. run the native validation tests: auto_confident and sends beyond approval refused for channel flows, bad channelPatterns and read.channels refused by field → every test passes

- Verification: cargo test over automations/rules.rs validation; spec AC9
- Disposition: automate — run by verification

### flow-blocks-channels_TC_015 — Legacy channel entries keep matching at run time and stay in the watched set

**Preconditions**

- src-tauri builds; the Graph endpoint fake, the fake catalog and FakeRunner stand in for Microsoft 365 and Claude

1. run the native legacy tests: a {teamId, channelId} object and a 'Team · #Channel' title load, match posts and resolve through the catalog's team names into the watched set → every test passes

- Verification: cargo test legacy_channel_entries; user decision CR-023
- Disposition: automate — run by verification

