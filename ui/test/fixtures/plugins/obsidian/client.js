// Minimal synthetic Knowledge (`obsidian`) client stub for Connect's browser E2E checks.
export function apply(ctx) {
  const { esc } = ctx.ui;
  ctx.activities.add({
    id: 'knowledge',
    label: 'Knowledge',
    render() {
      const route = ctx.where().route || '';
      return `<div class="obsidian-stub"><h1>Knowledge</h1><p class="set-sub">Route: <code id="kn-route">${esc(route)}</code></p></div>`;
    },
  });
}
