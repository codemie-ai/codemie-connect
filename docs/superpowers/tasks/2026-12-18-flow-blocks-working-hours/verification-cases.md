# Verification scenarios — flow-blocks-working-hours

15 scenarios

| ID | Title | Priority | Layer | Covers |
|---|---|---|---|---|
| flow-blocks-working-hours_TC_001 | A limited tracked item shows '<time> left' with the working-hours hover | P1 | e2e_ui | AC1, AC3 |
| flow-blocks-working-hours_TC_002 | Under 30 minutes left the chip turns amber | P1 | e2e_ui | AC1 |
| flow-blocks-working-hours_TC_003 | Overdue is red and counted in working time across a weekend | P1 | e2e_ui | AC1, AC3 |
| flow-blocks-working-hours_TC_004 | Today's Tracked section lists overdue first and counts need-us and overdue | P1 | e2e_ui | AC7 |
| flow-blocks-working-hours_TC_005 | Chips refresh each minute without a reload on Today and in the Inbox | P2 | e2e_ui | AC13 |
| flow-blocks-working-hours_TC_006 | Rows of a flow without a limit carry no chip | P2 | e2e_ui | AC11 |
| flow-blocks-working-hours_TC_007 | Weekday free time with default working hours is unchanged | P1 | e2e_ui | AC9 |
| flow-blocks-working-hours_TC_008 | With default working hours a weekend shows no free time and 'Workday over' | P1 | e2e_ui | AC9 |
| flow-blocks-working-hours_TC_009 | Settings Working hours saves and Today follows without a reload | P1 | e2e_ui | AC9, AC13 |
| flow-blocks-working-hours_TC_010 | The Track step edits the limit, own hours and mention switch | P1 | e2e_ui | AC8, AC10 |
| flow-blocks-working-hours_TC_011 | A flow saved without the new fields keeps its track unchanged | P2 | e2e_ui | AC11 |
| flow-blocks-working-hours_TC_012 | The mention switch is not offered on a mail trigger | P2 | e2e_ui | AC10 |
| flow-blocks-working-hours_TC_013 | Validation in the editor points at the Track field | P2 | e2e_ui | AC10 |
| flow-blocks-working-hours_TC_014 | Default working hours are not serialized and pre-existing fixtures are unchanged | P1 | e2e_cli | AC11 |
| flow-blocks-working-hours_TC_015 | Existing browser checks still pass apart from the known baseline | P2 | e2e_ui |  |

### flow-blocks-working-hours_TC_001 — A limited tracked item shows '<time> left' with the working-hours hover

**Preconditions**

- browser run of the real ui/ against the mocked native bridge
- workspace zone Europe/Kyiv, clock fixed at Mon 2026-12-21 10:00
- tracked rows carry projected trackedDueAt, trackedClockStart and trackedSpans (Mon-Fri 09:00-18:00)

1. open Today with a tracked chat item whose 2-hour limit started Mon 09:30 → the Tracked section row shows a neutral '1 h 30 min left' chip
2. read the chip's hover title → 'Due 11:30: 2 working hours from 09:30'
3. open the Inbox → the same item's row carries the same chip

- Verification: spec AC1, AC3; DOM text, badge tone class and title attribute
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_002 — Under 30 minutes left the chip turns amber

**Preconditions**

- browser run of the real ui/ against the mocked native bridge
- workspace zone Europe/Kyiv, clock fixed at Mon 2026-12-21 10:00
- tracked rows carry projected trackedDueAt, trackedClockStart and trackedSpans (Mon-Fri 09:00-18:00)

1. open Today with a tracked mail item due at 10:15 → its chip reads '15 min left' with the warning tone

- Verification: spec AC1; badge tone class
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_003 — Overdue is red and counted in working time across a weekend

**Preconditions**

- browser run of the real ui/ against the mocked native bridge
- workspace zone Europe/Kyiv, clock fixed at Mon 2026-12-21 10:00
- tracked rows carry projected trackedDueAt, trackedClockStart and trackedSpans (Mon-Fri 09:00-18:00)

1. open Today with an item whose 60-minute limit started Fri 16:00 (due Fri 17:00) → the chip reads 'Overdue 2 h' (Fri 17-18 plus Mon 09-10), not the wall-clock 65 hours, with the error tone

- Verification: spec AC1, AC3; DOM text and tone
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_004 — Today's Tracked section lists overdue first and counts need-us and overdue

**Preconditions**

- browser run of the real ui/ against the mocked native bridge
- workspace zone Europe/Kyiv, clock fixed at Mon 2026-12-21 10:00
- tracked rows carry projected trackedDueAt, trackedClockStart and trackedSpans (Mon-Fri 09:00-18:00)

1. open Today with overdue, amber, neutral and no-limit tracked items → the overdue item is listed first, then the amber one
2. read the section header → it reads '<N> need us · 1 overdue' with N the listed items

- Verification: spec AC7; DOM order and header text
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_005 — Chips refresh each minute without a reload on Today and in the Inbox

**Preconditions**

- browser run of the real ui/ against the mocked native bridge
- workspace zone Europe/Kyiv, clock fixed at Mon 2026-12-21 10:00
- tracked rows carry projected trackedDueAt, trackedClockStart and trackedSpans (Mon-Fri 09:00-18:00)

1. advance the page clock 5 minutes on Today → the amber chip reads '10 min left' and the 1 h 30 min chip reads '1 h 25 min left'
2. open the Inbox and advance another 5 minutes → the Inbox row chip moves on to '1 h 20 min left' without a reload

- Verification: spec AC13; DOM text after page.clock.runFor
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_006 — Rows of a flow without a limit carry no chip

**Preconditions**

- browser run of the real ui/ against the mocked native bridge
- workspace zone Europe/Kyiv, clock fixed at Mon 2026-12-21 10:00
- tracked rows carry projected trackedDueAt, trackedClockStart and trackedSpans (Mon-Fri 09:00-18:00)

1. open Today and the Inbox with a tracked item of a flow without a limit → the item is listed with its tracked badge and no deadline chip

- Verification: spec AC11 'Rows without a limit carry no new fields'
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_007 — Weekday free time with default working hours is unchanged

**Preconditions**

- browser run against the mocked bridge
- settings without workingHours (as saved before this change)
- clock Mon 2026-12-21 12:00 Kyiv

1. open Today → the Free time stat reads 'Until 18:00', not 'Workday over'

- Verification: spec AC9; stat text
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_008 — With default working hours a weekend shows no free time and 'Workday over'

**Preconditions**

- browser run against the mocked bridge
- settings without workingHours
- clock Sat 2026-12-19 12:00 Kyiv

1. open Today → the Free time stat reads '—' with 'Workday over' and no 'free until' text appears

- Verification: spec AC9 as amended by the user, 2026-12-21
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_009 — Settings Working hours saves and Today follows without a reload

**Preconditions**

- browser run against the mocked bridge
- settings without workingHours
- clock Sat 2026-12-19 12:00 Kyiv

1. open Settings > General → the Working hours form shows Mon-Fri checked, Sat and Sun unchecked, 09:00 to 18:00
2. check Sat, set 08:00 to 20:00 and Save → settings_update carries workingHours {days [1..6], start 08:00, end 20:00} and the toast says 'Working hours saved.'
3. open Today → the Free time stat reads 'Until 20:00'

- Verification: spec Approach 1, AC9, AC13; bridge call payload and DOM
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_010 — The Track step edits the limit, own hours and mention switch

**Preconditions**

- browser run against the mocked bridge
- a chat_from flow with track and limitMins 60

1. open the flow in the editor → the Track step shows Response limit 60, 'Use its own working hours' off with its day and time fields hidden, and the mention switch
2. turn on own working hours, set Mon-Thu 10:00 to 16:00, turn on mentions, Save → automation_save track carries limitMins 60, workingHours {days [1,2,3,4], start 10:00, end 16:00} and mentionsAtOnce true

- Verification: spec Approach 2, AC8; bridge call payload
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_011 — A flow saved without the new fields keeps its track unchanged

**Preconditions**

- browser run against the mocked bridge
- a chat_from flow with track and none of the new fields

1. open it in the editor and Save without changes → automation_save track has no limitMins, workingHours or mentionsAtOnce key

- Verification: spec AC11; bridge call payload
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_012 — The mention switch is not offered on a mail trigger

**Preconditions**

- browser run against the mocked bridge
- a mail_from flow with track

1. open it in the editor → the Track step shows the Response limit but no visible 'Mentions of me count at once' switch

- Verification: spec AC10, Approach 7
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_013 — Validation in the editor points at the Track field

**Preconditions**

- browser run against the mocked bridge
- automation_save answers a native-shaped validation refusal (field track.workingHours.start) when the own hours start at or after their end

1. set the Response limit to 5 and Save → nothing is saved, the editor shows the range message and focuses #auto-track-limit
2. on a flow with its own hours, set 18:00 until 09:00 and Save → the editor stays open, #auto-track-hours-start is aria-invalid and the refusal text is shown

- Verification: spec AC10; bridge calls, focus, aria-invalid and error text
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_014 — Default working hours are not serialized and pre-existing fixtures are unchanged

**Preconditions**

- checkout at HEAD
- cargo on PATH

1. diff the pre-existing native-written contract fixtures between the merge base and HEAD → changes-since.json and changes-tracked-move.json are byte-identical; no pre-existing fixture's settings carry workingHours
2. run the native settings serialization and contract fixture tests by name → they pass and the fixtures are not stale

- Verification: user decision 2026-12-21 (default workingHours not saved), spec AC11
- Disposition: automate — run by verification

### flow-blocks-working-hours_TC_015 — Existing browser checks still pass apart from the known baseline

**Preconditions**

- browser run of the whole harness at HEAD

1. run the full browser harness → every check passes except the four recorded as pre-existing (Analytics A5 KPI notes; Updates 'no update banner on Today', dark and light)

- Verification: regression on the whole UI; baseline from the tracked-state run
- Disposition: automate — run by verification

