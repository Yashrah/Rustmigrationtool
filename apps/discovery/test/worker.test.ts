import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type TestContext, test } from "node:test";
import { pathToFileURL } from "node:url";
import { openJobQueue } from "@rust-migration/jobs";
import type { DiscoveryDocument } from "../src/contract.ts";
import { runOnce } from "../src/worker.ts";

const repoUrl = "https://github.com/example/project";

const document = {
  schemaVersion: "0.1",
  summary: { routes: 0, utils: 0 },
} as unknown as DiscoveryDocument;

const discoverOk = async () => ({
  document,
  documentPath: "/tmp/discovery.json",
  detailsPath: "/tmp/discovery.details.json",
  outDir: "/tmp",
});

const plan = { planId: "plan-1", tasks: [{ id: "step-1" }], board: { taskIds: { "step-1": "2" } } };
const sendOk = async () => ({ sent: true as const, status: 200, plan });

async function tempQueue(t: TestContext) {
  const dir = await mkdtemp(join(tmpdir(), "discovery-jobs-"));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const queue = await openJobQueue({
    url: pathToFileURL(join(dir, "jobs.sqlite")).href,
  });
  t.after(() => queue.close());
  return queue;
}

test("a claimed job runs discovery, sends the document and completes", async (t) => {
  const queue = await tempQueue(t);
  const key = "run-1";
  const job = await queue.enqueue(repoUrl, key);
  assert.ok(job);

  let seenOptions: unknown;
  const result = await runOnce({
    queue,
    discover: async (_repoUrl: string, options?: unknown) => {
      seenOptions = options;
      return discoverOk();
    },
    send: sendOk,
  });
  assert.ok(result);
  assert.equal(result.jobId, job.jobId);
  assert.deepEqual(seenOptions, { jobId: job.jobId });
  assert.equal(result.repoUrl, repoUrl);
  assert.equal(result.status, "completed");
  assert.equal(result.documentPath, "/tmp/discovery.json");

  const again = await queue.enqueue(repoUrl, key);
  assert.equal(again?.status, "completed");
  assert.deepEqual((await queue.get(job.jobId))?.plan, plan);
});

test("a failed publication leaves a failed job with no result", async (t) => {
  const queue = await tempQueue(t);
  const job = await queue.enqueue(repoUrl);
  assert.ok(job);
  const result = await runOnce({
    queue,
    discover: discoverOk,
    send: async () => {
      throw new Error("Planning responded with HTTP 502");
    },
  });
  assert.equal(result?.status, "failed");
  assert.deepEqual(await queue.get(job.jobId), { ...job, status: "failed", plan: null });
});

test("a worker that lost its lease during analysis cannot post to Planning", async (t) => {
  const queue = await tempQueue(t);
  await queue.enqueue(repoUrl);
  t.mock.method(queue, "renew", async () => false);
  const send = t.mock.fn(sendOk);
  const result = await runOnce({ queue, discover: discoverOk, send });
  assert.equal(send.mock.callCount(), 0);
  assert.equal(result?.status, "failed");
});

test("a failing discovery marks the job failed with a bounded error", async (t) => {
  const queue = await tempQueue(t);
  const key = "run-2";
  const long = "x".repeat(500);
  await queue.enqueue(repoUrl, key);

  const result = await runOnce({
    queue,
    discover: async () => {
      throw new Error(long);
    },
    send: sendOk,
  });
  assert.ok(result);
  assert.equal(result.status, "failed");
  assert.equal(result.error?.length, 200);

  const again = await queue.enqueue(repoUrl, key);
  assert.equal(again?.status, "failed");
});

test("an empty queue returns null", async (t) => {
  const queue = await tempQueue(t);
  const result = await runOnce({
    queue,
    discover: discoverOk,
    send: sendOk,
  });
  assert.equal(result, null);
});
