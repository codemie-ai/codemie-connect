# CodeMie plugin Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A CodeMie plugin for Connect (chat, assistants, skills, analytics) on top of a new, narrow `ctx.codemie` service in Connect.

**Architecture:** Connect gets one Rust module that owns the sign-in, a fixed list of operations and every write to disk; its window shows the dialogs. The plugin owns all pages and talks to the service through `ctx.codemie.call(op, args)`. Tasks 1–5 are in `codemie-connect`, 6–8 in `codemie-connect-plugins`, 9 runs both together.

**Tech Stack:** Rust (Tauri 2, tokio, reqwest, serde_json), plain JavaScript modules, `node:test`, Playwright's Chromium.

**Spec:** `docs/superpowers/specs/2026-12-23-codemie-plugin-design.md`

## Global Constraints

- Branches: `feat/codemie-plugin-service` (Connect) and `codemie-plugin` (plugins). Commit per task; no push, no pull request.
- Both repositories are public: no company names, internal hosts, people or data. Test data is invented: `codemie.example.com`, project `harbor`, people such as Mira Holt.
- The sign-in never appears in an answer to the window, a log line, an error message, the data folder or a request to another origin.
- Every op is checked in this order: grant (`uses.codemie.<chat|files|skills|analytics>`), on screen (S), arguments, confirmation (D).
- No new crate and no new npm package. No `cargo build` or app bundle in this session; `cargo test`, `cargo clippy`, `cargo fmt` and `npm test` are fine.
- Tests never touch the real home folder, the real sign-in or a real CodeMie server.
- A Rust file stays under about 900 lines, a plugin module under about 500.
- Connect's version becomes 3.2.0 and the plugin declares `connect.min` 3.2.0.
- Words shown to people: short, plain, in Connect's voice; the same term for the same thing everywhere.

## Review Focus

- A sign-in that ends in the middle of a chat: the typed text stays, `expired` is shown once, and signing in again lets the same chat go on.
- Stream bytes cut inside a UTF-8 character or a JSON object, or several objects in one chunk, or `}{` inside a string: the text is complete and in order.
- The page reloads or another page is opened while an answer arrives: nothing is lost and nothing is shown twice.
- Two skills with one name, a name the user already has, and a skill whose files the user edited: nothing of the user's is overwritten.
- An account without analytics, or with a feature off (403/404): the page says so in words and the other widgets still load.

---

### Task 1: Sign-in, permission and the confirmed bridge (Connect)

**Files:**
- Create: `src-tauri/src/plugins/services/codemie/{mod.rs,session.rs,api.rs,confirm.rs,testing.rs}`
- Create: `ui/plugins/codemie.js` (the window's side: the confirm loop and the dialogs' content, no DOM access at import)
- Modify: `src-tauri/src/plugins/services/mod.rs` (field `codemie`; `Outside.codemie: codemie::Wire`; `forget` drops the plugin's streams and tokens) and each place that builds `Outside`: `features.rs`, `manager.rs`, `services/events.rs`, `tests/{private_marketplace,echo_plugins,codemie_plugins}.rs`
- Modify: `src-tauri/src/plugins/{commands,capabilities,registry,install}.rs` (`PluginPaths::codemie_account()`, `codemie_state()`; `install::remove` of the last plugin with the grant takes the account with it), `src-tauri/src/commands/codemie_server.rs` (`valid_origin`, `api_base`, organisation preset as `pub(crate)`)
- Modify: `ui/plugins/host.js`, `ui/plugins/frame/messages.js`, `ui/plugins/frame/shim.js`, `ui/workspace/app.js`
- Test: `#[cfg(test)]` in each Rust file; `ui/test/plugin-codemie.test.mjs`, additions to `ui/test/plugin-bridge.test.mjs`

**Interfaces (produces):**

```rust
pub struct Wire { pub home: PathBuf, pub open_browser: Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync> }  // Wire::default(): the user's own; tests: a temp folder and a recorder
pub struct Fail { pub code: &'static str, pub message: String }           // codes: spec, "Service contract"; From<Fail> for WorkspaceError and HostError (the host half's six codes)
pub enum Reply { Value(Value), Confirm { token: String, kind: &'static str, facts: Value } }
pub async fn request(s: &Arc<Services>, id: &str, op: &str, args: Value, on_screen: bool) -> Result<Reply, Fail>;
pub async fn answer(s: &Arc<Services>, id: &str, token: &str, choice: Value) -> Result<Reply, Fail>;  // null: cancelled
pub async fn peek(s: &Arc<Services>, id: &str, token: &str, ask: Value) -> Result<Reply, Fail>;       // more facts for an open dialog, or the next Confirm (sign_in_wait)
// api.rs, used by every later task
pub struct Call<'a> { method, path: Vec<&'a str>, query: Vec<(&'a str, String)>, body: Option<Value>, limit: usize, timeout: Duration }
impl Codemie { async fn json(&self, call: Call<'_>) -> Result<Value, Fail>; async fn open(&self, call: Call<'_>) -> Result<reqwest::Response, Fail>; }
// confirm.rs
fn ask(&self, plugin: &str, kind: &'static str, facts: Value, then: Then) -> Result<Reply, Fail>;      // Then: enum of what runs on a yes, with its checked arguments
```

`plugins_request` ops: `frame_codemie {id, op, args, onScreen}`, `frame_codemie_answer {id, token, choice}`, `frame_codemie_peek {id, token, ask}` → `{value}` or `{confirm}`. They run before the blocking `frame_` branch and drop the running count first, since they touch no data folder. Frame message: `{method: 'codemie', op, args}`. JS: `createCodemieBridge({send, dialogs}).call(rec, op, args, onScreen)`; `dialogs.open(kind, facts, {peek}) → Promise<choice|null>`; `sign_in_wait` calls `peek {wait: true}` and hands on the next `{confirm}`.

- [ ] **Step 1: Write the failing Rust tests**
  - `session.rs`: `the_login_answer_is_read_with_plus_and_slash` (raw base64 with `+`, `/`, `=`); `only_the_expected_cookies_are_kept` (names `_oauth2_proxy*`, `codemie_access_token`; a value with `;` or a control character is refused); `the_listener_takes_a_good_answer_only` (each of these leaves it waiting: a wrong path, a foreign `Host`, `Sec-Fetch-Mode: no-cors`, `Sec-Fetch-Dest: iframe`, 40 KB of headers, an idle connection, an answer `/v1/user` refuses; the good one gets `302 /done`); `a_no_to_the_name_keeps_it_waiting`; `a_taken_ipv6_port_is_not_used`; `the_listener_ends_when_cancelled_and_after_two_minutes`; `another_account_than_last_time_is_said`; `the_account_file_is_private_and_atomic` (0600 in 0700, a link in its place is refused); `a_late_cookie_does_not_bring_back_an_account` (after sign-out, and after another account signed in).
  - `api.rs`: `a_path_part_is_encoded` (`a/../b` and `%2e` stay one part); `ids_are_checked`; `redirects_are_never_followed` (302 → `expired`, the second host sees no request); `access_denied_is_not_expired`; `html_is_expired`; `a_body_over_the_limit_stops`; `the_sign_in_goes_to_its_origin_only`; `cookies_and_the_token_are_never_sent_together` (the token is tried once when cookies are refused); `a_server_on_this_computer_needs_no_proxy`; `an_error_never_holds_the_credential_or_the_address` (Debug and message of `Fail` and `Account`); `nothing_secret_is_logged` (a test logger over a sign-in, a failed upload and a failed report).
  - `confirm.rs`: `a_token_works_once_for_its_plugin`; `a_peek_does_not_use_it_up`; `a_token_ends_after_ten_minutes`; `one_dialog_at_a_time` (`busy`); `a_no_is_cancelled`.
  - `mod.rs`: `each_op_needs_its_grant`; `changing_ops_need_the_page_on_screen`; `unknown_arguments_are_refused`; `sign_in_asks_who_you_are_before_it_saves` (and saves the very answer whose name was shown, though another came meanwhile); `sign_out_forgets_the_account_and_what_was_read`; `a_plugin_turned_off_loses_its_tokens`; `removing_the_last_plugin_with_the_grant_signs_out`; `the_host_half_hears_its_own_six_codes`.
  - `capabilities.rs`: `codemie_is_said_in_words` (one line keyed `codemie`, a sentence per part; no part, an unknown part or a non-object is refused); through `Granted::of`, `an_agreed_codemie_line_grants_its_parts`.
- [ ] **Step 2: Run them, see them fail:** `cd src-tauri && cargo test --offline --lib plugins::services::codemie` → does not compile.
- [ ] **Step 3: Write `api.rs`, `session.rs`, `confirm.rs`, `mod.rs`, the capability and the three ops.** The sheet line's sentences: “Your CodeMie assistants and chats: read them, and send messages as you, with what this plugin knows. Tools that only read run without asking”, “Files you choose: send them to CodeMie, and save files from answers where you say”, “CodeMie skills: read them, and ask to install them. Connect shows every file first”, “CodeMie analytics: read the usage your account can see. For an admin that includes other people’s”.
- [ ] **Step 4: Run them, see them pass;** the local-server tests need the run outside the sandbox.
- [ ] **Step 5: Write the failing window tests:** a frame's `codemie` call goes out with the frame's own id and `onScreen`; a frame that opens a sheet on its own is not on screen for `codemie`, one opened from ⌘K or a ⋯ item is; `{confirm}` opens the dialog with Rust's facts and never reaches the frame; a cancelled dialog gives the frame `cancelled`; `sign_in_wait` goes on by itself when the wait ends and cancels when closed; every dialog has `guard` and starts on Cancel; control, zero-width and direction characters in a fact are shown as `\u{…}`; an op name over 40 characters, unknown fields and arguments over 1 MB (12 MB for `files.paste`) are dropped; a 33rd call at once answers `limit`; answers up to 16 MB pass for `codemie` calls only.
- [ ] **Step 6: Write `ui/plugins/codemie.js`, the host, message and shim changes and the app.js hook** (dialogs `sign_in`, `sign_in_wait`, `identity`, `sign_out`; built with `openModal`, first focus on Cancel).
- [ ] **Step 7: Run** `node --test ui/test/plugin-codemie.test.mjs ui/test/plugin-bridge.test.mjs` → pass. **Commit** `feat(plugins): CodeMie sign-in and a confirmed service for plugins`.

### Task 2: Assistants, skills and analytics to read (Connect)

**Files:**
- Create: `src-tauri/src/plugins/services/codemie/{catalog.rs,skills_read.rs,analytics.rs}`
- Test: in the same files, on canned answers written from the API's shapes

**Interfaces:**
- Consumes: `Codemie::json`, `Fail`, `Reply::Value`.
- Produces: the ops `projects.search`, `assistants.*`, `models.list`, `sources.list`, `skills.list|categories|get|file|favorite`, `analytics.get|people`; `catalog::policy_of(&Codemie, assistant: &str) -> Result<AssistantPolicy {policy, locked, name, tools: Vec<String>, fingerprint}, Fail>` (read afresh each time), used by Task 3; `skills_read::fetch(&Codemie, id) -> Result<SkillBody, Fail>` with `SkillBody {id, name, about, by, content, files: Vec<FileInfo {path, size}>, kits, mcp, updated}` and `skills_read::file(&Codemie, id, path) -> Result<Vec<u8>, Fail>`, both used by Task 4.

- [ ] **Step 1: Write the failing tests:** `an_assistant_card_has_only_its_fields`; `details_drop_every_setting` (a canned body with a marker in `toolkits[].settings`, MCP `config.url`, `args`, `env` and every field the spec doesn't list: no marker is in the answer); `the_marketplace_list_always_sends_filters`; `favourites_are_read_changed_and_written_back` (other lists in the preferences stay; a 404 counts as empty); `scope_words_are_fixed` (user text never becomes `scope`); `dates_without_a_zone_are_utc`; `reports_are_a_fixed_table` (unknown report → `bad`; `cli.people` with an unknown `by` → `bad`); `null_is_not_attributed_and_missing_is_all`; `a_future_end_is_left_out`; `equal_reports_share_one_request`; `a_report_is_kept_five_minutes_per_account_and_filters`; `the_kept_reports_stay_bounded`; `a_feature_that_is_off_is_unavailable` (403 “Feature not available” and analytics 404); `a_report_that_ends_after_sign_out_is_dropped`; `no_more_than_four_reports_run_at_once`; `a_slow_report_frees_its_place`.
- [ ] **Step 2: Run them, see them fail. Step 3: Write the three files. Step 4: Run them, see them pass.**
- [ ] **Step 5: Commit** `feat(plugins): CodeMie assistants, skills and analytics for plugins`.

### Task 3: Chat (Connect)

**Files:**
- Create: `src-tauri/src/plugins/services/codemie/{chat.rs,stream.rs,history.rs}`

**Interfaces:**
- Consumes: Task 1; `catalog::policy_of`.
- Produces: every `chat.*` op but `chat.export` (Task 4); dialog kinds `tools`, `tools_unasked`, `policy`, `chat_delete`, `chat_clear`, `chat_share`. `stream.rs`: `struct Splitter` (`push(&mut self, &[u8]) -> Result<Vec<Value>, Fail>`: consecutive JSON values, the tail kept and not scanned again, at most 8 MB for one value), `struct Live` (`apply(&mut self, chunk: &Value)`, `since(after: u64, epoch: u64, length: usize) -> Value`), `Streams` (registry with limits). `history.rs`: `turns(&Value) -> Vec<Turn>`, `window(&[Turn], before: Option<usize>) -> (&[Turn], Option<usize>)`.

- [ ] **Step 1: Write the failing tests**
  - `Splitter`: `objects_come_back_to_back`, `a_cut_inside_a_character_waits` (every split position of a body with `é`, `🙂` and `}{` in a string gives the same values), `one_value_over_the_limit_fails`.
  - `Live`: `text_from_thoughts_is_the_live_answer`, `a_remark_before_a_tool_becomes_a_step`, `the_closing_text_replaces_the_live_text` (new `epoch`), `hidden_steps_give_only_the_answer`, `two_waiting_calls_are_one_pause`, `null_success_is_not_a_failure`, `a_failure_keeps_the_text_and_says_why`, `an_end_without_a_closing_object_asks_the_history`, `since_gives_only_what_is_new`, `after_zero_gives_everything`, `positions_are_utf16` (an answer with emoji, cut between any two calls).
  - `history`: `only_listed_fields_come_through` (a marker in every other field), `a_second_answer_is_a_variant_of_its_turn`, `child_steps_are_flat_with_a_parent`, `long_output_is_cut_and_marked`, `the_last_thirty_turns_come_first`, `the_flat_position_for_a_rating_counts_variants`.
  - sending: `a_new_chat_is_made_before_the_first_message`, `a_message_carries_the_earlier_turns` (last variants; when answering again only those before that turn), `answering_again_without_text_reuses_the_text_and_files`, `a_model_or_folder_is_sent_only_when_set`.
  - tools: `a_send_never_leaves_the_policy_to_the_server` (null, stricter and unknown policies of the assistant and the chat), `tools_that_cannot_be_held_need_a_yes_first` (tools only in a helper; a policy locked since the last read; a tool added after the yes asks again), `a_yes_for_the_whole_chat_covers_the_rest_of_that_answer`, `an_auto_chat_still_asks_when_the_server_the_assistant_or_the_message_demands_it`, `the_users_auto_holds_for_that_chat_and_assistant_only`, `review_shows_the_calls_the_server_sent_not_the_plugins` (the plugin sends only the chat id), `an_allowed_call_answers_every_waiting_call_at_once`, `asking_less_needs_a_yes_and_asking_more_does_not`.
  - streams: `stop_calls_abort_and_the_stream_ends_as_stopped`, `another_plugin_cannot_read_a_stream`, `six_streams_at_most`, `a_stream_over_its_limit_ends_with_words`, `an_ended_stream_goes_after_five_minutes`, `sign_out_ends_every_stream`, `an_empty_rejoin_polls_the_chat`.
- [ ] **Step 2: Run, see them fail. Step 3: Write the three files.** History parsing runs with `spawn_blocking`; the last 3 chats' histories are kept in memory (32 MB together) for `before`, `chat.step` and `chat.rate`.
- [ ] **Step 4: Run, see them pass. Step 5: Commit** `feat(plugins): CodeMie chat with live answers and tool approvals`.

### Task 4: Files and skills on this computer (Connect)

**Files:**
- Create: `src-tauri/src/plugins/services/codemie/{files.rs,install.rs}`
- Modify: `src-tauri/src/plugins/services/mod.rs` (`FolderPicker::save_as(&self, title: String, name: String) -> BoxFuture<'static, Option<PathBuf>>`, default `None`), `src-tauri/src/plugins/manager.rs` (native dialog), `src-tauri/src/testing.rs`

**Interfaces:**
- Consumes: `skills_read::{fetch, file}`, `hidden::{skill_name, skill_md_problem}`, `files::Handles`, `Wire.home`.
- Produces: ops `files.*`, `chat.export`, `skills.installed|install|update|remove|reveal`; dialog kinds `skill_install` (`peek {folder: true}` picks a project, `peek {name}` checks a name, `peek {file}` gives its text), `skill_update` (`peek {file}`), `skill_remove`.

- [ ] **Step 1: Write the failing tests**
  - files: `an_upload_streams_the_file_with_its_name_quoted` (quotes, CR/LF and non-ASCII in a name), `twenty_files_and_a_hundred_megabytes`, `a_failed_file_is_named`, `a_handle_of_another_plugin_is_refused`, `a_token_stays_one_part_of_the_address` (`../`, `%2e%2e`, a leading `/`), `a_picture_is_known_by_its_bytes` (an SVG or HTML named `.png` is refused), `a_saved_name_has_no_path` (`../../x`, `a/b`, control characters), `a_saved_file_is_marked_as_downloaded` (macOS attribute; exports and skill files too), `a_half_download_leaves_nothing`.
  - what may be installed: `bad_paths_cancel_everything` (`..`, absolute, `\`, `C:`, `.hidden`, `CON`, a skill named `nul`, a part ending in a dot or a space, a control character, `A.md` with `a.md`, `skill.md`, `SKILL.md.`, `ſkill.md`); `size_and_count_limits` (also when `size_bytes` lies); `the_front_matter_is_quoted` (a description with `"`, `:`, `#`, a newline); `a_skill_that_runs_commands_on_load_is_refused`; `what_was_shown_is_what_is_written` (the server changes a file after the dialog opened).
  - where it goes: `where_a_skill_goes` (the table of the spec, both agents in one project give one folder); `a_folder_that_is_there_is_never_replaced`; `links_in_a_project_are_refused`; `update_remove_and_reveal_never_follow_a_link_made_later`; `the_same_name_twice_needs_another_name`; `no_execute_permission`; `a_failed_write_leaves_the_old_copy`.
  - later: `an_update_names_what_the_author_changed` (a new script); `an_edited_file_is_named_and_kept_as_yours`; `remove_leaves_files_connect_did_not_write`; `an_assistant_becomes_a_skill_that_asks_it` (id checked, name and description quoted, the message after `--` from a quoted here-document, a new random end marker asked for each time, no text of the assistant in the command).
- [ ] **Step 2: Run, see them fail. Step 3: Write both files. Step 4: Run, see them pass.**
- [ ] **Step 5: Commit** `feat(plugins): CodeMie files, and skills installed for Claude Code and Copilot`.

### Task 5: The dialogs, the host half, guides and version (Connect)

**Files:**
- Modify: `ui/plugins/codemie.js`, `ui/workspace/app.js`, `ui/workspace/*.css` (one block for the skill dialog), `src-tauri/src/plugins/host/prelude.js`, `src-tauri/src/plugins/services/mod.rs` (`spawn_async` → `codemie.call`), `src-tauri/src/plugins/services/echo_read.rs` (`calls` reads `call:` sources), `src-tauri/src/plugins/commands.rs` (op table)
- Modify: `.ai-run/guides/architecture/architecture.md`, `.ai-run/guides/testing/testing-patterns.md`, `package.json`, `package-lock.json`, `src-tauri/{Cargo.toml,Cargo.lock,tauri.conf.json}` (3.2.0)
- Test: `ui/test/plugin-codemie.test.mjs`, `src-tauri/src/plugins/services/contract_tests.rs`, one scenario in `ui/test/browser/workspace-e2e.mjs`

**Interfaces:**
- Consumes: the dialog kinds of Tasks 1, 3 (with `tools_unasked`) and 4, with Rust's facts.
- Produces: `dialogFor(kind, facts) → {title, subtitle, body, submit, variant, read(form) → choice}`; host-half `ctx.codemie.call` for `account.get`, `chat.list`, `chat.running`, `analytics.get`.

- [ ] **Step 1: Write the failing tests:** each kind says what happens and where, with facts escaped (`<img onerror>` in a tool argument, a file name and a skill author stays text); the tools dialog returns only the ticked calls, shows each tool's real name and assistant, and keeps a call with cut arguments unticked until they were opened; “for the whole chat” is off at first; the share dialog says that the link can't be taken back; the skill dialog blocks Install without an agent, with a taken name, or without a project folder, and says of an assistant that its author can change it later; from the host half every other op is `permission`; `echo.read` with `calls` alone reads `call:` sources and refuses `mail:` and `event:` ones.
- [ ] **Step 2: Run, see them fail. Step 3: Write the dialogs, the host half and the guides; raise the version.**
- [ ] **Step 4: Run** `make fmt-check`, `make lint`, `npm test`, `cargo test` → pass. **Step 5: Commit** `feat(plugins): dialogs for CodeMie actions; 3.2.0`.

### Task 6: The plugin: shell, assistants, skills, Today, meetings (plugins repository)

**Files:**
- Create: `plugins/codemie/{plugin.json,icon.svg,README.md,main.js,client.js,agent/CLAUDE.md}`, `plugins/codemie/ui/{kit.js,markdown.js,catalog.js,account.js}`, `plugins/codemie/ui/style.js`
- Modify: `marketplace.json`, `README.md`, `tests/manifest.test.mjs` (`codemie`, `echo` in `USES`), `.ai-run/guides/plugins/plugin-development.md` (the `ui/` folder, `uses.codemie`)
- Test: `tests/codemie-{kit,catalog,main}.test.mjs`, `tests/helpers/fake-codemie.mjs`

**Interfaces:**
- Consumes: the service contract of the spec, word for word.
- Produces for Tasks 7 and 8: `kit.js`: `esc(text)`, `icon(name)`, `on(action, handler)` (one delegated listener), `call(op, args)` (service errors in words), `S` (page state), `openMenu`, `sheet`, `toast`; `markdown.js`: `md(text, {files}) → safe HTML`; pages register as `page(id, {open(route), close()})`.

- [ ] **Step 1: Write the failing tests** (pure functions, `node --test` has no DOM): `md` with scripts, `javascript:` links, HTML, an external picture (shown as a link), nested lists, tables, code with a copy button, and 400 KB of text in at most three times the time of 200 KB; cards and details with every nullable field null; a member, a project admin and an admin; signed out, expired, offline and `unavailable`; installed skills with the four states; a budget passing 80 % tells once per reset date; a notice for an answer only when its chat is not on screen; on Windows the widget says where the pages open.
- [ ] **Step 2: Run, see them fail. Step 3: Write the modules, from the prototype's look and words. Step 4:** `scripts/check.sh` → pass.
- [ ] **Step 5: Commit** `CodeMie 1.0.0: assistants, skills and your account`.

### Task 7: The plugin: chat (plugins repository)

**Files:**
- Create: `plugins/codemie/ui/{chat.js,thread.js,steps.js,composer.js,rail.js,chat-settings.js}`
- Test: `tests/codemie-{chat,steps,composer}.test.mjs`

**Interfaces:**
- Consumes: Task 6 and `chat.*`, `files.*`, `models.list`, `sources.list`.
- Produces: activity `chat` with routes `new`, `new/<assistant>`, `<chat id>`; `newChat({assistant?, text?, files?})` for Today, ⌘K and meetings.

- [ ] **Step 1: Write the failing tests:** the state of a followed stream after `from`, `epoch` and changed steps (emoji too), after `after: 0` and after `not_found`; steps are grouped into sentences such as “Read 3 files, searched code twice” and folded by the Activity level; a waiting call stays open with Review and Don't allow; drafts are kept per chat and after `expired`; Return sends, Shift+Return and an input method's Return do not; 20 files, 100 MB and a failed upload; edit and answer again keep the turn; older turns join the list once. (Redrawing and scrolling need a browser: Task 9.)
- [ ] **Step 2: Run, see them fail. Step 3: Write the modules. Step 4:** `scripts/check.sh` → pass. **Step 5: Commit** `CodeMie 1.0.0: chat with your assistants`.

### Task 8: The plugin: analytics (plugins repository)

**Files:**
- Create: `plugins/codemie/ui/{analytics.js,charts.js,insights.js,cli.js,attribution.js}`
- Test: `tests/codemie-analytics.test.mjs`

**Interfaces:** Consumes Task 6, `analytics.*`, `projects.search`. Produces activity `analytics` with routes `insights`, `cli`, `ai/overview|people|repositories|sessions`, `ai/session/<id>`.

- [ ] **Step 1: Write the failing tests:** `null` money is a dash and never 0; a partial figure says so; filters follow the account (member: no people, own projects; project admin: own projects and their people; admin: search); budget kind from the row's name; sort in the page; missing days are filled; project → repository → branch → sessions, with “not attributed” at each step; a period over 90 days in AI Attribution says it shows 90; one widget failing leaves the others; a person's and a session's page; charts have a text label for each value.
- [ ] **Step 2: Run, see them fail. Step 3: Write the modules** (each widget asks for its own report, those in view first). **Step 4:** `scripts/check.sh` → pass. **Step 5: Commit** `CodeMie 1.0.0: analytics`.

### Task 9: End to end on a fake CodeMie

**Files:**
- Create in Connect: `src-tauri/tests/codemie_e2e.rs` (ignored by default: installs the plugin from `CONNECT_CODEMIE_PLUGINS_DIR`, serves `plugins_request` and `plugin_call` on localhost behind a random token), `ui/test/browser/{codemie-fake-server.mjs,codemie-e2e.mjs}`
- Modify: `.ai-run/guides/testing/testing-patterns.md`

- [ ] **Step 1: Write the fake server** with invented data and the server's real habits: objects back to back and cut mid-character, waiting calls, an expired session, features off, a slow report, skills with companion files and one hostile path.
- [ ] **Step 2: Write the run** in Chromium with Connect's real window code, frame shim and plugin files: sign in; chat with a file; approve one of two calls; stop; reload while an answer arrives; install, edit, update and remove a skill in a temporary home; the three analytics tabs as member, project admin and admin; light and dark. It checks: no console error; no request from the frame but its own files; only the live article changes while an answer arrives; older turns load without a jump; no cookie, token or file address of the fake server in anything the window received or the log holds.
- [ ] **Step 3: Run it, fix what it finds, run it again.** Measure: first page under 300 ms, 60 turns under 100 ms to draw, a 50 KB answer without a frame over 50 ms.
- [ ] **Step 4: Run every gate in both repositories. Commit** `test(plugins): CodeMie plugin end to end on a fake server`.

After Task 9: review by separate readers for security, correctness, performance and project rules; fix; run the gates again.
