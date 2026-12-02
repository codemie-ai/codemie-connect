# Compact Meetings: back to workspace-app, with a smaller header · design

**Status:** approved by the user on 2026-12-02.
**Reverts:** `2026-12-01-compact-meetings-side-panel-design.md` (commits 003d6e9..b213c9c) and the text-loss fixes built on it (b213c9c..cab91a9).

## Intent

The user wants all of the side panel work removed, so that Compact's Meetings page matches the `workspace-app` branch (1969384, merged here as 06111ca). The only change on top is in Compact: the meeting header and the fonts shrink to the sizes Compact uses on its other screens, to save space. **[user]**

## Goals

- Meetings code, tests, tour stops and guides match 06111ca in both views. That covers the window, the native side (the `sidePanel` setting in `meetings/model.rs`, and `library_ops.rs`) and the contract fixtures.
- Everything since then that isn't side panel work stays: plugin templates (cab91a9..4173b2d) and the tour fix 30f65dd, including their small edits to the meeting screens (`docTemplateKind`, `templateLinkLabel`, "From plugins" in the template menu, the plugin badge in Make notes).
- In Compact only:
  - The meeting title uses `--ws-fs-title` (20 px in Compact) and the UI font, instead of the fixed 24 px sans.
  - The meta line and tabs are tighter.
  - The summary text (`.ws-md`) uses Compact's type tokens: body 13 px, and headings from `--ws-fs-heading-*` instead of the fixed 20 px.
  - Spacing matches the Tasks and Inbox heads.

- **Search always shown [user, option 1 of `meetings-search.html`]:** the meetings list's existing search field ("Search titles and people", `#meetings-search`) is always drawn at the top of the list, in both views. The 🔍 button that opened it goes. Typing still filters titles and people, ✕ clears, and `/` focuses it. Matches are marked in the rows. The empty result is unchanged ("Nothing matches …"). Default's parity baseline gains this one allowed difference.

## Non-goals and anti-goals

- No other change to Default beyond the always-shown search. Its parity checks pass with the allowed differences as at 06111ca plus that one.
- No new Meetings features. Keeping any side panel idea is a new request.
- Anti-goal: losing plugin templates behaviour, or leaving dead side panel code, setting keys or CSS behind.

## Approaches

| Approach | Trade-off | Decision |
|---|---|---|
| **1. `git revert` the side panel and text-loss commits, newest first, in one revert commit series; resolve conflicts in favour of the templates edits** | History says exactly what was undone. Conflicts are limited to the files templates also touched (`view-meeting-tabs.js`, `view-meetings.js`, `meetings-model.js`, settings, tour script, browser checks). | **My call** |
| 2. Check out the 06111ca versions of the meetings files and reapply the templates hunks by hand | Faster, but easy to drop a templates hunk unnoticed, and the history explains nothing. | Not chosen |

## Decisions (my calls, for the user to check)

- **The text-loss fixes are reverted too, including B** (the native `baseCreatedAt` check). They were built on the side panel editor. B's window side goes with it, and a native check that nothing sends would be dead code. Cost if wrong: the "notes deleted and made again" bug from the text-loss report returns. It is rare, and B can be re-added on its own later.
- **Stored settings.** A meeting-view settings file saved with `sidePanel` must still load after the revert. The unknown key is ignored and the old `actionItems`/`openOn` keys are used. The builder confirms this with a test, because the user's own data folder has run this branch.
- **The side panel spec and plan stay in `docs/`,** each marked "Reverted on 2026-12-02 by `2026-12-02-compact-meetings-revert-design.md`". The guides go back to their 06111ca text, plus the templates lines.
- **The tour** goes back to the 06111ca meeting stops and keeps T88–T90. `make tour` must pass, and the stop count may change.

## Done when

- `make check` and every browser set pass. Parity has no allowed differences beyond 06111ca's. `make tour` passes.
- `git diff 06111ca HEAD -- <meetings files>` shows only the templates edits and the Compact header and font change.
- A Compact screenshot of a ready meeting shows a 20 px title and 13 px summary text, with Default's screenshot unchanged.
