# Written by `migrate`; do not edit. Reports which lines of the original
# units the cases execute: argv is <cases.jsonl> <units.json>, result on stdout.
import importlib.util, json, os, sys, types

here = os.path.dirname(os.path.abspath(__file__))
repo = os.path.realpath("__REPO__")
sys.path.insert(0, "__REPO__")

with open(sys.argv[2]) as f:
    units = json.load(f)
wanted = {}
for unit in units:
    path = os.path.realpath(os.path.join(repo, unit["file"]))
    wanted.setdefault(path, []).append(unit)


def executable(path, start, end):
    """Lines in [start, end] that hold code, from the compiled file."""
    with open(path, "rb") as f:
        todo = [compile(f.read(), path, "exec")]
    lines = set()
    while todo:
        code = todo.pop()
        todo.extend(c for c in code.co_consts if isinstance(c, types.CodeType))
        if code.co_firstlineno > end:
            continue
        for _, _, line in code.co_lines():
            if line is not None and start <= line <= end:
                lines.add(line)
    # A def or class statement runs at import, not when the cases call it.
    lines.discard(start)
    return lines


seen = {path: set() for path in wanted}


def local(frame, event, arg):
    if event == "line":
        seen[frame.f_code.co_filename].add(frame.f_lineno)
    return local


def tracer(frame, event, arg):
    path = frame.f_code.co_filename
    if path not in seen:
        real = os.path.realpath(path)
        if real not in seen:
            return None
        seen[path] = seen[real]
    seen[path].add(frame.f_lineno)
    return local


spec = importlib.util.spec_from_file_location("adapter", os.path.join(here, "adapter.py"))
adapter = importlib.util.module_from_spec(spec)
spec.loader.exec_module(adapter)
with open(sys.argv[1]) as f:
    cases = [json.loads(line) for line in f if line.strip()]
sys.settrace(tracer)
for case in cases:
    try:
        adapter.call(case)
    except Exception:
        pass
sys.settrace(None)

report = []
for path, group in wanted.items():
    for unit in group:
        lines = executable(path, unit["startLine"], unit["endLine"])
        missed = sorted(lines - seen[path])
        report.append({"id": unit["id"], "lines": len(lines), "executed": len(lines) - len(missed), "missed": missed})
print(json.dumps({"coverage": report}))
