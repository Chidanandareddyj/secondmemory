// Frontend check: a warm popup refreshes when Rust emits "shown", even if the
// webview never fires visibilitychange and the document stays hidden.
const { chromium } = require('playwright-core');
const { existsSync } = require('node:fs');
const { join } = require('node:path');

const browserPath = [
  process.env.CHROME_PATH,
  process.env.EDGE_PATH,
  process.env.ProgramFiles && join(process.env.ProgramFiles, 'Google', 'Chrome', 'Application', 'chrome.exe'),
  process.env['ProgramFiles(x86)'] && join(process.env['ProgramFiles(x86)'], 'Microsoft', 'Edge', 'Application', 'msedge.exe'),
  process.env.LOCALAPPDATA && join(process.env.LOCALAPPDATA, 'Google', 'Chrome', 'Application', 'chrome.exe'),
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
  '/usr/bin/chromium-browser',
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
].find((candidate) => candidate && existsSync(candidate));
if (!browserPath) throw new Error('Set CHROME_PATH to a local Chrome, Chromium or Edge executable.');
const testUrl = process.env.SECONDMEMORY_TEST_URL || 'http://127.0.0.1:4329/?view=popup';

const widget = (o = {}) => ({
  consented: true, capturing: true, offline: false, last_error: '', sm_usage_ratio: 0, suggestion: null, reminders: [], pending_contracts: [],
  denylist: [], now_app: 'chrome.exe', now_title: 'Weekly board', last_capture_at: '2026-12-24T01:00:00Z', capture_note: '',
  episodes_stored: 48, retrieved_count: 0, recall: null, ...o,
});
const suggestion = { text: 'Project Atlas used the intake retry workflow that applies to this draft.', why_now: 'This matches the current draft.', memory_id: 'atlas-cloud', judged: true };

(async () => {
  const b = await chromium.launch({ executablePath: browserPath, headless: true });
  // A fresh browser context plus synthetic Tauri responses isolates this from app and user data.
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
  await p.goto(testUrl, { waitUntil: 'domcontentloaded' });
  await p.waitForFunction(() => (window.__listeners || []).some((listener) => listener.event === 'shown'));
  const listeners = await p.evaluate(() => (window.__listeners || []).map((l) => l.event));
  const before = await p.evaluate(() => document.body.innerText);
  // A new card arrives while the popup is hidden.
  await p.evaluate((w) => { window.__widget = w; }, widget({ suggestion }));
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
