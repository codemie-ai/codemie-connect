# Inbox attention count that explains itself, and Done on every item — Story

**Date**: 2026-12-21
**Status**: Approved
**Architecture review**: intent, 2026-12-21, af02595ff996
**Ticket**: —
**Mockup**: mockup.html — clickable mockup; style from ui/codemie-tokens.css, ui/workspace/workspace.css

---

## Context

- The sidebar Inbox badge, the menu bar's Inbox part and Today's "Needs your reply" all show one number: unacknowledged Critical items plus Needs reply items, one per chat. With Critical 93 and Needs reply 1 the badge reads 94, so the arithmetic is right, but no label or tooltip anywhere says what the number counts. FYI, Low priority, Waiting and Decisions are left out without a word, and Today calls the sum "replies".
- The menu bar number also adds tasks due today or overdue, so it can be higher than the sidebar badge.
- The Inbox tab counts follow the Outlook/Teams filter and search; the sidebar badge and the menu bar do not. Changing the filter alone makes the numbers disagree.
- The Critical tab counts only items not yet opened, but lists opened ones too. Opening a Critical item marks it seen, so its count drops on click.
- Done exists only in the reader, after an item is opened. List rows have no Done. "Mark all as done" works on Needs reply, Waiting, FYI and Low priority but is blocked on Critical on purpose ("Critical needs a review"), in the window and in the native side. The user has 93 Critical items and no quick way to clear them.

---

## Complexity

**Size**: M (19/36) · **Recommended flow**: sdlc-standard

Window (sidebar, Inbox, Today) and native (menu bar, decision handlers, alert acknowledge) must stay consistent; lifting the Critical bulk-Done guard and inline row Done have no exact precedent.

---

## Story

**As a** Connect user triaging Outlook and Teams in the Inbox, **I want** the attention number in the sidebar and the menu bar to say what it counts and match the tabs I see, and to mark any item done straight from the list, **so that** I trust the number and can bring it to zero without opening every item.

---

## Background

The user sees "Inbox 94" in the sidebar and tabs of 93, 1, 19, 6 and 18 in the Inbox, and cannot tell how they relate. The badge is right but unexplained, and other surfaces (menu bar, Today, filtered tabs) present the same or a similar number under different meanings. At the same time, the only way to clear the 93 Critical items is to open each one and press Done, so the number never comes down. Both problems undermine the menu bar counter, which exists to tell the user at a glance how much needs them.

---

## Acceptance Criteria

**The count explains itself (Option A)**

- [ ] AC1: Given the Inbox has 93 unacknowledged Critical items and 1 Needs reply item, when the user hovers the sidebar Inbox badge, then it reads 94 and its tooltip says "93 critical + 1 needs reply", where the needs-reply part counts only Needs reply conversations not already counted under Critical.
- [ ] AC2: Given the Inbox screen is open, when the user looks at the lane tabs, then the Critical and Needs reply tabs carry a mark showing they are counted in the Inbox badge and the menu bar, explained in the mark's hover tooltip (no explanatory paragraph under the tabs), and FYI, Low priority, Waiting and Decisions carry no such mark.
- [ ] AC3: Given the All filter and no search, when the user compares the sidebar badge with the tabs, then the badge equals the Critical tab count plus the Needs reply tab count, where a conversation in both lanes counts once (the Needs reply tab counts the same way).
- [ ] AC4: Given the user switches the filter to Outlook or Teams, types a search, or turns on Show archived or Include snoozed, when the tab counts change, then each counted tab shows "x of y" (filtered of total), and the sidebar badge and the menu bar keep the unfiltered total.
- [ ] AC5: Given the menu bar counter shows both Inbox and due tasks, when the user looks at the menu bar, then the Inbox number and the task number are shown apart (for example "94 · 3 tasks"), and the Inbox part equals the sidebar badge.
- [ ] AC6: Given the menu bar counter has the tasks source turned off, when the user looks at the menu bar, then only the Inbox number shows and it equals the sidebar badge.
- [ ] AC7: Given Today shows the attention card and stat, when the user reads them, then their label describes Critical and Needs reply together (not "replies" only), their number equals the sidebar badge, clicking them opens the Inbox on Critical when it has unseen items and otherwise on Needs reply, and the widget picker and Inbox pin use the same label.
- [ ] AC8: Given the user opens a Critical item, when it becomes seen, then the item stays in the Critical list marked as seen, the Critical tab, the sidebar badge and the menu bar all drop by one at the same time, and the Critical tab shows one number: the Critical items not yet seen; the legend says seen Critical items stay listed but are not counted.

**Done on every item (Option A from the scope question)**

- [ ] AC9: Given any list row in any lane, Critical included, when the user presses its Done action, then the item (its whole thread) leaves the list, an Undo is offered, and every count that included it drops by one.
- [ ] AC10: Given the user presses Done on a row, when the action runs, then the row is not opened in the reader and no other row is selected or acknowledged as a side effect.
- [ ] AC11: Given the Critical tab has items, when the user presses "Mark all as done", then every item in the tab as currently filtered is marked done, an Undo is offered, and the Critical count, the sidebar badge and the menu bar drop accordingly.
- [ ] AC12: Given the user pressed Done or "Mark all as done", when they press Undo, then the items come back to their lanes; Needs reply items and other non-Critical items count again as before, and Critical items come back marked as seen and are not counted again.
- [ ] AC18: Given a Critical item with an unacknowledged alert, when the user marks it done from the row, the bulk bar or the reader, then its alert is acknowledged and any queued reminder for it does not fire, and a later new critical message in that conversation raises a new alert.

**Negative and edge cases**

- [ ] AC13: Given the Outlook filter is on, when the user presses "Mark all as done" on Critical, then only the Outlook items in Critical are marked done; Teams Critical items stay untouched.
- [ ] AC14: Given an item is marked done, when new messages arrive in a different chat, then the done item does not return and is not counted again; a new message in the same thread is triaged as new.
- [ ] AC15: Given the attention count is above 99, when the user looks at the menu bar, then the Inbox part shows "99+" and its tooltip gives the exact split ("N critical + M needs reply"), while the sidebar badge tooltip still gives the exact split.
- [ ] AC17: Given the Inbox count is 0 and tasks are due, or the Inbox source is turned off, when the user hovers the menu bar, then due tasks are named as tasks and never as items that "need you" from the Inbox.
- [ ] AC19: Given the menu bar menu lists Critical, Needs reply and Tasks due today or overdue, when the user clicks one of those rows, then Connect comes to the front on that target: the Inbox on the Critical tab, the Inbox on the Needs reply tab, or Tasks filtered to due today and overdue; clicking the "Inbox: needs you" header opens the Inbox on Critical when it has unseen items, otherwise on Needs reply.
- [ ] AC16: Given a lane is empty, when the user looks at its tab and bulk bar, then no "Mark all as done" is offered for it.

---

## Out of Scope

- NG1: Changing which messages are classified as Critical (93 Critical items suggests the rules are too broad). Follow-up story: narrow the Critical rules; until then bulk Done on Critical is the workaround.
- NG2: Changing which lanes count toward the attention number (FYI, Low priority, Waiting and Decisions stay uncounted).
- NG3: Decisions' own Approve/Skip actions and the topbar bell count.
- NG4: Swipe gestures, keyboard shortcuts for Done beyond what exists today.

---

## Decisions

- D1: Should Critical items be clearable in bulk? → Option A: yes, "Mark all as done" works on Critical as on the other lanes, and every row gets its own Done — user
- D2: How should the attention count look across the sidebar, menu bar and tabs? → Option A, same rule (unacknowledged Critical + Needs reply), labelled: counted tabs marked, sidebar tooltip with the split, filters show "x of y", menu bar shows Inbox and tasks apart (mockup-options.html, Q1) — user
- D3: Is bulk Done on Critical protected by a confirmation? → No confirmation; an Undo is offered, as for the other lanes — proposed by PO: matches the existing "Mark all as done" behaviour and the Q1 mockup
- D4: What does Done on a row do? → The same as Done in the reader today: the whole thread is marked done — proposed by PO: one meaning of Done across the reader, the row and the bulk bar (technical-analysis.md, Purpose C)
- D5: Does opening a Critical item still mark it seen? → Yes; it stays listed as seen and stops counting; the Critical tab shows one number (not yet seen), and the legend explains that seen items stay listed — user (mockup review: "just 1 number is enough")
- D6: How is a conversation in both Critical and Needs reply counted? → Once, under Critical, in the badge, the tooltip and the Needs reply tab alike — proposed by PO: architecture review
- D7: Where does Today's attention card lead? → To Critical when it has unseen items, otherwise Needs reply — proposed by PO: architecture review
- D9: Does Done on a Critical item (row, bulk or reader) acknowledge its alert? → Yes: Done acknowledges the alert and cancels its queued reminders; Undo brings the item back as seen, not counted — user
- D10: What does clicking a row in the menu bar menu do? → Opens Connect on that row's target tab (Critical, Needs reply, due tasks) — user (mockup review)
- D8: Does Done get an Undo everywhere? → Yes, reader Done gets the same Undo as the row and the bulk action — proposed by PO: architecture review
- D11: Is there an explanatory paragraph under the lane tabs? → No; the counted mark's tooltip explains it, and only the Show archived view keeps its short "Archived — not counted" line — user (PR #113 review)

---

## Open Questions

- None

---

## Sources

- technical-analysis.md
- mockup-options.html (Q1 options A/B/C; A chosen)
