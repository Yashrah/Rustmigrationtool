import { execFile } from "node:child_process";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import type { DiscoveryDocument } from "./contract.ts";

const execFileAsync = promisify(execFile);
const enginePath = fileURLToPath(new URL("../engine/discover.py", import.meta.url));
const packageDir = fileURLToPath(new URL("..", import.meta.url));

export type EnginePaths = { out: string; detailsOut: string };

export async function runEngine(
  dir: string,
  meta: { repoUrl: string; commit: string },
  paths: EnginePaths,
): Promise<DiscoveryDocument> {
  const args = [
    dir,
    "--repo-url",
    meta.repoUrl,
    "--commit",
    meta.commit,
    "--out",
    paths.out,
    "--details-out",
    paths.detailsOut,
  ];
  // DISCOVERY_ENGINE names the Rust binary (crates/discovery), which also reads
  // JavaScript and TypeScript. Unset, the Python engine runs.
  const binary = process.env.DISCOVERY_ENGINE;
  const python = process.env.DISCOVERY_PYTHON ?? "python3";
  try {
    await execFileAsync(binary ?? python, binary ? args : [enginePath, ...args], {
      maxBuffer: 64 * 1024 * 1024,
    });
  } catch (error) {
    const stderr =
      error && typeof error === "object" && "stderr" in error ? String(error.stderr).trim() : "";
    throw new Error(`Discovery engine failed for ${dir}${stderr ? `: ${stderr}` : ""}`, {
      cause: error,
    });
  }
  const raw = await readFile(paths.out, "utf8");
  return JSON.parse(raw) as DiscoveryDocument;
}

export type ProfileResult = { profile: unknown } | { profileError: string } | undefined;

export type RouteProfileResult =
  { routeProfile: unknown } | { routeProfileError: string } | undefined;

/** Runs the JSON-array command in env var `name`; undefined when it is unset. */
async function runJsonCommand(
  name: string,
  placeholders: Record<string, string> = {},
): Promise<{ value: object } | { error: string } | undefined> {
  const spec = process.env[name];
  if (!spec) return undefined;
  try {
    const argv: unknown = JSON.parse(spec);
    if (
      !Array.isArray(argv) ||
      argv.length === 0 ||
      !argv.every((arg) => typeof arg === "string")
    ) {
      return { error: `${name} is not a JSON array of strings` };
    }
    const [command, ...args] = (argv as string[]).map((arg) => placeholders[arg] ?? arg) as [
      string,
      ...string[],
    ];
    const { stdout } = await execFileAsync(command, args, {
      cwd: packageDir,
      timeout: 10 * 60 * 1000,
      maxBuffer: 64 * 1024 * 1024,
    });
    const parsed: unknown = JSON.parse(stdout);
    if (parsed === null || typeof parsed !== "object" || Array.isArray(parsed)) {
      return { error: "profile command did not print a JSON object" };
    }
    return { value: parsed };
  } catch (error) {
    return { error: error instanceof Error ? error.message : String(error) };
  }
}

export async function runProfile(): Promise<ProfileResult> {
  const result = await runJsonCommand("DISCOVERY_PROFILE_CMD");
  if (result === undefined) return undefined;
  return "value" in result ? { profile: result.value } : { profileError: result.error };
}

/** An argument equal to "{repo}" or "{details}" is replaced with that path. */
export async function runRouteProfile(paths: {
  repoDir: string;
  detailsPath: string;
}): Promise<RouteProfileResult> {
  const result = await runJsonCommand("DISCOVERY_ROUTE_PROFILE_CMD", {
    "{repo}": paths.repoDir,
    "{details}": paths.detailsPath,
  });
  if (result === undefined) return undefined;
  return "value" in result ? { routeProfile: result.value } : { routeProfileError: result.error };
}
