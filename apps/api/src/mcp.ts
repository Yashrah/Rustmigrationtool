import {
  type CallToolResult,
  createMcpHandler,
  localhostAllowedHostnames,
  McpServer,
  validateHostHeader,
} from "@modelcontextprotocol/server";
import type { Job } from "@rust-migration/jobs";
import * as z from "zod/v4";
import type { migrations } from "./migrations.ts";

type Migrations = ReturnType<typeof migrations>;

function result(job: Job | { error: string }): CallToolResult {
  if ("error" in job) {
    return { isError: true, content: [{ type: "text", text: job.error }] };
  }
  return {
    structuredContent: job,
    content: [{ type: "text", text: JSON.stringify(job) }],
  };
}

export function handleMcp(request: Request, body: object, actions: Migrations, localOnly: boolean) {
  if (localOnly) {
    const host = request.headers.get("host") ?? new URL(request.url).host;
    if (!validateHostHeader(host, localhostAllowedHostnames()).ok) {
      return Response.json({ error: "Invalid host" }, { status: 403 });
    }
  }

  const handler = createMcpHandler(() => {
    const server = new McpServer({ name: "rust-migration", version: "1.0.0" });
    server.registerTool(
      "migrate",
      {
        description:
          "Queue a Python repository for Discovery. Planning publishes Rust migration tasks to Vercel Board. Use the returned jobId to check progress.",
        inputSchema: z.strictObject({
          repoUrl: z
            .string()
            .describe("HTTPS repository URL without credentials, query or fragment"),
          idempotencyKey: z
            .string()
            .optional()
            .describe("Reuse the same key when retrying a submission"),
        }),
        annotations: { readOnlyHint: false, destructiveHint: false, openWorldHint: true },
      },
      async ({ repoUrl, idempotencyKey }) => {
        const header = request.headers.get("Idempotency-Key");
        if (header !== null && idempotencyKey !== undefined && header !== idempotencyKey) {
          return result({ error: "Conflicting idempotency keys" });
        }
        return result(await actions.enqueue({ repoUrl }, header ?? idempotencyKey));
      },
    );
    server.registerTool(
      "get_migration_status",
      {
        description: "Read a migration job and its saved plan, if available.",
        inputSchema: z.strictObject({ jobId: z.string().min(1).max(128) }),
        annotations: { readOnlyHint: true, openWorldHint: false },
      },
      async ({ jobId }) => result(await actions.get(jobId)),
    );
    return server;
  });

  return handler.fetch(request, { parsedBody: body });
}
