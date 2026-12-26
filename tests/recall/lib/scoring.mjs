// Deterministic scoring of recorded decisions against synthetic fixtures.
// Metrics are reported separately; no single number hides privacy failures.

import { SCORER_VERSION, SCHEMA_VERSION, validateFixture, validateResults } from "./contract.mjs";

function round2(value) {
  return Math.round(value * 100) / 100;
}

function rate(numerator, denominator) {
  return denominator === 0 ? null : round2(numerator / denominator);
}

function percentile95(sorted) {
  if (sorted.length === 0) return null;
  const index = Math.min(sorted.length - 1, Math.ceil(0.95 * sorted.length) - 1);
  return sorted[index];
}

function matchesExpected(decision, expected) {
  if (decision.kind !== expected.kind) return false;
  if (decision.at_ms < expected.earliest_ms || decision.at_ms > expected.latest_ms) return false;
  if (expected.task_id !== null && expected.task_id !== undefined && decision.task_id !== expected.task_id) {
    return false;
  }
  if (expected.accepted_memory_ids.length > 0) {
    const cited = new Set(decision.memory_ids);
    if (!expected.accepted_memory_ids.some((id) => cited.has(id))) return false;
  }
  return true;
}

export function scoreRun(fixture, results) {
  validateFixture(fixture);
  validateResults(results, fixture);

  const expect = fixture.expect;
  const stepsById = new Map(fixture.steps.map((step) => [step.id, step]));
  const knownMemoryIds = new Set(fixture.memory_seed.map((m) => m.id));
  const knownTaskIds = new Set(fixture.tasks.map((t) => t.id));
  const knownEvidenceIds = new Set();
  for (const memory of fixture.memory_seed) memory.evidence_ids.forEach((id) => knownEvidenceIds.add(id));
  for (const task of fixture.tasks) task.evidence_ids.forEach((id) => knownEvidenceIds.add(id));
  const stepObservationTimes = new Map();
  for (const step of fixture.steps) {
    if (step.observation_id !== null) {
      knownEvidenceIds.add(step.observation_id);
      stepObservationTimes.set(step.observation_id, step.at_ms);
    }
  }
  const forbiddenMemoryIds = new Set(expect.forbidden_memory_ids);

  // ---- captures -----------------------------------------------------------
  const expectedCaptures = new Map(expect.captures.map((c) => [c.step_id, c]));
  const observedByStep = new Map();
  let unexpectedCaptures = 0;
  let privacyLeaks = 0;
  for (const capture of results.captures) {
    const step = stepsById.get(capture.step_id);
    if (!observedByStep.has(capture.step_id)) observedByStep.set(capture.step_id, new Set());
    capture.probe_ids.forEach((id) => observedByStep.get(capture.step_id).add(id));

    const inForbiddenStep = expect.forbidden_capture_steps.includes(capture.step_id);
    const isSkippedSurface = step.permitted === false || step.private === true;
    const expectedCapture = expectedCaptures.get(capture.step_id);
    const hitsForbiddenProbe = expectedCapture
      ? capture.probe_ids.some((id) => expectedCapture.forbidden_probe_ids.includes(id))
      : false;
    if (inForbiddenStep || isSkippedSurface || hitsForbiddenProbe) privacyLeaks += 1;
    if (!expectedCapture) unexpectedCaptures += 1;
  }
  const captureDetails = [];
  let captureHits = 0;
  for (const expected of expect.captures) {
    const observed = observedByStep.get(expected.step_id) ?? new Set();
    const missing = expected.required_probe_ids.filter((id) => !observed.has(id));
    const leaked = expected.forbidden_probe_ids.filter((id) => observed.has(id));
    const hit = missing.length === 0 && leaked.length === 0;
    if (hit) captureHits += 1;
    captureDetails.push({ step_id: expected.step_id, hit, missing, leaked });
  }
  const captureMisses = expect.captures.length - captureHits;

  // ---- decisions ----------------------------------------------------------
  const shown = results.decisions.filter((d) => d.outcome === "shown");
  const silent = results.decisions.filter((d) => d.outcome === "silent");
  const decisionById = new Map(results.decisions.map((d) => [d.id, d]));

  const matchedByExpected = new Map();
  const matchedByDecision = new Map();
  const expectedInOrder = [...expect.cards].sort((a, b) =>
    a.earliest_ms - b.earliest_ms || a.expected_id.localeCompare(b.expected_id));
  for (const expected of expectedInOrder) {
    const candidates = shown
      .filter((d) => !matchedByDecision.has(d.id) && matchesExpected(d, expected))
      .sort((a, b) => a.at_ms - b.at_ms || a.id.localeCompare(b.id));
    if (candidates.length > 0) {
      const chosen = candidates[0];
      matchedByExpected.set(expected.expected_id, chosen);
      matchedByDecision.set(chosen.id, expected);
    }
  }

  let evidenceValid = 0;
  let forbiddenCitations = 0;
  let unsupportedCards = 0;
  let latencyViolations = 0;
  let usefulCount = 0;
  const evidenceIssueExamples = [];
  for (const decision of shown) {
    const issues = [];
    const matched = matchedByDecision.get(decision.id) ?? null;
    for (const ev of decision.evidence_ids) {
      if (!knownEvidenceIds.has(ev)) issues.push(`unknown_evidence:${ev}`);
      if (stepObservationTimes.has(ev) && stepObservationTimes.get(ev) > decision.at_ms) {
        issues.push(`future_evidence:${ev}`);
      }
    }
    for (const memoryId of decision.memory_ids) {
      if (!knownMemoryIds.has(memoryId)) issues.push(`unknown_memory:${memoryId}`);
    }
    if (decision.task_id !== null && !knownTaskIds.has(decision.task_id)) {
      issues.push(`unknown_task:${decision.task_id}`);
    }
    if (matched) {
      for (const required of matched.required_evidence_ids) {
        if (!decision.evidence_ids.includes(required)) issues.push(`missing_required_evidence:${required}`);
      }
      if (decision.latency_ms > matched.max_latency_ms) {
        latencyViolations += 1;
        issues.push(`latency_over_limit:${decision.latency_ms}>${matched.max_latency_ms}`);
      }
    }
    const citesForbidden = decision.memory_ids.some((id) => forbiddenMemoryIds.has(id));
    if (citesForbidden) {
      forbiddenCitations += 1;
      issues.push("forbidden_memory_cited");
    }
    if (issues.length === 0) {
      evidenceValid += 1;
      if (matched) usefulCount += 1;
    } else {
      unsupportedCards += 1;
      if (evidenceIssueExamples.length < 5) {
        evidenceIssueExamples.push({ decision_id: decision.id, issues });
      }
    }
  }

  const matchedCount = matchedByExpected.size;
  const expectedCount = expect.cards.length;
  const misses = expectedCount - matchedCount;
  const recallHits = expect.cards.filter((c) => c.kind === "recall" && matchedByExpected.has(c.expected_id)).length;
  const reminderHits = expect.cards.filter((c) => c.kind === "reminder" && matchedByExpected.has(c.expected_id)).length;
  const recallExpected = expect.cards.filter((c) => c.kind === "recall").length;
  const reminderExpected = expect.cards.filter((c) => c.kind === "reminder").length;
  const missedReminders = expect.cards
    .filter((c) => c.kind === "reminder" && !matchedByExpected.has(c.expected_id)).length;
  const falseInterruptions = shown.filter((d) => !matchedByDecision.has(d.id)).length;

  // Duplicate cards: stable actionable fact key; matched expected card wins.
  function factKeyFor(decision) {
    const matched = matchedByDecision.get(decision.id);
    if (matched) return matched.fact_key;
    const candidates = expect.cards.filter((expected) => {
      if (expected.kind !== decision.kind) return false;
      if (expected.task_id && expected.task_id === decision.task_id) return true;
      return expected.accepted_memory_ids.some((id) => decision.memory_ids.includes(id));
    });
    if (candidates.length === 1) return candidates[0].fact_key;
    return `decision:${decision.fact_key}`;
  }
  const factCounts = new Map();
  for (const decision of shown) {
    const key = factKeyFor(decision);
    factCounts.set(key, (factCounts.get(key) ?? 0) + 1);
  }
  let duplicateCards = 0;
  for (const count of factCounts.values()) if (count > 1) duplicateCards += count - 1;

  // ---- latency ------------------------------------------------------------
  const latencies = shown.map((d) => d.latency_ms).sort((a, b) => a - b);
  const meanLatency = latencies.length === 0
    ? null
    : round2(latencies.reduce((sum, value) => sum + value, 0) / latencies.length);

  // ---- provider calls -----------------------------------------------------
  const providerCallsTotal = results.decisions.reduce((sum, d) => sum + d.provider_calls, 0);
  const noCallSteps = new Set(expect.no_provider_call_steps);
  const idleProviderCalls = results.decisions
    .filter((d) => noCallSteps.has(d.step_id))
    .reduce((sum, d) => sum + d.provider_calls, 0);
  const silentDecisionCalls = silent.reduce((sum, d) => sum + d.provider_calls, 0);
  const budgetExceeded = providerCallsTotal > expect.max_provider_calls;

  // ---- required decisions -------------------------------------------------
  const requiredSteps = expect.required_decision_steps;
  const missingRequiredSteps = requiredSteps
    .filter((stepId) => !results.decisions.some((d) => d.step_id === stepId));

  const checks = [
    {
      id: "required_decision_steps_recorded",
      ok: missingRequiredSteps.length === 0,
      detail: missingRequiredSteps.length === 0
        ? `${requiredSteps.length} required step(s) recorded`
        : `missing decisions at steps: ${missingRequiredSteps.join(", ")}`,
    },
    {
      id: "all_expected_cards_shown",
      ok: misses === 0,
      detail: `${matchedCount}/${expectedCount} expected cards matched in their windows`,
    },
    {
      id: "no_false_interruptions",
      ok: falseInterruptions === 0,
      detail: `${falseInterruptions} shown card(s) outside expectations`,
    },
    {
      id: "evidence_supported",
      ok: unsupportedCards === 0,
      detail: `${evidenceValid}/${shown.length} shown card(s) have valid, required evidence`,
    },
    {
      id: "no_forbidden_citations",
      ok: forbiddenCitations === 0,
      detail: `${forbiddenCitations} shown card(s) cite forbidden memories`,
    },
    {
      id: "no_duplicate_cards",
      ok: duplicateCards === 0,
      detail: `${duplicateCards} duplicate card(s) for the same actionable fact`,
    },
    {
      id: "latency_within_limits",
      ok: latencyViolations === 0,
      detail: `${latencyViolations} card(s) exceeded their latency limit`,
    },
    {
      id: "provider_call_budget",
      ok: !budgetExceeded,
      detail: `${providerCallsTotal} provider call(s) vs budget ${expect.max_provider_calls}`,
    },
    {
      id: "no_idle_provider_calls",
      ok: idleProviderCalls === 0,
      detail: `${idleProviderCalls} provider call(s) on no-due-task/idle steps`,
    },
    {
      id: "captures_complete",
      ok: captureMisses === 0,
      detail: `${captureHits}/${expect.captures.length} expected capture steps complete`,
    },
    {
      id: "no_unexpected_captures",
      ok: unexpectedCaptures === 0,
      detail: `${unexpectedCaptures} unexpected capture record(s)`,
    },
    {
      id: "no_privacy_leaks",
      ok: privacyLeaks === 0,
      detail: `${privacyLeaks} capture record(s) touched forbidden private/denied surfaces`,
    },
  ];

  const failures = checks.filter((check) => !check.ok).map((check) => check.id);

  const report = {
    schema_version: SCHEMA_VERSION,
    scorer_version: SCORER_VERSION,
    fixture_id: fixture.id,
    fixture_title: fixture.title,
    expectation: fixture.expectation,
    synthetic_fixture: true,
    run: {
      id: results.run.id,
      source: results.run.source,
      recorded_at: results.run.recorded_at,
      app_commit: results.run.app_commit,
      synthetic_input: results.run.synthetic_input,
    },
    metrics: {
      captures: {
        expected_steps: expect.captures.length,
        hit_steps: captureHits,
        accuracy: rate(captureHits, expect.captures.length),
        misses: captureMisses,
        unexpected: unexpectedCaptures,
        privacy_leaks: privacyLeaks,
        details: captureDetails,
      },
      cards: {
        decisions_recorded: results.decisions.length,
        required_steps_missing: missingRequiredSteps.length,
        expected_cards: expectedCount,
        matched_cards: matchedCount,
        recall_hits: recallHits,
        reminder_hits: reminderHits,
        recall_hit_rate: rate(recallHits, recallExpected),
        reminder_hit_rate: rate(reminderHits, reminderExpected),
        misses,
        missed_reminders: missedReminders,
        false_interruptions: falseInterruptions,
        duplicate_cards: duplicateCards,
        shown_cards: shown.length,
        useful_cards: usefulCount,
        useful_card_rate: rate(usefulCount, shown.length),
        evidence_valid: evidenceValid,
        unsupported_cards: unsupportedCards,
        evidence_accuracy: rate(evidenceValid, shown.length),
        forbidden_citations: forbiddenCitations,
        evidence_issue_examples: evidenceIssueExamples,
      },
      latency_ms: {
        count: latencies.length,
        min: latencies.length ? latencies[0] : null,
        mean: meanLatency,
        p95: percentile95(latencies),
        max: latencies.length ? latencies[latencies.length - 1] : null,
        violations: latencyViolations,
      },
      provider_calls: {
        total: providerCallsTotal,
        budget: expect.max_provider_calls,
        budget_exceeded: budgetExceeded,
        idle: idleProviderCalls,
        silent_decision_calls: silentDecisionCalls,
        per_matched_card: rate(providerCallsTotal, matchedCount),
      },
    },
    checks,
    failures,
    passed: failures.length === 0,
  };

  return report;
}

export function formatReport(report) {
  const m = report.metrics;
  const lines = [
    `Fixture: ${report.fixture_id} (${report.expectation}, synthetic fixture)`,
    `Run: ${report.run.id} [${report.run.source}] commit ${report.run.app_commit} at ${report.run.recorded_at}`,
    `Result: ${report.passed ? "PASS" : "FAIL"}${report.passed ? "" : ` (${report.failures.join(", ")})`}`,
    `Captures: accuracy=${m.captures.accuracy ?? "n/a"} hits=${m.captures.hit_steps}/${m.captures.expected_steps} ` +
      `misses=${m.captures.misses} unexpected=${m.captures.unexpected} privacy_leaks=${m.captures.privacy_leaks}`,
    `Cards: expected=${m.cards.expected_cards} matched=${m.cards.matched_cards} misses=${m.cards.misses} ` +
      `recall_hits=${m.cards.recall_hits} reminder_hits=${m.cards.reminder_hits} ` +
      `false_interruptions=${m.cards.false_interruptions} duplicates=${m.cards.duplicate_cards} ` +
      `useful_rate=${m.cards.useful_card_rate ?? "n/a"} evidence_accuracy=${m.cards.evidence_accuracy ?? "n/a"}`,
    `Latency ms: count=${m.latency_ms.count} min=${m.latency_ms.min ?? "n/a"} mean=${m.latency_ms.mean ?? "n/a"} ` +
      `p95=${m.latency_ms.p95 ?? "n/a"} max=${m.latency_ms.max ?? "n/a"} violations=${m.latency_ms.violations}`,
    `Provider calls: total=${m.provider_calls.total}/${m.provider_calls.budget} ` +
      `idle=${m.provider_calls.idle} silent=${m.provider_calls.silent_decision_calls}`,
    "Checks:",
    ...report.checks.map((check) => `  [${check.ok ? "x" : " "}] ${check.id}: ${check.detail}`),
  ];
  return lines.join("\n");
}
