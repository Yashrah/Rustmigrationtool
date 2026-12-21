import { readFile } from "node:fs/promises";
import { parseEnv } from "node:util";
import { spawnSync } from "node:child_process";

const args = process.argv.slice(2);
let env = { ...process.env };
const envIndex = args.indexOf("--env-file");
if (envIndex !== -1) {
  const file = args[envIndex + 1];
  if (!file) throw new Error("--env-file requires a file path");
  const values = parseEnv(await readFile(file, "utf8"));
  for (const name of ["FACTORY_API_KEY", "FACTORY_VERCEL", "BOARD_TOKEN", "BOARD_SCOPE", "BOARD_CHANNEL"]) {
    if (env[name] === undefined && values[name] !== undefined) env[name] = values[name];
  }
  args.splice(envIndex, 2);
}
env.FACTORY_API_KEY ||= env.FACTORY_VERCEL;
const check = args.includes("--check");
if (args.some((arg) => arg !== "--check")) throw new Error("Usage: node launch.mjs [--check] [--env-file PATH]");
if (check) {
  let ready = true;
  for (const [name, cmd] of [["Python", env.PYTHON || "python"], ["Cargo", env.CARGO || "cargo"]]) {
    const result = spawnSync(cmd, ["--version"], { env, encoding: "utf8", windowsHide: true });
    const ok = !result.error && result.status === 0;
    console.log(`${name}: ${ok ? result.stdout.trim() : "not available"}`);
    ready &&= ok;
  }
  console.log(`Factory key: ${env.FACTORY_API_KEY ? "present (not verified)" : "not set"}`);
  try {
    await import("@factory/droid-sdk/node");
    console.log("Factory SDK: installed");
  } catch {
    console.log("Factory SDK: not installed");
    ready = false;
  }
  if (!env.FACTORY_API_KEY) ready = false;
  process.exitCode = ready ? 0 : 1;
} else {
  Object.assign(process.env, env);
  await import("./run.mjs");
}
