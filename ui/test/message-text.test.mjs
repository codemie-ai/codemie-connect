import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createMessageTexts, bubbleText, textKey, frameHtml } from '../workspace/message-text.js';
import { MAIL_FRAME_SANDBOX, MAIL_FRAME_CSP, mailFrame, mailDocument, fillMailFrames, refitMailFrames } from '../workspace/mail-frame.js';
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
  assert.deepEqual(texts[textKey(m1)], { state: 'ready', text: 'FULL m1', html: '' });
  assert.equal(renders, 1);
  loader.want([m1]);
  await settle();
  assert.equal(asked.length, 1, 'kept for the session');
  loader.want([{ ...m1, revision: 'ck-2' }]);
  await settle();
  assert.equal(asked.length, 2, 'a changed message is read again');
});

test('the message being read goes ahead of the rows read ahead, and each answer names its message', async () => {
  const texts = {};
  const pending = [];
  const rendered = [];
  const loader = createMessageTexts({
    texts, atOnce: 1,
    query: (_op, data) => new Promise(resolve => pending.push({ id: data.sourceId, resolve })),
    render: key => rendered.push(key),
  });
  loader.want(['r1', 'r2', 'r3'].map(id => mail(id)));
  assert.deepEqual(pending.map(p => p.id), ['r1']);
  loader.want([mail('r3'), mail('open')], { first: true });
  pending[0].resolve({ text: 'one' });
  await settle();
  assert.deepEqual(pending.map(p => p.id), ['r1', 'r3'], 'a waiting row being read moves to the front');
  pending[1].resolve({ text: 'three' });
  await settle();
  assert.deepEqual(pending.map(p => p.id), ['r1', 'r3', 'open']);
  assert.deepEqual(rendered, [textKey(mail('r1')), textKey(mail('r3'))]);
});

test('the message frame draws text smoothed like the app, not heavier', () => {
  assert.match(mailDocument('<p>Hi</p>', {}), /-webkit-font-smoothing:antialiased/);
});

test('a message is drawn at one size, whatever size and font the sender set', () => {
  const doc = mailDocument('<div style="font-size:12pt;font-family:Aptos">Hi</div>', {});
  assert.match(doc, /body\{[^}]*font-size:13px;line-height:20px/);
  assert.match(doc, /body :not\(h1,h2,h3,h4,h5,h6,pre,code,pre \*\)\{font-size:inherit!important;line-height:inherit!important;font-family:inherit!important\}/);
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
  assert.deepEqual(bubbleText(mail('a'), texts), { text: 'Please approve the Q3 budget by Friday. Approve', note: 'failed', html: '' });
  assert.deepEqual(bubbleText(mail('b'), texts), { text: 'Please approve the Q3 budget by Friday. Approve', note: '', html: '' }, 'nothing more to read');
  assert.deepEqual(bubbleText(mail('c'), texts), { text: 'Please approve the Q3 budget by Friday. Approve', note: 'loading', html: '' });
  assert.deepEqual(bubbleText(mail('z'), texts).note, 'loading', 'not asked yet reads as loading');
});

test('the reader shows the full text when it arrived, the preview with a note until then', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const m = mail('m-full', { at: Math.floor(Date.now() / 1000), url: 'https://outlook.office.com/mail/m-full' });
  s.records = s.records.concat([m]);
  const state = { lane: 'reply', channel: 'all', search: '', inboxLimit: 200, selectedMessage: m.id, ai: {}, messageTexts: {} };
  const reader = () => inboxSections(s, { state, auth: {}, banners: '' })['inbox-reader'];
  assert.match(reader(), /Please approve the Q3 budget by Friday\. Approve/);
  assert.match(reader(), /Loading the message…/);
  state.messageTexts[textKey(m)] = { state: 'failed' };
  assert.match(reader(), /Showing the preview only/);
  assert.match(reader(), /Open in Outlook/, 'the original stays one click away');
  state.messageTexts[textKey(m)] = { state: 'ready', text: 'Hi Taylor,\n\nPlease approve the Q3 budget by Friday. Approved items: <b>A</b>, B.\n\nThanks' };
  const html = reader();
  assert.match(html, /Approved items: &lt;b&gt;A&lt;\/b&gt;, B\.\n\nThanks/, 'escaped, line breaks kept');
  assert.doesNotMatch(html, /Loading the message|Showing the preview only/);
});

test('the reader draws a message\'s HTML in a frame that runs nothing, and its text when there is none', () => {
  const s = buildSnapshot(Date.now(), { photo: false });
  const m = mail('m-html', { at: Math.floor(Date.now() / 1000), url: 'https://outlook.office.com/mail/m-html' });
  s.records = s.records.concat([m]);
  const state = { lane: 'reply', channel: 'all', search: '', inboxLimit: 200, selectedMessage: m.id, ai: {}, messageTexts: {} };
  const reader = () => inboxSections(s, { state, auth: {}, banners: '' })['inbox-reader'];
  const html = '<p>Hi <b>Taylor</b>,</p><p>Please approve the Q3 budget.</p>';
  state.messageTexts[textKey(m)] = { state: 'ready', text: 'Hi Taylor,\n\nPlease approve the Q3 budget.', html };
  const framed = reader();
  const frame = framed.match(/<iframe [^>]*>/)?.[0] || '';
  assert.match(frame, /class="ws-mail-frame"/);
  assert.match(frame, new RegExp(`sandbox="${MAIL_FRAME_SANDBOX}"`));
  assert.equal(MAIL_FRAME_SANDBOX.split(' ').sort().join(' '), 'allow-popups allow-popups-to-escape-sandbox allow-same-origin');
  assert.doesNotMatch(frame, /allow-scripts|srcdoc|src=/, 'no script, and the window writes the document');
  assert.match(frame, new RegExp(`data-mail-frame="${textKey(m).replace('|', '\\|')}"`));
  assert.doesNotMatch(framed, /<b>Taylor<\/b>/, 'the message HTML never enters the app\'s own page');
  assert.equal(frameHtml(state.messageTexts, textKey(m)), html);
  // No HTML, or a frame that could not be written: the text, escaped, as before.
  state.messageTexts[textKey(m)] = { state: 'ready', text: 'Hi <b>Taylor</b>', html: '' };
  assert.doesNotMatch(reader(), /<iframe/);
  assert.match(reader(), /Hi &lt;b&gt;Taylor&lt;\/b&gt;/);
  state.messageTexts[textKey(m)] = { state: 'ready', text: 'Hi <b>Taylor</b>', html, htmlFailed: true };
  assert.doesNotMatch(reader(), /<iframe/);
  assert.equal(frameHtml(state.messageTexts, textKey(m)), '');
  state.messageTexts[textKey(m)] = { state: 'loading' };
  assert.doesNotMatch(reader(), /<iframe/, 'the preview while loading');
});

test('the HTML comes with the text, and a frame key is escaped', async () => {
  const texts = {};
  const loader = createMessageTexts({ texts, query: () => Promise.resolve({ text: 'Hi', html: '<p>Hi</p>' }), render: () => {} });
  loader.want([mail('h1')]);
  await settle();
  assert.deepEqual(texts[textKey(mail('h1'))], { state: 'ready', text: 'Hi', html: '<p>Hi</p>' });
  assert.match(mailFrame('a"b<c|1'), /data-mail-frame="a&quot;b&lt;c\|1"/);
});

test('a message document carries its own CSP and keeps the app\'s look out of its markup', () => {
  const doc = mailDocument('<p>Hello</p>', { dark: true, font: 'Geist, Arial', color: 'rgb(1, 2, 3)', link: '#7FB6FF', rule: '#333', fontUrl: 'tauri://localhost/workspace/fonts/Geist.ttf' });
  assert.match(doc, new RegExp(`<meta http-equiv="Content-Security-Policy" content="${MAIL_FRAME_CSP}">`));
  assert.match(MAIL_FRAME_CSP, /default-src 'none'/);
  assert.doesNotMatch(MAIL_FRAME_CSP, /script-src|img-src|connect-src/);
  assert.match(doc, /<body><p>Hello<\/p><\/body><\/html>$/);
  assert.match(doc, /html class="dark"/);
  assert.match(doc, /color-scheme:dark/);
  assert.match(doc, /html\.dark body \*\{color:inherit!important/, 'the dark theme overrides the message\'s colours');
  assert.doesNotMatch(mailDocument('<p>x</p>', { dark: false }), /color:[^;}]*!important/, 'the light theme keeps them');
  // A look value can't end the style sheet or a rule.
  const hostile = mailDocument('<p>x</p>', { font: 'Arial</style><script>alert(1)</script>', color: 'red;}body{display:none' });
  assert.doesNotMatch(hostile, /<\/style><script>|display:none\}|\}body\{display/);
});

test('message frames are written, sized to their document, and fall back when they can\'t be', () => {
  const frame = (key, { throws = false, height = 120 } = {}) => {
    const written = [];
    const listeners = [];
    const doc = { open() { written.length = 0; }, write(s) { if (throws) throw new Error('blocked'); written.push(s); }, close() {}, documentElement: { scrollHeight: 150 }, body: { rect: height, getBoundingClientRect() { return { height: this.rect }; } } };
    return { dataset: { mailFrame: key }, style: {}, contentDocument: doc, written, listeners, addEventListener: (type, fn) => listeners.push(type) };
  };
  const ok = frame('m1|v1');
  const broken = frame('m2|v1', { throws: true });
  const none = frame('m3|v1');
  const root = { querySelectorAll: () => [ok, broken, none] };
  const html = { 'm1|v1': '<p>One</p>', 'm2|v1': '<p>Two</p>' };
  const failed = fillMailFrames(root, key => html[key] || '', { dark: false });
  assert.deepEqual(failed, ['m2|v1']);
  assert.equal(ok.written.length, 1);
  assert.match(ok.written[0], /<body><p>One<\/p><\/body>/);
  assert.equal(ok.style.height, '120px');
  assert.deepEqual(ok.listeners, ['load'], 'measured again once it has loaded');
  assert.equal(none.written.length, 0, 'a frame without HTML is left alone');
  // Its height is kept for the next drawing of the page, and follows its document.
  assert.match(mailFrame('m1|v1'), /style="height:120px"/);
  ok.contentDocument.body.rect = 80;
  refitMailFrames(root);
  assert.equal(ok.style.height, '80px', 'a short message is sized to itself, not to the frame\'s first 150px');
});
