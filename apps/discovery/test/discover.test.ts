import assert from "node:assert/strict";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { type TestContext, test } from "node:test";
import { fileURLToPath } from "node:url";
import type { DiscoveryDocument } from "../src/contract.ts";
import { discover } from "../src/discover.ts";
import { sendToPlanning } from "../src/planning.ts";

const repoUrl = "https://github.com/example/project";
const sampleDir = fileURLToPath(new URL("../engine/sample_app", import.meta.url));

const clone = async () => ({
  dir: sampleDir,
  commit: "0000000",
  cleanup: async () => {},
});

async function tempOut(t: TestContext) {
  const outDir = await mkdtemp(join(tmpdir(), "discovery-out-"));
  t.after(() => rm(outDir, { recursive: true, force: true }));
  return outDir;
}

test("discover writes both documents under the run directory", async (t) => {
  const outDir = await tempOut(t);
  const { document, documentPath, detailsPath } = await discover(repoUrl, {
    outDir,
    clone,
  });
  assert.equal(document.summary.routes, 4);
  assert.equal(document.summary.utils, 3);
  assert.equal(document.source.repoUrl, repoUrl);
  assert.equal(document.source.commit, "0000000");
  assert.ok(documentPath.startsWith(outDir));
  assert.ok(detailsPath.startsWith(outDir));
  assert.ok(documentPath.endsWith("example-project-0000000/discovery.json"));
  assert.ok(detailsPath.endsWith("discovery.details.json"));
  const written = JSON.parse(await readFile(documentPath, "utf8"));
  assert.deepEqual(written, document);
  const details = JSON.parse(await readFile(detailsPath, "utf8"));
  assert.equal(details.schemaVersion, "0.1");
  assert.equal(details.units.length, 13);
});

test("a jobId records the job under the out directory", async (t) => {
  const outDir = await tempOut(t);
  const { documentPath } = await discover(repoUrl, {
    outDir,
    clone,
    jobId: "job-123",
  });
  const record = JSON.parse(await readFile(join(outDir, "jobs", "job-123.json"), "utf8"));
  assert.equal(record.jobId, "job-123");
  assert.equal(record.repoUrl, repoUrl);
  assert.equal(record.commit, "0000000");
  assert.equal(record.documentPath, documentPath);
});

test("the profile hook merges into document.profile", async (t) => {
  const outDir = await tempOut(t);
  const ok = await discover(repoUrl, {
    outDir,
    clone,
    profile: async () => ({ profile: { ok: true } }),
  });
  assert.deepEqual(ok.document.profile, { ok: true });
  assert.equal(ok.document.profileError, undefined);
  const written = JSON.parse(await readFile(ok.documentPath, "utf8"));
  assert.deepEqual(written, ok.document);

  const failed = await discover(repoUrl, {
    outDir,
    clone,
    profile: async () => ({ profileError: "boom" }),
  });
  assert.equal(failed.document.profile, null);
  assert.equal(failed.document.profileError, "boom");
});

test("a failing clone rejects and leaves no output behind", async (t) => {
  const outDir = await tempOut(t);
  await assert.rejects(
    discover(repoUrl, {
      outDir,
      clone: async () => {
        throw new Error("clone failed");
      },
    }),
    /clone failed/,
  );
  const { readdir } = await import("node:fs/promises");
  assert.deepEqual(await readdir(outDir), []);
});

test("sendToPlanning posts the document or does nothing", async (t) => {
  const document = { schemaVersion: "0.1" } as unknown as DiscoveryDocument;
  assert.deepEqual(await sendToPlanning(document, undefined), { sent: false });

  const bodies: unknown[] = [];
  const plan = {
    planId: "plan-1",
    tasks: [{ id: "step-1" }],
    board: { taskIds: { "step-1": "2" } },
  };
  const server = createServer((req, res) => {
    if (req.url === "/fail") {
      res.writeHead(500).end("nope");
      return;
    }
    if (req.url === "/unpublished") {
      res.writeHead(200).end('{"board":null}');
      return;
    }
    assert.equal(req.headers.authorization, undefined);
    let body = "";
    req.on("data", (chunk) => (body += chunk));
    req.on("end", () => {
      bodies.push(JSON.parse(body));
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify(plan));
    });
  });
  await new Promise<void>((resolve) => server.listen(0, "127.0.0.1", resolve));
  t.after(() => server.close());
  const address = server.address();
  assert.ok(address && typeof address === "object");
  const base = `http://127.0.0.1:${address.port}`;

  assert.deepEqual(await sendToPlanning(document, base), {
    sent: true,
    status: 200,
    plan,
  });
  assert.deepEqual(bodies, [document]);
  await assert.rejects(sendToPlanning(document, `${base}/fail`), /HTTP 500/);
  await assert.rejects(sendToPlanning(document, `${base}/unpublished`), /confirm Board/);
});

test("the route profile hook gets the clone and details paths", async (t) => {
  const outDir = await tempOut(t);
  let seen: { repoDir: string; detailsPath: string } | undefined;
  const ok = await discover(repoUrl, {
    outDir,
    clone,
    routeProfile: async (paths) => {
      seen = paths;
      return { routeProfile: { routes: [] } };
    },
  });
  assert.equal(seen?.detailsPath, ok.detailsPath);
  assert.ok(seen?.repoDir);
  assert.deepEqual(ok.document.routeProfile, { routes: [] });
  const written = JSON.parse(await readFile(ok.documentPath, "utf8"));
  assert.deepEqual(written, ok.document);

  const failed = await discover(repoUrl, {
    outDir,
    clone,
    routeProfile: async () => ({ routeProfileError: "boom" }),
  });
  assert.equal(failed.document.routeProfile, undefined);
  assert.equal(failed.document.routeProfileError, "boom");
});
