import assert from "node:assert/strict";
import { mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type TestContext, test } from "node:test";
import { createDiscoveryServer } from "../src/server.ts";
import { recordJob } from "../src/store.ts";

async function listen(t: TestContext, outDir: string) {
  const server = createDiscoveryServer(outDir);
  await new Promise<void>((ready) => server.listen(0, "127.0.0.1", ready));
  t.after(() => server.close());
  const { port } = server.address() as AddressInfo;
  return `http://127.0.0.1:${port}`;
}

async function seedJobs(t: TestContext) {
  const outDir = await mkdtemp(join(tmpdir(), "discovery-serve-"));
  t.after(() => rm(outDir, { recursive: true, force: true }));
  const docs: Record<string, unknown> = {};
  for (const [jobId, generatedAt, marker] of [
    ["job-old", "2026-12-13T10:00:00Z", "old"],
    ["job-new", "2026-12-13T12:00:00Z", "new"],
  ] as const) {
    const runDir = join(outDir, `run-${marker}`);
    await mkdir(runDir, { recursive: true });
    const documentPath = join(runDir, "discovery.json");
    const document = { schemaVersion: "0.1", marker };
    await writeFile(documentPath, JSON.stringify(document));
    docs[jobId] = document;
    await recordJob(outDir, {
      jobId,
      repoUrl: "https://github.com/example/project",
      commit: "0000000",
      generatedAt,
      documentPath,
    });
  }
  return { outDir, docs };
}

test("the discovery endpoint serves recorded jobs", async (t) => {
  const { outDir, docs } = await seedJobs(t);
  const base = await listen(t, outDir);
  const get = (path: string) => fetch(`${base}${path}`);

  const health = await get("/health");
  assert.equal(health.status, 200);
  assert.deepEqual(await health.json(), { status: "ok" });
  assert.equal(health.headers.get("Access-Control-Allow-Origin"), "*");

  const list = await get("/jobs");
  assert.equal(list.status, 200);
  const { jobs } = await list.json();
  assert.equal(jobs.length, 2);
  assert.deepEqual(
    jobs.map((j: { jobId: string }) => j.jobId),
    ["job-new", "job-old"],
  );
  assert.equal(jobs[0].url, "/jobs/job-new/discovery");
  assert.equal(jobs[0].documentPath, undefined);
  assert.equal(jobs[0].repoUrl, "https://github.com/example/project");

  const document = await get("/jobs/job-old/discovery");
  assert.equal(document.status, 200);
  assert.deepEqual(await document.json(), docs["job-old"]);

  assert.equal((await get("/jobs/no-such-job/discovery")).status, 404);
  const traversal = await get("/jobs/..%2F..%2Fetc%2Fpasswd/discovery");
  assert.equal(traversal.status, 404);

  const post = await fetch(`${base}/jobs`, { method: "POST" });
  assert.equal(post.status, 405);

  const latest = await get("/latest/discovery");
  assert.equal(latest.status, 200);
  assert.deepEqual(await latest.json(), docs["job-new"]);

  assert.equal((await get("/nope")).status, 404);
});

test("an empty outDir lists nothing and has no latest", async (t) => {
  const outDir = await mkdtemp(join(tmpdir(), "discovery-serve-empty-"));
  t.after(() => rm(outDir, { recursive: true, force: true }));
  const base = await listen(t, outDir);

  const list = await fetch(`${base}/jobs`);
  assert.deepEqual(await list.json(), { jobs: [] });

  const latest = await fetch(`${base}/latest/discovery`);
  assert.equal(latest.status, 404);
  assert.deepEqual(await latest.json(), { error: "No discovery output yet" });
});
