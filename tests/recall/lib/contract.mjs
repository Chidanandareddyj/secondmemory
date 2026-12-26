// Explicit fixture/result contract validation for phase 7 recall evaluation.
// No third-party dependencies; only Node built-ins.

export const SCHEMA_VERSION = 1;
export const SCORER_VERSION = "1.0.0";
export const ALLOWED_RESULT_SOURCES = ["rust-pipeline-replay", "manual-windows"];

const REASON_CODE = /^[a-z0-9][a-z0-9_.:-]{0,63}$/;
const STEP_KINDS = new Set(["observation", "action", "tick", "offline", "online"]);
const TASK_OWNERS = new Set(["user", "other"]);
const TASK_STATES = new Set(["open", "draft", "done", "cancelled"]);
const EFFORTS = new Set(["substantial", "quick", "unknown"]);
const CARD_KINDS = new Set(["recall", "reminder"]);
const DECISION_KINDS = new Set(["recall", "reminder", "tick"]);

export class ContractError extends Error {
  constructor(message) {
    super(message);
    this.name = "ContractError";
  }
}

function contract(condition, message) {
  if (!condition) throw new ContractError(message);
}

function isObject(value) {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function nonEmptyString(value) {
  return typeof value === "string" && value.trim().length > 0;
}

function stringArray(value) {
  return Array.isArray(value) && value.every((item) => typeof item === "string");
}

function nonNegInt(value) {
  return Number.isInteger(value) && value >= 0;
}

function nonNegNumber(value) {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

function isoString(value) {
  return typeof value === "string" && Number.isFinite(Date.parse(value));
}

function uniqueIds(items, label, key = "id") {
  const seen = new Set();
  for (const item of items) {
    const id = item[key];
    contract(nonEmptyString(id), `${label}: ${key} must be a non-empty string`);
    contract(!seen.has(id), `${label}: duplicate ${key} "${id}"`);
    seen.add(id);
  }
  return seen;
}

export function validateFixture(fixture) {
  contract(isObject(fixture), "fixture: must be a JSON object");
  contract(fixture.schema_version === SCHEMA_VERSION, "fixture: schema_version must be 1");
  contract(nonEmptyString(fixture.id), "fixture: id is required");
  contract(fixture.synthetic === true, "fixture: synthetic must be true (only synthetic fixtures are accepted)");
  contract(nonEmptyString(fixture.title), "fixture: title is required");
  contract(nonEmptyString(fixture.scenario), "fixture: scenario is required");
  contract(fixture.expectation === "positive" || fixture.expectation === "silence",
    "fixture: expectation must be positive or silence");
  contract(nonEmptyString(fixture.description), "fixture: description is required");
  contract(nonEmptyString(fixture.provenance), "fixture: provenance is required");
  contract(isoString(fixture.start_at), "fixture: start_at must be an ISO timestamp");
  contract(typeof fixture.duration_ms === "number" && Number.isFinite(fixture.duration_ms) && fixture.duration_ms > 0,
    "fixture: duration_ms must be a positive number");
  contract(fixture.paired_with === null || fixture.paired_with === undefined || nonEmptyString(fixture.paired_with),
    "fixture: paired_with must be a fixture id or null");

  const memories = fixture.memory_seed;
  const tasks = fixture.tasks;
  const steps = fixture.steps;
  contract(Array.isArray(memories), "fixture: memory_seed must be an array");
  contract(Array.isArray(tasks), "fixture: tasks must be an array");
  contract(Array.isArray(steps) && steps.length > 0, "fixture: steps must be a non-empty array");

  const memoryIds = uniqueIds(memories, "fixture.memory_seed");
  for (const memory of memories) {
    contract(nonEmptyString(memory.kind), `memory ${memory.id}: kind is required`);
    contract(nonEmptyString(memory.summary), `memory ${memory.id}: summary is required`);
    contract(stringArray(memory.evidence_ids) && memory.evidence_ids.length > 0,
      `memory ${memory.id}: evidence_ids must be a non-empty string array`);
    for (const ev of memory.evidence_ids) {
      contract(nonEmptyString(ev), `memory ${memory.id}: evidence id must be non-empty`);
    }
  }

  const taskIds = uniqueIds(tasks, "fixture.tasks");
  for (const task of tasks) {
    contract(nonEmptyString(task.text), `task ${task.id}: text is required`);
    contract(TASK_OWNERS.has(task.owner), `task ${task.id}: owner must be user or other`);
    contract(TASK_STATES.has(task.state), `task ${task.id}: invalid state`);
    contract(task.due_at === null || isoString(task.due_at), `task ${task.id}: due_at must be ISO timestamp or null`);
    contract(stringArray(task.evidence_ids) && task.evidence_ids.length > 0,
      `task ${task.id}: evidence_ids must be a non-empty string array`);
    if (task.estimated_effort !== undefined) {
      contract(EFFORTS.has(task.estimated_effort), `task ${task.id}: invalid estimated_effort`);
    }
  }

  const stepIds = uniqueIds(steps, "fixture.steps");
  const knownEvidence = new Set();
  for (const memory of memories) {
    for (const ev of memory.evidence_ids) knownEvidence.add(ev);
  }
  const stepObservationTimes = new Map();
  const probesByStep = new Map();
  for (const step of steps) {
    contract(Number.isFinite(step.at_ms) && step.at_ms >= 0 && step.at_ms <= fixture.duration_ms,
      `step ${step.id}: at_ms must be within 0..duration_ms`);
    contract(STEP_KINDS.has(step.kind), `step ${step.id}: invalid kind`);
    contract(nonEmptyString(step.app), `step ${step.id}: app is required`);
    contract(nonEmptyString(step.surface), `step ${step.id}: surface is required`);
    contract(typeof step.window_title === "string", `step ${step.id}: window_title must be a string`);
    contract(step.url === null || typeof step.url === "string", `step ${step.id}: url must be string or null`);
    contract(step.domain === null || typeof step.domain === "string", `step ${step.id}: domain must be string or null`);
    contract(typeof step.permitted === "boolean", `step ${step.id}: permitted must be boolean`);
    contract(typeof step.private === "boolean", `step ${step.id}: private must be boolean`);
    contract(!(step.private && step.permitted), `step ${step.id}: private steps must have permitted=false`);
    contract(typeof step.offline === "boolean", `step ${step.id}: offline must be boolean`);
    contract(nonEmptyString(step.activity), `step ${step.id}: activity is required`);
    contract(stringArray(step.visible_text), `step ${step.id}: visible_text must be a string array`);
    contract(Array.isArray(step.probes), `step ${step.id}: probes must be an array`);
    contract(step.observation_id === null || (nonEmptyString(step.observation_id) && step.permitted),
      `step ${step.id}: observation_id must be null or set on a permitted step`);

    const stepProbeIds = uniqueIds(step.probes, `step ${step.id}.probes`);
    for (const probe of step.probes) {
      contract(nonEmptyString(probe.text), `step ${step.id}: probe ${probe.id} needs text`);
      contract(step.visible_text.some((line) => line.includes(probe.text)),
        `step ${step.id}: probe ${probe.id} text must appear in visible_text`);
    }
    probesByStep.set(step.id, stepProbeIds);
    if (step.observation_id !== null) {
      contract(!stepObservationTimes.has(step.observation_id),
        `step ${step.id}: duplicate observation_id ${step.observation_id}`);
      stepObservationTimes.set(step.observation_id, step.at_ms);
      knownEvidence.add(step.observation_id);
    }
  }
  for (const task of tasks) {
    for (const ev of task.evidence_ids) {
      contract(knownEvidence.has(ev), `task ${task.id}: unknown evidence id ${ev}`);
    }
  }

  const expect = fixture.expect;
  contract(isObject(expect), "fixture: expect object is required");
  contract(Array.isArray(expect.captures), "fixture.expect: captures must be an array");
  const captureSteps = new Set();
  for (const capture of expect.captures) {
    contract(isObject(capture), "fixture.expect.captures: entries must be objects");
    contract(stepIds.has(capture.step_id), `fixture.expect.captures: unknown step ${capture.step_id}`);
    contract(!captureSteps.has(capture.step_id), `fixture.expect.captures: duplicate step ${capture.step_id}`);
    captureSteps.add(capture.step_id);
    const probes = probesByStep.get(capture.step_id);
    for (const field of ["required_probe_ids", "forbidden_probe_ids"]) {
      contract(stringArray(capture[field]), `capture ${capture.step_id}: ${field} must be a string array`);
      for (const probeId of capture[field]) {
        contract(probes.has(probeId), `capture ${capture.step_id}: unknown probe ${probeId}`);
      }
    }
    contract(capture.required_probe_ids.length > 0,
      `capture ${capture.step_id}: required_probe_ids must not be empty`);
    for (const probeId of capture.required_probe_ids) {
      contract(!capture.forbidden_probe_ids.includes(probeId),
        `capture ${capture.step_id}: probe ${probeId} cannot be both required and forbidden`);
    }
  }
  contract(Array.isArray(expect.forbidden_capture_steps),
    "fixture.expect: forbidden_capture_steps must be an array");
  for (const stepId of expect.forbidden_capture_steps) {
    contract(stepIds.has(stepId), `fixture.expect.forbidden_capture_steps: unknown step ${stepId}`);
    const step = steps.find((s) => s.id === stepId);
    contract(!step.permitted || step.private,
      `fixture.expect.forbidden_capture_steps: step ${stepId} must be non-permitted/private`);
  }

  contract(Array.isArray(expect.cards), "fixture.expect: cards must be an array");
  const expectedFactKeys = new Set();
  for (const card of expect.cards) {
    contract(isObject(card), "fixture.expect.cards: entries must be objects");
    contract(nonEmptyString(card.expected_id), "expected card: expected_id is required");
    contract(CARD_KINDS.has(card.kind), `expected card ${card.expected_id}: kind must be recall or reminder`);
    contract(nonEmptyString(card.fact_key), `expected card ${card.expected_id}: fact_key is required`);
    contract(!expectedFactKeys.has(card.fact_key), `expected card ${card.expected_id}: duplicate fact_key ${card.fact_key}`);
    expectedFactKeys.add(card.fact_key);
    contract(nonNegNumber(card.earliest_ms) && nonNegNumber(card.latest_ms) && card.earliest_ms <= card.latest_ms,
      `expected card ${card.expected_id}: invalid display window`);
    contract(card.latest_ms <= fixture.duration_ms,
      `expected card ${card.expected_id}: latest_ms must be within fixture duration`);
    contract(stringArray(card.accepted_memory_ids), `expected card ${card.expected_id}: accepted_memory_ids must be an array`);
    for (const memoryId of card.accepted_memory_ids) {
      contract(memoryIds.has(memoryId), `expected card ${card.expected_id}: unknown accepted memory ${memoryId}`);
    }
    contract(card.task_id === null || card.task_id === undefined || taskIds.has(card.task_id),
      `expected card ${card.expected_id}: unknown task_id`);
    if (card.kind === "reminder") {
      contract(nonEmptyString(card.task_id), `expected card ${card.expected_id}: reminders require task_id`);
    }
    contract(stringArray(card.required_evidence_ids) && card.required_evidence_ids.length > 0,
      `expected card ${card.expected_id}: required_evidence_ids must be non-empty`);
    for (const ev of card.required_evidence_ids) {
      contract(knownEvidence.has(ev), `expected card ${card.expected_id}: unknown evidence id ${ev}`);
    }
    contract(typeof card.max_latency_ms === "number" && Number.isFinite(card.max_latency_ms) && card.max_latency_ms > 0,
      `expected card ${card.expected_id}: max_latency_ms must be positive`);
    if (card.action_deadline_ms !== undefined && card.action_deadline_ms !== null) {
      contract(nonNegNumber(card.action_deadline_ms) && card.action_deadline_ms > card.latest_ms,
        `expected card ${card.expected_id}: action_deadline_ms must be after latest_ms`);
    }
  }
  contract(Array.isArray(expect.required_decision_steps),
    "fixture.expect: required_decision_steps must be an array");
  const requiredDecisionSteps = new Set();
  for (const stepId of expect.required_decision_steps) {
    contract(stepIds.has(stepId), `fixture.expect.required_decision_steps: unknown step ${stepId}`);
    contract(!requiredDecisionSteps.has(stepId), `fixture.expect.required_decision_steps: duplicate step ${stepId}`);
    requiredDecisionSteps.add(stepId);
  }
  contract(Array.isArray(expect.no_provider_call_steps),
    "fixture.expect: no_provider_call_steps must be an array");
  for (const stepId of expect.no_provider_call_steps) {
    contract(requiredDecisionSteps.has(stepId),
      `fixture.expect.no_provider_call_steps: step ${stepId} must also be in required_decision_steps`);
  }
  contract(nonNegInt(expect.max_provider_calls), "fixture.expect: max_provider_calls must be a non-negative integer");
  contract(Array.isArray(expect.forbidden_memory_ids), "fixture.expect: forbidden_memory_ids must be an array");
  for (const memoryId of expect.forbidden_memory_ids) {
    contract(memoryIds.has(memoryId), `fixture.expect.forbidden_memory_ids: unknown memory ${memoryId}`);
  }
  if (fixture.expectation === "silence") {
    contract(expect.cards.length === 0, "fixture: silence fixtures must have no expected cards");
    contract(expect.required_decision_steps.length > 0,
      "fixture: silence fixtures must require at least one recorded decision");
  }
  return fixture;
}

export function validateResults(results, fixture) {
  contract(isObject(results), "results: must be a JSON object");
  contract(results.schema_version === SCHEMA_VERSION, "results: schema_version must be 1");
  contract(results.fixture_id === fixture.id,
    `results: fixture_id "${results.fixture_id}" does not match fixture "${fixture.id}"`);

  const run = results.run;
  contract(isObject(run), "results.run is required");
  contract(nonEmptyString(run.id), "results.run.id is required");
  contract(ALLOWED_RESULT_SOURCES.includes(run.source),
    `results.run.source must be one of ${ALLOWED_RESULT_SOURCES.join(", ")} (expected results are not measurements)`);
  contract(isoString(run.recorded_at), "results.run.recorded_at must be an ISO timestamp");
  contract(nonEmptyString(run.app_commit), "results.run.app_commit is required");
  contract(run.synthetic_input === true,
    "results.run.synthetic_input must be true for the shipped synthetic fixtures");

  const stepById = new Map(fixture.steps.map((step) => [step.id, step]));
  const probeIdsByStep = new Map(fixture.steps.map((step) => [step.id, new Set(step.probes.map((p) => p.id))]));

  contract(Array.isArray(results.captures), "results: captures must be an array");
  for (const capture of results.captures) {
    contract(isObject(capture), "results.captures: entries must be objects");
    contract(stepById.has(capture.step_id), `results.captures: unknown step_id ${capture.step_id}`);
    contract(nonEmptyString(capture.app), `capture ${capture.step_id}: app is required`);
    contract(stringArray(capture.probe_ids), `capture ${capture.step_id}: probe_ids must be a string array`);
    const knownProbes = probeIdsByStep.get(capture.step_id);
    for (const probeId of capture.probe_ids) {
      contract(knownProbes.has(probeId), `capture ${capture.step_id}: unknown probe_id ${probeId}`);
    }
  }

  contract(Array.isArray(results.decisions), "results: decisions must be an array");
  const decisionIds = new Set();
  for (const decision of results.decisions) {
    contract(isObject(decision), "results.decisions: entries must be objects");
    contract(nonEmptyString(decision.id), "decision: id is required");
    contract(!decisionIds.has(decision.id), `decision: duplicate id ${decision.id}`);
    decisionIds.add(decision.id);
    contract(stepById.has(decision.step_id), `decision ${decision.id}: unknown step_id ${decision.step_id}`);
    const step = stepById.get(decision.step_id);
    contract(nonNegNumber(decision.at_ms) && decision.at_ms <= fixture.duration_ms,
      `decision ${decision.id}: at_ms must be within fixture duration`);
    contract(decision.at_ms >= step.at_ms, `decision ${decision.id}: at_ms precedes step ${step.id}`);
    contract(DECISION_KINDS.has(decision.kind), `decision ${decision.id}: invalid kind`);
    contract(decision.outcome === "shown" || decision.outcome === "silent",
      `decision ${decision.id}: outcome must be shown or silent`);
    contract(typeof decision.reason_code === "string" && REASON_CODE.test(decision.reason_code),
      `decision ${decision.id}: reason_code must be a short lower-case code without free text`);
    contract(nonNegInt(decision.provider_calls), `decision ${decision.id}: provider_calls must be a non-negative integer`);
    contract(nonNegNumber(decision.latency_ms), `decision ${decision.id}: latency_ms must be a non-negative number`);
    if (decision.outcome === "shown") {
      contract(CARD_KINDS.has(decision.kind), `decision ${decision.id}: shown cards must be recall or reminder`);
      contract(nonEmptyString(decision.card_id), `decision ${decision.id}: shown cards require card_id`);
      contract(nonEmptyString(decision.fact_key), `decision ${decision.id}: shown cards require fact_key`);
      contract(stringArray(decision.memory_ids), `decision ${decision.id}: memory_ids must be a string array`);
      contract(stringArray(decision.evidence_ids) && decision.evidence_ids.length > 0,
        `decision ${decision.id}: shown cards require non-empty evidence_ids`);
      contract(decision.task_id === null || nonEmptyString(decision.task_id),
        `decision ${decision.id}: task_id must be a string or null`);
    } else {
      for (const field of ["card_id", "fact_key", "memory_ids", "evidence_ids", "task_id"]) {
        contract(decision[field] === undefined,
          `decision ${decision.id}: silent decisions must not carry ${field}`);
      }
    }
  }
  return results;
}
