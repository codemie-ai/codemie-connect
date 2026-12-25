// Runs in every frame before the frame's own scripts (frame_network.rs): a plugin's frame has no
// peer connections. Connect's own page, the top one, stays as it is.
if (window.top !== window) {
  for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection']) {
    Object.defineProperty(window, name, { value: undefined, writable: false, configurable: false });
  }
}
