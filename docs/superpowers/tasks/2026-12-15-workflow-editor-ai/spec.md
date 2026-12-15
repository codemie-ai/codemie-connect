# Step pipeline editor with AI builder — Spec

**Story**: story.md (child 3 of docs/stories/2026-12-14-budget-request-flow/story.md; parent D1, D6, D7, D13 apply)
**Layout**: docs/stories/2026-12-14-budget-request-flow/mockup-options.html option B (`#q1-b`, `#q1-b-daily`)
**Size**: M (18/36)

## Intent

Setting up a flow like budget requests should take minutes: the user describes it in plain words, the editor lays it out as steps, and any instruction can be refined with AI help. The editor today is one long modal form (`ui/workspace/view-automations.js:1882`) that cannot edit outcomes or checks properly.

## Behavior

**Pipeline.** The editor shows a "Describe the flow" box with "✦ Build steps" above a vertical step pipeline: When → Match → Read → Check → Decide → Outcomes → Do. Each step card shows a one-line summary and expands to edit in place. Steps not in use are hidden; "+ Add step" offers Read, Check and Outcomes (Check and Outcomes only for mail triggers). Match holds senders, channels, keywords, subject-only, "Only when I'm in", mention-or-name and unanswered wait; When holds family, schedule and event. Decide holds the instructions (`auto-prompt`) and the Claude section. Without outcomes, Do holds every delivery as today (report, Today card, notify, vault, reply/post, sending). With outcomes, Do shows only Today card, notification and vault note, which native still delivers alongside outcomes (`rules.rs:878-887`); report and reply/post leave, and adding Outcomes clears `report`, reply mode and `postTarget` in the draft rather than hiding them.

**Form model.** Record fields keep the existing `auto-*` ids and the FormData round-trip through `editorDraft`/`draftFromAutomation`/`toAutomation`, so current node and browser assertions keep working. Editor-only state (steps added but still empty, the `unresolved` list, open suggestions, a Build generation counter) lives in a controller-held object passed through `editorCtx` (`automations-controller.js:281`), replaced on Build and cleared on Save. Outcomes get indexed inputs (`auto-outcome-<i>-name|when|reply|mention`) plus a hidden id the UI mints when an outcome is added. Every Build or Help result carries the generation it was started with and is dropped when that generation or the dialog no longer matches; the pipeline is read-only while Build runs. A Help suggestion is keyed by field id and outcome id and discarded on rebuild. `errorTarget` (`view-automations.js:1687`) maps `outcomes.<i>` errors (prefix match) to that outcome's card and `checks` to the Check card.

**Outcomes editable.** Each outcome card edits name, "When it applies", reply instruction and an @mention picked from the known people list returned by `automation_describe` (see below). Send mode shows only "Ask me"; "Send automatically" is visible but disabled. Checks become a step card listing `list_checks` results as toggles (replaces `checksSection`). A builder-filled sender or mention always shows its address beside the name.

**Build steps.** Sends the description to `automation_describe`; on success the returned draft fills the form (unsaved). Fields listed as unresolved are empty, highlighted, and show the hint (e.g. "Description said: Olga from finance"). On failure or invalid output the form is untouched and an inline error reads "Couldn't build the steps" with the reason. A spinner shows while running; Build is disabled meanwhile.

**Help me write.** "✦ Help me write" beside Decide instructions, each outcome's "When it applies" and reply instruction calls `automation_help_write`; the suggestion appears beside the user's text with Accept / Keep mine. Nothing is replaced without Accept; Keep mine dismisses. Failure shows an inline message and leaves the text. Each Help button is disabled while its run is in flight, and at most one Help run per editor runs at a time. A Decide-prompt suggestion stays within 4,000 characters (schema `maxLength`), so Accept never causes a Save error.

**Claude route.** Before Build or Help, a `needs_choice` answer is handled with `ensureClaudeChoice` (`automations-controller.js:204`), as Run now does.

**Off on create.** A workflow created in the editor (including from Describe or a template) saves with `enabled: false`; editing keeps the record's state. Today `newAutomationDraft` starts on (`view-automations.js:1434`, `rules.rs:336`). Today-card placement is added only in Save (`engine.rs:765-786`); Toggle never adds it (`engine.rs:832-846`). The rule (add unless present, removed by the user while delivery stayed on, or the layout is full) moves into one function that Save and Toggle both call when `enabled` goes from false to true with Today delivery on, so turning a new workflow on adds its card and a Duplicate copy that stays off adds nothing.

## Native operations

Two synchronous, tool-free read-style ops answered in `Core::request` before the mutation lock, following `ai_test` (`workspace/ai.rs:286`) and `skill_learn_voice` (`twin/digest.rs:3218`): route → `RunSpec` (schema constant in `prompts.rs`, `folder: None`, `cap_usd: None`) → `runner.run` → `record_ai_run` → parse. They never mutate. All user text and record-derived context enters the prompt through `sanitize_*` under `QUARANTINE_RULE`. Timeouts: `DESCRIBE_TIMEOUT` about 120 s, `HELP_WRITE_TIMEOUT` about 60 s; a run continues after the dialog closes and its result is discarded. The Tauri command path keeps the caller check first and stays inside `app_page_only`; contract fixtures are regenerated.

```
automation_describe  { description, checks: [{plugin,id,label}], chats: [id], current?: Automation }
  -> { automation: Automation, unresolved: [{ field, index?, part?, hint }], people: [{name,address}] }
automation_help_write { kind: "prompt"|"outcomeWhen"|"replyInstruction", text, context: { name, trigger, outcomeName? } }
  -> { text }
```

**Known lists.** Known people come from one native function over the active workspace's connection, lifted from echo_read's `people()` (`plugins/services/echo_read.rs:182-221`) and extended with to/cc and event attendees. It applies the same filters as `skill_learn_voice` (not deleted, `record_selected`, `source_permitted`, `source_available`, `digest.rs:3239-3256`) inside a scoped `repo()` block never held across an await; the 200 cap applies after filtering. With no connection the lists are empty and every named person is unresolved, with no `needs_login` error. The same people list is returned as `people` for the mention picker. Chats and checks are not derived natively: the editor sends its chat ids (from `namedChats`) and its `list_checks` result, and the op checks against them.

**Grounding.** A known person is matched by address. A display name alone never resolves to an address when two people share it, nor when its only address was seen only as an inbound sender; such a name is unresolved with a hint listing the candidates. Every other sender, mention, chat or check not in the lists is cleared and reported in `unresolved`. `unresolved[].field` uses native's error field names, with an optional `index` and `part` (`{field:"outcomes", index:1, part:"mention"}`). Outcomes and checks on a non-mail trigger are cleared and reported in `unresolved`, the same rule as the add-step menu.

**Subset schema.** The builder schema covers only the editable subset: name, trigger, read without `extraRefDirs`, prompt, deliver, outcomes, checks. Native lays that subset over the other fields of `current` (profile, cost cap, reference folders, template, category, catchUp, id, enabled), or over the `newAutomationDraft` defaults when creating, forcing `enabled: false` for a new draft. A test asserts every builder-schema property is a key of a serialized `Automation`.

**Dry check.** The merged draft goes through `normalize` and then `validate_tolerating(a, fields)`. That function skips only the slots listed in `unresolved` and keeps checking every other rule. `validate` becomes `validate_tolerating(a, &[])`. The four `invalid_at("outcomes", …)` sites name their error `outcomes.<i>`. This changes error field names, not rules, so the no-change-to-validate-rules non-goal still holds. Any error that is not tolerated is `InvalidOutput`.

## Acceptance criteria

- AC1: The editor shows "Describe the flow" above a step pipeline (When → Match → Read → Check → Decide → Outcomes → Do). Only steps in use show, and "+ Add step" adds Read, Check and Outcomes. (story AC1)
- AC2: Building the budget-flow description fills trigger, subject-only "budget", "I'm in To", reads, the check, three outcomes with conditions, reply instructions and the @mention; nothing is saved until Save. (story AC2)
- AC3: A person, sender, chat or check not in the known lists, or a name shared by several people, is left empty and highlighted with a hint naming what the description said. No address is invented. (story AC3)
- AC4: Help me write on Decide instructions, outcome "When it applies" and reply instruction offers a suggestion beside the text with Accept / Keep mine; text changes only on Accept. (story AC4)
- AC5: A Weekdays 09:00 → read chats → Today card workflow shows only When, Read and Do, and saves the same record shape as today. (story AC5)
- AC6: A workflow created in the editor saves switched off; an edited workflow keeps its state; turning a new Today workflow on adds its card. (story AC6)
- AC7: Invalid output or a failed run leaves the form unchanged and shows "Couldn't build the steps" with the reason. (story AC7)
- AC8: Outcome name, condition, reply instruction and mention are editable, and send mode offers only "Ask me". An `outcomes.<i>` error focuses that outcome's card, and a checks error focuses the Check card.
- AC9: Both new ops are tool-free, never mutate, are covered by `FakeRunner` tests, and have contract fixtures. Build never changes profile, cost cap, reference folders or template.

## Non-goals

- Multi-turn chat builder and Claude-facing API. (story NG1)
- Testing a workflow on the last 7 days. (story NG2)
- A people/contacts store or Graph contacts sync; resolution uses existing synced records only.
- "Send automatically" for outcomes.
- Changing the `Automation` record shape or the save/validate rules (error field names `outcomes.<i>` are not a rule change).
- Help me write on fields other than the three named (name, keywords, check names).
- Cancelling a Build or Help run per request.

## Decisions

- D1: Inherited from the parent: D1, D6, D7, D13.
- Do step after Outcomes, holding only Today/notify/vault when outcomes exist, over hiding Do for outcome workflows — user, answers AR-4
- `auto-*` ids and FormData for record fields, editor-only state in a controller object via `editorCtx`, over a full JS state model — user, answers AR-5
- Two sync read-style ops over queued `ai_jobs` — user
- Names/addresses only from known lists, else empty with an unresolved hint — user
- New workflows save off, existing keep state — user
- Today-card rule in one function called by Save and Toggle over Save-only — user, answers AR-6
- Prompt stays required for all workflows; Describe fills it — user
- Help me write on prompt, outcome condition and reply instruction with Accept / Keep mine — user
- Outcomes editable with only "Ask me" send mode — user
- Indexed outcome errors plus `validate_tolerating` over placeholder values in a copy — user, answers AR-3
- Route both ops through `Purpose::Automation` over adding a new Purpose
- Known people from one filtered native function shared with the mention picker over a new record scan — answers AR-1
- Chat ids and checks sent by the editor over native copies of `namedChats` and a plugin lookup — answers AR-1
- Builder returns the editable subset laid over `current` over returning and replacing a whole Automation — answers AR-2
- A known person matched by address, and an ambiguous name left unresolved, over matching by display name — answers AR-7
- Suggestion shown as plain text beside the original over a word diff

## Open risks

- Whether outcomes and checks should require a mail trigger in `validate`. Today the rule lives only in the add-step menu and the describe op.
- Whether `resolve_pack_with_home` narrows reference folders is unchecked; the subset schema keeps the builder away from them.
- Whether `prompts::schema` can express Trigger's tagged enum; settle with one `FakeRunner` test and one live run.
- Known-people gathering time and prompt size on a large mailbox. The cap applies after filtering.
- Builder quality on the budget flow is verified only by a hand-run `live_*` test.
