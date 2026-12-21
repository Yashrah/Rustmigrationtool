import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";

export const maxFailures = 5;

export function parseJson(text) {
  const cleaned = text.trim().replace(/^```(?:json)?\s*/i, "").replace(/\s*```$/, "");
  return JSON.parse(cleaned);
}

export function validateCases(cases) {
  if (!Array.isArray(cases) || cases.length === 0 || cases.length > 100) throw new Error("Expected 1 to 100 cases");
  const names = new Set();
  function page(p, depth = 0, location = "tree") {
    if (!p || typeof p !== "object" || Array.isArray(p)) throw new Error(`${location} must be a page object`);
    if (!Number.isSafeInteger(p.id)) throw new Error(`${location}.id must be an integer`);
    if (typeof p.slug !== "string") throw new Error(`${location}.slug must be a string`);
    if (typeof p.live !== "boolean") throw new Error(`${location}.live must be a boolean`);
    if (depth > 20) throw new Error(`${location} exceeds the maximum tree depth`);
    const children = p.children ?? [];
    if (!Array.isArray(children) || children.length > 100) throw new Error(`${location}.children must be an array of at most 100 pages`);
    const slugs = new Set();
    for (const [index, child] of children.entries()) {
      page(child, depth + 1, `${location}.children[${index}]`);
      if (slugs.has(child.slug)) throw new Error(`${location} has duplicate child slug ${JSON.stringify(child.slug)}`);
      slugs.add(child.slug);
    }
  }
  for (const test of cases) {
    if (!test || typeof test.name !== "string" || !test.name.trim() || names.has(test.name) || !Array.isArray(test.path) || test.path.length > 20 || !test.path.every((x) => typeof x === "string")) throw new Error("Invalid case");
    names.add(test.name);
    page(test.tree, 0, `case ${JSON.stringify(test.name)}.tree`);
  }
  return cases;
}

export async function generateCases(seed, generate, attempts = 3) {
  let feedback = "";
  for (let attempt = 1; attempt <= attempts; attempt++) {
    const text = await generate(attempt, feedback);
    try {
      const generated = parseJson(text);
      if (!Array.isArray(generated) || generated.length === 0 || generated.length > 20) throw new Error("Return a JSON array containing 1 to 20 new cases");
      return validateCases([...seed, ...generated]);
    } catch (error) {
      feedback = error.message;
    }
  }
  throw new Error(`Test writer failed to generate valid cases after ${attempts} attempts: ${feedback}`);
}

export function runProcess(command, args, { cwd, input, timeout = 120000 } = {}) {
  const result = spawnSync(command, args, { cwd, input, encoding: "utf8", timeout, maxBuffer: 8 * 1024 * 1024, windowsHide: true });
  if (result.error || result.status !== 0) throw new Error(`${command} failed: ${result.error?.message ?? result.stderr ?? `exit ${result.status}`}`);
  return result.stdout;
}

export function runCases(command, args, cases, options = {}) {
  const input = cases.map((test) => JSON.stringify({ tree: test.tree, path: test.path })).join("\n") + "\n";
  const output = runProcess(command, args, { ...options, input });
  const lines = output.trim().split(/\r?\n/);
  if (lines.length !== cases.length) throw new Error(`Expected ${cases.length} results, got ${lines.length}`);
  return lines.map((line) => {
    const result = JSON.parse(line);
    if (!result || ![200, 404].includes(result.status) || !(result.page_id === null || Number.isSafeInteger(result.page_id))) throw new Error("Invalid route result");
    return { status: result.status, page_id: result.page_id };
  });
}

export function differences(cases, expected, actual) {
  if (expected.length !== cases.length || actual.length !== cases.length) throw new Error("Result count mismatch");
  return cases.flatMap((test, i) => expected[i].status === actual[i].status && expected[i].page_id === actual[i].page_id ? [] : [{ name: test.name, path: test.path, expected: expected[i], actual: actual[i] }]);
}

export function fingerprint(value) {
  return createHash("sha256").update(JSON.stringify(value)).digest("hex");
}
