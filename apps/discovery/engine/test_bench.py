"""Tests for the crop-geometry benchmark.

The end-to-end test needs a Wagtail clone and an interpreter that can import
it: set WAGTAIL_REPO_DIR and WAGTAIL_PYTHON to run it.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest

import bench

ENGINE_DIR = os.path.dirname(os.path.abspath(__file__))
SAMPLE = os.path.join(ENGINE_DIR, "sample_app")

TEST_SOURCE = '''
class TestFillOperation(Base):
    run_tests = [
        ("fill-800x600", {"width": 1000, "height": 1000},
         [("crop", (0, 125, 1000, 875)), ("resize", (800, 600))]),
        ("fill-80x60-c100",
         {"width": 1000, "height": 1000, "focal_point_x": 1000,
          "focal_point_y": 500, "focal_point_width": 0, "focal_point_height": 0},
         [("crop", (920, 470, 1000, 530))]),
    ]
'''


class CasesTest(unittest.TestCase):
    def test_wagtail_test_cases_are_read_from_source(self):
        cases = bench.wagtail_test_cases(TEST_SOURCE)
        self.assertEqual(
            cases[0],
            (
                {
                    "id": 0,
                    "source": "wagtail-test",
                    "spec": "fill-800x600",
                    "image": {"width": 1000, "height": 1000},
                    "focal": None,
                    "target": {"width": 800, "height": 600, "closeness": None},
                },
                [["crop", [0, 125, 1000, 875]], ["resize", [800, 600]]],
            ),
        )
        case, operations = cases[1]
        self.assertEqual(case["spec"], "fill-80x60-c100")
        self.assertEqual(case["focal"], {"x": 1000, "y": 500, "width": 0, "height": 0})
        self.assertEqual(case["target"]["closeness"], 100)
        self.assertEqual(operations, [["crop", [920, 470, 1000, 530]]])

    def test_missing_run_tests_is_an_error(self):
        with self.assertRaises(ValueError):
            bench.wagtail_test_cases("class TestFillOperation:\n    pass\n")

    def test_generated_cases_depend_only_on_the_seed(self):
        first = bench.generate_cases(7, 500, first_id=13)
        self.assertEqual(first, bench.generate_cases(7, 500, first_id=13))
        self.assertNotEqual(first, bench.generate_cases(8, 500, first_id=13))
        self.assertEqual([c["id"] for c in first], list(range(13, 513)))
        self.assertTrue(any(c["focal"] is None for c in first))
        self.assertTrue(any(c["focal"] is not None for c in first))
        for case in first:
            self.assertEqual(case["source"], "generated")
            self.assertGreaterEqual(case["image"]["width"], 1)
            self.assertGreaterEqual(case["target"]["height"], 1)
            target = case["target"]
            spec = f"fill-{target['width']}x{target['height']}"
            if target["closeness"] is not None:
                spec += f"-c{target['closeness']}"
            self.assertEqual(case["spec"], spec)


class RecordTest(unittest.TestCase):
    def test_error_record(self):
        self.assertEqual(
            bench.expected_record(4, ValueError("too small")),
            {"id": 4, "error": "ValueError"},
        )

    def test_operations_of(self):
        cropped = {"crop": [920, 470, 1000, 530], "size": [80, 60]}
        self.assertEqual(
            bench.operations_of(cropped), [["crop", [920, 470, 1000, 530]]]
        )
        resized = {"crop": [0, 125, 1000, 875], "size": [800, 600]}
        self.assertEqual(
            bench.operations_of(resized),
            [["crop", [0, 125, 1000, 875]], ["resize", [800, 600]]],
        )

    def test_stats(self):
        self.assertEqual(
            bench._stats([0.003, 0.001, 0.002], bench._ms),
            {"median": 2.0, "min": 1.0, "runs": [3.0, 1.0, 2.0]},
        )

    def test_profile_note_reads_the_measured_share(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = os.path.join(tmp, "profile.json")
            with open(path, "w", encoding="utf-8") as handle:
                json.dump(
                    {
                        "workload": "w",
                        "measuredAt": "2026-01-01T00:00:00Z",
                        "byModule": [
                            {"file": "wagtail/images/rect.py", "selfMs": 2.0, "pct": 0.06},
                            {
                                "file": "wagtail/images/image_operations.py",
                                "selfMs": 3.0,
                                "pct": 0.13,
                            },
                            {"file": "wagtail/models/pages.py", "selfMs": 9.0, "pct": 5.0},
                        ],
                    },
                    handle,
                )
            note = bench._profile_note(path)
        self.assertIn("5.0 ms, 0.19%", note)
        self.assertIn("under 1% of CPU", note)


class CliTest(unittest.TestCase):
    def test_a_directory_that_is_not_wagtail_is_rejected(self):
        result = subprocess.run(
            [sys.executable, os.path.join(ENGINE_DIR, "bench.py"), SAMPLE],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, "")

    @unittest.skipUnless(
        os.environ.get("WAGTAIL_REPO_DIR") and os.environ.get("WAGTAIL_PYTHON"),
        "set WAGTAIL_REPO_DIR and WAGTAIL_PYTHON to run against Wagtail",
    )
    def test_against_wagtail(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = subprocess.run(
                [
                    os.environ["WAGTAIL_PYTHON"],
                    os.path.join(ENGINE_DIR, "bench.py"),
                    os.environ["WAGTAIL_REPO_DIR"],
                    "--cases",
                    "200",
                    "--runs",
                    "2",
                    "--out-dir",
                    tmp,
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            document = json.loads(result.stdout)
            total = document["cases"]["total"]
            self.assertEqual(total, document["cases"]["fromWagtailTests"] + 200)
            self.assertEqual(len(document["timings"]["wallMs"]["runs"]), 2)
            with open(document["files"]["inputs"], encoding="utf-8") as handle:
                inputs = [json.loads(line) for line in handle]
            with open(document["files"]["expected"], encoding="utf-8") as handle:
                expected = [json.loads(line) for line in handle]
            self.assertEqual(len(inputs), total)
            self.assertEqual([c["id"] for c in inputs], [e["id"] for e in expected])
            # Wagtail's "fill-800x600" test on a 1000x1000 image.
            self.assertEqual(expected[0]["crop"], [0, 125, 1000, 875])
            self.assertEqual(expected[0]["size"], [800, 600])


if __name__ == "__main__":
    unittest.main()
