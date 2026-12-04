// Notes Markdown as the Meetings page shows it: escaped first, then formatted.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { renderMarkdown } from '../workspace/markdown.js';

const EVIL = '<script>alert(1)</script>';

test('escapes HTML in every construct', () => {
  const md = [
    '---',
    `title: ${EVIL}`,
    `tags: [meeting, ${EVIL}]`,
    '---',
    `# ${EVIL}`,
    `## Heading ${EVIL}`,
    `- item ${EVIL}`,
    `- [ ] check ${EVIL}`,
    `1. first ${EVIL}`,
    '| A | B |',
    '|---|---|',
    `| ${EVIL} | **${EVIL}** |`,
    `> quoted ${EVIL}`,
    `A paragraph with \`${EVIL}\` and <img src=x onerror=alert(1)> and [x](javascript:alert(1)).`,
    '```',
    EVIL,
    '```',
  ].join('\n');
  const html = renderMarkdown(md);
  assert.doesNotMatch(html, /<script|<img/i, 'no raw tags');
  // Every construct still shows the text, escaped.
  const shown = (html.match(/&lt;script&gt;alert\(1\)&lt;\/script&gt;/g) || []).length;
  assert.ok(shown >= 11, `escaped in each place (${shown})`);
  assert.match(html, /<dl class="ws-md-front">/);
  assert.match(html, /<h2>&lt;script&gt;/);
  assert.match(html, /<td>&lt;script&gt;/);
  assert.match(html, /<blockquote[^>]*>.*quoted &lt;script&gt;/s);
  assert.match(html, /<code>&lt;script&gt;alert\(1\)&lt;\/script&gt;<\/code>/);
  assert.doesNotMatch(html, /href="javascript/i, 'no links are made');
  assert.equal(renderMarkdown(''), '');
  assert.equal(renderMarkdown(null), '');
});

test('renders front matter, tables, checkboxes and [mm:ss] buttons', () => {
  const md = [
    '---',
    'title: Weekly sync',
    'tags: [meeting, pilot]',
    'summary: "Two sentences."',
    '---',
    '# Weekly sync',
    '',
    '## TL;DR',
    '- The **export** is ready [00:12].',
    '  - nested detail',
    '- [ ] Ask Legal',
    '- [x] Book the room',
    '',
    '| Owner | Said at |',
    '|---|---|',
    '| Taylor | [01:05:09] |',
    '',
    'A first line',
    'continues here.',
    '',
    '> Hi Jeroen,',
    '> thanks for today.',
    '',
    '---',
    '3. third',
    '4. fourth',
  ].join('\n');
  const html = renderMarkdown(md);
  assert.match(html, /<dl class="ws-md-front"><dt>title<\/dt><dd>Weekly sync<\/dd><dt>tags<\/dt><dd><span class="ws-md-tag">meeting<\/span><span class="ws-md-tag">pilot<\/span><\/dd><dt>summary<\/dt><dd>Two sentences\.<\/dd><\/dl>/);
  assert.match(html, /<h2>Weekly sync<\/h2>/);
  assert.match(html, /<h3>TL;DR<\/h3>/);
  assert.match(html, /<strong>export<\/strong>/);
  assert.match(html, /<button type="button" class="ws-md-ts" data-action="meeting-goto-line" data-t="00:12"[^>]*>00:12<\/button>/);
  assert.match(html, /data-t="01:05:09"/);
  assert.match(html, /<li>The <strong>export<\/strong> is ready <button[^>]*>00:12<\/button>\.<ul><li>nested detail<\/li><\/ul><\/li>/);
  assert.match(html, /<li class="ws-md-check"><span class="ws-md-box" aria-hidden="true"><\/span><span>Ask Legal<\/span><\/li>/);
  assert.match(html, /<li class="ws-md-check ws-md-done"><span class="ws-md-box" aria-hidden="true">/);
  assert.match(html, /<div class="ws-md-table"><table><thead><tr><th>Owner<\/th><th>Said at<\/th><\/tr><\/thead><tbody><tr><td>Taylor<\/td><td><button/);
  assert.match(html, /<p>A first line continues here\.<\/p>/);
  assert.match(html, /<blockquote class="ws-md-quote"><p>Hi Jeroen, thanks for today\.<\/p><\/blockquote>/);
  assert.match(html, /<hr>/);
  assert.match(html, /<ol start="3"><li>third<\/li><li>fourth<\/li><\/ol>/);
});

// ---------------------------------------------------------------- the notes as a page

const NOTE = `---
title: Philips sync
date: 2026-11-16
tags: [meeting, philips]
summary: "Agreed the export."
---
# Philips sync

## TL;DR
- Done.`;

test('renderMarkdown with front tags draws only the tags', () => {
  const html = renderMarkdown(NOTE, { front: 'tags' });
  assert.match(html, /<p class="ws-md-tags"><span class="ws-md-tag">meeting<\/span><span class="ws-md-tag">philips<\/span><\/p>/);
  assert.doesNotMatch(html, /<dl|Agreed the export|2026-11-16/);
  assert.equal(renderMarkdown('---\ntitle: x\n---\nText', { front: 'tags' }).includes('ws-md-tags'), false, 'no tags: nothing at all');
});

test('renderMarkdown drops the first heading equal to the title', () => {
  const html = renderMarkdown(NOTE, { front: 'tags', dropTitle: '  philips SYNC ' });
  assert.doesNotMatch(html, /<h2>Philips sync<\/h2>/);
  assert.match(html, /<h3>TL;DR<\/h3>/);
  assert.match(renderMarkdown('# Philips sync\n\nText\n\n# Philips sync', { dropTitle: 'Philips sync' }), /<p>Text<\/p><h2>Philips sync<\/h2>/, 'only the first one');
});

test('renderMarkdown keeps a heading that is not the title, and text without front matter', () => {
  assert.match(renderMarkdown(NOTE, { front: 'tags', dropTitle: 'Another meeting' }), /<h2>Philips sync<\/h2>/);
  assert.match(renderMarkdown('# Short summary\n\nText', { front: 'tags', dropTitle: 'Philips sync' }), /<h2>Short summary<\/h2><p>Text<\/p>/);
  assert.match(renderMarkdown('## Only a section\n- a', { dropTitle: 'Philips sync' }), /<h3>Only a section<\/h3>/);
});

test('a backslash before punctuation is dropped, and an escaped marker stays text', () => {
  const html = renderMarkdown('### Replies \\& Catch\\-up\n\n- \\*\\*not bold\\*\\* and `a\\-b` and C:\\Users\n- \\[09:30\\]');
  assert.match(html, /<h4>Replies &amp; Catch-up<\/h4>/);
  assert.match(html, /<li>\*\*not bold\*\* and <code>a\\-b<\/code> and C:\\Users<\/li>/, 'code and other backslashes are kept');
  assert.match(html, /<li>\[09:30\]<\/li>/, 'an escaped time is no button');
});

test('times: false keeps [hh:mm] as text', () => {
  assert.match(renderMarkdown('Decided at [09:30].'), /data-action="meeting-goto-line"/);
  assert.equal(renderMarkdown('Decided at [09:30].', { times: false }), '<p>Decided at [09:30].</p>');
  assert.equal(renderMarkdown('---\ntags: [a]\n---\nAt [10:00]', { front: 'tags', times: false }), '<p class="ws-md-tags"><span class="ws-md-tag">a</span></p><p>At [10:00]</p>');
});

test('the default still draws the whole front matter', () => {
  const html = renderMarkdown(NOTE);
  assert.match(html, /<dl class="ws-md-front">[^]*?<dt>summary<\/dt><dd>Agreed the export\.<\/dd>/);
  assert.match(html, /<h2>Philips sync<\/h2>/);
});
