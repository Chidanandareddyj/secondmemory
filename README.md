# Second Memory

Windows tray widget that remembers visible activity on this device and suggests relevant details as you work. Cloud summaries and Supermemory are optional.

## Everyday recall

Open **Try a recommendation** to run the local matcher against two fictional memories. Compare **Cold email** with **Picnic** to see how the same compose window leads to different results. Try **Birthday** or edit the title and visible text. Dismissing a preview simulates checking that screen six hours later. The preview uses an isolated in-memory database and works while paused. It does not call OpenRouter or Supermemory.

## Supermemory v5 graph

**Supermemory graph** reports accepted uploads, pending work, exclusions and retries. With a saved key, capture enabled and graph sync on, a background worker checks retained episodes independently of the model provider. It skips forgotten, expired, denied, sensitive-looking and very short inputs. It sends the title, app, time, domain, sanitized source URL and up to 1,000 characters of a summary or visible excerpt. This includes eligible history when upgrading. A model outage no longer blocks the queue. Older captures and missing model results can receive a labeled local excerpt. Secret detection is heuristic. Pause or exclude sensitive apps before opening them.

The existing container tag becomes the v5 namespace. Each eligible capture uses a stable `graph:<episode id>` document in memory mode. Older `episode:` documents remain accessible for hybrid search until retention removes them. Queued legacy payloads are rebuilt from the source. The app checks for an existing document before sending so a retry does not normally append duplicates. Use one instance per profile. Upload receipts mean accepted for processing. Supermemory forms facts, links and profiles asynchronously, so uploaded counts and fact counts differ.

On a stable screen the app searches memories and chunks, using the title and up to 400 activity characters. It requests related facts and source documents. Current, relevant results and profile context can go to the configured recommendation model. A high-scoring retrieval can also appear if that model is unavailable. Local recall can surface immediately. Only one card appears for a given moment. Feedback, source validation, current screen checks and cooldowns limit interruptions.

**Turn off graph** suspends sync and search. Capture, model settings and retention are separate. **Hide on device** suppresses the individual result. **Remove graph source** is available for a verified uploaded graph document and deletes that source from Supermemory after confirmation. Local snapshots and legacy documents remain. Retention covers both document ID formats. Existing exclusions are not a remote deletion request.

The meter estimates graph ingestion using five times the previous SuperRAG token rate. It is a local guard, not a billing statement. Search and other provider operations are outside this estimate. See the [v5 reference](https://supermemory.ai/docs/llms.txt) for the provider's current behavior.

## Local recall

After you start capture, the app looks for named projects, decisions, preferences, plans and references. It groups related observations under a topic and keeps the latest detail alongside earlier evidence. Open **Local memories** for the 50 most recent topics. Each card shows the source app, time, title and available web address without query parameters or fragments. **Stored snapshots** shows individual captures.

- Open a project the next day and a recorded next step may appear.
- Look up a birthday cake and see a relevant preference from an earlier note.
- Draft an introduction and see a related project description you can copy. The app never sends a message. Browser inputs and editable areas are excluded, so a blank compose screen or text visible only in an editor may give too little context.

The widget compares stable activity with retained evidence using English phrases, shared words, repeated observations and recency. It skips weak or ambiguous matches. Local suggestions have a five-minute gap and a four-hour gap for the same topic. **Dismiss** hides that topic for 24 hours. **Forget local memory** removes the grouping for its existing observations. Original snapshots and any remote copies remain. New observations can teach the topic again.

Recall runs locally without a key. It indexes retained history in small batches while capture is active. Evidence expires with its source, and current exclusions filter what appears. Configured cloud processing can still send eligible captures under your existing settings. OpenRouter defaults can include paid models when a key is saved without a selected model.

## Run

1. Install Rust (stable MSVC), Visual Studio C++ Build Tools with a Windows SDK, WebView2 and Node 22.12+.
2. Run `npm ci` and then `npm run tauri dev`.
3. Save OpenCode Zen and Supermemory keys during onboarding or in the widget's API keys section. Gemini and OpenRouter are optional. For OpenRouter, save a key, load the model catalog in the Model card, and choose the model to use. Without keys, activity can still accumulate locally for later processing.
4. Start capture only when ready. To build standalone development executables in `src-tauri/target/debug`, run `npm run tauri build -- --debug --no-bundle`.

Consent persists across restarts. Pause stops new capture, cancels background AI work and suspends uploads until resume. It cannot retract requests already sent. Scheduled local reminders continue. New denylist entries affect future captures. They do not delete existing records. The widget's Stored snapshots section lists recent captures with app, window title, time, summary or text excerpt, and local/upload status.

On Windows, API keys and activity content in `%LOCALAPPDATA%\secondmemory\state.db` are protected with user-scoped DPAPI. Opening a legacy database migrates content automatically. This is field-level protection. Timestamps, identifiers, hashes, settings, feedback and cooldown metadata remain readable. OCR can include sensitive information visible on screen. Cloud features send captured text to external services.

## AI memory and learning

Save an OpenRouter key and explicitly choose a model under **Model settings**. Open **AI memory & learning** and use **Test with sample data** to check the model, including while paused. The test sends up to two fictional requests and uses an isolated in-memory database. It records an Atlas project and asks whether that project would help with a cold email.

**Enable AI memory** opts the selected model into additional background requests. Changing to a different model stops this feature unless that model is enabled. The ordinary summary and Supermemory settings remain separate. Pausing stops automatic processing. An in-flight request may already have reached the provider.

The worker samples the latest stable activity at most once every 45 seconds, with a five-minute delay on errors and a limit of 48 automatic attempts per UTC day. This limit excludes manual tests, regular summaries and Supermemory. Each request includes up to 160 title characters, 2,200 text characters, capture time and up to five matching local memory excerpts with topic names and timestamps. No screenshots are attached. Secret filtering is heuristic. Use the denylist or pause before viewing sensitive content.

One model decision can add or refine a topic and suggest one prior source. The app checks the quote against the captured text, ties the result to that capture, labels AI summaries and rechecks the active screen before showing a suggestion. Generated summaries can still be wrong. Check the displayed source. Grouping is by normalized topic name, so similar names can collide. The worker samples current activity and can miss short visits.

**Useful** and **Less like this** adjust a local category score from −2 to +2. At −2, that category stops appearing in local and AI memory suggestions. Scores change ranking and AI confidence thresholds. Dismissal is temporary and does not train the preference. **Reset learning** clears scores. Only category counts persist as preferences, independently of capture retention. The model receives no ratings, and the app never trains model weights or rewrites its own code.

## Browser companion

Load `extension/` unpacked in Chrome or Edge. Point `extension/com.secondmemory.host.json` `path` at `secondmemory-native-host.exe` and `allowed_origins` at the unpacked extension ID, then register:

```
reg add "HKCU\Software\Google\Chrome\NativeMessagingHosts\com.secondmemory.host" /ve /t REG_SZ /d "C:\full\path\com.secondmemory.host.json" /f
reg add "HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.secondmemory.host" /ve /t REG_SZ /d "C:\full\path\com.secondmemory.host.json" /f
```

The native host checks capture status on `127.0.0.1:17331`. Reload the extension and refresh existing tabs after upgrading the host. The companion samples the focused page every two seconds and skips hidden and editable elements. Recognized browsers including Chrome and Edge require the companion for capture so URL exclusions also work when the companion is unavailable. For other browsers or embedded web views, exclude the host executable by name.

## Tests

The test runner detects Visual Studio via vswhere or uses an existing developer prompt. Close other Second Memory instances before running the startup test. It uses an isolated temporary profile and leaves capture off.

```
src-tauri\run-tests.bat
npm run test:extension
npm run test:popup
npm run tauri build -- --debug --no-bundle
.\src-tauri\smoke-test.ps1
.\src-tauri\popup-smoke-test.ps1 -Scenario close
.\src-tauri\popup-smoke-test.ps1 -Scenario timeout
.\src-tauri\popup-smoke-test.ps1 -Scenario copy
```

The popup smoke tests use isolated app and Edge profiles, synthetic browser frames, and Python 3 for isolated SQLite checks. They verify full wrapped text, close, timeout and copy auto-hide while the app stays responsive.

The Rust tests replay synthetic screens across restarts, including changed decisions, email outreach, unrelated activities, completion, dismissal and forgetting. These examples check the rules and do not estimate real-world accuracy.

Free Zen models rotate and may train on prompts. The Zen filter excludes NVIDIA `nemotron-*` ids. OpenRouter pricing and provider policies apply to cloud summaries and recommendations. The Supermemory meter pauses ingestion at the configured limit. Retrieval continues.
