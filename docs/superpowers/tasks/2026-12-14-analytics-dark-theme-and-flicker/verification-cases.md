# Verification scenarios — fix-analytics-dark-theme-and-flicker

8 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| fix-analytics-dark-theme-and-flicker_TC_001 | Session drawer tabs wear the dark theme | P1 | e2e_ui | AC1, AC2, AC7 |
| fix-analytics-dark-theme-and-flicker_TC_002 | Session drawer tabs wear the light theme | P1 | e2e_ui | AC1, AC2, AC7 |
| fix-analytics-dark-theme-and-flicker_TC_003 | A fetch with a session open does not dim the page or replay the drawer (dark) | P1 | e2e_ui | AC3, AC4, AC5, AC6, AC7 |
| fix-analytics-dark-theme-and-flicker_TC_004 | A fetch with a session open does not dim the page or replay the drawer (light) | P1 | e2e_ui | AC3, AC4, AC5, AC6, AC7 |
| fix-analytics-dark-theme-and-flicker_TC_005 | With reduced motion a freshly opened drawer does not slide (dark) | P2 | e2e_ui | AC5, AC7 |
| fix-analytics-dark-theme-and-flicker_TC_006 | With reduced motion a freshly opened drawer does not slide (light) | P2 | e2e_ui | AC5, AC7 |
| fix-analytics-dark-theme-and-flicker_TC_007 | The rest of the Analytics page behaves as before in both themes | P3 | e2e_ui | AC6 |
| fix-analytics-dark-theme-and-flicker_TC_008 | In the real app the page does not blink with a fetch running or idle, and Settings and the meeting popup look right in both themes | P2 | e2e_ui | AC7 |

### fix-analytics-dark-theme-and-flicker_TC_001 — Session drawer tabs wear the dark theme

**Preconditions**

- Analytics page open in the browser run's mocked native bridge with the analytics contract fixtures
- dark theme

1. Open the Sessions view and a session, so the drawer shows Trace, Tokens & cost and Tools → the drawer opens with its tabs
2. Read the computed styles of the page root, a resting tab and the selected tab → root color-scheme is dark; a resting tab has a transparent background (no light button face); the selected tab's underline is the accent colour

- Verification: Playwright check A8 reads getComputedStyle for color-scheme, the resting tab background and the selected tab ::after background
- Disposition: automate — run by verification

### fix-analytics-dark-theme-and-flicker_TC_002 — Session drawer tabs wear the light theme

**Preconditions**

- Analytics page open in the browser run's mocked native bridge with the analytics contract fixtures
- light theme

1. Open the Sessions view and a session, so the drawer shows Trace, Tokens & cost and Tools → the drawer opens with its tabs
2. Read the computed styles of the page root, a resting tab and the selected tab → root color-scheme is light; a resting tab has a transparent background (no light button face); the selected tab's underline is the accent colour

- Verification: Playwright check A8 reads getComputedStyle for color-scheme, the resting tab background and the selected tab ::after background
- Disposition: automate — run by verification

### fix-analytics-dark-theme-and-flicker_TC_003 — A fetch with a session open does not dim the page or replay the drawer (dark)

**Preconditions**

- Analytics page open in the browser run's mocked native bridge with the analytics contract fixtures
- dark theme
- each analytics read takes 250 ms

1. Open a session in the drawer, wait for the slide-in to end, press Refresh and sample the page every 50 ms while the fetch runs → the body opacity stays 1, no drawer animation runs, the session stays in the drawer, the summary is read again for the progress steps
2. Close the drawer and change the agent filter → the body dims while the read is on its way and returns to full opacity once the answer lands
3. Check the console → no console errors

- Verification: Playwright check A11 samples getComputedStyle(.ws-an-body).opacity and document.getAnimations() during the fetch
- Disposition: automate — run by verification

### fix-analytics-dark-theme-and-flicker_TC_004 — A fetch with a session open does not dim the page or replay the drawer (light)

**Preconditions**

- Analytics page open in the browser run's mocked native bridge with the analytics contract fixtures
- light theme
- each analytics read takes 250 ms

1. Open a session in the drawer, wait for the slide-in to end, press Refresh and sample the page every 50 ms while the fetch runs → the body opacity stays 1, no drawer animation runs, the session stays in the drawer, the summary is read again for the progress steps
2. Close the drawer and change the agent filter → the body dims while the read is on its way and returns to full opacity once the answer lands
3. Check the console → no console errors

- Verification: Playwright check A11 samples getComputedStyle(.ws-an-body).opacity and document.getAnimations() during the fetch
- Disposition: automate — run by verification

### fix-analytics-dark-theme-and-flicker_TC_005 — With reduced motion a freshly opened drawer does not slide (dark)

**Preconditions**

- Analytics page open in the browser run's mocked native bridge with the analytics contract fixtures
- dark theme

1. Emulate prefers-reduced-motion: reduce and open a session → the drawer's computed animation-name is none

- Verification: Playwright check A11 reads getComputedStyle(.ws-an-drawer).animationName under emulated reduced motion
- Disposition: automate — run by verification

### fix-analytics-dark-theme-and-flicker_TC_006 — With reduced motion a freshly opened drawer does not slide (light)

**Preconditions**

- Analytics page open in the browser run's mocked native bridge with the analytics contract fixtures
- light theme

1. Emulate prefers-reduced-motion: reduce and open a session → the drawer's computed animation-name is none

- Verification: Playwright check A11 reads getComputedStyle(.ws-an-drawer).animationName under emulated reduced motion
- Disposition: automate — run by verification

### fix-analytics-dark-theme-and-flicker_TC_007 — The rest of the Analytics page behaves as before in both themes

**Preconditions**

- Analytics page open in the browser run's mocked native bridge with the analytics contract fixtures
- dark and light theme, 1000/1440/1680 px

1. Run Analytics checks A1-A7, A9, A10: overview, filters, notice, Refresh with progress and toast, first-open reading, failed day and retry, old CLI, empty Mac, App tab, layouts → each check passes with no console errors and no overflow

- Verification: Playwright checks A1-A7, A9, A10 of the project's analytics set
- Disposition: automate — run by verification

### fix-analytics-dark-theme-and-flicker_TC_008 — In the real app the page does not blink with a fetch running or idle, and Settings and the meeting popup look right in both themes

**Preconditions**

- debug Tauri app running against a test workspace folder

1. Watch Analytics during a fetch and with the fetch idle in dark and light theme; open Settings and the meeting popup → no dim or flash between progress steps; scrollbars and selects follow the theme

- Verification: by eye in the native app
- Disposition: automate — run by verification

