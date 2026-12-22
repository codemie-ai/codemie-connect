# Spec: Inbox attention count that explains itself, and Done on every item

**Story**: `story.md` (approved; AC1–AC19, D1–D10 binding) · **Mockup**: `docs/stories/2026-12-21-inbox-badge-count-mismatch/mockup.html` · **Size**: M (19/36)

## Why

The sidebar badge, the menu bar and Today show one number (unacknowledged Critical + Needs reply, one per chat, `ui/workspace/selectors.js:72`, native `src-tauri/src/workspace/inbox.rs:497`) and nothing says what it counts. Done exists only in the reader and as bulk on non-Critical lanes, so 93 Critical items cannot be cleared quickly. The counting rule stays as it is; it gets labelled, split and made consistent. Done is added everywhere.

## Approach

One counting rule, exposed as a **split** (`critical`, `reply`) instead of a single total, in both the window and native. The total is always `critical + reply`. `reply` counts Needs reply conversations whose chat has no unacknowledged Critical message. Every surface reads the split: sidebar tooltip, tab badges, Today, menu bar title, tooltip and menu. Done on a Critical item acknowledges its incident **in native**, inside the archive step, so row, bulk and reader behave the same way and the window cannot forget to do it.

Ruled out: a second native counter for the split, which could drift from the total. Window-side acknowledge before archive, which needs two writes and three call sites. A confirmation on bulk Critical Done (story D3).

## Behaviour

**Counts (window)**
- `attentionMessages` keeps returning rows: Today lists them (`view-today.js:457`) and status-smoke filters them (`status-smoke.js:74-82`). A new `attentionSplit(messages)` returns `{critical, reply, total}` with the per-chat collapse and the D6 rule (`selectors.js:44,72`). The badge, Today, status-smoke and the menu bar parity call it over the unfiltered visible messages. The counted tabs call it over the filtered list for x and the unfiltered list for y. The hand-written Critical count at `view-inbox.js:150` is removed. Native `attention_count` returns the same split (story AC3).
- Sidebar Inbox badge shows `total`, with the tooltip "N critical + M needs reply". There is no `countTitle` today (`shell.js:121,129`) (story AC1, AC15).
- Inbox tabs: Critical shows one number, the unseen items. Needs reply shows `reply` (overlap counted once, under Critical). Both carry a "counted" mark. A legend line says they make up the Inbox badge and the menu bar, that a conversation in both counts once under Critical, and that seen Critical items stay listed but are not counted. FYI, Low, Waiting and Decisions have no mark (story AC2, AC3, AC8).
- When the channel filter, search, Show archived or Include snoozed changes a counted tab, the tab reads "x of y" (filtered of unfiltered). The sidebar and menu bar stay unfiltered (story AC4).
- Opening a Critical row still acknowledges it (`app.js:2317-2325`). The row stays listed as seen, and the tab, badge and menu bar drop together (story AC8).
- Today: the card and stat are titled "Needs you", subtitled "Critical and needs reply", and show `total`. A click opens the Inbox on Critical when `critical > 0`, otherwise on Needs reply. The widget picker and the Inbox pin use the same label (`view-today.js:130,360,455-461`) (story AC7).

**Menu bar (native)**
- The Inbox source reports the split; `Sources` keeps it beside the total, along with the row labels (`menu_bar.rs:77-137`). The title shows the Inbox and tasks apart, as `"<inbox> · <n> task(s)"`. A part that is zero or off is left out. The Inbox part reads "99+" above 99 (story AC5, AC6, AC15).
- Tooltip: "N in Inbox need you (C critical + R needs reply)" or "Inbox: nothing needs you", then "T tasks due today or overdue". Tasks are never worded as "need you" (story AC15, AC17).
- The workspace builds the whole tray menu. Today the menu is recorder-owned (`recording/tray.rs:57`). `recording::tray` now returns only its own rows. A workspace function composes, in order: count rows, recorder rows, Open/Quit. It builds them from `Sources` and `MenuBarSettings`. Count rows: "Inbox: needs you", indented "Critical" and "Needs reply", and "Tasks due today or overdue". Rows follow `menuBar.show` and the per-source off list. A source with a known count shows its number, zero included. A source with an unknown count (`menu_bar.rs:68-73`) shows its row without a number (story AC19).
- One redraw writer compares the recorder state and the counts, and rebuilds the menu when either changes (today it compares `TrayState` only, `mod.rs:3516-3518`). It reads the counts from the `menu_bar` mutex alone, never under `repo()` or `menu_bar_shown`.
- `inbox:*` and `tasks:*` click ids are handled in `tray_menu_event` beside `show`, on the main thread, never through `tray_act` (`mod.rs:3405-3445`). The handler calls `show_main`, then emits the window's open event (`workspace:notification-open`) with a lane (`critical` | `reply`) or the tasks Due filter. `openNotification` (`app.js:3316-3353`) applies it. The header row opens Critical when it has unseen items, otherwise Needs reply. Tasks opens with the Due filter set to "Due today or overdue" (story AC19).

**Done**
- Every message row in every lane gets a Done button. It is a sibling of the row's select button, not nested inside it (`view-inbox.js:197`). It archives the whole thread (`inbox_decision` archive, `mod.rs:2271,2307-2322`) and shows an Undo toast. It does not open, select or acknowledge any other row (story AC9, AC10).
- Reader Done gets the same Undo toast (story D8).
- "Mark all as done" is offered on Critical too: `critical` joins `MARK_ALL_LANES` (`view-inbox.js:87`). Native bulk drops both of its Critical exceptions: the `review_required` skip (`mod.rs:2398`) and `keep_critical` (`mod.rs:2431,3604`), so bulk archives Critical siblings as single Done does. The test at `workspace.test.mjs:1217` is inverted. Mark all as done acts on the tab as filtered and is hidden on an empty lane (story AC11, AC13, AC16).
- Row, reader and bulk archive go through one step. It writes the thread's decision records and collects the distinct `incidentId` of every written message whose projected lane is Critical, siblings included. In the same transaction and under the caller's repository lock, it stamps those incidents and cancels their queued jobs with one jobs query. This replaces calling `acknowledge_incident` (`mod.rs:2443-2460`) after the write. Restore does not un-acknowledge, so Undo brings Critical items back seen and uncounted, and other items back counted (story AC12, AC18).
- An acknowledgement written by archive does not hold back a later message's episode. A Critical message newer than the archive opens a new episode, alerts and counts. The 900 s guard (`mod.rs:2863-2870`) is kept only for acknowledgement by opening (story AC14, AC18).
- A done thread does not return when other chats change. A new message in the same thread is triaged as new (story AC14).

## Acceptance criteria

The story's AC1–AC19 are adopted as written, with AC9 scoped as below. In addition:
- AC9 applies to message rows in Critical, Needs reply, Waiting, FYI and Low. Decisions approval cards keep Approve/Skip only (story NG3).
- S1: JS and native return the same split for every case in `ui/test/fixtures/attention-parity.json`, which gains split expectations and a chat that is in both Critical and Needs reply.
- S2: `menu_bar.rs` tests cover the title, tooltip and menu rows for: both sources on; tasks off; Inbox above 99; Inbox 0 with tasks due; Inbox source off; a source with an unknown count. Further tests check that the menu differs when only the counts differ, and that each click id maps to the right open payload.
- S3: native tests: bulk-archiving two Critical messages under different incidents acknowledges both. Done on a Needs reply row whose thread holds an unacknowledged Critical message acknowledges that incident and cancels its jobs. Done followed by a Critical message at ack + 60 s gives a count of 1 and a queued job.
- S4: paired tests pin "due on or before today and open" for the new Tasks Due option (`tasks-model.js`) and `menu_bar_tasks_count` (`menu_bar.rs:226-231`) on one fixture.

## Non-goals

- Changing which messages are classified as Critical. Bulk Done on Critical is the workaround until a follow-up narrows the rules (story NG1).
- Changing which lanes count toward the attention number. FYI, Low priority, Waiting and Decisions stay uncounted (story NG2).
- Decisions' own Approve/Skip actions and the topbar bell count (story NG3).
- Swipe gestures, and keyboard shortcuts for Done beyond what exists today (story NG4).
- A segmented Due control on Tasks. The existing Due select gains one option instead.
- A Done or "Mark all as done" on Decisions approval cards.

## Decisions

- D1: Mark all as done works on Critical, and every row gets its own Done — user
- D2: Same counting rule, labelled: marked tabs, sidebar tooltip split, "x of y" under filters, menu bar Inbox and tasks apart — user
- D3: No confirmation on bulk Critical Done; Undo instead
- D4: Done on a row, the bulk bar or the reader marks the whole thread done
- D5: Opening a Critical item marks it seen; the tab shows one number, the unseen items — user
- D6: A conversation in both lanes counts once, under Critical
- D7: Today's card leads to Critical when it has unseen items, else Needs reply
- D8: Reader Done gets the same Undo as row and bulk Done
- D9: Done on Critical acknowledges the alert and cancels queued reminders; Undo returns it seen — user
- D10: A menu bar menu row opens Connect on its target tab — user
- `attentionSplit` beside `attentionMessages`, used by every count surface and the tabs, over making the selector return numbers.
- One archive step that acknowledges the Critical incidents among the records it writes, in one transaction, over calling `acknowledge_incident` after the write.
- An acknowledgement made by Done does not hold back a newer message's episode, over keeping the 900 s guard for every acknowledgement.
- Bulk Done drops `keep_critical` as well as the `review_required` skip, over keeping Critical siblings in bulk.
- The workspace builds the whole tray menu from recorder rows, count rows and Open/Quit, with one redraw writer and the new clicks handled beside Open, over adding counts to the recorder's state — user, answers AR-4
- A "Due today or overdue" option in the existing Tasks Due select, over the mockup's segmented control.
- Menu rows only for sources that are on and shown, over listing every source.
- A row with an unknown count shows no number, over showing it as 0.

## Assumptions and risks

- Fact (replaces an earlier assumption): today a new episode opens only when the message is more than 900 s after `acknowledgedAt` (`mod.rs:2863-2870`), and messages project `acknowledgedAt` from the incident (`inbox.rs:469-472`). The Done bullet above changes this for acknowledgement by archive.
- The menu bar task count (`menu_bar.rs:210`, provider tasks) may not equal what the Tasks view lists. Without a provider, the view lists local tasks (`tasks.rs:669-675`) while the count is unknown. S4 and the unknown-row rule are preconditions for AC19's Tasks row.
- A message moved to the Decisions lane is listed on no tab today (`view-inbox.js:151,157`). This is a known gap outside this change.
- For the plan: the open event payload gains a lane and a Due filter. Regenerate the notification contract fixture if `notification_open_payload` (`mod.rs:3004-3009`) changes. Decide whether a second Done replaces or stacks the first Undo toast, and test that Undo restores the right thread.
- Not verified: whether a tray click made before the window's listener is registered is lost, and whether an open tray menu survives `set_menu` during a count change.
