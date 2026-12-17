# Lens: intent

## What I looked at

- Story: `docs/stories/2026-12-17-reusable-flow-blocks/story.md` (AC1-AC23, NG1-NG5, D1-D9), profile `story`, all four parts.
- Technical analysis (facts layer): `docs/stories/2026-12-17-reusable-flow-blocks/technical-analysis.md`.
- Related documents for Part D: `docs/stories/2026-12-14-budget-request-flow/story.md` (previous story on this branch, Approved: D4, D12, D14, D15, NG2, NG5), `docs/superpowers/specs/2026-12-11-flows-design.md` (ideas source, "Status: design, awaiting approval").
- Concepts and DCAR method references.
- Code checked against the facts layer: `src-tauri/src/workspace/inbox.rs:340-497` (lane precedence, decision `lane`/`waitingSince`/`lifecycle`, `attention_count`), `ui/workspace/view-automations.js:100-215` (WORKFLOW_TEMPLATES and v1 TEMPLATES, SLA watchdog), `src-tauri/src/workspace/automations/rules.rs:401-403,1166-1288` (`fired_conversation` cooldown, a new message re-runs after cooldown), quiet-hours references (`twin/rules.rs:193`, `automations/run.rs:3816`).

## Errors in the analysis

- Section 2, C13 lists `morning-brief` (08:45) among the templates in `view-automations.js:105-230` as if Workflows offered it. It is a v1 template "Kept for the status smoke and old links; Workflows shows the six above" (`view-automations.js:177`). That matters for AC20: the new "Morning briefing" would sit beside the offered `09:00 Daily plan & prep`, and beside a v1 template with almost the same name.
- C9 names `unansweredMins` only as a related value. It leaves out the purpose that value already serves: the `sla-watchdog` template (`view-automations.js:149-157`, "When a critical message waits 30 minutes for your answer") is a response-time limit the product already has. See REU-3.
- C8 lists `fired_conversation` as bookkeeping only. It does not name the decision behind it: the previous story's D14 says a new message in an already-answered thread re-runs the workflow once the 600 s cooldown has passed (`rules.rs:1166-1170,1286`). Tracked items rest on that behaviour. See PUR-1.

## Findings

### PUR-1 | The story does not say whether a new message in a tracked item re-runs the flow's Decide and outcome reply
- Anchor: Acceptance Criteria, AC1 / AC2 / AC23
- Evidence: AC1 "a new message in it updates the same item instead of adding another"; previous story D14 "A new message arrives in a thread the workflow already answered → the workflow runs again on that new message"; `rules.rs:1166-1170` (cooldown is per conversation, 600 s); AC23 only covers flows with no reply, report or Claude step.
- Established by: read (story, previous story D14, rules.rs); inferred for the run count
- Consequence: on the Budget requests template (AC21), each later message in the thread starts another Claude Decide run in the single background slot and can hold another reply for approval. That includes the operator's "budget set" (which AC2 uses as a closing phrase) and the requester's "thanks". The item moves to "set" while a new "ask for missing details" draft waits in approvals. Requesters and the user both see this.
- Status: on paper
- Cost now: document edit
- Minimal change: add one line to AC2: "a message that only moves a tracked item's stage (a reply from the operator or our side, a closing phrase, an acknowledgement) starts no outcome run; the flow decides again only when the item returns to a needs-us stage."

### PUR-2 | The response limit does not say when its clock starts, and meaning matching can be hours late
- Anchor: AC7, AC14
- Evidence: AC7 "a flow with a response limit (for example 4 working hours) ... counting working hours only"; AC14 "when the cap is reached, the remaining messages wait for the next hour"; the analysis's worked example has budget mail "detected by meaning".
- Established by: inferred from AC7 + AC14
- Consequence: if the clock starts at the match, a message held by the hourly cap gets its full limit late, so the client actually waits longer than the limit says. If it starts at arrival, the item can show up already amber or "Overdue", and the 30-minute notification (AC8) never fires. Either way the chip is wrong for the user who relies on it.
- Status: on paper
- Cost now: document edit
- Minimal change: add to AC7: "the limit counts from the message's arrival; an item matched late shows its true remaining time, and if it is already under 30 minutes the near-limit notification goes out at the match."

### PUR-3 | "Every post and reply ... within a stated cap" does not state the cap or what happens when a run hits it
- Anchor: AC11 (read by AC15 and AC19)
- Evidence: AC11 "reads every post and reply in that period ... within a stated cap per run"; analysis C5 (sync keeps 25 roots / 25 replies, `graph.rs:35`); AC22 "nothing fails silently" covers consent only.
- Established by: read
- Consequence: the criterion can be met while its own claim fails (ground d/c). A busy support channel is cut at the cap, and the relevant-only digest and the briefing's sections then look complete while missing posts. The user cannot tell the digest is partial.
- Status: on paper
- Cost now: document edit
- Minimal change: state the cap in AC11 (posts per run) and add: "when the cap is reached, the digest names each channel that was cut and the time it was read back to."

### PUR-4 | Replying in a channel needs a consent the story never mentions
- Anchor: AC12, AC22
- Evidence: analysis C1: `channel_reply` needs the `channel_send` capability (`ChannelMessage.Send`, `graph.rs:64`); the browser fake knows only `chat_reply`/`mail_reply` permissions (`workspace-e2e.mjs:476`); AC22 covers refused read access only.
- Established by: read (analysis)
- Consequence: abnormal case. A user who granted only chat send gets a refused post instead of today's wrong-kind failure, and no criterion says the Inbox asks for the consent.
- Status: on paper
- Cost now: document edit
- Minimal change: add to AC12: "without channel-send consent, the reply box asks for it before sending; nothing is lost from the typed reply."

### PUR-5 | AC20 does not say whether the four new templates replace or join the six offered today
- Anchor: AC20
- Evidence: AC20 "four templates are offered — Budget requests, Client support channels, Relevant-only channels, Morning briefing"; `view-automations.js:103-175` offers `09:00 Daily plan & prep`, `SLA watchdog`, `Daily chats digest` and others; v1 `Morning brief` is kept at `view-automations.js:180`.
- Established by: read
- Consequence: if they are added, the list shows two daily briefings (09:00 Daily plan and 08:00 Morning briefing) and two response-time watchers (SLA watchdog and Client support channels) built on different mechanisms (REU-3), and users have to guess which one to pick. If they replace, users of the removed templates lose them with no word in the story.
- Status: on paper
- Cost now: document edit
- Minimal change: add to AC20: "offered beside / instead of" the existing templates, naming any that are retired.

### PUR-6 | The reusable instruction pack (analysis C12) has neither a criterion nor a non-goal
- Anchor: Acceptance Criteria / Out of Scope
- Evidence: analysis Original Context "C12 reusable instruction packs for field checks"; AC21 has field checks written in the template only; NG1-NG5 do not mention it.
- Established by: read
- Consequence: ground (e). "Any user can build ... flows" from blocks, but each flow's field checks are rewritten per workflow. Whether C12 was dropped or forgotten cannot be told from the story.
- Status: on paper
- Cost now: document edit
- Minimal change: either an NG line "shared instruction packs across workflows (checks are written per workflow)" or a criterion for them.

### REU-1 | A tracked stage is a second user-settable state per conversation, beside the Inbox decision; the two manual controls disagree
- Anchor: AC5, AC6, AC4, AC8, AC17
- Evidence: `inbox.rs:355-368` (decision `lane == "waiting"`, `waitingSince`, "You moved it here"), `inbox.rs:456-457` (decision `lifecycle`); AC5 "moves it to another stage or marks it done by hand, then that choice wins ... until a new message arrives"; AC6 "the manual override wins, then tracked stages"; AC6 "menu-bar count includes tracked items that need the user"; AC17 the task closes only when the tracked item reaches done.
- Established by: read (code and story); inferred for the conflict
- Classification: Parallel. Both decisions and tracked stages hold "needs me / waiting / done" for one thread, and each has its own manual move with a different expiry rule. A user now has to know that dragging a row to Waiting in the Inbox is not "moving the stage".
- Consequence: the user moves a tracked row to Waiting in the Inbox. The lane shows Waiting (AC6), but the stage stays "needs us", so Today's Tracked section still lists it (AC4), the menu-bar count still includes it (AC6), the overdue notification still fires (AC8), and the linked task stays open (AC17). The same happens with Inbox "done".
- What joining would take: treat an Inbox move on a tracked row as the AC5 stage move (Waiting → waiting stage, Done → done), so there is one manual control.
- Status: on paper
- Cost now: document edit
- Minimal change: add to AC5: "moving a tracked item's Inbox row (Waiting, Done, back to Needs reply) is this manual stage move", and drop the separate precedence in AC6 for tracked rows.

### REU-2 | Matching by meaning is a second semantic classifier beside Communication Rules' topic check, which NG5 keeps
- Anchor: AC14, AC15, NG5, D5
- Evidence: analysis C3/C6 (`twin/rules.rs:74` `SmartTopic`, `twin/engine.rs:2641`, Haiku, `{relevant, reason}`, one call per message, no cache); analysis Risk "a second classifier in workflows would be a parallel mechanism for the same purpose"; NG5 "Changing Communication Rules' own topic check".
- Established by: read (analysis)
- Classification: Parallel. Same purpose (is this message about what I care about), two prompts, two schemas, two cost controls (batched, cached and capped versus per message and uncached). The new one offers examples, batching and the hourly cap, which the old one lacks. Joining would mean the topic check calling the new batched matcher with the topics as its description. The old concept is left half-used. Its consequence is decided in DEC-1.
- Status: on paper
- Cost now: document edit
- Minimal change: see DEC-1.

### REU-3 | The working-hours response limit sits beside the existing wall-clock "unanswered" trigger and SLA watchdog, and nothing says what happens to them
- Anchor: AC7-AC9, Context bullet 2
- Evidence: `view-automations.js:149-157` (`sla-watchdog`, `unansweredMins: 30`, critical only); analysis C9 (`unansweredMins` 5-720 wall-clock, `rules.rs:860`); `engine.rs:483` "answered" means `isMine` only; the story's Context names the gap but no AC or NG decides the old one.
- Established by: read
- Classification: Parallel. After the change there are two meanings of "waited too long": wall-clock and isMine-only (the trigger), or working hours and the our-side list (tracked). A user who sets "30 minutes" in one and "4 working hours" in the other has to know which one a given flow uses.
- Consequence: the SLA watchdog keeps firing at night and on weekends, and on threads a colleague on the our-side list already answered. Tracked flows on the same conversations notify on different clocks. Both notify the same user.
- Status: on paper
- Cost now: document edit
- Minimal change: add a decision line: the `unansweredMins` trigger either counts working hours and the our-side list when the flow tracks, or stays as it is (with the reason), and the SLA watchdog template is rebuilt on a response limit or kept as a named alternative.

### REU-4 | Working hours become a third time window beside quiet hours and the hard-coded Mon-Fri slots
- Anchor: D7, AC8, Context bullet 2
- Evidence: Context "weekdays are hard-coded in two places"; analysis C9 (`slots.rs:18` Mon-Fri constants; `twin/rules.rs:193` `quiet_hours` suppresses notifications, `run.rs:3816`); AC8 "none outside working hours".
- Established by: read
- Classification: Overlapping. Quiet hours already decide when notifications are silent. Working hours now decide it too for tracked items. The story names the hard-coded weekdays as a problem but no criterion moves them onto the new setting.
- Consequence: a user who sets working hours to Sun-Thu still gets Mon-Fri free slots. A user with quiet hours 18:00-08:00 and working hours 09:00-19:00 cannot tell which one wins for the 18:30 overdue notification.
- Status: on paper
- Cost now: document edit
- Minimal change: add to D7: "free slots use it; a notification inside working hours but in quiet hours follows quiet hours" (or the opposite, stated).

### REU-5 | Knowledge folders become a further vault selection; the story does not say what happens to the workflow knowledge vault already stored
- Anchor: AC18
- Evidence: analysis C2 (`run.rs:1256-1300` `read.knowledgeVault` mounts one Twin skill pack; Meetings has its own `default_knowledge_vault`; analysis Risk "three separate vault selections"); AC18 "without a separate vault setting".
- Established by: read (analysis)
- Classification: Parallel, unless `knowledgeVault` is retired. AC18 can be read as replacing it for workflows, but neither a criterion nor a decision says so, and saved workflows carry `read.knowledgeVault`.
- Consequence: the editor offers both "Knowledge" and the old vault read, or saved workflows silently lose their folder. Meetings keeps a third choice.
- Status: on paper
- Cost now: document edit (stored-data migration later, once saved workflows carry both fields)
- Minimal change: add to AC18: "an existing workflow's knowledge vault becomes the matching Knowledge folder pick, and the separate vault read is no longer offered."

### DEC-1 | NG5 keeps the old topic check beside the new matcher, with no reason and no owned follow-up
- Anchor: Out of Scope, NG5 (and NG2)
- Evidence: NG5 states no reason. NG2 defers the merge of Workflows and Communication Rules to "the full Flows redesign", which the previous story's D15 left "parked" and which has no owner. See REU-2.
- Established by: read
- Consequence: the change adds a second classifier with its own cache, batching and cap, plus the flows and templates that depend on it. Folding the topic check in later then means converting the stored `topics` rules and replaying their cases, which is the price the flows spec itself names (`flows-design.md:186`). Waiting makes that dearer, so per the method the verdict is Reconsider.
- Status: on paper
- Cost now: document edit
- Minimal change: give NG5 a reason and an owner, or narrow it to "Communication Rules' auto-reply mode is unchanged; its topic check calls the new meaning matcher with its topics as the description."

### DEC-2 | D9 keeps the auto-send paths, but the "workflow wins over a rule" precedence (previous D15) covers mail only, while this story brings workflows to channels and chats
- Anchor: Decisions D9; NG3
- Evidence: D9 "Existing auto-send paths ... are left as they are"; previous story D15 "When a Communication Rule and a workflow with outcomes match the same mail, the workflow's outcome wins"; AC9-AC12 and AC2 ("when the user replies").
- Established by: read; inferred for the channel case
- Consequence: on a client support channel that also has a Communication Rule in Auto mode, the rule posts as the user. AC2 then counts that as the user's reply and moves the tracked item to waiting, with no approval and no Needs reply row. That is the "no automatic approval" outcome the requester ruled out, reached through a path the PO kept.
- Status: on paper
- Cost now: document edit
- Minimal change: extend D15's precedence to channel and chat posts, e.g. add to D9: "a conversation tracked by a flow is skipped by Communication Rules' auto mode".

## Decision register

| Decision | Who | Reason | Holds? | Makes dearer later | Verdict | If changed: touches |
|---|---|---|---|---|---|---|
| D1 one fixed lifecycle, per-flow labels and transitions | user | general enough for request and channel flows | yes; differs from the spec's up-to-8 states | no | Sound | tracked-item record, AC2 |
| D2 relevant-only → scheduled link-first digest, optional Inbox FYI and tracking | user | — | yes | no | Sound | AC15, AC16 |
| D3 Inbox badge, lane by stage, Tracked filter, Today section | user | — | partly: second manual control (REU-1) | yes, a second user-set state with its own consumers (count, Today, tasks) | Acceptable, with a risk (REU-1) | inbox.rs lane precedence, parity fixture, AC4-AC6 |
| D4 chip, amber, overdue, two notifications | user | — | clock start unstated (PUR-2) | no | Sound | AC7, AC8 |
| D5 regex first-class; meaning optional, cheapest model, batched, capped | user | keep matching cheap | yes for cost; adds a parallel classifier (REU-2) | see DEC-1 | Sound (cost); see DEC-1 for the parallel | AC13, AC14 |
| D6 state and tasks in Connect; Todoist optional | user | — | yes | no | Sound | tasks.rs |
| D7 one workspace working-hours setting, per-flow override | PO | one place to change; matches Settings time zone | partly: quiet hours and slots.rs constants stay (REU-4) | a third time window | Acceptable, with a risk (REU-4) | Settings, slots.rs, notification gate |
| D8 our-side list per flow, optional shared list | PO | different flows have different teams | yes | no | Sound | AC2 |
| D9 auto-send paths kept | PO | "no automatic approval" means approving requests | the reason holds; channel precedence missing (DEC-2) | no new consumer of auto_confident | Acceptable, with a risk (DEC-2) | twin/engine.rs send gate |
| NG1 CodeMie check plugin and Todoist out | user | separate marketplace item / optional plugin | yes | no | Sound | — |
| NG2 full Flows redesign out | user | approach A | yes; follow-up parked, no owner | yes, via REU-2 and DEC-1 | Acceptable, with a risk (no owned follow-up) | flows-design spec |
| NG3 no automatic sending from outcomes or tracked items | user | no auto-approval | yes | no; per-outcome send setting (prev. D12) stays unused | Sound | — |
| NG4 multi-turn chat builder out | user | — | yes | no | Sound | — |
| NG5 Comm Rules topic check unchanged | — (no reason) | none stated | no (DEC-1) | yes | Reconsider | twin/engine.rs:2641, twin/triage.rs:1043 |
| Recovered: re-run on each new message in an answered thread (prev. D14, `rules.rs:1166`) | user (prev. story) | Decide sees the earlier outcome | not for tracked threads (PUR-1) | — | Acceptable, with a risk (PUR-1) | rules.rs, engine.rs |
| Recovered: one Inbox lane per item, badges added beside it | code | existing projection and parity | yes | no | Sound | inbox.rs, selectors.js |
| Recovered: background Claude work serialized to one (`repository.rs:1845`) | code | protects interactive drafts | yes; AC14's "below drafts" relies on it | no | Sound | repository.rs |
| Recovered: `unansweredMins` wall-clock / isMine-only kept | nobody | none | no (REU-3) | yes, a second response-time meaning | Acceptable, with a risk (REU-3; no follow-up) | rules.rs:860, sla-watchdog template |

## Facets

| Facet | Criteria | Behaviour described | First step lost | Verdict |
|---|---|---|---|---|
| What the system holds for this purpose after the change | none explicit | per-conversation state: Inbox decisions + tracked stage + task status; semantic matching: 2; "waited too long": 2; time windows: 3; knowledge selections: 3-4; briefing templates: 2-3 | each old mechanism stays with no word on it | partly (REU-1..5, PUR-5) |
| Follow a request through stages | AC1, AC2, AC5, AC6, AC21 | one item per conversation, event-driven moves, manual override | abnormal: a later message re-runs Decide (PUR-1); an Inbox move does not move the stage (REU-1); how "thanks" is recognised at no AI cost is not stated | partly |
| Response time in working hours | AC7, AC8, AC9 | chip, amber, overdue, two notifications | clock start under the meaning cap (PUR-2); old SLA trigger beside it (REU-3); AC8's "none outside working hours" mostly holds by construction (ground f) | partly |
| Watch channels by pattern and read them in full | AC10, AC11, AC22 | pattern sync, catalog refresh, Graph read over a period | cap unstated and silent when hit (PUR-3) | partly |
| Reply in a channel from the Inbox | AC12 | channel_reply | missing channel-send consent (PUR-4) | partly |
| Cheap matching | AC13, AC14, AC23 | regex free; meaning batched and capped | AC14's "below the user's own drafts" holds by construction (ground f); AC23 does not cover flows with outcomes (PUR-1) | solved on paper |
| Relevant-only | AC15, AC16 | keep matches; link-first digest; optional FYI and tracking | a parallel classifier (REU-2) | solved on paper |
| Tasks from outcomes | AC17 | create linked task; close it at done; dedupe per conversation | an Inbox Done does not close it (REU-1) | partly |
| Workflows read Knowledge folders | AC18 | pick plugin folders | the old vault read is left undecided (REU-5) | partly |
| Composed briefing | AC19 | sections, first claim wins, since last | — | solved on paper |
| Any user can build such flows | AC20, Describe | four templates, builder shapes | offered beside or instead of today's templates unstated (PUR-5); no shared instruction packs (PUR-6) | partly |
| No automatic approval | AC21, NG3, D9 | outcomes held; auto paths kept | a channel auto-rule can answer a tracked thread (DEC-2) | partly |

## Documents against documents

- **Absence, story vs previous story D14**: the previous story re-runs a workflow on each new message in an answered thread. This story does not say what tracking does to that. If D14 governs tracked threads, every stage-moving message costs a Claude run and may hold a reply. If tracking overrides it, D14 is narrowed without a word. See PUR-1.
- **Absence, story vs previous story D15**: D15 sets "the workflow's outcome wins" for mail only. This story adds channel and chat flows but no precedence for them. See DEC-2.
- **Convergence, previous story NG2/NG5**: those non-goals named exactly this story's blocks as "next story" (our-side list, name patterns, working hours, Inbox marks, channel-reply fix, meaning matching). Covered.
- **Divergence, previous story D4/D12 vs NG3**: per-outcome send settings were stored "so a later story can automate trusted ones". NG3 now excludes automatic sending from outcomes. These do not contradict each other, but the stored setting stays unused and nobody owns the later story.
- **Divergence, story vs flows spec (Track)**: in the spec, transitions are fixed ("their reply → back to the first state; answeredBy reply → done", up to 8 states). In the story they are per flow over one fixed lifecycle (D1, user). The story is later and the user decided it, so it governs.
- **Absence, story vs flows spec (Mark)**: the spec says "a mark lifts an item past the automated-sender and channel filtering". AC6 orders "manual → tracked → today's rules", but today's first rule is "automated address → Low" (`inbox.rs:353`). The story does not say whether a tracked item from an automated sender leaves Low. If the spec is right, it shows in Needs reply. If not, it sits in Low while AC6 counts it in the menu bar.
- **Divergence, notifications**: the spec notifies only near the limit. The story also notifies at overdue (D4, user). The story governs.
- **Superseded document not marked**: the flows spec is still "design, awaiting approval" and its Track, Mark and Meaning sections are now realised in a different shape here (no `item_mark`, no `answeredBy[]`, Communication Rules not a preset). A later reader may take the spec's shapes as the plan. A note in the spec pointing to this story would close it.
- **Absence, analysis vs story**: analysis C12 (reusable instruction packs) has no criterion and no non-goal. See PUR-6.

## Passed on

- How tracked items are stored and how lane precedence is cut in `inbox.rs` / `selectors.js` / the parity fixture: `arch-lens-design`.
- Graph load of full-period channel reads, catalog refresh frequency, and the meaning batch's share of the one background Claude slot: `arch-lens-runtime`.
- The scheduler that fires the 30-minute and overdue notifications across restarts and sleep: `arch-lens-runtime`.
- Trust boundary of channel text and link previews fed to the meaning classifier and the digest: `arch-lens-runtime`.

## Not verified

- How AC2 recognises a "short acknowledgement" at no AI cost (a phrase list or a model call). The story does not say, and the answer decides whether AC23 holds.
- Whether Graph's channel messages and replies endpoints can be filtered by time for AC11, or whether a full-period read means paging from newest. Deciding this needs a measured read of a busy channel against the cap.
- Whether the hourly meaning cap keeps up with the matched volume. Deciding this needs a day's count of filter-passing messages per flow.
