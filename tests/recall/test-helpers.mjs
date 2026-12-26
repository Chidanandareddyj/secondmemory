// Test-only helpers that build clearly synthetic recorded-result documents for
// scorer unit tests. These are not pipeline measurements and are not fixtures.

export function recordedRun(fixture) {
  return {
    schema_version: 1,
    fixture_id: fixture.id,
    run: {
      id: `test-run-${fixture.id}`,
      source: "rust-pipeline-replay",
      recorded_at: "2026-03-07T00:00:00Z",
      app_commit: "test-commit",
      synthetic_input: true,
    },
    captures: [],
    decisions: [],
  };
}

export function silentDecision(fixture, step, idSuffix = "") {
  const noCall = fixture.expect.no_provider_call_steps.includes(step.id);
  return {
    id: `dec-silent-${step.id}${idSuffix}`,
    step_id: step.id,
    at_ms: step.at_ms,
    kind: step.kind === "tick" ? "tick" : "recall",
    outcome: "silent",
    reason_code: "no_useful_match",
    provider_calls: noCall ? 0 : 0,
    latency_ms: 200,
  };
}

export function shownRecallFor(fixture, card, step, overrides = {}) {
  return {
    id: `dec-${card.expected_id}`,
    step_id: step.id,
    at_ms: Math.max(step.at_ms, card.earliest_ms),
    kind: card.kind,
    outcome: "shown",
    reason_code: card.kind === "reminder" ? "due_reminder" : "strong_match",
    provider_calls: 1,
    latency_ms: Math.min(1000, card.max_latency_ms),
    card_id: `card-${card.expected_id}`,
    fact_key: card.fact_key,
    memory_ids: [...card.accepted_memory_ids],
    evidence_ids: [...card.required_evidence_ids],
    task_id: card.task_id ?? null,
    ...overrides,
  };
}

// Builds a passing result document for a fixture. Used only to test mutations.
export function perfectResults(fixture) {
  const doc = recordedRun(fixture);
  const stepById = new Map(fixture.steps.map((step) => [step.id, step]));
  for (const capture of fixture.expect.captures) {
    const step = stepById.get(capture.step_id);
    doc.captures.push({
      step_id: capture.step_id,
      app: step.app,
      probe_ids: [...capture.required_probe_ids],
    });
  }
  const usedSteps = new Set();
  for (const card of fixture.expect.cards) {
    const step = fixture.steps.find((candidate) =>
      candidate.at_ms >= card.earliest_ms && candidate.at_ms <= card.latest_ms);
    if (!step) throw new Error(`No fixture step inside card window for ${card.expected_id}`);
    doc.decisions.push(shownRecallFor(fixture, card, step));
    usedSteps.add(step.id);
  }
  for (const stepId of fixture.expect.required_decision_steps) {
    if (usedSteps.has(stepId)) continue;
    doc.decisions.push(silentDecision(fixture, stepById.get(stepId)));
  }
  return doc;
}
