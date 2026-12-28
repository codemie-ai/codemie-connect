// The host half of the plugin made for pictures: rows for a table, a widget, and a place where its
// page says which keys it heard (ui/plugins/windows-smoke.js reads them from the calls).
export function apply(ctx) {
  ctx.command('rows', () => [
    { name: 'Harbour survey', owner: 'Mira Holt', state: 'ok', count: 128 },
    { name: 'Опис вантажу', owner: 'Олена Гай', state: 'warn', count: 7 },
    { name: 'Λίστα ελέγχου', owner: 'Νίκος Ρ.', state: 'acc', count: 42 },
    { name: '港の点検 🛟', owner: 'Noor Vance', state: '', count: 1024 },
  ]);
  ctx.command('heard', () => null);
  ctx.widgets.provide('numbers', () => ({ title: 'Showcase', text: '128 surveys, 7 to look at' }));
}
