import test from "node:test";
import assert from "node:assert/strict";
import { shouldSkip } from "../extract.mjs";

test("skips inputs, textareas, contenteditable, password types", () => {
  assert.equal(shouldSkip({ tagName: "INPUT", getAttribute: (k) => (k === "type" ? "password" : null) }), true);
  assert.equal(shouldSkip({ tagName: "TEXTAREA", getAttribute: () => null }), true);
  assert.equal(shouldSkip({ tagName: "DIV", isContentEditable: true, getAttribute: () => null }), true);
  assert.equal(shouldSkip({ tagName: "DIV", getAttribute: (k) => (k === "role" ? "textbox" : null) }), true);
  assert.equal(shouldSkip({ tagName: "P", getAttribute: () => null }), false);
  assert.equal(shouldSkip({ tagName: "H1", getAttribute: () => null }), false);
});
