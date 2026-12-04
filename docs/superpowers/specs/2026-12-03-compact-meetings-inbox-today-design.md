# Compact Meetings like Default, two-line Compact Inbox rows, and in-place reply on Today · design

**Status:** approved by the user on 2026-12-03 (the meetings design was approved with "also"; the Inbox and Today items are the user's answers). Calls made by the designer are marked **[call]**.
**Amends:**
- `2026-12-02-compact-meetings-revert-design.md`, for Compact's meeting page.
- `2026-11-22-compact-view-design.md`, for the Compact Inbox rows.
- `2026-11-30-default-view-parity-design.md` § "Needs your reply" in Default: Default rows now open in place too.

## 1. Compact Meetings = Default's meeting screen, with smaller text **[user]**

The user said Compact's meeting tab doesn't follow Default, and asked to "simply reduce text size, keep same structure Notes, Transcript, etc".

- **Structure.** In Compact, the meeting page draws exactly what Default draws:
  - the header;
  - the **Notes · Transcript · Tasks · Files** tabs;
  - the Notes tab's document tools: the version picker, "+ New summary", Edit and ⋯;
  - Default's links (`#/meetings/<id>/<pane>`).

  There is one screen and no Compact-only copy of it.
- **What Compact loses:** the pinned summary-tab strip, the action-items column beside the summary, and the strip's ⋯. Action items are in the Tasks tab and in the notes. **[user, by approval]**
- **Size only.** The meetings list pane and every other Compact screen stay as they are. On the meeting page, Compact scales type and spacing down with its existing tokens (`html[data-view="compact"]`):
  - the title uses `--ws-fs-title`, which is 20 px in Compact;
  - the body and the document use `--ws-fs-body`, 13 px;
  - the tabs, headings, tables and meta use the matching Compact tokens.
- **Settings for the Compact strip** are hidden in Compact: pinned summary tabs and "Action items" on or off. Nothing stored is deleted. **[call]**
- **Default doesn't change.** Parity passes with no new allowed differences.

## 2. Compact Inbox rows on two lines **[user]**

The user wants Compact Inbox rows "not only header, but 1 liner … with last written". They showed this shape:

```
○ AI/Runway · Teams chat (critical)                                1h ⋯
  Kateryna: we'll do it differently, put her in onboarding …
```

- **Line 1 (header):**
  - the sender, or the chat's name;
  - "· Teams chat" or the mail subject;
  - the critical chip, if any;
  - on the right, the age and the row's ⋯.

  This keeps today's unread mark, attachment and flag icons.
- **Line 2:** the last message as "<Sender>: <text>", one line with an ellipsis, in a muted colour.
  - For a 1:1 chat or a mail, the "<Sender>:" prefix is left out when the sender is already the header name. **[call]**
  - Mail shows the latest message's text.
- **Unchanged:** rows still open in place, and opening a row closes the one open before. Default's Inbox doesn't change.
- **Today was checked:** Today's "Needs your reply" rows already have a header plus a one-line preview in both views, so they need no new row shape.

## 3. Reply or Reply inline, on Today, in both views **[user]**

The user asked for an "ability to reply inline on both views default and compact, not redirect". They then added: "add reply inline option on today where reply is. so that user can choose either inline or current flow".

- **A click on a row keeps the current flow.** Default opens the message in Inbox; Compact opens the row in place.
- **Two new actions on each row**, beside "Draft reply", in both views. They appear on hover and on keyboard focus, and are always reachable by Tab.
  - **"Reply inline"** opens the row in place on Today. It shows the last messages of the thread, then the reply composer:
    - Default uses its own reply form (Save draft, Review & send). **[call]**
    - Compact uses its composer.

    A second click on "Reply inline", or on the open row, closes it. One row is open at a time.
  - **"Reply"** goes to the message in Inbox with its reply box: the current flow, in both views. The names "Reply" and "Reply inline" are the user's (2026-12-03).
- **"Draft reply" is unchanged:** it follows the row's current flow.
- **Typed text** is kept per conversation, as in Inbox. The send guards are unchanged: Review & send, mail confirm, and no double send.
- **Default's only new difference:** the two row actions, and the in-place row once "Reply inline" is used. Nothing changes until the person picks "Reply inline".

## Non-goals

- New Meetings features, or changes to the meetings list, Default's meeting screen, Inbox's Default rows, or Today's other cards.

## Anti-goals

- Lost typed reply text.
- Two rows open at once.
- A Default view that changes beyond item 3.
- Compact meeting features silently kept in a second copy of the screen.

## Approaches

| Approach | Trade-off | Decision |
|---|---|---|
| **1. Compact draws Default's meeting view, scaled by its tokens** | One screen, so the two can't drift. Compact-only meeting code and checks are removed. | **Chosen** |
| 2. Restyle Compact's own meeting screen to look like Default | Two copies keep drifting, which is the cause of this request. | Ruled out |

For items 2 and 3, there is one sensible way: extend the existing row and in-place code.

## Left to the builder

- Spacing, and the exact Compact tokens for each meeting-page element.
- Which Compact-only meetings code and tests become dead and are removed.
