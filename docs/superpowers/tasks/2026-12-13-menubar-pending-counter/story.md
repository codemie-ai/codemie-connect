# Menubar Pending Counter — Story

**Date**: 2026-12-13
**Status**: Approved
**Architecture review**: intent, 2026-12-13, ff0f5981422e
**Ticket**: —

---

## Context

- The app already has a menubar icon, but it is built once at launch and never changes afterwards; nothing shows a count there today.
- The Inbox sidebar badge already counts what needs the user: reply-lane items plus unacknowledged critical items, with each chat counted once. A second, reply-only count exists but only a status check uses it.
- These counts are worked out only in the app window. With Background on, the window hides, and the code doesn't show whether the counts keep updating while it is hidden.
- Plugins already show counters, but only as badges on their own pages, which the app adds up for the sidebar. They have no way to reach the menubar.
- Settings has no menubar section yet.

---

## Complexity

**Size**: M (20/36) · **Recommended flow**: sdlc-standard

Spans the menubar icon, Settings, the Inbox count and a new list of counter sources; the main risk is keeping the count current while the window is hidden, which has no precedent and no tray tests.

---

## Story

**As a** person who keeps CodeMie Connect running in the background, **I want** the menubar to show how many inbox items are waiting for my reply **so that** I know at a glance whether anything needs me, without opening the window.

---

## Background

Today the only way to see pending replies is to open the app window and look at the Inbox badge. When the app runs in the background, replies pile up unnoticed. A number next to the menubar icon answers "does anything need me?" at a glance. The counter is built as a list of sources, with the Inbox as the first one, so plugins can add their own counts later without changing how the menubar works.

---

## Acceptance Criteria

- [ ] AC1: Given the menubar counter is on and the Inbox has 3 items needing the user, when the user looks at the menubar, then the number 3 shows next to the app icon.
- [ ] AC2: Given the menubar counter is on, when the count has settled (AC5), then the Inbox source's contribution equals the Inbox sidebar badge (reply items plus unacknowledged critical items, each chat counted once).
- [ ] AC3: Given the menubar counter is on and nothing needs the user, when the user looks at the menubar, then only the icon shows: no "0" and no empty space.
- [ ] AC4: Given a number shows in the menubar, when the user hovers over the icon or uses a screen reader, then it reads the state in words, for example "3 need you".
- [ ] AC5: Given the user replies to, acknowledges or completes an item, when the Inbox count changes, then the menubar number updates to match within a few seconds, with no manual refresh.
- [ ] AC6: Given Background mode is on and the window has been hidden for at least 15 minutes, when an item that needs the user arrives or a snoozed item's snooze ends, then the menubar number changes within 60 seconds, without opening the window.
- [ ] AC7: Given the user opens Settings, when they look at the menubar section, then they see an overall "Show count in menu bar" switch and, below it, a list of counter sources with "Inbox: needs you" as its first entry, each with an on/off switch.
- [ ] AC8: Given the user turns "Inbox: needs you" off, when they look at the menubar, then the number disappears straight away, and the choice is kept after the app restarts.
- [ ] AC9 (negative): Given every source in the list is off, when items need a reply, then the menubar shows only the icon, and the Inbox sidebar badge still shows its count as before.
- [ ] AC10 (negative): Given the app has just started and the Inbox count is not known yet, when the user looks at the menubar, then no number shows (rather than a wrong or stale one) until the first count is ready.
- [ ] AC11: Given a second, test-only source with a count of 2 is registered alongside the Inbox source with a count of 3, when both are on, then the menubar shows 5; when the test source is turned off, it shows 3, with no change to the menubar code.
- [ ] AC12 (negative): Given the overall "Show count in menu bar" switch is off, when items need the user or a new source is added in a later update, then the menubar shows only the icon, and the choice is kept after the app restarts.

---

## Out of Scope

- NG1: Plugins contributing counters. This story builds the list of sources and lets new sources join later; the plugin-facing part is a separate story.
- NG2: A Dock icon badge.
- NG3: Drawing a badge or dot on the icon image itself, or changing the icon's colour.
- NG4: Showing a separate number for each source in the menubar.
- NG5: Changing how the Inbox decides which items need a reply.
- NG6: Changes to the menubar's drop-down menu.

---

## Decisions

- D1: Which items should the menubar number count? → The same as the Inbox sidebar badge: reply items plus unacknowledged critical items, each chat counted once — user
- D2: How should the count appear? → A number next to the icon, hidden at zero, with a tooltip — user (wording "3 need you" proposed by PO: architecture review, since the count includes critical items, not only replies)
- D3: Can the counter be turned off? → Yes, from Settings — user
- D4: How do counts from several sources combine? → One total in the menubar; Settings lists the sources (Inbox now, each plugin later), each with its own on/off switch, and turning every source off hides the number — user
- D5: Is the Inbox replies source on or off by default? → On — proposed by PO: the feature exists so the user notices pending replies without setting anything up; turning it off is one switch.
- D6: What shows before the first count is known after launch? → Nothing, until the first count arrives — proposed by PO: a stale or zero number would mislead (AC10).
- D7: What is a counter source? → A named entry with a label, an on/off switch and a count that stays current while the window is hidden; the menubar shows the sum of the sources that are on. Plugin page badges are worked out only inside the window, so they do not qualify as they are; the plugin story adapts them to this shape rather than adding a third counter mechanism — proposed by PO: architecture review.
- D8: Where does the Inbox source's rule live? → It uses the Inbox badge's one rule; if the count is ever worked out in a second place, a shared test keeps both copies equal. Where it runs is left to the plan — proposed by PO: architecture review.
- D9: Should Settings have one overall "Show count in menu bar" switch above the source list? → Yes: one overall switch, with the per-source switches below it; when it is off, no number shows whatever sources exist or are added later — user

---

## Open Questions

- None
