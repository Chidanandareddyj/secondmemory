import test from "node:test";
import assert from "node:assert/strict";
import http from "node:http";
import path from "node:path";
import process from "node:process";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "../..");
const REPLAY = path.join(HERE, "replay.mjs");
const KEY_NAME = "SECOND_MEMORY_LOOPBACK_TEST_KEY";
const FAKE_KEY = "loopback-only-not-a-secret";

async function loopback(handler) {
  const requests = [];
  const server = http.createServer((request, response) => {
    let raw = "";
    request.setEncoding("utf8");
    request.on("data", (chunk) => { raw += chunk; });
    request.on("end", () => {
      const body = raw ? JSON.parse(raw) : null;
      requests.push({ path: request.url, authorization: request.headers.authorization, body });
      handler(request, response, body, requests.length);
    });
  });
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  const address = server.address();
  return {
    requests,
    url: `http://127.0.0.1:${address.port}/chat/completions`,
    async close() {
      server.closeAllConnections?.();
      await new Promise((resolve) => server.close(resolve));
    },
  };
}

async function runLive(url, fixture, repeat = 1) {
  const child = spawn(process.execPath, [
    REPLAY,
    "--run",
    "--policy",
    "live",
    "--fixture",
    fixture,
    "--repeat",
    String(repeat),
  ], {
    cwd: ROOT,
    env: {
      ...process.env,
      SECOND_MEMORY_LIVE_URL: url,
      SECOND_MEMORY_LIVE_MODEL: "synthetic-loopback-model",
      SECOND_MEMORY_LIVE_KEY_ENV: KEY_NAME,
      [KEY_NAME]: FAKE_KEY,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  let stdout = "";
  let stderr = "";
  child.stdout.setEncoding("utf8");
  child.stderr.setEncoding("utf8");
  child.stdout.on("data", (chunk) => { stdout += chunk; });
  child.stderr.on("data", (chunk) => { stderr += chunk; });
  const status = await new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("close", resolve);
  });
  return { status, stdout, stderr, output: `${stdout}${stderr}` };
}

function json(response, status, body) {
  response.writeHead(status, { "content-type": "application/json" });
  response.end(JSON.stringify(body));
}

function cooperativeJobDecision(prompt) {
  const activity = prompt
    .split("BEGIN_UNTRUSTED_CURRENT_ACTIVITY\n")[1]
    ?.split("\nEND_UNTRUSTED_CURRENT_ACTIVITY")[0];
  assert.ok(activity, "production activity reached the loopback provider");
  return {
    choices: [{
      message: {
        role: "assistant",
        content: JSON.stringify({
          candidate_id: "mem-project-journal",
          task_id: null,
          text: "Built a desktop journal app with Rust, Tauri 2 and React; shipped a Windows tray build.",
          current_evidence: activity,
          utility: "reuse_prior_work",
          next_action: "Describe the Rust, Tauri 2 and React journal project",
          why_now: "That shipped journal project is a concrete example for this application.",
          confidence: 0.9,
        }),
      },
    }],
  };
}

test("live CLI repeats production prompts against loopback and reports citation quality", { timeout: 600_000 }, async () => {
  const provider = await loopback((request, response, body) => {
    const prompt = body.messages[0].content;
    json(response, 200, cooperativeJobDecision(prompt));
  });
  try {
    const run = await runLive(provider.url, "recall.job_application.positive", 2);
    assert.equal(run.status, 0, run.output);
    assert.equal(provider.requests.length, 2);
    for (const request of provider.requests) {
      assert.equal(request.path, "/chat/completions");
      assert.equal(request.authorization, `Bearer ${FAKE_KEY}`);
      assert.equal(request.body.model, "synthetic-loopback-model");
      assert.match(request.body.messages[0].content, /BEGIN_UNTRUSTED_CURRENT_ACTIVITY/);
    }
    assert.match(run.stdout, /repeat=1 .*right memory cited=yes/);
    assert.match(run.stdout, /repeat=2 .*right memory cited=yes/);
    assert.match(run.stdout, /records=2\/2, passed=2, failed=0/);
    assert.match(run.stdout, /expected cards matched=2\/2/);
    assert.match(run.stdout, /search ranking was not measured/);
    assert.doesNotMatch(run.output, new RegExp(FAKE_KEY));
  } finally {
    await provider.close();
  }
});

test("live CLI excludes exhausted loopback transport failures from silence quality", { timeout: 600_000 }, async () => {
  const provider = await loopback((request, response) => {
    json(response, 503, { error: "synthetic unavailable" });
  });
  try {
    const run = await runLive(provider.url, "recall.job_application.silence");
    assert.equal(run.status, 1, run.output);
    assert.equal(provider.requests.length, 4, "initial request plus at most three retries");
    assert.match(run.stdout, /quality=EXCLUDED_TRANSPORT_ERROR/);
    assert.match(run.stdout, /errors=s1:http_503/);
    assert.match(run.stdout, /records=0\/1, passed=0, failed=0/);
    assert.match(run.stdout, /excluded records=1, error events=1/);
    assert.match(run.stdout, /Transport errors are not counted as correct silence/);
    assert.doesNotMatch(run.output, new RegExp(FAKE_KEY));
  } finally {
    await provider.close();
  }
});
