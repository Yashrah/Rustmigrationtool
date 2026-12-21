"""Profiling step: measure a real workload and attribute it to discovery units.

Usage:
    <python> engine/profile.py <repo_dir> <discovery.details.json>
        [--runner unittest|django] [--settings MODULE] [--label LABEL ...]
        [--start-dir DIR] [--pattern GLOB] [--iterations N] [--top N]
        [--timer cpu|wall] [--name TEXT]

Run it with the interpreter that can import the target repo (for Wagtail,
the python of a throwaway virtualenv holding its test dependencies). The
script itself needs only the standard library.

The workload is the repo's own tests: plain unittest discovery/labels, or
Django's configured test runner with --runner django. It runs three times,
each N iterations: once uninstrumented for wall and CPU totals, once under
cProfile for per-function times, once under tracemalloc for peak memory.

Prints one JSON object (the discovery.json "profile" value) to stdout.
Exit 0 on success, 2 on bad arguments, 1 when the workload ran no tests.
"""

from __future__ import annotations

import os
import sys

# This file is named profile.py, and cProfile does "import profile". Keep our
# own directory off sys.path while cProfile resolves the stdlib module.
_HERE = os.path.dirname(os.path.abspath(__file__))
_saved_path = sys.path[:]
sys.path[:] = [p for p in sys.path if os.path.abspath(p or os.getcwd()) != _HERE]
import cProfile  # noqa: E402

sys.path[:] = _saved_path

import argparse  # noqa: E402
import ast  # noqa: E402
import bisect  # noqa: E402
import inspect  # noqa: E402
import json  # noqa: E402
import platform  # noqa: E402
import pstats  # noqa: E402
import subprocess  # noqa: E402
import time  # noqa: E402
import tracemalloc  # noqa: E402
import unittest  # noqa: E402
from datetime import datetime, timezone  # noqa: E402
from typing import Callable, Dict, List, Optional, Tuple  # noqa: E402

DEFAULT_TOP = 50

# (filename, first line, function name) as cProfile reports it.
FuncKey = Tuple[str, int, str]
# func -> (primitive calls, calls, self seconds, cumulative seconds, callers)
Stats = Dict[FuncKey, tuple]


def _ms(seconds: float) -> float:
    return round(seconds * 1000.0, 3)


class UnitIndex:
    """Looks up the unit id that owns a (file, line) of the repo."""

    def __init__(self, repo_dir: str, units: List[dict]):
        self.repo_dir = os.path.realpath(repo_dir)
        self._by_file: Dict[str, List[Tuple[int, int, str]]] = {}
        for unit in units:
            self._by_file.setdefault(unit["file"], []).append(
                (unit["startLine"], unit["endLine"], unit["id"])
            )
        for rel, ranges in self._by_file.items():
            self._by_file[rel] = sorted(self._with_decorators(rel, ranges))
        self._starts = {
            rel: [r[0] for r in ranges] for rel, ranges in self._by_file.items()
        }

    def _with_decorators(
        self, rel: str, ranges: List[Tuple[int, int, str]]
    ) -> List[Tuple[int, int, str]]:
        """Extend each range up to its first decorator line.

        Discovery records the ``def``/``class`` line; cProfile reports a
        decorated function at its first decorator.
        """
        try:
            with open(
                os.path.join(self.repo_dir, rel), "r", encoding="utf-8"
            ) as handle:
                tree = ast.parse(handle.read())
        except (OSError, SyntaxError, ValueError):
            return ranges
        first_line = {}
        for stmt in tree.body:
            decorators = getattr(stmt, "decorator_list", None)
            if decorators:
                first_line[stmt.lineno] = min(d.lineno for d in decorators)
        return [
            (min(start, first_line.get(start, start)), end, unit_id)
            for start, end, unit_id in ranges
        ]

    def rel_path(self, filename: str) -> Optional[str]:
        """POSIX path relative to the repo, or None for code outside it."""
        if filename.startswith("<") or filename == "~":
            return None
        real = os.path.realpath(filename)
        if not real.startswith(self.repo_dir + os.sep):
            return None
        return os.path.relpath(real, self.repo_dir).replace(os.sep, "/")

    def unit_at(self, rel: str, line: int) -> Optional[str]:
        ranges = self._by_file.get(rel)
        if not ranges:
            return None
        pos = bisect.bisect_right(self._starts[rel], line) - 1
        if pos < 0:
            return None
        start, end, unit_id = ranges[pos]
        return unit_id if start <= line <= end else None


def summarize(stats: Stats, index: UnitIndex, top: int = DEFAULT_TOP) -> dict:
    """Fold cProfile rows into per-unit and per-file figures."""
    owner: Dict[FuncKey, Optional[str]] = {}
    rel_of: Dict[FuncKey, Optional[str]] = {}
    for func in stats:
        filename, line, name = func
        rel = index.rel_path(filename)
        rel_of[func] = rel
        owner[func] = (
            index.unit_at(rel, line)
            if rel is not None and name != "<module>"
            else None
        )

    total_self = 0.0
    units: Dict[str, dict] = {}
    modules: Dict[str, float] = {}
    for func, (_, calls, self_s, cumulative_s, callers) in stats.items():
        total_self += self_s
        rel = rel_of[func]
        if rel is not None:
            modules[rel] = modules.get(rel, 0.0) + self_s
        unit_id = owner[func]
        if unit_id is None:
            continue
        entry = units.setdefault(
            unit_id, {"id": unit_id, "calls": 0, "self": 0.0, "cumulative": 0.0}
        )
        entry["calls"] += calls
        entry["self"] += self_s
        # Count time only when entered from outside the unit, so a class is
        # not charged twice when one of its methods calls another.
        if callers:
            entry["cumulative"] += sum(
                edge[3]
                for caller, edge in callers.items()
                if owner.get(caller) != unit_id
            )
        else:
            entry["cumulative"] += cumulative_s

    unit_rows = sorted(units.values(), key=lambda u: (-u["self"], u["id"]))
    module_rows = sorted(modules.items(), key=lambda m: (-m[1], m[0]))
    return {
        "units": [
            {
                "id": u["id"],
                "calls": u["calls"],
                "selfMs": _ms(u["self"]),
                "cumulativeMs": _ms(u["cumulative"]),
            }
            for u in unit_rows[:top]
        ],
        "byModule": [
            {
                "file": rel,
                "selfMs": _ms(self_s),
                "pct": round(100.0 * self_s / total_self, 2) if total_self else 0.0,
            }
            for rel, self_s in module_rows[:top]
        ],
        "profiledSelfMs": _ms(total_self),
        "unitSelfMs": _ms(sum(u["self"] for u in units.values())),
        "repoSelfMs": _ms(sum(modules.values())),
    }


class Workload:
    """A repeatable test run; ``run`` returns (tests run, failures, skipped)."""

    name = ""

    def setup(self) -> None:
        pass

    def run(self) -> Tuple[int, int, int]:
        raise NotImplementedError

    def teardown(self) -> None:
        pass


def _counts(result: unittest.TestResult) -> Tuple[int, int, int]:
    return (
        result.testsRun,
        len(result.failures) + len(result.errors),
        len(result.skipped),
    )


class _Loader(unittest.TestLoader):
    """Also collects pytest-style module-level ``test*`` functions."""

    def loadTestsFromModule(self, module, *args, **kwargs):
        suite = super().loadTestsFromModule(module, *args, **kwargs)
        for name, obj in sorted(vars(module).items()):
            if (
                name.startswith("test")
                and inspect.isfunction(obj)
                and obj.__module__ == module.__name__
                and not inspect.signature(obj).parameters
            ):
                suite.addTest(unittest.FunctionTestCase(obj))
        return suite


class UnittestWorkload(Workload):
    def __init__(
        self, repo_dir: str, labels: List[str], pattern: str, start_dir: str = "."
    ):
        self.repo_dir = repo_dir
        self.labels = labels
        self.pattern = pattern
        self.start_dir = os.path.normpath(os.path.join(repo_dir, start_dir))
        self.name = "unittest " + (
            " ".join(labels) if labels else f"discover -s {start_dir} -p {pattern}"
        )

    def setup(self) -> None:
        sys.path.insert(0, self.repo_dir)
        self._suite()  # import everything before timing starts

    def _suite(self) -> unittest.TestSuite:
        loader = _Loader()
        if self.labels:
            return loader.loadTestsFromNames(self.labels)
        # unittest only discovers below an importable top level: the repo
        # when the start directory is a package, else the directory itself.
        is_package = os.path.isfile(os.path.join(self.start_dir, "__init__.py"))
        return loader.discover(
            self.start_dir,
            pattern=self.pattern,
            top_level_dir=self.repo_dir if is_package else self.start_dir,
        )

    def run(self) -> Tuple[int, int, int]:
        suite = self._suite()
        with open(os.devnull, "w") as sink:
            runner = unittest.TextTestRunner(stream=sink, verbosity=0)
            return _counts(runner.run(suite))


class DjangoWorkload(Workload):
    """The repo's tests through Django's configured test runner."""

    def __init__(self, repo_dir: str, labels: List[str], settings: str):
        self.repo_dir = repo_dir
        self.labels = labels
        self.settings = settings
        self.name = f"django test ({settings}) " + " ".join(labels)

    def setup(self) -> None:
        sys.path.insert(0, self.repo_dir)
        os.chdir(self.repo_dir)
        os.environ["DJANGO_SETTINGS_MODULE"] = self.settings
        import django
        from django.conf import settings
        from django.test.utils import get_runner

        django.setup()
        self.runner = get_runner(settings)(verbosity=0, interactive=False)
        self.runner.setup_test_environment()
        suite = self.runner.build_suite(self.labels)
        # Databases are created once, outside every measurement.
        self._databases = self.runner.setup_databases(
            aliases=self.runner.get_databases(suite),
            serialized_aliases=getattr(suite, "serialized_aliases", None),
        )

    def run(self) -> Tuple[int, int, int]:
        suite = self.runner.build_suite(self.labels)
        return _counts(self.runner.run_suite(suite))

    def teardown(self) -> None:
        self.runner.teardown_databases(self._databases)
        self.runner.teardown_test_environment()


def _repeat(workload: Workload, iterations: int) -> Tuple[int, int, int]:
    counts = (0, 0, 0)
    for _ in range(iterations):
        counts = workload.run()
    return counts


def measure(workload: Workload, iterations: int, timer: str = "cpu") -> dict:
    """Run the workload uninstrumented, under cProfile, then under tracemalloc."""
    workload.setup()
    try:
        wall = time.perf_counter()
        cpu = time.process_time()
        counts = _repeat(workload, iterations)
        cpu = time.process_time() - cpu
        wall = time.perf_counter() - wall

        # cProfile's built-in timer is wall-clock; process_time makes it CPU.
        profiler = (
            cProfile.Profile(time.process_time) if timer == "cpu" else cProfile.Profile()
        )
        profiler.enable()
        try:
            _repeat(workload, iterations)
        finally:
            profiler.disable()

        tracemalloc.start()
        try:
            _repeat(workload, iterations)
            peak = tracemalloc.get_traced_memory()[1]
        finally:
            tracemalloc.stop()
    finally:
        workload.teardown()
    return {
        "wallMs": _ms(wall),
        "cpuMs": _ms(cpu),
        "peakMemoryKb": round(peak / 1024.0, 1),
        "stats": pstats.Stats(profiler).stats,
        "tests": counts,
    }


def _machine() -> str:
    cpu = platform.processor() or platform.machine()
    if sys.platform == "darwin":
        try:
            cpu = subprocess.run(
                ["sysctl", "-n", "machdep.cpu.brand_string"],
                capture_output=True,
                text=True,
                check=True,
            ).stdout.strip() or cpu
        except (OSError, subprocess.CalledProcessError):
            pass
    return f"{cpu}, {os.cpu_count()} logical CPUs, {platform.platform()}"


def build_profile(
    repo_dir: str,
    units: List[dict],
    workload: Workload,
    iterations: int,
    top: int = DEFAULT_TOP,
    name: Optional[str] = None,
    timer: str = "cpu",
) -> dict:
    index = UnitIndex(repo_dir, units)
    measured = measure(workload, iterations, timer)
    timed = (
        "time.process_time() as its timer, so selfMs and cumulativeMs are CPU time"
        if timer == "cpu"
        else "its default wall-clock timer, so selfMs and cumulativeMs are "
        "elapsed time"
    )
    summary = summarize(measured["stats"], index, top)
    tests, failed, skipped = measured["tests"]
    if tests == 0:
        raise RuntimeError("the workload ran no tests")
    notes = [
        f"Machine: {_machine()}.",
        f"Workload: {tests} tests per iteration ({failed} failed or errored, "
        f"{skipped} skipped), {iterations} iterations per pass, three passes "
        "in one process, single thread. Imports and test database setup "
        "happen before the first pass and are not measured.",
        "totals.wallMs and totals.cpuMs: time.perf_counter() and "
        "time.process_time() around pass 1, which runs with no profiler; "
        f"they are sums over the {iterations} iterations.",
        f"units and byModule: pass 2 under cProfile with {timed} summed over "
        f"the {iterations} iterations and include profiler overhead; this "
        f"pass recorded {summary['profiledSelfMs']} ms in total, so compare "
        "units with each other, not with totals.",
        "units: each profiler row is assigned to the unit whose file and "
        "line range contain the function's first line, so methods count "
        "toward their class. calls is the total call count. cumulativeMs "
        "counts only entries from outside the unit; recursion that leaves "
        "and re-enters a unit is counted more than once.",
        f"units cover {summary['unitSelfMs']} ms of the "
        f"{summary['repoSelfMs']} ms spent in repo files; the rest of the "
        "repo time is module-level code and test files, which have no unit.",
        "byModule: self time per repo file from the same pass, top "
        f"{top}; pct is the share of all profiled self time, including "
        "the standard library and installed packages.",
        "totals.peakMemoryKb: tracemalloc peak during pass 3; it counts "
        "Python allocations made after the pass starts, not process RSS.",
    ]
    return {
        "workload": name or workload.name.strip(),
        "python": f"{platform.python_implementation()} {platform.python_version()}",
        "measuredAt": datetime.now(timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z"),
        "totals": {
            "wallMs": measured["wallMs"],
            "cpuMs": measured["cpuMs"],
            "peakMemoryKb": measured["peakMemoryKb"],
        },
        "units": summary["units"],
        "byModule": summary["byModule"],
        "notes": notes,
    }


def main(argv: Optional[List[str]] = None) -> int:
    """CLI entry point."""
    parser = argparse.ArgumentParser(
        description="Profile a repo's tests and attribute time to discovery units."
    )
    parser.add_argument("repo_dir")
    parser.add_argument("details")
    parser.add_argument("--runner", choices=["unittest", "django"], default="unittest")
    parser.add_argument("--settings", default=None, help="Django settings module")
    parser.add_argument("--label", action="append", default=[], help="test label")
    parser.add_argument("--start-dir", default=".", help="relative to repo_dir")
    parser.add_argument("--pattern", default="test*.py")
    parser.add_argument("--iterations", type=int, default=5)
    parser.add_argument("--top", type=int, default=DEFAULT_TOP)
    parser.add_argument(
        "--timer",
        choices=["cpu", "wall"],
        default="cpu",
        help="what cProfile measures for units and byModule (default cpu)",
    )
    parser.add_argument("--name", default=None, help="workload description")
    args = parser.parse_args(argv)

    repo_dir = os.path.abspath(args.repo_dir)
    if not os.path.isdir(repo_dir):
        print(f"error: not a directory: {args.repo_dir}", file=sys.stderr)
        return 2
    if args.iterations < 1:
        print("error: --iterations must be at least 1", file=sys.stderr)
        return 2
    if args.runner == "django" and not args.settings:
        print("error: --runner django needs --settings", file=sys.stderr)
        return 2
    try:
        with open(args.details, "r", encoding="utf-8") as handle:
            units = json.load(handle)["units"]
    except (OSError, ValueError, KeyError) as exc:
        print(f"error: cannot read details: {exc}", file=sys.stderr)
        return 2

    workload: Workload
    if args.runner == "django":
        workload = DjangoWorkload(repo_dir, args.label, args.settings)
    else:
        workload = UnittestWorkload(
            repo_dir, args.label, args.pattern, args.start_dir
        )

    # Only the JSON document may reach stdout; the workload prints elsewhere.
    real_stdout = sys.stdout
    sys.stdout = sys.stderr
    try:
        profile = build_profile(
            repo_dir,
            units,
            workload,
            args.iterations,
            args.top,
            args.name,
            args.timer,
        )
    except RuntimeError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    finally:
        sys.stdout = real_stdout
    sys.stdout.write(json.dumps(profile, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
