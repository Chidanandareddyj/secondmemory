# Second Memory

A Windows tray app that remembers visible activity in the apps and pages you use, and shows one short note when something you saw earlier could help with what you are doing now.

**It needs two keys to show notes:** one for an AI model and one for [Supermemory](https://supermemory.ai). Without them it only saves activity on this device. There is no installer yet, so you build it from source.

## How it works

1. **Capture.** After you consent, the app reads visible text in the foreground app or browser page, using local OCR when a page exposes too little text. Unidentified, private, protected and excluded pages are skipped.
2. **Extract.** Related activity is grouped and cleaned of repeated text and recognized secrets. Your AI model turns it into a summary, facts and tasks. Each fact and task must quote the captured text.
3. **Store.** The structured memories go to a Supermemory collection created for this app.
4. **Recall.** When the screen settles, the app searches that collection with a processed description of your activity. Your model decides whether one result is worth showing. Weak or repeated matches stay silent.

Tasks come only from requests and commitments in visible email and messages. The app does not connect to your accounts. Mark a task **Done**, **Snooze** it, or say it is **Not mine**. Dismissing its note leaves it open.

When a service is unavailable, permitted activity is still saved and waits for processing. Notes and task reminders stop until the service returns. There is no local fallback for recall.

## What leaves your computer

| Destination | What it receives |
| --- | --- |
| Your AI model | Cleaned text from captured activity, processed descriptions of what you are doing, matching memories and tasks |
| Supermemory | Structured memories (summary, facts, inferred intent, tasks) and search descriptions |

- Saving a model key is enough to start sending cleaned text to that model while capture is on. Turning off Supermemory does not stop this. Pause capture to stop it.
- Screenshots are not sent.
- Secret detection is heuristic, and OCR can pick up passwords or codes visible on screen. Pause or exclude an app before viewing sensitive content.
- Free model endpoints may train on submitted text. Paid models can incur charges.

**Pause** stops capture, AI processing, uploads, notes and task reminders. It cannot retract requests already sent.

## How long data is kept

Captured activity is deleted 90 days after it was captured. The app checks at startup and every hour, including while paused.

- The matching Supermemory document is deleted first. If that fails, the local copy stays until a later check succeeds.
- If no Supermemory key is saved, only the local copy is deleted. Documents already in Supermemory stay there.
- Extracted tasks stay in the task list after their source expires.
- History captured before the current memory collection was created is kept. It appears in Archive and is never uploaded into that collection.

Excluding an app affects future captures only. **Hide on device** hides a suggestion and leaves its cloud document. **Delete cloud document** removes the source from Supermemory after you confirm.

On Windows, API keys and activity content in `%LOCALAPPDATA%\secondmemory\state.db` are protected with user-scoped DPAPI. This is field-level protection. Timestamps, identifiers, hashes, settings, feedback and cooldown metadata remain readable.

## Run

1. Install Rust (stable MSVC), Visual Studio C++ Build Tools with a Windows SDK, WebView2 and Node 22.12+.
2. Run `npm ci` and then `npm run tauri dev`.
3. Save a Supermemory key and one model key during onboarding or in Settings.
4. Start capture when ready.

To build standalone development executables in `src-tauri/target/debug`, run `npm run tauri build -- --debug --no-bundle`.

### Model options

- **OpenAI-compatible model.** Enter the full chat completions URL, model ID and key in Settings. While it is configured, no other model provider is used.
- **OpenRouter, OpenCode Zen or Gemini.** Save a key. With several keys, the app can fall back from one provider to another. OpenRouter uses its default models, which can be paid, unless you choose one.

### Limits

- Recall is limited to 300 model decisions per UTC day.
- Extraction has no daily limit, so check your provider's own spending controls.
- Supermemory uploads stop at an estimated 5 USD per month. This is a local estimate, not a billing statement, and does not include searches.

## Browser companion (optional)

Chrome and Edge work without the extension. For other recognized browsers, the app captures pages only through the companion.

Load `extension/` unpacked. Point `extension/com.secondmemory.host.json` `path` at `secondmemory-native-host.exe` and `allowed_origins` at the unpacked extension ID, then register:

```
reg add "HKCU\Software\Google\Chrome\NativeMessagingHosts\com.secondmemory.host" /ve /t REG_SZ /d "C:\full\path\com.secondmemory.host.json" /f
reg add "HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.secondmemory.host" /ve /t REG_SZ /d "C:\full\path\com.secondmemory.host.json" /f
```

The native host checks capture status on `127.0.0.1:17331`. Reload the extension and refresh existing tabs after upgrading the host. The companion skips hidden and editable elements.

## Tests

```
src-tauri\run-tests.bat
npm run build
npm run test:extension
npm run test:popup
node --test tests/recall/scorer.test.mjs tests/recall/contract.test.mjs
```

The test runner detects Visual Studio via vswhere or uses an existing developer prompt. See [recall verification](docs/recall-verification.md) for the replay scenarios and the manual Windows checklist. The replays use synthetic screens and do not measure real-world accuracy.

`src-tauri/popup-smoke-test.ps1` still expects the retired local recall and needs updating before use.
