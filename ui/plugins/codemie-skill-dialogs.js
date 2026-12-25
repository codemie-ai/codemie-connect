// Connect's dialogs for skills from CodeMie: installing, updating and removing one. A skill tells a
// coding agent what to do on this computer, and may bring programs, so everything it consists of is
// named and can be opened before the yes; the folders are the ones Rust says a yes would write.
// Everything else about these dialogs: codemie-dialogs.js. No DOM access at import.
import { badge, button, checkbox, radio } from '../workspace/ui.js';
import { shown, plain, named, brief, pathed, count, sizeOf, showText, placeOf, compare, otherEnds, differences, isPage, unreadable, failure, line, warning, head, back, PART } from './codemie-text.js';

/** How long nobody types before a name is checked. */
const PAUSE_MS = 300;

/** Names or paths under Connect's words, which end with a colon. The list scrolls, so a long one hides nothing after it. */
const listed = (words, items, more = 0) => (items.length || more ? `<div>${line(words)}<ul class="ws-cm-paths" role="list" tabindex="0" aria-label="${words.slice(0, -1)}">
  ${items.map(html => `<li>${html}</li>`).join('')}${more ? `<li>And ${more.toLocaleString('en-US')} more</li>` : ''}</ul></div>` : '');

const fact = (word, html) => `<div><dt>${word}</dt><dd>${html}</dd></div>`;

/** Who made it and what it is; the same for a new one and an update. */
const about = f => `<dl class="ws-cm-facts">${fact(f.kind === 'skill' ? 'Skill' : 'Assistant', named(f.title))}
    ${fact('Author', f.by === null ? 'CodeMie doesn’t say who' : named(f.by))}${fact('From', named(f.server))}</dl>
  ${f.about ? `<div>${head('How its author describes it')}<div data-part="about"></div></div>` : ''}`;

/** What it can do beyond what its files say. It stands above them and above what the author wrote,
 *  whose length could push it out of sight; the lists it speaks of come later. */
const beyond = f => `${f.runs.length || f.runsMore ? warning('If you type a “!” after the skill’s name, Claude Code could run text of the skill as a command, without asking: see below.') : ''}
  ${f.reads.length || f.readsMore ? line(`When the skill loads, Claude Code may read ${count(f.reads.length + f.readsMore, 'file')} it names, also from outside its folder: see below.`) : ''}
  ${f.kind === 'skill' ? '' : `${warning('Its author can change the assistant later, and nobody asks you then. A coding agent will send it messages, with whatever the agent finds fit to send.')}
    ${(f.asks ? line : warning)(ASKS[f.asks])}
    ${line(`Connect writes one file, which tells the agent how to ask the assistant. That needs the CodeMie CLI 0.15.6 or later, signed in with <code>codemie setup</code> to the same server as here: ${named(f.server)}.`)}`}`;
const ASKS = {
  false: 'Asked this way, its tools run without asking you.',
  true: 'Asked this way, tools that need your yes aren’t available; the others run without asking you.',
  null: 'Connect can’t tell whether its tools ask before they run.',
};
const startAbout = (dialog, f) => { if (f.about) showText(dialog.querySelector('[data-part="about"]'), { text: f.about }, { label: 'description' }); };

/** A text that could run; of a long one its two ends, and between them in Connect's words how much isn't there. */
const ran = ({ start, left, end }) => (left ? `${named(start)} <i class="ws-cm-note">… ${count(left, 'character')} left out: open SKILL.md to read it all …</i> ${named(end)}` : named(start));

/** What came along, and what the skill reaches for. */
const around = f => `${listed('Left out, because these are hidden files or left behind by a system:', f.left.map(l => pathed(l.path)), f.leftMore)}
  ${listed('Files that Claude Code may read when the skill loads:', f.reads.map(pathed), f.readsMore)}
  ${listed('Texts that could run as a command after a “!”:', f.runs.map(ran), f.runsMore)}
  ${listed(f.kind === 'skill' ? 'It expects these tools. They aren’t installed with it:' : 'Tools of the assistant:', [...f.kits.map(named), ...f.mcp.map(name => `${named(name)} (MCP server)`)])}`;

// ------------------------------------------------------------------ files

const fileList = (files, word = () => '') => `<div>${head(count(files.length, 'file'))}
  <ul class="ws-cm-files">${files.map((f, i) => `<li><button type="button" class="ws-cm-file" data-file="${i}" aria-expanded="false">${f.script ? badge('Can run', 'warning') : ''}<span>${word(f)}${pathed(f.path)}</span><small>${f.size === null ? '' : sizeOf(f.size)}</small></button></li>`).join('')}</ul>
  <section class="ws-cm-open" data-part="file" aria-label="Open file" hidden></section></div>`;

/** Opens the file whose row is pressed, one at a time: `draw(box, value, load, label, path)` gets Rust's
 *  answer about it, `load(from)` asks for a later page, and `label` says what text it is. */
function openFiles(dialog, files, peek, draw) {
  const panel = dialog.querySelector('[data-part="file"]');
  let opened = 0;
  const shut = () => {
    opened++;
    panel.hidden = true;
    panel.innerHTML = '';
    dialog.arm();
    for (const row of dialog.querySelectorAll('[aria-expanded=true]')) row.setAttribute('aria-expanded', 'false');
  };
  dialog.addEventListener('click', async ({ target, detail }) => {
    const row = target.closest('[data-file]');
    // The second click of a double one would close what the first one opened.
    if (!row || detail > 1) return;
    const again = row.getAttribute('aria-expanded') === 'true';
    shut();
    if (again) return;
    const mine = opened;
    const { path } = files[row.dataset.file];
    row.setAttribute('aria-expanded', 'true');
    panel.hidden = false;
    panel.innerHTML = `<div class="ws-cm-bar"><h3>${pathed(path)}</h3>${button('Close file', { size: 'sm', attrs: { 'data-shut': true } })}</div><div><p role="status">Opening…</p></div>`;
    const [bar, box] = panel.children;
    bar.querySelector('[data-shut]').onclick = () => { shut(); row.focus(); };
    const answer = await peek({ file: path }).catch(error => ({ error }));
    // Another file was opened meanwhile, or this one closed.
    if (mine !== opened) return;
    const place = placeOf(panel, row);
    try {
      if (answer.error) throw answer.error;
      draw(box, answer.value, async from => (await peek({ file: path, from })).value, `text of ${plain(path)}`, path);
    } catch (e) {
      box.innerHTML = warning(failure(e));
    }
    if (place()) {
      panel.scrollIntoView({ block: 'nearest' });
      (box.querySelector('.ws-cm-text') ?? bar.querySelector('button')).focus({ preventScroll: true });
    }
    dialog.arm();
  });
}

/** Brings the (first) text that was just drawn in `box` into sight, and the keyboard to it. */
function lookAt(box) {
  const text = box.querySelector('.ws-cm-text');
  text?.scrollIntoView({ block: 'nearest' });
  if (text) back(text);
}

/** A copy of a file, from its first page on. */
function showPage(box, page, load, label) {
  if (!isPage(page, 0)) throw unreadable();
  if (!page.size && !page.text) { box.innerHTML = line('This file is empty.'); return; }
  box.innerHTML = `${warning('This file has bytes that aren’t text. A program may read it in another way.')}<div></div>`;
  const [odd, text] = box.children;
  odd.hidden = !page.odd;
  const draw = () => showText(text, page, {
    label,
    load: async from => {
      const next = await load(from);
      if (next?.odd || next?.binary) odd.hidden = false;
      return next;
    },
  });
  if (!page.binary) return draw();
  text.innerHTML = `${line(`This is probably no text, but a picture or a program: ${sizeOf(page.size)}.`)}${button('Show it as text', { size: 'sm', attrs: { 'data-as-text': true, 'aria-label': `Show it as text: ${label}` } })}`;
  text.querySelector('[data-as-text]').onclick = () => { draw(); lookAt(text); };
}

/** Where the shown one of two copies lies when they aren't the same, and the other, which may lack
 *  the file. */
const isCopy = copy => typeof copy?.at === 'string' && typeof copy.other === 'string' && typeof copy.gone === 'boolean';

/** The new copy of a file and the one on this computer: line by line when both are short texts,
 *  else one after the other, each with its own “Show more”. `hasOther`: a file of the user's own has
 *  this name. */
function showBoth(box, value, load, label, hasOther) {
  const { now, was, copy } = value ?? {};
  for (const page of [now, was]) if (page !== null && !isPage(page, 0)) throw unreadable();
  if (copy !== undefined && !isCopy(copy)) throw unreadable();
  const [here, spoken] = copy ? [`in ${pathed(copy.at)}`, `in ${plain(copy.at)}`] : ['on this computer', 'on this computer'];
  if (copy) {
    box.innerHTML = `${line(copy.gone ? `Connect doesn’t find this file in ${pathed(copy.other)}.` : `The copy in ${pathed(copy.other)} is different.`)}<div></div>`;
    box = box.children[1];
  }
  const oneByOne = () => {
    const sides = [['The new copy', 'now', now, 'The new copy doesn’t have this file.'], [`As it is ${here}`, 'was', was, hasOther ? 'A file of yours has this name: see below.' : 'It isn’t on this computer.']];
    box.innerHTML = sides.map(([title, , page, none]) => `<div>${page ? head(title) : line(none)}<div></div></div>`).join('');
    sides.forEach(([, side, page], i) => { if (page) showPage(box.children[i].children[1], page, async from => (await load(from))?.[side], `${label}, ${side === 'now' ? 'the new copy' : `as it is ${spoken}`}`); });
  };
  if (!now && !was) { box.innerHTML = line('Neither the new copy nor this computer has this file.'); return; }
  const short = page => page && page.next === null && !page.odd && !page.binary && page.text.length <= PART;
  if (!short(now) || !short(was)) return oneByOne();
  const [a, b] = [was, now].map(page => page.text.replaceAll('\r\n', '\n'));
  const runs = compare(a, b);
  const other = otherEnds(runs, was.text, now.text);
  const ends = other ? ` ${count(other, 'line')} ${other === 1 ? 'differs' : 'differ'} only in the line end, which isn’t shown.` : '';
  if (a === b) {
    const both = copy ? `The new copy and the one ${here}` : 'Both';
    box.innerHTML = `${line(ends ? `${both} have the same text.${ends}` : `${both} are the same.`)}<div></div>`;
    showPage(box.children[1], now, load, label);
    return;
  }
  box.innerHTML = `${line(`What is ${here}, and what the update makes of it.${ends}`)}
    <div class="ws-cm-text" role="region" tabindex="0" aria-label="Differences">${differences(runs)}</div>
    <p class="ws-cm-more">${button('Show both texts', { size: 'sm', attrs: { 'data-both': true } })}</p>`;
  box.querySelector('[data-both]').onclick = () => { oneByOne(); lookAt(box); };
}

// ------------------------------------------------------------------ installing

function install(f, peek) {
  // SKILL.md, then what can run, so no script waits at the end of a long list.
  const rank = file => (file.path === 'SKILL.md' ? 0 : file.script ? 1 : 2);
  const files = [...f.files].sort((a, b) => rank(a) - rank(b));
  const scripts = files.filter(file => file.script).length;
  return {
    title: f.kind === 'skill' ? 'Install this skill?' : 'Install this assistant as a skill?',
    size: 'lg',
    submit: 'Install',
    footerExtra: '<p class="ws-cm-off" role="status" data-part="off"></p>',
    body: `${line(`${brief(f.plugin)} asks to write a skill to this computer. A coding agent follows what a skill says, with every right you give the agent.`)}
      ${scripts ? warning(`${scripts} of its files can run as ${scripts === 1 ? 'a program' : 'programs'}. An agent may start ${scripts === 1 ? 'it' : 'them'} on this computer: look inside before you install.`) : ''}
      ${beyond(f)}
      ${about(f)}
      ${fileList(files)}
      ${around(f)}
      <fieldset class="ws-cm-choice"><legend>Agent</legend>
        ${checkbox({ label: 'Claude Code', attrs: { 'data-agent': 'claude' } })}${checkbox({ label: 'GitHub Copilot', attrs: { 'data-agent': 'copilot' } })}</fieldset>
      <fieldset class="ws-cm-choice"><legend>Where it works</legend>
        ${radio({ name: 'scope', value: 'user', label: 'All projects' })}${radio({ name: 'scope', value: 'project', label: 'One project' })}
        <div data-part="project" hidden>${button('Choose folder…', { size: 'sm', iconName: 'folder', attrs: { 'data-folder': true } })} <span data-part="folder" role="status"></span>
          <p class="ws-field-error" role="alert" data-part="folder-bad"></p></div></fieldset>
      <div class="ws-field"><label class="ws-field-label" for="ws-cm-name">Name of the skill here</label>
        <input class="ws-input" id="ws-cm-name" name="name" type="text" autocomplete="off" autocapitalize="off" spellcheck="false" aria-describedby="ws-cm-name-hint ws-cm-name-bad" value="${shown(f.name)}">
        <span class="ws-field-hint" id="ws-cm-name-hint">Your agent knows the skill by this name, and its folder gets it too.</span>
        <p class="ws-field-error" role="alert" id="ws-cm-name-bad" data-part="name-bad"></p></div>
      <div data-part="folders" role="status"></div>
      <p class="ws-field-error" role="alert" data-part="failed"></p>`,
    start(dialog) {
      const part = name => dialog.querySelector(`[data-part="${name}"]`);
      const main = dialog.querySelector('[type=submit]');
      const name = dialog.querySelector('[name=name]');
      const pick = dialog.querySelector('[data-folder]');
      /** What a yes would give: only what Rust's newest answer was about, folders and all. */
      let ready = null;
      /** The one whose folders a first press brought into sight. */
      let pointedAt = null;
      let asked = 0;
      let timer;
      let project = null;
      let picking = false;
      /** Said once, not again with each letter. */
      const say = (el, words) => { if (el.textContent !== words) el.textContent = words; };
      /** What is below the choices keeps the most place it took: a form that is scrolled to its end
       *  would jump when it gets lower, and the next click hit something else. */
      const keepPlace = () => { for (const el of ['project', 'name-bad', 'folders', 'failed'].map(part)) el.style.minHeight = `${el.offsetHeight}px`; };

      function check(pause = 0) {
        const mine = ++asked;
        clearTimeout(timer);
        ready = null;
        main.disabled = true;
        keepPlace();
        part('folders').innerHTML = '';
        for (const el of ['name-bad', 'failed']) say(part(el), '');
        name.removeAttribute('aria-invalid');
        const agents = [...dialog.querySelectorAll('[data-agent]:checked')].map(box => box.dataset.agent);
        const scope = dialog.querySelector('[name=scope]:checked')?.value;
        if (scope === 'project') part('project').hidden = false;
        part('project').style.visibility = scope === 'project' ? '' : 'hidden';
        const missing = picking ? 'Choose the project’s folder.' : !agents.length ? 'Choose an agent.' : !scope ? 'Choose for which projects.'
          : scope === 'project' && project === null ? 'Choose the project’s folder.' : !name.value ? 'Type a name.' : '';
        say(part('off'), missing || 'Checking the name and the folders…');
        if (missing) return;
        const ask = { name: name.value, agent: agents.length > 1 ? 'both' : agents[0], scope };
        const run = async () => {
          if (!dialog.open) return;
          try {
            const { folders, takes } = (await peek(ask)).value ?? {};
            if (mine !== asked) return;
            if (!Array.isArray(folders) || !folders.length || !folders.every(p => typeof p === 'string') || (takes !== null && typeof takes !== 'string')) throw unreadable();
            part('folders').innerHTML = `${listed('It is written to:', folders.map(pathed))}${takes ? warning(`This name takes the place of ${named(takes)}.`) : ''}`;
            // A click that was on its way before they came is no yes to them.
            dialog.arm();
            ready = { ...ask, folders };
            main.disabled = false;
            say(part('off'), '');
          } catch (e) {
            if (mine !== asked) return;
            const bad = e?.code === 'bad';
            if (bad) name.setAttribute('aria-invalid', 'true');
            part(bad ? 'name-bad' : 'failed').innerHTML = failure(e);
            say(part('off'), bad ? 'Another name is needed.' : 'Connect can’t check the folders.');
            dialog.arm();
          }
        };
        if (pause) timer = setTimeout(run, pause);
        else run();
      }

      pick.onclick = async () => {
        picking = true;
        pick.disabled = true;
        keepPlace();
        say(part('folder-bad'), '');
        check();
        try {
          const { folder } = (await peek({ folder: true })).value ?? {};
          if (folder !== null && typeof folder !== 'string') throw unreadable();
          project = folder;
          part('folder').innerHTML = folder === null ? '' : pathed(folder);
        } catch (e) {
          part('folder-bad').innerHTML = failure(e);
        }
        picking = false;
        pick.disabled = false;
        pick.focus();
        check();
      };
      // The form doesn't move when the folders come below its edge: another choice may be on its way.
      // So the first press shows them, and only the next one is a yes to them.
      main.addEventListener('click', ev => {
        const [folders, view] = [part('folders'), dialog.querySelector('.ws-modal-body')].map(el => el.getBoundingClientRect());
        if (!ready || pointedAt === ready || (folders.top > view.top - 1 && folders.bottom < view.bottom + 1)) return;
        ev.preventDefault();
        pointedAt = ready;
        say(part('off'), 'Press Install again to write it there.');
        part('folders').scrollIntoView({ block: 'nearest' });
        dialog.arm();
      });
      name.oninput = () => check(PAUSE_MS);
      dialog.addEventListener('change', ({ target }) => { if (target !== name) check(); });
      openFiles(dialog, files, peek, showPage);
      startAbout(dialog, f);
      check();
      return async () => {
        if (!ready) throw new Error('Wait until the folders are shown.');
        return ready;
      };
    },
  };
}

// ------------------------------------------------------------------ updating

const CHANGES = { added: 'New', changed: 'Changed', removed: 'Removed', same: 'Same' };
const ORDER = Object.keys(CHANGES);
/** What becomes of the user's own files. Which name is free is only known when they are written. */
const KEPT = 'Each is kept in the skill’s folder, with .yours behind its name, and a number too when that is taken:';

function update(f, peek) {
  // What the agent obeys comes first, then scripts it may start, then what else the author touched.
  const rank = ({ path, change, script }) => (change === 'same' ? 9 : path === 'SKILL.md' ? 0 : ORDER.indexOf(change) + (script && change !== 'removed' ? 1 : 3) + (script ? 0 : 0.5));
  const files = [...f.files].sort((a, b) => rank(a) - rank(b));
  const removed = files.filter(file => file.change === 'removed').map(file => file.path);
  const scripts = files.filter(file => file.script && ['added', 'changed'].includes(file.change)).length;
  const own = f.edited.length + f.aside.length;
  return {
    title: 'Update this skill?',
    size: 'lg',
    submit: 'Update',
    body: `${line(`${brief(f.plugin)} asks to update the skill ${brief(f.name)} on this computer. A coding agent follows what a skill says, with every right you give the agent.`)}
      ${files.some(file => file.path === 'SKILL.md' && file.change !== 'same') ? warning('This update changes what the skill tells your agent (SKILL.md): read it before you update.') : ''}
      ${scripts ? warning(`The author added or changed ${count(scripts, 'file')} that can run. An agent may start ${scripts === 1 ? 'it' : 'them'} on this computer: look inside before you update.`) : ''}
      ${beyond(f)}
      ${files.every(file => file.change === 'same') ? line('The author changed nothing. The update puts back what is different on this computer.') : ''}
      ${removed.length ? line(`The update deletes ${count(removed.length, 'file')} the author removed.`) : ''}
      ${own ? line(`The update writes over ${count(own, 'file')} of yours. Each is kept under another name: see below.`) : ''}
      ${listed('It is written to:', f.folders.map(pathed))}
      ${about(f)}
      ${fileList(files, file => `${CHANGES[file.change]}${file.script && file.change !== 'same' ? ' script' : ''}: `)}
      ${listed(`You changed these files here. ${KEPT}`, f.edited.map(pathed))}
      ${listed(`These files of yours have the name of a new one. ${KEPT}`, f.aside.map(pathed))}
      ${listed('These files aren’t there any more. The update brings them back:', f.gone.filter(path => !removed.includes(path)).map(pathed))}
      ${listed('These files aren’t there any more, and the author removed them too:', f.gone.filter(path => removed.includes(path)).map(pathed))}
      ${around(f)}`,
    start(dialog) {
      // How a disk that doesn't tell cases apart may see a name, as Rust folds it: `ſ` is an s there, `ß` two.
      const folded = path => path.toUpperCase().toLowerCase();
      const aside = new Set(f.aside.map(folded));
      openFiles(dialog, files, peek, (box, value, load, label, path) => showBoth(box, value, load, label, aside.has(folded(path))));
      startAbout(dialog, f);
      return async () => true;
    },
  };
}

// ------------------------------------------------------------------ removing

const remove = f => ({
  title: f.missing ? 'Take this skill off the list?' : 'Remove this skill?',
  size: 'md',
  submit: f.missing ? 'Take off the list' : 'Remove',
  variant: 'danger',
  body: `${line(`${brief(f.plugin)} asks to remove ${f.kind === 'skill' ? 'the skill' : 'the skill for the assistant'} ${brief(f.title)}, which is called ${brief(f.name)} here. It stays in CodeMie.`)}
    ${f.missing ? line('Connect finds no folder of it, or only a link. It touches nothing on this computer and only forgets the skill.')
    : `${line(`Connect deletes the ${count(f.files, 'file')} it wrote${f.edited.length ? ', also what you changed in them' : ''}. You can’t undo this.`)}
    ${listed(`${f.files === 1 ? 'It is' : 'They are'} in ${f.folders.length === 1 ? 'this folder' : 'each of these folders'}:`, f.folders.map(pathed))}`}
    ${listed('You changed these. They are deleted too:', f.edited.map(pathed))}
    ${listed('Connect didn’t write these. They stay, with their folder:', f.others.map(pathed), f.more)}`,
});

export const SKILL_DIALOGS = { skill_install: install, skill_update: update, skill_remove: remove };
