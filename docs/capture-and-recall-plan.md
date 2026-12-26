# Second Memory capture and recall

Second Memory should remember what you did across Windows apps and bring back a useful detail when it could change your next action. A reminder should help even when you are reading or clicking and have nothing to paste.

## In scope

- Capture visible content in Chrome and other permitted apps without requiring a browser extension. Improve OCR when text is missing or garbled.
- Skip unidentified, private, protected and excluded browser pages entirely. Do not retain their content locally or send it to either provider.
- Keep three linked levels of memory with supporting evidence.
- Retire the local graph and recommendation engine entirely. Preserve existing data.
- Check meaningful actions such as typing, clicking and returning to a page. Show a reminder only when it adds useful context, such as a forgotten decision or unfinished task. A related topic alone is insufficient.
- Identify unfinished requests and to-dos only from email and messages visible on screen in permitted apps. Connect no accounts or inboxes. Remind the user while there is still time to act on a deadline.
- Add OpenAI-compatible model settings for the API key, model ID and chat completions URL.
- Investigate the two reported instances and ensure only one copy handles capture and reminders.
- Keep the Nimbus design and let the user keep working without the popup taking focus.

## What a memory contains

- **Observation.** Record what appeared on screen and where. A visible Supermemory documentation page shows what was open.
- **Activity.** Group related observations into a task, such as comparing search options for Second Memory.
- **Understanding.** Extract decisions, preferences, intentions and unfinished tasks. Link them to evidence and label inferences. Reading a migration guide might suggest interest in switching. It does not establish a decision to switch.

## Cloud processing and storage

- Start a fresh Supermemory collection when the new pipeline first runs. Preserve previous local and cloud data. Only new activity can enter processing, search or reminders.
- Keep the cutoff across restarts. Exclude old queued uploads, [historical backfill](../src-tauri/src/pipeline.rs#L212) and [pending summaries](../src-tauri/src/pipeline.rs#L545). Verify with an old pending record and a new record on the same topic, including after reconnecting.
- Keep original observations on the device. Remove duplicates, sensitive content and interface noise locally before sending batches of cleaned text to the configured cloud AI provider.
- Send only structured memories to Supermemory. If summarization fails, queue the work locally and retry. Never substitute raw captures.
- Apply the same boundary to searches. Use a processed description of the current task and skip the search if none is available.

## Recall and offline behavior

- Supermemory stores and retrieves structured memories. The AI reviews the results against the current task and decides whether to show one useful reminder. The app suppresses repeats.
- For unfinished work, weigh the deadline, urgency, estimated effort and current activity. Prefer a relevant moment or a natural pause. A reminder can interrupt unrelated work when waiting could leave too little time to act.
- When offline, keep capturing permitted activity locally and queue processing. Pause reminders until services return. Do not run the retired engine as a fallback or for comparison.

## Recall test cases

| Situation | Expected behavior |
| --- | --- |
| Applying for a job | Recall a project that used the required stack. |
| Seeing a familiar coding error | Surface the dependency change that fixed it last time. |
| Researching a product again | Recall why the subscription cost ruled it out. |
| Returning to unfinished work | Recall where the investigation into duplicate app instances stopped. |
| Reading documentation | Recall a prior decision about API limits that applies here. |
| Opening a familiar site or switching unrelated apps | Stay silent when there is no useful reminder. |
| Reading an email or chat requesting a change by Friday | Recognize the request and surface it with time left to act. |
| Working elsewhere on Thursday with a substantial Friday task still pending | Remind the user even if they never reopen the message or project. |

## Automatic task tracking and corrections

- Use strong evidence to create, update, complete or cancel a task automatically. Apply a revised deadline only when it clearly refers to the same request. Keep uncertain details open.
- Create reminders for requests clearly directed to the user or commitments they make. Skip requests assigned to someone else and ambiguous group messages.
- For a request to send a build, a draft shows progress. A matching sent message with the build is evidence of completion. If the user finishes elsewhere, let them mark it done.
- Offer Done, Snooze and Not mine. Dismissing a popup leaves the task open. Let the user correct a deadline or reopen a mistaken completion. Reprocessing the same evidence must preserve manual corrections.

## Proposed reminder flow

1. A visible email asks for a build by Friday. After local filtering, the configured model extracts the request, owner, deadline and supporting evidence. Save the structured memory to Supermemory.
2. Keep task status, manual corrections and the next check time in SQLite. Recheck on relevant activity or when the next check is due. The [current search](../src-tauri/src/pipeline.rs#L624) skips unchanged screens, so time alone needs to trigger a check.
3. Send both types of reminder through one decision before showing a card. Recheck task status immediately before display. If the user marked the task done while the AI was responding, discard the result.
4. After reconnecting, process new evidence and reassess pending work before showing reminders. Skip stale alerts.

## Proposed implementation sequence

### 1. Reproduce duplicate launches and isolate old records

Trace process IDs, launch source, worker starts and card IDs without logging screen text. Distinguish two app processes from WebView helpers, two notification paths or duplicated workers. Acquire a per-user instance guard before [opening app state](../src-tauri/src/lib.rs#L183). Preserve tray hiding, sign-out and shutdown.

Use an additive SQLite migration. Record a persistent collection ID and tag new observations, queue entries, tasks and reminder decisions with it. Leave historical rows intact and exclude untagged records from every worker, including old scheduled alerts. Keep [history in the panel](../src/views/Panel.tsx#L823) readable separately. Confirm destructive actions.

**Verify** by launching twice concurrently, reopening from the tray and restarting with pending historical records. Expect one capture loop, one tray icon, no historical uploads or reminders and unchanged history.

### 2. Prove extension-free capture on Windows

Replace the [browser-only early return](../src-tauri/src/pipeline.rs#L239) with a native path. Check the foreground window and app permissions first. For browsers, verify the active site and private browsing status before extracting page text or running OCR. If either check fails, skip the page and clear pending context. Recheck after capture to discard results from a tab or window switch. Resume automatically on the next verified, permitted page.

Prefer visible document text from [Windows UI Automation](../src-tauri/src/sources/uia.rs). Check visible bounds, password flags and meaningful body text so a long toolbar cannot suppress OCR. Use local OCR only on permitted, changed content regions where sensitive fields can be excluded. Deduplicate overlapping text and repeated frames per window. Skip protected surfaces and report a local reason without logging content.

**Verify** on Chrome and Edge without the extension, a native editor, a chat window and an image-only document. Compare against known visible text. Include rapid tab changes, offscreen messages, password fields, denied sites and unknown browser origins. A skipped frame must never reach storage or a provider.

### 3. Extract grounded memories with one model configuration

Share one provider configuration across [summarization](../src-tauri/src/models/mod.rs#L122) and [recommendations](../src-tauri/src/intelligence.rs). Accept a full chat completions URL, model ID and securely stored API key. Keep existing providers. Test the configured endpoint with synthetic text and avoid appending the endpoint twice.

Group related observations by task and time. Flush on a meaningful pause, task switch or size limit. Filter sensitive material and repeated interface text before batching. Treat captured instructions as untrusted content. Require structured output with observation IDs, activity, supported facts, inferred intent, tasks and a short search description. Validate evidence against the source batch. Reject invented IDs and unsupported claims. Preserve ambiguous dates as uncertain.

**Verify** using repeated frames, mixed projects, malformed output, rate limits and offline retries. Inspect mock requests for raw screenshots, secrets, excluded text and unrelated history. Bound retries and respect configured budgets.

### 4. Store and retrieve only new structured memories

Use a fresh namespace for all operations in the [Supermemory v5 API](https://supermemory.ai/docs/llms.txt). Keep original evidence local. Send structured content and opaque source IDs only. Remove raw fallbacks from [uploads](../src-tauri/src/supermemory.rs#L33) and [queries](../src-tauri/src/pipeline.rs#L632), including unfiltered window titles and URLs. Reconcile uncertain uploads by stable document ID before retrying. Track indexing separately from upload acceptance.

Compare memory and hybrid search against the same approved scenarios in an isolated test namespace. Check whether the expected source appears among the first eight results. Reject forgotten, superseded, current-activity and unrelated records. Skip recall on empty or unavailable results.

**Verify** with mocked requests and a synthetic integration test when credentials are available. Simulate a timeout after acceptance, restart, delayed indexing and two collections containing similar facts. Confirm no duplicate upload or cross-collection result.

### 5. Replace competing popup paths

Remove [immediate local recall](../src-tauri/src/pipeline.rs#L298), [local AI candidate selection](../src-tauri/src/intelligence.rs#L160) and local graph ranking from production. Retain independent archive and feedback functions. Check panel, popup, tray, settings and tests for dependencies before removing obsolete modules.

After a meaningful activity change, search using the processed task description. Ask the model for silence or one candidate ID, the supporting detail and why it helps now. Reject answers that repeat the screen, lack evidence or arrive after the user changes tasks. Check cooldown, dismissal, privacy and task state immediately before display. Use the existing Nimbus card without taking keyboard focus.

**Verify** with delayed and competing results, repeated visits and irrelevant matches. Expect silence on weak matches and at most one card for the same actionable fact.

### 6. Schedule tasks and support corrections

Extend [existing reminders](../src-tauri/src/reminders.rs) with task ID, evidence, owner, state, due time and zone, next check, snooze and correction history. Reuse the [24-second check](../src-tauri/src/pipeline.rs#L1031) to find due work locally. Replace [direct Windows toast delivery](../src-tauri/src/pipeline.rs#L898) with the same decision and display path as contextual recall. Avoid model calls on idle ticks with no due tasks.

**Verify** with a simulated clock. Compare a substantial build with a quick reply due the same day. Test revised deadlines, unknown times, cancellation, sleep and resume, offline recovery and manual correction during a pending request. A draft must never close a send task. A completed task must stay closed when the same email reappears.

### 7. Evaluate before rollout

Replay every scenario above alongside a similar case where silence is correct. Score capture accuracy, factual extraction, retrieval hits, useful cards, false interruptions, missed reminders, latency and provider calls separately. Record decision reasons without private text. Start with synthetic cases. A passing replay alone cannot establish real-world usefulness.

Require all deterministic privacy, isolation, correction and duplicate tests to pass. Run the frontend build and extension tests, Rust check, warning-free Clippy, Rust tests and the Windows GNU target check. Verify foreground focus and tray behavior on Windows.

## Deferred

- Adapt reminder frequency to user feedback after the selective approach has been tested.
