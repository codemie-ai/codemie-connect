// The icons of the fake CodeMie's assistants: some are files of the server, others lie on sites of
// their authors, which one more server plays.
import { createServer } from 'node:http';
import { EVERYBODY, picture, save } from './files.mjs';

/** The names of the sites, as the authors wrote them. */
export const SITES = ['icons.harbor.example', 'go.harbor.example'];

/** The server writes the host it has behind its proxy. */
const file = (token) => `http://backend.internal:8080/v1/files/${token}`;

/** Gives the assistants of a server their icons. Those that aren't named here have none. */
export function hang(w) {
  const at = {
    'tide-desk': file(save(w, EVERYBODY, 'tide.png', picture(96, 96))),
    'harbor-office': 'https://icons.harbor.example/office.svg?size=96',
    'berth-clerk': 'https://go.harbor.example/berth',
    // It was deleted, and this one is in somebody's own network.
    'notice-board': file(Buffer.from('9~image/png5~icons8~gone.png').toString('base64')),
    'pilot-line': 'https://printer.local/pilot.png',
  };
  for (const [id, icon_url] of Object.entries(at)) Object.assign(w.assistants.get(id), { icon_url });
}

const OFFICE = `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 96"><rect width="96" height="96" rx="20" fill="#14532d"/><path d="M20 70h56L48 24z" fill="#fff"/></svg>`;

/** Plays the sites, on this computer only. `log` has all that each request said. */
export async function startSites() {
  const log = [];
  const pages = {
    'icons.harbor.example/office.svg': [200, { 'content-type': 'image/svg+xml' }, OFFICE],
    'icons.harbor.example/berth.png': [200, { 'content-type': 'image/png' }, picture(96, 96)],
    'go.harbor.example/berth': [302, { location: 'https://icons.harbor.example/berth.png' }, ''],
  };
  const server = createServer((req, res) => {
    log.push({ method: req.method, url: req.url, headers: req.headers });
    const [status, headers, body] = pages[`${req.headers.host}${req.url.split('?')[0]}`] ?? [404, {}, ''];
    res.writeHead(status, headers).end(body);
  });
  await new Promise((done, fail) => server.once('error', fail).listen(0, '127.0.0.1', done));
  return { port: server.address().port, log, close: () => new Promise((done) => { server.close(done); server.closeAllConnections(); }) };
}
