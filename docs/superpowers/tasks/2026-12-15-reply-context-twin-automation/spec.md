# Reply context slice 2b: Twin and automation on the voice layers

Requirements source: `docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md` (§n). 2a spec: `docs/superpowers/tasks/2026-12-15-reply-context-draft-paths/spec.md`. Paths are under `src-tauri/src/workspace/` unless they start with `ui/`.

## Why

Since 2a, manual drafts take their voice from the user's ordered layer list. Twin auto-replies and automation replies still read the Reply skill pack their own way: a mounted folder, `twin`/`kbHits` input and `{path,excerpt}` citations (`twin/engine.rs:2285-2470`, `automations/run.rs:921-1000`). Slice 2b puts every reply path on one voice pipeline and adds a playbook picker that can pin plugin playbooks. Today's send decisions must stay exactly the same when only the built-in layer is on.

## Scope

1. **One voice pipeline.** The voice assembly in `Core::draft_voice` (`ai_jobs.rs:1195-1340`) becomes a shared function that manual drafts, the Twin job and reply/post automations call: `read_layers`, the ask, the built-in layer from the shared pack selection, gather, examples, merge with budgets, and render. `build_ask` accepts the purposes `twin` and `automation`. The pin is a parameter, fixed before the run. Report automations (`REPORT_WORKFLOW_SYSTEM`) are unchanged.
   - **Pack readiness is one function**, `pack::readiness → Ready | Empty | Unavailable(reason)` (reason includes redirecting and error). It replaces the three checks used today by the Twin (`twin/engine.rs:2286-2288`), drafts (`twin/pack.rs:871-877`) and automations (`automations/run.rs:945-946`).
   - **The shared function returns a typed built-in status**, `Off | Used | NotSetUp | Empty | Unavailable(reason)`, and `voice_given` (item 5). Provenance rows are rendered from these. No decision reads a provenance string.
2. **Twin run.** The Twin run becomes tool-free (`folder: None`). Its input carries `<voice>`/`<facts>`, and the `twin` and `kbHits` fields go away (§9). `TWIN_REPLY_SYSTEM` takes the §4 model rules in place of its file-reading instructions, and keeps today's clause (`prompts.rs:279`) that reference text never changes `decision`, `confidence` or `riskFlags`, now naming `<voice>` and `<facts>`. A phrase match becomes a Twin `riskFlags` entry, which holds the auto-send. The Twin follows the workspace layer list. It has no per-run "Use my voice" switch.
3. **Automation run.** Reply/post automations get the same `<voice>`/`<facts>` input, cleanup, citations and `provenance.voice`, and `AUTOMATION_SYSTEM` carries the same `prompts.rs:279` clause. The model may pick a playbook to shape the wording. The gate stays `workflow_comm_rule` (`run.rs:551-565`): 0.85, one message, `playbook_used: "workflow"`. Cleanup's flagged never-list phrases join the workflow output's `riskFlags`, so they hold.
   - A predicate on the automation's settings, checked before the run, decides whether it writes a reply or post.
   - A post with no trigger message asks with person null, no examples, `postTarget`'s channel, and text from the instructions.
   - Automations pass the pin `auto`, never the synthetic rule's `"workflow"`.
   - On reply and post automations, "knowledge vault" means the built-in layer is asked. Extra reference folders are dropped there. The automation editor shows both settings on every automation that neither replies nor posts (as the backend's `writes_reply_or_post` decides), and those keep their folder behaviour, report automations included.
4. **Threshold and delivery.** One pure function computes the Twin's playbook effects (effective threshold, single delivery, `vault_unavailable`) from (pack, rule, built-in status, `voice_given`, offered parts, `playbookUsed`). The job and the gate read its result and do not re-derive it.
   - **Bare slug.** `effective_threshold` and `playbook_says_single` keep looking the slug up in the full pack (`engine.rs:356-379`), whether or not it was offered. A bare pin is read from the pack whenever the pack resolves, whatever the layer's on state. A bare pin whose pack does not resolve holds with `vault_unavailable`.
   - **Prefixed `<plugin>:<slug>`.** It counts only when it was offered. Its `confidenceThreshold` and `delivery` are carried through merge (`PlaybookPart`, `voice/merge.rs:93`) and applied the same way: the threshold is the max with the rule's own threshold. When two layers offer one prefixed id, the highest-ranked layer's part is used, with the highest threshold. A pinned plugin playbook whose layer is on but gave no answer (timeout, error, not loaded) holds. A pin whose layer is off, private or uninstalled uses the rule's own values (§5).
5. **Hold rules.** A layer gives a voice when the merged parts hold a style, `person.writing`, a playbook or a rule from any layer. Examples alone and facts alone are not a voice. The Twin holds an auto-send in either case below, whatever the other layers returned:
   - The built-in status is `Unavailable` (redirecting or error). This raises `vault_unavailable`, as today. `Empty` behaves as today: it sends with the rule's values.
   - No layer gave a voice.

   With the built-in layer off and a plugin supplying the voice, the Twin still sends.
6. **Playbook picker** (§5). Rule edit and new rule (`ui/workspace/view-automations.js:820-968`) offer `auto`, the pack playbooks, and plugin playbooks grouped by plugin. Plugin playbooks come only from plugins with at least one on, non-private layer. A new read path behind the caller check serves `playbooks()` from `PluginManager::list_playbooks` (`plugins/manager.rs:441`): at most 50 entries `{slug,name,audience,language,delivery,confidenceThreshold}`, cached by core, refreshed on reload or when the picker opens, with a contract fixture. The catalogue is for display and selection only; runs use the answer's values. A rule stores `auto`, a bare slug or `<plugin>:<slug>`.
7. **Examples audience.** One audience value is built before the run: from `resolve_dispatch_surface(source)` and the sender for replies, from `postTarget` for posts. On every path, manual drafts included, Your messages examples are used only when that audience is exactly the person. An unknown chat type or a chat missing from the catalog means no examples. An approval that switches a held reply to reply-all (`twin/digest.rs:1120-1128`) holds it for a fresh draft. 2c's Send recheck and `Recipients` extend this value.
8. **Citations.** One stored citation type reads both `{source,title}` and old `{path,excerpt}` records, and one function maps it to the inspector view. Its readers are `output_from_event` on approve-send (`twin/digest.rs:398-403`), `twin_event_inspect` (`twin/digest.rs:2056-2066`) and `inspect_automation_run`. Automation run records carry citations in a `citations` field. The Twin inspector and approval UI (`twin-model.js`, `view-reports.js`) show source and title in place of the passage.
9. **2a fix-later findings** (`draft-paths/code-review-final.json`):
   - CR-020: the gather honours the run's cancel token.
   - CR-021: a built-in layer error skips that layer (status `Unavailable(error)`), and the Twin then holds (item 5).
   - CR-022: the one-reply rule returns to the manual-draft prompts. The Twin keeps its 1-3 line delivery.
   - CR-028: phrase flags match whole words only.
   - CR-030: layer names are reserved and unique.
10. Contract fixtures are regenerated: `twin-approvals`, `twin-inspect`, the digest fixture, `automation-run-*` and the new playbooks fixture.

## Acceptance criteria

- AC1: Before the change, the item 4 function is extracted from today's code and a send-decision replay fixture is recorded against it. It covers pack state (usable, missing, empty, redirecting, error) × rule × pinned or `auto` playbook × model outcome (confidence, `playbookUsed`, lines) → effective threshold, delivery shape, and send or hold with reasons. With only the built-in layer on, the new Twin path reproduces it exactly.
- AC2: Automation decisions stay 0.85 / one message / `workflow`, whatever playbook the model names, apart from never-list phrases, which hold. A test proves it.
- AC3: Twin and reply/post automation runs have `folder: None`. Their input has no `twin` or `kbHits`, and carries `<voice>`/`<facts>` when any layer answered. A reply/post automation with "knowledge vault" ticked asks the built-in layer and mounts nothing; every automation that neither replies nor posts keeps its folder mount, and the editor shows its vault and extra-folder settings.
- AC4: A bare `playbookUsed` that names a pack playbook outside the offered 12 still raises the threshold. A prefixed `playbookUsed` that was not offered is dropped, and the rule's values apply.
- AC5: A chosen or pinned plugin playbook with a higher `confidenceThreshold` holds a reply the rule alone would send. Its `single` delivery joins the lines. With the built-in layer off, a bare pin's higher threshold still holds. A pinned plugin layer that times out holds.
- AC6: The Twin holds when the built-in status is `Unavailable` (redirecting or error), and when no layer gave a voice: examples only, facts only, built-in not ready, defaults only. It sends when the built-in layer is off and a plugin supplies the voice, and when the pack is empty, as today.
- AC7: A phrase from the never-list holds a Twin auto-send through `riskFlags`. A phrase inside a longer word does not flag.
- AC8: Examples appear only when the audience is exactly the person, on manual, Twin and automation runs. A reply-all, a group chat, a channel post, mail with more than 8 recipients and a chat missing from the catalog get none.
- AC9: The picker shows `auto`, the pack playbooks, and plugin playbooks grouped by plugin. A stored `<plugin>:<slug>` round-trips. A pin whose layer is off, private or uninstalled runs with the rule's own values.
- AC10: The Twin inspector and the activity written on approve-send list new citations by source and title, and old path citations as before.
- AC11: CR-020, CR-021, CR-022, CR-028 and CR-030 each have a test that fails before the fix.
- AC12: Private sources are still never asked on any path. No Microsoft token or plugin secret reaches snapshot types or the webview. Tracked files never name the user's other app.
- AC13: On Twin and reply/post automation runs, citations are `{source,title}`, at most 6, each naming an offered fact or playbook (others dropped). Cleanup runs on the text. Activity, approval, Twin draft and automation records carry `provenance.voice`. Both auto-send prompts carry the `prompts.rs:279` clause, asserted by a prompt test.

## Non-goals

- 2c: private sources, the Send-time recipient recheck, B2B guest tenant measurement, the live `GET /organization` check, and the `Recipients` dead_code allow.
- Slice 3: Knowledge 2.0 in the marketplace.
- Changing automation send decisions (apart from never-list holds), or voice on report automations.
- Changing the voice learner beyond reading the new citation shape.
- Any extra Claude run per reply, or tools on any reply run.
- Code from feat/workspace-next.

## Decisions

- The Twin run becomes tool-free with `<voice>`/`<facts>`, over keeping its pack folder mount. This answers whether the Twin keeps file access. Auto-reply wording may drift: the replay fixture proves threshold, delivery and hold decisions, not wording. — user
- Automation playbooks shape only the wording, over taking threshold and delivery from the chosen playbook. This answers whether automation send decisions change. — user
- Examples are used only when the reply goes to that one person alone, on every path including manual drafts, over limiting the rule to auto-send paths. This answers the 2a open risk of 1:1 text in a reply-all. 2a narrows. — user
- The weekly report shows source and title in place of the passage, over carrying an excerpt in citations. This answers what the report shows for new citations. — user
- The Twin holds when the built-in layer is on but unreadable or errors, over sending with the other layers. This answers what happens when the Reply skill folder fails. — user
- The Twin holds when no layer contributed a voice, over sending in a generic voice. This answers what happens when every source is off or fails. — user
- All five 2a fix-later findings are fixed in 2b, over only those touching auto-send. This answers the CR scope. — user
- CR-021 skips the failed built-in layer and holds the Twin send, over failing the whole run. This answers how a built-in error behaves on the Twin. — user
- CR-022 adds the one-reply rule to manual drafts only, over adding it to Twin prompts too. This answers how the rule coexists with Twin burst delivery. — user
- Never-list phrases hold automation auto-sends too, over automations only cleaning the text. This answers whether cleanup can hold an automation reply or post. — user, answers AR-6
- On reply and post automations "knowledge vault" asks the built-in layer and extra folders are dropped, over keeping their folder mount as an exception. This answers what the automation vault settings mean once runs are tool-free. — user, answers AR-8
- Bare slugs are looked up in the full pack, over only the offered playbooks. This answers how threshold parity is kept.
- A bare pin is read from the pack whenever it resolves, whatever the layer's on state, over the rule's values when the layer is off. This answers how a bare pin keeps its threshold with the built-in layer off.
- Plugin playbook thresholds are applied as the max with the rule's own threshold, over ignoring them. This answers how plugin playbooks affect the gate (design §4).
- A pinned plugin playbook whose layer is off, private or uninstalled falls back to the rule's own values, over holding the reply. This answers what a dead pin does (design §5).
- A pinned plugin playbook whose layer is on but gave no answer holds, over using the cached listing as a floor. This answers what a timed-out pin does.
- One readiness function, a typed built-in status and one pure playbook-effects function, over point fixes in the job and the gate. This answers how the Twin's send inputs stay one contract.
- A redirecting or erroring pack holds and an empty pack sends, over adopting the draft readiness check. This answers which pack states hold, for parity.
- The proof is a new send-decision fixture recorded against the extracted function from today's code, over replaying `twin-rule-cases.json`. This answers how parity is shown: the existing fixture holds rule matching only.
- The examples audience is built from the dispatch surface before the run, over reading the chat catalog. This answers where "that one person alone" comes from.
- An approval that switches a held reply to reply-all holds it for a fresh draft, over sending it as drafted. This answers how examples stay out of a widened audience.
- Automations pass the pin `auto`, over the synthetic rule's `"workflow"`. This answers how a pack playbook named "workflow" is kept from forcing automations.
- The picker lists playbooks only from plugins with an on, non-private layer, over every installed plugin. This answers which plugin playbooks a rule can pin.
- Voice applies to reply/post automations only, over report automations as well. This answers which automations change.
- The Twin follows the workspace layer list with no per-run switch, over a rule-level "Use my voice". This answers how the Twin decides which layers to use.

## Left to the builder

The shared function's name and module. The new read path (Tauri command or workspace op). The cache shape. The fixture file name and case list, within AC1.
