export function initializeMetrics(db) {
  db.exec(`CREATE TABLE IF NOT EXISTS demo_runs (
    id TEXT PRIMARY KEY, job_id TEXT, status TEXT NOT NULL, stage TEXT NOT NULL,
    failures INTEGER NOT NULL DEFAULT 0, board_task TEXT, started_at TEXT NOT NULL, finished_at TEXT, summary TEXT
  ); CREATE TABLE IF NOT EXISTS demo_agent_runs (
    id TEXT PRIMARY KEY, run_id TEXT NOT NULL, role TEXT NOT NULL, attempt INTEGER NOT NULL,
    started_at TEXT NOT NULL, duration_ms INTEGER, outcome TEXT NOT NULL, session_id TEXT,
    input_tokens INTEGER, output_tokens INTEGER, cache_read_tokens INTEGER, cache_creation_tokens INTEGER,
    factory_credits REAL, error TEXT, FOREIGN KEY(run_id) REFERENCES demo_runs(id)
  ); CREATE TABLE IF NOT EXISTS demo_events (
    id INTEGER PRIMARY KEY, run_id TEXT NOT NULL, stage TEXT NOT NULL, attempt INTEGER NOT NULL,
    kind TEXT NOT NULL, details TEXT NOT NULL, created_at TEXT NOT NULL,
    FOREIGN KEY(run_id) REFERENCES demo_runs(id)
  );`);
}

export function recordAgentRun(db, { id, runId, role, attempt, startedAt, durationMs, outcome, sessionId, usage, error }) {
  db.prepare(`INSERT INTO demo_agent_runs (id,run_id,role,attempt,started_at,duration_ms,outcome,session_id,input_tokens,output_tokens,cache_read_tokens,cache_creation_tokens,factory_credits,error) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?)`).run(
    id, runId, role, attempt, startedAt, durationMs ?? null, outcome, sessionId ?? null,
    usage?.inputTokens ?? null, usage?.outputTokens ?? null, usage?.cacheReadTokens ?? null,
    usage?.cacheCreationTokens ?? null, usage?.factoryCredits ?? null, error ?? null,
  );
}
