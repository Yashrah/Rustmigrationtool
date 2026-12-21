import { DatabaseSync } from "node:sqlite";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const path = resolve(process.env.DEMO_SQLITE_PATH || join(root, "apps", "api", "migration-jobs.sqlite"));
const db = new DatabaseSync(path, { readOnly: true });
try {
  const run = process.argv[2] ? db.prepare("SELECT * FROM demo_runs WHERE id = ?").get(process.argv[2]) : db.prepare("SELECT * FROM demo_runs ORDER BY started_at DESC LIMIT 1").get();
  if (!run) throw new Error("No demo run found");
  const agents = db.prepare(`SELECT role, COUNT(*) AS invocations, SUM(duration_ms) AS duration_ms,
    SUM(input_tokens) AS input_tokens, SUM(output_tokens) AS output_tokens,
    SUM(factory_credits) AS factory_credits,
    SUM(CASE WHEN input_tokens IS NULL OR output_tokens IS NULL THEN 1 ELSE 0 END) AS usage_missing
    FROM demo_agent_runs WHERE run_id=? GROUP BY role ORDER BY role`).all(run.id);
  console.log(JSON.stringify({ run, agents }, null, 2));
} finally {
  db.close();
}
