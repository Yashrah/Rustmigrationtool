import { randomUUID } from "node:crypto";
import type { InValue } from "@libsql/client";

export type Job = {
  jobId: string;
  repoUrl: string;
  status: "queued" | "running" | "completed" | "failed";
};

export type Claim = Job & {
  status: "running";
  workerId: string;
  attempt: number;
  leaseExpiresAt: number;
};

const schema = [
  `CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY NOT NULL,
    repo_url TEXT NOT NULL,
    idempotency_key TEXT UNIQUE,
    status TEXT NOT NULL DEFAULT 'queued'
      CHECK (status IN ('queued', 'running', 'completed', 'failed')),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    worker_id TEXT,
    attempts INTEGER NOT NULL DEFAULT 0,
    lease_expires_at INTEGER,
    finished_at INTEGER,
    error TEXT,
    CHECK (status != 'running' OR (worker_id IS NOT NULL AND lease_expires_at IS NOT NULL))
  )`,
  `CREATE INDEX IF NOT EXISTS jobs_active ON jobs(created_at)
    WHERE status IN ('queued', 'running')`,
  `CREATE TABLE IF NOT EXISTS job_plans (
    job_id TEXT PRIMARY KEY NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    plan TEXT NOT NULL
  )`,
];

// The attempt changes on every claim, including when the same worker restarts.
const ownsClaim = `id = ? AND worker_id = ? AND attempts = ?
  AND status = 'running' AND lease_expires_at > unixepoch()`;

function leaseDuration(seconds: number) {
  if (!Number.isSafeInteger(seconds) || seconds <= 0) {
    throw new RangeError("A lease must last a positive whole number of seconds");
  }
  return seconds;
}

export async function openJobQueue(config: { url: string; authToken?: string }) {
  const local = config.url.startsWith("file:");
  const { createClient } = local
    ? await import("@libsql/client/sqlite3")
    : await import("@libsql/client/http");
  const db = createClient(local ? { ...config, timeout: 5000 } : config);

  let ready: Promise<unknown> | undefined;
  function initialize() {
    // Share initialization across concurrent requests and retry after connection errors.
    ready ??= db.batch(schema, "write").catch((error) => {
      ready = undefined;
      throw error;
    });
    return ready;
  }

  async function execute(sql: string, args: InValue[]) {
    await initialize();
    return db.execute({ sql, args });
  }

  async function finish(job: Claim, status: "completed" | "failed", error: string | null) {
    const result = await execute(
      `UPDATE jobs SET status = ?, error = ?, finished_at = unixepoch(), lease_expires_at = NULL
       WHERE ${ownsClaim}`,
      [status, error, job.jobId, job.workerId, job.attempt],
    );
    return result.rowsAffected === 1;
  }

  return {
    async get(jobId: string) {
      const { rows } = await execute(
        `SELECT repo_url, status, plan FROM jobs
         LEFT JOIN job_plans ON job_plans.job_id = jobs.id WHERE jobs.id = ?`,
        [jobId],
      );
      const row = rows[0];
      if (!row) return null;
      return {
        jobId,
        repoUrl: String(row.repo_url),
        status: row.status as Job["status"],
        plan: row.plan === null ? null : (JSON.parse(String(row.plan)) as unknown),
      };
    },

    async enqueue(repoUrl: string, key?: string): Promise<Job | null> {
      // A matching retry returns the original job without resetting its state.
      // A conflicting URL skips the update, so RETURNING yields no row.
      const { rows } = await execute(
        `INSERT INTO jobs (id, repo_url, idempotency_key) VALUES (?, ?, ?)
         ON CONFLICT(idempotency_key) DO UPDATE SET repo_url = excluded.repo_url
         WHERE jobs.repo_url = excluded.repo_url
         RETURNING id, repo_url, status`,
        [randomUUID(), repoUrl, key ?? null],
      );
      const row = rows[0];
      if (!row) return null;
      return {
        jobId: String(row.id),
        repoUrl: String(row.repo_url),
        status: row.status as Job["status"],
      };
    },

    async claim(workerId: string, seconds = 300): Promise<Claim | null> {
      if (!workerId.trim()) throw new Error("A worker ID is required");
      // Selection and ownership change are one SQLite write, even across processes.
      const { rows } = await execute(
        `UPDATE jobs
         SET status = 'running', worker_id = ?, attempts = attempts + 1,
             lease_expires_at = unixepoch() + ?
         WHERE id = (
           SELECT id FROM jobs
           WHERE status IN ('queued', 'running')
             AND (status = 'queued' OR lease_expires_at <= unixepoch())
           ORDER BY created_at, rowid LIMIT 1
         )
         RETURNING id, repo_url, attempts, lease_expires_at`,
        [workerId, leaseDuration(seconds)],
      );
      const row = rows[0];
      if (!row) return null;
      return {
        jobId: String(row.id),
        repoUrl: String(row.repo_url),
        status: "running",
        workerId,
        attempt: Number(row.attempts),
        leaseExpiresAt: Number(row.lease_expires_at),
      };
    },

    async renew(job: Claim, seconds = 300) {
      const result = await execute(
        `UPDATE jobs SET lease_expires_at = unixepoch() + ? WHERE ${ownsClaim}`,
        [leaseDuration(seconds), job.jobId, job.workerId, job.attempt],
      );
      return result.rowsAffected === 1;
    },

    async complete(job: Claim, plan?: unknown) {
      if (plan === undefined) return finish(job, "completed", null);
      await initialize();
      // changes() refers to the guarded update on this same SQLite transaction.
      // A stale worker can neither publish a result here nor replace a newer one.
      const [update] = await db.batch(
        [
          {
            sql: `UPDATE jobs SET status = 'completed', finished_at = unixepoch(), lease_expires_at = NULL
                WHERE ${ownsClaim}`,
            args: [job.jobId, job.workerId, job.attempt],
          },
          {
            sql: "INSERT INTO job_plans (job_id, plan) SELECT ?, ? WHERE changes() = 1",
            args: [job.jobId, JSON.stringify(plan)],
          },
        ],
        "write",
      );
      return update?.rowsAffected === 1;
    },
    fail: (job: Claim, error: string) => finish(job, "failed", error),
    close: () => db.close(),
  };
}

export type JobQueue = Awaited<ReturnType<typeof openJobQueue>>;
