# Verification scenarios — reply-context-twin-automation

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| reply-context-twin-automation_TC_001 | The rule playbook picker lists auto, the pack playbooks, then plugin playbooks grouped by plugin | P1 | e2e_ui | AC9 |
| reply-context-twin-automation_TC_002 | A plugin playbook chosen on a rule saves as <plugin>:<slug> and stays selected after a reload | P1 | e2e_ui | AC9 |
| reply-context-twin-automation_TC_003 | The new rule dialog offers plugin playbooks by plugin and saves a plugin pin | P1 | e2e_ui | AC9 |
| reply-context-twin-automation_TC_004 | A stored pin the listing no longer holds stays selected and is labelled unavailable | P2 | e2e_ui |  |
| reply-context-twin-automation_TC_005 | A failing plugin playbooks read leaves the picker with auto and the pack playbooks | P2 | e2e_ui |  |
| reply-context-twin-automation_TC_006 | The Twin inspector lists new citations by source and title and old path citations as before | P1 | e2e_ui | AC10 |
| reply-context-twin-automation_TC_007 | The automation editor hides the vault and extra folders on a reply automation and shows them on one that neither replies nor posts | P1 | e2e_ui | AC3 |
| reply-context-twin-automation_TC_008 | Saving a reply automation keeps its hidden vault and folder settings | P2 | e2e_ui |  |
| reply-context-twin-automation_TC_009 | A Twin auto-reply in the real app with only the built-in layer on runs tool-free and sends as before | P1 | e2e_ui | AC1, AC3, AC13 |
| reply-context-twin-automation_TC_010 | The Twin holds when the Reply skill folder is unreadable, when no layer gives a voice, or when a pinned plugin layer times out | P2 | e2e_ui | AC4, AC5, AC6 |
| reply-context-twin-automation_TC_011 | A never-list phrase in a Twin auto-reply holds it; the phrase inside a longer word does not | P2 | e2e_ui | AC7 |
| reply-context-twin-automation_TC_012 | A reply automation runs tool-free with the voice layers and keeps 0.85 / one message / workflow | P1 | e2e_ui | AC2, AC3, AC13 |
| reply-context-twin-automation_TC_013 | Your messages examples are used only when the reply goes to that one person alone | P2 | e2e_ui | AC8 |
| reply-context-twin-automation_TC_014 | Approving a held Twin reply writes activity listing citations by source and title; switching it to reply-all holds it for a fresh draft | P2 | e2e_ui | AC10, AC8 |
| reply-context-twin-automation_TC_015 | The playbooks read serves plugin playbooks only from plugins with an on, non-private layer, at most 50 | P3 | e2e_ui | AC9 |

### reply-context-twin-automation_TC_001 — The rule playbook picker lists auto, the pack playbooks, then plugin playbooks grouped by plugin

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge
- Twin records loaded (rules, activity), the plugin playbooks read answers the plugin-playbooks contract fixture

1. open Automations > Communication Rules → the rules list shows, and the window asks the playbooks read with opened: true
2. look at the Playbook select of the Jordan Lee rule → options are auto, each pack playbook, then an optgroup per plugin (styler, notes) holding <plugin>:<slug> values

- Verification: spec item 6 / AC9: assert option values, optgroup labels and the recorded playbooks request
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_002 — A plugin playbook chosen on a rule saves as <plugin>:<slug> and stays selected after a reload

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge
- Twin records loaded (rules, activity), the plugin playbooks read answers the plugin-playbooks contract fixture

1. choose styler playbook 1 in the Jordan Lee rule's Playbook select → comm_rule_save is sent with playbook styler:styler-1
2. reload the window and open Communication Rules → the Jordan Lee rule's Playbook select shows styler:styler-1 selected

- Verification: AC9 round-trip: the recorded comm_rule_save payload and the selected option after reload
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_003 — The new rule dialog offers plugin playbooks by plugin and saves a plugin pin

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge
- Twin records loaded (rules, activity), the plugin playbooks read answers the plugin-playbooks contract fixture

1. open Add chat / channel rule → the dialog's Playbook select holds auto, the pack playbooks and the styler and notes groups
2. fill a 1:1 chat target, pick notes playbook 0 and add the rule → comm_rule_save is sent with playbook notes:notes-0

- Verification: AC9: dialog options and the recorded comm_rule_save payload
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_004 — A stored pin the listing no longer holds stays selected and is labelled unavailable

**Preconditions**

- the real ui/ served locally with the project's mocked native bridge
- Twin records loaded (rules, activity), the plugin playbooks read answers the plugin-playbooks contract fixture
- a rule stores the pin gone:old-one

1. open Communication Rules → the rule's Playbook select shows gone:old-one (unavailable) selected; nothing is lost

- Verification: inferred from view-automations.js playbookSelect: the option text and selected state
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_005 — A failing plugin playbooks read leaves the picker with auto and the pack playbooks

**Preconditions**

- the real ui/ with the mocked bridge
- the playbooks read fails

1. open Communication Rules → the rules list renders; the Playbook select offers auto and the pack playbooks, no plugin group; no page error

- Verification: inferred from automations-controller.js loadPlugins error path: option values and page errors
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_006 — The Twin inspector lists new citations by source and title and old path citations as before

**Preconditions**

- the real ui/ with the mocked bridge
- the inspect answer carries one {source,title} and one {path,excerpt} citation

1. open Automations and Inspect the Jordan Lee activity → the drawer's Knowledge & style excerpts show 'Q3 budget — Budget thread' and the old path with its quoted excerpt

- Verification: AC10 / spec item 8: drawer citation texts
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_007 — The automation editor hides the vault and extra folders on a reply automation and shows them on one that neither replies nor posts

**Preconditions**

- the real ui/ with the mocked bridge
- workflows: a reply-draft automation and a morning brief, both reading the vault and one extra folder

1. edit the reply-draft automation → the knowledge vault box is hidden and no 'Also reads 1 reference folder' hint shows
2. edit the morning brief → the knowledge vault box and the reference folder hint show

- Verification: AC3 editor part: visibility of data-read=knowledgeVault and the folder hint
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_008 — Saving a reply automation keeps its hidden vault and folder settings

**Preconditions**

- the real ui/ with the mocked bridge
- a reply-draft automation stores knowledgeVault true and one extra folder

1. edit the reply-draft automation and save it unchanged → automation_save carries read.knowledgeVault true and the extra folder

- Verification: inferred from the diff (hidden boxes stay in the form): the recorded automation_save payload
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_009 — A Twin auto-reply in the real app with only the built-in layer on runs tool-free and sends as before

**Preconditions**

- the native app, signed in, Twin armed, a rule in auto mode, only the built-in layer on

1. receive a direct 1:1 question that matches the rule → the Twin run has no folder mount and no twin/kbHits input, carries <voice>; the reply is sent with provenance.voice and {source,title} citations

- Verification: observe the run input and the activity record of a real Twin reply
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_010 — The Twin holds when the Reply skill folder is unreadable, when no layer gives a voice, or when a pinned plugin layer times out

**Preconditions**

- the native app, Twin armed, auto rule

1. make the built-in pack unreadable and receive a matching question → the reply is held with vault_unavailable
2. turn every layer off but defaults and receive a matching question → the reply is held
3. pin a plugin playbook whose layer times out → the reply is held

- Verification: observe Twin activity and approvals in the real app
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_011 — A never-list phrase in a Twin auto-reply holds it; the phrase inside a longer word does not

**Preconditions**

- the native app, Twin armed, a never-list phrase set

1. receive a question whose model reply contains the phrase → the auto-send is held with a riskFlags entry
2. receive one whose reply contains the phrase inside a longer word → it sends

- Verification: observe Twin activity riskFlags in the real app
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_012 — A reply automation runs tool-free with the voice layers and keeps 0.85 / one message / workflow

**Preconditions**

- the native app, an event reply automation with knowledge vault ticked

1. trigger it with a matching message → the run mounts nothing, its input carries <voice>/<facts>, the record carries citations and provenance.voice, the gate uses 0.85, one message, playbook_used workflow

- Verification: observe the automation run record in the real app
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_013 — Your messages examples are used only when the reply goes to that one person alone

**Preconditions**

- the native app, Your messages layer on

1. draft a reply-all to a mail with 3 recipients, a group chat reply and a channel post → provenance shows no examples
2. draft a 1:1 reply → examples are used

- Verification: observe provenance.voice of real drafts
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_014 — Approving a held Twin reply writes activity listing citations by source and title; switching it to reply-all holds it for a fresh draft

**Preconditions**

- the native app, a held Twin reply with new citations

1. Approve & send it → the activity record lists citations as source and title
2. on another held reply switch to Reply all and approve → it is held for a fresh draft

- Verification: observe the activity and approval records in the real app
- Disposition: automate — run by verification

### reply-context-twin-automation_TC_015 — The playbooks read serves plugin playbooks only from plugins with an on, non-private layer, at most 50

**Preconditions**

- the native app with two reply-context plugins installed, one with only private layers

1. open Communication Rules → only the plugin with an on, non-private layer is listed, entries capped at 50

- Verification: observe the picker against real installed plugins
- Disposition: automate — run by verification

