let last = "", busy = false;

async function sample() {
  if (!eligible(document)) { last = ""; return; }
  if (busy) return;
  busy = true;
  try {
    const session = await chrome.runtime.sendMessage({type: "status"});
    if (!session || !eligible(document)) { last = ""; return; }
    const payload = extract(document);
    if (!payload) return;
    const key = JSON.stringify([session, payload]);
    if (key !== last && await chrome.runtime.sendMessage({type: "frame", session, payload})) last = key;
  } catch {
    last = "";
  } finally {
    busy = false;
  }
}

sample();
setInterval(sample, 2000);
addEventListener("focus", sample);
document.addEventListener("visibilitychange", sample);
