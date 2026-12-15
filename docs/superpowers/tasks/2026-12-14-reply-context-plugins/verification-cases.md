# Verification scenarios — feat-reply-context-plugins

12 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| feat-reply-context-plugins_TC_001 | Install accepts a reply-context plugin only with the feature and the uses key | P1 | e2e_cli | AC1 |
| feat-reply-context-plugins_TC_002 | Permission sheet shows the three reply-context lines with the spec copy | P1 | e2e_cli | AC2 |
| feat-reply-context-plugins_TC_003 | Withdrawing text keeps the plugin installed and survives enable and update | P1 | e2e_cli | AC3 |
| feat-reply-context-plugins_TC_004 | A loaded plugin registers sources through ctx.replyContext.provide | P1 | e2e_cli | AC4 |
| feat-reply-context-plugins_TC_005 | provide is refused for a plugin without uses.replyContext | P2 | e2e_cli | AC4 |
| feat-reply-context-plugins_TC_006 | ctx.replyContext.sent returns only my messages, filtered and without addresses | P1 | e2e_cli | AC5 |
| feat-reply-context-plugins_TC_007 | ctx.replyContext.sent refuses without the grant and when signed out | P2 | e2e_cli | AC5 |
| feat-reply-context-plugins_TC_008 | A registry written before this change loads and its plugins run | P2 | e2e_cli |  |
| feat-reply-context-plugins_TC_009 | The plugin card shows the text switch and turns it off | P1 | e2e_ui | AC3 |
| feat-reply-context-plugins_TC_010 | Turning the text switch back on asks consent for that one line | P1 | e2e_ui | AC3 |
| feat-reply-context-plugins_TC_011 | A plugin without the text grant has no switch | P2 | e2e_ui | AC3 |
| feat-reply-context-plugins_TC_012 | Existing UI flows, drafts and automations included, still pass the project's browser run | P1 | e2e_ui | AC11 |

### feat-reply-context-plugins_TC_001 — Install accepts a reply-context plugin only with the feature and the uses key

**Preconditions**

- headless Connect plugin engine (real install, registry, QuickJS host and services over a temp data root)
- a local marketplace offering reply-context test plugins

1. install a plugin with provides reply-context, requires reply_context and uses.replyContext → it installs and appears in the registry
2. install one with provides reply-context but no requires reply_context → install refuses it with a compat error
3. install one with provides reply-context but no uses.replyContext → install refuses it with a compat error
4. install one with provides Bad_Role, and one with 9 provides entries → both are refused
5. install one requiring reply_context_provider → it is refused as an unknown requirement

- Verification: install outcome and refusal text read from the install API; spec Role and install
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_002 — Permission sheet shows the three reply-context lines with the spec copy

**Preconditions**

- headless Connect plugin engine (real install, registry, QuickJS host and services over a temp data root)

1. offer a reply-context plugin whose uses.replyContext has text and sent → the sheet lists replyContext, replyContext.text and replyContext.sent
2. read the line texts → each matches the spec copy word for word and the role line names who you're replying to and the subject

- Verification: offer sheet lines compared with the spec Permission sheet copy
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_003 — Withdrawing text keeps the plugin installed and survives enable and update

**Preconditions**

- headless Connect plugin engine (real install, registry, QuickJS host and services over a temp data root)
- a reply-context plugin installed with every line agreed

1. set_grant replyContext.text off → plugin still installed and enabled; withdrawn lists replyContext.text; the granted uses lack text
2. turn the plugin off and enable it again agreeing to the whole sheet → withdrawn still lists replyContext.text
3. update to a new version agreeing to the whole sheet → withdrawn still lists replyContext.text
4. set_grant replyContext.text on without an agreement → needs-consent with exactly one line, replyContext.text
5. set_grant on again with that line and the sheet hash → withdrawn is empty and the granted uses include text
6. set_grant on another key (replyContext.sent) → refused

- Verification: registry record and Granted::of read after each step; the gather half of AC3 is pub(crate) and not reachable from outside
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_004 — A loaded plugin registers sources through ctx.replyContext.provide

**Preconditions**

- headless Connect plugin engine (real install, registry, QuickJS host and services over a temp data root)
- a reply-context plugin loaded in the real host

1. plugin calls provide with two valid sources → core lists both sources with their private flags
2. plugin calls provide with 9 sources, a bad id, a duplicate id, or no contribute → each call throws and the earlier two sources stay listed
3. plugin calls provide again with one valid source → only that source is listed
4. plugin calls provide with no sources → one source named after the plugin
5. turn the plugin off and reload → the plugin has no registered sources

- Verification: Services::reply_sources read after each plugin command
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_005 — provide is refused for a plugin without uses.replyContext

**Preconditions**

- headless Connect plugin engine (real install, registry, QuickJS host and services over a temp data root)
- a plugin installed without uses.replyContext

1. plugin calls ctx.replyContext.provide → the call throws a permission error and nothing is registered

- Verification: plugin command result and Services::reply_sources
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_006 — ctx.replyContext.sent returns only my messages, filtered and without addresses

**Preconditions**

- headless Connect plugin engine (real install, registry, QuickJS host and services over a temp data root)
- a signed-in Microsoft account with synced mail and chat records, some mine

1. plugin with the sent grant calls sent({}) → only isMine records, newest first, each with channel, at, text, subject, to, chatType
2. call with channel mail, channel chat, limit 1, days 2, person address and chatId → each filter narrows the result as the spec says
3. read a 5,000-character message → text is at most 2,000 characters
4. read to of every message → no value contains an @ address

- Verification: plugin command results over seeded records
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_007 — ctx.replyContext.sent refuses without the grant and when signed out

**Preconditions**

- headless Connect plugin engine (real install, registry, QuickJS host and services over a temp data root)

1. plugin whose uses.replyContext has text only calls sent → permission error
2. plugin with the sent grant calls sent with no Microsoft account → error says Microsoft 365 isn't connected

- Verification: plugin command errors
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_008 — A registry written before this change loads and its plugins run

**Preconditions**

- headless Connect plugin engine (real install, registry, QuickJS host and services over a temp data root)
- a registry.json whose installed record has no withdrawn field

1. load the registry and reload the plugin manager → it loads, withdrawn is empty and the plugin is loaded

- Verification: spec Withdrawing text: withdrawn defaults to empty, so stored records need no migration
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_009 — The plugin card shows the text switch and turns it off

**Preconditions**

- the real Settings plugins module rendered in Chromium with the app stylesheet
- native answers taken from the Rust-written contract fixtures

1. open the Writer card with replyContext.text agreed and not withdrawn → the switch Reads the message you're replying to is shown and on
2. click the switch → set_grant is sent with id writer, key replyContext.text, on false, and the card redraws with the switch off

- Verification: DOM state and recorded requests; spec Withdrawing text card switch
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_010 — Turning the text switch back on asks consent for that one line

**Preconditions**

- as TC_009, Writer with replyContext.text withdrawn

1. open the card → the switch is off
2. click the switch → a consent dialog lists only Reads the message you're replying to
3. agree → set_grant is sent again with agreed [replyContext.text] and the sheet hash; the switch is on

- Verification: DOM state, dialog contents and recorded requests
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_011 — A plugin without the text grant has no switch

**Preconditions**

- as TC_009

1. open the card of a plugin that has no replyContext.text in its sheet → no reply-text switch is drawn

- Verification: DOM query
- Disposition: automate — run by verification

### feat-reply-context-plugins_TC_012 — Existing UI flows, drafts and automations included, still pass the project's browser run

**Preconditions**

- the project's browser run (real ui/ against the mocked native bridge)

1. run the full browser run → every check passes: Today, Inbox with AI drafts and summaries, automations, Settings plugins, meetings, layout, analytics, updates

- Verification: exit code and pass/fail lines of ui/test/browser/workspace-e2e.mjs
- Disposition: automate — run by verification

