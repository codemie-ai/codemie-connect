# "Run with": choosing the profile and model where a job starts · design

**Status:** approved by delegation on 2026-12-03. The user said "apply best options and proceed", so the recommended options below stand as their choices. Calls made by the designer are marked **[call]**.
**Amends:** `2026-11-24-profiles-models-design.md` (routes, fallback and Settings › AI stay as they are; this adds a one-off choice beside them).
**Topic:** the third of the four designs: Meetings, templates, then models and harnesses, then Ask.

## Intent

The user wants to choose which AI runs a job at the moment they start it, not only in Settings › AI. This was proposed on 2026-12-01: one small picker wherever a job starts, with Profile, Model, and "Use for: This time / All of that kind". For the first version, profiles and models are enough, and Claude Code is shown as the only harness. **[user, by delegation]**

Today every job re-resolves its profile and model from Settings › AI's routes when it runs (`ai.rs` `choose`/`resolve`). The only per-job choice is an automation's Claude pin.

## Goals

- **A "Run with" control in the three places where a job already starts from a form [call]:**
  - the Draft options popover (`draftPopover`, and its Draft button);
  - the Make notes form, in its side column (`makeNotesForm`), which covers Make notes, Make notes with… and Make again;
  - the Ask page box. The menu's Ask field keeps using the Ask route.
- **The closed control** reads `Run with: <Profile> · <Model>`. For example, "Run with: Claude Code · Profile default", or "CodeMie prod · gpt-5" with a "Using fallback" or "Not working" chip from the same statuses Settings › AI shows. By default it shows the job's route, as resolved now.
- **The open control** has three parts:
  - **Profile:** "Default for <job>", then every profile, using Settings › AI's labels and its "(not ready)" mark.
  - **Model:** "Profile default", then the chosen profile's models.
  - **Use for:** "This time" or "All <kind of job>". The kinds are "All mail drafts", "All chat drafts", "All meeting notes" and "All Ask answers", matching the route rows `mail_draft`, `chat_draft`, `meeting` and `ask`.
- **This time** sends the choice with the request. The job runs with it, and the next job uses the route again. A choice is kept while the popover, form or Ask box stays open, and nothing is remembered across starts. **[call]**
- **All of that kind** saves the choice to that route row through the existing Settings › AI save, then runs the job. Settings › AI shows the new row at once.
- **Fallback is unchanged.** A one-off choice keeps the route row's fallback, as an automation pin does. If the chosen profile isn't ready, or lacks the model, the run falls back before it starts, and the run log records `fallbackFrom` as today.
- **Harness.** The open control has one read-only line, "Harness: Claude Code", because every profile runs through Claude Code (`claude` or `codemie-claude`). Nothing else about harnesses appears.
- **The run log** and the running label ("Drafting with …", "Answering with …") already show what ran. A one-off choice adds the word "chosen" in the run log entry. **[call]**

## Non-goals

- A second harness, or any engine other than Claude Code and CodeMie.
- Changing an automation's pin, its Run now, Summarize, voice import, or plugin runs. They keep their routes or pins.
- A choice on the menu's Ask field or the ✦ quick draft link. These start at once with the route.
- Remembering a one-off choice, per-profile cost or speed hints, a paid test call from the picker, or editing profiles.

## Anti-goals

- A picker that shows a model the profile doesn't offer, or lets a run start with an invalid pair. Native refuses it with a field error, as `ai_settings_save` does.
- The picker changing a route when "This time" was chosen.
- Losing the typed draft instructions, the notes wishes or the Ask question when the control opens or closes.

## Constraints

- **Native:**
  - The requests `ai_draft`, `meeting_notes` and `ask_start` take an optional `run: {profile, model}`. An empty model means the profile's default.
  - It is checked before anything is written: the profile must exist, and the model must be offered by it or empty. Otherwise the request gets a `validation` error on the field `run`.
  - The choice is stored in the job payload as `run`. At run time, a helper next to `pinned()` overlays it on the route before `resolve`, keeping the row's fallback.
  - This changes the shape of these requests and of the job payloads, so the contract fixtures are regenerated with the change.
- **Window:**
  - The control is one pure view and one pure model module, shared by the three places.
  - "All of that kind" goes through the same save the Settings › AI page uses, with no new native op.
  - Workspace changes go through the store's `mutate`. Profile statuses come from the existing `ai_status` (detection), never a paid call.
- **Views:** Compact and Default use the same control, with their own tokens. The UI font stays mono.

## Approaches

| Approach | Trade-off | Decision |
|---|---|---|
| **1. An optional `run` on the three requests, overlaid at resolve like an automation pin** | Small native change that reuses the pin's rule and fallback. One shared window control. | **Chosen** |
| 2. "This time" writes the route, runs, then puts the old route back | No native change, but a second job started meanwhile picks up the temporary route, and a crash leaves it changed. | Ruled out |
| 3. A picker for every job kind, including Run now, Summarize and plugins | Covers everything, but those have no form to hold it, and automations already have pins. | Later, if asked |

## Left to the builder

- Spacing and where exactly the control sits in each form. Reuse existing select, radio and chip classes.
- The exact label for "Default for <job>" in each place: "Default for mail drafts", "Default for meeting notes", and so on.
