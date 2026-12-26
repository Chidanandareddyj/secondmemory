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
  detail: "Project Atlas helps clinics automate patient intake.",
  overview: true,
};

test("retired local recall never produces a recommendation", () => {
  const card = cardFromWidget({
    recall: {
      memory: {
        id: "atlas",
        name: "Atlas",
        kind: "Project",
        observations: 1,
        sources: [source],
      },
      reason: "Obsolete local ranking result.",
    },
    suggestion: null,
  });

  assert.equal(card, null);
});

test("cloud popup keeps the complete recommendation text", () => {
  const text =
    "Atlas automates patient intake for clinics. It includes the retry workflow, setup notes, validation results, and the remaining rollout steps that should be included in the cold outreach draft.";
  const card = cardFromWidget({
    suggestion: {
      text,
      why_now: "This matches the current draft.",
      memory_id: "cloud-1",
      judged: true,
    },
  });

  assert.equal(card.subtitle, text);
  assert.ok(!card.subtitle.endsWith("…"));
  assert.equal(card.taskId, undefined);
});

test("task popup carries its correction ID and task label", () => {
  const card = cardFromWidget({
    suggestion: {
      text: "Send the Atlas build to Maya by Friday.",
      why_now: "There is still time to finish it today.",
      memory_id: "memory-task-1",
      taskId: "task-1",
      judged: true,
    },
  });

  assert.equal(card.id, "task:task-1");
  assert.equal(card.taskId, "task-1");
  assert.match(card.sourceLine, /Task reminder/);
  assert.equal(card.subtitle, "Send the Atlas build to Maya by Friday.");
});

test("popup task actions use the backend correction contract", () => {
  const source = readFileSync(new URL("../src/views/Popup.tsx", import.meta.url), "utf8");
  assert.match(source, /invoke\("task_action", \{ id: card\.taskId, action, until \}\)/);
  assert.match(source, /onTaskAction\("done"\)/);
  assert.match(source, /onTaskAction\("snooze"\)/);
  assert.match(source, /onTaskAction\("not_mine"\)/);
  // Closing the ticket only dismisses the popup; it must not complete or cancel a task.
  assert.match(source, /aria-label="Close" onClick=\{\(\) => invoke\("ui_ignore_popup"\)\}/);
});

test("custom model settings use the top-level command contract", () => {
  const panel = readFileSync(new URL("../src/views/Panel.tsx", import.meta.url), "utf8");
  assert.match(panel, /invoke<CustomModelConfig>\("custom_model_get"\)/);
  assert.match(panel, /invoke\("custom_model_save", customArgs\(\)\)/);
  assert.match(panel, /invoke<unknown>\("custom_model_test", customArgs\(\)\)/);
  assert.match(panel, /url: customUrl\.trim\(\)/);
  assert.match(panel, /model: customModel\.trim\(\)/);
  assert.match(panel, /apiKey: customKey\.trim\(\)/);
});

test("custom model settings require a fresh key after an origin change", () => {
  const panel = readFileSync(new URL("../src/views/Panel.tsx", import.meta.url), "utf8");
  assert.match(panel, /new URL\(customSavedUrl\)\.origin !== new URL\(customUrl\.trim\(\)\)\.origin/);
  assert.match(panel, /customHasKey && !customOriginChanged/);
  assert.match(panel, /required=\{!customHasKey \|\| customOriginChanged\}/);
  assert.match(panel, /HTTPS is required except for loopback/);
  assert.match(panel, /Redirects are not followed/);
});

test("settings preserve cloud opt-outs and require explicit provider switching", () => {
  const panel = readFileSync(new URL("../src/views/Panel.tsx", import.meta.url), "utf8");
  assert.match(panel, /invoke<\[boolean, boolean\]>\("cloud_memory_settings"\)/);
  assert.match(panel, /invoke\("set_graph_enabled", \{ enabled \}\)/);
  assert.match(panel, /setConfirmEnable\(true\)/);
  assert.match(panel, /changeCloud\(false\)/);
  assert.match(panel, /setConfirmSwitch\(true\)/);
  assert.match(panel, /invoke\("use_standard_providers", \{ confirmed: true \}\)/);
  assert.match(panel, /OpenRouter, Zen and Gemini may receive queued and new cleaned activity/);
  assert.match(panel, /<SuggestionBody key=\{card.id\}/);
  assert.match(panel, /Confirm hide/);
});

test("task list supports corrections and deadline rescheduling", () => {
  const tasks = readFileSync(new URL("../src/views/TasksView.tsx", import.meta.url), "utf8");
  assert.match(tasks, /invoke<MemoryTask\[\]>\("list_tasks"\)/);
  assert.match(tasks, /invoke\("task_action", \{ id, action, until \}\)/);
  for (const action of ["done", "snooze", "not_mine", "reopen", "reschedule"]) {
    assert.match(tasks, new RegExp(`"${action}"`));
  }
  assert.match(tasks, /type="datetime-local"/);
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
