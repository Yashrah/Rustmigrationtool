import { execFile } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);

export type ClonedRepo = {
  dir: string;
  commit: string;
  cleanup(): Promise<void>;
};

export async function cloneRepo(repoUrl: string): Promise<ClonedRepo> {
  if (repoUrl.startsWith("-")) {
    throw new Error(`Refusing to clone a URL that looks like a git option: ${repoUrl}`);
  }
  const dir = await mkdtemp(join(tmpdir(), "discovery-"));
  const cleanup = () => rm(dir, { recursive: true, force: true });
  try {
    await execFileAsync("git", ["clone", "--depth", "1", "--", repoUrl, dir]);
    const { stdout } = await execFileAsync("git", ["-C", dir, "rev-parse", "HEAD"]);
    return { dir, commit: stdout.trim(), cleanup };
  } catch (error) {
    await cleanup();
    throw error;
  }
}
