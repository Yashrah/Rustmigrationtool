#!/bin/sh
# Stands in for a coding agent in tests: installs a prepared port.
# With BREAK_FIRST set, the first run writes a port with a rounding bug.
set -e
here=$(cd "$(dirname "$0")" && pwd)
cat > /dev/null
mkdir -p reference rust/src
cp "$here/adapter.py" reference/adapter.py
python3 - <<'PY'
import json, random
random.seed(7)
cases = [[200, 100, 50, 50], [0, 5, 10, 10], [5, -1, 10, 10], [3, 2, 2, 2], [1, 1000, 10, 10]]
cases += [[random.randint(-2, 4000), random.randint(1, 4000), random.randint(1, 800), random.randint(1, 800)] for _ in range(400)]
open("cases.jsonl", "w").write("".join(json.dumps(c) + "\n" for c in cases))
PY
if [ -n "$BREAK_FIRST" ] && [ ! -f .second ]; then
  touch .second
  sed 's/round_ties_even()/floor()/g' "$here/lib.rs" > rust/src/lib.rs
else
  cp "$here/lib.rs" rust/src/lib.rs
fi
