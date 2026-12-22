const HOST = "com.secondmemory.host";
let port;
const pending = [];

function exchange(message) {
  if (!port) {
    port = chrome.runtime.connectNative(HOST);
    port.onMessage.addListener(reply => pending.shift()?.(reply.session));
    port.onDisconnect.addListener(() => {
      if (chrome.runtime.lastError) console.warn(chrome.runtime.lastError.message);
      port = null;
      pending.splice(0).forEach(resolve => resolve(false));
    });
  }
  return new Promise(resolve => {
    port.postMessage(message);
    pending.push(resolve);
  });
}

async function forward(msg, sender) {
  if (!sender.tab?.active || sender.frameId !== 0) return false;
  const win = await chrome.windows.get(sender.tab.windowId);
  if (!win.focused) return false;
  if (msg.type === "status") return exchange({});
  if (msg.type === "frame" && msg.payload.url === sender.url) {
    return (await exchange({...msg.payload, session: msg.session})) === msg.session;
  }
  return false;
}

chrome.runtime.onMessage.addListener((msg, sender, reply) => {
  forward(msg, sender).then(reply, () => reply(false));
  return true;
});
