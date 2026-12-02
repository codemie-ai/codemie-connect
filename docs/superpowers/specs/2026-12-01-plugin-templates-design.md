# Templates from plugins · design

**Status:** approved by the user on 2026-12-01, after the builder check (no open questions; its four suggestions are included as calls), including the choices marked **[call]**. The user accepted the flow in the mockup (steps 1–4), picked build approach 1 and picked A for plugin code (below).
**Order:** second of four designs: Meetings, templates, models and harnesses, then Ask.
**Amends:** the plugin manifest and install screen (`prototypes/milestone-2/DESIGN.md` and `PLUGIN-ENGINE.md`), Automations › Templates, and note templates (Settings › Meetings › Note templates).
**Mockup:** `plugin-templates.html`, steps 1–4, in `.superpowers/brainstorm/94765-1796110968/content/` (local, git-ignored). Step 5 (For authors) is out of scope. Where the mockup and this document differ, this document wins.

Decisions are marked **[user]** (said, picked or accepted by the user) or **[call]** (the designer's call, for the user to check).

## Intent

People outside the Connect team want to extend Connect and share what they make. The user's examples were processing the inbox by a set of rules and preparing replies, ready-made automation rules for HR, and feedback for managers. Plugins and marketplaces already let people share code. This work lets a plugin also bring **templates**, which Connect finds, shows and lets the user use. **[user]**

A plugin isn't only instructions. Some run code, like Todoist, and a plugin can contain code, templates or both. Connect handles each part properly. **[user]**

## Goals

- Use automation templates and note templates from any installed plugin that is on, with or without code.
- Read a template before installing its plugin.
- Keep what the user made from a template when its plugin changes or goes away.
- Show what's wrong when a template can't be used, without affecting the plugin's other parts.

## Non-goals

- Building or publishing plugins: author guides, sample plugins, marketplace changes. **[user]** Test fixtures are fine.
- Role packs, setup screens or a rules editor. Categories and grouping can come later. **[user]**
- Letting a template or automation run a plugin's code. This can be added later as a separate project. **[user: A]**
- Automatic sending. The user reviews and sends every reply. The later goal is for Connect to send AI-written replies, and it will need rules that Connect enforces; the plain-text rules here aren't that. **[user]**
- Using a plugin's bundled `skills`, or changing how a plugin's code asks to add a skill to Claude Code. Both stay as they are. **[call]**
- Note templates that run a skill (`kind: skill`). **[call]**

## Anti-goals

- **Templates that run something by themselves.** Installing, updating, reading or listing a template never runs plugin code or AI. AI runs only through something the user set up: Make notes, a saved automation, or their automatic notes settings. Automatic notes can therefore use an updated original.
- **A template that widens permissions.** A template adds nothing to what its plugin's code, an automation or AI may do.
- **Changed user work.** Plugin changes never rewrite the user's automations, template copies, notes, rules, default or pins.
- **One broken part hiding the rest.** See § 6.
- **A silent substitute.** When Connect uses another note template because a plugin's is missing, Settings says so.

## Constraints

- Templates are read in Rust, from the plugin's installed active version only, and every path gets today's `inside_plugin` check. The window never reads plugin files.
- Template text is untrusted. The window escapes it wherever it's shown, and the fields Connect accepts are listed in § 2.
- Credentials and plugin secrets stay out of everything new in the snapshot.
- Workspace changes still go through `mutate`. AI still runs through `ClaudeRunner`, with the same limits as today.
- `Default` and `Compact` both get these templates. Screens other than those listed here don't change.
- Changed responses update the contract fixtures in the same commit.
- Merge `origin/workspace-app` first, as separate work, as the Meetings design says: its four commits also change plugin code. Then build Meetings before this, because both change the Meetings settings and Compact's Meetings page. **[call]**

## Approaches

| Approach | Trade-off | Decision |
|---|---|---|
| **1. Connect reads template files from the installed plugin** | Runs no plugin code, and templates can be read before install. They follow the plugin when it's updated, turned off or removed. Everything that uses note templates must use the same list. | **Picked by the user** |
| 2. Copy templates into the user's records on install | Few changes for note templates. Connect must track each copy's source and changes, and automation templates need somewhere new to be saved. | Not picked |
| 3. Plugin code supplies templates | Templates can change on the fly. Every template plugin needs running code, templates can't all be read before install, and missing or slow plugins need handling. | Not picked |

The user was also asked whether a template could run its plugin's code: **A, not yet** (picked); B, only to look things up; C, also to make changes.

## Design

### 1. What a plugin can contain **[user]**

| Part | How Connect handles it |
|---|---|
| Code (`main`, `client`) | As today: it runs isolated, under the permissions the user agreed to. |
| Roles (`provides`) | As today. If the user chose Todoist for tasks or Knowledge for reply style, automations made from any template use them too. |
| Templates | New: Connect reads them as data and never runs them. |
| Skills | As today. |

None of these parts is required. A plugin with only templates can be installed, turned on and loaded. The code suggests that this already works without `main` or `client`, but no test covers it yet. This work adds one.

### 2. Template files

`echo-plugin.json` gets an optional `templates` list of file paths, for example `["templates/hr-replies.json"]`. Each file is one JSON object, in almost the same shape Connect uses for its own templates. **[call: JSON instead of the mockup's Markdown; the user was told when picking approach 1]**

| Field | Automation template | Note template |
|---|---|---|
| `type` | `"automation"` | `"note"` |
| `id` | Same rules as a plugin id, unique in the plugin | The same, and not a built-in note template's id |
| `name` | 1–80 characters | The same |
| `description` | Up to 300 characters, optional | The same |
| `automation` | `trigger`, `read`, `prompt`, `deliver`, `catchUp`, as saved today | Not used |
| `note` | Not used | `prompt` (required), plus optional `sections`, `extractTasks`, `color`, `icon`, with today's limits and defaults |

Rules for reading them: **[call]**

- **Limits:** at most 20 templates in a plugin and 256 KB per file, checked before reading the file. Today's limits on package size and text still apply.
- **Only the listed fields count.** Connect ignores any others, including `ai`, `capUsd`, `enabled`, `template` and `senders` in an automation, and `skillPath` in a note template. New fields such as categories can therefore be added later.
- **Unknown choices:** a template with a `type`, schedule or event Connect doesn't know is a problem (§ 6), not a guess.
- **Automation checks:** automation templates go through today's checks (`rules::validate`), except that the user fills in senders. Connect checks a mail or Teams template with a stand-in sender, then leaves senders empty. The editor requires a sender on save, as today. Templates can set keywords.
- **Same values as the editor:** what Connect shows before install is what the editor would save. For example, the editor saves any `mailFromSenderDays` above 0 as 7 for a message trigger, and as 0 for any other trigger. **[call]**
- **Options that don't fit:** a delivery the editor would drop on save, such as a reply draft on a schedule, is a problem. Connect adds no other rules about what an automation must read or deliver.
- **Meeting summaries:** `deliver.meetingSummary` can name a built-in note template or a valid note template in the same plugin, by its `id`. Connect replaces the latter with its full id (§ 3).
- **Duplicate ids:** if templates in a plugin share an id, all of them are problems, so file order never decides which one wins.

### 3. One list for all of Connect

- **Full id:** `plugin.<plugin id>.<template id>`. Neither part can contain a dot, so ids can't clash, and they fit today's 100-character limit. They don't clash with `plugin:<id>` either, which is used for tabs drawn by plugin code. **[call]**
- **Reserved ids:** `template_save` and `template_delete` refuse any id that starts with `plugin.`. A saved record whose id starts with `plugin.` never replaces a plugin template. **[call]**
- **Note templates:** they get the new kind `plugin`, plus the plugin's id and name. One function in `Core` returns the full list: built-ins, the user's own and skills, then plugin templates by plugin name and template name. **Every current caller of `templates::all` uses it:** the snapshot, changes, making notes, queued and automatic notes, rules, a meeting's template, automation checks and automation runs. No caller may use a shorter list. Plugin templates are available in every workspace, because plugins are. **[call]**
- **Automation templates:** the snapshot and changes get a separate `automationTemplates` list of plugin templates: full id, plugin id and name, name, description and the checked `automation`. The 8 built-in ones stay in `view-automations.js`. **[call]**
- **When Connect reads the files:** it keeps the checked list in memory, so snapshots don't read plugin files. It reads them at startup, before background work can use templates, and again after a plugin is installed, updated, turned on or off, or removed, or the plugin list is reset. That happens before Connect answers the request, and the window then refreshes. It doesn't depend on plugin code loading. If the plugin list can't be read, Connect keeps the templates it already has, as it does with loaded plugins. At startup there are none to keep. **[call]**

### 4. Installing and updating

- **Plugin page in a marketplace:** above **What it asks for**, a **Templates** section lists each template's name, type, description and what it reads and delivers. **Read** opens its full instructions and settings as plain text. Plugins without templates look as they do today. **[user: can be read before installing]**
- **Plugins without code:** if a plugin has no `main` or `client` and asks for no permissions, the screen says "This plugin has no code and asks for no permissions." **[call]**
- **Install window:** it says how many templates the plugin adds, separately from the permissions. Templates have no boxes to tick and don't change `sheetHash`. **[call]**
- **Updating:** updates that add permissions still ask first. Changing templates doesn't add permissions, so it doesn't ask. Note templates in use take the new version on the next run, including automatic notes. Updates happen only when the user starts one. **[user: originals update with the plugin; call: no extra question]**
- **The installed plugin's page:** it has the same **Templates** section for the installed version, plus links to Automations › Templates and Note templates. When the plugin is off, it says its templates aren't available. **[call]**

As with code today, what's shown comes from the fetched marketplace copy. If a local folder changes between reading and installing, the new files are installed. The installed page shows exactly what was installed. **[call]**

### 5. Using templates

**Automation templates [user]**
- They appear in Automations › Templates after the built-in ones, sorted by plugin name and then template name. Each is labelled "From <plugin>" and shows the same details as the built-in cards, with a default icon.
- **Use template** opens today's editor, already filled in. Nothing is saved or run until the user saves. Saving works as it does for built-in templates.
- The saved automation is the user's own. Its `template` field holds the full id, only to record where it came from, so it uses the Automations row in Settings › AI. Changing or removing the plugin never changes the automation. The one link that stays is a meeting summary that uses a plugin's note template: it follows § 6. **[call: that exception]**

**Note templates [user]**
- Note templates appear under **From plugins** in Settings › Meetings › Note templates and in the meeting's template menu, with their plugin's name. They're also in Make notes, where they show "From <plugin>".
- They can be the default, used in rules, chosen for a meeting, pinned as a tab or used by a meeting-summary automation.
- The original can be read but not edited or deleted. Its card has **View**, **Edit a copy**, **Make default** and **Pin**, but no Edit, Reset or Delete.
- **Edit a copy** works like today's Duplicate: it saves a `custom` template with a new id and opens it. Defaults, rules and pins still use the original until the user changes them. **[call]**
- **Links to a template:** a link that opens a template for editing, such as the one on a document, opens **View** for a plugin template. **[call]**
- **Documents:** they keep the full id and the template's name, as today. A document whose template is missing must not say "Built-in template". If its id starts with `plugin.`, it says "Plugin template". **[call]**

### 6. When something is wrong or missing

**Problems in a plugin [user: each part handled on its own; call: details]**

| What's wrong | What happens |
|---|---|
| One template file is missing, outside the plugin, too large, invalid, or uses something Connect doesn't know | That template isn't offered. Other templates and code still work. |
| `templates` isn't a list of paths, or lists more than 20 | None of the plugin's templates are offered. Its code still works. |
| The plugin's code doesn't load | Its templates still work, and the code error shows as today. |
| The manifest can't be read, or today's checks refuse the plugin | It can't be installed, as today. If it's already installed, its templates aren't offered. This includes today's check for features Connect doesn't have. |

Each template problem appears in the plugin's **Templates** section, both before and after installing, with the file name and a plain reason. A template problem never blocks installing, updating or turning on the plugin. A path outside the plugin is never read. Today's checks on the whole package (size, links) still refuse the whole package.

**A plugin is turned off or removed, or an update drops a template [user: what stays; call: the rest]**

- Its code stops as today, and its original templates disappear. Automations, copies and finished notes stay. Anything that uses its code, such as Todoist tasks, follows today's rules for when that plugin is off.
- Connect **doesn't rewrite the user's choices**. The default, rules, pins, meeting choices and meeting-summary automations keep the full id, so they work again if the template comes back. This differs from deleting the user's own template, which clears them.
- **Until then, today's fallback applies:**
  - **A meeting's choice:** the matching rule, then the default.
  - **A rule:** the default. If the rule makes notes automatically, it still does, using the default.
  - **The default:** Meeting notes.
  - **A pin:** hidden.
  - **A meeting-summary automation:** skips the run and says the template no longer exists.
  - **Notes already queued or waiting for a transcript:** handled as today when a template is deleted. Connect doesn't quietly use another one.
- **Undo:** undoing the deletion of a rule restores it even if its plugin template is missing. A new or changed rule still can't choose a missing template. **[call]**
- **Telling the user:** turning a plugin off, removing it or updating it may make a template unavailable that is the default or is used in a rule, pin or meeting-summary automation. If so, Connect says which of those are affected. Turning off and updating show this afterwards; Remove shows it in its existing confirmation. Meeting choices aren't counted. In Settings, the default says "Not available. Using Meeting notes." and affected rules say "Not available. Using your default template." in place of "A template that is gone". Automations shows a missing summary template on its card.

## Success criteria

1. Three test plugins (templates only, code only, and both) can be installed, turned on, updated, turned off and removed. The code-only plugin behaves as it does today.
2. A template's full text can be read before install, and no plugin code or AI runs by then.
3. A plugin automation template opens the filled-in editor. A mail or Teams one can't be saved until the user adds a sender. Once saved, the automation stays the same after its plugin is updated, turned off or removed.
4. A plugin note template works everywhere listed in § 5, including automatic notes and meeting-summary automations. A test covers every caller in § 3.
5. **Edit a copy** makes a copy that stays the same when its plugin is updated or removed. `template_save` and `template_delete` refuse ids that start with `plugin.`.
6. Each case in § 6 is tested, including Undo: the problem is shown, the plugin's other parts still work, and the user's choices come back when the template does.
7. Text that looks like HTML or a script in a template shows as plain text on every screen.
8. A template that includes ignored fields (`senders`, `ai`, `capUsd`, `enabled`) sets none of them.
9. Checks for the Default view show only the differences this design describes. All project checks pass, including the contract fixtures, browser checks and `make tour`.

## Left to the builder

- Which module holds the template reader and the in-memory list, and the lock order, following the architecture guide.
- How the window works out which choices are affected (§ 6).
- Exact wording, within the meaning above and Connect's usual style, and the layout of the Templates section and the View screen.
- Test plugins, their contents and how the tour shows them.

## Size

A medium-sized project, smaller than Meetings: reading and checking templates, using one note template list everywhere, adding automation templates to the snapshot, updating the plugin and template screens, and handling changes to plugins.
