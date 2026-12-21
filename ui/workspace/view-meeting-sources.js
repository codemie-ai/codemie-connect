// A meeting's sources in the meeting tabs (spec 2026-12-11-meeting-recording-design.md §8–§10,
// prototypes/meeting-recording states 8 and 12–13): the transcript source switch, the speakers
// bar with "Who's this?", Best of both's recording stretches, the notes source chip and Remake
// from, the "Teams transcript is here" banner, task source chips and evidence, recording parts in
// Files, and the list's source marks, live row and header chip. Pure; everything here shows only
// while the recording feature is on (`featureOn(state, 'recording')`), so without it a meeting
// renders exactly as before, except that its saved recorded transcripts stay readable.
import { escapeHtml as e } from './store.js';
import { icon, teamsGlyph } from './icons.js';
import { avatar, button, checkbox, emptyState, segmented } from './ui.js';
import { formatTime } from './format.js';
import { peopleOf } from './meetings-model.js';
import { clockOf, liveMode } from './recorder-model.js';
import { THIS_COMPUTER } from './platform.js';
import { linesBox, rowEstimate } from './transcript-window.js';

const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;
const SOURCES = { teams: 'Teams transcript', recording: 'Your recording', combined: 'Best of both' };
const HOW = { me: 'you', picked: 'picked by you', teamsTranscript: 'from Teams transcript', teamsWindow: 'from the Teams window', oneToOne: '1:1' };
// `remote` is Teams' audio or, for Record now's part, the call's: "Call audio", as Settings calls it.
const TRACK = { mic: 'Your microphone wasn’t captured', remote: 'Call audio wasn’t captured', both: 'Nothing was captured' };

/** What the meeting has recorded, or null when nothing was recorded. With the feature off only
 *  the saved transcripts stay (`off`: no live lines, no controls), and only when a part is ready. */
export function recOf(p, mc) {
  const on = !!p.s?.features?.includes('recording');
  const parts = Array.isArray(mc.r.recordings) ? mc.r.recordings : [];
  const t = mc.data.transcript || {};
  const ready = parts.some(x => x.state === 'ready');
  if (!on && !ready) return null;
  const recLines = (Array.isArray(t.recording) ? t.recording : []).flatMap(x => (x.segments || []).map(seg => ({ ...seg, stamp: x.stamp })));
  const teams = (Array.isArray(mc.r.transcriptIds) && mc.r.transcriptIds.length > 0) || !!mc.r.imported;
  const sources = [teams && 'teams', ready && 'recording'].filter(Boolean);
  const recorder = on && p.s.recorder?.meetingId === mc.m.id ? p.s.recorder : null;
  // The live lines read for the part being recorded now (a read of an earlier part's isn't shown).
  const liveLines = recorder && t.live?.stamp === recorder.stamp && Array.isArray(t.live.lines) ? t.live.lines : [];
  return { parts, ready, recLines, speakers: t.recording || [], combined: Array.isArray(t.combined) ? t.combined : null, sources, teams, recorder, liveLines, off: !on };
}

const sourceGlyph = id => (id === 'combined' ? icon('merge') : id === 'teams' ? teamsGlyph : icon('mic'));

// ---------------------------------------------------------------- parts: problems, failures, progress

/** " (part 2)", " (parts 2 and 3)", " (parts 2, 3 and 4)": which of several parts; '' for one. */
function partsLabel(numbers, many) {
  if (!many) return '';
  if (numbers.length === 1) return ` (part ${numbers[0]})`;
  return ` (parts ${numbers.slice(0, -1).join(', ')} and ${numbers.at(-1)})`;
}

/** What the meeting's parts need saying. A track not captured is one note per track and reason
 *  across the parts, closable (`closed`: the `stamp:track` keys closed before); a failed pass is
 *  one note per part with its error and Retry; a pass running says how far it is. */
export function partNotes(rec, mc, closed = []) {
  const many = rec.parts.length > 1;
  const shut = new Set(closed);
  const groups = new Map();
  rec.parts.forEach((x, i) => {
    for (const pr of x.problems || []) {
      const key = `${x.stamp}:${pr.track}`;
      if (shut.has(key)) continue;
      const id = `${pr.track}\n${pr.reason}`;
      const g = groups.get(id) || { pr, numbers: [], keys: [] };
      g.numbers.push(i + 1);
      g.keys.push(key);
      groups.set(id, g);
    }
  });
  const problems = [...groups.values()].map(({ pr, numbers, keys }) => `<div class="rec-part-note" role="status">${icon('alert')}<span><strong>${e(TRACK[pr.track] || TRACK.both)}${e(partsLabel(numbers, many))}</strong> · ${e(pr.reason)}</span><button type="button" class="ws-btn ws-btn-ghost ws-btn-icon ws-btn-sm rec-note-close" data-action="meeting-rec-note-close" data-keys="${e(keys.join(' '))}" aria-label="Close this note" title="Close">${icon('close')}</button></div>`).join('');
  const passes = rec.parts.map((x, i) => {
    const n = partsLabel([i + 1], many);
    if (x.state === 'failed') {
      return `<div class="rec-part-note" role="alert">${icon('alert')}<span><strong>The recording wasn’t transcribed${e(n)}</strong> · ${e(x.error?.message || 'Connect couldn’t transcribe this part.')}</span>${button('Retry', { action: 'meeting-rec-retry', size: 'sm', attrs: { 'data-id': mc.m.id, 'data-stamp': x.stamp } })}</div>`;
    }
    if (x.state === 'transcribing') {
      const pct = rec.recorder?.state === 'transcribing' && rec.recorder.stamp === x.stamp ? Math.round(Number(rec.recorder.progress || 0) * 100) : null;
      return `<div class="rec-part-note rec-part-busy" role="status">${icon('wave')}<span><strong>Transcribing your recording${pct === null ? '' : ` · ${pct}%`}</strong>${e(n)} · on this computer</span></div>`;
    }
    return '';
  }).join('');
  return `${problems}${passes}`;
}

/** The Notes tab of a recorded meeting with no transcript yet (no part ready, nothing from
 *  Teams): the part being recorded, then each part's progress or failure with Retry. */
export function recWaiting(p, mc) {
  const rec = mc.rec;
  const now = recordingNow(rec)
    ? `<div class="rec-part-note rec-part-live" role="status"><span class="rec-dot rec-dot-live" aria-hidden="true"></span><span><strong>Recording now</strong> · ${liveMode(rec.recorder, p.s.settings?.meetings?.recording) === 'after' ? 'the transcript is made' : 'the live transcript is in the Transcript tab; the full one is made'} on ${e(THIS_COMPUTER)} when the call ends</span></div>`
    : '';
  const failed = !rec.parts.some(x => x.state === 'recording' || x.state === 'transcribing');
  const next = failed ? '' : '<p class="ws-muted ws-hint rec-pad">Notes can be made once your recording is transcribed.</p>';
  return `<div class="rec-wait">${now}${partNotes(rec, mc, p.v?.recNotesClosed)}${next}</div>`;
}

// ---------------------------------------------------------------- Transcript

/** The speakers bar of a recording view: each voice with how it was named; an unnamed one is
 *  "Who's this?", a picker of the meeting's people that names every line of that voice. */
function speakersBar(p, mc, rec, lines) {
  const voices = new Map();
  for (const l of lines) {
    const key = l.voice == null ? `me:${l.name}` : `${l.stamp}:${l.voice}`;
    const v = voices.get(key) || { key, l, chars: 0 };
    v.chars += String(l.text || '').length;
    voices.set(key, v);
  }
  const total = [...voices.values()].reduce((n, v) => n + v.chars, 0) || 1;
  const people = peopleOf(p.s, mc.d).filter(x => x.name);
  const chip = ({ key, l, chars }) => {
    const share = Math.round((chars / total) * 100);
    if (l.nameFrom === 'unknown' && l.voice != null && !rec.off) {
      const spoke = lines.filter(x => x.stamp === l.stamp && x.voice === l.voice);
      const items = people.map(x => `<button type="button" class="ws-menu-item rec-who-item" data-action="meeting-voice-name" data-id="${e(mc.m.id)}" data-stamp="${e(l.stamp)}" data-voice="${e(l.voice)}" data-name="${e(x.name)}">${avatar({ name: x.name, size: 22 })}<span class="rec-who-copy"><strong>${e(x.name)}</strong><small>Invited</small></span></button>`).join('');
      return `<details class="ws-menu rec-who" data-menu="who-${e(mc.m.id)}-${e(key)}"><summary class="ws-mtg-spk rec-spk rec-spk-unknown" title="${e(`${l.name} · not named yet · ${share}% of the talking`)}"><span class="ws-mtg-unknown" aria-hidden="true">${icon('user')}</span><span>${e(l.name)}</span><small class="rec-how rec-how-ask">Who’s this?</small></summary>
        <div class="ws-menu-panel rec-who-panel"><div class="ws-menu-label">Who’s ${e(l.name)}?</div><p class="rec-who-hint">Spoke ${plural(spoke.length, 'time')}. Every line of this voice gets the name.</p>${items || '<p class="rec-who-hint">Nobody was invited.</p>'}</div></details>`;
    }
    const on = p.v.speaker === key;
    return `<button type="button" class="ws-mtg-spk rec-spk${on ? ' ws-mtg-on' : ''}" data-action="meeting-speaker-filter" data-key="${e(key)}" aria-pressed="${on}" title="${e(`${l.name} · ${HOW[l.nameFrom] || ''} · ${share}% of the talking`)}">${avatar({ name: l.name, size: 18 })}<span>${e(l.nameFrom === 'me' ? 'You' : String(l.name).split(/\s+/)[0])}</span>${HOW[l.nameFrom] ? `<small class="rec-how">${e(HOW[l.nameFrom])}</small>` : ''}<i style="--w:${share}%"></i></button>`;
  };
  const sorted = [...voices.values()].sort((a, b) => (a.l.voice == null ? -1 : b.l.voice == null ? 1 : b.chars - a.chars));
  return `<div class="ws-mtg-speakers rec-speakers" role="group" aria-label="Speakers and how each was named"><button type="button" class="ws-mtg-spk${!p.v.speaker ? ' ws-mtg-on' : ''}" data-action="meeting-speaker-filter" data-key="" aria-pressed="${!p.v.speaker}">Everyone</button>${sorted.map(chip).join('')}</div>`;
}

/** The view the transcript shows: `best`, `teams` or `recording`. */
export function trView(p, rec) {
  if (rec.sources.length < 2) return rec.sources.includes('teams') ? 'teams' : 'recording';
  return ['best', 'teams', 'recording'].includes(p.v.trSource) ? p.v.trSource : 'best';
}

/** The source switch: Best of both · Teams · Recording with both, the recording's chip alone. */
export function sourceSwitch(p, mc, rec, view) {
  if (rec.sources.length > 1) {
    const hint = { best: 'Teams’ transcript, and your recording where Teams has nothing', teams: 'As Teams wrote it', recording: 'Transcribed on this computer · the whole call' }[view];
    return `<div class="rec-src-switch">${segmented([['best', 'Best of both'], ['teams', 'Teams'], ['recording', 'Recording']], view, 'meeting-tr-source', 'src', 'Transcript source')}<span class="ws-muted ws-hint">${e(hint)}</span></div>`;
  }
  if (rec.sources[0] === 'recording') {
    const why = mc.r.adhoc?.anyCall ? 'Recorded on this computer: this call’s only transcript' : mc.r.adhoc ? 'An ad-hoc call: Teams keeps no transcript of these' : 'Teams has no transcript of this meeting, so the recording is the only one';
    return `<div class="rec-src-switch"><span class="rec-src-only">${icon('mic')}Your recording</span><span class="ws-muted ws-hint">${e(why)}</span></div>`;
  }
  return '';
}

/** The recording's lines (`recording`) or Best of both's (`best`), with the speakers bar; Best of
 *  both marks where the recording fills in. */
export function recTranscript(p, mc, rec, view) {
  const q = String(p.v.tq || '').trim().toLowerCase();
  const recLines = rec.recLines;
  // Best of both's recording lines keep their voice, so a voice's chip finds them too.
  const heard = new Map(recLines.map(x => [`${x.start}|${x.text}`, x]));
  const lines = (view === 'best' && rec.combined
    ? rec.combined.map(x => {
      const r = x.from === 'recording' ? heard.get(`${x.at}|${x.text}`) : null;
      return { start: x.at, name: x.name, text: x.text, from: x.from, voice: r ? r.voice : null, stamp: r?.stamp, nameFrom: r ? r.nameFrom : x.from === 'teams' ? 'teamsTranscript' : null };
    })
    : recLines.map(x => ({ ...x, from: 'recording' }))).map((l, i) => ({ ...l, i }));
  const keyOf = l => (l.voice == null ? `me:${l.name}` : `${l.stamp}:${l.voice}`);
  const shown = lines.filter(l => (!p.v.speaker || keyOf(l) === p.v.speaker || (view === 'best' && l.name === p.v.speaker)) && (!q || String(l.text || '').toLowerCase().includes(q)));
  const firstTeams = rec.combined?.find(x => x.from === 'teams')?.at ?? Infinity;
  const rows = [];
  let inRec = false;
  let prev = null;
  for (const l of shown) {
    if (view === 'best' && l.from === 'recording' && !inRec) {
      const why = rec.combined && l.start < firstTeams ? 'before Teams transcription started' : 'where Teams has nothing';
      rows.push({ html: `<div class="rec-divider" role="separator">${icon('mic')}<span>From your recording · ${why}</span></div>`, est: 30 });
      inRec = true; prev = null;
    } else if (view === 'best' && l.from === 'teams' && inRec) {
      rows.push({ html: `<div class="rec-divider rec-divider-teams" role="separator">${teamsGlyph}<span>Teams transcript</span></div>`, est: 30 });
      inRec = false; prev = null;
    }
    const same = prev && prev.name === l.name;
    prev = l;
    rows.push({
      html: `<div class="ws-mtg-line${same ? ' ws-mtg-cont' : ''}${view === 'best' && l.from === 'recording' ? ' rec-line-rec' : ''}${p.v.focusLine === l.i ? ' ws-mtg-focus' : ''}" id="meeting-line-${l.i}" data-line="${l.i}">
      <span class="ws-mtg-line-time">${e(formatTime(Number(l.start) || 0, p.zone))}</span>
      <span class="ws-mtg-line-face">${same ? '' : avatar({ name: l.name, size: 28 })}</span>
      <div class="ws-mtg-line-body">${same ? '' : `<strong>${e(l.name)}</strong>`}<p>${e(l.text)}</p></div>
    </div>`,
      est: rowEstimate(l.text, same),
    });
  }
  const fromRec = lines.filter(l => l.from === 'recording').length;
  const info = `${plural(lines.length, 'line')}${view === 'best' ? ` · ${plural(fromRec, 'line')} from your recording` : ''}${q ? ` · ${plural(shown.length, 'match', 'matches')}` : ''}`;
  return `<div class="ws-mtg-tr-toolbar">
      <label class="ws-search">${icon('search')}<input id="meeting-transcript-search" type="search" placeholder="Find in transcript" value="${e(p.v.tq || '')}" aria-label="Find in transcript" autocomplete="off"></label>
      ${speakersBar(p, mc, rec, recLines)}
    </div>
    <p class="ws-mtg-tr-info ws-muted">${info}</p>
    ${linesBox(rows, `${mc.m.id}|${view}|${p.v.speaker || ''}|${q}`, emptyState({ iconName: 'search', title: 'No lines match', text: 'Try another word or speaker.' }), { id: mc.m.id, whole: p.v.trWhole === mc.m.id })}`;
}

// ---------------------------------------------------------------- live, while recording

/** The live status line of the Transcript tab. */
function liveStatus(p, rec) {
  const mode = liveMode(rec.recorder, p.s.settings?.meetings?.recording);
  if (mode === 'paused') {
    const busy = rec.recorder.live?.why === 'busy';
    return `<div class="rec-live-status rec-live-paused">${icon('pause')}<span><strong>${busy ? `Paused while ${e(THIS_COMPUTER)} is busy` : 'Paused while you share'}</strong> · catches up after</span></div>`;
  }
  if (mode === 'after') return `<div class="rec-live-status">${icon('wave')}<span><strong>Transcript after the call</strong> · recording your mic and ${rec.recorder.by === 'any' ? 'the call’s audio' : 'Teams’ audio'}</span></div>`;
  return `<div class="rec-live-status rec-live-on"><span class="rec-dot rec-dot-green" aria-hidden="true"></span><span><strong>Live</strong> · on ${e(THIS_COMPUTER)}</span></div>`;
}

/** Live lines shown while recording: the newest ones. Each new line redraws the box, and a call of
 *  a few hours has thousands. */
export const LIVE_SHOWN = 200;
/** At most this many while the person reads up the box: their lines stay until they are this far back. */
export const LIVE_KEEP = 600;

/** The live lines as rows of the transcript, oldest first (the newest `LIVE_SHOWN`, under how many
 *  earlier ones there are), or "Listening…" before the first; `since` is the part's start (Unix s).
 *  `from`: while the person reads up the box, the line `n` it goes on drawing from, so lines
 *  don't leave the top under them (the newest `LIVE_KEEP` at most). */
export function liveRows(lines, since, zone, from = null) {
  if (!lines.length) return '<p class="ws-muted ws-hint rec-pad">Listening…</p>';
  let earlier = Math.max(0, lines.length - LIVE_SHOWN);
  const pinned = Number.isFinite(from) ? lines.findIndex(l => l.n >= from) : -1;
  if (pinned >= 0) earlier = Math.min(earlier, Math.max(pinned, lines.length - LIVE_KEEP));
  const note = earlier ? `<p class="ws-muted ws-hint rec-pad rec-live-earlier">${plural(earlier, 'earlier line')} · all of them are in the transcript made when the call ends</p>` : '';
  let prev = null;
  return note + lines.slice(earlier).map(l => {
    const same = prev && prev.who === l.who;
    prev = l;
    return `<div class="ws-mtg-line rec-live-line${same ? ' ws-mtg-cont' : ''}" data-live-n="${e(l.n)}">
      <span class="ws-mtg-line-time">${e(formatTime((Number(since) + Number(l.at || 0)) * 1000, zone))}</span>
      <span class="ws-mtg-line-face">${same ? '' : avatar({ name: l.who, size: 28 })}</span>
      <div class="ws-mtg-line-body">${same ? '' : `<strong>${e(l.who)}</strong>`}<p>${e(l.text)}</p></div>
    </div>`;
  }).join('');
}

/** While the recorder records this meeting: its status line and the lines said so far. Empty
 *  otherwise. The transcript comes after the call when live is off or this computer is too slow. */
export function livePanel(p, mc, rec) {
  if (!recordingNow(rec)) return '';
  const mode = liveMode(rec.recorder, p.s.settings?.meetings?.recording);
  const lines = mode === 'after' ? '' : `<div class="ws-card ws-mtg-lines rec-live-lines" data-live-lines="${e(mc.m.id)}" aria-live="polite">${liveRows(rec.liveLines, rec.recorder.since, p.zone, p.liveFrom?.(mc.m.id) ?? null)}</div>`;
  return `<div class="rec-live">${liveStatus(p, rec)}${lines}</div>`;
}

// ---------------------------------------------------------------- Notes

/** "The Teams transcript is here": notes made from the recording alone, Teams' came after. */
export function teamsBanner(mc, rec) {
  if (!mc.r.teamsAfterNotes || mc.run?.kind === 'meeting_notes') return '';
  return `<div class="ws-banner rec-banner-teams" role="status">${teamsGlyph}<div><strong>The Teams transcript is here</strong><p>These notes were made from your recording, as Teams had no transcript in time. Remake them with both for Teams’ names and the parts your recording heard first.</p></div><div class="ws-actions">${button('Not now', { action: 'meeting-teams-later', variant: 'ghost', size: 'sm', attrs: { 'data-id': mc.m.id } })}${button('Remake notes with both', { action: 'meeting-remake', variant: 'magic', iconName: 'sparkles', size: 'sm', attrs: { 'data-id': mc.m.id, 'data-from': 'combined' } })}</div></div>`;
}

/** "Made from: Best of both · Teams + 6 min of your recording" and Remake from ▾. */
export function madeFrom(mc, rec, doc) {
  const from = doc?.source || (rec.teams ? 'teams' : 'recording');
  const extra = doc?.sourceNote || (mc.r.adhoc && from === 'recording' ? (mc.r.adhoc.anyCall ? 'Ad-hoc call' : 'Ad-hoc call · no Teams transcript') : '');
  const has = id => (id === 'combined' ? rec.sources.length > 1 : rec.sources.includes(id));
  const item = (id, sub) => `<button type="button" class="ws-menu-item rec-remake-item${from === id ? ' ws-mtg-menu-on' : ''}" data-action="meeting-remake" data-id="${e(mc.m.id)}" data-from="${id}"${has(id) ? '' : ' disabled'}>${sourceGlyph(id)}<span class="rec-remake-copy"><strong>${e(SOURCES[id])}</strong><small>${e(has(id) ? sub : id === 'recording' ? 'Not recorded' : 'No Teams transcript for this meeting')}</small></span>${from === id ? icon('check', 'ws-mtg-menu-tick') : ''}</button>`;
  const remake = `<details class="ws-menu ws-menu-right rec-remake" data-menu="remake-${e(mc.m.id)}"><summary class="ws-btn ws-btn-ghost ws-btn-sm" title="Make these notes again from another transcript">Remake from${icon('chevron-down')}</summary><div class="ws-menu-panel rec-remake-panel"><div class="ws-menu-label">Make the notes again from</div>
    ${item('combined', 'Teams, with your recording where Teams has nothing')}
    ${item('teams', 'Only what Teams transcribed')}
    ${item('recording', 'The whole call, transcribed on this computer')}
    <p class="rec-remake-hint ws-hint ws-muted">A new version; the current one stays in the version list.</p></div></details>`;
  return `<div class="rec-madefrom"><span class="rec-madefrom-chip" title="The transcript these notes were made from">${sourceGlyph(from)}<span>Made from: <strong>${e(SOURCES[from])}</strong>${extra ? ` · ${e(extra)}` : ''}</span></span>${remake}</div>`;
}

// ---------------------------------------------------------------- Tasks

const CHIP = {
  teams: [teamsGlyph, 'Teams', 'Found in the Teams transcript'],
  recording: [icon('mic'), 'Recording', 'Found in your recording'],
  combined: [icon('merge'), 'Both', 'Found in Best of both: the Teams transcript and your recording'],
};
/** The chip of where a task was found (a task from before recordings is a Teams task). */
export const taskSourceChip = t => {
  const [glyph, label, title] = CHIP[t.data.source] || CHIP.teams;
  return `<span class="ws-mtg-chip rec-src-chip rec-src-${e(t.data.source || 'teams')}" title="${e(title)}">${glyph}<span>${label}</span></span>`;
};
const HEARD = { teams: 'the Teams transcript', recording: 'your recording', combined: 'Best of both' };
/** Where a task was heard again: "Also heard in your recording at 0:12". */
export const taskEvidence = t => (Array.isArray(t.data.evidence) ? t.data.evidence : []).map(x => {
  const at = Math.max(0, Math.floor(Number(x.at) || 0));
  return `<p class="rec-evidence">${icon('quote')}<span>Also heard in ${e(HEARD[x.source] || 'the transcript')} at ${Math.floor(at / 60)}:${String(at % 60).padStart(2, '0')}: “${e(x.quote)}”</span></p>`;
}).join('');
/** "1 matched task already on your board — not added again." */
export function matchedLine(tasks) {
  const n = tasks.filter(t => Array.isArray(t.data.evidence) && t.data.evidence.length).length;
  return n ? `<div class="rec-matched">${icon('check-circle')}<span>${plural(n, 'matched task')} already on your board — not added again.</span></div>` : '';
}

// ---------------------------------------------------------------- Files

/** Each recorded part: its text files in `recording/<stamp>/`, and what became of its audio. A
 *  transcribed part's audio was kept or deleted as Keep audio files was then, which the part says
 *  (`audio` in the transcript read, from its `meta.json`), never the setting now; a failed part
 *  keeps its audio for Retry. */
export function recFiles(p, mc, rec) {
  const heard = Array.isArray(mc.data.transcript?.recording) ? mc.data.transcript.recording : [];
  const what = [['segments.json', 'Your recording’s transcript: who said what, and when'], ['speakers.json', 'The voices, their names and how each was found'], ['meta.json', 'Devices, tracks, speech model; audio deleted or kept']];
  const fileRow = (name, sub) => `<div class="ws-mtg-file"><span class="ws-mtg-file-icon">${icon('file-code')}</span><div class="ws-mtg-file-copy"><strong>${e(name)}</strong><small>${e(sub)}</small></div><span class="ws-mtg-file-size"></span><span class="ws-mtg-file-act"></span></div>`;
  return rec.parts.map((x, i) => {
    const busy = x.state === 'recording' || x.state === 'transcribing';
    const rows = x.state === 'ready' ? what.map(([n, sub]) => fileRow(n, sub)).join('') : fileRow(`recording/${x.stamp}/`, busy ? 'Written when the call ends: text only' : 'Nothing written');
    const kept = heard.find(r => r.stamp === x.stamp)?.audio;
    // `recording_failed`: the devices captured nothing, so there is no audio to keep.
    const audio = x.state === 'failed' && x.error?.code === 'recording_failed'
      ? `<div class="rec-audio-row rec-audio-gone">${icon('wave')}<div><strong>No audio captured</strong><small>Connect couldn’t capture this part</small></div></div>`
      : busy || x.state === 'failed'
      ? `<div class="rec-audio-row">${icon('wave')}<div><strong>Audio · 2 tracks</strong><small>${x.state === 'recording' ? 'Recording now' : x.state === 'failed' ? 'Kept for Retry' : 'Being transcribed'} · in Connect’s data folder, not here</small></div></div>`
      : kept === 'kept'
        ? `<div class="rec-audio-row">${icon('wave')}<div><strong>mic.wav · remote.wav</strong><small>In Connect’s data folder · kept (Keep audio files was on)</small></div></div>`
        : kept === 'deleted'
          ? `<div class="rec-audio-row rec-audio-gone">${icon('wave')}<div><strong>Audio deleted after transcription</strong><small>Keep audio files was off</small></div></div>`
          : `<div class="rec-audio-row">${icon('wave')}<div><strong>Audio kept or deleted when transcribed</strong><small>As Keep audio files was set then · this part’s meta.json says which</small></div></div>`;
    return `<div class="rec-files-group"><h4>${icon('mic')}Recording · part ${i + 1}</h4><code class="ws-mtg-path">recording/${e(x.stamp)}/</code></div><div class="ws-mtg-files">${rows}</div>${audio}`;
  }).join('') + (rec.parts.length ? `<p class="ws-hint ws-muted">${icon('shield')} Only text is saved with the meeting. Audio stays in Connect’s data folder on this computer — never in this folder, which may sync to OneDrive or iCloud.</p>` : '');
}

// ---------------------------------------------------------------- Delete recordings…

const WHERE = { ready: 'transcribed', failed: 'failed', transcribing: 'being transcribed', recording: 'recording now' };
// Native's refusals, said up front for a part that can't go yet.
const WAIT = { recording: 'Stop the recording first.', transcribing: 'Wait until this part is transcribed.' };

/** The parts "Delete recordings…" offers, in order: `{stamp, label, busy, why}`, as "Part 1 ·
 *  10:45–11:05 · 20 min · transcribed" in `zone`. A part being recorded or transcribed is `busy`
 *  (it can't go yet, `why`). `heard` is the meeting's transcript read, when there is one: a
 *  ready part with no lines in it is "nothing was said". */
export function deletableParts(parts, zone, heard = null) {
  const read = Array.isArray(heard?.recording) ? heard.recording : [];
  return parts.map((x, i) => {
    const silent = x.state === 'ready' && read.some(r => r.stamp === x.stamp && !(r.segments || []).length);
    const end = Number(x.end) || null;
    const secs = end ? Math.max(0, end - Number(x.start)) : null;
    const when = `${formatTime(Number(x.start) * 1000, zone)}${end ? `–${formatTime(end * 1000, zone)}` : ''}`;
    const long = secs === null ? '' : `${secs < 60 ? `${secs} s` : `${Math.round(secs / 60)} min`} · `;
    const where = silent ? 'nothing was said' : WHERE[x.state] || x.state;
    return { stamp: x.stamp, label: `Part ${i + 1} · ${when}`, hint: `${long}${where}`, busy: !!WAIT[x.state], why: WAIT[x.state] || '' };
  });
}

/** What the dialog says for the `chosen` stamps of `parts`, and its button; an ad-hoc call
 *  (`adhoc`) with every part chosen goes whole. */
export function deleteCopy(parts, chosen, adhoc) {
  const whole = adhoc && parts.length > 0 && parts.every(x => chosen.includes(x.stamp));
  return {
    text: whole
      ? 'The whole call is deleted: its folder, transcript and notes. This can’t be undone.'
      : 'The audio and transcript of the chosen parts are deleted from this computer. Notes already made stay. This can’t be undone.',
    submit: whole ? 'Delete the call' : chosen.length ? `Delete ${plural(chosen.length, 'part')}` : 'Delete parts',
    disabled: !chosen.length,
  };
}

/** The dialog's body: a box for each part (a busy one can't be ticked) and what happens; with
 *  one part no list, only what happens (or why it can't go yet). */
export function deleteBody(list, copy) {
  const text = `<p class="ws-modal-text" data-rec-delete-text>${e(copy.text)}</p>`;
  if (list.length === 1) {
    const [only] = list;
    return only.busy ? `<p class="ws-modal-text">${e(only.why)}</p>` : `<input type="hidden" name="stamp" value="${e(only.stamp)}">${text}`;
  }
  const rows = list.map(x => checkbox({ name: 'stamp', value: x.stamp, label: x.label, hint: x.hint, attrs: { disabled: x.busy } })).join('');
  return `<div class="ws-mtg-picker"><fieldset class="ws-mtg-pick-group"><legend>Choose the parts to delete</legend><div class="rec-del-list">${rows}</div></fieldset>${text}</div>`;
}

// ---------------------------------------------------------------- the list and the header

/** The row's source marks: Teams transcript, recording, or both. */
export function sourceMarks(rec) {
  if (!rec || !rec.sources.length || (rec.sources.length === 1 && rec.sources[0] === 'teams' && !rec.parts.length)) return '';
  const title = rec.sources.length > 1 ? 'Teams transcript and your recording' : rec.sources[0] === 'teams' ? 'Teams transcript' : 'Your recording';
  return `<span class="rec-src-marks" title="${title}" aria-label="${title}">${rec.sources.includes('teams') ? teamsGlyph : ''}${rec.sources.includes('recording') ? icon('mic') : ''}</span>`;
}

/** Whether the recorder records this meeting now. */
export const recordingNow = rec => rec?.recorder?.state === 'recording';

/** The header's "● Recording 12:34" chip while the meeting records (Stop is the top bar's). */
export function headChip(p, rec) {
  if (!recordingNow(rec)) return '';
  const secs = Math.max(0, Math.floor(p.now / 1000) - Number(rec.recorder.since || 0));
  return `<span class="rec-head-chip" role="status"><span class="rec-dot rec-dot-live" aria-hidden="true"></span><span>Recording <time data-rec-clock>${clockOf(secs)}</time></span></span>`;
}
