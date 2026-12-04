# Plugin Templates Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Connect finds, shows and lets the user use the automation and note templates in installed plugins, whether or not those plugins have code.

**Architecture:** A new Rust module reads and checks the JSON files a plugin's manifest lists. It never runs code. `Core` keeps the checked list in memory behind its own lock, and one function, `Core::note_templates`, gives every caller the same note templates. The snapshot and changes carry both kinds to the window. The existing plugin, Automations and Note templates screens show them.

**Tech Stack:** Rust (serde, Tauri v2), plain ES modules, `node:test`, Playwright browser checks. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-01-plugin-templates-design.md` (approved). Read it with this plan; § numbers below refer to it.

## Global Constraints

- **Before Task 1:** `origin/workspace-app` is merged, Meetings is built from `2026-12-01-compact-meetings-side-panel.md`, and `make check` and `E2E parity` pass, apart from known failures. If not, stop and report; neither job is part of this plan. Find code by the names given here, not by line number.
- Before code work, load `.ai-run/guides/architecture/architecture.md`, `development/development-practices.md` and `testing/testing-patterns.md`. Load `quality-gates.md` before running checks and `standards/git-workflow.md` before committing.
- Reading, listing, installing or updating a template never runs plugin code or AI. Templates add no permissions, sheet lines or `sheetHash` input.
- Limits: 20 templates in a plugin, 256 KB (262,144 bytes) per file. Name 1–80 characters, description up to 300. Other limits are today's.
- Full id: `plugin.<plugin id>.<template id>`. `plugin:<id>` still means a tab drawn by plugin code.
- Plugin changes never rewrite automations, copies, notes, rules, the default, pins or meeting choices.
- There is no new Tauri command, workspace operation, role, AI run or dependency. `plugins_request` keeps its caller check first. Nothing new in the snapshot holds credentials or secrets.
- Exact copy: "From <plugin>", "From plugins", "Plugin template", "Edit a copy", "View", "Read", "This plugin has no code and asks for no permissions.", "Not available. Using Meeting notes.", "Not available. Using your default template."
- Every template or plugin value in the window goes through `escapeHtml` (`e`). Workspace changes go through `mutate`.
- Default and Compact both get these screens. Other screens don't change.
- Use invented people and plugins in tests. Keep other assistants' names out of tracked files and commits (`git grep` before each commit).
- Never drive the user's real desktop. Approval to run this plan covers its local commits, but not a push, PR or publish. End each commit message with the session's attribution line. The first commit also adds the design and this plan.

**Commands used below** (run from the repo root):
- `RUST <filter>` = `(cd src-tauri && cargo test <filter>)`
- `FIXTURES` = `(cd src-tauri && UPDATE_CONTRACT_FIXTURES=1 cargo test contract_fixtures)`, then `git diff --stat -- ui/test/fixtures/contract`. Only the fixtures named in the task may change.
- `E2E <set>` = `WORKSPACE_E2E_ONLY=<set> node ui/test/browser/workspace-e2e.mjs`

The known Rust failure is `ai::profiles::tests::detects_native_and_codemie_states_and_caches`. Report it by name if it still fails. Any other failure is new.

## Review Focus

1. **The default template is missing and the user adds a rule:** the new rule uses Meeting notes instead of failing. (Task 7)
2. **The user edits a summary automation whose template is missing:** the editor shows it as not available. It never switches to another template by itself. (Task 7)
3. **Two plugin changes finish close together:** the list matches the last change, even if the first read was slower. (Task 3)
4. **A template keyword contains a comma:** it's split before the details are shown, as the editor would do on save. (Task 1)
5. **An ignored field has the wrong type, such as `"senders": 5`:** it's still ignored, and the template works. (Task 1)

## Files

| File | Responsibility |
|---|---|
| Create `src-tauri/src/plugins/templates.rs` | Read and check one plugin's templates, and read those of every plugin that is on |
| `plugins/manifest.rs`, `install.rs`, `testkit.rs`, `mod.rs` | The manifest field, checks for installed plugins, and test plugins |
| `plugins/commands.rs` | The plugin pages' template views, and updating the list after a change |
| Create `src-tauri/src/workspace/plugin_templates.rs` | `Core`'s list in memory, and the one note template function |
| `workspace/{mod,models,changes}.rs` | Startup, snapshot and changes |
| `workspace/meetings/{templates,library_ops,notes_ops,notes_job,round}.rs`, `workspace/automations/{mod,rules,engine,run}.rs` | The shared list, reserved ids, Undo, and field checks used in more than one place |
| Create `ui/workspace/plugin-templates-model.js` | Pure helpers: labels, and which of the user's choices use a template |
| `ui/workspace/{view-automations,automations-controller}.js` | Plugin automation templates |
| `ui/workspace/{view-settings-meetings,settings-meetings-editors,meetings-settings-controller,view-meeting-tabs}.js` | Plugin note templates |
| `ui/workspace/{settings-plugins,changes,app}.js`, `workspace.css` | Plugin pages, changes and wiring |

In the tables below, "Rust paths" are under `src-tauri/src/`.

---

### Task 1: Read and check a plugin's templates

**Files:**
- Create: `src-tauri/src/plugins/templates.rs`
- Modify (Rust paths): `plugins/{mod,manifest,testkit}.rs`, `workspace/meetings/{templates,library_ops}.rs`, `workspace/automations/{mod,rules}.rs`
- Test: `mod tests` in `plugins/templates.rs` and `plugins/manifest.rs`

**Interfaces — produces:**
- `Manifest.templates: Option<serde_json::Value>`, kept as written. `parse_manifest` never refuses it. `manifest::template_file(dir: &Path, rel: &str) -> Result<PathBuf, ManifestError>` is `inside_plugin(.., Entry::File)`, returning the real path.
- In `plugins/templates.rs`, all `pub(crate)`, serialized in camelCase:

```rust
pub const PREFIX: &str = "plugin.";
pub const MAX_TEMPLATES: usize = 20;
pub const MAX_BYTES: u64 = 256 * 1024;
pub fn full_id(plugin: &str, id: &str) -> String;          // "plugin.<plugin>.<id>"
pub struct AutomationTemplate { id: String, plugin_id: String, plugin_name: String, name: String, description: String, automation: AutomationBody }
pub struct AutomationBody { name: String, trigger: Trigger, read: ReadSet, prompt: String, deliver: Deliver, catch_up: bool }
pub struct Problem { file: String, reason: String }        // file: "echo-plugin.json" for a bad list
#[derive(Default)]
pub struct Checked { automations: Vec<AutomationTemplate>, notes: Vec<Template>, problems: Vec<Problem> }
pub fn check(dir: &Path, m: &Manifest) -> Checked;
```

- `Template` gains `plugin_id: Option<String>` and `plugin_name: Option<String>`. Both are left out of the JSON when `None` (`skip_serializing_if`) and aren't in `body()`. Its new kind is `plugin`. `from_record` sets both to `None` and still turns an unknown kind into `custom`.
- The section, color and icon checks move from `template_save` into `pub(crate)` functions in `meetings/templates.rs`, along with `NAME_MAX`, `BLURB_MAX` and `PROMPT_MAX`. `template_save`'s messages don't change.
- `automations::rules` exposes `Automation`, `AutomationBody`'s field types and `validate` as `pub(crate)`, re-exported from `automations/mod.rs`. `workspace/mod.rs` makes `automations` `pub(crate)`.
- `testkit::write_templates(dir: &Path, files: &[(&str, Value)])` writes the JSON files and adds their paths to the plugin's manifest. `testkit::write_plain(dir: &Path, manifest: Value)` writes a plugin without `main.js` or `client.js`.

- [ ] **Step 1: Write the failing tests.** Use a helper, `checked(files: &[(&str, Value)]) -> Checked`, for plugin id `people` named `People templates`. `auto(body)` and `note(body)` wrap a body with the right `type`, an `id` and a `name`.

```rust
#[test]
fn reads_both_kinds_with_full_ids_and_only_the_listed_fields() {
    let c = checked(&[
        ("templates/hr.json", json!({"type": "automation", "id": "hr", "name": " HR replies ", "category": "HR",
            "automation": {"trigger": {"kind": "event", "event": "mail_from", "senders": 5, "keywords": ["leave, holiday"]},
                "read": {"triggerConversation": true, "mailFromSenderDays": 3}, "prompt": "Use the first rule that fits.",
                "deliver": {"today": true, "draftReply": true, "createTasks": true, "send": true}, "catchUp": true,
                "ai": {"profile": "x"}, "capUsd": "free", "enabled": false, "template": "inbox-triage"}})),
        ("templates/feedback.json", json!({"type": "note", "id": "feedback", "name": "1:1 feedback",
            "note": {"prompt": "Write feedback from {{transcript}}", "extractTasks": false, "skillPath": "/tmp/SKILL.md"}})),
    ]);
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    let a = &c.automations[0];
    assert_eq!((a.id.as_str(), a.name.as_str(), a.plugin_name.as_str()), ("plugin.people.hr", "HR replies", "People templates"));
    assert_eq!(serde_json::to_value(&a.automation).unwrap(), json!({
        "name": "HR replies",
        "trigger": {"kind": "event", "event": "mail_from", "senders": [], "keywords": ["leave", "holiday"]},
        "read": {"calendarToday": false, "needsReply": false, "triggerConversation": true,
            "mailFromSenderDays": 7, "commitmentsNotes": false, "recentMessages": false},
        "prompt": "Use the first rule that fits.",
        "deliver": {"today": true, "notify": false, "draftReply": true, "createTasks": true, "meetingSummary": null},
        "catchUp": false}));
    let n = &c.notes[0];
    assert_eq!((n.id.as_str(), n.kind.as_str(), n.extract_tasks), ("plugin.people.feedback", "plugin", false));
    assert_eq!((&n.skill_path, n.plugin_id.as_deref()), (&None, Some("people")));
}
```

Then add these tests:

| Test | Asserts |
|---|---|
| `one_bad_file_hides_only_itself` | With one good note template, each of these gives one problem that names its file, and the good one is still there: a missing file, `../out.json`, a link to a file outside the plugin, a folder, invalid JSON, a JSON list, invalid UTF-8, type `theme`, trigger kind `webhook`, event `file_added`, id `Bad.Id`, an empty name, an 81-character name, a 301-character description, a note without a prompt, and note id `meeting-notes` |
| `size_is_checked_before_reading` | A 262,144-byte file works. A 262,145-byte sparse file (`File::set_len`) is a problem, and the reason says 256 KB |
| `a_bad_list_offers_nothing_but_the_manifest_still_parses` | For `"x"`, `[1]` and 21 paths, `parse_manifest` is `Ok`, both lists are empty, and the one problem's file is `echo-plugin.json`. No `templates`, or `null`, gives `Checked::default()` |
| `a_shared_id_hides_every_template_with_it` | Two files with the id `same`, one of each type, and one more: two problems, and only the other template is offered. The result is the same with the files in reverse order. Listing the same path twice also gives two problems |
| `options_the_editor_would_drop_are_problems` | Problems: `draftReply` on a schedule; `createTasks` on a schedule that reads no messages; `today`, `notify` or `draftReply` with `meetingSummary` |
| `values_match_what_the_editor_saves` | A schedule gets sorted, unique `days`, `triggerConversation` false and `mailFromSenderDays` 0. `draftReply` on mail or Teams sets `triggerConversation`. An event gets `catchUp` false. Meeting and critical events keep no senders |
| `a_summary_names_a_built_in_or_a_valid_note_of_its_own` | `formal-summary` stays. `feedback` becomes `plugin.people.feedback`, wherever its file is in the list. An unknown id, a bad note's id, another plugin's full id, and an id shared by two notes are problems |
| `limits_match_saving_your_own` | A color of `red`, an icon of `A B`, 21 sections, a 50,001-character note prompt and a 4,001-character automation prompt are problems. Missing optional fields get `Template::default()` values |

- [ ] **Step 2: Run** `RUST plugins::templates`. Expected: FAIL, because the module doesn't exist.
- [ ] **Step 3: Implement.** For each listed path, call `template_file`, check the size, and read at most `MAX_BYTES + 1` bytes. Parse a `Value` and build the known fields from it. Remove `senders` before reading `Trigger`, so a bad type can't fail it.

Work in this order: read every file → treat every template that shares an id as a problem → check notes → check automations, because a summary can use a checked note. To check an automation, change it to the values the editor would save (as `toAutomation` does, including splitting keywords on `,`, `;` and new lines) and run `Automation::normalize`. Then run `rules::validate` on a copy with a stand-in sender for `mail_from` (`example.com`) or `chat_from` (`Ann Lee`), and the built-in and checked plugin note templates. Finally, add the problem for deliveries that don't fit a summary. Reasons are plain sentences with no absolute paths.

- [ ] **Step 4: Run** `RUST plugins::`, `RUST workspace::meetings` and `RUST workspace::automations`. Expected: PASS. Run `make fmt-check` and `make lint`. Expected: exit 0. Until Task 2, put `#[allow(dead_code)]` on the `templates` module only if lint needs it. Task 2 removes it.
- [ ] **Step 5: Commit** `feat(plugins): read and check the templates a plugin lists`, including the design and this plan.

---

### Task 2: One note template list for all of Connect

**Files:**
- Create: `src-tauri/src/workspace/plugin_templates.rs`
- Modify (Rust paths): `plugins/{install,templates}.rs`, `workspace/{mod,models,changes}.rs`, `workspace/meetings/{templates,library_ops,notes_ops,notes_job,round}.rs`, `workspace/automations/{engine,run}.rs`; also `ui/workspace/changes.js` and `ui/test/fixtures/workspace-fixture.mjs`
- Test: `mod tests` in the new file, `meetings/notes_tests.rs`, `automations/{engine,run}.rs`, `changes.rs`, `ui/test/changes.test.mjs`

**Interfaces:**
- **Uses:** Task 1's `check`, `Checked`, `AutomationTemplate` and `PREFIX`.
- **Produces:**
  - `plugins::templates::active(paths: &PluginPaths) -> Result<Active>`, where `Active { automations, notes }` has both lists sorted by plugin name, template name (ignoring case) and id. It returns `Err` only when the registry can't be read. It includes plugins that are on, whose installed manifest can be read and passes `install::admit`. Any other plugin is skipped with a log line.
  - `Core.plugin_templates: RwLock<Arc<Active>>` and `Core.template_refresh: Mutex<()>`.
  - `Core::refresh_plugin_templates(&self)` holds `template_refresh` while it reads and swaps the list. On `Err`, it logs the error and keeps the old list. It never takes the repository lock or holds the `RwLock` while reading files, so callers may hold the repository lock when they read the list.
  - `Core::plugin_templates(&self) -> Arc<Active>` copies the `Arc` and releases the lock at once.
  - `Core::note_templates(&self, records: &[Record]) -> Vec<Template>` is `templates::all(records)` followed by the plugin notes.
  - `AutoNotes::read(r, c, jobs, templates: Vec<Template>)`. Both of its callers pass `core.note_templates(..)` for `PERSONAL`.
  - The snapshot and changes get `automationTemplates: AutomationTemplate[]`. `noteTemplates` includes plugin notes.
  - `meeting_rule_save` takes `restore: true` (used in Task 7).
  - Test helper: `plugin_templates::testing::install(core: &Core, id: &str, files: &[(&str, Value)])` installs a plugin from a local market, turns it on and refreshes the list.

- [ ] **Step 1: Write failing tests for the list**, in `plugin_templates.rs`:

| Test | Asserts |
|---|---|
| `plugin_notes_follow_the_users_own_in_order` | Built-ins, the user's own and skills, then plugin notes in the order above |
| `a_record_never_replaces_a_plugin_template` | A `note_template` record stored as `plugin.people.feedback` isn't in the list. The plugin's version is there once. `templates::all` filters out records whose ids start with `PREFIX` |
| `off_removed_unreadable_and_refused_plugins_offer_nothing` | Templates disappear when the plugin is off or removed, its manifest is broken, or its installed manifest now lists `requires: ["threads"]`. A second, good plugin keeps its templates |
| `an_unreadable_registry_keeps_the_list` | After writing `{` to the registry, `refresh_plugin_templates` leaves both lists unchanged |
| `every_workspace_gets_them` | With another workspace selected, the snapshot still has both lists |

- [ ] **Step 2: Write a failing test for each caller.** With only `plugin.people.feedback` installed, each caller accepts it. Turn the plugin off and refresh the list. Then check the fallback:

| Caller | With the plugin on | With the plugin off |
|---|---|---|
| `notes_ops` Make notes | Queues a job with that id | Error "Choose a note template." |
| `notes_ops` meeting choice | Saves the id | `resolve` uses the rule, then the default; the saved id stays |
| `notes_job::notes_plan` | The run uses the plugin's prompt | A job queued while it was on fails with `template_gone`'s error, and the runner isn't called |
| `notes_job::queue_pending_notes` | Queues the waiting notes | Does what it does today for a deleted template, and queues nothing with another template |
| `AutoNotes` from `auto_notes_after_save` and from `round.rs` | Queues the rule's plugin template | The rule still makes notes, with the default. If the default is the missing one, it uses `meeting-notes` |
| `library_ops::rule_save` | Saves the rule | A new or changed choice is refused |
| `engine.rs` `automation_save` | Saves a `meetingSummary` with that id | Refuses to save that choice |
| `run.rs` summary run | Queues a notes job with that id | Skips with "This note template no longer exists. Choose another one." |
| `mod.rs` snapshot and `changes.rs` changes | Both lists are there, and equal | Both lists are empty of plugin templates, even when the changes' revision is the same |

The automatic notes test also changes the installed file's prompt and refreshes the list. The next run uses the new prompt, and nothing ran before it.

- [ ] **Step 3: Write failing tests for saving.** `template_save` and `template_delete` refuse `plugin.people.feedback` with code `validation` and "Plugin templates can't be changed. Edit a copy instead.", and write nothing. `meeting_rule_save` with `restore: true` and no existing rule accepts a missing id that starts with `plugin.`. It refuses a missing id that starts with anything else, any missing id without `restore`, and any missing id if the rule already exists.
- [ ] **Step 4: Write the failing contract test** `contract_fixtures_plugin_templates`. It writes `plugin-templates.json` as `{noteTemplates, automationTemplates}`, taken from a real snapshot. The `people` plugin has one note template and these automation templates: mail with a reply draft, Teams, critical, schedule, and meeting summary. In `changes.test.mjs`, check that a change replaces `automationTemplates` as a whole.
- [ ] **Step 5: Run** `RUST plugin_templates` and `RUST workspace::`. Expected: FAIL, because the functions and field don't exist.
- [ ] **Step 6: Implement.** Replace every production call to `templates::all` except the one in `Core::note_templates`. Check with `rg -n "templates::all\(" src-tauri/src`: every other match must be in a test. Add `automationTemplates` to `Snapshot`, changes and their field lists in tests, and to `WHOLE` in `changes.js`. `buildSnapshot` starts with `automationTemplates: []`.
- [ ] **Step 7: Run** `FIXTURES`. Expected changes: `plugin-templates.json` is new and `changes-since.json` gains `automationTemplates: []`. Built-in note templates don't change, because the plugin fields are left out. Then run `RUST workspace::`, `npm test`, `make fmt-check` and `make lint`. Expected: PASS.
- [ ] **Step 8: Commit** `feat(workspace): one note template list, with plugin templates in it`.

---

### Task 3: Keep the list up to date

**Files:**
- Modify (Rust paths): `workspace/mod.rs`, `workspace/plugin_templates.rs`, `plugins/{commands,manager}.rs`
- Test: `mod tests` in `plugins/commands.rs`, `plugins/manager.rs`, `plugins/install.rs` and `workspace/plugin_templates.rs`

**Interfaces:**
- **Uses:** `Core::refresh_plugin_templates`.
- **Produces:** `commands::changed(core: &Core, paths: &PluginPaths, git: &dyn Git, op: &str, data: Value) -> Result<Value>`. It runs `install`, `update`, `set_enabled`, `remove` or `registry_reset`. `remove` still goes through `remove_then_forget`. After a success, it refreshes the list, emits `workspace:changed` and returns the answer.

- [ ] **Step 1: Write the failing tests:**

| Test | Asserts |
|---|---|
| `templates_are_there_when_the_answer_comes` | After `changed` answers, without starting a plugin manager: install adds the template, an update changes its prompt and drops another template, off hides it, on brings it back, and remove hides it. `registry_reset` on a broken registry leaves none, because plugins taken back are off. Each change emits `workspace:changed` once |
| `a_refused_change_refreshes_nothing` | When an install fails, the list stays the same `Arc` (`Arc::ptr_eq`) and nothing is emitted |
| `core_opens_with_the_templates_of_plugins_that_are_on` | A new `Core` on the same data folder has the templates before `start()` is called |
| `the_last_change_wins` | A `#[cfg(test)]` hook holds the first refresh after it has read its files. The plugin is then turned off, and a second refresh starts. Once the first is released, both finish and the list is empty |
| `a_templates_only_plugin_installs_loads_updates_and_goes` (manager) | With `write_plain` and an empty sheet, install, `reload`, update, off, on and remove all work. While it's on, it's in `loaded()` and `problems()` is empty |
| `code_and_templates_fail_separately` (manager) | A plugin whose `main.js` throws is in `problems()`, and its template is still offered. A plugin with a bad template loads its code |
| `a_code_only_plugin_is_as_before` (manager) | It loads, and neither list has a template from it |
| `templates_never_change_consent` (install) | `sheet_hash` is the same with and without templates. An update that only adds templates returns `Outcome::Installed` without asking. A template problem doesn't block installing, updating or turning on |

For events, add a `#[cfg(test)]` counter beside `analytics_events` that counts `workspace:changed` in `Core::emit`.

- [ ] **Step 2: Run** `RUST plugins::` and `RUST plugin_templates`. Expected: FAIL on the new tests. `a_code_only_plugin_is_as_before` and `templates_never_change_consent` may already pass. If the templates-only plugin fails at any step, the spec's reading of the code was wrong: fix that step here and report it.
- [ ] **Step 3: Implement.** `Core::open_with` builds its `Core`, refreshes the list, then returns, so both the app and the tour are covered. `plugins_request` calls `changed` in its blocking work, then calls `on_registry_change` as today. After `quiesce` and `resume`, the data folder is the same, so nothing more is needed there.
- [ ] **Step 4: Run** `RUST plugins::` and `RUST workspace::`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(plugins): refresh templates at startup and after every plugin change`.

---

### Task 4: Automation templates on screen

**Files:**
- Create: `ui/workspace/plugin-templates-model.js`, `ui/test/plugin-templates-model.test.mjs`
- Modify: `ui/workspace/view-automations.js`, `ui/workspace/automations-controller.js`
- Test: `ui/test/automations.test.mjs`, `ui/test/automations-controller.test.mjs`, `ui/test/browser/automations-checks.mjs`

**Interfaces:**
- **Uses:** `automationTemplates` and `plugin-templates.json` from Task 2.
- **Produces:**
  - `automationTemplatesOf(s) -> AutomationTemplate[]`, which is `[]` if the field is missing.
  - `isPluginTemplate(id) -> boolean`, true if the id starts with `plugin.`.
  - `fromPlugin(t) -> string`, which is `From <pluginName>` without escaping.
  - `galleryTemplates(s)` in `view-automations.js`: the 8 `TEMPLATES`, then the plugin ones with `iconName: 'puzzle'`. Both the gallery and the controller use it.

- [ ] **Step 1: Write the failing tests.**

```js
test('what a plugin template shows is what the editor saves', () => {
  for (const t of fixture.automationTemplates) {
    const saved = toAutomation(draftFromAutomation(t.automation));
    for (const key of ['name', 'trigger', 'read', 'prompt', 'deliver', 'catchUp']) {
      assert.deepEqual(saved[key], t.automation[key], `${t.id}: ${key}`);
    }
  }
});
```

Here `fixture` is `plugin-templates.json`. Also test that:
- The gallery shows the 8 built-in cards first, with the same markup as today, then the plugin cards in their list order. Each plugin card shows "From People templates".
- A name, description or plugin name of `<img src=x onerror=alert(1)>` appears as text, with no `<img`.
- `automation-template` with a plugin id opens the editor with `template` set to the full id, no senders, no profile, model or cost limit, and `enabled: true`. It makes no `mutate` call. An id that's no longer there throws "This template is no longer there."
- After the template goes away, the saved automation and its editor draft are the same.

- [ ] **Step 2: Run** `node --test ui/test/plugin-templates-model.test.mjs ui/test/automations.test.mjs ui/test/automations-controller.test.mjs`. Expected: FAIL on the new tests.
- [ ] **Step 3: Implement** the functions above. The 8 built-in templates stay in `TEMPLATES`.
- [ ] **Step 4:** Add a browser check in both views: open Automations › Templates, choose the mail template, see the sender error on Save (the mocked native side returns `rules::validate`'s error with field `senders`), add `example.com`, and save. The saved data has the full template id. Run `npm test` and `E2E automations`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(automations): use automation templates from plugins`.

---

### Task 5: Note templates on screen

**Files:**
- Modify: `ui/workspace/{view-settings-meetings,settings-meetings-editors,meetings-settings-controller,view-meeting-tabs}.js`, `ui/workspace/app.js`
- Test: `ui/test/settings-meetings.test.mjs`, `ui/test/meetings-model.test.mjs`, `ui/test/browser/{meetings-settings-checks,meetings-view-checks,meetings-default-checks}.mjs`

**Interfaces:**
- **Uses:** `fromPlugin` and `isPluginTemplate` from Task 4, and `kind: 'plugin'`, `pluginId` and `pluginName` on note templates.
- **Produces:**
  - `templateReader(s, id)` in `settings-meetings-editors.js` draws the read-only View screen.
  - View state `v.view: string | null` in the settings controller, separate from `v.edit`. Opening either one clears the other.
  - Actions `meetings-settings-tpl-view` and `meetings-settings-tpl-view-close`. **Edit a copy** uses today's `meetings-settings-tpl-dup`.

- [ ] **Step 1: Write the failing tests:**

| Where | Asserts |
|---|---|
| Note templates | "From plugins" comes after Skills, and each card shows its plugin's name. With no plugin templates, the page is the same as today. Plugin cards have View, Edit a copy, Make default and Pin (or Unpin), but no Edit, Reset or Delete |
| View | Shows the name, description, plugin name, instructions, sections and whether it finds tasks, plus Edit a copy and a way back. It has no fields or Save button. If the template goes away while open, it shows the existing "This template is no longer there" message |
| Edit a copy | Sends one `template_save` with `kind: 'custom'`, no `id`, and the same prompt, sections, tasks setting, color and icon. The name ends with " (copy)". It opens the copy and closes View. The default, rules and pins don't change |
| Template menu | Plugin templates are under "From plugins", and each shows its plugin's name |
| Make notes | Each plugin template shows "From <plugin>", and the chosen full id is sent |
| Documents | A document says "Plugin template" if its template has kind `plugin`, or is missing and its id starts with `plugin.`. Other missing ids say "Template no longer available", never "Built-in template". Templates that are still there keep their labels |
| Links | A document's link opens View for a plugin template, and its label is "View the template". For a missing template, it shows the existing message. If another template has unsaved changes, it asks first, as today |
| Unsafe text | HTML in a template or plugin name, description or prompt appears as text on every screen above |

- [ ] **Step 2: Run** `node --test ui/test/settings-meetings.test.mjs ui/test/meetings-model.test.mjs`. Expected: FAIL on the new tests.
- [ ] **Step 3: Implement.** `editTemplate(id)` sends a plugin template to View, so every link that opens the editor is covered, including the one `settings-tab` handles with `data-template`. It still asks before discarding changes. `leaveEditor` and `meetingsSettingsHeader` also handle `v.view`.
- [ ] **Step 4:** Add browser checks in both views: View, Edit a copy, the template menu, Make notes, and pinning in Compact. A pinned `plugin.people.feedback` shows that template's document tab, beside a pinned `plugin:people` tab drawn by the plugin. Run `npm test`, `E2E meetings-settings`, `E2E meetings`, `E2E meetings-view` and `E2E parity`. Expected: PASS. If `parity` fails, stop and report: with no plugin templates, only documents whose template is missing may look different.
- [ ] **Step 5: Commit** `feat(meetings): use note templates from plugins`.

---

### Task 6: Templates on the plugin pages

**Files:**
- Modify: `src-tauri/src/plugins/{commands,templates}.rs`, `ui/workspace/settings-plugins.js`, `ui/workspace/view-automations.js`, `ui/workspace/workspace.css`
- Test: `mod tests` in `commands.rs`, `ui/test/settings-plugins.test.mjs`, `ui/test/browser/plugins-checks.mjs`

**Interfaces:**
- **Uses:** `check` and `Checked` from Task 1.
- **Produces:**
  - `DetailView` and `InstalledView` get `hasCode: boolean` (true if there is a `main` or `client`) and `templates: {automations, notes, problems}`, which is `Checked`. If the manifest can't be read, `templates` is empty. `hasCode` is true in that case, so the screen never says a plugin it couldn't read has no code. `OfferView` and `catalog` don't change, so lists of offered plugins never read template files.
  - `inspect` reads the fetched marketplace copy, and the installed views read the installed version, whether or not the plugin is on.
  - `readsSentence(read)` in `view-automations.js` says what an automation reads, in the editor's own words, for example "Reads the conversation and commitments."
  - `templatesSection(p, {installed}) -> string` in `settings-plugins.js`.

- [ ] **Step 1: Write the failing Rust tests.** `inspect` returns the full text of both kinds and any problems, and installs nothing. After a local marketplace changes, `inspect` shows the new text, and `installed` still shows the installed text until the plugin is updated. A plugin that's off still lists its installed templates. `catalog` has neither new field.
- [ ] **Step 2: Write the failing window tests:**

| Screen | Asserts |
|---|---|
| Marketplace page | Templates comes before "What it asks for". Each row shows the name, type and description. An automation also shows its trigger, what it reads and what it delivers. A note template says it reads the meeting transcript and makes a document. Read is a `<details>` that holds the full instructions as text, plus the settings |
| Problems | Each shows its file and reason. Install and the on/off switch still work |
| No code | "This plugin has no code and asks for no permissions." replaces the empty permission sheet, only when `hasCode` is false and the sheet is empty |
| Install window | Says "Adds 2 templates." (or "Adds 1 template.") outside the permission list. An empty sheet can be submitted. A sheet with permissions still needs every box ticked |
| Installed page | Has the same section, with links to Automations › Templates (`automations-tab`, `templates`) and Note templates (`settings-tab`, `meetings-templates`). Each link shows only if the plugin has that kind. When off, it says "Turn the plugin on to use its templates." and has no links |
| No templates | If there are no templates and no problems, the page is the same as today, apart from the "no code" sentence |
| Unsafe text | HTML in any template field, file name or reason appears as text |

- [ ] **Step 3: Run** `RUST plugins::commands` and `node --test ui/test/settings-plugins.test.mjs`. Expected: FAIL on the new tests.
- [ ] **Step 4: Implement.** In `contract_fixtures`, give the `standup` plugin one automation template, one note template and one bad file. Run `FIXTURES`. Expected changes: `plugins-inspect.json`, `plugins-installed.json`, `plugins-installed-adopted.json` and `plugin-settings.json`. `plugins-host-phrases.json` may change only if adding files moved its package hash. Other fixtures don't change.
- [ ] **Step 5:** Add browser checks: read a template before installing (the only plugin requests so far are the ones that read), install a templates-only plugin, and see a plugin that has both code and a bad template. Check at phone width that long instructions wrap without scrolling the page sideways. Run `npm test`, `RUST plugins::` and `E2E plugins`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(plugins): show a plugin's templates before and after installing`.

---

### Task 7: When a template is missing

**Files:**
- Modify: `ui/workspace/{plugin-templates-model,settings-plugins,app,view-settings-meetings,meetings-settings-controller,view-automations}.js`
- Test: `ui/test/{plugin-templates-model,settings-plugins,settings-meetings,automations}.test.mjs`, `ui/test/browser/plugins-checks.mjs`

**Interfaces:**
- **Uses:** `isPluginTemplate` from Task 4, and `meeting_rule_save {restore: true}` from Task 2.
- **Produces:**
  - `usesOf(s, ids) -> {default: boolean, rules: number, pins: number, automations: string[]}` counts the choices that use any of those note template ids. `automations` holds the names of the automations whose `deliver.meetingSummary` uses one. Meeting choices aren't counted.
  - `lostUses(before, after)` is `usesOf(after, ids)` for the plugin note ids in `before.noteTemplates` that aren't in `after.noteTemplates`.
  - `usesText(uses) -> string` is `''` if nothing is affected. Otherwise, it lists each affected choice and what happens now.
  - `createPluginsController` takes two new functions: `snapshot()`, which returns the current snapshot, and `refresh()`, which returns a promise that resolves once the window has a snapshot at least as new as the call.

Exact text from `usesText`, with the parts that apply joined by spaces:
- "Your default template isn’t available, so Connect uses Meeting notes."
- "1 rule uses your default template." / "2 rules use your default template."
- "1 pinned tab is hidden." / "2 pinned tabs are hidden."
- "“Weekly summary” will skip its runs." / "“Weekly summary” and “Client summary” will skip their runs."

- [ ] **Step 1: Write the failing model tests.** Cover each choice, several at once, no affected choices, a meeting choice that isn't counted, and a template that's still there. With the template missing and then back, the snapshot's settings, rules and automations are the same objects before and after, and all of them use it again.
- [ ] **Step 2: Write the failing screen tests:**

| What happens | Asserts |
|---|---|
| Turn off, or update and lose a template | After the request and `refresh()`, the toast is the usual message, then `usesText`. If nothing was lost, the toast is the same as today. An update that asks for agreement first shows the text only once the update is done |
| `refresh()` fails after a change that worked | The usual success message shows. The change isn't reported as failed |
| Remove | The existing confirmation shows `usesText` for all of that plugin's note ids. Before the user confirms, no request is sent. The toast afterwards is the same as today |
| Default missing | Both default pickers (Note templates, and "Otherwise use" under Rules) keep the missing id selected and say "Not available. Using Meeting notes." |
| Rule's template missing | Its picker keeps the missing id and says "Not available. Using your default template." "A template that is gone" isn't used any more |
| Add rule with a missing default | It sends `template: 'meeting-notes'` |
| Undo after deleting a rule | It sends the rule with `restore: true` |
| Pins | A hidden pin is kept when another is pinned or unpinned |
| Summary automation's card | It says "Note template not available" instead of "meeting summary" |
| Summary automation's editor | The missing id is the selected choice, labelled "Not available" (today `summaryOptions` adds it as "<id> (not found)"). Saving without a change sends that same id, so Connect returns its "Choose a note template." error. No other template is chosen |

- [ ] **Step 3: Run** `node --test ui/test/plugin-templates-model.test.mjs ui/test/settings-plugins.test.mjs ui/test/settings-meetings.test.mjs ui/test/automations.test.mjs`. Expected: FAIL on the new tests.
- [ ] **Step 4: Implement.** In `app.js`, `refresh` is `() => store.refreshAfter(performance.now())` and `snapshot` is `snap`. Take `before` just before sending the request. Wait for `refresh()` before working out what was lost. Don't change any setting, rule, pin or automation.
- [ ] **Step 5:** Add a browser check: a plugin note template is the default, used in a rule, pinned and used by a summary automation. Turn the plugin off and see all four in the message and the new text in Settings. Turn it back on and see all four use it again. The only requests that change anything are the two `set_enabled` ones. Run `npm test`, `E2E plugins`, `E2E meetings-settings` and `E2E automations`. Expected: PASS.
- [ ] **Step 6: Commit** `feat(plugins): say what a missing template affects, and keep the user's choices`.

---

### Task 8: All checks, the tour and the docs

**Files:**
- Create: `scripts/tour/plugins/people-templates/`, with a manifest, one automation template and one note template, and no code
- Modify: `scripts/tour/seed.mjs`, `src-tauri/src/commands/tour/seed.rs`, `ui/workspace/tour/{script,coverage}.js`, `ui/test/tour.test.mjs`, `.ai-run/guides/architecture/architecture.md`, `.ai-run/guides/testing/testing-patterns.md`, `prototypes/milestone-2/{DESIGN,PLUGIN-ENGINE}.md`

- [ ] **Step 1: Write the failing tour tests.** Add three stops with the next free ids: Automations › Templates with the plugin card; Note templates with "From plugins"; and the plugin's page with its Templates section and the "no code" sentence. Each has its own coverage row. Follow T84–T87: each stop starts from a state in which its checks fail. The tour runs no AI and changes no plugins. Run `node --test ui/test/tour.test.mjs`. Expected: FAIL because the stops don't exist.
- [ ] **Step 2: Implement** the stops and the test plugin. The seeder lists plugin files from the top folder only, so `seed.mjs` must also include files in `templates/`, and `install_plugins` must create each file's parent folder before writing it. Run `node --test ui/test/tour.test.mjs` and `RUST --features tour commands::tour`. Expected: PASS.
- [ ] **Step 3: Update the docs.**
  - **Architecture guide:** the reader, the list and its locks, `Core::note_templates` as the only list to use, the ids, and when the list is refreshed.
  - **Testing guide:** `plugin-templates.json`, and the test helpers.
  - **Plugin documents:** a short description of the `templates` field and the file fields Connect reads. Don't write a guide for authors.
- [ ] **Step 4: Check each success criterion.** For each of the spec's nine, write down the tests that prove it. If one has no test, add the test to the task that owns the code and run that task's checks again. Put the list in the final report, not in a file.
- [ ] **Step 5: Run all checks:** `make check`, the full browser run (`node ui/test/browser/workspace-e2e.mjs`, in the background), `E2E parity`, `make tour` and `git diff --check`. Expected: PASS, apart from known failures, each reported by name with its output. If `make check` stops at the known Rust failure, also run `(cd src-tauri && cargo test -- --skip ai::profiles::tests::detects_native_and_codemie_states_and_caches)` and report both results. Look at the new tour screenshots.
- [ ] **Step 6: Commit** `test: plugin templates in the tour, and their docs`. Report the results, the criteria list, the screenshots and anything not checked. Don't push.
