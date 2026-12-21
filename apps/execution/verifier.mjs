import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

export async function loadAdapter(selection) {
  if (!selection) throw new Error("No parity adapter selected");
  const adapter = await import(pathToFileURL(resolve(selection)).href);
  if (typeof adapter.prepare !== "function" || typeof adapter.compare !== "function") {
    throw new Error("A verification adapter must export prepare and compare functions");
  }
  return adapter;
}

export async function prepareVerification(adapter, context) {
  const result = await adapter.prepare(context);
  if (
    !result ||
    typeof result !== "object" ||
    Array.isArray(result) ||
    typeof result.contract !== "string" ||
    !result.contract.trim() ||
    typeof result.scope !== "string" ||
    !result.scope.trim() ||
    result.evidence == null ||
    !Array.isArray(result.coveredUnits) ||
    !result.coveredUnits.every((unit) => typeof unit === "string")
  ) {
    throw new Error(
      "Adapter prepare must return a contract, scope, coveredUnits and baseline evidence",
    );
  }
  const baseline = JSON.parse(JSON.stringify(result));
  if (context.units.some((unit) => !baseline.coveredUnits.includes(unit)))
    throw new Error("Adapter does not cover every unit in the Board task");
  return baseline;
}

export async function compareVerification(adapter, context, baseline, attempt) {
  const issues = await adapter.compare({
    ...context,
    baseline: JSON.parse(JSON.stringify(baseline)),
    attempt,
  });
  if (
    !Array.isArray(issues) ||
    issues.some(
      (issue) =>
        !issue ||
        typeof issue !== "object" ||
        Array.isArray(issue) ||
        typeof issue.name !== "string" ||
        !issue.name.trim(),
    )
  ) {
    throw new Error("Adapter compare must return an array of structured issues with names");
  }
  return issues;
}
