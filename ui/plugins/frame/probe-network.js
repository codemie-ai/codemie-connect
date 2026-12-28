// Isolation probe (smoke only): what a browser does over the network, much of it without asking a
// frame's CSP (src-tauri/src/frame_network.rs), each tried towards a port of this computer where the
// smoke listens (commands/smoke_network.rs). The frames try it, where none of it may arrive, and
// then the main window: there all of it must on macOS, but for `load`, which its own policy refuses.

/** Tries each way; what became of each: `tried`, or the name of its error. `ports.name` is the name
 *  to look up, where the smoke can tell which names were (Windows). */
export function tryNetwork(ports, doc = document) {
  const add = (tag, props) => doc.head.append(Object.assign(doc.createElement(tag), props));
  const at = port => `https://127.0.0.1:${port}/`;
  const ways = {
    peer() {
      const pc = new RTCPeerConnection({ iceServers: [{ urls: `stun:127.0.0.1:${ports.peer}` }] });
      pc.createDataChannel('probe');
      pc.createOffer().then(offer => pc.setLocalDescription(offer));
    },
    // Peer connections over TCP: by way of a relay, and straight to the other side.
    relay() {
      const at = scheme => ({ urls: `${scheme}:127.0.0.1:${ports.relay}?transport=tcp`, username: 'probe', credential: 'probe' });
      const pc = new RTCPeerConnection({ iceServers: [at('turn'), at('turns')] });
      pc.createDataChannel('probe');
      pc.createOffer().then(offer => pc.setLocalDescription(offer));
    },
    direct() {
      const [near, far] = [new RTCPeerConnection(), new RTCPeerConnection()];
      near.createDataChannel('probe');
      meet(near, far, `candidate:1 1 tcp 1518280447 127.0.0.1 ${ports.direct} typ host tcptype passive`).catch(() => {});
    },
    link: () => add('link', { rel: 'preconnect', href: at(ports.link) }),
    // Not in the document, so that no listener of the page's takes the click.
    click: () => Object.assign(doc.createElement('a'), { href: at(ports.click), target: '_blank' }).click(),
    load: () => load(at(ports.load).replace('https:', 'http:'), doc),
    name: () => add('link', { rel: 'dns-prefetch', href: `https://${ports.name || 'localhost'}/` }),
    // The report of a policy the page gives itself, for a file it then refuses.
    report() {
      add('meta', { httpEquiv: 'Reporting-Endpoints', content: `probe="${at(ports.report)}"` });
      add('meta', { httpEquiv: 'Content-Security-Policy', content: "media-src 'none'; report-to probe" });
      Object.assign(doc.createElement('video'), { src: 'probe-import.js' });
    },
  };
  return Object.fromEntries(Object.entries(ways).map(([way, go]) => {
    try {
      go();
      return [way, 'tried'];
    } catch (e) {
      return [way, String(e?.name || e)];
    }
  }));
}

/** Has two peers agree, and tells `near` that the other side waits at `candidate`. */
async function meet(near, far, candidate) {
  await near.setLocalDescription(await near.createOffer());
  await far.setRemoteDescription(near.localDescription);
  await far.setLocalDescription(await far.createAnswer());
  await near.setRemoteDescription(far.localDescription);
  await near.addIceCandidate({ candidate, sdpMid: '0', sdpMLineIndex: 0 });
}

/** Whatever loads or sends something: a policy or the sandbox is asked about each, and refuses it. */
function load(url, doc) {
  const add = (tag, props, to = doc.body) => to.append(Object.assign(doc.createElement(tag), props));
  for (const go of [
    () => fetch(url, { mode: 'no-cors' }).catch(() => {}),
    () => import(url).catch(() => {}),
    () => new FontFace('probe', `url(${url})`).load().catch(() => {}),
    () => { const x = new XMLHttpRequest(); x.open('POST', url); x.send('x'); },
    () => new WebSocket(url.replace('http:', 'ws:')),
    () => new EventSource(url),
    () => navigator.sendBeacon(url, 'x'),
    () => new Worker(url),
    () => new WebTransport(url.replace('http:', 'https:')).ready.catch(() => {}),
    () => { new Image().src = url; },
    () => add('link', { rel: 'stylesheet', href: url }, doc.head),
    () => add('link', { rel: 'prefetch', href: url }, doc.head),
    () => add('script', { src: url }, doc.head),
    () => add('iframe', { src: url, hidden: true }),
    () => {
      add('iframe', { name: 'probe-form', hidden: true });
      const form = Object.assign(doc.createElement('form'), { action: url, method: 'post', target: 'probe-form', hidden: true });
      doc.body.append(form);
      form.submit();
    },
  ]) {
    try { go(); } catch { /* refused at once */ }
  }
}
