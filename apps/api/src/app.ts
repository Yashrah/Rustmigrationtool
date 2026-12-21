import { pathToFileURL } from "node:url";
import { openJobQueue } from "@rust-migration/jobs";
import { board } from "@vercel/board";
import { inspector } from "@vercel/board/inspect";
import { Hono } from "hono";
import { configureApi } from "./api.ts";
import { boardPublisher } from "./board.ts";
import { previewInspectorConfig } from "./inspector-config.ts";

const env = process.env;
export const localOnly = !env.VERCEL && env.NODE_ENV !== "production";
const url = env.TURSO_DATABASE_URL?.trim();
const authToken = env.TURSO_AUTH_TOKEN?.trim();
const remote = Boolean(env.VERCEL || url || authToken);
const mode = env.BOARD_MODE ?? (remote || env.NODE_ENV === "production" ? "vercel" : "local");
if ((mode !== "local" && mode !== "vercel") || (env.VERCEL && mode === "local")) {
  throw new Error("Use BOARD_MODE=vercel on Vercel or local for development");
}

async function connect() {
  if (!remote) {
    return openJobQueue({ url: pathToFileURL(env.SQLITE_PATH || "migration-jobs.sqlite").href });
  }
  // An unconfigured preview must never accept work into a temporary file.
  if (!url || !authToken || !/^(libsql|https):\/\//.test(url)) {
    console.error("Configure TURSO_DATABASE_URL and TURSO_AUTH_TOKEN to enable migrations");
    return;
  }
  return openJobQueue({ url, authToken });
}

export const jobs = await connect();
export const localBoard =
  mode === "local" ? (await import("@vercel/board/backend-local")).local() : undefined;
const previewInspector = previewInspectorConfig(env);
const inspect = previewInspector
  ? inspector({ board: board({ name: env.BOARD_NAME, ensure: false }), basePath: "/board" })
  : undefined;
// Preview deployments share the team's identity. Keep them off the live Board.
const publish =
  env.VERCEL && env.VERCEL_ENV !== "production"
    ? undefined
    : boardPublisher(
        board(localBoard ? { backend: localBoard } : { name: env.BOARD_NAME, ensure: false }).as(
          "migration-planner",
        ),
        env.BOARD_CHANNEL,
      );

export default configureApi(new Hono(), {
  jobs,
  publish,
  origins: env.CORS_ORIGINS?.split(",").map((origin) => origin.trim()),
  localOnly,
  boardInspector: inspect,
});
