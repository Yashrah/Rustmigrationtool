import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { type TestContext, test } from "node:test";
import { pathToFileURL } from "node:url";
import { type JobQueue, openJobQueue } from "../src/index.ts";

const repoUrl = "https://github.com/example/project";

function database(t: TestContext) {
  const dir = mkdtempSync(join(tmpdir(), "migration-jobs-"));
  const file = join(dir, "jobs.sqlite");
  const connections = new Set<JobQueue | DatabaseSync>();
  t.after(() => {
    for (const db of connections) db.close();
    rmSync(dir, { recursive: true, force: true });
  });
  return {
    async connect() {
      const queue = await openJobQueue({ url: pathToFileURL(file).href });
      connections.add(queue);
      return queue;
    },
    inspect() {
      const db = new DatabaseSync(file);
      connections.add(db);
      return db;
    },
  };
}

test("jobs survive a restart and Discovery takes one per slot in submission order", async (t) => {
  const db = database(t);
  const producer = await db.connect();
  const first = await producer.enqueue(repoUrl);
  const second = await producer.enqueue(repoUrl);
  assert.ok(first && second);
  assert.notEqual(first.jobId, second.jobId);
  producer.close();

  const worker = await db.connect();
  const a = await worker.claim("discovery-a");
  const b = await worker.claim("discovery-b");
  assert.ok(a && b);
  assert.equal(a.jobId, first.jobId);
  assert.equal(b.jobId, second.jobId);
  assert.equal(await worker.claim("discovery-c"), null);
  assert.equal(await worker.complete(a), true);
  assert.equal(await worker.fail(b, "Build failed"), true);
  assert.equal(await worker.complete(b), false);
  assert.equal(await worker.claim("discovery-c"), null);

  const rows = db.inspect().prepare("SELECT * FROM jobs ORDER BY rowid").all();
  assert.equal(rows.length, 2);
  assert.equal(rows[0]?.status, "completed");
  assert.equal(rows[1]?.status, "failed");
  assert.equal(rows[1]?.error, "Build failed");
  for (const row of rows) {
    assert.equal(row.repo_url, repoUrl);
    assert.equal(row.attempts, 1);
    assert.equal(row.lease_expires_at, null);
    assert.ok(row.finished_at);
  }
});

test("independent clients can neither duplicate a keyed job nor claim it twice", async (t) => {
  const db = database(t);
  const [one, two] = await Promise.all([db.connect(), db.connect()]);
  const [job, retry] = await Promise.all([
    one.enqueue(repoUrl, "key"),
    two.enqueue(repoUrl, "key"),
  ]);
  assert.ok(job);
  assert.deepEqual(job, retry);
  const [a, b] = await Promise.all([one.claim("a"), two.claim("b")]);
  const claim = a ?? b;
  assert.ok(claim);
  assert.equal(claim.jobId, job.jobId);
  assert.equal([a, b].filter(Boolean).length, 1);
  assert.equal(await one.enqueue(`${repoUrl}-other`, "key"), null);
  assert.deepEqual(await two.enqueue(repoUrl, "key"), { ...job, status: "running" });
  assert.equal(await two.complete(claim), true);
  assert.deepEqual(await one.enqueue(repoUrl, "key"), { ...job, status: "completed" });
  assert.equal(await one.claim("a"), null);
});

test("expired leases are reclaimable and an old attempt cannot finish or renew", async (t) => {
  const db = database(t);
  const queue = await db.connect();
  await queue.enqueue(repoUrl);
  const first = await queue.claim("discovery", 60);
  assert.ok(first);
  assert.equal(first.attempt, 1);
  assert.equal(await queue.renew({ ...first, workerId: "other" }), false);
  assert.equal(await queue.renew(first), true);
  const sqlite = db.inspect();
  const row = sqlite.prepare("SELECT lease_expires_at FROM jobs").get();
  assert.ok(Number(row?.lease_expires_at) > first.leaseExpiresAt);
  sqlite.prepare("UPDATE jobs SET lease_expires_at = unixepoch() - 1").run();
  assert.equal(await queue.complete(first), false);
  assert.equal(await queue.renew(first), false);

  const second = await queue.claim("discovery");
  assert.ok(second);
  assert.equal(second.jobId, first.jobId);
  assert.equal(second.attempt, 2);
  assert.equal(await queue.fail(first, "Old attempt"), false);
  assert.equal(await queue.renew(first), false);
  assert.equal(await queue.complete(first, { planId: "stale" }), false);
  assert.equal((await queue.get(first.jobId))?.plan, null);
  assert.equal(await queue.complete(second, { planId: "current" }), true);
  assert.equal(await queue.complete(first, { planId: "stale" }), false);
  const reader = await db.connect();
  assert.deepEqual((await reader.get(second.jobId))?.plan, { planId: "current" });
  assert.equal(await queue.complete(second), false);
});

test("an empty worker ID or an invalid lease cannot take a job", async (t) => {
  const queue = await database(t).connect();
  await queue.enqueue(repoUrl);
  await assert.rejects(queue.claim(" "), /worker ID/);
  for (const seconds of [0, -1, 0.5, Number.NaN]) {
    await assert.rejects(queue.claim("discovery", seconds), RangeError);
  }
  assert.equal((await queue.claim("discovery"))?.attempt, 1);
});
