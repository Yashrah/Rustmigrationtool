# Written by `migrate`; do not edit. Times adapter.call over the cases.
import importlib.util, json, os, sys, time

here = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, "__REPO__")
spec = importlib.util.spec_from_file_location("adapter", os.path.join(here, "adapter.py"))
adapter = importlib.util.module_from_spec(spec)
spec.loader.exec_module(adapter)
call = adapter.call

with open(sys.argv[1]) as f:
    cases = [json.loads(line) for line in f if line.strip()]
times = []
for _ in range(int(sys.argv[3])):
    out = []
    start = time.perf_counter_ns()
    for case in cases:
        try:
            out.append((True, call(case)))
        except Exception as error:
            out.append((False, type(error).__name__))
    times.append(time.perf_counter_ns() - start)


def plain(value):
    """Results as strict JSON: non-finite floats and bytes are tagged."""
    if isinstance(value, float) and (value != value or value in (float("inf"), float("-inf"))):
        return {"$float": "nan" if value != value else ("inf" if value > 0 else "-inf")}
    if isinstance(value, (bytes, bytearray)):
        return {"$bytes": bytes(value).hex()}
    if isinstance(value, (list, tuple)):
        return [plain(item) for item in value]
    if isinstance(value, dict):
        return {str(key): plain(item) for key, item in value.items()}
    return value


with open(sys.argv[2], "w") as f:
    for ok, value in out:
        f.write(json.dumps({"ok": plain(value)} if ok else {"err": value}, allow_nan=False) + "\n")
print(json.dumps({"loop_ns": times}))
