// Testing a workflow on its setup screen before it is saved (story 2026-12-23-workflow-clarity,
// AC24 and AC25): what would have started it lately, one run on a chosen item, and the result.
// Native runs it for real up to its deliveries, so nothing is sent or saved. Pure: no DOM, no store.
import { escapeHtml as e } from './store.js';
import { icon } from './icons.js';
import { button, spinner } from './ui.js';
import { claudeWords } from './workflow-sentence.js';

const count = (n, word) => `${n} ${word}${n === 1 ? '' : 's'}`;
/** What an event workflow starts on, in the plural. */
const NOUNS = { meeting_soon: 'meeting', meeting_ended: 'meeting', meeting_transcript_ready: 'transcript', task_overdue: 'task' };
const nounOf = record => NOUNS[record.trigger?.event] || 'message';

/** What the editor keeps of testing: the items (`data`), the draft they were asked for (`asked`), the run under way and the last result. */
export const newTestState = () => ({ data: null, loading: false, error: '', load: 0, asked: '', running: null, result: null, failed: '', on: null, ranFor: '' });

function when(at, zone) {
  if (!at) return '';
  return new Intl.DateTimeFormat('en-GB', { timeZone: zone, day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }).format(new Date(at * 1000));
}

/** What the run would have done with its result, had it been on. */
function wouldHave(record, result) {
  const d = record.deliver || {};
  const out = [];
  if (result.reply) {
    const what = d.postTarget ? 'post' : 'reply';
    out.push({ draft: `keep the ${what} as a draft`, ask: `ask you to approve the ${what}`, auto: `send the ${what} if its last checks passed, else ask you` }[result.sends] || `keep the ${what}`);
  }
  if (d.report) out.push('publish a report');
  if (d.today) out.push('put a card on Today');
  if (d.notify) out.push('notify you');
  if (d.createTasks) out.push('add its tasks');
  if (d.stageVaultNote) out.push('put a note in the Knowledge vault');
  return out.length ? out.join(', ') : 'keep the result in the Audit Log';
}

function resultHtml(test, { record, summaryHtml, stale }) {
  const { result, on } = test;
  const { output = {}, outcome, reply, checks = [] } = result;
  const secs = Math.max(1, Math.round((result.durationMs || 0) / 1000));
  return `<article class="ws-auto-test-result" id="auto-test-result" tabindex="-1" aria-labelledby="auto-test-result-title">
    <header><h4 id="auto-test-result-title">${e(output.title || 'Result')}</h4><span class="ws-muted ws-hint">${on?.title ? `On “${e(on.title)}”, ` : ''}${secs} s</span></header>
    ${stale ? `<p class="ws-auto-unresolved">${icon('info')}<span>You changed the workflow since this test. Test it again to see the difference.</span></p>` : ''}
    ${checks.length ? `<ul class="ws-auto-test-checks">${checks.map(c => `<li><strong>${e(c.label || c.name || c.id || 'Check')}</strong> ${e(c.summary || c.status || '')}</li>`).join('')}</ul>` : ''}
    ${outcome && !outcome.outcomeName ? '<p>Claude chose no outcome.</p>' : ''}
    ${summaryHtml({ id: '', data: { output } })}
    ${reply ? `<div class="ws-auto-test-reply"><small>${record.deliver?.postTarget ? 'The post' : 'The reply'}</small><p>${e(reply).replace(/\n/g, '<br>')}</p></div>` : ''}
    <p class="ws-auto-test-would">${icon('lock')}<span>Turned on, it would ${e(wouldHave(record, result))}. This was a test: nothing was sent or saved.</span></p>
  </article>`;
}

/**
 * The test pane. `test` is the editor's state (`newTestState`), `record` what the draft saves;
 * `summaryHtml` draws a run's summary, `zone` the workspace's time zone, `stale` whether the
 * draft changed since the last test.
 */
export function testView(test, { record, summaryHtml, zone = 'UTC', stale = false }) {
  const { data, loading, error, running, result, failed } = test;
  const event = record.trigger?.kind === 'event';
  const runs = claudeWords(record).runs || !!record.briefing;
  const noun = nounOf(record);
  const run = (id, label) => button(label, { action: 'automation-test-run', size: 'sm', iconName: 'play', disabled: !!running, attrs: { ...(id ? { 'data-id': id } : {}), id: `auto-test-run-${id || 'now'}` } });
  const items = data?.items || [];
  let list = '';
  if (error) list = `<p class="ws-auto-preview-empty">${e(error)}</p>`;
  else if (event && !data) list = `<p class="ws-muted ws-hint">${loading ? `${spinner('Looking')} Looking for what would start it…` : ''}</p>`;
  else if (event && !items.length) list = `<p class="ws-auto-preview-empty">${noun === 'meeting' && record.trigger.event === 'meeting_soon' ? 'No meeting in the next 7 days would start it.' : `No ${noun} from the last ${data.days} days would have started it. Check the highlighted filter above.`}</p>`;
  else if (event) {
    list = `<ul class="ws-auto-preview-rows">${items.map(i => `<li class="ws-auto-preview-row ws-auto-test-row"${test.on?.id === i.id ? ' data-on="true"' : ''}>
      <div><strong>${e(i.title || i.text || 'No subject')}</strong><small>${[i.from, when(i.at, zone)].filter(Boolean).map(e).join(' · ')}</small></div>
      ${running && test.on?.id === i.id ? spinner('Testing') : runs ? run(i.id, 'Test') : ''}</li>`).join('')}</ul>`;
  } else if (runs) list = `<div class="ws-auto-describe-foot">${running ? '' : run('', 'Test it now')}</div>`;
  const total = data?.total ?? 0;
  const title = event && data && !error ? (total ? `${count(total, noun)} would have started it` : 'Test it before you save') : 'Test it before you save';
  const hint = !runs ? 'It only tracks conversations, so there is no result to show.'
    : `${event ? `Choose one to see what comes out.` : 'Runs it once and shows what comes out.'} Nothing is sent or saved. Each test uses some of your Claude budget.`;
  return `<header class="ws-auto-preview-title"><h3 id="auto-test-title" tabindex="-1">${title}</h3><span class="ws-spacer"></span>${loading && data ? spinner('Updating') : ''}</header>
    <p class="ws-muted ws-hint">${hint}${data?.notChecked?.includes('meaning') ? ' Matching by meaning is not checked in this list.' : ''}</p>
    <div class="ws-auto-test-live" role="status">${running ? `<p class="ws-auto-test-running">${spinner('Testing')}<span>Claude is working on it. This can take a minute.</span>${button('Stop', { action: 'automation-test-stop', size: 'sm', attrs: { id: 'auto-test-stop' } })}</p>` : ''}</div>
    ${failed ? `<p class="ws-field-error" role="alert">${e(failed)}</p>` : ''}
    ${result && !running ? resultHtml(test, { record, summaryHtml, stale }) : ''}
    ${list}`;
}
