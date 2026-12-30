// The synthetic test plugin's client half: a page that calls its host half, a Settings section,
// its card in Settings → Plugins, a palette entry and a page widget. Every text goes through esc.
export function apply(ctx) {
  const { esc, setRow, setCard, sw } = ctx.ui;
  let greeting = '';
  let error = '';
  let loud = false;
  let clicks = 0;
  // A page that wants the keyboard all the time, and the keys it heard.
  let grab = null;
  let heard = '';
  ctx.listenWindow('keydown', (ev) => {
    heard += ev.key;
    document.getElementById('hello-heard').textContent = heard;
  });
  const greet = async () => {
    try {
      const r = await ctx.call('greet', { name: 'Taylor <b>' });
      greeting = r.text;
      error = '';
    } catch (e) {
      error = e.message;
    }
    ctx.render();
  };
  // The user looks at what an assistant of theirs wants to run, in Connect's own dialog.
  const review = async () => {
    try {
      const r = await ctx.codemie.call('chat.review', { chat: 'c-1' });
      greeting = `Went on: ${r.stream}`;
      error = '';
    } catch (e) {
      error = e.message;
    }
    ctx.render();
  };
  const skill = async () => {
    try {
      await ctx.claude.installSkill('hello-notes', '---\nname: hello-notes\ndescription: Notes of Hello\n---\nWrite it down.\n');
      greeting = 'Added /hello-notes';
      error = '';
    } catch (e) {
      error = e.message;
    }
    ctx.render();
  };
  ctx.ui.style('.hello-page h1 { letter-spacing: .01em } .hello-out { margin-top: 12px }');
  ctx.activities.add({
    id: 'home',
    label: 'Hello',
    render() {
      const route = ctx.where().route;
      return `<div class="hello-page"><h1>Hello page</h1>
        <p class="set-sub">Route: <code>${esc(route || '(none)')}</code> · Host: ${esc(ctx.host.name)}</p>
        <p><button class="btn primary" data-hello-greet>Say hello</button> <button class="btn" data-hello-settings>Open its settings</button> <button class="btn" data-hello-review>Review tools</button>
          <button class="btn" data-hello-twice="review">Review, then a skill</button> <button class="btn" data-hello-twice="skill">A skill, then review</button>
          <button class="btn" data-hello-grab>Take the keyboard</button> <button class="btn" data-hello-grab="around">Take it whatever Connect says</button></p>
        <p class="set-sub"><a data-ext data-hello-link href="https://example.com/hello?from=connect&amp;x=1">Open example.com ↗</a> · <a data-hello-http href="http://example.com/insecure">An insecure link</a></p>
        <div class="hello-out" id="hello-out">${greeting ? `<p class="set-ok">${esc(greeting)}</p>` : ''}${error ? `<p class="error">${esc(error)}</p>` : ''}</div>
        <p class="set-sub">Clicks: <span id="hello-clicks">${clicks}</span> · Keys: <span id="hello-heard">${esc(heard)}</span></p></div>`;
    },
  });
  ctx.settings.section({
    id: 'main',
    label: 'Hello',
    badge: () => (loud ? '!' : ''),
    render() {
      return `<div class="sch"><h2>Hello settings</h2>
        ${setCard('Greeting', [
          setRow('Say it loudly', 'Adds a mark to the section in the sidebar.', sw('loud', loud, 'Say it loudly')),
          setRow('Greet from here', esc(greeting || 'Not greeted yet'), '<button class="btn" data-hello-greet>Say hello</button>'),
        ])}</div>`;
    },
  });
  ctx.settings.add({ render: () => setCard('', [setRow('Hello', 'Its page says hello through its host half.', '<button class="btn" data-hello-open>Open Hello</button>')]) });
  ctx.palette.add({ label: 'Hello: open', keywords: 'hello greet', run: () => ctx.go('hello:home') });
  ctx.widgets.draw('board', ({ data }) => `<p>${esc((data && data.text) || 'Nothing yet')}</p>`);
  ctx.listen('click', (ev) => {
    const el = ev.target.closest('button');
    if (!el) return;
    clicks += 1;
    if ('helloGreet' in el.dataset) greet();
    else if ('helloReview' in el.dataset) review();
    else if ('helloTwice' in el.dataset) {
      // Two questions on one click: the second comes while the first is on screen.
      const [first, next] = el.dataset.helloTwice === 'skill' ? [skill, review] : [review, skill];
      first();
      setTimeout(next, 300);
    }
    else if ('helloGrab' in el.dataset) {
      clearInterval(grab);
      // A frame in the page has a window of its own, with a focus() nobody looked after.
      const around = el.dataset.helloGrab === 'around' && document.body.appendChild(document.createElement('iframe'));
      grab = grab ? null : setInterval(around ? () => around.contentWindow.focus() : () => {
        window.focus();
        document.querySelector('[data-hello-greet]')?.focus();
      }, 50);
    }
    else if ('helloSettings' in el.dataset) ctx.go('settings/hello:main');
    else if ('helloOpen' in el.dataset) ctx.go('hello:home/from-card');
    else if (el.dataset.set === 'loud') { loud = el.dataset.val === 'true'; }
    ctx.render();
  });
  ctx.onUnload(() => { greeting = ''; clearInterval(grab); });
}
