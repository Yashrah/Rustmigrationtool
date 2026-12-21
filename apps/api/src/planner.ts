import { createHash } from "node:crypto";
import type { DiscoveryDocument, HierarchyNode } from "@rust-migration/discovery/contract";
import schema from "@rust-migration/discovery/schema.json" with { type: "json" };
import { Ajv2020 } from "ajv/dist/2020.js";
import { dependencyGroups } from "./dependencies.ts";
import { parseRepository } from "./repository.ts";

const validate = new Ajv2020().compile<DiscoveryDocument>(schema);
export class InvalidReport extends Error {}

type Task = {
  id: string;
  kind: "setup" | "port" | "routes" | "checkpoint" | "verify";
  title: string;
  instructions: string;
  units: string[];
  stage: number;
  dependsOn: string[];
};

export type Plan = {
  planId: string;
  source: DiscoveryDocument["source"];
  tasks: Task[];
  warnings: string[];
};

const LANGUAGE_NAMES: Record<string, string> = {
  python: "Python",
  javascript: "JavaScript",
  typescript: "TypeScript",
};

function sorted(values: string[]) {
  return [...new Set(values)].sort();
}

function inspect(body: unknown) {
  try {
    if (!validate(body)) throw new InvalidReport("Expected a Discovery 0.1 JSON report");
  } catch (error) {
    if (error instanceof RangeError) throw new InvalidReport("Discovery hierarchy is too deep");
    throw error;
  }
  const { repoUrl, commit } = body.source;
  if (
    (repoUrl !== null && !parseRepository(body.source)) ||
    (commit !== null && !/^[\da-f]{1,64}$/i.test(commit))
  ) {
    throw new InvalidReport("Invalid Discovery source URL or commit");
  }
  if (body.hierarchy.kind !== "dir")
    throw new InvalidReport("Expected a repository root directory");
  return body;
}

function collectUnits(document: DiscoveryDocument) {
  const units = new Map<string, HierarchyNode>();
  const routeFiles = new Set(document.routes.map((r) => r.file));
  const pending = [document.hierarchy];
  while (pending.length) {
    const node = pending.pop();
    if (!node || node.role) continue;
    if (node.kind === "dir") {
      for (const child of node.children) pending.push(child);
    } else if (node.kind === "module") {
      if (!node.path) throw new InvalidReport("Each module needs a path");
      // Modules with only module-level code (e.g. constants) still need a port.
      if (!node.children.length && node.lines && !routeFiles.has(node.path)) {
        units.set(node.path, node);
      }
      for (const unit of node.children) {
        if (
          (unit.kind !== "class" && unit.kind !== "function") ||
          unit.path !== node.path ||
          !unit.id ||
          unit.id !== `${node.path}::${unit.name}`
        ) {
          throw new InvalidReport("Invalid function or class in Discovery hierarchy");
        }
        // Python overloads and redefinitions can share a qualified name.
        units.set(unit.id, unit);
      }
    } else {
      throw new InvalidReport("Expected a module or directory");
    }
  }
  return units;
}

export function planMigration(body: unknown): Plan {
  const document = inspect(body);
  const { repoUrl, commit } = document.source;
  const source = { repoUrl, commit };
  const units = collectUnits(document);
  const language = LANGUAGE_NAMES[document.summary.language] ?? "Python";
  if (!units.size && !document.routes.length) {
    throw new InvalidReport(`No ${language} implementation or routes to port`);
  }
  const warnings: string[] = [];
  if (document.skippedFiles.length) {
    warnings.push(
      `Discovery skipped ${document.skippedFiles.length} files. Review them before cutover.`,
    );
  }
  const graph = new Map<string, string[]>();
  const utilities = new Set(document.utils.map((util) => util.id));
  let missingEdges = false;
  for (const id of [...units.keys()].sort()) {
    const unit = units.get(id);
    if (unit?.kind !== "module" && !unit?.dependsOn) missingEdges = true;
    const dependencies = sorted(unit?.dependsOn ?? []);
    if (dependencies.some((dep) => !units.has(dep))) {
      throw new InvalidReport("A dependency refers to a missing unit");
    }
    graph.set(id, dependencies);
  }
  if (missingEdges)
    warnings.push("Some units lack dependency data. Run Discovery again for full ordering.");

  const tasks = new Map<string, Task>();
  const leaves = new Set<string>();
  function add(
    kind: Task["kind"],
    title: string,
    instructions: string,
    needs: string[],
    members: string[] = [],
  ): string {
    let dependsOn = sorted(needs);
    // Board accepts at most 20 direct prerequisites. Keep the same reachability
    // with a tree of integration checks for wide joins.
    while (dependsOn.length > 20) {
      const checks: string[] = [];
      for (let i = 0; i < dependsOn.length; i += 20) {
        checks.push(
          add(
            "checkpoint",
            "Check the integrated Rust changes",
            "Compile these prerequisites together and run their parity tests.",
            dependsOn.slice(i, i + 20),
          ),
        );
      }
      dependsOn = checks;
    }
    const id = `task-${tasks.size + 1}`;
    let stage = 0;
    for (const dep of dependsOn) {
      const parent = tasks.get(dep);
      if (!parent) throw new Error("Prerequisite out of order");
      stage = Math.max(stage, parent.stage + 1);
      leaves.delete(dep);
    }
    tasks.set(id, { id, stage, kind, title, instructions, units: members, dependsOn });
    leaves.add(id);
    return id;
  }

  const setup = add(
    "setup",
    `Set up the Rust workspace and capture ${language} behavior`,
    `Pin the source revision, create a Cargo workspace and record reference outputs and errors for ${document.summary.files} ${language} files. Use the existing tests as fixtures.`,
    [],
  );
  const owners = new Map<string, string>();
  const groups = dependencyGroups(graph);
  // Reports from older workers carry utility hints but no call edges.
  const legacy = missingEdges && [...graph.values()].every((edges) => !edges.length);
  if (legacy)
    groups.sort(
      (a, b) =>
        Number(b.some((id) => utilities.has(id))) - Number(a.some((id) => utilities.has(id))),
    );
  let foundation = setup;
  let sharedPhase = legacy;
  for (const members of groups) {
    const shared = members.some((id) => utilities.has(id));
    if (sharedPhase && !shared) {
      sharedPhase = false;
      if (owners.size)
        foundation = add(
          "checkpoint",
          "Verify shared Rust utilities",
          "Run the utility parity tests before porting callers.",
          [...owners.values()],
        );
    }
    const needs = new Set<string>();
    const tests: string[] = [];
    const hazards: string[] = [];
    for (const id of members) {
      for (const dep of graph.get(id) ?? []) {
        const owner = owners.get(dep);
        if (owner) needs.add(owner); // Internal edges stay inside a recursive group.
      }
      const unit = units.get(id);
      tests.push(...(unit?.tests ?? []));
      hazards.push(...(unit?.hazards ?? []));
    }
    const title =
      members.length > 1
        ? `Port ${members.length} mutually dependent units together`
        : `Port ${shared ? "shared utility " : ""}${members[0]} to Rust`;
    const instructions = [
      "Preserve inputs, outputs and errors. Add Rust parity tests.",
      tests.length ? `Use ${sorted(tests).join(", ")} as references.` : "",
      hazards.length ? `Check ${language} behavior for ${sorted(hazards).join(", ")}.` : "",
    ]
      .filter(Boolean)
      .join(" ");
    const task = add("port", title, instructions, needs.size ? [...needs] : [foundation], members);
    for (const id of members) owners.set(id, task);
  }

  const routes = Map.groupBy(document.routes, (route) => route.file);
  for (const file of [...routes.keys()].sort()) {
    const needs = new Set<string>();
    const checks: string[] = [];
    for (const route of routes.get(file) ?? []) {
      const handler = route.handlerId && owners.get(route.handlerId);
      if (handler) needs.add(handler);
      const target = route.handlerId || route.handler || "unresolved handler";
      checks.push(
        `${route.framework} ${route.methods?.join("/") ?? route.kind} ${route.pattern ?? route.name ?? ""} → ${target}`,
      );
      if (!handler)
        warnings.push(`Resolve the target in ${file} at line ${route.line} before wiring routes.`);
    }
    add(
      "routes",
      `Wire Rust routes from ${file}`,
      `Match routing, response bodies and status codes. Verify ${sorted(checks).join(", ")}.`,
      needs.size ? [...needs] : [foundation],
    );
  }
  add(
    "verify",
    "Verify end-to-end parity before cutover",
    `Run cargo test and compare ${language} and Rust outputs, errors and route responses on the same fixtures. Resolve skipped files and unmatched routes.`,
    [...leaves],
  );

  const usage = new Map(document.utils.map((util) => [util.id, 1 + util.usedBy]));
  const priority = (task: Task) => task.units.reduce((n, id) => n + (usage.get(id) ?? 0), 0);
  const ordered = [...tasks.values()].sort(
    (a, b) => a.stage - b.stage || priority(b) - priority(a),
  );
  const ids = new Map(ordered.map((task, i) => [task.id, `task-${i + 1}`]));
  for (const task of ordered) {
    task.id = ids.get(task.id) ?? task.id;
    task.dependsOn = task.dependsOn.map((id) => ids.get(id) ?? id);
  }
  // Exclude generatedAt and profiling noise so a retried worker reuses the plan.
  const planId = createHash("sha256")
    .update(JSON.stringify(["verification-v1", source, ordered]))
    .digest("hex");
  return { planId, source, tasks: ordered, warnings: sorted(warnings) };
}
