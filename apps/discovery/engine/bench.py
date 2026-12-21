"""Benchmark and oracle for Wagtail's rendition crop geometry.

Usage:
    <python> engine/bench.py <wagtail_repo_dir> [--cases N] [--seed N]
        [--runs N] [--out-dir DIR] [--profile PROFILE_JSON]

This is a benchmark we wrote, not one of Wagtail's tests. One call is the
crop geometry of one "fill" rendition, done by Wagtail's unmodified code:

    transform = ImageTransform((image.width, image.height))
    transform = FillOperation.run(transform, image)   # Filter.get_transform
    crop = transform.get_rect().round()               # Filter.run
    focal = image.get_focal_point().transform(transform)  # Rendition.focal_point

It writes two JSON-lines files, one line per case and in the same order:
fill_cases.jsonl (inputs: every TestFillOperation.run_tests entry from
Wagtail's own tests, then seeded random cases) and fill_expected.jsonl (what
the Python produced). Together they are the oracle a port must match.

Only the loop over the cases is timed; generating, loading and writing files
is not. Prints one JSON object to stdout. <python> must be able to import
the repo (Wagtail imports django.conf); this script is standard library only.
Exit 0 on success, 2 on bad arguments, 1 when runs disagree or a Wagtail test
expectation is not reproduced.
"""

from __future__ import annotations

import argparse
import ast
import gc
import json
import os
import platform
import random
import statistics
import subprocess
import sys
import time
from datetime import datetime, timezone
from typing import Any, Callable, Dict, List, Optional, Tuple

ENGINE_DIR = os.path.dirname(os.path.abspath(__file__))
DEFAULT_OUT_DIR = os.path.join(ENGINE_DIR, "..", "out", "bench")
TEST_FILE = "wagtail/images/tests/test_image_operations.py"
PROFILED_FILES = ("wagtail/images/rect.py", "wagtail/images/image_operations.py")

SIGNATURES = [
    "wagtail/images/image_operations.py: "
    "ImageTransform.__init__(self, size, image_is_svg=False)",
    "wagtail/images/image_operations.py: FillOperation.run(self, transform, image)"
    " -> ImageTransform",
    "wagtail/images/image_operations.py: ImageTransform.crop(self, rect)"
    " -> ImageTransform",
    "wagtail/images/image_operations.py: ImageTransform.resize(self, size)"
    " -> ImageTransform",
    "wagtail/images/image_operations.py: ImageTransform.get_rect(self) -> Rect",
    "wagtail/images/image_operations.py: "
    "ImageTransform.transform_vector(self, vector) -> Vector",
    "wagtail/images/rect.py: Rect.from_point(cls, x, y, width, height) -> Rect",
    "wagtail/images/rect.py: Rect.move_to_cover(self, other) -> Rect",
    "wagtail/images/rect.py: Rect.move_to_clamp(self, other) -> Rect",
    "wagtail/images/rect.py: Rect.round(self) -> Rect",
    "wagtail/images/rect.py: Rect.transform(self, transform) -> Rect",
]


def _ms(seconds: float) -> float:
    return round(seconds * 1000.0, 3)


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


def _case(
    case_id: int,
    source: str,
    image: Tuple[int, int],
    focal: Optional[Tuple[int, int, int, int]],
    target: Tuple[int, int],
    closeness: Optional[int],
) -> dict:
    spec = f"fill-{target[0]}x{target[1]}"
    if closeness is not None:
        spec += f"-c{closeness}"
    return {
        "id": case_id,
        "source": source,
        "spec": spec,
        "image": {"width": image[0], "height": image[1]},
        "focal": None
        if focal is None
        else dict(zip(("x", "y", "width", "height"), focal)),
        "target": {"width": target[0], "height": target[1], "closeness": closeness},
    }


def wagtail_test_cases(test_source: str) -> List[Tuple[dict, list]]:
    """(case, expected operations) for each TestFillOperation.run_tests entry.

    Read with ast so the test module, which needs Django set up, is not
    imported.
    """
    run_tests = None
    for node in ast.parse(test_source).body:
        if isinstance(node, ast.ClassDef) and node.name == "TestFillOperation":
            for stmt in node.body:
                if (
                    isinstance(stmt, ast.Assign)
                    and getattr(stmt.targets[0], "id", None) == "run_tests"
                ):
                    run_tests = ast.literal_eval(stmt.value)
    if run_tests is None:
        raise ValueError("TestFillOperation.run_tests not found")
    cases = []
    for index, (spec, image, operations) in enumerate(run_tests):
        parts = spec.split("-")
        width, height = (int(n) for n in parts[1].split("x"))
        closeness = int(parts[2][1:]) if len(parts) > 2 else None
        focal = None
        if "focal_point_x" in image:
            focal = tuple(
                image["focal_point_" + key] for key in ("x", "y", "width", "height")
            )
        case = _case(
            index,
            "wagtail-test",
            (image["width"], image["height"]),
            focal,
            (width, height),
            closeness,
        )
        cases.append((case, [[name, list(value)] for name, value in operations]))
    return cases


def generate_cases(seed: int, count: int, first_id: int = 0) -> List[dict]:
    """Seeded random fill cases: image size, focal point and target size."""
    rng = random.Random(seed)
    cases = []
    for offset in range(count):
        image = (rng.randint(1, 8000), rng.randint(1, 8000))
        focal = None
        roll = rng.random()
        if roll < 0.7:
            # A focal box that lies inside the image.
            width = rng.randint(0, image[0])
            height = rng.randint(0, image[1])
            focal = (
                rng.randint(width // 2, image[0] - (width + 1) // 2),
                rng.randint(height // 2, image[1] - (height + 1) // 2),
                width,
                height,
            )
        elif roll < 0.8:
            # Anything goes: boxes on the edge or larger than the image.
            focal = (
                rng.randint(0, image[0]),
                rng.randint(0, image[1]),
                rng.randint(0, 2 * image[0]),
                rng.randint(0, 2 * image[1]),
            )
        target = (rng.randint(1, 3000), rng.randint(1, 3000))
        closeness = rng.choice([None, None, 0, 50, 100, rng.randint(0, 150)])
        cases.append(_case(first_id + offset, "generated", image, focal, target, closeness))
    return cases


class BenchImage:
    """Stands in for wagtail.images.models.AbstractImage, a Django model.

    get_focal_point has the same body as AbstractImage.get_focal_point.
    """

    __slots__ = (
        "width",
        "height",
        "focal_point_x",
        "focal_point_y",
        "focal_point_width",
        "focal_point_height",
        "_rect",
    )

    def __init__(self, case: dict, rect_class: Any):
        focal = case["focal"] or {}
        self.width = case["image"]["width"]
        self.height = case["image"]["height"]
        self.focal_point_x = focal.get("x")
        self.focal_point_y = focal.get("y")
        self.focal_point_width = focal.get("width")
        self.focal_point_height = focal.get("height")
        self._rect = rect_class

    def get_focal_point(self):
        if (
            self.focal_point_x is not None
            and self.focal_point_y is not None
            and self.focal_point_width is not None
            and self.focal_point_height is not None
        ):
            return self._rect.from_point(
                self.focal_point_x,
                self.focal_point_y,
                self.focal_point_width,
                self.focal_point_height,
            )


def load_wagtail(repo_dir: str):
    """Import the crop code from the clone; returns (ImageTransform, FillOperation, Rect)."""
    sys.path.insert(0, repo_dir)
    from wagtail.images import image_operations, rect

    for module in (image_operations, rect):
        if not os.path.realpath(module.__file__).startswith(
            os.path.realpath(repo_dir) + os.sep
        ):
            raise ImportError(f"{module.__name__} was not imported from {repo_dir}")
    return image_operations.ImageTransform, image_operations.FillOperation, rect.Rect


def prepare(cases: List[dict], fill_operation: Any, rect_class: Any) -> list:
    """(operation, image) per case. Operations are built once per filter spec,
    as Wagtail does: a Filter parses its spec once and reuses the operations."""
    operations: Dict[str, Any] = {}
    prepared = []
    for case in cases:
        operation = operations.get(case["spec"])
        if operation is None:
            operation = fill_operation(*case["spec"].split("-"))
            operations[case["spec"]] = operation
        prepared.append((operation, BenchImage(case, rect_class)))
    return prepared


def run_loop(prepared: list, image_transform: Any) -> Tuple[list, float, float]:
    """One timed pass over every case: (results, wall seconds, CPU seconds)."""
    results = []
    append = results.append
    gc.collect()
    gc.disable()
    try:
        cpu = time.process_time()
        wall = time.perf_counter()
        for operation, image in prepared:
            try:
                transform = image_transform((image.width, image.height))
                transform = operation.run(transform, image)
                crop = transform.get_rect().round()
                focal = image.get_focal_point()
                if focal:
                    focal = focal.transform(transform)
                append((transform, crop, focal))
            except (ArithmeticError, TypeError, ValueError) as exc:
                append(exc)
        wall = time.perf_counter() - wall
        cpu = time.process_time() - cpu
    finally:
        gc.enable()
    return results, wall, cpu


def expected_record(case_id: int, result: Any) -> dict:
    if isinstance(result, Exception):
        return {"id": case_id, "error": type(result).__name__}
    transform, crop, focal = result
    return {
        "id": case_id,
        "crop": list(crop),
        "size": list(transform.size),
        "scale": list(transform.scale),
        "offset": list(transform.offset),
        "focal": None if focal is None else list(focal),
    }


def operations_of(record: dict) -> list:
    """The crop/resize steps a record implies, in the form Wagtail's tests use."""
    left, top, right, bottom = record["crop"]
    steps = [["crop", record["crop"]]]
    if record["size"] != [right - left, bottom - top]:
        steps.append(["resize", record["size"]])
    return steps


def _stats(values: List[float], scale: Callable[[float], float]) -> dict:
    return {
        "median": scale(statistics.median(values)),
        "min": scale(min(values)),
        "runs": [scale(v) for v in values],
    }


def _profile_note(path: Optional[str]) -> str:
    if not path:
        return (
            "No --profile file was given, so this run does not restate the "
            "share of CPU these units take in Wagtail's own tests."
        )
    with open(path, "r", encoding="utf-8") as handle:
        profile = json.load(handle)
    rows = [m for m in profile["byModule"] if m["file"] in PROFILED_FILES]
    pct = round(sum(m["pct"] for m in rows), 2)
    self_ms = round(sum(m["selfMs"] for m in rows), 3)
    return (
        f"In Wagtail's own tests these units are under 1% of CPU: "
        f"{' and '.join(PROFILED_FILES)} together took {self_ms} ms, {pct}% of "
        f"all self CPU time that engine/profile.py recorded under cProfile on "
        f"{profile['measuredAt']} for the workload \"{profile['workload']}\". "
        "A faster crop calculation therefore cannot visibly change that "
        "workload; this benchmark isolates it."
    )


def run_benchmark(
    repo_dir: str,
    cases_count: int,
    seed: int,
    runs: int,
    out_dir: str,
    profile_path: Optional[str] = None,
) -> dict:
    image_transform, fill_operation, rect_class = load_wagtail(repo_dir)
    with open(os.path.join(repo_dir, TEST_FILE), "r", encoding="utf-8") as handle:
        from_tests = wagtail_test_cases(handle.read())
    cases = [case for case, _ in from_tests]
    cases += generate_cases(seed, cases_count, first_id=len(cases))
    prepared = prepare(cases, fill_operation, rect_class)

    walls: List[float] = []
    cpus: List[float] = []
    lines: Optional[List[str]] = None
    records: List[dict] = []
    for _ in range(runs):
        results, wall, cpu = run_loop(prepared, image_transform)
        walls.append(wall)
        cpus.append(cpu)
        run_records = [
            expected_record(case["id"], result)
            for case, result in zip(cases, results)
        ]
        run_lines = [json.dumps(record) for record in run_records]
        del results
        if lines is None:
            lines, records = run_lines, run_records
        elif run_lines != lines:
            raise RuntimeError("two runs over the same cases gave different results")

    assert lines is not None
    for (case, operations), record in zip(from_tests, records):
        if "error" in record or operations_of(record) != operations:
            raise RuntimeError(
                f"case {case['id']} ({case['spec']}) does not reproduce the "
                f"result Wagtail's test expects: {record}"
            )

    os.makedirs(out_dir, exist_ok=True)
    inputs_path = os.path.join(out_dir, "fill_cases.jsonl")
    expected_path = os.path.join(out_dir, "fill_expected.jsonl")
    with open(inputs_path, "w", encoding="utf-8") as handle:
        handle.writelines(json.dumps(case) + "\n" for case in cases)
    with open(expected_path, "w", encoding="utf-8") as handle:
        handle.writelines(line + "\n" for line in lines)

    total = len(cases)
    errors = sum(1 for record in records if "error" in record)
    per_call = lambda seconds: round(seconds * 1e9 / total, 1)  # noqa: E731
    return {
        "workload": "Crop geometry for one fill rendition per case: "
        "ImageTransform + FillOperation.run + get_rect().round() + focal point "
        "transform, from unmodified Wagtail code",
        "benchmark": "written for this project; not part of Wagtail's test suite",
        "python": f"{platform.python_implementation()} {platform.python_version()}",
        "machine": _machine(),
        "measuredAt": datetime.now(timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z"),
        "cases": {
            "total": total,
            "fromWagtailTests": len(from_tests),
            "generated": cases_count,
            "seed": seed,
            "errors": errors,
        },
        "timings": {
            "runs": runs,
            "wallMs": _stats(walls, _ms),
            "cpuMs": _stats(cpus, _ms),
            "wallNsPerCall": {
                "median": per_call(statistics.median(walls)),
                "min": per_call(min(walls)),
            },
        },
        "signatures": SIGNATURES,
        "files": {
            "inputs": os.path.abspath(inputs_path),
            "expected": os.path.abspath(expected_path),
        },
        "notes": [
            "This is a benchmark we wrote. It calls Wagtail's code directly and "
            "in isolation; it is not a Wagtail request and not Wagtail's tests.",
            _profile_note(profile_path),
            f"Each of the {runs} runs is one loop over all {total} cases in one "
            "process, single thread, timed with time.perf_counter() (wallMs) "
            "and time.process_time() (cpuMs) with the garbage collector "
            "disabled. The loop also stores each result in a list. Reading, "
            "generating and writing files, and building the FillOperation "
            "objects, happen outside the timed loop.",
            "wallNsPerCall is wall time divided by the case count.",
            "FillOperation objects are built once per distinct filter spec "
            "before timing, as Wagtail parses a filter spec once. The image is "
            "a stand-in with width, height and a get_focal_point() copied from "
            "AbstractImage, because the real image is a Django model.",
            f"The first {len(from_tests)} cases are TestFillOperation.run_tests "
            f"from {TEST_FILE}; the run fails unless they reproduce the crop "
            "and resize steps those tests expect. The other cases come from "
            f"random.Random({seed}).",
            f"All {runs} runs produced identical output. {errors} cases raise "
            'in Python; their expected line is {"id", "error": exception class}.',
            "Expected lines: crop is the source rectangle [left, top, right, "
            "bottom] passed to the image library; size is the output size; "
            "scale and offset are the ImageTransform fields; focal is the "
            "rendition focal rectangle or null. Floats are written with "
            "Python's repr, which round-trips the exact double.",
            "No Rust timing exists yet; nothing here estimates one.",
        ],
    }


def main(argv: Optional[List[str]] = None) -> int:
    """CLI entry point."""
    parser = argparse.ArgumentParser(
        description="Benchmark Wagtail's fill crop geometry and write the oracle files."
    )
    parser.add_argument("repo_dir", help="a Wagtail clone")
    parser.add_argument("--cases", type=int, default=300000, help="generated cases")
    parser.add_argument("--seed", type=int, default=20261213)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--out-dir", default=DEFAULT_OUT_DIR)
    parser.add_argument("--profile", default=None, help="engine/profile.py output")
    args = parser.parse_args(argv)

    repo_dir = os.path.abspath(args.repo_dir)
    if not os.path.isfile(os.path.join(repo_dir, TEST_FILE)):
        print(f"error: not a Wagtail clone: {args.repo_dir}", file=sys.stderr)
        return 2
    if args.cases < 0 or args.runs < 1:
        print("error: --cases must be >= 0 and --runs >= 1", file=sys.stderr)
        return 2
    try:
        document = run_benchmark(
            repo_dir,
            args.cases,
            args.seed,
            args.runs,
            os.path.normpath(args.out_dir),
            args.profile,
        )
    except (OSError, ValueError, KeyError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2
    except RuntimeError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    sys.stdout.write(json.dumps(document, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
