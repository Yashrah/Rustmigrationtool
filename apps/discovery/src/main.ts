import { isAbsolute, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { openJobQueue } from "@rust-migration/jobs";
import { createDiscoveryServer } from "./server.ts";
import { resolveOutDir } from "./store.ts";
import { runOnce } from "./worker.ts";

const env = process.env;
const apiDir = fileURLToPath(new URL("../../api", import.meta.url));
const workerId = env.DISCOVERY_WORKER_ID ?? "discovery-1";
const host = env.DISCOVERY_HOST ?? "127.0.0.1";
const portSpec = env.DISCOVERY_PORT ?? "4200";
const serverEnabled = portSpec !== "0" && portSpec !== "off";
const port = Number(portSpec);
if (serverEnabled && (!Number.isInteger(port) || port < 1 || port > 65535)) {
  throw new Error("DISCOVERY_PORT must be an integer between 1 and 65535, or 0/off to disable");
}

if (env.TURSO_DATABASE_URL && !env.PLANNING_URL?.trim()) {
  throw new Error("Set PLANNING_URL before polling the hosted queue");
}
env.PLANNING_URL ||= `http://127.0.0.1:${env.PORT ?? 3000}/planning`;

function queueConfig(): { url: string; authToken?: string } {
  const url = env.TURSO_DATABASE_URL?.trim();
  if (url) {
    return { url, authToken: env.TURSO_AUTH_TOKEN?.trim() };
  }
  const sqlitePath = env.SQLITE_PATH ?? "migration-jobs.sqlite";
  const file = isAbsolute(sqlitePath) ? sqlitePath : resolve(apiDir, sqlitePath);
  return { url: pathToFileURL(file).href };
}

const queue = await openJobQueue(queueConfig());
const sleep = (ms: number) => new Promise((wake) => setTimeout(wake, ms));

let stopping = false;
let server: ReturnType<typeof createDiscoveryServer> | undefined;
async function shutdown() {
  if (stopping) return;
  stopping = true;
  server?.close();
  await queue.close();
  process.exit(0);
}
process.once("SIGINT", shutdown);
process.once("SIGTERM", shutdown);

if (env.DISCOVERY_ONCE === "1") {
  const result = await runOnce({ queue, workerId });
  if (result) console.log(JSON.stringify(result));
  await queue.close();
} else {
  if (serverEnabled) {
    const listener = createDiscoveryServer(resolveOutDir());
    server = listener;
    await new Promise<void>((ready) => listener.listen(port, host, ready));
    console.log(JSON.stringify({ discoveryEndpoint: `http://${host}:${port}` }));
  }
  while (!stopping) {
    const result = await runOnce({ queue, workerId });
    if (result === null) {
      await sleep(2000);
    } else {
      console.log(JSON.stringify(result));
    }
  }
  server?.close();
  await queue.close();
}
