#!/usr/bin/env node
// Dependency-free scorer for phase 7 recall replay results.
// Usage:
//   node tests/recall/scorer.mjs --validate-fixtures
//   node tests/recall/scorer.mjs --fixture <fixture.json> --results <results.json> [--json]
// Exit codes: 0 pass/valid, 1 failed evaluation checks, 2 contract or usage error.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { ContractError } from "./lib/contract.mjs";
import { loadManifest } from "./lib/manifest.mjs";
import { scoreRun, formatReport } from "./lib/scoring.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));

export function readJson(filePath, label) {
  if (!fs.existsSync(filePath)) throw new ContractError(`${label} not found: ${filePath}`);
  try {
    return JSON.parse(fs.readFileSync(filePath, "utf8"));
  } catch (error) {
    throw new ContractError(`${label} is not valid JSON (${filePath}): ${error.message}`);
  }
}

const USAGE = `Usage:
  node tests/recall/scorer.mjs --validate-fixtures [--fixtures-dir <dir>]
  node tests/recall/scorer.mjs --fixture <fixture.json> --results <results.json> [--json]

The scorer accepts only synthetic fixtures and recorded results whose run.source is
"rust-pipeline-replay" or "manual-windows". It never fabricates measurements from
fixture expectations.`;

export function evaluateFiles(fixturePath, resultsPath) {
  const fixture = readJson(fixturePath, "fixture");
  const results = readJson(resultsPath, "results");
  return scoreRun(fixture, results);
}

export function main(argv = process.argv.slice(2)) {
  let fixturePath = null;
  let resultsPath = null;
  let validate = false;
  let json = false;
  let fixturesDir = path.join(HERE, "fixtures");

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--help" || arg === "-h") {
      console.log(USAGE);
      return 0;
    } else if (arg === "--validate-fixtures") {
      validate = true;
    } else if (arg === "--fixture") {
      fixturePath = argv[++i];
      if (!fixturePath) throw new ContractError("--fixture requires a path");
    } else if (arg === "--results") {
      resultsPath = argv[++i];
      if (!resultsPath) throw new ContractError("--results requires a path");
    } else if (arg === "--fixtures-dir") {
      fixturesDir = argv[++i];
      if (!fixturesDir) throw new ContractError("--fixtures-dir requires a path");
    } else if (arg === "--json") {
      json = true;
    } else {
      throw new ContractError(`unknown argument: ${arg}`);
    }
  }

  if (validate) {
    if (fixturePath || resultsPath) {
      throw new ContractError("--validate-fixtures cannot be combined with --fixture/--results");
    }
    const { manifest, loaded } = loadManifest(fixturesDir);
    if (json) {
      console.log(JSON.stringify({
        schema_version: manifest.schema_version,
        synthetic: manifest.synthetic,
        valid: true,
        fixture_count: loaded.size,
        fixtures: [...loaded.values()].map(({ entry }) => ({
          id: entry.id,
          file: entry.file,
          plan_row: entry.plan_row,
          expectation: entry.expectation,
          paired_with: entry.paired_with ?? null,
        })),
      }, null, 2));
    } else {
      console.log(`Validated ${loaded.size} synthetic fixtures across plan rows 1..8.`);
      for (const { entry } of loaded.values()) {
        const pair = entry.paired_with ? ` pair=${entry.paired_with}` : "";
        console.log(`  row ${entry.plan_row} ${entry.expectation.padEnd(8)} ${entry.id}${pair}`);
      }
    }
    return 0;
  }

  if (!fixturePath || !resultsPath) {
    throw new ContractError("provide --fixture and --results, or --validate-fixtures");
  }
  const report = evaluateFiles(fixturePath, resultsPath);
  if (json) {
    console.log(JSON.stringify(report, null, 2));
  } else {
    console.log(formatReport(report));
  }
  return report.passed ? 0 : 1;
}

const isEntryPoint = process.argv[1] &&
  pathToFileURL(path.resolve(process.argv[1])).href === pathToFileURL(fileURLToPath(import.meta.url)).href;

if (isEntryPoint) {
  try {
    process.exitCode = main();
  } catch (error) {
    if (error instanceof ContractError) {
      console.error(`Contract error: ${error.message}`);
      process.exitCode = 2;
    } else {
      throw error;
    }
  }
}
