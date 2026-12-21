"""Tests for the discovery engine against engine/sample_app."""

import json
import os
import subprocess
import sys
import tempfile
import unittest

import discover

ENGINE_DIR = os.path.dirname(os.path.abspath(__file__))
SAMPLE = os.path.join(ENGINE_DIR, "sample_app")
REPO_URL = "https://example.com/sample/app"
COMMIT = "0000000"


def analyze():
    return discover.analyze_repo(SAMPLE, REPO_URL, COMMIT)


class DiscoverTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.doc, cls.details = analyze()
        cls.units = {u["id"]: u for u in cls.details["units"]}

    def test_units(self):
        expected = {
            "pricing.py::round_money",
            "pricing.py::line_total",
            "pricing.py::bucket",
            "pricing.py::to_json",
            "report.py::Invoice",
            "report.py::print_report",
            "report.py::stamp",
            "report.py::fetch_rates",
            "report.py::refresh",
            "utils.py::slug",
            "views.py::home",
            "views.py::order_detail",
            "web.py::health",
        }
        self.assertEqual(set(self.units), expected)
        for unit in self.units.values():
            for key in ("decision", "score", "order", "reason"):
                self.assertNotIn(key, unit)

    def test_dependencies(self):
        self.assertEqual(
            self.units["pricing.py::line_total"]["dependsOn"],
            ["pricing.py::round_money"],
        )
        self.assertEqual(
            self.units["report.py::Invoice"]["dependsOn"],
            ["pricing.py::line_total"],
        )
        self.assertEqual(
            self.units["views.py::order_detail"]["dependsOn"],
            ["pricing.py::line_total", "utils.py::slug"],
        )
        self.assertEqual(self.units["pricing.py::line_total"]["usedBy"], 2)
        self.assertEqual(self.units["pricing.py::round_money"]["usedBy"], 1)
        self.assertEqual(self.units["utils.py::slug"]["usedBy"], 1)

    def test_planning_inputs(self):
        nodes = {
            node["id"]: node
            for module in self.doc["hierarchy"]["children"]
            if module["kind"] == "module"
            for node in module["children"]
        }
        self.assertEqual(set(nodes), set(self.units))
        for uid, node in nodes.items():
            self.assertEqual(node["dependsOn"], self.units[uid]["dependsOn"])
            self.assertNotIn("signature", node)
        self.assertEqual(nodes["pricing.py::round_money"]["hazards"], ["round_half_even"])
        self.assertEqual(nodes["pricing.py::line_total"]["tests"], ["tests/test_pricing.py::test_line_total"])

    def test_hazards(self):
        kinds = {
            uid: [h["kind"] for h in unit["hazards"]]
            for uid, unit in self.units.items()
        }
        self.assertEqual(kinds["pricing.py::round_money"], ["round_half_even"])
        self.assertEqual(kinds["pricing.py::bucket"], ["modulo_sign"])
        self.assertEqual(kinds["pricing.py::to_json"], ["json_format"])
        self.assertEqual(kinds["utils.py::slug"], ["whitespace_split"])
        self.assertEqual(kinds["views.py::order_detail"], ["percent_format"])
        self.assertEqual(kinds["pricing.py::line_total"], [])

    def test_effects(self):
        effects = {uid: u["effects"] for uid, u in self.units.items()}
        self.assertEqual(effects["report.py::print_report"], ["output"])
        self.assertEqual(effects["report.py::stamp"], ["nondeterministic"])
        self.assertIn("network", effects["report.py::fetch_rates"])
        self.assertIn("async", effects["report.py::refresh"])
        self.assertIn("framework:django", effects["views.py::home"])
        self.assertIn("framework:django", effects["views.py::order_detail"])
        self.assertIn("framework:flask", effects["web.py::health"])
        self.assertEqual(effects["pricing.py::line_total"], [])

    def test_tests_and_raises(self):
        self.assertEqual(
            self.units["pricing.py::line_total"]["tests"],
            ["tests/test_pricing.py::test_line_total"],
        )
        self.assertEqual(
            self.units["pricing.py::bucket"]["tests"],
            ["tests/test_pricing.py::test_bucket"],
        )
        self.assertEqual(
            self.units["pricing.py::line_total"]["raises"], ["ValueError"]
        )

    def test_routes(self):
        routes = self.doc["routes"]
        self.assertEqual(len(routes), 4)
        self.assertEqual(self.doc["summary"]["routes"], 4)
        first = routes[0]
        self.assertEqual(first["file"], "urls.py")
        self.assertEqual(first["pattern"], "")
        self.assertEqual(first["handlerId"], "views.py::home")
        self.assertEqual(first["name"], "home")
        second = routes[1]
        self.assertEqual(second["pattern"], "orders/<int:order_id>/")
        self.assertEqual(second["handlerId"], "views.py::order_detail")
        third = routes[2]
        self.assertEqual(third["kind"], "include")
        self.assertEqual(third["pattern"], "api/")
        self.assertEqual(third["handler"], '"api.urls"')
        fourth = routes[3]
        self.assertEqual(fourth["file"], "web.py")
        self.assertEqual(fourth["kind"], "endpoint")
        self.assertEqual(fourth["pattern"], "/health")
        self.assertEqual(fourth["methods"], ["GET"])
        self.assertEqual(fourth["handlerId"], "web.py::health")
        for uid in ("views.py::home", "views.py::order_detail", "web.py::health"):
            self.assertEqual(self.units[uid]["role"], "route-handler")

    def test_utils(self):
        utils = self.doc["utils"]
        self.assertEqual(self.doc["summary"]["utils"], 3)
        self.assertEqual(
            [(u["id"], u["why"], u["usedBy"]) for u in utils],
            [
                ("pricing.py::line_total", "pure-function", 2),
                ("pricing.py::round_money", "pure-function", 1),
                ("utils.py::slug", "module-name", 1),
            ],
        )

    def test_hierarchy(self):
        root = self.doc["hierarchy"]
        self.assertEqual(root["kind"], "dir")
        self.assertEqual(root["name"], ".")
        self.assertEqual(root["path"], "")
        names = [c["name"] for c in root["children"]]
        for expected in (
            "tests",
            "pricing.py",
            "report.py",
            "urls.py",
            "utils.py",
            "views.py",
            "web.py",
        ):
            self.assertIn(expected, names)
        self.assertEqual(root["children"][0]["name"], "tests")
        tests = root["children"][0]
        self.assertEqual(tests["kind"], "dir")
        (module,) = tests["children"]
        self.assertEqual(module["name"], "test_pricing.py")
        self.assertEqual(module["role"], "test")
        self.assertEqual(module["children"], [])
        report = next(c for c in root["children"] if c["name"] == "report.py")
        invoice = next(
            c for c in report["children"] if c["name"] == "Invoice"
        )
        self.assertEqual(invoice["id"], "report.py::Invoice")
        self.assertEqual(invoice["kind"], "class")
        self.assertIn("startLine", invoice)
        self.assertIn("endLine", invoice)
        self.assertEqual(
            [m["name"] for m in invoice["children"]], ["__init__", "total"]
        )
        self.assertTrue(
            all("startLine" in m for m in invoice["children"])
        )

    def test_document_shape(self):
        self.assertEqual(
            set(self.doc),
            {
                "schemaVersion",
                "generatedAt",
                "source",
                "summary",
                "hierarchy",
                "routes",
                "utils",
                "skippedFiles",
                "profile",
            },
        )
        for key in ("units", "order", "byDecision"):
            self.assertNotIn(key, self.doc)
        self.assertNotIn("byDecision", self.doc["summary"])

    def test_deterministic(self):
        doc2, details2 = analyze()

        def strip(obj):
            obj = json.loads(json.dumps(obj))
            obj.pop("generatedAt", None)
            return obj

        self.assertEqual(strip(self.doc), strip(doc2))
        self.assertEqual(strip(self.details), strip(details2))

    def test_syntax_error_file_is_skipped(self):
        with tempfile.TemporaryDirectory() as tmp:
            bad = os.path.join(tmp, "broken.py")
            with open(bad, "w", encoding="utf-8") as handle:
                handle.write("def broken(:\n")
            doc, _ = discover.analyze_repo(tmp)
            self.assertEqual(
                [s["file"] for s in doc["skippedFiles"]], ["broken.py"]
            )
            self.assertIn("SyntaxError", doc["skippedFiles"][0]["reason"])

    def test_cli_out_and_details_out(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = os.path.join(tmp, "discovery.json")
            details_out = os.path.join(tmp, "discovery.details.json")
            result = subprocess.run(
                [
                    sys.executable,
                    os.path.join(ENGINE_DIR, "discover.py"),
                    SAMPLE,
                    "--repo-url",
                    REPO_URL,
                    "--commit",
                    COMMIT,
                    "--out",
                    out,
                    "--details-out",
                    details_out,
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stderr)
            with open(out, encoding="utf-8") as handle:
                doc = json.load(handle)
            self.assertEqual(doc["schemaVersion"], "0.1")
            with open(details_out, encoding="utf-8") as handle:
                details = json.load(handle)
            self.assertEqual(details["schemaVersion"], "0.1")
            self.assertEqual(len(details["units"]), 13)

    def test_committed_example_matches(self):
        example_path = os.path.join(ENGINE_DIR, "sample_app.discovery.json")
        with open(example_path, encoding="utf-8") as handle:
            example = json.load(handle)

        def strip(obj):
            obj = json.loads(json.dumps(obj))
            obj.pop("generatedAt", None)
            return obj

        self.assertEqual(strip(example), strip(self.doc))


if __name__ == "__main__":
    unittest.main()
