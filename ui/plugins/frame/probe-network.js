// Isolation probe (smoke only): what WebKit does over the network without asking a frame's CSP
// (src-tauri/src/frame_network.rs), each tried towards a port of this computer where the smoke
// listens (commands/smoke_network.rs). The frames try it, where none of it may arrive, and then the
// main window, where all of it must.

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
    link: () => add('link', { rel: 'preconnect', href: at(ports.link) }),
    // Not in the document, so that no listener of the page's takes the click.
    click: () => Object.assign(doc.createElement('a'), { href: at(ports.click), target: '_blank' }).click(),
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
