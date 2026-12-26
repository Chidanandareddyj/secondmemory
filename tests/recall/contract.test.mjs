import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { ContractError, validateFixture, validateResults } from "./lib/contract.mjs";
import { loadManifest } from "./lib/manifest.mjs";
import { scoreRun } from "./lib/scoring.mjs";
import { perfectResults } from "./test-helpers.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const { loaded } = loadManifest(path.join(HERE, "fixtures"));

function fixtureOf(id) {
  return loaded.get(id).fixture;
}

function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

test("fixture validation rejects non-synthetic fixtures and malformed expectations", () => {
  const fixture = fixtureOf("recall.job_application.positive");
  const nonSynthetic = clone(fixture);
  nonSynthetic.synthetic = false;
  assert.throws(() => validateFixture(nonSynthetic), ContractError);

  const badExpectation = clone(fixture);
  badExpectation.expectation = "recall";
  assert.throws(() => validateFixture(badExpectation), ContractError);

  const silenceWithCard = clone(fixtureOf("recall.job_application.silence"));
  silenceWithCard.expect.cards = clone(fixture.expect.cards);
  assert.throws(() => validateFixture(silenceWithCard), ContractError);

  const unknownProbe = clone(fixture);
  unknownProbe.expect.captures[0].required_probe_ids = ["p-does-not-exist"];
  assert.throws(() => validateFixture(unknownProbe), ContractError);

  const privatePermitted = clone(fixture);
  privatePermitted.steps[0].private = true;
  assert.throws(() => validateFixture(privatePermitted), ContractError);

  const invalidCaptureStep = clone(fixtureOf("recall.familiar_site.silence"));
  invalidCaptureStep.expect.forbidden_capture_steps = ["s1"];
  assert.throws(() => validateFixture(invalidCaptureStep), ContractError);
});

test("manifest validation rejects a positive fixture without a matched silence pair", () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "secondmemory-manifest-"));
  try {
    const fixture = fixtureOf("recall.job_application.positive");
    const unpaired = clone(fixture);
    unpaired.paired_with = null;
    fs.writeFileSync(path.join(dir, "01.json"), JSON.stringify(unpaired));
    const manifest = {
      schema_version: 1,
      synthetic: true,
      fixtures: [{
        id: unpaired.id,
        file: "01.json",
        scenario: unpaired.scenario,
        plan_row: unpaired.plan_row,
        expectation: "positive",
        paired_with: null,
      }],
    };
    fs.writeFileSync(path.join(dir, "manifest.json"), JSON.stringify(manifest));
    assert.throws(() => loadManifest(dir), ContractError);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("results validation rejects mismatched fixture, false provenance and malformed decisions", () => {
  const fixture = fixtureOf("recall.job_application.positive");
  const base = perfectResults(fixture);

  const wrongFixture = clone(base);
  wrongFixture.fixture_id = "recall.other";
  assert.throws(() => validateResults(wrongFixture, fixture), ContractError);

  const syntheticInputFalse = clone(base);
  syntheticInputFalse.run.synthetic_input = false;
  assert.throws(() => validateResults(syntheticInputFalse, fixture), ContractError);

  const freeTextReason = clone(base);
  freeTextReason.decisions[0].reason_code = "because the page says Rust";
  assert.throws(() => validateResults(freeTextReason, fixture), ContractError);

  const badCalls = clone(base);
  badCalls.decisions[0].provider_calls = 1.5;
  assert.throws(() => validateResults(badCalls, fixture), ContractError);

  const noEvidence = clone(base);
  noEvidence.decisions[0].evidence_ids = [];
  assert.throws(() => validateResults(noEvidence, fixture), ContractError);

  const beforeStep = clone(base);
  beforeStep.decisions[0].at_ms = -1;
  assert.throws(() => validateResults(beforeStep, fixture), ContractError);

  const unknownProbe = clone(base);
  unknownProbe.captures[0].probe_ids = ["p-unknown"];
  assert.throws(() => validateResults(unknownProbe, fixture), ContractError);

  const unknownStep = clone(base);
  unknownStep.decisions[0].step_id = "s-missing";
  assert.throws(() => validateResults(unknownStep, fixture), ContractError);

  const duplicateDecisionId = clone(base);
  duplicateDecisionId.decisions.push(clone(duplicateDecisionId.decisions[0]));
  assert.throws(() => validateResults(duplicateDecisionId, fixture), ContractError);
});

test("production-aligned Friday ticks and silence decision budgets are preserved", () => {
  const friday = fixtureOf("recall.friday_task_thursday.positive");
  assert.deepEqual(friday.steps.map((step) => [step.id, step.at_ms]), [
    ["s1", 0],
    ["s2", 3000000],
    ["s3", 3900000],
    ["s4", 4200000],
  ]);
  assert.equal(friday.expect.cards[0].earliest_ms, 3900000);
  assert.equal(friday.expect.cards[0].latest_ms, 10800000);
  assert.deepEqual(friday.expect.no_provider_call_steps, ["s2", "s4"]);

  const expectedBudgets = new Map([
    ["recall.job_application.silence", 2],
    ["recall.coding_error.silence", 2],
    ["recall.product_research.silence", 2],
    ["recall.unfinished_work.silence", 2],
    ["recall.documentation.silence", 2],
    ["recall.familiar_site.silence", 2],
    ["recall.unrelated_app_switch.silence", 4],
    ["recall.deadline_request.silence", 1],
    ["recall.friday_task_thursday.silence", 0],
  ]);
  for (const [id, budget] of expectedBudgets) {
    assert.equal(fixtureOf(id).expect.max_provider_calls, budget, id);
  }
});

test("future evidence, unknown citations and unknown tasks are scored as unsupported", () => {
  const fixture = clone(fixtureOf("recall.job_application.positive"));
  const futureStep = clone(fixture.steps[1]);
  futureStep.id = "s3";
  futureStep.at_ms = 120000;
  futureStep.observation_id = "obs-future";
  futureStep.probes = [{ id: "p-future", text: "Future observation" }];
  futureStep.visible_text = ["Future observation"];
  fixture.steps.push(futureStep);

  const future = perfectResults(fixture);
  future.decisions[0].evidence_ids.push("obs-future");
  const futureReport = scoreRun(fixture, future);
  assert.equal(futureReport.passed, false);
  assert.ok(futureReport.metrics.cards.evidence_issue_examples[0].issues
    .some((issue) => issue.includes("future_evidence:obs-future")));

  const unknownMemory = perfectResults(fixture);
  unknownMemory.decisions[0].memory_ids.push("mem-invented");
  const unknownMemoryReport = scoreRun(fixture, unknownMemory);
  assert.equal(unknownMemoryReport.passed, false);
  assert.ok(unknownMemoryReport.metrics.cards.evidence_issue_examples[0].issues
    .some((issue) => issue.includes("unknown_memory:mem-invented")));

  const unknownTask = perfectResults(fixture);
  unknownTask.decisions[0].task_id = "task-invented";
  const unknownTaskReport = scoreRun(fixture, unknownTask);
  assert.equal(unknownTaskReport.passed, false);
  assert.ok(unknownTaskReport.metrics.cards.evidence_issue_examples[0].issues
    .some((issue) => issue.includes("unknown_task:task-invented")));
});
