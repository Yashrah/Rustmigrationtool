import assert from "node:assert/strict";
import { test } from "node:test";
import { DatabaseSync } from "node:sqlite";
import { differences, fingerprint, generateCases, maxFailures, parseJson, runCases, validateCases } from "./core.mjs";
import { verificationLoop } from "./loop.mjs";
import { initializeMetrics, recordAgentRun } from "./metrics.mjs";

const tree = { id: 1, slug: "", live: true, children: [{ id: 2, slug: "post", live: false }] };
const cases = [{ name: "draft", tree, path: ["post"] }, { name: "root", tree, path: [] }];

test("validates test cases and rejects ambiguous sibling routing", () => {
  assert.equal(validateCases(cases), cases);
  assert.throws(() => validateCases([{ name: "bad", path: [], tree: { ...tree, children: [tree.children[0], tree.children[0]] } }]));
  assert.throws(() => validateCases([cases[0], cases[0]]));
});

test("retries malformed generated cases with a precise error", async () => {
  const prompts = [];
  const generated = await generateCases(cases, async (attempt, feedback) => {
    prompts.push(feedback);
    if (attempt === 1) return JSON.stringify([{ name: "new", tree: { id: 1, slug: "" }, path: [] }]);
    return JSON.stringify([{ name: "new", tree: { id: 1, slug: "", live: true }, path: [] }]);
  });
  assert.equal(generated.length, 3);
  assert.match(prompts[1], /case "new"\.tree\.live must be a boolean/);
});

test("stops after three invalid fixture responses", async () => {
  let calls = 0;
  await assert.rejects(generateCases(cases, async () => { calls++; return "not JSON"; }), /after 3 attempts/);
  assert.equal(calls, 3);
});

test("compares meaningful observable values, not JSON key order", () => {
  const baseline = [{ status: 404, page_id: null }, { status: 200, page_id: 1 }];
  assert.deepEqual(differences(cases, baseline, [{ page_id: null, status: 404 }, { page_id: 1, status: 200 }]), []);
  assert.deepEqual(differences(cases, baseline, [{ status: 200, page_id: 2 }, baseline[1]])[0].name, "draft");
  assert.throws(() => differences(cases, baseline, []));
  assert.notEqual(fingerprint(baseline), fingerprint([{ status: 200, page_id: 2 }]));
});

test("line protocol runs a process and validates every response", () => {
  const script = 'process.stdin.setEncoding("utf8");let x="";process.stdin.on("data",s=>x+=s);process.stdin.on("end",()=>{for(const line of x.trim().split("\\n")){const c=JSON.parse(line);console.log(JSON.stringify({status:c.path.length?404:200,page_id:c.path.length?null:c.tree.id}));}})';
  assert.deepEqual(runCases(process.execPath, ["-e", script], cases), [{ status: 404, page_id: null }, { status: 200, page_id: 1 }]);
  assert.throws(() => runCases(process.execPath, ["-e", 'console.log("{}")'], cases));
});

test("parses a fenced response and caps failures at five", () => {
  assert.deepEqual(parseJson('```json\n{"next":"plan"}\n```'), { next: "plan" });
  assert.equal(maxFailures, 5);
});

test("verification failure can replan, then pass on a later attempt", async () => {
  const calls = [];
  const result = await verificationLoop({
    migrate: async (attempt, feedback) => { calls.push(["migrate", attempt, feedback]); },
    compare: async (attempt) => attempt === 1 ? [{ name: "draft" }] : [],
    decide: async () => ({ next: "plan", reason: "Change the approach" }),
    replan: async () => { calls.push(["replan"]); return "Revised plan"; },
    onFailure: async () => { calls.push(["failure"]); },
    onPass: async () => { calls.push(["pass"]); },
    onPause: async () => { throw new Error("Unexpected pause"); },
  });
  assert.deepEqual(result, { status: "passed", attempts: 2, failures: 1 });
  assert.deepEqual(calls.map((x) => x[0]), ["migrate", "failure", "replan", "migrate", "pass"]);
  assert.match(calls[3][2], /Revised plan/);
});

test("five failed attempts stop and pass the complete history to human review", async () => {
  let reviewHistory;
  let calls = 0;
  const result = await verificationLoop({
    migrate: async () => { calls++; },
    compare: async (attempt) => [{ attempt }],
    decide: async () => ({ next: "migrate", reason: "Fix implementation" }),
    replan: async () => { throw new Error("Unexpected replan"); },
    onFailure: async () => {},
    onPass: async () => { throw new Error("Unexpected pass"); },
    onPause: async (history) => { reviewHistory = history; },
  });
  assert.equal(calls, 5);
  assert.equal(result.status, "human_review");
  assert.deepEqual(reviewHistory.map((item) => item.attempt), [1, 2, 3, 4, 5]);
});

test("SQLite keeps reported Factory usage separate per role and preserves missing usage", () => {
  const db = new DatabaseSync(":memory:");
  try {
    initializeMetrics(db);
    db.prepare("INSERT INTO demo_runs (id,status,stage,started_at) VALUES (?,?,?,?)").run("run-1", "running", "plan", "2026-01-01");
    recordAgentRun(db, { id: "a", runId: "run-1", role: "migration", attempt: 1, startedAt: "2026-01-01", outcome: "success", usage: { inputTokens: 100, outputTokens: 20, factoryCredits: 0.1 } });
    recordAgentRun(db, { id: "b", runId: "run-1", role: "verification", attempt: 1, startedAt: "2026-01-01", outcome: "success" });
    const rows = db.prepare("SELECT role,input_tokens,output_tokens,factory_credits FROM demo_agent_runs ORDER BY role").all();
    assert.deepEqual({ ...rows[0] }, { role: "migration", input_tokens: 100, output_tokens: 20, factory_credits: 0.1 });
    assert.deepEqual({ ...rows[1] }, { role: "verification", input_tokens: null, output_tokens: null, factory_credits: null });
  } finally {
    db.close();
  }
});
