import json
import runpy
import unittest
from pathlib import Path

example = Path(__file__).resolve().parent.parent / "examples" / "wagtail-routing"
route = runpy.run_path(str(example / "baseline.py"))["route"]


class RoutingBaselineTests(unittest.TestCase):
    def test_seed_cases(self):
        cases = json.loads((example / "cases.json").read_text(encoding="utf-8"))
        expected = [(200, 1), (404, None), (200, 3), (404, None),
                    (404, None), (200, 5), (200, 3), (200, 2)]
        actual = [route(case["tree"], case["path"]) for case in cases]
        self.assertEqual([(item["status"], item["page_id"]) for item in actual], expected)


if __name__ == "__main__":
    unittest.main()
