"""Check the Rust engine against the Python reference engine on a checkout.

    python3 parity/compare.py <repo_dir> [<repo_dir> ...]

Runs apps/discovery/engine/discover.py and the release build of
migrate-discovery on each directory and prints every value that differs in
the discovery and details documents. Exit 1 if anything differs.

Not compared: generatedAt, and the wording of skippedFiles reasons (the list
of skipped files is compared). The reference engine rejects syntax newer than
the Python that runs it, so run it with the newest Python available.
"""
import collections
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
REFERENCE = os.path.join(HERE, "../../../apps/discovery/engine/discover.py")
BINARY = os.path.join(HERE, "../target/release/migrate-discovery")


def load(p): return json.load(open(p))

def diff(a, b, path, out, limit=10**9):
    if type(a) != type(b):
        out.append((path, a, b)); return
    if isinstance(a, dict):
        for k in sorted(set(a) | set(b)):
            if k not in a or k not in b:
                out.append((f"{path}.{k}", a.get(k, "<missing>"), b.get(k, "<missing>")))
            else:
                diff(a[k], b[k], f"{path}.{k}", out)
    elif isinstance(a, list):
        if len(a) != len(b):
            out.append((path + "[len]", len(a), len(b)))
        for i, (x, y) in enumerate(zip(a, b)):
            diff(x, y, f"{path}[{i}]", out)
    elif a != b:
        out.append((path, a, b))

def main(ref_dir, rs_dir, show=8):
    total = 0
    for name in ("discovery.json", "details.json"):
        ref, rs = load(f"{ref_dir}/{name}"), load(f"{rs_dir}/{name}")
        for d in (ref, rs):
            d.pop("generatedAt", None)
            for s in d.get("skippedFiles", []): s.pop("reason", None)
        out = []
        if "units" in ref:
            ru = collections.defaultdict(list); su = collections.defaultdict(list)
            for u in ref["units"]: ru[u["id"]].append(u)
            for u in rs["units"]: su[u["id"]].append(u)
            fields = collections.Counter(); bad_units = 0
            for uid in sorted(set(ru) | set(su)):
                if ru.get(uid) is None or su.get(uid) is None or len(ru[uid]) != len(su[uid]):
                    out.append((f"unit {uid}", "present" if uid in ru else "absent", "present" if uid in su else "absent")); fields["<presence>"] += 1; bad_units += 1; continue
                unit_bad = False
                for x, y in zip(ru[uid], su[uid]):
                    for k in x:
                        if x[k] != y.get(k):
                            fields[k] += 1; unit_bad = True
                            out.append((f"unit {uid} .{k}", x[k], y.get(k)))
                bad_units += unit_bad
            print(f"  {name}: {len(ref['units'])} ref units, {len(rs['units'])} rust units, {bad_units} units differ; by field: {dict(fields)}")
        else:
            diff(ref, rs, "", out)
            print(f"  {name}: {len(out)} differing values")
        total += len(out)
        seen = collections.Counter()
        for path, x, y in out:
            key = path.split(" .")[-1] if " ." in path else path.split("[")[0]
            seen[key] += 1
            if seen[key] <= show:
                print(f"    {path}\n      ref : {json.dumps(x)[:300]}\n      rust: {json.dumps(y)[:300]}")
    return total

def run(repo):
    with tempfile.TemporaryDirectory() as tmp:
        for name, command in (("ref", [sys.executable, REFERENCE]), ("rust", [BINARY])):
            os.mkdir(os.path.join(tmp, name))
            out = [os.path.join(tmp, name, f) for f in ("discovery.json", "details.json")]
            subprocess.run(
                command + [repo, "--language", "python"][: 1 if name == "ref" else 3]
                + ["--repo-url", "https://example.com/repo", "--commit", "0000000",
                   "--out", out[0], "--details-out", out[1]],
                check=True, stderr=subprocess.DEVNULL,
            )
        print(f"== {repo}")
        return main(os.path.join(tmp, "ref"), os.path.join(tmp, "rust"))


if __name__ == "__main__":
    sys.exit(1 if sum(run(repo) for repo in sys.argv[1:]) else 0)
