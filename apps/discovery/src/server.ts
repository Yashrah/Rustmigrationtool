import { readFile } from "node:fs/promises";
import { createServer, type Server } from "node:http";
import { findJob, type JobRecord, listJobs } from "./store.ts";

export function createDiscoveryServer(outDir: string): Server {
  return createServer(async (req, res) => {
    res.setHeader("Access-Control-Allow-Origin", "*");
    const json = (status: number, body: unknown) => {
      res.writeHead(status, { "Content-Type": "application/json" });
      res.end(JSON.stringify(body));
    };
    const serveDocument = async (job: JobRecord) => {
      try {
        const data = await readFile(job.documentPath);
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end(data);
      } catch {
        json(404, { error: "Unknown job" });
      }
    };

    try {
      if (req.method !== "GET") {
        json(405, { error: "Method not allowed" });
        return;
      }
      const path = new URL(req.url ?? "/", "http://localhost").pathname;
      if (path === "/health") {
        json(200, { status: "ok" });
        return;
      }
      if (path === "/jobs") {
        const jobs = await listJobs(outDir);
        json(200, {
          jobs: jobs.map((job) => ({
            jobId: job.jobId,
            repoUrl: job.repoUrl,
            commit: job.commit,
            generatedAt: job.generatedAt,
            url: `/jobs/${job.jobId}/discovery`,
          })),
        });
        return;
      }
      if (path === "/latest/discovery") {
        const [latest] = await listJobs(outDir);
        if (!latest) {
          json(404, { error: "No discovery output yet" });
          return;
        }
        await serveDocument(latest);
        return;
      }
      const match = path.match(/^\/jobs\/([^/]+)\/discovery$/);
      if (match) {
        const job = await findJob(outDir, match[1] ?? "");
        if (!job) {
          json(404, { error: "Unknown job" });
          return;
        }
        await serveDocument(job);
        return;
      }
      json(404, { error: "Route not found" });
    } catch {
      json(500, { error: "Internal server error" });
    }
  });
}
