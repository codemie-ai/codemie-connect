// Files of the fake CodeMie: what is uploaded, what answers bring, and chats as documents.
import { crc32, deflateSync } from 'node:zlib';
import { Reply, refuse } from './http.mjs';

const TYPES = {
  txt: 'text/plain', md: 'text/markdown', csv: 'text/csv', json: 'application/json', html: 'text/html', js: 'text/javascript',
  pdf: 'application/pdf', png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', svg: 'image/svg+xml',
  docx: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
};
const BYTES = 'application/octet-stream';
const MOST = 20;
const LARGEST = 100 * 1024 * 1024;
/** The owner of what all may read, unlike the files of a person. */
export const EVERYBODY = 'icons';

const typeOf = (name) => TYPES[name.split('.').pop().toLowerCase()] ?? BYTES;

/** A file's name for the server: its type, its owner and its name, each with its length before it. */
const token = (type, owner, name) => Buffer.from([type, owner, name].map((t) => `${[...t].length}~${t}`).join('')).toString('base64');

function untoken(text) {
  let rest = [...Buffer.from(text, 'base64').toString()];
  const parts = [];
  while (rest.length && parts.length < 3) {
    const [, length] = /^(\d+)~/.exec(rest.join('')) ?? [];
    if (!length) break;
    const from = length.length + 1;
    parts.push(rest.slice(from, from + +length).join(''));
    rest = rest.slice(from + +length);
  }
  if (parts.length < 3) throw refuse(400, 'This names no file');
  return parts;
}

/** A second file of the same owner with the same name takes the place of the first. */
export function save(w, owner, name, bytes) {
  w.files.set(`${owner}/${name}`, bytes);
  return token(typeOf(name), owner, name);
}

/** The files of a form: names and bytes. */
function parts(type, body) {
  const mark = Buffer.from(`--${/boundary="?([^";]+)/.exec(type ?? '')?.[1]}`);
  const found = [];
  for (let at = body.indexOf(mark); at >= 0;) {
    const next = body.indexOf(mark, at + mark.length);
    const head = body.indexOf('\r\n\r\n', at);
    if (next < 0 || head < 0) break;
    const [, field, name] = /name="([^"]*)"; filename="([^"]*)"/.exec(body.subarray(at, head).toString()) ?? [];
    if (field === 'files') found.push({ name, bytes: Buffer.from(body.subarray(head + 4, next - 2)) });
    at = next;
  }
  return found;
}

export function upload(w, { me, req, raw }) {
  const files = parts(req.headers['content-type'], raw);
  if (!files.length) throw refuse(400, 'No files', 'The form has no file.');
  if (files.length > MOST) throw refuse(422, `Too many files, ${MOST} are the most`);
  const fits = (f) => f.bytes.length <= LARGEST;
  const failed = files.filter((f) => !fits(f)).map((f) => ({ filename: f.name, error: 'The file is too large.' }));
  return {
    files: files.filter(fits).map((f) => ({ file_url: save(w, me.id, f.name, f.bytes) })),
    failed_files: failed.length ? failed : null,
  };
}

const quoted = (name) => {
  const plain = name.replace(/[^\x20-\x7e]/g, '').replaceAll('"', '\\"').replaceAll(';', '_').trim();
  return `filename="${plain || 'download'}"; filename*=UTF-8''${encodeURIComponent(name)}`;
};

export function download(w, { me, params }) {
  const [type, owner, name] = untoken(params[0]);
  const bytes = w.files.get(`${owner}/${name}`);
  // Somebody else's file is as good as none.
  if (!bytes || ![me.id, EVERYBODY].includes(owner)) throw refuse(404, 'There is no such file');
  const shown = name.replace(/^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}_/i, '').split('/').pop();
  const inline = type.startsWith('image/') && type !== 'image/svg+xml' || type === 'application/pdf';
  const kept = inline || ['text/html', 'image/svg+xml'].includes(type) ? type : type === 'text/javascript' ? 'text/plain' : BYTES;
  return new Reply(200, bytes, {
    'content-type': kept,
    'content-disposition': `${inline ? 'inline' : 'attachment'}; ${quoted(shown)}`,
  });
}

/** A diagram as a picture, which stays among the user's files. The lines of a real one begin with its kind. */
export function diagram(w, { me, q, body }) {
  if (!w.draws) throw refuse(503, 'No diagrams here', 'Nothing draws them on this server.');
  if (q.get('content_type') !== 'png' || q.get('response_type') !== 'raw') throw refuse(422, 'Another kind than this one makes', []);
  if (typeof body?.code !== 'string') throw refuse(422, 'code: a text', []);
  if (!/^\s*(graph|flowchart|sequenceDiagram|gantt|pie)\b/.test(body.code)) throw refuse(400, 'This is no diagram', 'Its first line says no kind.');
  const bytes = picture(320, 180);
  save(w, me.id, `diagram-${crc32(Buffer.from(body.code))}.png`, bytes);
  return new Reply(200, bytes, { 'content-type': 'image/png' });
}

// ------------------------------------------------------------------ made here

function chunk(name, data) {
  const body = Buffer.concat([Buffer.from(name), data]);
  const [length, sum] = [Buffer.alloc(4), Buffer.alloc(4)];
  length.writeUInt32BE(data.length);
  sum.writeUInt32BE(crc32(body));
  return Buffer.concat([length, body, sum]);
}

/** A picture of a tide: blue below the curve. */
export function picture(width = 480, height = 200) {
  const rows = Buffer.alloc(height * (width * 3 + 1));
  for (let y = 0; y < height; y++) {
    for (let x = 0; x < width; x++) {
      const water = y > height / 2 + Math.sin((x / width) * 4 * Math.PI) * height * 0.3;
      rows.set(water ? [40, 110, 180] : [225, 236, 245], y * (width * 3 + 1) + 1 + x * 3);
    }
  }
  const head = Buffer.alloc(13);
  head.writeUInt32BE(width, 0);
  head.writeUInt32BE(height, 4);
  head.set([8, 2, 0, 0, 0], 8);
  const mark = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  return Buffer.concat([mark, chunk('IHDR', head), chunk('IDAT', deflateSync(rows)), chunk('IEND', Buffer.alloc(0))]);
}

/** One page with the first lines, plain letters only. */
function pdf(lines) {
  const plain = lines.slice(0, 50).map((l) => l.replace(/[^\x20-\x7e]/g, '?').slice(0, 95).replace(/[\\()]/g, '\\$&'));
  const text = `BT /F1 10 Tf 40 800 Td 14 TL ${plain.map((l) => `(${l}) Tj T*`).join('\n')} ET`;
  const things = [
    '<</Type/Catalog/Pages 2 0 R>>', '<</Type/Pages/Kids[3 0 R]/Count 1>>',
    '<</Type/Page/Parent 2 0 R/MediaBox[0 0 595 842]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>',
    `<</Length ${text.length}>>stream\n${text}\nendstream`, '<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>',
  ];
  let out = '%PDF-1.4\n';
  const places = things.map((thing, i) => {
    const at = out.length;
    out += `${i + 1} 0 obj\n${thing}\nendobj\n`;
    return `${String(at).padStart(10, '0')} 00000 n \n`;
  });
  return Buffer.from(`${out}xref\n0 6\n0000000000 65535 f \n${places.join('')}trailer<</Size 6/Root 1 0 R>>\nstartxref\n${out.length}\n%%EOF`);
}

/** A zip that packs nothing tighter. */
function zip(files) {
  const [bodies, list] = [[], []];
  let at = 0;
  for (const [name, text] of Object.entries(files)) {
    const data = Buffer.from(text);
    const same = Buffer.alloc(26);
    same.writeUInt16LE(20, 0);
    same.writeUInt32LE(crc32(data), 10);
    same.writeUInt32LE(data.length, 14);
    same.writeUInt32LE(data.length, 18);
    same.writeUInt16LE(name.length, 22);
    const rest = Buffer.alloc(14);
    rest.writeUInt32LE(at, 10);
    bodies.push(Buffer.from('PK\x03\x04'), same, Buffer.from(name), data);
    list.push(Buffer.from('PK\x01\x02\x14\x00'), same, rest, Buffer.from(name));
    at += 30 + name.length + data.length;
  }
  const end = Buffer.alloc(18);
  end.writeUInt16LE(list.length / 4, 4);
  end.writeUInt16LE(list.length / 4, 6);
  end.writeUInt32LE(Buffer.concat(list).length, 8);
  end.writeUInt32LE(at, 12);
  return Buffer.concat([...bodies, ...list, Buffer.from('PK\x05\x06'), end]);
}

const escaped = (text) => text.replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;');

function docx(lines) {
  const [office, word] = ['http://schemas.openxmlformats.org', 'application/vnd.openxmlformats-officedocument.wordprocessingml'];
  const text = lines.map((l) => `<w:p><w:r><w:t xml:space="preserve">${escaped(l)}</w:t></w:r></w:p>`).join('');
  return zip({
    '[Content_Types].xml': `<Types xmlns="${office}/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="${word}.document.main+xml"/></Types>`,
    '_rels/.rels': `<Relationships xmlns="${office}/package/2006/relationships"><Relationship Id="r1" Type="${office}/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>`,
    'word/document.xml': `<w:document xmlns:w="${office}/wordprocessingml/2006/main"><w:body>${text}</w:body></w:document>`,
  });
}

/** `entries` of a chat as a document to save. */
export function exported(format, name, entries, refused) {
  const make = {
    json: () => Buffer.from(JSON.stringify({ history: entries })),
    pdf: () => pdf(lines),
    docx: () => docx(lines),
  }[format];
  if (!make) throw refused;
  const lines = entries.flatMap((e) => [`${e.role}:`, ...(e.message ?? '').split('\n'), '']);
  return new Reply(200, make(), { 'content-type': typeOf(`x.${format}`), 'content-disposition': `attachment; filename=${name}.${format}` });
}
