// Frontend check: a warm popup refreshes when Rust emits "shown", even if the
// webview never fires visibilitychange and the document stays hidden.
const { chromium } = require('playwright-core');
const widget = (o = {}) => ({
  consented: true, capturing: true, last_error: '', sm_usage_ratio: 0, suggestion: null, reminders: [], pending_contracts: [],
  denylist: [], now_app: 'chrome.exe', now_title: 'Weekly board', last_capture_at: '2026-12-24T01:00:00Z', capture_note: '',
  episodes_stored: 48, retrieved_count: 0, recall: null, ...o,
});
const src = { episode_id: 'a1', at: '2026-12-22T09:10:00Z', app: 'chrome.exe', title: 'Project Atlas notes', url: 'https://wiki.harbor.test/atlas', detail: 'Project Atlas helps clinics automate patient intake.', overview: true };
const recall = { memory: { id: 'atlas', name: 'Atlas', kind: 'Project', observations: 3, insight: null, sources: [src] }, reason: 'You saved notes about Atlas on this site 2 days ago.', ai: false };

(async () => {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome' });
  const p = await b.newPage({ viewport: { width: 510, height: 180 } });
  await p.addInitScript(() => {
    window.__widget = null;
    window.__calls = 0;
    window.__handlers = {};
    let next = 1;
    window.__TAURI_INTERNALS__ = {
      invoke: async (cmd, args) => {
        if (cmd === 'widget_state') { window.__calls++; return window.__widget; }
        if (cmd === 'plugin:event|listen') { window.__listeners = (window.__listeners || []).concat({ event: args.event, handler: args.handler }); return 1; }
        if (cmd === 'intelligence_status') return { enabled: false, learning: {}, graph: {} };
        return null;
      },
      transformCallback: (cb) => { const id = next++; window.__handlers[id] = cb; return id; },
      unregisterCallback: () => {},
      runCallback: (id, data) => window.__handlers[id] && window.__handlers[id](data),
      metadata: { currentWindow: { label: 'popup' }, currentWebview: { label: 'popup' } },
    };
    window.__TAURI_EVENT_PLUGIN_INTERNALS__ = { unregisterListener: () => {} };
    // Simulate a webview that reports the page as hidden and never fires visibilitychange.
    Object.defineProperty(document, 'hidden', { get: () => true });
    Object.defineProperty(document, 'visibilityState', { get: () => 'hidden' });
  });
  await p.addInitScript((w) => { window.__widget = w; }, widget());
  await p.goto('http://localhost:4329/?view=popup');
  await p.waitForTimeout(1200);
  const listeners = await p.evaluate(() => (window.__listeners || []).map((l) => l.event));
  const before = await p.evaluate(() => document.body.innerText);
  // A new card arrives while the popup is hidden.
  await p.evaluate((w) => { window.__widget = w; }, widget({ recall }));
  await p.waitForTimeout(3500); // hidden views do not poll, so the old state stays
  const stale = await p.evaluate(() => document.body.innerText);
  // Rust shows the popup and emits "shown".
  await p.evaluate(() => {
    for (const l of window.__listeners || []) if (l.event === 'shown') window.__TAURI_INTERNALS__.runCallback(l.handler, { event: 'shown', id: 1, payload: null });
  });
  await p.waitForTimeout(800);
  const after = await p.evaluate(() => document.body.innerText);
  console.log('listeners:', JSON.stringify(listeners));
  console.log('before card:', JSON.stringify(before.trim().slice(0, 80)));
  console.log('hidden, card arrived, no event:', JSON.stringify(stale.trim().slice(0, 80)), 'has Atlas:', stale.includes('Atlas'));
  console.log('after shown event:', JSON.stringify(after.trim().slice(0, 120)), 'has Atlas:', after.includes('Atlas'));
  const ok = listeners.includes('shown') && !stale.includes('Atlas') && after.includes('Atlas');
  console.log(ok ? 'PASS' : 'FAIL');
  await b.close();
  process.exit(ok ? 0 : 1);
})();
