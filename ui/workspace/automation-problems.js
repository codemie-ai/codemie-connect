// The workflow editor's pre-check: every problem of a workflow before Save, as
// `{field, message, target?, source}`. `field` is the record path the core names, `target` an
// editor id finer than it. The rules are the core's (`automations/rules.rs::validate`,
// `tracked.rs::validate`) at their exact edges, on the record after the core's `normalize()`;
// `ui/test/editor-problems.test.mjs` holds them to the core's verdicts. The one rule the core
// does not have is the Chats digest's "pick at least one chat".
import { CHATS_MAX, NAME_MAX, PROMPT_MAX, capOf, readChatsOf, toAutomation, triggerOf, writeOf } from './view-automations.js';

const STAGE_NAMES = { needs_us: 'Needs us', waiting: 'Waiting', done: 'Done' };

const chars = s => [...String(s ?? '')].length;
const text = s => String(s ?? '').trim();
/** A list trimmed, without blanks and, with `fold`, without repeats ignoring case: as `normalize()`. */
function cleanList(list, fold = false) {
  const seen = new Set();
  return (list || []).map(text).filter(v => v && !seen.has(fold ? v.toLowerCase() : v) && seen.add(fold ? v.toLowerCase() : v));
}
const between = (n, min, max) => n >= min && n <= max;
const validTime = t => /^([01]\d|2[0-3]):[0-5]\d$/.test(t);
const validDomain = d => d.includes('.') && !d.startsWith('.') && !d.endsWith('.') && /^[A-Za-z0-9.-]+$/.test(d);
function validSender(entry, allowName) {
  if (entry.startsWith('@')) return validDomain(entry.slice(1));
  const at = entry.indexOf('@');
  if (at >= 0) return at > 0 && !/\s/.test(entry.slice(0, at)) && validDomain(entry.slice(at + 1));
  return validDomain(entry) || (allowName && chars(entry) <= 100);
}

/** The first sender the trigger's event refuses, as the sentence for it, or null. */
function senderProblem(event, senders) {
  for (const s of senders) {
    if (event === 'chat_from' && (s.includes('@') || validDomain(s))) return 'Teams messages carry names, so enter the name as Teams shows it, for example Ann Lee.';
    if (event === 'chat_from' && chars(s) > 100) return `"${s}" is longer than a name as Teams shows it.`;
    if (event === 'mail_from' && !validSender(s, false)) return `"${s}" is not an email address or a domain such as epam.com.`;
    if (['critical', 'channel_message', 'message_flagged'].includes(event) && !validSender(s, true)) return `"${s}" is not an email address, a domain such as epam.com or a name as Teams shows it.`;
  }
  return null;
}

function triggerProblems(t, add) {
  if (t.kind === 'schedule') {
    const days = t.days || [];
    if (!days.length) add('days', 'Choose at least one day for the schedule.');
    else if (days.some(d => !between(d, 1, 7))) add('days', 'Days run from Monday (1) to Sunday (7).');
    const time = String(t.time ?? '');
    if (!validTime(time)) add('time', 'Enter the time as HH:MM, for example 08:45.');
    if (t.everyMins != null && !between(t.everyMins, 15, 720)) add('everyMins', 'Choose an interval between 15 and 720 minutes.');
    const end = text(t.windowEnd);
    if (end && !validTime(end)) add('windowEnd', 'Enter the end time as HH:MM, for example 19:00.');
    else if (end && validTime(time) && end < time) add('windowEnd', 'End time must be at or after the start time.');
    return;
  }
  if (t.kind !== 'event') return;
  const senders = cleanList(t.senders, true);
  if (['mail_from', 'chat_from'].includes(t.event) && !senders.length) add('senders', 'Add at least one sender or domain for this trigger.');
  if (senders.length > 50) add('senders', 'Use up to 50 senders.');
  const sender = senderProblem(t.event, senders);
  if (sender) add('senders', sender);
  const channels = cleanList(t.channels, true);
  if (channels.length > 50 || channels.some(c => chars(c) > 200)) add('channels', 'Use up to 50 channels of at most 200 characters.');
  (t.channelPatterns || []).forEach((p, i) => {
    if (!cleanList(p.teams).length) add(`trigger.channelPatterns[${i}].teams`, 'Choose at least one team for the channel name rule.');
    if (!between(chars(text(p.text)), 1, 100) || String(p.text ?? '').includes('\0')) add(`trigger.channelPatterns[${i}].text`, 'Enter the channel name text, 1 to 100 characters.');
  });
  const keywords = cleanList(t.keywords, true);
  if (keywords.length > 20 || keywords.some(k => chars(k) > 60)) add('keywords', 'Use up to 20 keywords of at most 60 characters.');
  if (t.unansweredMins != null && !between(t.unansweredMins, 5, 720)) add('unansweredMins', 'Choose an unanswered wait time between 5 and 720 minutes (12 hours).');
  if (t.beforeMins != null && !between(t.beforeMins, 1, 240)) add('beforeMins', 'Choose a meeting lead time between 1 and 240 minutes.');
  const patterns = t.patterns || [];
  if (patterns.length > 10) add('trigger.patterns', 'Use up to 10 pattern filters.');
  else patterns.forEach((f, i) => { if (!between(chars(text(f.pattern)), 1, 200)) add(`trigger.patterns[${i}].pattern`, 'Enter the pattern, 1 to 200 characters.'); });
}

function trackProblems(track, add) {
  const stages = track.stages || [];
  if (!between(stages.length, 2, 8)) add('track.stages', 'Use 2 to 8 stages for tracking.');
  else if (!stages.some(s => s.kind === 'needs_us') || !stages.some(s => s.kind === 'done')) add('track.stages', 'Tracking needs at least one stage that needs you and one that is done.');
  stages.forEach((s, i) => {
    const len = chars(text(s.label));
    const target = `auto-track-stage-${i}-label`;
    if (!len) add('track.stages', `Give this ${STAGE_NAMES[s.kind]} stage a name.`, target, `Name stage ${i + 1} (${STAGE_NAMES[s.kind]})`);
    else if (len > 40) add('track.stages', 'Stage names are up to 40 characters.', target);
  });
  const phrases = (track.closingPhrases || []).map(text);
  if (phrases.length > 10 || phrases.some(p => !between(chars(p), 1, 100))) add('track.closingPhrases', 'Use up to 10 closing phrases of 1 to 100 characters.');
  if ((track.ourSide || []).length > 20) add('track.ourSide', 'Use up to 20 people for our side.');
  if (track.limitMins != null && !between(track.limitMins, 15, 2400)) add('track.limitMins', 'Use a limit of 15 to 2400 working minutes.');
}

function meaningProblems(m, add) {
  const description = text(m.description);
  if (!description || chars(description) > 500 || description.includes('\0')) add('meaning.description', 'Describe the meaning to match (up to 500 characters).');
  const examples = (m.examples || []).map(text);
  if (examples.length > 5 || examples.some(x => !x || chars(x) > 500 || x.includes('\0'))) add('meaning.examples', 'Give up to 5 examples, each up to 500 characters.');
}

const ID_SHAPE = /^[A-Za-z0-9_.:-]{1,100}$/;
function briefingProblems(b, add) {
  const sections = b.sections || [];
  if (!between(sections.length, 1, 10)) add('briefing.sections', 'Add 1 to 10 sections to the briefing.');
  sections.forEach((s, i) => {
    if (!between(chars(text(s.title)), 1, 60) || String(s.title ?? '').includes('\0')) add(`briefing.sections[${i}].title`, 'Section titles are 1 to 60 characters.');
    if (s.source && 'flow' in s.source && !ID_SHAPE.test(String(s.source.flow ?? ''))) add(`briefing.sections[${i}].source`, 'Choose a flow for the section.');
  });
}

/** Whether a run of this record does anything with Claude (`runs_claude`), the prompt aside. */
function runsClaude(a) {
  const d = a.deliver || {};
  return (a.outcomes || []).length > 0 || !!(d.report || d.today || d.notify || d.draftReply || text(d.writeReplyMode) || text(d.postTarget) || d.createTasks || d.stageVaultNote);
}

/**
 * Every problem of `record` (what `toAutomation` makes) the core would refuse it for, after the
 * `conversion` problems; with `templateId` `chats-digest`, also a digest without a chat.
 */
export function editorProblems(record, { conversion = [], templateId } = {}) {
  const a = record || {};
  const problems = [...conversion];
  const add = (field, message, target, rail) => problems.push({ field, ...(target ? { target } : {}), message, ...(rail ? { rail } : {}), source: 'editor' });
  const name = text(a.name);
  if (!name || name.includes('\0')) add('name', 'Give the workflow a name.');
  else if (chars(name) > NAME_MAX) add('name', `Keep the workflow's name to ${NAME_MAX} characters.`);
  const prompt = text(a.prompt);
  const briefingNeedsClaude = (a.briefing?.sections || []).some(s => s.source?.read === 'chats');
  if (!prompt && (runsClaude(a) || !a.track) && !(a.briefing && !briefingNeedsClaude)) add('prompt', 'Write the instructions for the workflow.');
  if (chars(prompt) > PROMPT_MAX || prompt.includes('\0')) add('prompt', `Keep the instructions to ${PROMPT_MAX.toLocaleString('en-US')} characters.`);
  if (a.trigger) triggerProblems(a.trigger, add);
  if (a.track) trackProblems(a.track, add);
  if (a.meaning) meaningProblems(a.meaning, add);
  if (a.briefing) briefingProblems(a.briefing, add);
  if ((a.outcomes || []).length && !(a.trigger?.kind === 'event' && a.trigger.event === 'mail_from')) add('outcomes', 'Outcomes need an email trigger, because their reply answers the mail.');
  (a.outcomes || []).forEach((o, i) => {
    if (!text(o.name)) add(`outcomes[${i}].name`, 'Give the outcome a name.');
    if (!text(o.when)) add(`outcomes[${i}].when`, 'Say when the outcome applies.');
    if (!text(o.replyInstruction)) add(`outcomes[${i}].reply`, 'Say what the outcome’s reply should say.');
    if (o.addTask && !a.track) add(`outcomes[${i}].addTask`, 'Adding a task needs the Track step, because the tracked item completes it.', `auto-outcome-${i}-task`);
  });
  if ((a.checks || []).length > 3) add('checks', 'Choose at most 3 checks.');
  (a.libraryChecks || []).forEach((c, i) => {
    if (c && 'set' in c && !text(c.set)) add(`libraryChecks[${i}].set`, 'Choose a check set.');
  });
  const r = a.read || {};
  const chats = cleanList(r.chats);
  const channels = cleanList(r.channels);
  const folders = cleanList(r.knowledgeFolders);
  if ((r.mailFromSenderDays || 0) > 30) add('read', "Read the sender's mail from the last 1 to 30 days.");
  if ((r.tasksCompletedDays || 0) > 90) add('read', 'Read completed tasks from the last 1 to 90 days.');
  if (cleanList(r.extraRefDirs).length + folders.length > 20) add(folders.length ? 'read.knowledgeFolders' : 'read', 'Attach at most 20 Knowledge and reference folders.');
  if (chats.length + channels.length > CHATS_MAX) add(channels.length ? 'read.channels' : 'read', `Choose at most ${CHATS_MAX} Teams chats and channels to read.`);
  // The chats digest has nothing to summarize without a chat; the core lets it save.
  if (templateId === 'chats-digest' && !chats.length) add('read', 'Choose at least one Teams chat to summarize.');
  if (a.capUsd != null && !between(a.capUsd, 0.01, 100)) add('capUsd', 'The cost cap must be between 0.01 and 100 US dollars.');
  return problems;
}

/** The problems `toAutomation` throws on (a number that is not one, a reply and a post both set), each collected. */
export function conversionProblems(draft) {
  const problems = [];
  for (const convert of [writeOf, capOf, triggerOf, readChatsOf]) {
    try {
      convert(draft);
    } catch (err) {
      if (err?.code !== 'validation') throw err;
      problems.push({ field: err.field, message: err.message, source: 'editor' });
    }
  }
  return problems;
}

/**
 * The editor draft's problems: the conversion ones alone while there is no record, else the
 * record's. A draft that fails in an unexpected way is one problem with no field (the footer
 * lists it), so the editor's redraw and typing never stop halfway.
 */
export function draftProblems(draft) {
  try {
    const conversion = conversionProblems(draft);
    if (conversion.length) return conversion;
    return editorProblems(toAutomation(draft), { conversion: [], templateId: draft.templateId });
  } catch (err) {
    return [{ field: null, message: err?.message || String(err), source: 'editor' }];
  }
}
