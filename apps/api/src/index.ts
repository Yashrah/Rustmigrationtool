import { serve } from "@hono/node-server";
import app, { jobs, localBoard, localOnly } from "./app.ts";

const port = Number(process.env.PORT ?? 3000);
if (!Number.isInteger(port) || port < 1 || port > 65535) {
  throw new Error("PORT must be an integer between 1 and 65535");
}

const hostname = localOnly ? "127.0.0.1" : "0.0.0.0";
const server = serve({ fetch: app.fetch, port, hostname }, () => {
  console.log(`Migration API listening on http://${hostname}:${port}`);
});

function shutdown() {
  server.close(async () => {
    jobs?.close();
    await localBoard?.close();
  });
}

process.once("SIGINT", shutdown);
process.once("SIGTERM", shutdown);
