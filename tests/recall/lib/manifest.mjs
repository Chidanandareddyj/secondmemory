// Validates the synthetic fixture manifest and pair structure.

import fs from "node:fs";
import path from "node:path";
import { ContractError, validateFixture } from "./contract.mjs";

export function loadManifest(fixturesDir) {
  const manifestPath = path.join(fixturesDir, "manifest.json");
  if (!fs.existsSync(manifestPath)) {
    throw new ContractError(`manifest not found: ${manifestPath}`);
  }
  let manifest;
  try {
    manifest = JSON.parse(fs.readFileSync(manifestPath, "utf8"));
  } catch (error) {
    throw new ContractError(`manifest is not valid JSON: ${error.message}`);
  }
  if (manifest.schema_version !== 1) throw new ContractError("manifest: schema_version must be 1");
  if (manifest.synthetic !== true) throw new ContractError("manifest: synthetic must be true");
  if (!Array.isArray(manifest.fixtures) || manifest.fixtures.length === 0) {
    throw new ContractError("manifest: fixtures must be a non-empty array");
  }

  const entriesById = new Map();
  const files = new Set();
  const loaded = new Map();
  for (const entry of manifest.fixtures) {
    for (const field of ["id", "file", "scenario"]) {
      if (typeof entry[field] !== "string" || entry[field].trim() === "") {
        throw new ContractError(`manifest entry: ${field} is required`);
      }
    }
    if (entry.expectation !== "positive" && entry.expectation !== "silence") {
      throw new ContractError(`manifest entry ${entry.id}: expectation must be positive or silence`);
    }
    if (!Number.isInteger(entry.plan_row) || entry.plan_row < 1 || entry.plan_row > 8) {
      throw new ContractError(`manifest entry ${entry.id}: plan_row must be 1..8`);
    }
    if (entriesById.has(entry.id)) throw new ContractError(`manifest: duplicate id ${entry.id}`);
    if (files.has(entry.file)) throw new ContractError(`manifest: duplicate file ${entry.file}`);
    entriesById.set(entry.id, entry);
    files.add(entry.file);

    const fixturePath = path.join(fixturesDir, entry.file);
    if (!fs.existsSync(fixturePath)) {
      throw new ContractError(`manifest entry ${entry.id}: missing fixture file ${entry.file}`);
    }
    let fixture;
    try {
      fixture = JSON.parse(fs.readFileSync(fixturePath, "utf8"));
    } catch (error) {
      throw new ContractError(`fixture ${entry.file}: invalid JSON: ${error.message}`);
    }
    validateFixture(fixture);
    if (fixture.id !== entry.id) {
      throw new ContractError(`fixture ${entry.file}: id ${fixture.id} does not match manifest ${entry.id}`);
    }
    if (fixture.scenario !== entry.scenario) {
      throw new ContractError(`fixture ${entry.id}: scenario does not match manifest`);
    }
    if (fixture.expectation !== entry.expectation) {
      throw new ContractError(`fixture ${entry.id}: expectation does not match manifest`);
    }
    if ((fixture.paired_with ?? null) !== (entry.paired_with ?? null)) {
      throw new ContractError(`fixture ${entry.id}: paired_with does not match manifest`);
    }
    loaded.set(entry.id, { entry, fixture, path: fixturePath });
  }

  for (const entry of manifest.fixtures) {
    const pairId = entry.paired_with ?? null;
    if (pairId === null) {
      if (entry.expectation === "positive") {
        throw new ContractError(`manifest entry ${entry.id}: positive fixtures must have a matched silence pair`);
      }
      continue;
    }
    const pair = entriesById.get(pairId);
    if (!pair) throw new ContractError(`manifest entry ${entry.id}: unknown paired_with ${pairId}`);
    if ((pair.paired_with ?? null) !== entry.id) {
      throw new ContractError(`manifest entry ${entry.id}: pair ${pairId} is not reciprocal`);
    }
    if (pair.expectation === entry.expectation) {
      throw new ContractError(`manifest entry ${entry.id}: pair ${pairId} must have opposite expectation`);
    }
    if (pair.plan_row !== entry.plan_row) {
      throw new ContractError(`manifest entry ${entry.id}: pair ${pairId} must share plan_row`);
    }
  }

  for (let row = 1; row <= 8; row += 1) {
    if (!manifest.fixtures.some((entry) => entry.plan_row === row)) {
      throw new ContractError(`manifest: plan_row ${row} has no fixture`);
    }
  }

  return { manifest, loaded };
}
