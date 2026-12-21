#!/bin/sh
# Stands in for a coding agent: installs a prepared port of ts-repo's wrapAngle.
# Its cases are all numbers, so the string branch of the original never runs.
set -e
here=$(cd "$(dirname "$0")" && pwd)
cat > /dev/null
mkdir -p reference rust/src
cp "$here/lib.rs" rust/src/lib.rs
cat > reference/adapter.mjs <<JS
import { wrapAngle } from "$here/../ts-repo/src/angle.ts";
export const call = (item) => wrapAngle(item);
JS
node -e '
const out = [0, 360, -360, 719.5, -0.25, null];
for (let i = 0; i < 300; i++) out.push((i * 7919.37) % 5000 - 2500);
require("fs").writeFileSync("cases.jsonl", out.map((c) => JSON.stringify(c)).join("\n") + "\n");
'
