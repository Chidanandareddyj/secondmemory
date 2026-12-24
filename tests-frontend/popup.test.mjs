import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { cardFromWidget } from "../src/types.ts";

const source = {
  episode_id: "episode-1",
  title: "Project Atlas notes",
  app: "chrome.exe",
  at: "2026-12-24T09:10:00Z",
  url: "https://wiki.harbor.test/atlas",
  detail:
    "Project Atlas helps clinics automate patient intake. Next step: finish the intake form, verify the retry workflow, and send the updated setup notes to the team before Friday's review.",
  overview: true,
};

test("local popup keeps the complete recommendation text", () => {
  assert.ok(source.detail.length > 88);
  const card = cardFromWidget({
    recall: {
      memory: {
        id: "atlas",
        name: "Atlas",
        kind: "Project",
        observations: 1,
        sources: [source],
      },
      reason: "You saved notes about Atlas on this site before.",
    },
    suggestion: null,
  });

  assert.equal(card.subtitle, source.detail);
  assert.ok(!card.subtitle.endsWith("…"));
});

test("cloud popup keeps the complete recommendation text", () => {
  const text =
    "Atlas automates patient intake for clinics. It includes the retry workflow, setup notes, validation results, and the remaining rollout steps that should be included in the cold outreach draft.";
  const card = cardFromWidget({
    recall: null,
    suggestion: {
      text,
      why_now: "This matches the current draft.",
      memory_id: "cloud-1",
      judged: true,
    },
  });

  assert.equal(card.subtitle, text);
  assert.ok(!card.subtitle.endsWith("…"));
});

test("popup recommendation wraps and remains scrollable for exceptional lengths", () => {
  const css = readFileSync(new URL("../src/App.css", import.meta.url), "utf8");
  const block = css.match(/\.tk \.psub\s*\{([^}]*)\}/)?.[1];
  assert.ok(block, "popup subtitle styles exist");
  assert.match(block, /white-space:\s*normal/);
  assert.match(block, /overflow-wrap:\s*anywhere/);
  assert.match(block, /overflow-y:\s*auto/);
  assert.doesNotMatch(block, /white-space:\s*nowrap|text-overflow:\s*ellipsis/);
});
