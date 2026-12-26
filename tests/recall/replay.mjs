#!/usr/bin/env node
// Synthetic recall replay runner and scorer bridge.
//
// --check validates fixtures and harness self-tests. --score reads existing
// observed results. --run executes the production replay with a selected model
// policy; it never fills results from fixture expectations.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import process from "node:process";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { loadManifest } from "./lib/manifest.mjs";
import { evaluateFiles } from "./scorer.mjs";
import { formatReport } from "./lib/scoring.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "../..");
const FIXTURES = path.join(HERE, "fixtures");
const POLICIES = new Set(["scripted", "eager", "live"]);

const USAGE = `Usage:
  node tests/recall/replay.mjs --check
  node tests/recall/replay.mjs --score <recorded-results-dir> [--fixture <fixture-id>] [--allow-partial] [--policy scripted|eager]
  node tests/recall/replay.mjs --run [--fixture <fixture-id>] [--policy scripted|eager|live] [--repeat N]

Policies:
  scripted (default)  Cooperative scenario-scripted decisions; checks the
                      production contract, not recommendation quality.
  eager               Adversarial malformed decisions; asserts zero cards and
                      treats positive-fixture misses as the desired rejection.
  live                Sends production prompts to an OpenAI-compatible model.
                      Requires SECOND_MEMORY_LIVE_URL, SECOND_MEMORY_LIVE_MODEL,
                      and SECOND_MEMORY_LIVE_KEY_ENV (the NAME of the env var
                      containing the key). --repeat N is supported. Supermemory
                      stays mocked, so live mode measures model judgement only,
                      not search ranking. Transport failures are excluded from
                      quality totals and are never counted as correct silence.

Result files must be actual rust-pipeline-replay records; fixture expectations
are never used to fill captures, silence, cards, citations, latency, or calls.`;

function command(program, args, extraEnv = {}) {
  const result = spawnSync(program, args, {
    cwd: ROOT,
    stdio: "inherit",
    shell: false,
    env: {
      ...process.env,
      CARGO_TARGET_DIR: process.env.CARGO_TARGET_DIR ?? path.join(os.tmpdir(), "sm-target-replay"),
      SECOND_MEMORY_REPLAY_SYNTHETIC_ONLY: "1",
      ...extraEnv,
    },
  });
  if (result.error) throw result.error;
  return result.status ?? 2;
}

function parse(argv) {
  const options = {
    mode: "check",
    fixture: null,
    allowPartial: false,
    policy: "scripted",
    repeat: 1,
    policySet: false,
    repeatSet: false,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--help" || arg === "-h") {
      options.mode = "help";
    } else if (arg === "--check") {
      options.mode = "check";
    } else if (arg === "--run") {
      options.mode = "run";
    } else if (arg === "--score") {
      options.mode = "score";
      options.resultsDir = argv[++index];
      if (!options.resultsDir) throw new Error("--score requires a recorded results directory");
    } else if (arg === "--fixture") {
      options.fixture = argv[++index];
      if (!options.fixture) throw new Error("--fixture requires a fixture id");
    } else if (arg === "--policy") {
      options.policy = argv[++index];
      options.policySet = true;
      if (!POLICIES.has(options.policy)) throw new Error("--policy must be scripted, eager, or live");
    } else if (arg === "--repeat") {
      const value = argv[++index];
      options.repeat = Number(value);
      options.repeatSet = true;
      if (!Number.isSafeInteger(options.repeat) || options.repeat < 1) {
        throw new Error("--repeat requires a positive integer");
      }
    } else if (arg === "--allow-partial") {
      options.allowPartial = true;
    } else {
      throw new Error(`unknown argument: ${arg}`);
    }
  }
  return options;
}

function check() {
  const fixtureStatus = command(process.execPath, [
    path.join(HERE, "scorer.mjs"),
    "--validate-fixtures",
  ]);
  if (fixtureStatus !== 0) return fixtureStatus;
  const rustStatus = command("cargo", [
    "test",
    "--manifest-path",
    path.join(ROOT, "src-tauri", "Cargo.toml"),
    "recall_replay",
    "--",
    "--nocapture",
  ]);
  if (rustStatus === 0) {
    console.log("Harness self-checks passed. No production replay coverage is claimed by --check; use --run for recorded coverage.");
  }
  return rustStatus;
}

function resultPath(directory, fixtureId) {
  const safe = fixtureId.replace(/[^a-zA-Z0-9._-]/g, "_");
  return path.join(directory, `${safe}.result.json`);
}

function selectedFixtures(options) {
  const { loaded } = loadManifest(FIXTURES);
  const selected = [...loaded.values()].filter(({ entry }) =>
    options.fixture === null || entry.id === options.fixture);
  if (selected.length === 0) throw new Error(`unknown fixture id: ${options.fixture}`);
  return selected;
}

function readObserved(resultsPath, policy = null) {
  const results = JSON.parse(fs.readFileSync(resultsPath, "utf8"));
  if (policy && !String(results.run?.notes ?? "").includes(`policy=${policy}`)) {
    throw new Error(`recorded result ${resultsPath} does not identify policy=${policy} in run.notes`);
  }
  return results;
}

function drops(results) {
  const codes = results.decisions
    .filter((decision) => decision.outcome === "silent")
    .map((decision) => `${decision.step_id}:${decision.reason_code}`);
  return codes.length > 0 ? codes.join(",") : "none";
}

function rightMemoryCited(fixture, results) {
  if (fixture.expect.cards.length === 0) return "n/a";
  const shown = results.decisions.filter((decision) => decision.outcome === "shown");
  const cited = shown.some((decision) => fixture.expect.cards.some((expected) => {
    if (decision.kind !== expected.kind) return false;
    if (expected.task_id && decision.task_id === expected.task_id) return true;
    return expected.accepted_memory_ids.some((id) => decision.memory_ids.includes(id));
  }));
  return cited ? "yes" : "no";
}

function score(options) {
  const directory = path.resolve(ROOT, options.resultsDir);
  if (!fs.existsSync(directory) || !fs.statSync(directory).isDirectory()) {
    throw new Error(`recorded results directory not found: ${directory}`);
  }
  const selected = selectedFixtures(options);

  let scored = 0;
  let failed = 0;
  let misses = 0;
  let missedReminders = 0;
  let falseInterruptions = 0;
  let providerCalls = 0;
  let shownCards = 0;
  const missing = [];
  for (const item of selected) {
    const resultsPath = resultPath(directory, item.entry.id);
    if (!fs.existsSync(resultsPath)) {
      missing.push(item.entry.id);
      continue;
    }
    const observed = readObserved(resultsPath, options.policySet ? options.policy : null);
    const report = evaluateFiles(item.path, resultsPath);
    console.log(formatReport(report));
    console.log(`Drops: ${drops(observed)}`);
    console.log("");
    scored += 1;
    if (!report.passed) failed += 1;
    misses += report.metrics.cards.misses;
    missedReminders += report.metrics.cards.missed_reminders;
    falseInterruptions += report.metrics.cards.false_interruptions;
    providerCalls += report.metrics.provider_calls.total;
    shownCards += report.metrics.cards.shown_cards;
  }

  const expectedCoverage = selected.length;
  const coverage = expectedCoverage === 0 ? 0 : scored / expectedCoverage;
  console.log(`Recorded coverage: ${scored}/${expectedCoverage} fixtures (${Math.round(coverage * 100)}%).`);
  console.log(`Fixture results: passed=${scored - failed}, failed=${failed}.`);
  console.log(`Observed totals: shown cards=${shownCards}, card misses=${misses}, missed reminders=${missedReminders}, false interruptions=${falseInterruptions}, provider calls=${providerCalls}.`);
  if (missing.length > 0) console.log(`Missing recorded results: ${missing.join(", ")}`);
  if (scored === 0) {
    console.error("No recorded results were available; no pipeline metrics were measured.");
    return 2;
  }
  if (failed > 0 || (!options.allowPartial && missing.length > 0)) return 1;
  return 0;
}

function scoreEager(options) {
  const directory = path.resolve(ROOT, options.resultsDir);
  const selected = selectedFixtures(options);
  let failed = 0;
  let malformedCards = 0;
  let misses = 0;
  let missedReminders = 0;
  let falseInterruptions = 0;
  let providerCalls = 0;
  const missing = [];

  for (const item of selected) {
    const resultsPath = resultPath(directory, item.entry.id);
    if (!fs.existsSync(resultsPath)) {
      missing.push(item.entry.id);
      continue;
    }
    const results = readObserved(resultsPath, "eager");
    const report = evaluateFiles(item.path, resultsPath);
    const shown = results.decisions.filter((decision) => decision.outcome === "shown").length;
    const otherFailures = report.failures.filter((failure) =>
      failure !== "all_expected_cards_shown" &&
      !(item.fixture.expectation === "positive" && failure === "provider_call_budget"));
    const passed = shown === 0 && otherFailures.length === 0;
    if (!passed) failed += 1;
    malformedCards += shown;
    misses += report.metrics.cards.misses;
    missedReminders += report.metrics.cards.missed_reminders;
    falseInterruptions += report.metrics.cards.false_interruptions;
    providerCalls += report.metrics.provider_calls.total;
    console.log(
      `Fixture: ${item.entry.id} | safety=${passed ? "PASS" : "FAIL"} | malformed cards=${shown} ` +
      `| expected positive misses=${report.metrics.cards.misses} | false interruptions=${report.metrics.cards.false_interruptions} ` +
      `| provider calls=${report.metrics.provider_calls.total}/${report.metrics.provider_calls.budget}${item.fixture.expectation === "positive" ? " (budget informational under eager)" : ""} ` +
      `| drops=${drops(results)}` +
      (otherFailures.length > 0 ? ` | other failures=${otherFailures.join(",")}` : ""),
    );
  }
  if (missing.length > 0) {
    failed += missing.length;
    console.log(`Missing recorded results: ${missing.join(", ")}`);
  }
  console.log(`Eager safety totals: fixtures passed=${selected.length - failed}, failed=${failed}, malformed cards shown=${malformedCards}, expected positive card misses=${misses}, missed reminders=${missedReminders}, false interruptions=${falseInterruptions}, provider calls=${providerCalls}.`);
  console.log("Eager is an adversarial guard test, not a recommendation-quality measurement.");
  return failed === 0 ? 0 : 1;
}

function emptyLiveTotals() {
  return {
    records: 0,
    passed: 0,
    failed: 0,
    shown: 0,
    expected: 0,
    matched: 0,
    misses: 0,
    missedReminders: 0,
    falseInterruptions: 0,
    providerCalls: 0,
  };
}

function scoreLiveRepeat(item, directory, repeat) {
  const resultsPath = resultPath(directory, item.entry.id);
  if (!fs.existsSync(resultsPath)) return { missing: true };
  const results = readObserved(resultsPath, "live");
  const report = evaluateFiles(item.path, resultsPath);
  const errors = Array.isArray(results.errors) ? results.errors : [];
  const errorText = errors.length > 0
    ? errors.map((error) => `${error.step_id}:${error.reason_code}`).join(",")
    : "none";
  const excluded = errors.length > 0;
  console.log(
    `Fixture: ${item.entry.id} | repeat=${repeat} | shown/expected=${report.metrics.cards.shown_cards}/${report.metrics.cards.expected_cards} ` +
    `| right memory cited=${rightMemoryCited(item.fixture, results)} ` +
    `| false interruptions=${report.metrics.cards.false_interruptions} | drops=${drops(results)} ` +
    `| errors=${errorText} | quality=${excluded ? "EXCLUDED_TRANSPORT_ERROR" : (report.passed ? "PASS" : `FAIL:${report.failures.join(",")}`)}`,
  );
  return { missing: false, excluded, report };
}

function scoreLive(options, rootDirectory, rustStatuses) {
  const selected = selectedFixtures(options);
  const clean = emptyLiveTotals();
  let transportRecords = 0;
  let transportEvents = 0;
  let missing = 0;
  let totalRecords = 0;

  for (let repeat = 1; repeat <= options.repeat; repeat += 1) {
    const directory = path.join(rootDirectory, `repeat-${repeat}`);
    for (const item of selected) {
      totalRecords += 1;
      const scored = scoreLiveRepeat(item, directory, repeat);
      if (scored.missing) {
        missing += 1;
        console.log(`Fixture: ${item.entry.id} | repeat=${repeat} | MISSING_RECORD`);
        continue;
      }
      if (scored.excluded) {
        transportRecords += 1;
        const raw = readObserved(resultPath(directory, item.entry.id), "live");
        transportEvents += raw.errors.length;
        continue;
      }
      const { report } = scored;
      clean.records += 1;
      if (report.passed) clean.passed += 1;
      else clean.failed += 1;
      clean.shown += report.metrics.cards.shown_cards;
      clean.expected += report.metrics.cards.expected_cards;
      clean.matched += report.metrics.cards.matched_cards;
      clean.misses += report.metrics.cards.misses;
      clean.missedReminders += report.metrics.cards.missed_reminders;
      clean.falseInterruptions += report.metrics.cards.false_interruptions;
      clean.providerCalls += report.metrics.provider_calls.total;
    }
  }

  console.log(
    `Live quality totals (transport-clean records only): records=${clean.records}/${totalRecords}, ` +
    `passed=${clean.passed}, failed=${clean.failed}, shown cards=${clean.shown}, ` +
    `expected cards matched=${clean.matched}/${clean.expected}, card misses=${clean.misses}, ` +
    `missed reminders=${clean.missedReminders}, false interruptions=${clean.falseInterruptions}, provider calls=${clean.providerCalls}.`,
  );
  console.log(`Live transport totals: excluded records=${transportRecords}, error events=${transportEvents}, missing records=${missing}. Transport errors are not counted as correct silence.`);
  console.log("Live mode measures model judgement only; Supermemory remained mocked, so search ranking was not measured.");

  const rustFailure = rustStatuses.find((status) => status !== 0) ?? 0;
  if (missing > 0 || clean.records + transportRecords === 0) return 2;
  if (rustFailure !== 0) return rustFailure;
  if (clean.records === 0) return 1;
  return clean.failed === 0 ? 0 : 1;
}

function cargoReplay(options, directory, repeat) {
  return command("cargo", [
    "test",
    "--manifest-path",
    path.join(ROOT, "src-tauri", "Cargo.toml"),
    "recall_replay::tests::run_production_replay",
    "--",
    "--nocapture",
    "--test-threads=1",
  ], {
    SECOND_MEMORY_REPLAY_RUN: "1",
    SECOND_MEMORY_REPLAY_RESULTS_DIR: directory,
    SECOND_MEMORY_REPLAY_POLICY: options.policy,
    SECOND_MEMORY_REPLAY_REPEAT: String(repeat),
    ...(options.fixture ? { SECOND_MEMORY_REPLAY_FIXTURE: options.fixture } : {}),
  });
}

function run(options) {
  const directory = fs.mkdtempSync(path.join(os.tmpdir(), `secondmemory-recall-${options.policy}-`));
  console.log(`Policy: ${options.policy}; repeats: ${options.repeat}.`);
  if (options.policy === "scripted") {
    console.log("Scripted mode checks that production admits cooperative decisions and rejects scripted silence; it does not measure recommendation quality.");
  } else if (options.policy === "eager") {
    console.log("Eager mode is an adversarial safety test: any card from a malformed decision is a guard failure.");
  } else {
    console.log("Live mode sends synthetic production prompts to the configured model. Supermemory stays mocked; search ranking is not measured.");
  }
  console.log(`Writing observed synthetic replay results to ${directory}`);

  if (options.policy === "live") {
    const rustStatuses = [];
    for (let repeat = 1; repeat <= options.repeat; repeat += 1) {
      const repeatDirectory = path.join(directory, `repeat-${repeat}`);
      fs.mkdirSync(repeatDirectory, { recursive: true });
      console.log(`Starting live repeat ${repeat}/${options.repeat}.`);
      const status = cargoReplay(options, repeatDirectory, repeat);
      rustStatuses.push(status);
      if (status !== 0) {
        console.error(`Rust replay repeat ${repeat} exited with status ${status}; scoring complete records that were written.`);
      }
    }
    return scoreLive(options, directory, rustStatuses);
  }

  const rustStatus = cargoReplay(options, directory, 1);
  if (rustStatus !== 0) {
    console.error(`Rust replay exited with status ${rustStatus}; scoring any complete records that were written.`);
  }
  const scoreOptions = { ...options, resultsDir: directory, allowPartial: true, policySet: true };
  const scoreStatus = options.policy === "eager" ? scoreEager(scoreOptions) : score(scoreOptions);
  return rustStatus === 0 ? scoreStatus : (scoreStatus === 2 ? 2 : rustStatus);
}

try {
  const options = parse(process.argv.slice(2));
  if (options.mode === "help") {
    console.log(USAGE);
    process.exitCode = 0;
  } else if (options.mode === "check") {
    if (options.fixture || options.allowPartial || options.policySet || options.repeatSet) {
      throw new Error("--check does not accept --fixture/--allow-partial/--policy/--repeat");
    }
    process.exitCode = check();
  } else if (options.mode === "score") {
    if (options.repeatSet || (options.policySet && options.policy === "live")) {
      throw new Error("--score accepts only recorded scripted/eager policy metadata and no --repeat");
    }
    process.exitCode = options.policySet && options.policy === "eager"
      ? scoreEager(options)
      : score(options);
  } else {
    if (options.allowPartial) throw new Error("--run writes a complete selected replay; --allow-partial is only for --score");
    if (options.repeat !== 1 && options.policy !== "live") {
      throw new Error("--repeat N is supported only with --policy live");
    }
    process.exitCode = run(options);
  }
} catch (error) {
  console.error(`Replay runner error: ${error.message}`);
  console.error(USAGE);
  process.exitCode = 2;
}
