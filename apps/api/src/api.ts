import type { Context, Hono } from "hono";
import { bodyLimit } from "hono/body-limit";
import { cors } from "hono/cors";
import { HTTPException } from "hono/http-exception";
import { requestId } from "hono/request-id";
import { secureHeaders } from "hono/secure-headers";
import type { PublishPlan } from "./board.ts";
import { landingPage } from "./landing.ts";
import { handleMcp } from "./mcp.ts";
import { type MigrationQueue, migrations } from "./migrations.ts";
import { InvalidReport, planMigration } from "./planner.ts";

export type AppOptions = {
  jobs: MigrationQueue | undefined;
  publish?: PublishPlan;
  origins?: string[];
  localOnly?: boolean;
  boardInspector?: (request: Request) => Promise<Response>;
};

function logError(c: Context, error: unknown) {
  console.error(
    JSON.stringify({
      requestId: c.var.requestId,
      error: error instanceof Error ? error.name : "Internal error",
    }),
  );
}

export function configureApi(
  app: Hono,
  {
    jobs,
    publish,
    origins = ["http://localhost:5173", "http://localhost:3000"],
    localOnly = true,
    boardInspector,
  }: AppOptions,
) {
  app.use(requestId());
  app.use(async (c, next) => {
    const start = performance.now();
    await next();
    console.log(
      JSON.stringify({
        requestId: c.var.requestId,
        method: c.req.method,
        path: c.req.path,
        status: c.res.status,
        durationMs: Math.round(performance.now() - start),
      }),
    );
  });
  app.use(secureHeaders());
  app.use("/migrate", async (c, next) => {
    const origin = c.req.header("Origin");
    if (origin !== undefined && !origins.includes(origin)) {
      return c.json({ error: "Origin not allowed" }, 403);
    }
    await next();
  });
  app.use(
    cors({
      origin: origins,
      allowMethods: ["GET", "POST", "OPTIONS"],
      allowHeaders: [
        "Content-Type",
        "Idempotency-Key",
        "X-Request-Id",
        "MCP-Protocol-Version",
        "Mcp-Method",
        "Mcp-Name",
        "Mcp-Session-Id",
        "Last-Event-ID",
      ],
      exposeHeaders: ["X-Request-Id", "Location"],
      maxAge: 600,
    }),
  );

  app.get("/", (c) => c.html(landingPage));
  app.get("/health", (c) => c.json({ status: "ok" }));

  if (boardInspector) {
    app.use("/board/*", async (c, next) => {
      c.header("Cache-Control", "no-store");
      if (!["GET", "HEAD", "OPTIONS"].includes(c.req.method)) {
        const origin = c.req.header("Origin");
        if (!origin || origin !== new URL(c.req.url).origin) return c.text("Forbidden", 403);
      }
      await next();
    });
    app.all("/board", (c) => boardInspector(c.req.raw));
    app.all("/board/*", (c) => boardInspector(c.req.raw));
  }

  function actions(c: Context) {
    return migrations(jobs, (error) => logError(c, error));
  }

  async function enqueue(c: Context, body: object) {
    const job = await actions(c).enqueue(body, c.req.header("Idempotency-Key"));
    if ("error" in job) return c.json({ error: job.error }, job.status);
    c.header("Location", `/planning/${job.jobId}`);
    return c.json(job, 202);
  }

  function postJson(
    path: string,
    maxSize: number,
    handler: (c: Context, body: object) => Promise<Response>,
  ) {
    app.post(
      path,
      bodyLimit({
        maxSize,
        onError: (c) => c.json({ error: `Request body exceeds ${maxSize / 1024} KiB` }, 413),
      }),
      async (c) => {
        if (!/^application\/json(?:\s*;|$)/i.test(c.req.header("Content-Type") ?? "")) {
          return c.json({ error: "Expected application/json" }, 415);
        }
        const body = await c.req.json<unknown>().catch(() => null);
        if (!body || typeof body !== "object" || Array.isArray(body)) {
          return c.json({ error: "Expected a JSON object" }, 400);
        }
        return handler(c, body);
      },
    );
  }

  postJson("/migrate", 4096, async (c, body) => {
    if ("jsonrpc" in body || "method" in body || c.req.header("Mcp-Method") !== undefined) {
      return handleMcp(c.req.raw, body, actions(c), localOnly);
    }
    return enqueue(c, body);
  });
  app.on(["GET", "DELETE"], "/migrate", (c) => {
    c.header("Allow", "POST");
    return c.json({ error: "Method not allowed" }, 405);
  });
  postJson("/planning", 4 * 1024 * 1024, async (c, body) => {
    const dryRun = c.req.query("dryRun");
    if (dryRun !== undefined && dryRun !== "true" && dryRun !== "false") {
      return c.json({ error: "dryRun must be true or false" }, 400);
    }
    if ("repoUrl" in body) {
      if (Object.keys(body).length !== 1 || dryRun === "true") {
        return c.json(
          {
            error: "Submit only repoUrl to queue inspection. Dry runs require a Discovery report.",
          },
          400,
        );
      }
      return enqueue(c, body);
    }

    const plan = planMigration(body);
    if (dryRun === "true") return c.json({ ...plan, board: null });
    if (!publish) return c.json({ error: "Board publishing is unavailable" }, 503);
    try {
      const board = await publish(plan);
      return c.json({ ...plan, board });
    } catch (error) {
      logError(c, error);
      return c.json(
        { error: "Board publication failed. Retry the same report.", planId: plan.planId },
        502,
      );
    }
  });

  app.get("/planning/:jobId", async (c) => {
    c.header("Cache-Control", "no-store");
    const job = await actions(c).get(c.req.param("jobId"));
    return "error" in job ? c.json({ error: job.error }, job.status) : c.json(job);
  });

  app.notFound((c) => c.json({ error: "Route not found" }, 404));
  app.onError((error, c) => {
    if (error instanceof HTTPException) return error.getResponse();
    if (error instanceof InvalidReport) return c.json({ error: error.message }, 422);
    logError(c, error);
    return c.json({ error: "Internal server error" }, 500);
  });

  return app;
}
