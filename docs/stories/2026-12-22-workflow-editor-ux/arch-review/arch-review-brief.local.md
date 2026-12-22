# Architecture review: Workflow editor, wide panel with a step rail (story)

## Verdict

The story mostly solves the problem it was written for. The rail, one step at a time, More options and the layout fixes deal with the editor being long and hard to navigate. The part about finding every problem at once is solved only partly. The editor's own check has no stated list of rules and nothing keeping it in step with the app's core, and the core still reports its own problems one per save, in "automation" wording.

Recommendation: request changes. All five items below are edits to criteria, not a rewrite, and one needs an answer from the requester. Only the intent lens ran, which this profile allows. Most cited code was checked, and one of the lens's claims was corrected (AR-3).

## Findings

### AR-1 (root, medium): keeping the core unchanged makes the editor a second validator, with no rule list and no parity

A user saves a half-finished workflow and sees a list of problems. They fix every one and save again, and one more problem appears that the editor did not check, worded "automation" where the list said "workflow". If the editor's check is stricter than the core's, the user cannot save a workflow the app would accept, and nothing lets them past.

This follows from the requester's decisions: "The editor checks required fields itself before saving ... the core keeps the final say" (D2), and no change to the core "including its own messages" (NG1).

The core stops at the first failing rule, and some of its rules are conditional. For example, Instructions are required only when the workflow runs Claude or does not track. D2 adds a copy of part of those rules in the editor. Three findings from the intent lens follow from this one boundary:

- AC7 lists examples ("for example an empty From, an unnamed stage, a step with no source"), not the set of rules. It can be met with three checks, and every rule not copied still comes back one per save, which is the complaint in Background (PUR-3).
- Nothing keeps the copy in step with the core. Every later core rule change needs a second edit (REU-2).
- Problems only the core finds say "automation" next to the editor's "workflow" in the same summary (DEC-1).

**Plan 1, revisit the decision.** The core collects every problem in "workflow" wording, and the editor shows that list. This costs a core change now: the check itself, its sentences, the error mapping, tests that assert exact sentences, and contract fixtures. Done later, it means building the editor's copy now and removing it afterwards. It leaves one validator.

**Plan 2, keep the decision and close its unstated half.**
- AC7 names the rule set: every rule the core checks that depends only on the form, listed in the spec.
- A new criterion says the editor never refuses a workflow the core would save, with each pre-check tested against the core's check on the same draft.
- AC9 shows a problem only the core can find as one item.
- NG1 names the core change as a follow-up.

This costs three criterion edits now. After merge, every change to a copied rule touches two places, held together by the tests.

**Recommended: Plan 2**, because the requester asked for a UI-only change. It holds only with the parity criterion and a named follow-up. Otherwise the copy costs more with every core rule change. The requester decides whether the follow-up is named or the core change is taken now.

If the decision were changed, AR-2 to AR-5 would remain.

### AR-2 (medium): the single "When sending replies" setting reads "Mixed" after the user's own choice

In Budget requests, the user sets "When sending replies" to "Send automatically" and saves. The Approve outcome still waits, as it must, and when the workflow is reopened the setting reads "Mixed: set per outcome". On a workflow that reads a Teams channel, the setting offers "Send automatically" and then cannot use it.

This follows from the requester's decision D3: one setting for every outcome that sends. The first alternative is to revisit D3 and keep the choice per outcome. This finding then goes away, but the review's complaint about setting sending on each outcome stays.

The editor already refuses automatic sending for an outcome ticked "approves a request". It also refuses it for the whole flow when the flow is not mail, involves Teams channels, or reads the vault or folders. New outcomes start on Ask. The mockup's hint had the exception for Approve; AC6 dropped it.

Smallest change, added to AC6:
- An outcome ticked "Approves a request" always waits and does not count towards Mixed, and the setting says so.
- When the flow rules out sending automatically, the setting is shown off with the reason.
- An outcome added later takes the setting's value.

### AR-3 (medium): Build's "couldn't fill this in" marks are hidden in steps the rail does not mark

The user describes a flow and presses Build steps. The editor shows step 1, which looks complete. The fields Build could not fill sit in Outcomes or Track, and nothing in the rail points to them. The user finds out when Save refuses, or never, for an optional field such as Mention.

This follows from "a step rail on the left and the selected step's form on the right" (D1, requester) together with NG5.

A correction to the lens: a save does not let unfilled fields through. Only Build's own check tolerates them, so required fields are still caught at save. Optional ones are not.

Smallest change, a new criterion: "After Build steps, a step with a field Build couldn't fill carries the unresolved mark in the rail until the field is filled."

### AR-4 (medium): "Save and run" says nothing when the save works and the run does not start

The user presses Save and run, is asked which Claude to use, and cancels. The workflow is saved and the editor closes, but nothing runs and nothing says so.

This follows from the requester's decision D4. The first alternative is to keep Run now on the list only, at the cost of one more step to try a new workflow.

The run is skipped when Claude is not chosen or not ready. The core also refuses to run a workflow that only tracks, and a channel workflow can be saved off.

Smallest change, added to AC11: "If the save succeeds but the run does not start, the editor closes and says 'Saved. Not run: <reason>'."

### AR-5 (medium): AC16 compares against a record the current editor does not keep

Nothing changes for the user if this line is reworded. Left as it is, a tester sees a reply-and-post workflow saved as the post alone. Either the story fails, or someone removes the safeguard that saves a channel workflow off when Microsoft refused its channels. That workflow would then run on every channel once access returns.

This follows from AC16's wording, "the same as before the redesign". The current editor already rewrites both of these records on purpose.

Smallest change: say "the same as the current editor saves it".

## For the plan

- The selected step, an open "More options", the rail's scroll position and focus must survive the editor's full redraw. Today only the scroll position and focus are restored.
- Error targeting must tell "hidden because another step is selected" from "hidden because it does not apply", and select the step before jumping to its field.
- "Save and run" is two calls. Run against the record the save returned, decide "only tracks" from that saved record, and test a run refused after a successful save.
- Give the wide panel its own size or shell, so the shared dialog every other screen uses does not change.
- Keep the pre-check rules in one place by extending the editor's existing field checks, rather than adding a third set of rules.
- Add a browser check that opens all 14 template entries in the rail. Today's checks cover six.

## Also noted

- AC5: "Same as default (<model name>)" has no model name for Claude Code or when no route is chosen yet. Say "or the profile's name when its model is not known".
- AC1 never places the workflow's name, so an empty name has no step to mark. The mockup puts it in the panel header; say so in AC1.
- The Do step's "Sending" uses different words ("Hold for my approval"). Workflows with outcomes never show that control, so there is no clash on one screen, only different wording across workflows.
- AC14 can only be met with a hint colour for the editor alone, because NG2 keeps the shared colour. Other screens stay at 2.75:1. Either allow the shared light colour to change, or name a follow-up.
- AC15's "text boxes included" goes further than D5. Text boxes elsewhere in the app use the sans typeface (see the open questions).
- The Context line "all 14 templates and by custom workflows" counts Custom twice, because Custom is one of the 14.
- The analysis's Original Context still says sans type, "Run now" and "ten templates". The story's decisions replace all three.

## Decisions

**Reconsider**
- NG1, no change to the core's checks or messages (requester). This bears on the purpose, because the serial check and the "automation" wording stay under the new summary. It also gets dearer with every core rule change. The requester has to answer whether the core change is a named follow-up (AR-1).
- D2, the editor pre-checks and the core keeps the final say (requester). This bears on the purpose: the rule set and parity are unstated, and the copy must follow every core change. The requester answers it together with NG1.

**Acceptable, with a risk**
- D3, one flow-level sending setting: needs the AC6 edit (AR-2).
- D4, "Save and run": needs the saved-but-not-run case (AR-4).
- NG2, no change to other screens' look: leaves an editor-only hint colour.
- NG5, Build unchanged: needs the rail mark (AR-3).
- Code already redraws the whole editor on every structural change: new editor state has to survive it (plan note).
- Steps not shown stay in the form, hidden, so their values are kept: error targeting has to account for it (plan note).

**Sound**
- D1, the wide panel with a rail.
- D5, the CodeMie look (apart from AC15's wording).
- D6, 14 templates.
- NG3, no new step types, outcomes or templates.
- NG4, Run now on the list unchanged.

## Open questions

- For the requester: is the core's list-every-problem check, with "workflow" wording, a named follow-up to this story, or out of scope for good?
- Should the editor's text boxes, including the Instructions box, be monospace when text boxes everywhere else in the app are sans?

## Not verified

- The design and runtime lenses were not in this profile. The redraw, the shared dialog and the two-call Save and run are left to the plan.
- Whether all 14 templates open correctly in the rail.
- The 4.5:1 contrast for every hint colour in both themes.
- Whether the step-circle clipping happens only in the app's webview.
- Whether other templates mix approving and plain outcomes.
- Whether the core runs a workflow that was just saved off.
