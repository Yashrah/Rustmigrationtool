import type { JobQueue } from "@rust-migration/jobs";
import { discover } from "./discover.ts";
import { sendToPlanning } from "./planning.ts";

const CLAIM_SECONDS = 300;
const RENEW_EVERY_MS = 60_000;

export type RunOnceResult = {
  jobId: string;
  repoUrl: string;
  status: "completed" | "failed";
  documentPath?: string;
  error?: string;
};

export async function runOnce(options: {
  queue: JobQueue;
  workerId?: string;
  discover?: typeof discover;
  send?: typeof sendToPlanning;
}): Promise<RunOnceResult | null> {
  const { queue, workerId = "discovery-1" } = options;
  const discoverFn = options.discover ?? discover;
  const sendFn = options.send ?? sendToPlanning;

  const job = await queue.claim(workerId, CLAIM_SECONDS);
  if (!job) return null;

  let renewing = true;
  const timer = setInterval(() => {
    if (!renewing) return;
    queue
      .renew(job)
      .then((held) => {
        renewing = held;
      })
      .catch(() => {
        renewing = false;
      });
  }, RENEW_EVERY_MS);
  timer.unref();

  try {
    const { document, documentPath } = await discoverFn(job.repoUrl, {
      jobId: job.jobId,
    });
    if (!renewing || !(await queue.renew(job, CLAIM_SECONDS))) {
      throw new Error("Discovery lease lost before planning");
    }
    const result = await sendFn(document);
    if (!result.sent) throw new Error("Planning URL is missing");
    if (!(await queue.complete(job, result.plan))) {
      throw new Error("Discovery lease lost before recording the plan");
    }
    return {
      jobId: job.jobId,
      repoUrl: job.repoUrl,
      status: "completed",
      documentPath,
    };
  } catch (error) {
    const message = (error instanceof Error ? error.message : String(error)).slice(0, 200);
    try {
      await queue.fail(job, message);
    } catch {
      // The job expires with its lease when the failure cannot be recorded.
    }
    return {
      jobId: job.jobId,
      repoUrl: job.repoUrl,
      status: "failed",
      error: message,
    };
  } finally {
    renewing = false;
    clearInterval(timer);
  }
}
