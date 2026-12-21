import assert from "node:assert/strict";
import { test } from "node:test";
import { board } from "@vercel/board";
import { local } from "@vercel/board/backend-local";
import { inspector } from "@vercel/board/inspect";
import { Hono } from "hono";
import { configureApi } from "../src/api.ts";
import { previewInspectorConfig } from "../src/inspector-config.ts";

test("inspector is opt-in for Vercel deployments", () => {
  const config = {
    VERCEL: "1",
    BOARD_INSPECTOR_ENABLED: "true",
  };
  assert.equal(previewInspectorConfig({ ...config, VERCEL_ENV: "preview" }), true);
  assert.equal(previewInspectorConfig({ ...config, VERCEL_ENV: "production" }), true);
  assert.equal(
    previewInspectorConfig({ ...config, VERCEL_ENV: "preview", BOARD_INSPECTOR_ENABLED: "false" }),
    undefined,
  );
  assert.equal(previewInspectorConfig({ ...config, VERCEL: "", VERCEL_ENV: "preview" }), undefined);
});

test("inspector is disabled unless explicitly configured", async () => {
  const app = configureApi(new Hono(), { jobs: undefined });
  assert.equal((await app.request("/board")).status, 404);
  assert.equal((await app.request("/board/board/tasks")).status, 404);
});

test("the public inspector page and nested routes require same-origin writes", async (t) => {
  const backend = local({ memory: true });
  t.after(() => backend.close());
  const inspect = inspector({ board: board({ backend }), basePath: "/board" });
  const app = configureApi(new Hono(), {
    jobs: undefined,
    boardInspector: inspect,
  });
  const response = await app.request("/board");
  assert.equal(response.status, 200);
  assert.match(response.headers.get("content-type") ?? "", /text\/html/);
  const bundle = await app.request("/board/app.js");
  assert.equal(bundle.status, 200);
  for (const path of ["/board", "/board/board/tasks"]) {
    const crossOrigin = await app.request(path, {
      method: "POST",
      headers: { Origin: "https://attacker.example" },
    });
    assert.equal(crossOrigin.status, 403);
    const noOrigin = await app.request(path, {
      method: "POST",
    });
    assert.equal(noOrigin.status, 403);
  }
});
