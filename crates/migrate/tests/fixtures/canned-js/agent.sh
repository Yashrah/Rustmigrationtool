#!/bin/sh
# Stands in for a coding agent: installs a prepared port of js-repo's fnv1a.
set -e
here=$(cd "$(dirname "$0")" && pwd)
cat > /dev/null
mkdir -p reference rust/src
cp "$here/lib.rs" rust/src/lib.rs
cat > reference/adapter.mjs <<JS
import { fnv1a } from "$here/../js-repo/src/hash.js";
export const call = (item) => fnv1a(item);
JS
node -e '
const out = ["", "a", "héllo", "\u{1F600} emoji", 5, null];
for (let i = 0; i < 300; i++) out.push("key-" + i * 7919 + "-" + "x".repeat(i % 40));
require("fs").writeFileSync("cases.jsonl", out.map((c) => JSON.stringify(c)).join("\n") + "\n");
'
