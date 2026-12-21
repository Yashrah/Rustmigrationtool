import { mkdir, readdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

export type JobRecord = {
  jobId: string;
  repoUrl: string;
  commit: string;
  generatedAt: string;
  documentPath: string;
};

const JOB_ID = /^[A-Za-z0-9_-]{1,64}$/;

export function resolveOutDir(option?: string): string {
  return (
    option ?? process.env.DISCOVERY_OUT_DIR ?? fileURLToPath(new URL("../out", import.meta.url))
  );
}

export async function recordJob(outDir: string, record: JobRecord): Promise<void> {
  const dir = join(outDir, "jobs");
  await mkdir(dir, { recursive: true });
  await writeFile(join(dir, `${record.jobId}.json`), `${JSON.stringify(record, null, 2)}\n`);
}

export async function findJob(outDir: string, jobId: string): Promise<JobRecord | undefined> {
  if (!JOB_ID.test(jobId)) return undefined;
  let parsed: unknown;
  try {
    parsed = JSON.parse(await readFile(join(outDir, "jobs", `${jobId}.json`), "utf8"));
  } catch {
    return undefined;
  }
  if (
    parsed === null ||
    typeof parsed !== "object" ||
    typeof (parsed as JobRecord).documentPath !== "string"
  ) {
    return undefined;
  }
  return parsed as JobRecord;
}

export async function listJobs(outDir: string): Promise<JobRecord[]> {
  let names: string[];
  try {
    names = await readdir(join(outDir, "jobs"));
  } catch {
    return [];
  }
  const jobs: JobRecord[] = [];
  for (const name of names) {
    if (!name.endsWith(".json")) continue;
    const job = await findJob(outDir, name.slice(0, -".json".length));
    if (job) jobs.push(job);
  }
  jobs.sort((a, b) => b.generatedAt.localeCompare(a.generatedAt));
  return jobs;
}
