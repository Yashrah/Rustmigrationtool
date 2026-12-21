import { DatabaseSync } from "node:sqlite";
import { randomUUID } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { differences, fingerprint, generateCases, maxFailures, parseJson, runCases, runProcess, validateCases } from "./core.mjs";
import { verificationLoop } from "./loop.mjs";
import { initializeMetrics, recordAgentRun } from "./metrics.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const example = join(root, "examples", "wagtail-routing");
const demoRoot = resolve(process.env.DEMO_OUTPUT_DIR || join(root, ".migration-demo"));
const database = resolve(process.env.DEMO_SQLITE_PATH || join(root, "apps", "api", "migration-jobs.sqlite"));
const python = process.env.PYTHON || "python";
const cargo = process.env.CARGO || "cargo";
const rustc = process.env.RUSTC || "rustc";
const boardScope = process.env.BOARD_SCOPE;
const boardChannel = process.env.BOARD_CHANNEL || "migrations";

// This is a standalone demo, not a consumer of the production queue.
const db = new DatabaseSync(database);
initializeMetrics(db);

const runId = randomUUID();
const runDir = join(demoRoot, runId);
await mkdir(runDir, { recursive: true });
db.prepare("INSERT INTO demo_runs (id,job_id,status,stage,started_at) VALUES (?,?,?,?,?)").run(runId, process.env.DEMO_JOB_ID || null, "running", "discover", new Date().toISOString());
const eventInsert = db.prepare("INSERT INTO demo_events (run_id,stage,attempt,kind,details,created_at) VALUES (?,?,?,?,?,?)");
const updateRun = db.prepare("UPDATE demo_runs SET status=?, stage=?, failures=?, finished_at=?, summary=? WHERE id=?");
const updateProgress = db.prepare("UPDATE demo_runs SET stage=?, failures=? WHERE id=? AND status='running'");
let boardTask = null;
let stage = "discover";
let failures = 0;

function record(kind, details, attempt = 0) {
  const text = typeof details === "string" ? details : JSON.stringify(details);
  updateProgress.run(stage, failures, runId);
  eventInsert.run(runId, stage, attempt, kind, text, new Date().toISOString());
  console.log(`[${stage}${attempt ? ` #${attempt}` : ""}] ${kind}: ${text}`);
}
function board(args) {
  if (!boardScope) return null;
  try {
    return runProcess(process.env.VERCEL_CLI || "vercel", ["board", ...args, "--scope", boardScope, "--no-sync"], { timeout: 30000 }).trim();
  } catch (error) {
    record("board_error", error.message);
    return null;
  }
}
function progress(message) {
  record("progress", message);
  if (boardTask) board(["reply", boardTask, message]);
}

async function agent(role, attempt, prompt) {
  const started = new Date().toISOString();
  const id = randomUUID();
  const start = Date.now();
  record("agent_started", { role }, attempt);
  let result;
  try {
    const { run } = await import("@factory/droid-sdk/node");
    result = await run(prompt, { cwd: runDir, restrictToolIds: ["Read", "Grep", "Glob", "LS"] });
    const usage = result.tokenUsage || {};
    for (const message of result.messages ?? []) {
      if (message.type === "tool_call" || message.type === "tool_result") {
        record("agent_tool", { role, type: message.type, name: message.name ?? null, toolUseId: message.toolUseId ?? null }, attempt);
      }
    }
    const ok = result.subtype === "success";
    recordAgentRun(db, { id, runId, role, attempt, startedAt: started, durationMs: result.durationMs ?? Date.now() - start, outcome: ok ? "success" : "error", sessionId: result.sessionId, usage, error: ok ? null : (result.error?.message || result.subtype) });
    record("agent_finished", { role, outcome: ok ? "success" : "error" }, attempt);
    if (!ok) throw new Error(`${role}: ${result.error?.message || result.subtype}`);
    return result.text;
  } catch (error) {
    if (!result) recordAgentRun(db, { id, runId, role, attempt, startedAt: started, durationMs: Date.now() - start, outcome: "error", error: String(error.message) });
    throw error;
  }
}

const contract = `Implement the default Wagtail Page.route behavior in a simplified JSON tree. For each path slug, look up an immediate child with exactly matching slug and continue on that child, even if an intermediate parent is not live. If no child matches, return {"status":404,"page_id":null}. After all components, return status 200 and its integer page_id only if the final page is live, else 404 and null. Input one JSON object per line with tree and path; tree nodes have integer id, string slug, boolean live and optional children; path is an array of strings. Output exactly one JSON result per input line.`;

try {
  const source = await readFile(join(example, "baseline.py"), "utf8");
  const seed = validateCases(JSON.parse(await readFile(join(example, "cases.json"), "utf8")));
  runProcess(python, ["--version"], { cwd: runDir });
  runProcess(cargo, ["--version"], { cwd: runDir });
  // Check the linker before starting paid agent turns.
  const probe = join(runDir, "rust-preflight.rs");
  await writeFile(probe, "fn main() {}\n");
  try {
    runProcess(rustc, [probe, "-o", join(runDir, process.platform === "win32" ? "rust-preflight.exe" : "rust-preflight")], { cwd: runDir });
  } catch (error) {
    throw new Error(`Rust compiler/linker preflight failed. Check the native C/C++ build tools and linker configuration. ${error.message}`);
  }
  await import("@factory/droid-sdk/node");
  if (boardScope) {
    boardTask = board(["tasks", "create", boardChannel, `Wagtail routing demo ${runId}`, "--label", "kind=rust-migration"]);
    if (boardTask) db.prepare("UPDATE demo_runs SET board_task=? WHERE id=?").run(boardTask, runId);
  }
  progress("Discover: simplified Wagtail default page routing; source and seed cases loaded.");
  stage = "plan";
  const plan = await agent("planner", 1, `Create a concise migration plan for this contract. Identify dependencies and risks. No tools or code changes.\n${contract}\nPython source:\n${source}`);
  await writeFile(join(runDir, "plan.md"), plan);
  progress("Plan created. Test analysis and test writing precede migration.");
  stage = "test-analysis";
  const analysis = await agent("test-analysis", 1, `Analyze the Python code and existing test inputs below. Identify behavioral cases missing from them and explain each. Do not change code.\n${source}\nExisting cases: ${JSON.stringify(seed)}`);
  await writeFile(join(runDir, "test-analysis.md"), analysis);
  stage = "test-writing";
  const cases = await generateCases(seed, async (attempt, feedback) => {
    const response = await agent("test-writing", attempt, `Return ONLY a JSON array of NEW test inputs, 1 to 20 cases, with fields name, tree, path. Every page, including root and all nested children, MUST have an integer id, a string slug and a boolean live. Children, when present, must be an array of pages. The path is an array of strings. Use unique case names and unique sibling slugs. No expected results.\nPython:\n${source}\nExisting cases:\n${JSON.stringify(seed)}\nAnalysis:\n${analysis}\nPrevious validation error, if any: ${feedback}`);
    await writeFile(join(runDir, `generated-cases-${attempt}.txt`), response);
    return response;
  });
  const baseline = runCases(python, [join(example, "baseline.py")], cases, { cwd: runDir });
  const baselineHash = fingerprint({ cases, baseline });
  await writeFile(join(runDir, "baseline.json"), JSON.stringify({ cases, expected: baseline, sha256: baselineHash }, null, 2));
  progress(`Python baseline saved for ${cases.length} cases; SHA-256 ${baselineHash}.`);

  const crate = join(runDir, "rust");
  await mkdir(join(crate, "src"), { recursive: true });
  await writeFile(join(crate, "Cargo.toml"), '[package]\nname = "wagtail_route_demo"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\nserde = { version = "1", features = ["derive"] }\nserde_json = "1"\n');
  await verificationLoop({
    maxFailures,
    async migrate(attempt, feedback) {
      stage = "migrate";
      progress(`Migration attempt ${attempt} started.`);
      const rust = await agent("migration", attempt, `Return ONLY Rust source code for src/main.rs, no markdown. Use serde and serde_json. ${contract}\nPython reference:\n${source}\nPrevious failures:\n${feedback}`);
      const rustCode = rust.trim().replace(/^```(?:rust)?\s*/i, "").replace(/\s*```$/, "");
      await writeFile(join(crate, "src", "main.rs"), rustCode);
    },
    async compare(attempt) {
      stage = "verification";
      let mismatch;
      try {
        const actual = runCases(cargo, ["run", "--quiet", "--manifest-path", join(crate, "Cargo.toml")], cases, { cwd: crate, timeout: 300000 });
        mismatch = differences(cases, baseline, actual);
      } catch (error) {
        mismatch = [{ name: "build-or-execution", message: String(error.message).slice(0, 8000) }];
      }
      await writeFile(join(runDir, `verification-${attempt}.json`), JSON.stringify({ baselineHash, mismatch }, null, 2));
      return mismatch;
    },
    async onFailure(attempt, mismatch) {
      failures++;
      record("failed_comparison", mismatch, attempt);
      progress(`Verification attempt ${attempt} failed (${mismatch.length} issue(s)).`);
    },
    async decide(attempt, mismatch) {
      const review = parseJson(await agent("verification", attempt, `Review this failed deterministic comparison. Return ONLY JSON {"next":"plan" or "migrate","reason":"..."}. Choose plan if the migration approach needs revision, otherwise migrate. Do not declare it passed. Contract: ${contract}\nMismatch: ${JSON.stringify(mismatch)}`));
      record("verification_decision", review, attempt);
      return review;
    },
    async replan(attempt, feedback) {
      stage = "plan";
      const revised = await agent("planner", attempt + 1, `Revise the migration approach in light of this failure. Keep the original Python baseline and test expectations unchanged.\n${contract}\n${feedback}`);
      await writeFile(join(runDir, `plan-${attempt + 1}.md`), revised);
      progress("Verification returned the task to planning before retrying migration.");
      return revised;
    },
    async onPass() {
      progress(`Verification passed: ${cases.length} baseline comparisons.`);
      updateRun.run("passed", stage, failures, new Date().toISOString(), `${cases.length} comparisons passed`, runId);
      console.log(`Run ${runId} passed. Artifacts: ${runDir}`);
    },
    async onPause(history) {
      stage = "human-review";
      let summary;
      try {
        summary = await agent("failure-summary", 1, `Summarize a failed migration for a human: behavior, key mismatch, attempts, and recommended next decisions. Avoid inventing facts. Contract: ${contract}\nFailures: ${JSON.stringify(history)}\nArtifacts: ${runDir}`);
      } catch (error) {
        summary = `Summary agent failed: ${error.message}\nFailures: ${JSON.stringify(history)}`;
      }
      await writeFile(join(runDir, "human-review.md"), summary);
      progress(`Paused after ${maxFailures} failed attempts. Human review required. ${summary.slice(0, 1500)}`);
      updateRun.run("human_review", stage, failures, new Date().toISOString(), summary, runId);
      process.exitCode = 2;
    },
  });
} catch (error) {
  record("error", String(error.message));
  updateRun.run("error", stage, failures, new Date().toISOString(), String(error.message), runId);
  process.exitCode = 1;
} finally {
  db.close();
}
