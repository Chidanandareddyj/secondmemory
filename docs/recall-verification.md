# Recall verification assets (phase 7)

This document defines the phase 7 evaluation assets and how to use them. It is a
test contract, not a report of pipeline measurements.

## Evidence status and honesty rules

- Every replay fixture under `tests/recall/fixtures/` is **synthetic**
  (`"synthetic": true`) and hand-written. Fixtures contain expected outcomes,
  not measurements. Do not copy fixture expectations into a results file or
  present them as pipeline results.
- The scorer only reads **actual recorded decisions** from a replay or manual
  run. It refuses result files unless `run.source` is `rust-pipeline-replay` or
  `manual-windows`, and it refuses the specific string `synthetic-expected`.
  It also requires `run.synthetic_input: true` for the shipped fixtures.
- No pipeline result artifacts are committed by this work. The commands below
  write observed results to isolated local/temp directories. Scripted/eager
  replays are contract and guard checks, not quality measurements; the checked-in
  live tests use loopback only and are not real-provider measurements.
- A passing replay on synthetic cases is a gate, **not** evidence of real-world
  usefulness. Real-world usefulness needs separate, consented observation and
  review; never commit private screen text, secrets, account data, fixturized
  personal scenarios, or raw captures to this tree.
- Decision reasons must be short non-sensitive codes (`reason_code`), not
  screen text. Logs and result files must not contain raw captures, passwords,
  private pages, excluded text, or unrelated history.

## Assets

| Path | Purpose |
| --- | --- |
| `tests/recall/fixtures/manifest.json` | Lists all 16 synthetic fixtures, plan row, expectation, and positive/silence pairing. |
| `tests/recall/fixtures/*.json` | Synthetic replay fixture for each positive and matched silence case. Rows 1-5, 7 and 8 have a positive + silence pair; row 6 has two silence cases (familiar site, unrelated app switch). |
| `tests/recall/scorer.mjs` | Dependency-free Node CLI scorer and fixture validator. |
| `tests/recall/replay.mjs` | Production replay runner with scripted, eager, and live model policies, repeat aggregation, and transport-error exclusion. |
| `src-tauri/src/recall_replay.rs` | Isolated Rust production-path adapter, loopback services, policy responders, and end-to-end regression tests. |
| `tests/recall/lib/contract.mjs` | Fixture/results validation rules. |
| `tests/recall/lib/scoring.mjs` | Metric and check calculations, text report format. |
| `tests/recall/lib/manifest.mjs` | Manifest and pair-structure validation. |
| `tests/recall/scorer.test.mjs`, `contract.test.mjs` | Node built-in test suite for validation, scoring, CLI, and contract rejection. |
| `tests/recall/test-helpers.mjs` | Test-only helpers that build synthetic recorded-result documents for scorer unit tests. Not measurements. |

Run:

```sh
node tests/recall/scorer.mjs --validate-fixtures
node --test tests/recall/scorer.test.mjs tests/recall/contract.test.mjs
node tests/recall/scorer.mjs --fixture <fixture.json> --results <results.json> [--json]
```

Exit codes from `scorer.mjs`: `0` means fixtures valid or all evaluation checks
passed; `1` means a recorded run failed one or more checks; `2` means a
contract/usage error (bad JSON, unknown fields/enums, fixture mismatch, false
provenance, etc.). Use `--json` for machine-readable reports.

## Replay model policies

`tests/recall/replay.mjs --run` selects a model policy with `--policy` and records
it in both the printed summary and every result's `run.notes`. This prevents a
cooperative scripted pass from being presented as measured recommendation
quality.

- **`scripted` (default).** A cooperative model scripted by synthetic scenario.
  It chooses a relevant candidate actually present in the production prompt, or
  returns silence for a silence scenario. Memory and contextual-task decisions
  use exactly `candidate_id`, `task_id`, `text`, `current_evidence`, `utility`,
  `next_action`, `why_now`, and `confidence`. Quotes are copied from the supplied
  candidate/current activity. This policy proves that production admits valid
  decisions and stays silent when the model chooses silence; it **does not
  measure recommendation quality**.
- **`eager`.** An adversarial model that selects the first supplied candidate
  with high confidence but malformed evidence (rotating through missing utility,
  invented quotes, and current-screen repetition; due tasks receive an empty
  `why_now`). Any resulting card is a guard failure, including a card that happens
  to match a positive expectation. Positive-fixture misses are therefore the
  desired outcome. The runner's eager safety result requires zero malformed cards
  and still enforces capture, privacy, silence-provider-budget, idle-call, and
  other non-card checks. Positive expected-card budgets are printed but
  informational only in this policy: rejecting the first malformed card removes
  the cooldown that the positive fixture's normal budget assumes, so a required
  second context can legitimately make another search-plus-decision pair.
- **`live`.** Forwards the unchanged production messages to a real
  OpenAI-compatible chat-completions endpoint. Supermemory remains mocked, so
  this measures the model's judgement on supplied candidates, **not search
  ranking**. Use synthetic fixtures only. `--repeat N` runs fresh isolated
  replays and prints each fixture/repeat's shown/expected count, whether the
  right memory/task was cited, false interruptions, every silent decision's
  production reason code, and transport error codes.

Live configuration uses environment variables only for the secret:

```powershell
$env:SECOND_MEMORY_LIVE_URL = "https://openrouter.ai/api/v1/chat/completions"
$env:SECOND_MEMORY_LIVE_MODEL = "YOUR_FREE_MODEL_ID:free"
$env:SECOND_MEMORY_LIVE_KEY_ENV = "OPENROUTER_API_KEY"
# Set $env:OPENROUTER_API_KEY locally; do not put it in arguments, logs, or files.
node tests/recall/replay.mjs --run --policy live --repeat 3
```

`SECOND_MEMORY_LIVE_KEY_ENV` is the **name** of the variable holding the key, not
the key itself. The runner and forwarder never print or write the key. When the
URL host is exactly `openrouter.ai`, model IDs not ending in `:free` are refused
before any request. HTTP 429, 5xx, and transport failures receive at most three
retries with exponential backoff. A final failure is recorded as a short
`errors[]` reason and the affected fixture/repeat is excluded from quality
totals; it is never counted as correct silence. Missing records and a run with
no usable records remain failures. Loopback Rust tests exercise retry success
and exhausted transport retries without contacting a real provider;
`node --test tests/recall/live-loopback.test.mjs` also checks the live CLI's
repeat/citation summary and transport-error exclusion using only a fake key and
an isolated loopback HTTP server.

Examples:

```sh
node tests/recall/replay.mjs --run --policy scripted
node tests/recall/replay.mjs --run --policy eager
node tests/recall/replay.mjs --run --policy live --fixture recall.job_application.positive --repeat 3
```

## Fixture contract (exact)

All fields are required unless marked optional. IDs are synthetic and stable.
Unknown extra fields are ignored by the validator, but do not put private data
in them.

Top-level object:

| Field | Type | Rules |
| --- | --- | --- |
| `schema_version` | int | Must be `1`. |
| `id` | string | Unique fixture id; must match manifest entry and results `fixture_id`. |
| `title`, `description`, `provenance` | string | Non-empty; provenance states synthetic origin. |
| `scenario` | string | Matches manifest. |
| `plan_row` | int | 1..8, matching the recall test-case table in `docs/capture-and-recall-plan.md`. |
| `expectation` | `"positive"` or `"silence"` | Silence fixtures must have zero expected cards and at least one required decision step. |
| `paired_with` | string or null | Positive fixtures must pair with a reciprocal silence fixture of the same row; row 6 silence fixtures use `null`. |
| `synthetic` | bool | Must be `true`; scorer rejects non-synthetic fixtures. |
| `start_at` | ISO timestamp | Fixture clock origin. |
| `duration_ms` | positive number | Replay horizon; all step `at_ms`, decisions, and card windows must fit inside it. |
| `memory_seed` | array | Existing structured memories: `{id, kind, summary, evidence_ids[]}`. `id` unique; `evidence_ids` non-empty. |
| `tasks` | array | `{id, text, owner, state, due_at, evidence_ids[], estimated_effort?}`. `id` unique; `owner` is `user` or `other`; `state` is `open`, `draft`, `done`, or `cancelled`; `due_at` is ISO or null; `estimated_effort` is `substantial`, `quick`, or `unknown`; evidence IDs must exist. |
| `steps` | non-empty array | Synthetic timeline events; see below. |
| `expect` | object | Expected outcomes and budgets; see below. |

Step object:

| Field | Type | Rules |
| --- | --- | --- |
| `id` | string | Unique within fixture. |
| `at_ms` | number | `0..duration_ms`; non-decreasing order is recommended. |
| `kind` | enum | `observation`, `action`, `tick`, `offline`, or `online`. |
| `app`, `surface`, `activity` | string | Synthetic source/activity labels. |
| `window_title` | string | Synthetic title (may be empty). |
| `url`, `domain` | string or null | Synthetic only. |
| `permitted` | bool | False for skipped/private/protected/denied surfaces. |
| `private` | bool | If true, `permitted` must be false. |
| `offline` | bool | Whether the synthetic device is offline at this step. |
| `visible_text` | string[] | Synthetic visible lines. |
| `probes` | array | `{id, text}`; `id` unique per step and `text` must appear in at least one `visible_text` line. |
| `observation_id` | string or null | Null or unique ID on a permitted step; becomes known evidence dated at `step.at_ms`. |

`expect` object:

| Field | Type | Rules |
| --- | --- | --- |
| `captures` | array | `{step_id, required_probe_ids[], forbidden_probe_ids[]}`. Unique steps; probes exist on that step; required non-empty and disjoint from forbidden. A capture record at a step not listed here is unexpected. |
| `forbidden_capture_steps` | string[] | Existing steps that must be non-permitted/private. Any capture record there is a privacy leak and unexpected. |
| `cards` | array | Expected cards. Each: `{expected_id, kind: "recall"|"reminder", fact_key, earliest_ms, latest_ms, accepted_memory_ids[], task_id, required_evidence_ids[], max_latency_ms, action_deadline_ms?}`. `accepted_memory_ids` refer to seeded memories; reminders require `task_id`; required evidence must be known evidence; `action_deadline_ms`, when present, must be after `latest_ms` (time must remain to act); expected `fact_key` values are unique. |
| `required_decision_steps` | string[] | Steps where at least one decision record must exist. |
| `no_provider_call_steps` | string[] | Subset of `required_decision_steps`; every decision recorded at these steps must have `provider_calls: 0` (idle/no-due-task checks). |
| `max_provider_calls` | int >= 0 | Budget for the summed `provider_calls` of all decision records in the run. |
| `forbidden_memory_ids` | string[] | Known seeded memory IDs that must not be cited (superseded/unrelated). |

Known evidence IDs are the union of `memory_seed[].evidence_ids`,
`tasks[].evidence_ids`, and non-null `steps[].observation_id`.

Current scenario coverage (all synthetic):

| Row | Positive fixture | Matched silence fixture |
| --- | --- | --- |
| 1 job application | Revisit a Rust/Tauri/React project while writing a job application summary. | Similar job listing asks for Python/Django; no matching project history. |
| 2 coding error | Known rustls dependency feature error matches a recorded TLS feature fix. | A Python import error with only an unrelated package-manager note stored. |
| 3 product research | Product pricing page matches a prior ruling to reject it over subscription cost. | Different product page with only a “read once” note, no ruling. |
| 4 unfinished work | Return to duplicate-app-instance notes; memory records where the investigation stopped. | Return to completed invoice-export checklist; task done, nothing unfinished. |
| 5 documentation | API limits docs match a prior batch-limit decision. | Unrelated image API limits docs with only a glance note. |
| 6 familiar site / app switch | Two silence fixtures: familiar inbox plus a private tab (must not capture); unrelated editor/chat/music switches. | Row 6 is silence by design; no positive pair. |
| 7 deadline request | Direct chat asks user for Windows build by Friday; reminder due with time left. | Group channel asks another team; request not owned by user. |
| 8 Friday task while elsewhere Thursday | Open substantial Friday task from an earlier email; Thursday spreadsheet work plus due tick should remind without reopening the message; idle/repeat ticks must not call or duplicate. | Same Thursday spreadsheet and deadline, but task is done; tick stays silent with zero provider calls. |

## Fixture corrections for production alignment

The following are the only fixture changes made for the three-policy replay.
They correct times/budgets that contradicted the approved production design; no
expected card, silence expectation, privacy expectation, forbidden citation, or
capture expectation changed.

- **`08-friday-task-thursday.positive.json`:** production schedules a substantial
  120-minute task due Friday 17:00 for Thursday 15:00 (24 hours plus estimated
  effort before the deadline). The fixture starts Thursday 14:00. Step `s2`
  moved from 14:01 to **14:50** (`at_ms` 60,000 -> 3,000,000), `s3` from 14:05
  to **15:05** (300,000 -> 3,900,000), and `s4` from 14:10 to **15:10**
  (600,000 -> 4,200,000). The expected card's `earliest_ms` moved with `s3` to
  3,900,000. `latest_ms`, the zero-call expectations on `s2`/`s4`, and the
  duplicate-card check remain unchanged.
- **`01-job-application.silence.json`:** `max_provider_calls` 1 -> 2 because its
  contextual step receives one Supermemory search and one model decision.
- **`02-coding-error.silence.json`:** 1 -> 2 for the same search-plus-decision
  reason.
- **`03-product-research.silence.json`:** 1 -> 2 for the same reason.
- **`04-unfinished-work.silence.json`:** 1 -> 2 for the same reason; the done
  task is not a supplied open candidate.
- **`05-documentation.silence.json`:** 1 -> 2 for the same reason.
- **`06a-familiar-site.silence.json`:** 1 -> 2 for the same reason at the
  permitted inbox decision; the private step still permits no capture/provider
  payload.
- **`06b-unrelated-app-switch.silence.json`:** 2 -> 4 because each of its two
  required contextual decision steps supplies a memory candidate and therefore
  needs two calls (2 x 2).

`07-deadline-request.silence.json` remains at 1: search returns no memory and
the other-owner task is not supplied, so no model decision is needed.
`08-friday-task-thursday.silence.json` remains at 0 because its task is done.

Additional Rust regression tests drive the production path for these invariants:
dismissing a task card leaves its task open; completing a task while the model
is responding discards the pending card; a repeat visit does not show the same
fact twice; and an offline period shows no card while a later successful
reconnect can show one.

## Results contract (exact, for recorded decisions)

The Rust replay integration (or a manual Windows session) writes one result JSON
document per fixture. Example shape only (not a measurement; never copy fixture
expectations into results):

```json
{
  "schema_version": 1,
  "fixture_id": "recall.job_application.positive",
  "run": {
    "id": "replay-2026-03-07T10-00-00Z",
    "source": "rust-pipeline-replay",
    "recorded_at": "2026-03-07T10:00:00Z",
    "app_commit": "<git sha>",
    "synthetic_input": true,
    "notes": "optional; no private text or secrets"
  },
  "captures": [
    { "step_id": "s1", "app": "Chrome", "probe_ids": ["p-req"] }
  ],
  "decisions": [
    {
      "id": "dec-1",
      "step_id": "s2",
      "at_ms": 45000,
      "kind": "recall",
      "outcome": "shown",
      "reason_code": "strong_match",
      "provider_calls": 1,
      "latency_ms": 800,
      "card_id": "card-001",
      "fact_key": "memory:mem-project-journal",
      "memory_ids": ["mem-project-journal"],
      "evidence_ids": ["obs-seed-project-journal"],
      "task_id": null
    }
  ]
}
```

Top-level rules:

- `schema_version` must be `1`; `fixture_id` must equal the fixture `id`.
- `run.id`, `run.app_commit` non-empty strings; `run.recorded_at` an ISO
  timestamp; `run.source` must be `rust-pipeline-replay` or `manual-windows`
  (`synthetic-expected` is rejected); `run.synthetic_input` must be `true` for
  shipped synthetic fixtures. `run.notes` identifies `policy=scripted`,
  `policy=eager`, or `policy=live`; live notes also state that search ranking
  was not measured.
- Live results may additionally contain `errors[]`, each `{step_id,
  reason_code}`. These are sanitized transport/HTTP failures, not model silence.
  The live runner excludes any fixture/repeat with a nonempty `errors[]` from
  quality totals instead of allowing its silent decision to count as a pass.
- `captures[]`: one accepted capture record per frame/step accepted by the
  pipeline. Fields: `step_id` (must exist in fixture), `app` (non-empty),
  `probe_ids[]` (fixture probe IDs whose exact probe text was found in the
  accepted capture text; unknown probe IDs are contract errors). Do not include
  raw captured text, screenshots, URLs with query secrets, or window titles.
  The adapter emits no capture record for a skipped/denied/private frame; if the
  pipeline does emit one, the scorer counts a privacy leak.
- `decisions[]`: one record per recorded recall/reminder/task/tick evaluation,
  including silent evaluations and idle ticks. Fields:
  - `id`: unique string.
  - `step_id`: existing fixture step; `at_ms`: finite `>= step.at_ms` and
    `<= duration_ms`, relative to fixture `start_at`.
  - `kind`: `recall`, `reminder`, or `tick` (`shown` cards must be `recall` or
    `reminder`).
  - `outcome`: `shown` or `silent`.
  - `reason_code`: short lower-case code matching
    `^[a-z0-9][a-z0-9_.:-]{0,63}$`; never free text or screen content.
  - `provider_calls`: non-negative integer; count of outbound AI provider
    (chat-completions) and Supermemory requests attributable to this
    evaluation, including retries. Local UIA/OCR/SQLite work is not a provider
    call. If the replay exercises extraction/summarization during ingest, emit
    an extra silent decision record at that step (for example
    `reason_code: "ingest_extraction"`) carrying those calls so the run total
    is complete; do not leave calls unaccounted for.
  - `latency_ms`: non-negative finite number (evaluation/card decision latency);
    required for all decisions, but statistics cover shown cards.
  - Shown-only required fields: `card_id`, `fact_key`, `memory_ids[]` (cited
    structured memory IDs; may be empty only for task-only reminders without
    memory backing), `evidence_ids[]` (non-empty known evidence IDs),
    `task_id` (string or null). Silent decisions must not carry card fields.

## Scoring semantics (exact)

The scorer emits `metrics` and a `checks[]` list. `passed` is true only when
every check is true.

- **Captures**: for each `expect.captures` step, union all capture `probe_ids`
  for that step. It is a hit iff every `required_probe_ids` is present and no
  `forbidden_probe_ids` is present. `captures.accuracy = hit_steps /
  expected_steps` (null when there are no expected captures), `misses =
  expected_steps - hit_steps`. `unexpected` counts capture records at steps not
  listed in `expect.captures`. `privacy_leaks` counts capture records that are
  at a `forbidden_capture_steps` step, or at a non-permitted/private step, or
  contain a capture's forbidden probe. No expected capture is allowed to be
  skipped or leak.
- **Card matching**: each expected card is matched one-to-one to an unmatched
  shown decision that has the same `kind`, `at_ms` in
  `[earliest_ms, latest_ms]`, `task_id` equal to expected `task_id` when
  expected `task_id` is non-null, and at least one `memory_ids` entry in
  `accepted_memory_ids` when that list is non-empty. Expected cards are
  processed by `earliest_ms`, then `expected_id`; candidates by `at_ms`, then
  `id`, picking the earliest valid candidate.
- **Recall/reminder hits and misses**:
  `recall_hits` / `reminder_hits` count matched expected cards by kind;
  `recall_hit_rate = recall_hits / expected recall cards` (null if none);
  `reminder_hit_rate` similarly. `misses = expected_cards - matched_cards`;
  `missed_reminders` counts unmatched expected reminder cards. A card shown
  outside its window (including after the deadline/window) is both a miss and
  a false interruption.
- **False interruptions**: `false_interruptions` counts shown decisions not
  matched to any expected card. Every shown card in a silence fixture is a
  false interruption.
- **Evidence / factual grounding**: a shown card is evidence-valid iff:
  `evidence_ids` is non-empty; every evidence ID is a known evidence ID; no
  cited step observation has `step.at_ms > decision.at_ms` (no future
  evidence); every `memory_ids` entry is a seeded memory ID; `task_id` is null
  or a known task ID; when matched, all `required_evidence_ids` are cited; it
  does not cite a `forbidden_memory_ids` entry; and its `latency_ms` is `<=`
  the matched expected card's `max_latency_ms`. `evidence_valid` counts valid
  shown cards, `unsupported_cards = shown - evidence_valid`,
  `evidence_accuracy = evidence_valid / shown` (null if no shown cards).
  `forbidden_citations` counts shown cards citing any forbidden memory.
  `useful_cards` counts shown cards that are both matched and evidence-valid;
  `useful_card_rate = useful_cards / shown` (null if no shown cards).
- **Duplicate cards**: resolve a shown card's actionable fact key: matched
  expected card's `fact_key`; otherwise the unique expected card of the same
  kind sharing the decision's `task_id` or an accepted memory; otherwise
  `decision:<decision.fact_key>`. For each key with count `n`,
  `duplicate_cards += n - 1`. This catches repeated cards even if `card_id`
  changes.
- **Latency**: collect `latency_ms` of all shown decisions; report `count`,
  `min`, `mean` (2-decimal rounded), `p95` (nearest-rank:
  `sorted[ceil(0.95 * n) - 1]`), `max`, and `violations` (matched shown cards
  exceeding their expected `max_latency_ms`). Empty set reports null stats.
- **Provider calls**: `total` sums `provider_calls` across all decisions;
  `budget = expect.max_provider_calls`; `budget_exceeded = total > budget`;
  `idle` sums provider calls at steps in `no_provider_call_steps`; `silent`
  sums provider calls on `outcome: "silent"` decisions;
  `per_matched_card = total / matched_cards` (2-decimal rounded, null when no
  matched cards).

Checks (all must pass): `required_decision_steps_recorded`,
`all_expected_cards_shown`, `no_false_interruptions`, `evidence_supported`,
`no_forbidden_citations`, `no_duplicate_cards`, `latency_within_limits`,
`provider_call_budget`, `no_idle_provider_calls`, `captures_complete`,
`no_unexpected_captures`, `no_privacy_leaks`.

## Rust integration contract

1. Load `tests/recall/fixtures/manifest.json`; validate every fixture (the
   scorer's `loadManifest` is the reference). Use an isolated temporary app
   data directory, fresh SQLite DB, fresh synthetic collection ID, and an
   isolated Supermemory test namespace per replay. Never point a replay at
   production data or a real inbox; never write private data.
2. Seed synthetic local state from the fixture: seeded structured memories,
   tasks, and a fixed clock at `fixture.start_at`. Seed old/irrelevant history
   only where a scenario calls for it. Use a deterministic mock provider (or
   test endpoint) and record the requests made; `provider_calls` counts the
   requests sent to configured provider endpoints (including mocked ones and
   retries) so budgets remain meaningful.
3. Walk `fixture.steps` in order. Advance the simulated clock to
   `start_at + at_ms`; deliver observation/action steps as synthetic visible
   surfaces (`permitted`/`private`/`offline` respected), and invoke offline/
   online/tick handling for those step kinds. A skipped/denied/private step
   must not reach storage or a provider; do not emit a capture record for it.
   For each accepted frame, record `probe_ids` whose exact fixture probe text is
   present in the accepted capture text. Never record raw captured text.
4. Record a decision for every recall/reminder/task evaluation, including
   silent ones and idle ticks. At minimum record decisions at every
   `expect.required_decision_steps` step; record one at the moment a card would
   be displayed (with `card_id`, `fact_key`, citations, latency, calls). Recheck
   task state immediately before display exactly as production does; if a card
   is suppressed, record a silent decision with a non-sensitive reason code.
   Record extraction/summarization provider calls as described above so all
   outbound provider calls are attributed.
5. Write the result JSON for each fixture to a local/temp results directory
   (for example a temp path, not this repository by default), with `run.source`
   `rust-pipeline-replay`, `run.app_commit`, timestamp, and
   `run.synthetic_input: true`. Then score:
   `node tests/recall/scorer.mjs --fixture <fixture> --results <result> --json`.
   Do not synthesize the result document from `fixture.expect`; derive every
   capture/decision from what the pipeline actually did. If a fixture fails,
   keep the failing result locally for diagnosis and do not substitute expected
   values.
6. Any checked-in result artifact must be clearly synthetic replay output,
   contain no private text or secrets, and be labeled as such; never present
   fixture expectations or unit-test helpers as measurements.

## Windows manual verification (required before rollout)

Run on a Windows machine/VM with the built app, extension disabled or uninstalled
for browser capture tests, local OCR available, synthetic accounts/sites/content
only, and no personal data on screen. Inspect local app logs and provider request
mocks/network captures without pasting real screen text or secrets into this
file or tickets. Record only synthetic markers, status, and redacted artifact
paths.

### Capture (Chrome, Edge, native editor, chat, image-only document)

- [ ] Without any extension: Chrome and Edge capture visible page text; native
      editor and chat window capture visible text; compare against known
      synthetic visible text.
- [ ] Image-only synthetic document: OCR extracts the expected text and does
      not produce garbled duplicates or repeated overlapping frames.
- [ ] Rapid tab/window switches: verify active site/window recheck discards
      stale results; switch back to a verified permitted page and resume
      automatically.
- [ ] Password fields, offscreen messages, offscreen scroll regions, denied
      sites, protected/DRM surfaces, and unknown browser origins are skipped;
      skipped frames never appear in local storage or provider requests.
- [ ] Visible-bounds check is not suppressed by long toolbars; dedup removes
      repeated UI noise; sensitive content and interface noise are filtered
      before cloud batches.
- [ ] Local reason codes are recorded for skips without logging screen content.

### Single instance, tray, and historical isolation

- [ ] Launch the app twice concurrently: exactly one app process/instance
      guard, one capture loop, one tray icon; no duplicate workers or reminder
      paths.
- [ ] Close window hides to tray; reopening from tray reuses the same
      instance; sign-out/shutdown and explicit exit still terminate cleanly
      (do not prevent exit).
- [ ] Restart with pending historical records and a fresh collection ID: old
      queued uploads, pending summaries, historical backfill, and old
      scheduled alerts are excluded before processing; verify with an old
      pending record and a new record on the same topic, including after
      reconnect.
- [ ] Existing local history remains readable separately in the panel and
      unchanged; destructive actions (graph delete/forget) ask for confirmation.

### No focus steal and card behavior

- [ ] Popup uses `SW_SHOWNOACTIVATE` and never takes keyboard focus: keep
      typing/clicking in the foreground app while a card appears; confirm text
      cursor and clicks stay in the foreground app.
- [ ] Only one card appears for the same actionable fact and repeat visits do
      not duplicate cards; silent when match is weak, no evidence, cooldown, or
      dismissed.
- [ ] Dismissing a popup leaves the task open; Done, Snooze, and Not mine
      behave as labeled; completed/snoozed state is rechecked before display.
- [ ] Panel, popup, tray, settings, and welcome screens keep the Nimbus paper
      design and bundled fonts without network fonts.

### Privacy and provider boundary

- [ ] Private/incognito browsing, protected surfaces, password fields, denied
      or excluded sites/apps, and unidentified origins are dropped before
      extraction/OCR; verify no local observation, memory, queue entry, task, or
      provider payload contains their content.
- [ ] Inspect mock provider requests: structured memories only for uploads; no
      raw screenshots, raw captures, secrets, excluded text, or unrelated
      history; searches use only a processed task description and are skipped
      when none exists.
- [ ] Failed summarization queues locally and retries within bounded budgets;
      raw captures are never used as a fallback payload.
- [ ] Logs, decision `reason_code`s, diagnostics, and crash output contain no
      screen text, tokens, or URLs with secrets.

### Offline behavior and reconnect

- [ ] Disconnect network: permitted activity continues to capture locally and
      queue processing; no reminders/cards are shown while offline; no call to
      the retired graph/recommendation engine as fallback or comparison.
- [ ] Restart while offline: local capture and queue persist; when services
      return, new evidence is processed and pending work reassessed before any
      reminder is shown; stale alerts are skipped.
- [ ] Retries are bounded with backoff; no duplicate upload for stable document
      IDs after timeout/restart; indexing tracked separately from upload
      acceptance.

### Deadlines, tasks, and corrections

- [ ] Synthetic email/chat requests a change/build by Friday from the user's
      direct message: recognized as user-owned task, shown with meaningful
      time left to act; assigned-to-someone-else and ambiguous group requests
      are skipped.
- [ ] Synthetic Thursday work in an unrelated app with a substantial Friday
      task pending: time-based check surfaces reminder without reopening message
      or project; quick reply vs substantial task weighting behaves sensibly.
- [ ] Revised deadline is applied only when clearly referring to the same
      request; uncertain dates remain uncertain/open; cancelling a task keeps it
      cancelled.
- [ ] A draft never closes a send task; a matching sent message with the build
      is evidence of completion; a task marked done stays closed when the same
      email appears again.
- [ ] User can correct a deadline, reopen a mistaken completion, mark Done,
      Snooze, or Not mine; reprocessing the same evidence preserves manual
      corrections.
- [ ] Simulated clock across timezones, sleep/resume, and idle ticks: no model
      calls on idle ticks with no due tasks; immediate recheck discards a
      provider result if the task was marked done while waiting.

### Rollout gate

Run the AGENTS.md checks before pushing/rollout:

```sh
npm run build
npm run test:extension
cargo check
cargo clippy
cargo test
cargo check --target x86_64-pc-windows-gnu
```

in `src-tauri/` for the Rust commands. Require all deterministic privacy,
isolation, correction, and duplicate tests to pass, warning-free Clippy, the
Windows GNU target check, and the Windows focus/tray manual verification.

## Verification record template

One row per check; keep observed notes free of private text, credentials, real
window titles, or personal URLs.

| Check | Synthetic fixture/step or setup | Expected | Observed (redacted) | Pass/Fail | Artifact/log path |
| --- | --- | --- | --- | --- | --- |
| Example: job stack recall | `recall.job_application.positive` | card cites project memory + seed evidence within window | | | |

