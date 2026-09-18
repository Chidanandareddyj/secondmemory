const HOST = "com.secondmemory.host";
let port = null;

function connect() {
  try {
    port = chrome.runtime.connectNative(HOST);
    port.onDisconnect.addListener(() => {
      port = null;
    });
  } catch (_) {
    port = null;
  }
}

connect();

chrome.runtime.onMessage.addListener((msg) => {
  if (msg && msg.type === "frame" && msg.payload) {
    if (!port) connect();
    try {
      port?.postMessage(msg.payload);
    } catch (_) {
      port = null;
    }
  }
});
