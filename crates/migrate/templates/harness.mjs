// Written by `migrate`; do not edit. Times adapter.call over the cases.
import { readFileSync, writeFileSync } from "node:fs";
import { call } from "./adapter.mjs";

const cases = readFileSync(process.argv[2], "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line));
const times = [];
let out = [];
for (let round = 0; round < Number(process.argv[4]); round++) {
  out = [];
  const start = process.hrtime.bigint();
  for (const item of cases) {
    try {
      out.push({ ok: call(item) });
    } catch (error) {
      out.push({ err: error?.constructor?.name ?? "Error" });
    }
  }
  times.push(Number(process.hrtime.bigint() - start));
}
writeFileSync(process.argv[3], out.map((o) => JSON.stringify("ok" in o ? { ok: o.ok ?? null } : o)).join("\n") + "\n");
console.log(JSON.stringify({ loop_ns: times }));
