// The page of the plugin made for pictures (scripts/plugin-pages-windows.ps1): Connect's building
// blocks, a file of its own, several scripts, a graph, a sheet, a Settings section and its card. It
// tells its host half which keys it heard and whether somebody had stopped them.
export function apply(ctx) {
  const { esc, setRow, setCard, sw, ICON } = ctx.ui;
  let rows = [];
  let on = true;
  let showing = '';
  // A page of its own: the sheet of another one goes with that.
  const page = (id, label, render, more = {}) => ctx.activities.add({
    id, label, ...more,
    render() {
      showing = id;
      if (id !== 'sheet') ctx.ui.closeSheet();
      return render();
    },
  });
  ctx.ui.stylesheet('style.css').catch(() => {});
  ctx.call('rows').then(r => { rows = r; ctx.render(); }, () => {});

  const search = ICON('<circle cx="11" cy="11" r="7"/><path d="m20 20-4-4"/>');
  const table = () => `<table class="sc-table"><thead><tr><th>Name</th><th>Owner</th><th>State</th><th>Count</th></tr></thead><tbody>${rows.map(r =>
    `<tr><td>${esc(r.name)}</td><td>${esc(r.owner)}</td><td><span class="tag ${esc(r.state)}">${esc(r.state || 'none')}</span></td><td>${esc(r.count)}</td></tr>`).join('')}</tbody></table>`;

  page('home', 'Showcase', () => `<div class="sc-head"><img src="../picture.svg" alt="A person"><div class="grow"><h1>Showcase</h1><p class="set-sub">What plugin pages are made of</p></div>
        <button class="btn">Cancel</button><button class="btn primary">${search} Find</button><button class="icon-btn" aria-label="More">${search}</button></div>
      <div class="tabs" role="tablist"><button class="tab" role="tab" aria-selected="true">Overview</button><button class="tab" role="tab" aria-selected="false">History</button></div>
      <div class="sc-row"><input type="text" id="sc-text" placeholder="Search" aria-label="Search"><select aria-label="Period"><option>Last 7 days</option><option>Last 30 days</option></select>
        <span class="seg"><button aria-pressed="true">List</button><button aria-pressed="false">Board</button></span>${sw('on', on, 'Notify me')}<button class="btn danger">Remove</button><button class="btn" disabled>Not now</button></div>
      ${table()}
      <div class="sc-row"><label><input type="checkbox" checked> Include drafts</label><label><input type="radio" checked name="sc"> Mine</label><label><input type="radio" name="sc"> Everyone’s</label></div>
      <textarea aria-label="Notes" rows="3">A note of two lines.
Друга лінія.</textarea>`, { badge: () => rows.length });
  page('text', 'Showcase text', () => `<h1>Heading one</h1><h2>Heading two</h2><h3>Heading three</h3>
      <div class="sc-doc"><p>The quick brown fox jumps over the lazy dog. <b>Bold</b>, <i>italic</i>, <code>inline code</code> and <a href="https://example.com/">a link</a>.</p>
        <p>Съешь ещё этих мягких французских булок. Щастя, їжак, ґанок. Ξεσκεπάζω την ψυχοφθόρα βδελυγμία. 港の点検 · 漢字 · 한글 · עברית · 🛟🚢✅</p></div>
      <pre>const words = text.split(/\\s+/);\nreturn words.length; // 0 != O, 1 != l</pre>
      <div class="sc-scroll" tabindex="0">${Array.from({ length: 20 }, (_, i) => `<div>Line ${i + 1} of a list that scrolls by itself</div>`).join('')}</div>`);
  page('graph', 'Showcase graph', () => '<h1>Graph</h1><div class="sc-graph" id="sc-graph"></div>', {
    after: () => {
      const box = document.getElementById('sc-graph');
      if (box) ctx.ui.graph?.draw(box, 'showcase', () => {
        const graph = new window.graphology.Graph();
        for (let i = 0; i < 24; i++) graph.addNode(i, { x: Math.cos(i), y: Math.sin(i * 1.7), size: i ? 5 : 12, color: ['#5677C8', '#993EC7', '#259F4C'][i % 3], label: `Node ${i}`, pinLabel: i % 6 === 0 });
        for (let i = 1; i < 24; i++) graph.addEdge(i, Math.floor(i / 3), { color: '#8a8a8a' });
        return graph;
      });
    },
  });
  page('sheet', 'Showcase sheet', () => {
    setTimeout(() => {
      if (showing === 'sheet') ctx.ui.sheet(`<div class="sc-sheet"><h2>A sheet over the page</h2><p>It has the keyboard until it is closed.</p>${setRow('Tell me', 'When something is ready', sw('on', on, 'Tell me'))}
        <div class="sc-row"><button class="btn">Cancel</button><button class="btn primary">Save</button></div></div>`, { label: 'A sheet' });
    }, 50);
    return `<h1>Under the sheet</h1>${table()}`;
  });
  ctx.settings.section({
    id: 'main',
    label: 'Showcase',
    settings: ['place'],
    render: () => (ctx.ui.closeSheet(), showing = '', `<div class="sch"><h2>Showcase settings</h2>${setCard('Notices', [
      setRow('Tell me when a survey is ready', 'In the corner of the screen.', sw('on', on, 'Tell me')),
      setRow('How often', '', '<select aria-label="How often"><option>Every hour</option></select>'),
    ])}</div>`),
  });
  ctx.settings.add({ render: () => setCard('', [setRow('Showcase', 'Its card in Settings, drawn in its frame.', '<button class="btn">Open</button>')]) });
  ctx.listen('click', ev => {
    if (ev.target.closest('[data-set=on]')) { on = !on; ctx.render(); }
  });

  // What the browser would do with a key or its menu is stopped before this hears of it.
  const tell = (what, ev) => ctx.call('heard', { what, stopped: ev.defaultPrevented }).catch(() => {});
  ctx.listenWindow('keydown', ev => tell(`${ev.ctrlKey ? 'Ctrl+' : ''}${ev.key}`, ev));
  ctx.listenWindow('contextmenu', ev => tell('menu', ev));
}
