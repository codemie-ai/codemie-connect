# Spec: reply-context plugins, slice 1 (core role)

Date: 2026-12-14. Branch: `feat/reply-context-plugins`. Size: L.
Source: the approved design `docs/superpowers/specs/2026-12-14-reply-context-plugins-design.md` (sections cited as §n). This spec narrows that design to slice 1. It does not redesign it.

## Why

Plugins will add the user's style, playbooks, rules and facts to reply drafts (design, Goals 1-2). Slice 1 builds the core that this needs. A plugin can declare the role, the user can grant or withdraw message access, and core can ask the plugins' sources safely and on time. Private sources are kept away from people outside the organisation. No draft uses any of this yet, so Connect drafts exactly as it does today.

## Behaviour

**Role and install (§1).** `reply_context` joins `FEATURES` (`plugins/manifest.rs:21`). `Manifest` gains `provides`: role names `[a-z-]`, at most 8. Today `Raw` silently drops this field (analysis, "Decisions already in the code").
- A manifest with `provides: ["reply-context"]` installs only if it also has `requires: ["reply_context"]` and `uses.replyContext`. Otherwise install refuses it with a compat error.
- `provides` is validated, never used as a gate.
- The old feature name `reply_context_provider` is still refused as an unknown requirement.

**Permission sheet (§1).** The sheet has three keys: `replyContext` (the role line), `replyContext.text` and `replyContext.sent`. `CATALOG` gets a `replyContext` entry; without one, today's code refuses such a manifest as an unknown key (`capabilities.rs:35`, `:194`). The copy:
- Role line: "Helps write your replies: adds style, playbooks, rules and facts to drafts; sees who you're replying to and the subject".
- `text`: "Reads the message you're replying to."
- `sent`: "Reads messages you sent."

The install sheet stays all-or-nothing, as today (`ui/workspace/settings-plugins.js:455-476`).

**Withdrawing `text` (per-key consent).** The installed record gains a `withdrawn` list of sheet keys. It defaults to empty, so stored records need no migration.
- Install, update and `enable` keep the list. Today these paths rewrite `agreed` to every line (`install.rs:500-510`, `:564-575`, `:637-682`).
- `new_lines` (`install.rs:358-370`) counts a withdrawn key as agreed, so agreeing to the whole sheet again does not quietly bring it back.
- `Granted::of` (`services/mod.rs:160-185`) removes withdrawn sub-flags from `uses`, so every service reads one source of truth.

One new `plugins_request` op, `set_grant {id, key, on, agreed?, sheetHash?}`:
- In slice 1 it accepts only `replyContext.text`.
- It is in the `changes` list (`commands.rs:137-190`), so the plugin reloads afterwards.
- `on: false` adds the key to `withdrawn`.
- `on: true` returns needs-consent for that one line. Called again with matching agreement, it removes the key from `withdrawn`.

The card of an installed plugin with the `text` grant shows a switch, "Reads the message you're replying to", on after install. Whether an ask carries `text` is decided from the current installed record when the ask is built, not from a grant loaded earlier. `sent` gets no switch.

**`ctx.replyContext.provide({sources, contribute, playbooks})` (§1).** It may be called only by a plugin whose `uses.replyContext` key is agreed, the same way `deliver.provide` is gated (`services/deliver.rs:37-47`).
- `contribute` is required. `playbooks` is optional.
- `sources` is a list of `{id, name, private}`: ids `[a-z0-9-]`, unique, at most 8. Omitted means one source named after the plugin.
- An invalid call is an error and leaves the earlier registration in place.
- A new call replaces the plugin's whole registration.
- When a plugin is turned off, removed or unloaded, its registration goes away.

**`ctx.replyContext.sent(filter)` (§8).** It needs the `sent` grant and reads only Connect's synced records with `isMine` (`graph.rs:1930`, `:1969`, `:2040`). It never calls Microsoft.
- `channel`: `mail | chat | all`. `chat` covers Teams chats and channel posts.
- `days`: 1-180, default 90. `limit`: 1-200, default 100.
- `person {address?, teamsId?}` and `chatId` filter the results.
- It returns `{messages: [{channel, at, text, subject, to, chatType}]}`, newest first. `text` is sanitized and cut to 2,000 characters. `to` is names for mail or the chat title, never addresses.
- When signed out it fails with "Microsoft 365 isn't connected".

**Gather (core-side, §2-§3).** An internal workspace-side function receives:
- an ask in the §2 shape;
- the sources to ask, each with its "Use for" setting (default: people in my organisation);
- the recipients, as resolved by the caller.

The work is split in two:
- **Plugins side.** One method asks one source, with its own deadline. It decides `text` from the current grant. When the deadline passes, it claims the call if it is still queued, so that call never starts. A call that already started is left to finish under the host's own limit; the plugin is not stopped. This method is exposed as a `PluginCaller` method (`workspace/plugin_data.rs:28-45`).
- **Workspace side.** The fan-out, the deadlines, the private check and the §3 validation, over a source list that slice 2 can extend with the built-in layer.

Timing:
- One deadline starts when the gather is entered. It covers any wait for a reload, the organisation lookup (a cache read that never waits for Graph) and the asks.
- The gather does not inherit `ask_widgets`' 30 s `LOAD_WAIT` (`plugins/manager.rs:399-402`).
- Each source has 3 s, and the whole gather stops at 3.5 s.
- Calls abandoned at the deadline never keep the gather alive.
- One source failing never fails the gather.

What each plugin is sent:
- `text` only if that plugin holds the `text` grant at call time;
- never another plugin's answer.

Every answer is validated and capped as §3 says:
- `style` 3,000 characters;
- `person.writing` 6,000 and `person.about` 1,500;
- at most 5 playbooks, each `markdown` up to 6,000;
- at most 10 rules and 8 facts, 600 characters each;
- `never`: at most 30 entries, each a phrase of up to 80 characters or a named check (`em-dash`, `greeting`, `sign-off`, `exclamation`, optionally `:mail` / `:teams`).

Text over its limit is cut at a line end. Extra items are dropped, and so are unknown fields. The result lists each source as `answered` (with ms), `skipped: timeout | error | invalid | external recipient | organisation unknown | not loaded`.

**`playbooks()` listing (§5).** Core can call a plugin's optional `playbooks()`. It validates each item `{slug, name, audience, language, delivery, confidenceThreshold}` and caps the list at 50. Nothing is cached.

**Private sources (§4).** A `private` source set to "people in my organisation" is asked only when `is_internal(org, recipients)` is true. Otherwise it is never called, and the skip records why: `external recipient` or `organisation unknown`. `is_internal` is a pure function over recipients the caller has already resolved: from the catalogs for the gather, and from live members for the Send recheck in slice 2. It fails closed: anything unknown counts as external.
- **Organisation data:** the tenant id and verified domains from `GET /organization`, kept per connection id. They are read at sign-in, at app start and when the connection changes, off the gather path, and retried when the read fails. No entry for the active connection means external.
- **Mail:** every To/Cc domain is one of the connection's verified domains. When the verified domains are missing, the user's own mail domain is used, but only for a work account: the tenant id is known and is not the consumer tenant. Otherwise mail counts as external.
- **Teams chat:** each time members are read, a per-chat verdict summary is stored. It is computed from every member returned and holds: the distinct member tenants, whether any member lacks a tenant, the number of members judged and when they were judged. `slim_chat` and both `merge_chats` branches copy it (`graph.rs:2222-2280`). Members themselves stay slimmed to 25 (`graph.rs:2219`). A chat is internal only when all of these hold:
  - the member list is not empty;
  - the summary comes from a read made after this change;
  - every tenant in it is the user's;
  - no member lacks a tenant;
  - the judged count matches Graph's member count where Graph gives one.
- **Channel:** each team's `tenantId` is stored in the channels catalog (`graph.rs:1327-1331`). A channel is internal only when its team's tenant is the user's and its `membershipType` (`graph.rs:1278`) is not `shared`. A team found only through the `memberOf` fallback counts as external.

## Acceptance criteria

1. Install refuses `provides: ["reply-context"]` unless both `requires: ["reply_context"]` and `uses.replyContext` are present, and accepts it with both. It also refuses invalid `provides` values and more than 8 of them.
2. The permission sheet shows the `replyContext`, `replyContext.text` and `replyContext.sent` lines with the copy above. The role line names the recipient and the subject.
3. `set_grant` off removes `text` without uninstalling, and a gather started straight after the switch already omits `text`. With `text` off, re-enabling the plugin and updating it both keep it off, even when the whole sheet is agreed again. `set_grant` on returns needs-consent for that one line before `text` is sent again. `set_grant` refuses any key other than `replyContext.text`.
4. `provide` rejects: more than 8 sources, bad or duplicate ids, a missing `contribute`, or a plugin without an agreed `uses.replyContext`. In each case the earlier registration is kept. A valid second call replaces the first. Turning the plugin off empties its registration.
5. `sent` returns only `isMine` records that match its filters and limits, with `text` cut to 2,000 characters and no addresses in `to`. It refuses without the grant and when signed out.
6. The gather asks all eligible sources in parallel. A source still busy after 3 s is recorded `timeout`. The whole call returns within 3.5 s of entry plus scheduling slack in each of these cases:
   - a plugin that never answers;
   - a plugin reload still pending when the gather starts;
   - a second gather started straight after one that timed out on a plugin with three slow sources.
7. Over-limit and malformed answers are capped or recorded `invalid` exactly as §3 says. A test covers every limit.
8. A plugin without the `text` grant never receives `text`. No ask contains another source's answer.
9. `is_internal` fails closed. It is false for:
   - an unknown domain;
   - a member with no tenantId or a foreign one;
   - an empty member list;
   - a chat whose summary predates the change;
   - a judged count that does not match Graph's;
   - a channel of a memberOf-only team;
   - a `shared` channel;
   - a personal (consumer) account using the own-domain fallback;
   - a connection whose organisation read is still pending;
   - after an account switch, judging against the previous account's organisation, which must not happen.

   Mail on a work account with no verified domains falls back to the user's own domain. A private source is not asked for external recipients unless its Use-for is "everyone".
10. `playbooks()` results are validated and capped at 50.
11. Existing draft, Twin and automation tests pass unchanged, and no draft prompt or input changes.
12. Contract fixtures are regenerated for every changed native response: the new `plugins_request` op, the installed record's `withdrawn`, and the chat and channel catalog fields. Any new Tauri command registers in `app_page_only` and checks the caller first. None is planned.
13. No tracked file added or changed by this slice contains the name of the user's other app. The check is case-insensitive and runs over the diff.

## Non-goals

- Settings layer list, layer order and on/off, the new-provider banner, and storing layer or "Use for" settings (slice 2).
- Merging, budgets, the `<voice>`/`<facts>` blocks and any prompt change (slice 2).
- The cleanup pass, own-message examples, the built-in Reply skill layer, citation and provenance changes, the Communication Rules playbook picker (slice 2).
- Wiring any draft path (manual, Twin, automation) to the gather (slice 2).
- Building the ask from a real message: `person`, language, terms, text context (slice 2).
- Rechecking recipients on Send, and the Twin `riskFlags` entry for private sources (slice 2, with draft wiring).
- Caching `playbooks()`.
- A switch to withdraw `sent`.
- Knowledge 2.0 and the real test against the three knowledge bases (slice 3).
- Any change to Reply skill pack folder discovery or `save_playbook`.
- Supporting `reply_context_provider` or merging `feat/workspace-next` code.

## Decisions

- A switch on the installed plugin's card withdraws `text`, over making the install sheet lines optional. Question answered: how a user withdraws `text` without uninstalling. — product owner (stand-in)
- Turning `text` back on asks for consent again, over restoring it silently. Question answered: what re-enabling `text` does. — product owner (stand-in)
- `sent` gets no switch in slice 1, over matching `text`. Question answered: whether `sent` can also be withdrawn. — product owner (stand-in)
- Slice 1 defines, validates and strips the ask, over also building it from a real message. Question answered: where ask building lives. — product owner (stand-in)
- Pack folder discovery stays unchanged in slice 1, over stopping it now. Question answered: the vault discovery risk. — product owner (stand-in)
- Per-key consent with a kept `withdrawn` list and one key-taking `set_grant` op, over a `text`-only field and op. Question answered: where a withdrawn grant is stored and who reads it. — user, answers AR-1
- One per-chat verdict summary stored when members are read, the team tenant stored in the channels catalog, organisation data kept per connection and loaded off the gather path, and a pure `is_internal(org, recipients)`, over storing each member's tenant and checking in memory. Question answered: what the organisation check reads. — user, answers AR-2
- The own-domain fallback only for a work account, and `shared` channels counting as external, over the fallback for every account and trusting the team's tenant alone. Question answered: which rules of the check fail open. — user, answers AR-3
- One gather deadline from entry, with per-source asks that claim calls still queued, behind `PluginCaller` and fanned out on the workspace side, over copying `ask_widgets`. Question answered: how the gather keeps to 3.5 s. — user, answers AR-4
- `provide` authorised by the agreed `uses.replyContext`, with `provides` validated only, over gating on `requires` plus `provides`. Question answered: where the role's permission lives. — user, answers AR-5
- The role line names the recipient and the subject, over naming only what the plugin adds. Question answered: what the role line discloses. — user, answers AR-6
- A call that has already started is left to finish under the host's own limit, over stopping the plugin. Question answered: what happens to a source that overruns its 3 s.
- No new Tauri command, over adding a test or debug command. Question answered: how slice 1 exposes the gather.
- The caller passes the gather its sources and their Use-for, over storing layer state now. Question answered: what "enabled source" means before the layer list exists.
- `playbooks()` is validated with no cache, over caching it now. Question answered: caching before a consumer exists.
- `sent` with `chat` covers chats and channel posts, over chats only. Question answered: the scope of the `chat` channel.

## Open risks

- The Teams verdict is cached: members are refreshed for the 50 newest chats every 30 minutes. No draft path may use private sources before the slice-2 Send recheck exists.
- Before slice 2, measure which tenant Graph reports for B2B guests in chats and teams. If it reports the host's tenant, chats with guests would count as internal.
- Must fix before slice 3: Connect must not choose a folder granted to a `knowledge` or `obsidian` plugin as the Reply skill folder, nor write into it (`twin/pack.rs:272-299`, `:494`, `:527`, `:561`; `save_playbook` `:962`).
- Several sources of one plugin share one plugin worker, so they may run one after another inside the 3 s.
- Not checked against a live tenant: whether `GET /organization` works under the current `User.Read` scopes (analysis: unverified). The fallback keeps it safe.
- `CATALOG` lists the keys Echo defines (`capabilities.rs:34`). A `replyContext` key that only Connect defines could clash with a later Echo definition.
