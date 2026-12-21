import { spawnSync } from "node:child_process";
import { readFile } from "node:fs/promises";
import { isDeepStrictEqual } from "node:util";

function parseOutput(output, count) {
  const lines = output.trim() ? output.trim().split(/\r?\n/) : [];
  if (lines.length !== count)
    throw new Error(`Expected ${count} JSON results; received ${lines.length}`);
  return lines.map((line) => JSON.parse(line));
}

function validateCommand(spec) {
  if (
    !spec ||
    typeof spec.command !== "string" ||
    !spec.command ||
    !Array.isArray(spec.args) ||
    !spec.args.every((arg) => typeof arg === "string")
  ) {
    throw new Error("Source and target commands must have command and string args");
  }
}

function invoke(spec, context, input, cwd) {
  validateCommand(spec);
  const replace = (text) =>
    text.replaceAll("{repo}", context.repo).replaceAll("{rust}", context.rust);
  const result = spawnSync(replace(spec.command), spec.args.map(replace), {
    cwd,
    input,
    encoding: "utf8",
    timeout: 120000,
    maxBuffer: 8 * 1024 * 1024,
    windowsHide: true,
  });
  if (result.error || result.status !== 0)
    throw new Error(
      `Adapter command failed: ${result.error?.message || result.stderr || `exit ${result.status}`}`.slice(
        0,
        8000,
      ),
    );
  return result.stdout;
}

export async function prepare(context) {
  const config = process.env.VERIFICATION_CONTRACT;
  if (!config) throw new Error("VERIFICATION_CONTRACT must name a trusted JSONL contract file");
  const manifest = JSON.parse(await readFile(config, "utf8"));
  const labels = context.taskMessage.labels;
  if (!manifest.planId || manifest.planId !== labels.plan_id)
    throw new Error("Verification contract planId does not match the Board task");
  const spec = manifest.tasks?.[labels.step];
  if (
    !spec ||
    typeof spec.contract !== "string" ||
    typeof spec.scope !== "string" ||
    !Array.isArray(spec.coveredUnits) ||
    !Array.isArray(spec.cases) ||
    !spec.cases.length ||
    spec.cases.length > 1000
  ) {
    throw new Error("Task contract must provide contract, scope, coveredUnits and 1–1000 cases");
  }
  const names = new Set();
  validateCommand(spec.source);
  validateCommand(spec.target);
  for (const item of spec.cases) {
    if (
      !item ||
      typeof item.name !== "string" ||
      !item.name ||
      names.has(item.name) ||
      !Object.hasOwn(item, "input") ||
      JSON.stringify(item.input) === undefined
    )
      throw new Error("Each case needs a unique name and JSON input");
    names.add(item.name);
  }
  const input = spec.cases.map((item) => JSON.stringify(item.input)).join("\n") + "\n";
  const expected = parseOutput(
    invoke(spec.source, context, input, context.repo),
    spec.cases.length,
  );
  return {
    contract: spec.contract,
    scope: spec.scope,
    coveredUnits: spec.coveredUnits,
    evidence: { cases: spec.cases, expected, target: spec.target },
  };
}

export async function compare(context) {
  const { cases, expected, target } = context.baseline.evidence;
  const input = cases.map((item) => JSON.stringify(item.input)).join("\n") + "\n";
  const actual = parseOutput(invoke(target, context, input, context.rust), cases.length);
  const issues = [];
  for (let i = 0; i < cases.length; i++) {
    if (!isDeepStrictEqual(expected[i], actual[i]))
      issues.push({
        name: cases[i].name,
        input: cases[i].input,
        expected: expected[i],
        actual: actual[i],
      });
  }
  return issues;
}
