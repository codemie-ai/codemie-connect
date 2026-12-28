// Isolation probe on Windows (smoke only): runs in a srcdoc frame inside the probe's frame and says
// what stands there (probe-webview2.js). Anywhere else it does nothing.
import { sendMessage, standing } from './probe-webview2.js';

if (location.href === 'about:srcdoc') {
  sendMessage('srcdoc');
  parent.postMessage({ kind: 'connect-plugin-inner', has: standing() }, '*');
}
