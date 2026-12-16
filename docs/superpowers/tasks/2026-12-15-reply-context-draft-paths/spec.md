# Reply context slice 2a: voice layers on manual drafts

Requirements source: `docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md` (sections cited as §n). Slice 1 spec: `docs/superpowers/tasks/2026-12-14-reply-context-plugins/spec.md`. Paths are under `src-tauri/src/` unless they start with `ui/`.

## Why

Slice 1 built the reply-context role, but nothing calls it yet: `gather_reply_context` (`workspace/reply_context/mod.rs:114`) has only test callers. Slice 2a connects it to manual drafts (✦ draft, Draft options, Tell AI, Regenerate, all in `run_ai_draft`, `workspace/ai_jobs.rs:560`). The user orders their voice sources in one list. Each draft says which source contributed what. Drafts stay exactly as they are today until the user changes the list.

## Scope

1. **Settings › Replies › Your voice** (a new tab in `ui/workspace/view-settings.js`) lists these layers, top to bottom:
   - the built-in **Reply skill (folder)** layer;
   - one row per source of each installed reply-context plugin;
   - the fixed bottom layers **Your messages** and **Connect defaults**.

   The user drags plugin and built-in layers to reorder them and turns each layer on or off. "Connect defaults" is always on. The list is stored per workspace as a local record, like Communication Rules (`twin/rules.rs`), and only the user's `mutate` writes it.
2. **Defaults and the one reader.**
   - `PluginCaller` (`workspace/plugin_data.rs:47-71`) gains a live listing of reply sources: plugin, source, name, private.
   - One workspace function joins the stored entries with that listing. Settings and `run_ai_draft` read the layer list only through it.
   - On update and on fresh installs, the built-in layer is on, at the top, and alone. "Your messages" starts off.
   - A listed source with no stored entry is off, at the bottom of the plugin layers. Each entry keeps the private value seen when it was set. An entry whose private value changes, or whose plugin is uninstalled, resets to off.
   - An absent or unreadable list reads as the defaults and is logged; the draft goes ahead.
   - New or reset sources and "Your messages" show a banner pointing to the list until the user opens it (§4).
3. **Use for.** Each private source row has a **Use for** setting: *people in my organisation* (the default) or *everyone*. A missing or unreadable value counts as organisation. A source missing from the live listing, or whose privacy is unknown, counts as private. In 2a, a private source is never asked on any draft path, whatever its Use for. Its row says so.
4. **Ask** (§2), one per draft, with these fields:
   - `purpose` (`draft`, or `revise` when Tell AI is used);
   - `channel` and `chat`;
   - `person`;
   - `subject`;
   - `language`, by the §2 Latin/Cyrillic rule;
   - `terms`, at most 20, by the §2 rule;
   - `playbook`: `auto`, also when the matched rule pins a pack slug (a bare rule value means the built-in layer); a rule value `<plugin>:<slug>` is passed as is;
   - `text`, only for sources with the text grant.

   It goes through the slice-1 gather. In 2a the gather itself bars every private source, with a new `Skip::Private` ("private"), so the gather is the only producer of skip rows and the caller filters nothing. 2a passes a fixed unknown recipients value (`Recipients::Chat { verdict: None }`, never judged internal); building real recipients is 2c.

   One function reads a playbook reference as `auto`, a built-in slug or `<plugin>:<slug>`; the ask, merge and `playbookUsed` go through it. No stored rule migrates.

   The **built-in layer** is not asked and does not go through `validate_answer`. It and `build_twin_prompt_section` (`twin/engine.rs:1300`, called at `:1721` and `:2365`) read one extracted, already-capped pack selection: SKILL.md, context files, pinned and available playbooks, and kb hits (`kb.py` presearch, run at the same time as the gather). The Twin's JSON section and the built-in layer's `<voice>` text are two renderings of that one value. The rendering keeps SKILL.md as the layer's style, each context file as a titled item that a higher layer's style does not drop, the pinned playbook with its `sourceExcerpt`, and the rule's delivery shape, confidence threshold and playbook preference (`engine.rs:1324-1375`). §9's "same contribute shape" therefore no longer holds literally for this layer.
5. **Merge** (§4): style from the highest layer; person from the highest layer that returned one; playbooks pinned or offered (`auto`); rules and facts in rank order, higher layers first; `never` as the union of all layers. The built-in layer's context files stay whichever style wins. A pinned pack slug is only ever the built-in layer's playbook. `playbookUsed` stays a bare slug for built-in playbooks and is `<plugin>:<slug>` only for plugin playbooks.
6. **Budget.** Every layer carries its own part caps, and merge applies each layer's caps and records `cut` per layer, without branching on layer kind. The built-in layer's caps are today's numbers (`twin/engine.rs:1300-1390`): SKILL.md, up to 6 context files × 4,000, up to 12 playbooks × 3,000, a pinned playbook up to 8,000, plus its kb hits. Plugin layers and Your messages carry the §4 table and together are held to voice 9,000 and facts 2,500; that bound covers those layers only, not the whole `<voice>` block. Text over budget is cut at a line end with "…".
7. **Prompt.**
   - When at least one layer answers, the input carries `<voice>` (layers with `plugin` and `rank`, then `<examples>`) and, if there are any facts, `<facts>`, laid out as in §4.
   - All text is sanitized, and `<`/`>` are escaped.
   - The `twin` and `kbHits` input fields are no longer used on manual drafts.
   - The §4 model rules are added to `DRAFT_SYSTEM_MAIL`/`DRAFT_SYSTEM_TEAMS` in place of `DRAFT_SKILL_RULES`.
   - The run stays `folder: None`.
8. **Your messages** (§6): up to 4 of the user's own messages to the person, newest first, from the last 180 days, each ≤ 400 characters. None of them may already be in the draft's message window. They come from one extracted own-sent selection (predicate and newest-first order, returning records with ids), which `plugin_sent` (`workspace/plugin_m365.rs:62`) also uses while keeping its own projection. With no person, there are none.
9. **Cleanup pass** (§7), run after parsing and before storing:
   - The named checks `em-dash`, `greeting`, `sign-off` and `exclamation`, each optionally scoped `:mail` or `:teams`, rewrite the text.
   - A literal phrase is never rewritten. It becomes a draft `riskFlags` entry, and the composer shows "Contains a phrase you never use: <phrase>".
   - The original text is kept, and **Show original** on the provenance row displays it.
10. **Citations and provenance.**
    - Citations become `{source, title}`, at most 6. Each must name a `<fact>` or an offered playbook, or it is dropped.
    - `provenance.voice` takes the §11 shape: `layers[{plugin, name, rank, parts, ms | skipped}]`, `playbook`, `examples`, `facts`, `cut`, `cleaned`, `flagged`.
    - The composer shows "Voice: …" with a Context ▾ list (§11).
    - Contract fixtures are regenerated.
11. **Draft options checkbox.** "Use my Reply skill & voice" (`ui/workspace/view-inbox.js:511`) becomes **Use my voice**. It is shown whenever any layer is on. Unticked, the draft uses no layer at all; Connect defaults still apply.
12. **Slice-1 follow-ups:**
    - CR-009: no blocking registry read on the async ask path (`plugins/manager.rs:452`). The text decision still comes from the installed record at ask time (moved off the async thread with `spawn_blocking`, or read once per gather before the asks), and `text_is_stripped_right_after_the_grant_is_withdrawn` stays unchanged.
    - CR-012: a Teams message matches `teamsId` only in a 1:1 chat whose members hold that `teamsId`, not as a `chatId` substring (`plugin_m365.rs:110`).
    - CR-014: `Budget.total` either has an effect of its own, proven by a test, or is removed.
    - CR-015: `cut()` never empties text whose first newline is at index 0.
    - CR-016: every plugin answer string has a length cap.
    - Remove the dead_code allows on `gather_reply_context` (`mod.rs:113`), `UseFor::Everyone` (`:44`), `Skip::reason` (`:70`) and `org_for` (`workspace/org.rs:84`).

## Acceptance criteria

- AC1: With only the built-in layer on, a manual draft gets the same SKILL.md, context files with their titles, playbooks (the pinned one with its `sourceExcerpt`), rule delivery shape, confidence threshold and playbook preference, and kb-hit text as today, at the same sizes, now inside `<voice>`/`<facts>`. The matched rule's pinned pack slug still pins its playbook. The Twin's prompt section and the built-in layer read one pack selection, and the Twin's section is unchanged.
- AC2: The layer list saves its order and on/off state across restarts. The built-in layer and plugin sources can be reordered, and "Connect defaults" cannot be turned off.
- AC3: A newly installed reply-context plugin's sources appear off, at the bottom of the plugin layers, with a banner. The plugin is never asked until its source is turned on. A source whose private value changes, or whose plugin is reinstalled, is off again with a banner.
- AC4: "Your messages" is off after the update, with a banner. Turned on, it adds at most 4 examples of ≤ 400 characters, from the last 180 days, none already in the draft's window.
- AC5: A private source, or one missing from the live listing or of unknown privacy, is never asked and contributes nothing on any 2a draft, under either Use for value. The gather records it as skipped with reason "private". A missing Use for value reads as organisation. An unreadable layer list reads as the defaults and the draft goes ahead.
- AC6: Plugin and examples text is held to the §4 budgets and cut at a line end with "…", and `cut` is recorded. A test shows a lower layer's rules are dropped before a higher layer's, as §4 orders them.
- AC7: Merge follows §4: style and person come from the highest layer, rules and facts are in rank order, and `never` is the union. Answer text cannot close a `<voice>` or `<facts>` block. A plugin style above the built-in layer does not drop its context files. When the rule pins a pack slug, plugins are asked `auto` and only the built-in playbook is pinned.
- AC8: The named checks rewrite only on their channel when scoped. Phrases only flag, through `riskFlags` and the composer line. Show original displays the pre-cleanup text.
- AC9: Citations are `{source, title}`, at most 6, each naming an offered fact or playbook. Old path-string citations still render as chips.
- AC10: Provenance shows `voice`: each layer with its rank and either its parts and ms or why it was skipped, plus the chosen playbook, example count, facts, cut, cleaned and flagged. The `ai_run` ledger keeps no voice or fact text.
- AC11: With "Use my voice" unticked, the input has no `<voice>`, `<facts>`, `twin` or `kbHits`.
- AC12: A source that is slow, failing or invalid is skipped by the 3.5 s deadline, and the draft goes ahead.
- AC13: Each of CR-009, CR-012, CR-014, CR-015 and CR-016 has a test that fails before the fix. The listed dead_code allows are gone, and clippy is clean.
- AC14: The layer list, ask, provenance and snapshot types carry no Microsoft token or plugin secret. No code is taken from feat/workspace-next. Tracked files never name the user's other app.

## Non-goals

- Twin reply jobs, automation runs and the playbook picker (2b). These keep `twin`/`kbHits`, path citations, their pack folder mount, `effective_threshold` and `playbook_says_single` unchanged.
- Using private sources, the Send-time recipient recheck, B2B guest tenant measurement and the live `GET /organization` check (2c). The `Recipients` dead_code allow (`internal.rs:16`) stays until then.
- Knowledge 2.0 in the marketplace and the knowledge-folder must-fix (slice 3).
- Changing the voice learner (`twin/digest.rs`, §10b).
- Any extra Claude run per draft, or tools on draft runs.
- Using code from feat/workspace-next, naming the user's other app in tracked files, or putting Microsoft tokens or plugin secrets in snapshot types or the webview.

## Decisions

- The built-in layer keeps today's sizes over the design's 9,000/2,500 budget, which applies only to plugin layers and Your messages. This answers how drafts stay the same as today for existing users: §9 requires it, and §4's "as today's availablePlaybooks" assumes 300-character previews where the code has 12 × 3,000 (`twin/engine.rs:1338`). — gate answer (product-owner stand-in)
- "Use my voice" turns off every layer over gating only the built-in layer, or removing the checkbox. This answers what the Draft options checkbox controls. — gate answer (product-owner stand-in)
- "Your messages" starts off with a banner, on update and fresh install, over starting on. This answers whether drafts change on update. — gate answer (product-owner stand-in)
- Private sources are skipped on every 2a draft over honouring Use for = everyone. This answers how private sources stay safe before the Send recheck exists.
- In 2a the layer list drives manual drafts only, over also switching the Twin's pack use. This answers what the list affects before 2b.
- "Connect defaults" is always on over letting the user turn it off. This answers whether the base prompt can be removed.
- The built-in layer contributes no never-list over deriving one from the pack. This answers whether cleanup changes drafts for users with only the built-in layer.
- The UI reads both citation shapes over migrating stored drafts. This answers how old drafts and Twin drafts keep their chips.
- The built-in layer is its own kind of contribution, rendered from one pack selection shared with the Twin's prompt section, over answering in the §3 Answer shape as §9 describes. This answers how built-in-only drafts keep the excerpt, titles and rule metadata, and keep the user's notes under a higher style. — gate answer (product-owner stand-in), answers AR-1
- Every layer carries its own part caps over merge branching on layer kind. This answers how two budget regimes coexist. — gate answer (product-owner stand-in), answers AR-1
- The layer list is stored per workspace as a local record over in global Settings. This answers where the list lives: Communication Rules and Twin settings are per workspace, and 2b's Twin reads it per workspace.
- One reader joins stored entries with a live `PluginCaller` listing over a stored snapshot of sources. This answers where a draft learns which sources exist and which are private. — gate answer (product-owner stand-in), answers AR-2
- A source missing from the listing or of unknown privacy counts as private over counting as public. This answers how the private control fails. — gate answer (product-owner stand-in), answers AR-2
- An entry whose private value changes, or whose plugin is uninstalled, resets to off over keeping its state. This answers what a re-declared source does. — gate answer (product-owner stand-in), answers AR-2
- The gather bars private sources with `Skip::Private` over the caller filtering them. This answers where the 2a private bar lives. — gate answer (product-owner stand-in), answers AR-2
- 2a passes a fixed unknown recipients value over building real recipients from the draft's message. This answers what `Recipients` the gather gets while every private source is barred anyway.
- Plugins are asked `auto` when a rule pins a bare pack slug over sending the bare slug. This answers who owns a bare pinned slug. — gate answer (product-owner stand-in), answers AR-5
- `playbookUsed` stays a bare slug for built-in playbooks over prefixing every value. This answers the stored format for manual drafts. — gate answer (product-owner stand-in), answers AR-5
- The CR-009 fix reads the text grant at ask time over caching it at plugin load. This answers how a withdrawn text grant applies on the next ask. — gate answer (product-owner stand-in), answers AR-3
- Examples come from one own-sent selection shared with `plugin_sent` over a second copy of its filter. This answers how the two readers stay in step. — gate answer (product-owner stand-in), answers AR-4

## Left to the builder

The module name (`workspace/voice/` fits). The banner's exact copy and placement. Caps for the CR-016 strings. How CR-014 resolves. The term extractor's exact rules within §2.
