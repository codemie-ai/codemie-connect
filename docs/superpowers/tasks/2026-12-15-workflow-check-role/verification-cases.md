# Verification scenarios — workflow-check-role

14 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| workflow-check-role_TC_001 | Editor offers an approved plugin check on an outcome workflow and saves the toggle | P1 | e2e_ui | AC1 |
| workflow-check-role_TC_002 | Editor offers no check when no approved plugin offers one, and none on a workflow without outcomes | P2 | e2e_ui | AC1 |
| workflow-check-role_TC_003 | At most 3 checks can be turned on in the editor | P2 | e2e_ui | AC1 |
| workflow-check-role_TC_004 | A saved check its plugin no longer offers shows as unavailable and can be turned off | P3 | e2e_ui | AC1 |
| workflow-check-role_TC_005 | Run log shows the check result, value and note for an outcome run | P1 | e2e_ui | AC2, AC7 |
| workflow-check-role_TC_006 | Held outcome approval card shows its checks, including a could-not-verify error with its reason | P1 | e2e_ui | AC7, AC3 |
| workflow-check-role_TC_007 | Check label, value and note from a plugin or mail are shown as text, never as markup | P2 | e2e_ui |  |
| workflow-check-role_TC_008 | Only loaded, granted, agreed and provided checks are listed or callable; record rules hold | P1 | e2e_cli | AC1 |
| workflow-check-role_TC_009 | A workflow with checks runs one tool-free extract, calls each check and gives the result to Decide and the record (a no reaches Decide) | P1 | e2e_cli | AC2, AC4, AC7 |
| workflow-check-role_TC_010 | Failure, timeout, not found, bad answer or unreadable extract give error and the approval is still held | P1 | e2e_cli | AC3 |
| workflow-check-role_TC_011 | A mail value with shell syntax or option-like text reaches the check script as one operand after -- | P1 | e2e_cli | AC5 |
| workflow-check-role_TC_012 | A slow check holds no Claude run slot | P1 | e2e_cli | AC6 |
| workflow-check-role_TC_013 | Stop during the extract or a check ends the run as stopped with no Decide | P2 | e2e_cli |  |
| workflow-check-role_TC_014 | Earlier yes/no is reused, error is not; Decide cap is reduced by the extract cost; an abandoned script keeps the plugin guard | P2 | e2e_cli |  |

### workflow-check-role_TC_001 — Editor offers an approved plugin check on an outcome workflow and saves the toggle

**Preconditions**

- the real ui/ served locally with the project mocked native bridge (no Microsoft or Claude calls)
- an outcome workflow (Budget requests) exists
- list_checks answers the contract fixture: one check "Project exists"

1. open Automations and edit the Budget requests workflow → a Checks section lists "Project exists" with its input description "The CodeMie project code"
2. turn the Project exists toggle on and save → automation_save carries checks [{plugin: approved, id: project_exists}]

- Verification: spec AC1 / Design 2, 9: assert the Checks section, the description text and the saved checks field via the recorded bridge calls
- Disposition: automate — run by verification

### workflow-check-role_TC_002 — Editor offers no check when no approved plugin offers one, and none on a workflow without outcomes

**Preconditions**

- the real ui/ served locally with the project mocked native bridge (no Microsoft or Claude calls)
- list_checks answers an empty list

1. edit the Budget requests outcome workflow → the Checks section says no approved plugin offers a check yet; no toggles
2. edit a workflow without outcomes (Draft replies to Ann) → no Checks section is shown

- Verification: spec AC1 (unapproved or uninstalled checks not offered; checks only on outcome workflows, Design 3)
- Disposition: automate — run by verification

### workflow-check-role_TC_003 — At most 3 checks can be turned on in the editor

**Preconditions**

- the real ui/ served locally with the project mocked native bridge (no Microsoft or Claude calls)
- list_checks answers four checks

1. edit the outcome workflow and turn on three checks → the fourth toggle is disabled
2. turn one of the three off → the fourth toggle is enabled again

- Verification: spec AC1 "at most 3"
- Disposition: automate — run by verification

### workflow-check-role_TC_004 — A saved check its plugin no longer offers shows as unavailable and can be turned off

**Preconditions**

- the real ui/ served locally with the project mocked native bridge (no Microsoft or Claude calls)
- the outcome workflow has checks [{plugin: gone, id: old_check}]
- list_checks does not include it

1. edit the outcome workflow → the row reads "old_check (unavailable)" with its toggle on
2. turn it off and save → automation_save carries no checks field

- Verification: spec AC1 (uninstalled checks are not offered), editor idiom in DESIGN item 9
- Disposition: automate — run by verification

### workflow-check-role_TC_005 — Run log shows the check result, value and note for an outcome run

**Preconditions**

- the real ui/ served locally with the project mocked native bridge (no Microsoft or Claude calls)
- the automation-run-outcome contract record with checks [Check exists: yes, EPM-1, "EPM-1 exists"]

1. open Automations, the runs tab, and open the Budget requests run → a Checks block shows "Check exists" with a Yes badge, the value EPM-1 and the note "EPM-1 exists"

- Verification: spec AC2 "result ... reaches the run log"; contract fixture automation-run-outcome.json
- Disposition: automate — run by verification

### workflow-check-role_TC_006 — Held outcome approval card shows its checks, including a could-not-verify error with its reason

**Preconditions**

- the real ui/ served locally with the project mocked native bridge (no Microsoft or Claude calls)
- the twin-approval-outcome contract record held for approval, its checks set to one yes and one error "the value could not be read from the mail"

1. open the approvals for review → the card shows a Checks block: Check exists Yes, and the error check with a "Could not verify" badge and its reason

- Verification: spec AC7 (approval card shows checks) and AC3 (error with its reason)
- Disposition: automate — run by verification

### workflow-check-role_TC_007 — Check label, value and note from a plugin or mail are shown as text, never as markup

**Preconditions**

- the real ui/ served locally with the project mocked native bridge (no Microsoft or Claude calls)
- a run record whose check value and note hold HTML markup (an img tag with onerror)

1. open the run in the run log → the markup is shown as literal text; no img element is created and no script runs

- Verification: view-automations.js checkRow escapes every field (inferred from the diff)
- Disposition: automate — run by verification

### workflow-check-role_TC_008 — Only loaded, granted, agreed and provided checks are listed or callable; record rules hold

**Preconditions**

- src-tauri built at HEAD
- the Rust test plugin from plugins/testkit.rs (CheckPlugin) run by the real plugin host; Claude replaced by FakeRunner

1. run cargo test for list_checks_skips_off_and_unapproved_plugins, ask_check_errors_for_not_loaded_not_granted_not_agreed_not_provided, provide_refuses_undeclared_id_and_bad_pattern, checks_key_is_accepted_and_sheet_says_check_facts, validate_checks → all pass: off and unapproved plugins are skipped, undeclared ids refused, the sheet says Check facts, at most 3 unique checks only on outcome workflows

- Verification: spec AC1, Design 1-3; the real plugin host with the test plugin
- Disposition: automate — run by verification

### workflow-check-role_TC_009 — A workflow with checks runs one tool-free extract, calls each check and gives the result to Decide and the record (a no reaches Decide)

**Preconditions**

- src-tauri built at HEAD
- the Rust test plugin from plugins/testkit.rs (CheckPlugin) run by the real plugin host; Claude replaced by FakeRunner

1. run cargo test for checks_run_sequentially_and_reach_record_and_approval, extract_is_tool_free_and_reads_trigger_only, check_items_are_quarantined → all pass: extract has no folder or tools and reads the trigger only; checks run in order; yes/no with notes reach Decide as quarantined check items, the run record and the approval checks[]

- Verification: spec AC2, AC4 (FakeRunner part), AC7
- Disposition: automate — run by verification

### workflow-check-role_TC_010 — Failure, timeout, not found, bad answer or unreadable extract give error and the approval is still held

**Preconditions**

- src-tauri built at HEAD
- the Rust test plugin from plugins/testkit.rs (CheckPlugin) run by the real plugin host; Claude replaced by FakeRunner

1. run cargo test for check_error_still_holds_outcome_approval, value_not_found_or_rejected_is_error_and_not_asked, unreadable_extract_is_error_and_not_asked, ask_check_validates_answer_shape, extract_invalid_json_is_failed, accept_value_rules → all pass: every failure is error with a reason, Decide still runs and the outcome approval is held

- Verification: spec AC3
- Disposition: automate — run by verification

### workflow-check-role_TC_011 — A mail value with shell syntax or option-like text reaches the check script as one operand after --

**Preconditions**

- src-tauri built at HEAD
- the Rust test plugin from plugins/testkit.rs (CheckPlugin) run by the real plugin host; Claude replaced by FakeRunner

1. run cargo test for ask_check_forwards_the_value_as_one_operand, check_value_reaches_script_as_one_operand, check_value_option_sets_env_not_argv, check_value_option_rejects_long_or_nul → all pass: argv is exactly ["--", value] and the injection marker file is never created

- Verification: spec AC5 (the .ps1 path is Windows-CI only)
- Disposition: automate — run by verification

### workflow-check-role_TC_012 — A slow check holds no Claude run slot

**Preconditions**

- src-tauri built at HEAD
- the Rust test plugin from plugins/testkit.rs (CheckPlugin) run by the real plugin host; Claude replaced by FakeRunner

1. run cargo test for check_wait_holds_no_claude_permit → passes: a second Claude run proceeds while the test plugin holds a check open

- Verification: spec AC6
- Disposition: automate — run by verification

### workflow-check-role_TC_013 — Stop during the extract or a check ends the run as stopped with no Decide

**Preconditions**

- src-tauri built at HEAD
- the Rust test plugin from plugins/testkit.rs (CheckPlugin) run by the real plugin host; Claude replaced by FakeRunner

1. run cargo test for extract_stop_ends_run_stopped, stop_during_check_leaves_no_record_and_no_decide, ask_check_returns_none_on_cancel, extract_stopped_on_cancel → all pass

- Verification: spec Design 4-5 (Stop ends the run)
- Disposition: automate — run by verification

### workflow-check-role_TC_014 — Earlier yes/no is reused, error is not; Decide cap is reduced by the extract cost; an abandoned script keeps the plugin guard

**Preconditions**

- src-tauri built at HEAD
- the Rust test plugin from plugins/testkit.rs (CheckPlugin) run by the real plugin host; Claude replaced by FakeRunner

1. run cargo test for earlier_yes_or_no_is_reused_error_is_not, decide_cap_is_cap_minus_extract_cost, abandoned_script_holds_the_plugin_guard, active_check_defs_skips_a_check_the_plugin_no_longer_provides → all pass

- Verification: spec Design 4-5
- Disposition: automate — run by verification

