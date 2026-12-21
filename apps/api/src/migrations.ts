import type { JobQueue } from "@rust-migration/jobs";
import { parseRepository } from "./repository.ts";

export type MigrationQueue = Pick<JobQueue, "enqueue" | "get">;

function failure(status: 400 | 404 | 409 | 503, error: string) {
  return { status, error };
}

export function migrations(jobs: MigrationQueue | undefined, onError: (error: unknown) => void) {
  async function withQueue<T>(run: (queue: MigrationQueue) => Promise<T>) {
    if (jobs) {
      try {
        return await run(jobs);
      } catch (error) {
        onError(error);
      }
    }
    return failure(503, "Migration queue unavailable");
  }

  return {
    async enqueue(body: unknown, key?: string) {
      const repoUrl = parseRepository(body);
      if (!repoUrl) return failure(400, "Provide a valid HTTPS repository URL in repoUrl");
      if (key !== undefined && !/^[\w.:-]{1,128}$/.test(key)) {
        return failure(400, "Invalid Idempotency-Key");
      }
      return withQueue(async (queue) => {
        const job = await queue.enqueue(repoUrl, key);
        return job ?? failure(409, "Idempotency-Key already used for another migration");
      });
    },
    get(jobId: string) {
      return withQueue(async (queue) => (await queue.get(jobId)) ?? failure(404, "Job not found"));
    },
  };
}
