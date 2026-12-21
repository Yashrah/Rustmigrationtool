import { spawnSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { dirname, join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import { verificationLoop } from "../../demo/loop.mjs";
import { agentInvocation } from "./agent.mjs";
import { writeReceipt } from "./receipt.mjs";
import { compareVerification, loadAdapter, prepareVerification } from "./verifier.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const limit = 5;

function command(program, args, options = {}) {
  const result = spawnSync(program, args, {
    encoding: "utf8",
    timeout: 300000,
    maxBuffer: 8 * 1024 * 1024,
    windowsHide: true,
    ...options,
  });
  if (result.error || result.status !== 0)
    throw new Error(
      `${program}: ${result.error?.message ?? result.stderr ?? `exit ${result.status}`}`.slice(
        0,
        8000,
      ),
    );
  return result.stdout;
}

export async function runGate({ compare, repair, summarize, notify, event, maxFailures = limit }) {
  return verificationLoop({
    maxFailures,
    async migrate(attempt, feedback) {
      if (attempt > 1) await repair(attempt, feedback);
    },
    async compare(attempt) {
      const started = Date.now();
      let issues;
      try {
        issues = await compare(attempt);
      } catch (error) {
        issues = [{ name: "build-or-execution", message: String(error.message).slice(0, 8000) }];
      }
      await event("comparison", attempt, { durationMs: Date.now() - started, issues });
      return issues;
    },
    async onFailure(attempt, issues) {
      await notify(`Verification attempt ${attempt} failed: ${issues.length} issue(s).`);
    },
    async decide() {
      return {
        next: "migrate",
        reason: "Repair the reported mismatch and rerun the same fixtures.",
      };
    },
    async replan() {
      throw new Error("Replanning is not supported by this adapter");
    },
    async onPass(attempt) {
      await event("passed", attempt, {});
      await notify(`Verification passed on attempt ${attempt}.`);
    },
    async onPause(history) {
      const summary = await summarize(history);
      await event("human_review", history.length, { summary, history });
      await notify(
        `Verification paused after ${history.length} failures. Human review required. ${summary.slice(0, 1000)}`,
      );
    },
  });
}

async function main() {
  const workdir = resolve(process.env.EXECUTION_WORKDIR || "");
  const task = process.env.BOARD_TASK;
  if (!process.env.EXECUTION_WORKDIR || !task)
    throw new Error("EXECUTION_WORKDIR and BOARD_TASK are required");
  const adapter = await loadAdapter(process.env.VERIFICATION_ADAPTER);
  const payload = JSON.parse(process.env.VERIFICATION_TASK_JSON || "{}");
  const message = payload?.message ?? payload?.messages?.[0] ?? payload;
  const labels = message?.labels ?? {};
  const unitLine = message?.text?.match(/^Verification units: (.+)$/m);
  const units = unitLine ? JSON.parse(unitLine[1]) : null;
  if (!Array.isArray(units) || !units.every((unit) => typeof unit === "string"))
    throw new Error("Board task must contain a valid structured unit scope");
  const repo = join(workdir, "repo");
  const rust = join(workdir, "rust");
  if (!/^[a-f\d]{7,64}$/i.test(process.env.VERIFICATION_SOURCE_COMMIT || ""))
    throw new Error("The Board task source commit is required");
  const commit = command("git", ["-C", repo, "rev-parse", "HEAD"]).trim();
  if (!commit.toLowerCase().startsWith(process.env.VERIFICATION_SOURCE_COMMIT.toLowerCase()))
    throw new Error("The checkout does not match the Board task source commit");
  function checkSource() {
    if (
      command("git", ["-C", repo, "rev-parse", "HEAD"]).trim() !== commit ||
      command("git", ["-C", repo, "status", "--porcelain", "--untracked-files=all"]).trim()
    ) {
      throw new Error("The source checkout changed; preserve the original commit and files");
    }
  }
  checkSource();
  const context = {
    repo,
    rust,
    workdir,
    task,
    sourceCommit: commit,
    sourceRepoUrl: labels.repo_url,
    taskMessage: message,
    units,
  };
  const prepared = await prepareVerification(adapter, context);
  checkSource();
  const baseline = { ...prepared, commit };
  const baselineHash = createHash("sha256").update(JSON.stringify(baseline)).digest("hex");
  const id = randomUUID();
  const dir = join(workdir, "verification", id);
  await mkdir(dir, { recursive: true });
  await writeFile(join(dir, "baseline.json"), JSON.stringify(baseline, null, 2));
  const database = resolve(
    process.env.VERIFICATION_SQLITE_PATH || join(workdir, "verification.sqlite"),
  );
  const db = new DatabaseSync(database);
  db.exec(
    `CREATE TABLE IF NOT EXISTS verification_runs (id TEXT PRIMARY KEY, board_task TEXT NOT NULL, plan_id TEXT, step_id TEXT, source_commit TEXT NOT NULL, adapter TEXT NOT NULL, baseline_hash TEXT NOT NULL, status TEXT NOT NULL, started_at TEXT NOT NULL, finished_at TEXT); CREATE TABLE IF NOT EXISTS verification_events (run_id TEXT NOT NULL, attempt INTEGER NOT NULL, kind TEXT NOT NULL, details TEXT NOT NULL, created_at TEXT NOT NULL);`,
  );
  db.prepare("INSERT INTO verification_runs VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)").run(
    id,
    task,
    labels.plan_id ?? null,
    labels.step ?? null,
    commit,
    process.env.VERIFICATION_ADAPTER,
    baselineHash,
    "running",
    new Date().toISOString(),
    null,
  );
  const record = db.prepare("INSERT INTO verification_events VALUES (?, ?, ?, ?, ?)");
  const event = async (kind, attempt, details) => {
    record.run(id, attempt, kind, JSON.stringify(details), new Date().toISOString());
  };
  const notify = async (message) => {
    const result = spawnSync(
      process.env.VERCEL_CLI || "vercel",
      ["board", "reply", task, message],
      { encoding: "utf8", timeout: 30000, windowsHide: true },
    );
    if (result.error || result.status !== 0)
      await event("board_error", 0, {
        message: result.error?.message || result.stderr || `exit ${result.status}`,
      });
  };
  const runAgent = (promptFile, readOnly = false) => {
    const { program, args, input } = agentInvocation({ promptFile, workdir, readOnly });
    return command(program, args, { cwd: workdir, input });
  };
  try {
    const initialPrompt = join(dir, "execution.md");
    const workerPrompt = await readFile(join(here, "worker.md"), "utf8");
    await writeFile(
      initialPrompt,
      `${workerPrompt}\n\nVerification contract:\n${prepared.contract}\n`,
    );
    const initialStarted = Date.now();
    try {
      runAgent(initialPrompt);
      await event("agent", 1, {
        role: "execution",
        durationMs: Date.now() - initialStarted,
        outcome: "success",
        inputTokens: null,
        outputTokens: null,
      });
    } catch (error) {
      await event("agent", 1, {
        role: "execution",
        durationMs: Date.now() - initialStarted,
        outcome: "error",
        inputTokens: null,
        outputTokens: null,
        error: error.message,
      });
      throw error;
    }
    const result = await runGate({
      event,
      notify,
      async compare(attempt) {
        checkSource();
        command(
          process.env.CARGO || "cargo",
          ["build", "--manifest-path", join(rust, "Cargo.toml")],
          { cwd: rust },
        );
        command(
          process.env.CARGO || "cargo",
          ["test", "--manifest-path", join(rust, "Cargo.toml")],
          { cwd: rust },
        );
        const issues = await compareVerification(adapter, context, prepared, attempt);
        checkSource();
        await writeFile(
          join(dir, `attempt-${attempt}.json`),
          JSON.stringify({ baselineHash, issues }, null, 2),
        );
        return issues;
      },
      async repair(attempt, feedback) {
        const prompt = join(dir, `repair-${attempt}.md`);
        await writeFile(
          prompt,
          `The Board task is ${task}. Repair only the Rust workspace at ${rust}. Keep source, test cases and baseline unchanged. Use these verification failures:\n\n${feedback}\n\nVerification contract:\n${prepared.contract}\nRun cargo build and cargo test. Do not push or create a pull request.\n`,
        );
        const started = Date.now();
        try {
          runAgent(prompt);
          await event("agent", attempt, {
            role: "repair",
            durationMs: Date.now() - started,
            outcome: "success",
            inputTokens: null,
            outputTokens: null,
          });
        } catch (error) {
          await event("agent", attempt, {
            role: "repair",
            durationMs: Date.now() - started,
            outcome: "error",
            inputTokens: null,
            outputTokens: null,
            error: error.message,
          });
          throw error;
        }
      },
      async summarize(history) {
        const fallback = `Latest issue: ${JSON.stringify(history.at(-1)?.issues?.[0] ?? "unknown").slice(0, 600)}. Review ${dir}.`;
        const prompt = join(dir, "summarize.md");
        await writeFile(
          prompt,
          `Summarize these failed Python-to-Rust comparisons for a human in at most four sentences. State the behavior, latest mismatch, attempt count and a recommended next step. Do not edit files.\n${JSON.stringify(history)}`,
        );
        const started = Date.now();
        try {
          const output = runAgent(prompt, true).trim();

          await event("agent", history.length, {
            role: "failure-summary",
            durationMs: Date.now() - started,
            outcome: "success",
            inputTokens: null,
            outputTokens: null,
          });
          return output.slice(-2000) || fallback;
        } catch (error) {
          await event("agent", history.length, {
            role: "failure-summary",
            durationMs: Date.now() - started,
            outcome: "error",
            inputTokens: null,
            outputTokens: null,
            error: error.message,
          });
          return fallback;
        }
      },
    });
    if (result.status === "passed" && labels.task_type === "verify")
      await writeReceipt(workdir, task, commit, id, prepared.scope);
    db.prepare("UPDATE verification_runs SET status=?, finished_at=? WHERE id=?").run(
      result.status,
      new Date().toISOString(),
      id,
    );
    if (result.status !== "passed") {
      const blocked = spawnSync(
        process.env.VERCEL_CLI || "vercel",
        [
          "board",
          "tasks",
          "block",
          task,
          "Verification failed five times; human review required",
          "--kind",
          "needs_input",
        ],
        { encoding: "utf8", timeout: 30000, windowsHide: true },
      );
      if (blocked.error || blocked.status !== 0)
        await event("board_error", 0, {
          message: blocked.error?.message || blocked.stderr || `exit ${blocked.status}`,
        });
      process.exitCode = 1;
    }
  } catch (error) {
    db.prepare("UPDATE verification_runs SET status=?, finished_at=? WHERE id=?").run(
      "error",
      new Date().toISOString(),
      id,
    );
    await event("error", 0, { message: error.message });
    throw error;
  } finally {
    db.close();
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  main().catch((error) => {
    console.error(`Verification failed: ${error.message}`);
    process.exitCode = 1;
  });
}
