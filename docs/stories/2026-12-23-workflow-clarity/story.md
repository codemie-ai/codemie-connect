# Workflow setup in one sentence, checked against real messages — Story

**Date**: 2026-12-23
**Status**: Approved
**Architecture review**: —
**Ticket**: —
**Mockup**: mockup-panel.html — shows the direction, not an exact design (D14). mockup.html is the first idea, kept for reference

---

## Context

- A workflow is set up as a list of steps (When, Match, Track, Do). Nothing in the editor says in plain words what the workflow will do, or what it would have caught.
- "Describe the flow" can produce a workflow that looks right and catches nothing. One was saved with a channel rule that matched 0 of 25 channels, with no warning (the cause is fixed in a69f4df9; the missing warning is not).
- "Describe the flow" can also add things nobody asked for, such as a Claude run for every message and a card on Today.
- The team ("Our side" in the Track step) is a checkbox list of every known person: hundreds of rows, no search. Many people appear twice, once by email and once marked "(Teams)", and only the Teams entry matches channel posts. Someone who has only written in channels Connect does not watch yet is missing.
- The team is stored per workflow, up to 20 people (`track.ourSide`), and "Describe the flow" cannot fill it.

---

## Complexity

**Size**: not scored yet · **Recommended flow**: score before planning

The screen itself is UI work. The preview is the uncertain part: it has to read recent posts of channels Connect does not sync yet.

---

## Story

**As a** Connect user whose team answers clients in Teams channels, **I want** to see a workflow as one plain sentence next to the conversations it would show me now **so that** I know it is right before I turn it on.

---

## Acceptance Criteria

**The screen**

- [ ] AC1: Given a new or saved workflow that tracks Teams channels, when I open it, then its name and what it should do, in my own words, are the main part of the screen. Its settings are all visible in one compact area beside it, with no steps to walk through, and one plain sentence says what will happen, including what it sends and to whom.
- [ ] AC2: Given the settings, when I change one, then it is edited in place, the sentence and the preview follow at once, and nothing else on the screen moves out of reach.
- [ ] AC3: Given I describe the workflow, when I ask Connect to fill in the settings, then they are set from my words for me to check. Anything it added that I did not ask for (a Claude run, a card, a notification, a report) is named, and anything it could not work out is marked for me to choose. That includes the team: a name that can mean one person seen in Teams is added, any other is asked about, and nobody is taken off.
- [ ] AC4: Given I need an option the settings do not show, when I choose Advanced, then today's steps open with the same workflow, and what I change there shows in the settings and the sentence.
- [ ] AC21: Given another kind of workflow is moved to this screen later, when it is added, then it only has to name which settings and which preview it uses; the frame, the description, the sentence and the footer stay the same.
- [ ] AC23: Given any workflow, when I open it or fill in its settings, then it is written out as a draft in plain words with its main steps highlighted. Clicking a highlighted part opens that setting beside the draft, the draft follows as I change it, and a part that is missing or unclear is marked.
- [ ] AC24: Given a workflow that is not saved, when I test it, then I choose one of the recent items that would have started it (or run it once, for a schedule), and see what Claude makes of it. Nothing is sent, saved, staged or notified, and I can stop it.
- [ ] AC25: Given nothing from the last 30 days would have started it, when I look at the test, then it says so. After I change the workflow, an earlier result is marked as old.

**The team**

- [ ] AC5: Given the team editor, when it opens, then each person is one card with their photo or initials, name and the number of these channels they replied in lately. Clicking a card adds or removes them. No person appears twice.
- [ ] AC6: Given the team editor, when I look at the order, then people who reply in these channels come first, most channels first, followed by other people I know. A search box finds a person by name or email.
- [ ] AC7: Given a person has written in one of the chosen channels, when the editor opens, then they can be picked even if Connect has never seen them in a chat.
- [ ] AC8: Given I pick a team, when I save, then it belongs to this workflow only, and the editor says so. I always count without being picked. A 21st person is refused with the reason.

**The preview**

- [ ] AC9: Given chosen channels and a team, when I look beside the sentence, then I see the conversations from the last 14 days that would be waiting now, late ones first, each with the channel, who asked, the message and how long it has waited in working hours. Answered ones are folded with their count.
- [ ] AC10: Given the preview, when I change the channels, the team or the time limit, then it updates without saving.
- [ ] AC11: Given a conversation whose last reply is from someone who is neither the asker nor on the team, when I see it, then it asks "<name> replied. On your team?", and one click adds them.
- [ ] AC12: Given the preview is loading, some channels cannot be read, or Microsoft asks Connect to slow down, when I look at it, then it says which channels are missing and never shows "nobody is waiting" for them.
- [ ] AC13: Given the same messages, when the workflow is turned on, then it marks the same conversations as waiting as the preview did.

**What counts as waiting** (found on the first real run)

- [ ] AC17: Given a thread that started before the period Connect reads, when someone replies in it now, then the reply is read and the conversation is followed. Today a thread is judged by its first post, so a new reply in an older one is missed.
- [ ] AC18: Given a client's last message only thanks, confirms or says it is solved, when a team member had answered or the client says it works, then the conversation is not waiting. A message with a question or a new problem still is.
- [ ] AC19: Given a thread where only people outside the team talk to each other, when I look at the preview, then I can mark it "Not a client question" in one click, and it stays out until a new message arrives.
- [ ] AC20: Given a thread the team started, when nobody outside the team has replied in it, then it is not waiting and does not show in the preview.
- [ ] AC22: Given a teammate's reply in a channel is only "Done", when the conversation is judged, then it is answered. "Ok" still is not: it only promises to look.

**Turning it on**

- [ ] AC26: Given Connect is installed or updated, when I have not turned Workflows on in Settings › General, then no workflow starts, tracks, reads a channel or sends, and their screens are hidden. Saved workflows are kept as they were and go on once it is turned on. The Twin's rules and replies are not affected.
- [ ] AC14: Given no channel matches, no team is picked, or the workflow would otherwise catch nothing, when I look at Turn on, then it is disabled with the reason in one sentence. Saving it switched off is still allowed.
- [ ] AC15: Given a workflow that was on and later matches no channel, when I open Automations, then its row says so.
- [ ] AC16: Given I use only the keyboard or a narrow window, when I use this screen, then every part can be reached and changed, and the preview moves under the sentence.

---

## Out of Scope

- NG1: A team list shared by several workflows. It stays per workflow for now.
- NG2: A back-and-forth chat for building workflows.
- NG3: Withdrawn by D16: every kind of workflow uses this screen.
- NG4: Sending or drafting replies from the preview.

---

## Decisions

- D1: One shared team or one per workflow? → Per workflow for now — user
- D2: How are people picked? → Clickable people cards, not a checkbox list — user
- D3: Overall direction (plain words, live preview, blocked Turn on)? → Accepted in mockup.html; the layout was then changed (D14) — user
- D4: Which workflows first? → Those that track Teams channels, the only kind the mockup covers — user
- D5: What happens to the step editor? → It stays, behind Advanced — user
- D6: How far back does the preview look? → 14 days — user
- D7: When does the preview read the channels from Microsoft? → Each time the screen opens, so it shows the current state; 25 channels take at least 25 requests — user
- D8: Can a workflow be turned on with an empty team? → No, as in the mockup (AC14) — user
- D9: Where is it built? → On the current branch, in #110, not in a pull request of its own — user
- D10: What does the first real run add? → 15 of 17 conversations showed as waiting; most were thanks, answers from people not on the team list, or the team's own notices. AC17 to AC19 cover these — user
- D11: Where is the old-thread fix (AC17) made? → In #110 now, ahead of the rest — user
- D12: Does a thread the team started count as waiting? → Not until someone outside the team replies in it (AC20) — user
- D13: What comes first? → The noise fixes (AC17, AC18, AC20 and applying a changed team to open conversations), then the screen — user
- D14: How closely is the mockup followed? → It sets the direction (description first, settings visible beside it, live preview, plain footer). Details may differ where the app or the content asks for it, and the layout must be flexible — user
- D15: Which workflows use it first? → Those that track Teams channels; the frame is built so that others can follow — proposed
- D16: Is the draft with highlighted steps, and testing without saving, needed for every kind of workflow? → Yes; both were in the first mockup and were lost in the layout change (D14) — user
- D17: How is it rolled out? → Off by default with one switch in Settings, so it can be tested before everyone has it — user

---

## Open Questions

- None

---

## Sources

- mockup.html, accepted by the user on 2026-12-23
- Building a channel-tracking workflow in the app, 2026-12-23
