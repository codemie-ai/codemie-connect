# Menubar Pending Counter — Spec

**Story**: `story.md` (Approved; AC1-AC12, D1-D9) · **Size**: M (20/36)

## Intent

Someone who keeps CodeMie Connect running in the background should see, beside the menu bar icon, how many Inbox items need them, without opening the window. The counter is a list of sources added into one total. The Inbox is the first source, and plugins can add sources later without changes to the menu bar code.

## Current state (from technical-analysis.md)

- The tray is built once, with no id, and never updated afterwards (`src-tauri/src/workspace/mod.rs:2728-2777`). Its tooltip reads "CodeMie Connect" and its icon is a macOS template.
- The Inbox badge rule is `attentionMessages` (`ui/workspace/selectors.js:61-67`): unacknowledged critical items plus reply items, not snoozed, with each chat counted once. The sidebar shows its length (`ui/workspace/shell.js:120`).
- The window re-reads on `workspace:changed` and runs a 30-second tick (`ui/workspace/app.js:3424,3472`). Snooze ends fire no event.
- User toggles live in `Settings` (`src-tauri/src/workspace/models.rs:236`), which is part of the snapshot.
- Native code already projects message lanes in the background critical-alert round (`mod.rs:2216-2244`), filtered to selected, permitted, available, not-mine records.
- `update_settings` applies each key through its own branch and silently ignores a key without one (`mod.rs:1605-1747`). `MeetingSettings` is a nested struct with its own `apply`.
- While the window is hidden, sync runs at most every 300 s unless Autopilot is active (`mod.rs:2507-2523`).

## Design

1. **Counter sources (native).** A source is a named entry with an id, a label and a count that is either unknown or a whole number. The list offers register and report (number or unknown). The menu bar total is the sum of the known counts of the sources whose switch is on (story D4, D7). One function computes the total; a separate one renders it to the tray, so a later Dock badge or rule can read the same total. The menu bar code reads only this list, so adding a source needs no change there (story AC11).
2. **Inbox source (native).** Native counts the Inbox with a Rust port of `attentionMessages` (visible, not snoozed, unacknowledged critical then reply, each chat collapsed once), placed beside the critical-alert round's projection (`mod.rs:2216-2244`) and run over the active workspace's visible records. It recounts after each change native emits `workspace:changed` for, and on a 30-second tick of the existing background loop, which also catches snooze ends. The window sends no count, and background throttling is left as it is. Until the first recount after launch the count is unknown (story D6, D8).
3. **Tray.** The tray is built with an id and looked up when the total changes or a menu bar setting changes. Title and tooltip are set only when the displayed text differs from the last one. The display rules:
   - The number is shown only when the overall switch is on and the total is 1 or more.
   - A total above 99 is shown as "99+".
   - While a number is shown, the tooltip reads "N need you" with the exact N.
   - Otherwise there is no title, and the tooltip goes back to "CodeMie Connect".
4. **Settings.** Settings gets a menu bar section with an overall "Show count in menu bar" switch and, below it, a list of sources, each with its own switch, "Inbox: needs you" first. The switches have one home, a nested `Settings.menuBar` struct where an absent key means on:

   ```
   menuBar: { show: bool /* absent = true */, off: [sourceId] /* absent = [] */ }
   ```

   `update_settings` gets its own `menuBar` branch with an `apply` like `MeetingSettings`. Switches change through the store's `mutate`. The overall switch and the Inbox source default to on; the default for later sources is left to the plugin counter story. For now the Settings source row is hardcoded; the plugin counter story owns the read path that renders rows from the registered list, and removing a source.

**Platform note (Windows).** The tray has no text title on Windows. There, only the tooltip carries "N need you", and the same switches control it. AC1, AC3 and AC10 hold trivially on Windows.

## Acceptance criteria

- AC1: With the counter on and 3 Inbox items needing the user, "3" shows next to the menu bar icon. (story AC1)
- AC2: Once the count has settled (AC5), the Inbox source's contribution equals the Inbox sidebar badge. (story AC2)
- AC3: With nothing needing the user, only the icon shows: no "0" and no empty space. (story AC3)
- AC4: While a number shows, the tooltip and screen reader read "N need you". (story AC4)
- AC5: Replying to, acknowledging or completing an item updates the number within a few seconds, with no manual refresh. (story AC5)
- AC6: With Background on and the window hidden for at least 15 minutes, a newly arrived item needing the user shows within one hidden sync interval (5 minutes by default), and a snooze ending changes the number within 60 seconds, checked in a real-app run before the work counts as done.
- AC7: Settings shows a "Show count in menu bar" switch and, below it, the sources list with "Inbox: needs you" first, each entry with a switch. (story AC7)
- AC8: Turning "Inbox: needs you" off removes the number straight away, and the choice survives a restart. (story AC8)
- AC9: With every source off, only the icon shows, and the sidebar badge is unchanged. (story AC9)
- AC10: After launch, no number shows until the first Inbox count is ready. (story AC10)
- AC11: A test-only source with count 2, registered beside an Inbox count of 3, gives a total of 5. Turning the test source off gives 3. The menu bar code is not changed. (story AC11)
- AC12: With the overall switch off, only the icon shows, whatever the counts or sources, and the choice survives a restart. (story AC12)
- AC13: Above 99 the menu bar shows "99+", and the tooltip gives the exact number, for example "142 need you".

## Non-goals

- Plugins contributing counters. (story NG1)
- A Dock icon badge. (story NG2)
- Drawing on the icon image or changing its colour. (story NG3)
- A separate number for each source. (story NG4)
- Changing which items the Inbox counts as needing a reply. (story NG5)
- Changes to the tray drop-down menu. (story NG6)
- Changing the 300 s hidden sync floor or adding Microsoft 365 sync rounds.
- Rendering Settings source rows from the registered list, and removing a source: owned by the plugin counter story.

## Decisions

- Native counts the Inbox with a Rust port of `attentionMessages`, over the window counting and reporting to native, to answer where the count runs while the window is hidden — user, answers AR-1
- Background throttling is left as it is, over turning it off for the main window — user, answers AR-1
- Native recounts after each change it emits `workspace:changed` for and on a 30 s background-loop tick, over the window reporting on its own events — user, answers AR-1
- D8: One shared fixture test keeps the Rust port and `attentionMessages` equal, over two unchecked copies — user, answers AR-1
- AC6 allows one hidden sync interval for new items, over dropping the hidden sync floor to 60 s — user, answers AR-2
- The count covers the active workspace, over every workspace, so AC2 matches the sidebar — PO stand-in
- "99+" beside the icon with the exact number in the tooltip, over always showing the exact number, to answer what happens above 99 — PO stand-in
- On Windows only the tooltip changes, over making the feature macOS-only, to answer what Windows users get — PO stand-in
- The source list and the total live in native code, over the window, so that later sources can report without the window being open
- A source whose count is unknown adds nothing to the total, over treating it as zero, to answer AC10
- D5: The Inbox source defaults to on, over off — PO stand-in
- The overall switch defaults to on, over off — PO stand-in
- The default for later sources is left to the plugin counter story, over deciding it now — PO stand-in
- The switches live in one nested `Settings.menuBar` struct where absent means on, over one flat bool per source — PO stand-in
- The Settings source row is hardcoded for now, over a read path for registered sources, which the plugin counter story owns — PO stand-in

## Builder notes

- `Settings` changes shape, so regenerate the contract fixtures under `ui/test/fixtures/contract/` and commit them with the change.
- Unit-test the total and display rules natively: hidden at 0, "99+", the overall switch, unknown counts, and the AC11 test source.
- One fixture of records (critical, acknowledged, reply, snoozed and ending, chats with several messages) is read by both a `node:test` of `attentionMessages` and a `cargo test` of the port, and both must give the same count.
- Test that `settings_update` with `menuBar` keys changes stored Settings and survives a reload (AC8, AC12), and that stored Settings without `menuBar` decodes with the count on.
- Time the recount on the background loop over the active workspace's messages; it must use the critical round's narrower read, not the full snapshot projection.
- The tray itself is checked only in a real-app run (AC6).

## Assumptions and risks

- The window always shows `Settings.activeWorkspace`, so counting the active workspace matches the sidebar (AC2). Not verified in code.
- The recount's cost on the background loop is not measured yet.
- Whether clearing the tray title leaves no empty space beside the template icon (AC3) is checked only in the real-app run.
