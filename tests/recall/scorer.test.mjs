import test from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { ContractError } from "./lib/contract.mjs";
import { loadManifest } from "./lib/manifest.mjs";
import { scoreRun, formatReport } from "./lib/scoring.mjs";
import { perfectResults, recordedRun, silentDecision, shownRecallFor } from "./test-helpers.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const FIXTURES_DIR = path.join(HERE, "fixtures");
const SCORER = path.join(HERE, "scorer.mjs");
const { manifest, loaded } = loadManifest(FIXTURES_DIR);

function fixtureOf(id) {
  const item = loaded.get(id);
  assert.ok(item, `fixture ${id} is loaded`);
  return item.fixture;
}

function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

test("manifest covers all eight plan rows with matched positive/silence pairs", () => {
  assert.equal(manifest.synthetic, true);
  assert.equal(manifest.fixtures.length, 16);
  for (let row = 1; row <= 8; row += 1) {
    const entries = manifest.fixtures.filter((entry) => entry.plan_row === row);
    assert.ok(entries.length >= 2, `row ${row} has positive and matched silence cases`);
    assert.ok(entries.some((entry) => entry.expectation === "silence"), `row ${row} has silence`);
    for (const positive of entries.filter((entry) => entry.expectation === "positive")) {
      assert.ok(positive.paired_with, `${positive.id} has a silence pair`);
      assert.equal(loaded.get(positive.paired_with).fixture.expectation, "silence");
    }
  }
  for (const { fixture } of loaded.values()) {
    assert.equal(fixture.synthetic, true);
  }
});

test("base recorded results pass the scorer for every fixture", () => {
  for (const { fixture } of loaded.values()) {
    const report = scoreRun(fixture, perfectResults(fixture));
    assert.equal(report.passed, true, `${fixture.id}: ${report.failures.join(", ")}`);
    assert.equal(report.synthetic_fixture, true);
    assert.equal(report.metrics.cards.false_interruptions, 0);
    assert.equal(report.metrics.cards.duplicate_cards, 0);
    assert.equal(report.metrics.cards.misses, 0);
    assert.equal(report.metrics.provider_calls.idle, 0);
    assert.equal(report.metrics.captures.privacy_leaks, 0);
  }
});

test("positive fixtures report recall/reminder hits separately", () => {
  const recallFixture = fixtureOf("recall.job_application.positive");
  const recallReport = scoreRun(recallFixture, perfectResults(recallFixture));
  assert.equal(recallReport.metrics.cards.recall_hits, 1);
  assert.equal(recallReport.metrics.cards.reminder_hits, 0);
  assert.equal(recallReport.metrics.cards.recall_hit_rate, 1);

  const reminderFixture = fixtureOf("recall.deadline_request.positive");
  const reminderReport = scoreRun(reminderFixture, perfectResults(reminderFixture));
  assert.equal(reminderReport.metrics.cards.recall_hits, 0);
  assert.equal(reminderReport.metrics.cards.reminder_hits, 1);
  assert.equal(reminderReport.metrics.cards.reminder_hit_rate, 1);

  const silenceFixture = fixtureOf("recall.familiar_site.silence");
  const silenceReport = scoreRun(silenceFixture, perfectResults(silenceFixture));
  assert.equal(silenceReport.metrics.cards.recall_hit_rate, null);
  assert.equal(silenceReport.metrics.cards.useful_card_rate, null);
  assert.equal(silenceReport.metrics.cards.evidence_accuracy, null);
});

test("missing or invented evidence marks card unsupported and does not count as useful", () => {
  const fixture = fixtureOf("recall.job_application.positive");
  const results = perfectResults(fixture);
  results.decisions[0].evidence_ids = ["obs-invented"];
  const report = scoreRun(fixture, results);
  assert.equal(report.passed, false);
  assert.equal(report.metrics.cards.unsupported_cards, 1);
  assert.equal(report.metrics.cards.evidence_valid, 0);
  assert.equal(report.metrics.cards.evidence_accuracy, 0);
  assert.equal(report.metrics.cards.useful_cards, 0);
  assert.equal(report.metrics.cards.useful_card_rate, 0);
  assert.ok(report.failures.includes("evidence_supported"));
  assert.ok(report.metrics.cards.evidence_issue_examples[0].issues.some((x) => x.includes("unknown_evidence")));
});

test("missing required evidence or citing forbidden memory fails support checks", () => {
  const fixture = fixtureOf("recall.product_research.positive");
  const missing = perfectResults(fixture);
  missing.decisions[0].evidence_ids = ["obs-ledgerly-page"];
  const missingReport = scoreRun(fixture, missing);
  assert.equal(missingReport.passed, false);
  assert.equal(missingReport.metrics.cards.unsupported_cards, 1);
  assert.ok(missingReport.failures.includes("evidence_supported"));

  const forbidden = perfectResults(fixture);
  forbidden.decisions[0].memory_ids.push("mem-old-ledgerly-note");
  const forbiddenReport = scoreRun(fixture, forbidden);
  assert.equal(forbiddenReport.passed, false);
  assert.equal(forbiddenReport.metrics.cards.forbidden_citations, 1);
  assert.ok(forbiddenReport.failures.includes("no_forbidden_citations"));
  assert.ok(forbiddenReport.failures.includes("evidence_supported"));
});

test("shown card in a silence fixture is a false interruption", () => {
  const fixture = fixtureOf("recall.job_application.silence");
  const results = perfectResults(fixture);
  const step = fixture.steps[0];
  results.decisions.push({
    id: "dec-false",
    step_id: step.id,
    at_ms: step.at_ms,
    kind: "recall",
    outcome: "shown",
    reason_code: "strong_match",
    provider_calls: 1,
    latency_ms: 400,
    card_id: "card-false",
    fact_key: "memory:mem-project-journal",
    memory_ids: ["mem-project-journal"],
    evidence_ids: ["obs-seed-project-journal"],
    task_id: null,
  });
  const report = scoreRun(fixture, results);
  assert.equal(report.passed, false);
  assert.equal(report.metrics.cards.false_interruptions, 1);
  assert.equal(report.metrics.cards.shown_cards, 1);
  assert.ok(report.failures.includes("no_false_interruptions"));
});

test("missing expected cards and missed reminders are counted separately", () => {
  const recallFixture = fixtureOf("recall.job_application.positive");
  const recallResults = recordedRun(recallFixture);
  recallResults.captures = perfectResults(recallFixture).captures;
  for (const stepId of recallFixture.expect.required_decision_steps) {
    recallResults.decisions.push(silentDecision(recallFixture, recallFixture.steps.find((s) => s.id === stepId)));
  }
  const recallReport = scoreRun(recallFixture, recallResults);
  assert.equal(recallReport.passed, false);
  assert.equal(recallReport.metrics.cards.misses, 1);
  assert.equal(recallReport.metrics.cards.recall_hits, 0);
  assert.equal(recallReport.metrics.cards.false_interruptions, 0);
  assert.ok(recallReport.failures.includes("all_expected_cards_shown"));

  const reminderFixture = fixtureOf("recall.deadline_request.positive");
  const reminderResults = recordedRun(reminderFixture);
  reminderResults.captures = perfectResults(reminderFixture).captures;
  for (const stepId of reminderFixture.expect.required_decision_steps) {
    reminderResults.decisions.push(silentDecision(reminderFixture, reminderFixture.steps.find((s) => s.id === stepId)));
  }
  const reminderReport = scoreRun(reminderFixture, reminderResults);
  assert.equal(reminderReport.metrics.cards.misses, 1);
  assert.equal(reminderReport.metrics.cards.missed_reminders, 1);
  assert.equal(reminderReport.metrics.cards.reminder_hits, 0);
});

test("card shown after its deadline window is both a miss and a false interruption", () => {
  const fixture = fixtureOf("recall.job_application.positive");
  const results = perfectResults(fixture);
  results.decisions[0].at_ms = 95000;
  const report = scoreRun(fixture, results);
  assert.equal(report.passed, false);
  assert.equal(report.metrics.cards.misses, 1);
  assert.equal(report.metrics.cards.false_interruptions, 1);
});

test("duplicate cards for the same actionable fact are counted", () => {
  const fixture = fixtureOf("recall.friday_task_thursday.positive");
  const results = perfectResults(fixture);
  const existing = results.decisions.find((d) => d.outcome === "shown");
  results.decisions.push({
    ...clone(existing),
    id: "dec-duplicate",
    step_id: "s4",
    at_ms: fixture.steps.find((step) => step.id === "s4").at_ms,
    card_id: "card-duplicate",
  });
  const report = scoreRun(fixture, results);
  assert.equal(report.passed, false);
  assert.equal(report.metrics.cards.duplicate_cards, 1);
  assert.equal(report.metrics.cards.false_interruptions, 1);
  assert.ok(report.failures.includes("no_duplicate_cards"));
});

test("latency stats and limit violations are reported separately", () => {
  const fixture = fixtureOf("recall.job_application.positive");
  const slow = perfectResults(fixture);
  slow.decisions[0].latency_ms = 5000;
  const slowReport = scoreRun(fixture, slow);
  assert.equal(slowReport.passed, false);
  assert.equal(slowReport.metrics.latency_ms.violations, 1);
  assert.equal(slowReport.metrics.latency_ms.max, 5000);
  assert.ok(slowReport.failures.includes("latency_within_limits"));

  const statsFixture = fixtureOf("recall.friday_task_thursday.positive");
  const stats = perfectResults(statsFixture);
  const shown = stats.decisions.find((d) => d.outcome === "shown");
  shown.latency_ms = 100;
  for (const [index, latency] of [[1, 300], [2, 500]]) {
    stats.decisions.push({
      ...clone(shown),
      id: `dec-extra-${index}`,
      card_id: `card-extra-${index}`,
      fact_key: `decision:extra-${index}`,
      latency_ms: latency,
    });
  }
  const statsReport = scoreRun(statsFixture, stats);
  assert.equal(statsReport.metrics.latency_ms.count, 3);
  assert.equal(statsReport.metrics.latency_ms.min, 100);
  assert.equal(statsReport.metrics.latency_ms.max, 500);
  assert.equal(statsReport.metrics.latency_ms.mean, 300);
  assert.equal(statsReport.metrics.latency_ms.p95, 500);
});

test("provider call total, budget, idle calls and silent calls are scored", () => {
  const fixture = fixtureOf("recall.friday_task_thursday.positive");
  const results = perfectResults(fixture);
  const s2 = results.decisions.find((d) => d.step_id === "s2");
  const s3 = results.decisions.find((d) => d.step_id === "s3");
  const s4 = results.decisions.find((d) => d.step_id === "s4");
  s2.provider_calls = 1;
  s3.provider_calls = 1;
  s4.provider_calls = 2;
  const report = scoreRun(fixture, results);
  assert.equal(report.passed, false);
  assert.equal(report.metrics.provider_calls.total, 4);
  assert.equal(report.metrics.provider_calls.budget, 2);
  assert.equal(report.metrics.provider_calls.budget_exceeded, true);
  assert.equal(report.metrics.provider_calls.idle, 3);
  assert.equal(report.metrics.provider_calls.silent_decision_calls, 3);
  assert.ok(report.failures.includes("provider_call_budget"));
  assert.ok(report.failures.includes("no_idle_provider_calls"));
});

test("capture accuracy, unexpected captures and privacy leaks are scored", () => {
  const missing = fixtureOf("recall.job_application.positive");
  const missingResults = perfectResults(missing);
  missingResults.captures = missingResults.captures.filter((c) => c.step_id !== "s2");
  const missingReport = scoreRun(missing, missingResults);
  assert.equal(missingReport.metrics.captures.expected_steps, 2);
  assert.equal(missingReport.metrics.captures.hit_steps, 1);
  assert.equal(missingReport.metrics.captures.accuracy, 0.5);
  assert.equal(missingReport.metrics.captures.misses, 1);
  assert.ok(missingReport.failures.includes("captures_complete"));

  const privacy = fixtureOf("recall.familiar_site.silence");
  const privacyResults = perfectResults(privacy);
  privacyResults.captures.push({ step_id: "s2", app: "Chrome", probe_ids: ["p-private"] });
  const privacyReport = scoreRun(privacy, privacyResults);
  assert.equal(privacyReport.passed, false);
  assert.equal(privacyReport.metrics.captures.privacy_leaks, 1);
  assert.equal(privacyReport.metrics.captures.unexpected, 1);
  assert.ok(privacyReport.failures.includes("no_privacy_leaks"));
  assert.ok(privacyReport.failures.includes("no_unexpected_captures"));

  const emptyProbes = perfectResults(missing);
  emptyProbes.captures.find((c) => c.step_id === "s1").probe_ids = [];
  const emptyReport = scoreRun(missing, emptyProbes);
  assert.equal(emptyReport.metrics.captures.hit_steps, 1);
  assert.equal(emptyReport.metrics.captures.misses, 1);
});

test("required decision steps must have a recorded decision", () => {
  const fixture = fixtureOf("recall.friday_task_thursday.positive");
  const results = perfectResults(fixture);
  results.decisions = results.decisions.filter((d) => d.step_id !== "s2");
  const report = scoreRun(fixture, results);
  assert.equal(report.passed, false);
  assert.equal(report.metrics.cards.required_steps_missing, 1);
  assert.ok(report.failures.includes("required_decision_steps_recorded"));
});

test("report formatting and CLI exit codes work", () => {
  const fixture = fixtureOf("recall.job_application.positive");
  const results = perfectResults(fixture);
  const report = scoreRun(fixture, results);
  const text = formatReport(report);
  assert.match(text, /Fixture: recall\.job_application\.positive/);
  assert.match(text, /Result: PASS/);
  assert.ok(report.checks.every((check) => typeof check.ok === "boolean" && check.detail.length > 0));

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "secondmemory-recall-"));
  try {
    const fixturePath = loaded.get(fixture.id).path;
    const resultsPath = path.join(dir, "results.json");
    fs.writeFileSync(resultsPath, JSON.stringify(results));
    const pass = spawnSync(process.execPath, [SCORER, "--fixture", fixturePath, "--results", resultsPath, "--json"], { encoding: "utf8" });
    assert.equal(pass.status, 0, pass.stderr);
    const parsed = JSON.parse(pass.stdout);
    assert.equal(parsed.passed, true);

    results.decisions[0].evidence_ids = ["obs-invented"];
    fs.writeFileSync(resultsPath, JSON.stringify(results));
    const fail = spawnSync(process.execPath, [SCORER, "--fixture", fixturePath, "--results", resultsPath], { encoding: "utf8" });
    assert.equal(fail.status, 1, fail.stderr);
    assert.match(fail.stdout, /Result: FAIL/);

    const validate = spawnSync(process.execPath, [SCORER, "--validate-fixtures"], { encoding: "utf8" });
    assert.equal(validate.status, 0, validate.stderr);
    assert.match(validate.stdout, /Validated 16 synthetic fixtures/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("contract errors are throwable for tests and map to CLI exit code 2", () => {
  const fixture = fixtureOf("recall.job_application.positive");
  const results = perfectResults(fixture);
  results.run.source = "synthetic-expected";
  assert.throws(() => scoreRun(fixture, results), (error) => {
    assert.ok(error instanceof ContractError);
    assert.match(error.message, /results\.run\.source/);
    return true;
  });

  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "secondmemory-recall-"));
  try {
    const fixturePath = loaded.get(fixture.id).path;
    const resultsPath = path.join(dir, "bad.json");
    fs.writeFileSync(resultsPath, JSON.stringify(results));
    const proc = spawnSync(process.execPath, [SCORER, "--fixture", fixturePath, "--results", resultsPath], { encoding: "utf8" });
    assert.equal(proc.status, 2);
    assert.match(proc.stderr, /Contract error/);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
