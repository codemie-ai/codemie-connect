// Meeting notes Markdown → HTML for the Meetings page. Every piece of text is escaped before it
// is formatted, so a note (written by Claude from what people said) can never inject markup:
// front matter (a `<dl>`), headings, bullet, numbered and `- [ ]` lists (nested by indent), tables,
// `>` quotes, code blocks, `---` rules, **bold**, *italic*, `code`, and `[hh:mm]` / `[hh:mm:ss]`
// references, which become buttons that open the transcript at that moment. Links are not made.
// `mode: 'ask'` (an Ask answer, ask-capture design § 7) reads plain: no time buttons, no front
// matter, headings as paragraphs, table rows as text, and `[m3]` cite marks through `cite`.
import { escapeHtml as e } from './store.js';

const TIME = /\[(\d{1,2}:\d{2}(?::\d{2})?)\]/g;
/** An Ask context id in square brackets (`[m3]`): one of the prefixes `a t e m n p f`. */
const CITE = /\[([atemnpf]\d{1,4})\]/g;
const LIST = /^(\s*)([-*+]|\d{1,9}[.)])\s+(.*)$/;
const TABLE_RULE = /^\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/;

/** `**bold**`, scanned once left to right instead of with a backtracking regex: the previous
 *  lazy-quantifier-plus-lookaround pattern was quadratic on an unclosed `**` run (a long
 *  paragraph of untrusted plugin or note text could stall the window's render for hundreds of
 *  milliseconds). Same rule as before — an opening and a closing `**` each need a non-whitespace
 *  character on their inner side — but once no valid closing `**` exists anywhere further on,
 *  nothing later can have one either, so the rest of the text is copied as is instead of
 *  re-scanned. */
function bold(html) {
  const n = html.length;
  let out = '';
  let copied = 0;
  let pos = 0;
  while (pos < n - 1) {
    if (html[pos] === '*' && html[pos + 1] === '*' && /\S/.test(html[pos + 2] || '')) {
      let close = -1;
      for (let j = pos + 3; j < n - 1; j++) {
        if (html[j] === '*' && html[j + 1] === '*' && /\S/.test(html[j - 1])) { close = j; break; }
      }
      if (close === -1) break; // no valid close anywhere further on: nothing more to find
      out += html.slice(copied, pos) + `<strong>${html.slice(pos + 2, close)}</strong>`;
      copied = close + 2;
      pos = close + 2;
      continue;
    }
    pos++;
  }
  return out + html.slice(copied);
}

/** Bold, italic and time references (Ask: cite marks) in text that is already escaped. */
function format(html, opts = {}) {
  const styled = bold(html).replace(/(^|[\s(“"'])\*(?=[^\s*])([^*]+?)(?<=[^\s*])\*(?=$|[\s).,;:!?”"'])/g, '$1<em>$2</em>');
  if (opts.mode === 'ask') return opts.cite ? styled.replace(CITE, (_, id) => opts.cite(id) || '') : styled;
  return styled.replace(TIME, '<button type="button" class="ws-md-ts" data-action="meeting-goto-line" data-t="$1" title="Show in the transcript">$1</button>');
}

/** One line of inline Markdown: `code` spans are kept as they are, the rest is formatted. */
export function inline(text, opts = {}) {
  return String(text ?? '').split(/(`[^`]+`)/).map(part => (part.length > 2 && part.startsWith('`') && part.endsWith('`')
    ? `<code>${e(part.slice(1, -1))}</code>`
    : format(e(part), opts))).join('');
}

const tagSpans = v => v.replace(/^\[|\]$/g, '').split(',').map(t => t.trim()).filter(Boolean).map(t => `<span class="ws-md-tag">${e(t)}</span>`).join('');

/** Front matter as a `<dl>`, or with `front: 'tags'` only its tags as chips (the page already
 *  shows the title, the date and the people). */
function frontMatter(lines, front = 'all') {
  const rows = lines.filter(l => l.includes(':')).map(l => {
    const at = l.indexOf(':');
    return [l.slice(0, at).trim(), l.slice(at + 1).trim().replace(/^"(.*)"$/, '$1').replace(/^'(.*)'$/, '$1')];
  });
  if (front === 'tags') {
    const tags = tagSpans(rows.find(([k]) => k === 'tags')?.[1] || '');
    return tags ? `<p class="ws-md-tags">${tags}</p>` : '';
  }
  if (!rows.length) return '';
  const value = (k, v) => (k === 'tags' || /^\[.*\]$/.test(v) ? tagSpans(v) : e(v));
  return `<dl class="ws-md-front">${rows.map(([k, v]) => `<dt>${e(k)}</dt><dd>${value(k, v)}</dd>`).join('')}</dl>`;
}

/** The lines without their first `# ` heading when it says `title` (any case): the page shows it. */
function withoutTitle(lines, title) {
  const want = String(title || '').trim().toLowerCase();
  if (!want) return lines;
  let fenced = false;
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i].trim();
    if (l.startsWith('```')) fenced = !fenced;
    if (fenced) continue;
    const h1 = /^#\s+(.*?)\s*#*$/.exec(l);
    if (h1) return h1[1].trim().toLowerCase() === want ? [...lines.slice(0, i), ...lines.slice(i + 1)] : lines;
  }
  return lines;
}

const cells = row => row.trim().replace(/^\|/, '').replace(/\|$/, '').split('|').map(c => c.trim());

function table(rows, opts = {}) {
  const [head, ...rest] = rows;
  const body = rest.filter(r => !TABLE_RULE.test(r));
  if (opts.count) opts.count.rows += body.length;
  return `<div class="ws-md-table"><table><thead><tr>${cells(head).map(c => `<th>${inline(c)}</th>`).join('')}</tr></thead><tbody>${body.map(r => `<tr>${cells(r).map(c => `<td>${inline(c)}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
}

/** A list from its lines (`[indent, marker, text]`), nested by indent. */
function list(items, opts) {
  let i = 0;
  const build = indent => {
    const ordered = /\d/.test(items[i][1]);
    const first = ordered ? parseInt(items[i][1], 10) : 1;
    const out = [];
    while (i < items.length && items[i][0] >= indent) {
      const [own, , text] = items[i];
      if (own > indent) {
        // Deeper than this level: a nested list under the item before.
        const nested = build(own);
        if (out.length) out[out.length - 1] = out[out.length - 1].replace(/<\/li>$/, `${nested}</li>`);
        else out.push(`<li>${nested}</li>`);
        continue;
      }
      i++;
      const check = /^\[( |x|X)\]\s+(.*)$/.exec(text);
      out.push(check
        ? `<li class="ws-md-check${check[1] === ' ' ? '' : ' ws-md-done'}"><span class="ws-md-box" aria-hidden="true"></span><span>${inline(check[2], opts)}</span></li>`
        : `<li>${inline(text, opts)}</li>`);
    }
    return ordered ? `<ol${first !== 1 ? ` start="${first}"` : ''}>${out.join('')}</ol>` : `<ul>${out.join('')}</ul>`;
  };
  if (opts.count) {
    const top = Math.min(...items.map(x => x[0]));
    opts.count.items += items.filter(x => x[0] === top).length;
  }
  const html = [];
  while (i < items.length) html.push(build(items[i][0]));
  return html.join('');
}

/** The lines after `lines[from]` (a heading of `level`) up to the next heading of that level or a
 *  higher one, skipping what sits in a code block. */
function sectionEnd(lines, from, level) {
  let fenced = false;
  for (let j = from + 1; j < lines.length; j++) {
    const t = lines[j].trim();
    if (/^```/.test(t)) fenced = !fenced;
    if (fenced) continue;
    const h = /^(#{1,6})\s+/.exec(t);
    if (h && h[1].length <= level) return j;
  }
  return lines.length;
}

/** A folded section: its heading as the button, and the lines under it as the body, hidden while
 *  closed. The count is the table body rows in it, else its top-level list items. */
function foldedSection(level, body, opts) {
  const { fold } = opts;
  const index = opts.folded.n++;
  const count = { rows: 0, items: 0 };
  const inner = blocks(body, { ...opts, fold: null, count });
  const n = count.rows || count.items;
  const open = fold.open.includes(index);
  const label = `Action items in these notes${n ? ` · ${n}` : ''}`;
  const tag = `h${Math.min(6, level + 1)}`;
  return `<section class="ws-md-fold"><${tag} class="ws-md-fold-h"><button type="button" class="ws-md-fold-btn" aria-expanded="${open}" ${fold.attrs(index)}>${label}</button></${tag}><div class="ws-md-fold-body"${open ? '' : ' hidden'}>${inner}</div></section>`;
}

function blocks(lines, opts = {}) {
  const ask = opts.mode === 'ask';
  const out = [];
  let i = 0;
  let para = [];
  const flush = () => {
    if (para.length) out.push(`<p>${inline(para.join(' '), opts)}</p>`);
    para = [];
  };
  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();
    if (!trimmed) { flush(); i++; continue; }
    if (/^```/.test(trimmed)) {
      flush();
      const code = [];
      i++;
      while (i < lines.length && !/^```/.test(lines[i].trim())) code.push(lines[i++]);
      i++;
      out.push(`<pre class="ws-md-code"><code>${e(code.join('\n'))}</code></pre>`);
      continue;
    }
    const heading = /^(#{1,6})\s+(.*)$/.exec(trimmed);
    if (heading) {
      flush();
      const raw = heading[2].replace(/\s+#+\s*$/, '');
      if (!ask && opts.fold && raw.trim().toLowerCase() === opts.fold.heading) {
        const end = sectionEnd(lines, i, heading[1].length);
        out.push(foldedSection(heading[1].length, lines.slice(i + 1, end), opts));
        i = end;
        continue;
      }
      const level = Math.min(6, heading[1].length + 1);
      const text = inline(heading[2].replace(/\s+#+\s*$/, ''), opts);
      out.push(ask ? `<p>${text}</p>` : `<h${level}>${text}</h${level}>`);
      i++;
      continue;
    }
    if (/^(-{3,}|\*{3,}|_{3,})$/.test(trimmed)) { flush(); out.push('<hr>'); i++; continue; }
    if (trimmed.startsWith('|')) {
      flush();
      const rows = [];
      while (i < lines.length && lines[i].trim().startsWith('|')) rows.push(lines[i++]);
      out.push(!ask && rows.length > 1 && TABLE_RULE.test(rows[1]) ? table(rows, opts) : `<p>${inline(rows.join(' '), opts)}</p>`);
      continue;
    }
    if (trimmed.startsWith('>')) {
      flush();
      const quote = [];
      while (i < lines.length && lines[i].trim().startsWith('>')) quote.push(lines[i++].trim().replace(/^>\s?/, ''));
      out.push(`<blockquote class="ws-md-quote">${blocks(quote, { ...opts, fold: null })}</blockquote>`);
      continue;
    }
    if (LIST.test(line)) {
      flush();
      const items = [];
      while (i < lines.length && LIST.test(lines[i])) {
        const [, indent, marker, text] = LIST.exec(lines[i]);
        items.push([indent.replace(/\t/g, '  ').length, marker, text]);
        i++;
      }
      out.push(list(items, opts));
      continue;
    }
    para.push(trimmed);
    i++;
  }
  flush();
  return out.join('');
}

/** The notes as HTML: front matter between the first two `---` lines, then the blocks.
 *  `front: 'tags'` draws only the front matter's tags; `dropTitle` leaves out a first `# `
 *  heading that repeats it. `mode: 'ask'` draws an Ask answer: no front matter, headings or
 *  tables, `[10:00]` as text, and each `[m3]` mark replaced by `cite(id)` (escaped HTML, or ''
 *  to drop it). `fold` (`{heading, open, attrs}`) folds each section whose heading says `heading`
 *  (lower case) into a button, `attrs(index)` being its escaped attributes and `open` the indexes
 *  shown open; the count is its table rows, else its top-level list items. */
export function renderMarkdown(md, { front = 'all', dropTitle = '', mode = 'notes', cite = null, fold = null } = {}) {
  const lines = String(md ?? '').replace(/\r\n?/g, '\n').split('\n');
  if (mode === 'ask') return blocks(lines, { mode, cite });
  const foldOpts = fold ? { fold, folded: { n: 0 } } : {};
  if (lines[0]?.trim() === '---') {
    const end = lines.findIndex((l, i) => i > 0 && l.trim() === '---');
    if (end > 0) return frontMatter(lines.slice(1, end), front) + blocks(withoutTitle(lines.slice(end + 1), dropTitle), foldOpts);
  }
  return blocks(withoutTitle(lines, dropTitle), foldOpts);
}
