import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
const load = file => readFileSync(new URL("../" + file, import.meta.url), "utf8");
const ctx = vm.createContext({});
vm.runInContext(load("extract.js"), ctx);
const {shouldSkip, eligible, visibleElement} = ctx;

test("requires visible focused page and rejects hidden elements", () => {
  assert.equal(eligible({visibilityState:"hidden", hasFocus:()=>true, body:{}}), false);
  assert.equal(eligible({visibilityState:"visible", hasFocus:()=>false, body:{}}), false);
  assert.equal(visibleElement({tagName:"P", getAttribute:()=>null, checkVisibility:()=>false}), false);
});

test("same node count with new text sends a new frame, identical text does not", async () => {
  const frames = [];
  let text = "one";
  const env = vm.createContext({
    document:{addEventListener(){}}, setInterval(){}, addEventListener(){},
    eligible:()=>true, extract:()=>({nodes:[{text}]}),
    chrome:{runtime:{sendMessage:async m=>m.type==="status" ? "session" : frames.push(m.payload)}}
  });
  vm.runInContext(load("content.js"), env);
  await new Promise(resolve=>setImmediate(resolve));
  await env.sample();
  text="two";
  await env.sample();
  assert.deepEqual(frames.map(f=>f.nodes[0].text), ["one","two"]);
});

test("a paused desktop prevents extraction and resuming resends unchanged text", async () => {
  let session = null;
  let reads = 0;
  const frames = [];
  const env = vm.createContext({
    document: {addEventListener() {}}, setInterval() {}, addEventListener() {},
    eligible: () => true,
    extract: () => { reads++; return {nodes: [{text: "same"}]}; },
    chrome: {runtime: {sendMessage: async msg => {
      if (msg.type === "status") return session;
      frames.push(msg.session);
      return true;
    }}}
  });
  vm.runInContext(load("content.js"), env);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(reads, 0);
  session = "first";
  await env.sample();
  session = null;
  await env.sample();
  assert.equal(reads, 1);
  session = "second";
  await env.sample();
  assert.deepEqual(frames, ["first", "second"]);
});

test("the service worker rejects inactive tabs and unfocused windows before native messaging", async () => {
  const env = vm.createContext({chrome: {
    runtime: {onMessage: {addListener() {}}, connectNative: () => assert.fail("native port opened")},
    windows: {get: async () => ({focused: false})}
  }});
  vm.runInContext(load("background.js"), env);
  for (const active of [false, true]) {
    const sender = {tab: {active, windowId: 9}, frameId: 0};
    assert.equal(await env.forward({type: "status"}, sender), false);
  }
});

test("the service worker forwards browser-reported privacy and rejects unknown status", async () => {
  const posted = [];
  const env = vm.createContext({chrome: {
    runtime: {
      onMessage: {addListener(fn) { env.listener = fn; }},
      connectNative: () => ({
        postMessage(message) {
          posted.push(message);
          queueMicrotask(() => env.portListener?.({session: message.session}));
        },
        onMessage: {addListener(fn) { env.portListener = fn; }},
        onDisconnect: {addListener() {}}
      })
    },
    windows: {get: async () => ({focused: true})}
  }});
  vm.runInContext(load("background.js"), env);
  const send = (incognito) => new Promise(resolve => {
    const tab = {active: true, windowId: 3};
    if (incognito !== undefined) tab.incognito = incognito;
    env.listener(
      {type: "frame", session: "session", payload: {url: "https://docs.example/a", title: "Docs"}},
      {tab, frameId: 0, url: "https://docs.example/a"},
      resolve
    );
  });
  assert.equal(await send(false), true);
  assert.equal(posted[0].private, false);
  assert.equal(await send(true), true);
  assert.equal(posted[1].private, true);
  assert.equal(await send(undefined), false);
  assert.equal(posted.length, 2);
});

test("skips inputs, textareas, contenteditable, password types", () => {
  assert.equal(shouldSkip({ tagName: "INPUT", getAttribute: (k) => (k === "type" ? "password" : null) }), true);
  assert.equal(shouldSkip({ tagName: "TEXTAREA", getAttribute: () => null }), true);
  assert.equal(shouldSkip({ tagName: "DIV", isContentEditable: true, getAttribute: () => null }), true);
  assert.equal(shouldSkip({ tagName: "DIV", getAttribute: (k) => (k === "role" ? "textbox" : null) }), true);
  assert.equal(shouldSkip({ tagName: "P", getAttribute: () => null }), false);
  assert.equal(shouldSkip({ tagName: "H1", getAttribute: () => null }), false);
});
