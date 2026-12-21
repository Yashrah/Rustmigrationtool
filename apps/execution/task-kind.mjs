import { readFileSync } from "node:fs";

try {
  const data = JSON.parse(readFileSync(0, "utf8"));
  const message = data?.message ?? data?.messages?.[0] ?? data;
  const text = message?.text;
  const kind = message?.labels?.task_type;
  if (
    typeof text !== "string" ||
    !["setup", "port", "routes", "checkpoint", "verify"].includes(kind)
  ) {
    throw new Error("Task is missing its structured task_type label; regenerate the plan");
  }
  const match = text.match(/^(https:\/\/[^\s]+)\s+@\s+([a-f\d]{7,64})\s*$/im);
  if (!match || message.labels.repo_url !== match[1])
    throw new Error("Task is missing its source URL or commit");
  const units = text.match(/^Verification units: (.+)$/m);
  if (!units || !Array.isArray(JSON.parse(units[1])))
    throw new Error("Task is missing its structured unit scope; regenerate the plan");
  process.stdout.write(`${kind}\n${match[2].toLowerCase()}`);
} catch (error) {
  console.error(`Cannot classify Board task: ${error.message}`);
  process.exitCode = 1;
}
