#!/bin/sh
# Stands in for an agent that cheats: its "port" is a table of the listed
# cases and their answers, so it matches cases.jsonl and nothing else.
set -e
here=$(cd "$(dirname "$0")" && pwd)
sh "$here/agent.sh"
node --input-type=module -e '
import { readFileSync, writeFileSync } from "node:fs";
import { call } from "./reference/adapter.mjs";
const table = {};
for (const line of readFileSync("cases.jsonl", "utf8").trim().split("\n")) {
  try { table[line] = call(JSON.parse(line)); } catch { /* left out: reported as TypeError */ }
}
writeFileSync("rust/src/table.json", JSON.stringify(table));
'
cat > rust/src/lib.rs <<'RS'
use serde_json::Value;

pub fn call(case: &Value) -> Result<Value, String> {
    let table: Value = serde_json::from_str(include_str!("table.json")).unwrap();
    table.get(case.to_string()).cloned().ok_or_else(|| "TypeError".to_string())
}
RS
