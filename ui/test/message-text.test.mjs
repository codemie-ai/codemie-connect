import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createMessageTexts, bubbleText, textKey } from '../workspace/message-text.js';
import { inboxSections } from '../workspace/view-inbox.js';
import { buildSnapshot } from './fixtures/workspace-fixture.mjs';

const mail = (id, data = {}) => ({
  id, kind: 'message', source: 'mail:inbox', connectionId: 'x', workspaceId: null, revision: `ck-${id}`,
  data: { channel: 'mail', conversationId: 'conv-1', title: 'Approval', text: 'Please approve the Q3 budget by Friday. Approve', from: 'Ann Lee', providerId: `p-${id}`, lane: 'reply', lifecycle: 'open', at: 100, ...data },
});

const settle = () => new Promise(resolve => setTimeout(resolve, 0));

test('the full text of an Outlook message is asked for once, and a changed message again', async () => {
  const texts = {};
  const asked = [];
  let renders = 0;
  const loader = createMessageTexts({
    texts,
    query: (op, data) => { asked.push([op, data.sourceId]); return Promise.resolve({ text: `FULL ${data.sourceId}` }); },
    render: () => { renders += 1; },
  });
  const m1 = mail('m1');
  const chat = { ...mail('c1'), data: { ...mail('c1').data, channel: 'chat' } };
  const gone = mail('m2', { unavailable: true });
  const noId = mail('m3', { providerId: undefined });
  loader.want([m1, chat, gone, noId]);
  assert.deepEqual(texts[textKey(m1)], { state: 'loading' });
  loader.want([m1]);
  await settle();
  assert.deepEqual(asked, [['message_text', 'm1']], 'Teams, unavailable and unsynced messages are not read');
  assert.deepEqual(texts[textKey(m1)], { state: 'ready', text: 'FULL m1' });
  assert.equal(renders, 1);
  loader.want([m1]);
  await settle();
  assert.equal(asked.length, 1, 'kept for the session');
  loader.want([{ ...m1, revision: 'ck-2' }]);
  await settle();
  assert.equal(asked.length, 2, 'a changed message is read again');
});

test('a failed read keeps the preview with a note, and reads go a few at a time', async () => {
  const texts = {};
  const pending = [];
  const loader = createMessageTexts({
    texts, atOnce: 2,
    query: (_op, data) => new Promise((resolve, reject) => pending.push({ id: data.sourceId, resolve, reject })),
    render: () => {},
  });
  loader.want(['a', 'b', 'c'].map(id => mail(id)));
  assert.deepEqual(pending.map(p => p.id), ['a', 'b']);
  pending[0].reject(new Error('offline'));
  pending[1].resolve({ text: null });
  await settle();
  assert.deepEqual(pending.map(p => p.id), ['a', 'b', 'c']);
  assert.deepEqual(bubbleText(mail('a'), texts), { text: 'Please approve the Q3 budget by Friday. Approve', note: 'failed' });
  assert.deepEqual(bubbleText(mail('b'), texts), { text: 'Please approve the Q3 budget by Friday. Approve', note: '' }, 'nothing more to read');
  assert.deepEqual(bubbleText(mail('c'), texts), { text: 'Please approve the Q3 budget by Friday. Approve', note: 'loading' });
  assert.deepEqual(bubbleText(mail('z'), texts).note, 'loading', 'not asked yet reads as loading');
});

test('the reader shows the full text when it arrived, the preview with a note until then', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const m = mail('m-full', { at: Math.floor(Date.now() / 1000), url: 'https://outlook.office.com/mail/m-full' });
  s.records = s.records.concat([m]);
  const state = { lane: 'reply', channel: 'all', search: '', inboxLimit: 200, selectedMessage: m.id, ai: {}, messageTexts: {} };
  const reader = () => inboxSections(s, { state, auth: {}, banners: '' })['inbox-reader'];
  assert.match(reader(), /Please approve the Q3 budget by Friday\. Approve/);
  assert.match(reader(), /Loading the full message…/);
  state.messageTexts[textKey(m)] = { state: 'failed' };
  assert.match(reader(), /Showing the preview only/);
  assert.match(reader(), /Open in Outlook/, 'the original stays one click away');
  state.messageTexts[textKey(m)] = { state: 'ready', text: 'Hi Taylor,\n\nPlease approve the Q3 budget by Friday. Approved items: <b>A</b>, B.\n\nThanks' };
  const html = reader();
  assert.match(html, /Approved items: &lt;b&gt;A&lt;\/b&gt;, B\.\n\nThanks/, 'escaped, line breaks kept');
  assert.doesNotMatch(html, /Loading the full message|Showing the preview only/);
});
