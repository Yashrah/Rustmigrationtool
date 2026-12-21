"""Tests for the profiling step against engine/sample_app."""

import importlib.util
import json
import os
import subprocess
import sys
import unittest

import discover

ENGINE_DIR = os.path.dirname(os.path.abspath(__file__))
SAMPLE = os.path.join(ENGINE_DIR, "sample_app")
SCRIPT = os.path.join(ENGINE_DIR, "profile.py")
PROFILE_KEYS = [
    "workload",
    "python",
    "measuredAt",
    "totals",
    "units",
    "byModule",
    "notes",
]

# Loaded under another name: "profile" is also a standard library module.
_spec = importlib.util.spec_from_file_location("discovery_profile", SCRIPT)
profile = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(profile)


def sample_units():
    return discover.analyze_repo(SAMPLE)[1]["units"]


def row(calls, self_s, cumulative_s, callers=None):
    return (calls, calls, self_s, cumulative_s, callers or {})


def edge(cumulative_s):
    return (1, 1, 0.0, cumulative_s)


class UnitIndexTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.units = {u["id"]: u for u in sample_units()}
        cls.index = profile.UnitIndex(SAMPLE, list(cls.units.values()))

    def test_line_inside_a_function_maps_to_its_unit(self):
        unit = self.units["pricing.py::line_total"]
        for line in (unit["startLine"], unit["endLine"]):
            self.assertEqual(
                self.index.unit_at("pricing.py", line), "pricing.py::line_total"
            )

    def test_method_line_maps_to_its_class(self):
        unit = self.units["report.py::Invoice"]
        self.assertGreater(len(unit["members"]), 0)
        self.assertEqual(
            self.index.unit_at("report.py", unit["members"][0]["startLine"]),
            "report.py::Invoice",
        )

    def test_decorator_line_maps_to_the_decorated_unit(self):
        unit = self.units["web.py::health"]
        self.assertEqual(
            self.index.unit_at("web.py", unit["startLine"] - 1), "web.py::health"
        )

    def test_lines_outside_every_unit_map_to_nothing(self):
        self.assertIsNone(self.index.unit_at("pricing.py", 1))
        self.assertIsNone(self.index.unit_at("tests/test_pricing.py", 4))

    def test_rel_path(self):
        self.assertEqual(
            self.index.rel_path(os.path.join(SAMPLE, "tests", "test_pricing.py")),
            "tests/test_pricing.py",
        )
        self.assertIsNone(self.index.rel_path(os.__file__))
        self.assertIsNone(self.index.rel_path("~"))
        self.assertIsNone(self.index.rel_path("<frozen importlib._bootstrap>"))


class SummarizeTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.units = {u["id"]: u for u in sample_units()}
        cls.index = profile.UnitIndex(SAMPLE, list(cls.units.values()))

    def func(self, rel, unit_id, name, member=None):
        unit = self.units[unit_id]
        line = unit["startLine"]
        if member is not None:
            line = unit["members"][member]["startLine"]
        return (os.path.join(SAMPLE, rel), line, name)

    def test_units_and_modules(self):
        invoice = self.units["report.py::Invoice"]
        self.assertGreaterEqual(len(invoice["members"]), 2)
        caller = (os.path.join(SAMPLE, "tests", "test_pricing.py"), 4, "test")
        outside = (os.__file__, 10, "stdlib_helper")
        first = self.func("report.py", "report.py::Invoice", "first", 0)
        second = self.func("report.py", "report.py::Invoice", "second", 1)
        line_total = self.func("pricing.py", "pricing.py::line_total", "line_total")
        stats = {
            caller: row(1, 0.001, 0.010),
            outside: row(1, 0.004, 0.004),
            # first() is entered from the test and calls second().
            first: row(2, 0.002, 0.005, {caller: edge(0.005)}),
            second: row(3, 0.001, 0.003, {first: edge(0.003)}),
            line_total: row(5, 0.002, 0.002, {second: edge(0.002)}),
        }
        result = profile.summarize(stats, self.index)
        self.assertEqual(
            result["units"],
            [
                {
                    "id": "report.py::Invoice",
                    "calls": 5,
                    "selfMs": 3.0,
                    # Only the entry from outside the class is counted.
                    "cumulativeMs": 5.0,
                },
                {
                    "id": "pricing.py::line_total",
                    "calls": 5,
                    "selfMs": 2.0,
                    "cumulativeMs": 2.0,
                },
            ],
        )
        self.assertEqual(
            result["byModule"],
            [
                {"file": "report.py", "selfMs": 3.0, "pct": 30.0},
                {"file": "pricing.py", "selfMs": 2.0, "pct": 20.0},
                {"file": "tests/test_pricing.py", "selfMs": 1.0, "pct": 10.0},
            ],
        )

    def test_top_limits_units_by_self_time(self):
        stats = {
            self.func("pricing.py", "pricing.py::bucket", "bucket"): row(1, 0.001, 0.001),
            self.func("pricing.py", "pricing.py::to_json", "to_json"): row(1, 0.003, 0.003),
            self.func("utils.py", "utils.py::slug", "slug"): row(1, 0.002, 0.002),
        }
        result = profile.summarize(stats, self.index, top=2)
        self.assertEqual(
            [u["id"] for u in result["units"]],
            ["pricing.py::to_json", "utils.py::slug"],
        )

    def test_module_level_code_is_not_a_unit(self):
        stats = {(os.path.join(SAMPLE, "pricing.py"), 5, "<module>"): row(1, 0.001, 0.001)}
        result = profile.summarize(stats, self.index)
        self.assertEqual(result["units"], [])
        self.assertEqual(result["byModule"][0]["file"], "pricing.py")


class BuildProfileTest(unittest.TestCase):
    def test_sample_app_workload(self):
        saved_path = sys.path[:]
        try:
            workload = profile.UnittestWorkload(SAMPLE, [], "test*.py", "tests")
            result = profile.build_profile(SAMPLE, sample_units(), workload, 3)
        finally:
            sys.path[:] = saved_path
        self.assertEqual(list(result), PROFILE_KEYS)
        self.assertEqual(list(result["totals"]), ["wallMs", "cpuMs", "peakMemoryKb"])
        self.assertGreater(result["totals"]["wallMs"], 0)
        self.assertGreater(result["totals"]["peakMemoryKb"], 0)
        units = {u["id"]: u for u in result["units"]}
        # test_line_total and test_bucket each run once per iteration.
        self.assertEqual(
            set(units),
            {"pricing.py::line_total", "pricing.py::round_money", "pricing.py::bucket"},
        )
        for unit in units.values():
            self.assertEqual(list(unit), ["id", "calls", "selfMs", "cumulativeMs"])
            self.assertEqual(unit["calls"], 3)
            self.assertGreaterEqual(unit["cumulativeMs"], unit["selfMs"])
        self.assertGreaterEqual(
            units["pricing.py::line_total"]["cumulativeMs"],
            units["pricing.py::round_money"]["cumulativeMs"],
        )
        self.assertEqual(
            [u["selfMs"] for u in result["units"]],
            sorted((u["selfMs"] for u in result["units"]), reverse=True),
        )
        self.assertEqual(
            {m["file"] for m in result["byModule"]},
            {"pricing.py", "tests/test_pricing.py"},
        )
        self.assertIn("3 iterations", " ".join(result["notes"]))


class CliTest(unittest.TestCase):
    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, SCRIPT, *args],
            capture_output=True,
            text=True,
            cwd=ENGINE_DIR,
        )

    def details_file(self):
        import tempfile

        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        path = os.path.join(tmp.name, "discovery.details.json")
        with open(path, "w", encoding="utf-8") as handle:
            json.dump({"units": sample_units()}, handle)
        return path

    def test_prints_one_json_object_matching_the_schema(self):
        result = self.run_cli(
            SAMPLE, self.details_file(), "--start-dir", "tests", "--iterations", "2"
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        document = json.loads(result.stdout)
        with open(os.path.join(ENGINE_DIR, "..", "schema.json"), encoding="utf-8") as fh:
            schema = json.load(fh)["$defs"]["profile"]
        self.assertEqual(list(document), schema["required"])
        self.assertEqual(set(document), set(schema["properties"]))
        self.assertEqual(
            list(document["totals"]), schema["properties"]["totals"]["required"]
        )
        self.assertEqual(
            list(document["units"][0]),
            schema["properties"]["units"]["items"]["required"],
        )
        self.assertEqual(
            list(document["byModule"][0]),
            schema["properties"]["byModule"]["items"]["required"],
        )
        self.assertLessEqual(
            len(document["units"]), schema["properties"]["units"]["maxItems"]
        )
        self.assertEqual(document["units"][0]["calls"], 2)

    def test_no_tests_is_an_error(self):
        result = self.run_cli(SAMPLE, self.details_file())
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, "")
        self.assertIn("ran no tests", result.stderr)

    def test_bad_arguments(self):
        missing = self.run_cli(os.path.join(SAMPLE, "nope"), self.details_file())
        self.assertEqual(missing.returncode, 2)
        no_details = self.run_cli(SAMPLE, os.path.join(SAMPLE, "nope.json"))
        self.assertEqual(no_details.returncode, 2)
        self.assertEqual(no_details.stdout, "")


if __name__ == "__main__":
    unittest.main()
