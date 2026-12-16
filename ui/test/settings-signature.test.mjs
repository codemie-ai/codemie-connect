// Settings › Microsoft 365 › Outlook signature: the HTML Connect adds to the replies it sends.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { settings } from '../workspace/view-settings.js';
import { buildSnapshot } from './fixtures/workspace-fixture.mjs';

const NOW = Date.UTC(2026, 10, 19, 9);
const page = s => settings(s, { state: { settingsTab: 'microsoft' }, auth: {}, now: NOW, menu: { folded: [], collapsed: false, width: 272, query: '' } });
const form = html => html.match(/<form[^>]*data-form="mail-signature"[^]*?<\/form>/)?.[0] || '';

test('the Microsoft 365 page has an Outlook signature box saved as mailSignature', () => {
  const s = buildSnapshot(NOW, { photo: false, zone: 'UTC' });
  s.settings.mailSignature = '<div>Taylor &amp; Co</div>';
  const html = form(page(s));
  assert.ok(html, 'the form is drawn');
  assert.match(html, /Outlook signature/);
  assert.match(html, /Paste your Outlook signature\. Graph doesn(’|')t add it to replies sent from Connect\./);
  // The saved HTML is shown as text in the box, escaped, never drawn.
  assert.match(html, /<textarea[^>]*name="mailSignature"[^>]*>&lt;div&gt;Taylor &amp;amp; Co&lt;\/div&gt;<\/textarea>/);
  assert.match(html, /<button[^>]*type="submit"[^>]*>[^]*?Save/);
});

test('an empty signature shows an empty box', () => {
  const s = buildSnapshot(NOW, { photo: false, zone: 'UTC' });
  delete s.settings.mailSignature;
  assert.match(form(page(s)), /<textarea[^>]*name="mailSignature"[^>]*><\/textarea>/);
});

test('the native snapshot carries mailSignature, empty by default', () => {
  const fixture = readFileSync(new URL('./fixtures/contract/changes-since.json', import.meta.url), 'utf8');
  assert.match(fixture, /"mailSignature": ""/);
});

test('saving the box sends settings_update with mailSignature as typed', () => {
  // app.js wires each data-form in submitForm; the signature goes as typed, native sanitizes it.
  const app = readFileSync(new URL('../workspace/app.js', import.meta.url), 'utf8');
  assert.ok(/case 'mail-signature': await mutate\('settings_update', \{ mailSignature: String\(f\.get\('mailSignature'\) \|\| ''\) \}\)/.test(app), 'submitForm saves the mail-signature form');
});
