"""Tests for route profiling. Django is not required: URL patterns are
stand-ins with the attributes route_profile reads."""

import json
import os
import re
import subprocess
import sys
import tempfile
import unittest

import route_profile

ENGINE_DIR = os.path.dirname(os.path.abspath(__file__))
WAGTAIL = "/tmp/wagtail-profile/wagtail"
WAGTAIL_PYTHON = "/tmp/wagtail-profile/venv/bin/python"
WAGTAIL_DETAILS = "/tmp/wagtail-profile/discovery.details.json"


class RoutePattern:
    def __init__(self, text, converters=None):
        self.text = text
        self.converters = converters or {}

    def __str__(self):
        return self.text


class RegexPattern:
    def __init__(self, text):
        self.text = text
        self.regex = re.compile(text)

    def __str__(self):
        return self.text


class Entry:
    def __init__(self, pattern, callback=None, name=None, children=None):
        self.pattern = pattern
        self.callback = callback
        self.name = name
        if children is not None:
            self.url_patterns = children


def sample_view(request):
    return None


class SampleClassView:
    pass


class LiteralPathTest(unittest.TestCase):
    def test_plain_route(self):
        self.assertEqual(
            route_profile.literal_path(RoutePattern("pages/")), ("pages/", None)
        )

    def test_route_with_converter(self):
        pattern = RoutePattern("pages/<int:pk>/", {"pk": object()})
        self.assertEqual(
            route_profile.literal_path(pattern), (None, "needs URL parameters")
        )

    def test_regex_without_groups(self):
        self.assertEqual(
            route_profile.literal_path(RegexPattern(r"^search/$")), ("search/", None)
        )

    def test_regex_with_group(self):
        self.assertEqual(
            route_profile.literal_path(RegexPattern(r"^(\d+)/$")),
            (None, "needs URL parameters"),
        )

    def test_regex_with_other_syntax(self):
        self.assertEqual(
            route_profile.literal_path(RegexPattern(r"^favicon\.ico$")),
            (None, "regular expression pattern"),
        )


class CollectRoutesTest(unittest.TestCase):
    def test_includes_are_flattened_with_their_prefix(self):
        routes = route_profile.collect_routes(
            [
                Entry(RoutePattern(""), sample_view, "home"),
                Entry(
                    RoutePattern("admin/"),
                    children=[
                        Entry(RoutePattern("pages/"), sample_view, "pages"),
                        Entry(
                            RoutePattern("pages/<int:pk>/", {"pk": object()}),
                            sample_view,
                        ),
                    ],
                ),
            ]
        )
        self.assertEqual(
            [(r["pattern"], r["path"], r["skip"]) for r in routes],
            [
                ("/", "/", None),
                ("/admin/pages/", "/admin/pages/", None),
                ("/admin/pages/<int:pk>/", None, "needs URL parameters"),
            ],
        )
        self.assertEqual(routes[0]["name"], "home")
        self.assertIsNone(routes[2]["name"])

    def test_routes_under_a_parameterised_include_are_skipped(self):
        routes = route_profile.collect_routes(
            [
                Entry(
                    RoutePattern("<slug:site>/", {"site": object()}),
                    children=[Entry(RoutePattern("about/"), sample_view)],
                )
            ]
        )
        self.assertEqual(len(routes), 1)
        self.assertIsNone(routes[0]["path"])
        self.assertEqual(routes[0]["skip"], "needs URL parameters")
        self.assertEqual(routes[0]["pattern"], "/<slug:site>/about/")


class ViewLocationTest(unittest.TestCase):
    def test_function_view(self):
        file, line, name = route_profile.view_location(sample_view)
        self.assertEqual(os.path.realpath(file), os.path.realpath(__file__))
        self.assertEqual(line, sample_view.__code__.co_firstlineno)
        self.assertTrue(name.endswith(".sample_view"))

    def test_class_based_view_uses_view_class(self):
        def callback(request):
            return None

        callback.view_class = SampleClassView
        file, line, name = route_profile.view_location(callback)
        self.assertEqual(os.path.realpath(file), os.path.realpath(__file__))
        self.assertTrue(name.endswith(".SampleClassView"))

    def test_view_without_source(self):
        file, line, name = route_profile.view_location(len)
        self.assertIsNone(file)
        self.assertIsNone(line)


class CliTest(unittest.TestCase):
    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, os.path.join(ENGINE_DIR, "route_profile.py"), *args],
            capture_output=True,
            text=True,
        )

    def test_missing_repo_is_a_usage_error(self):
        result = self.run_cli("/no/such/dir", "x.json", "--settings", "s")
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, "")

    def test_unreadable_details_is_a_usage_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = self.run_cli(tmp, os.path.join(tmp, "x.json"), "--settings", "s")
        self.assertEqual(result.returncode, 2)

    def test_project_that_cannot_start_exits_1(self):
        with tempfile.TemporaryDirectory() as tmp:
            details = os.path.join(tmp, "d.json")
            with open(details, "w", encoding="utf-8") as handle:
                json.dump({"units": []}, handle)
            result = self.run_cli(tmp, details, "--settings", "no_such_settings")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, "")

    @unittest.skipUnless(
        os.path.exists(WAGTAIL_PYTHON) and os.path.exists(WAGTAIL_DETAILS),
        "needs the Wagtail clone and virtualenv in /tmp/wagtail-profile",
    )
    def test_wagtail_headless_project(self):
        result = subprocess.run(
            [
                WAGTAIL_PYTHON,
                os.path.join(ENGINE_DIR, "route_profile.py"),
                WAGTAIL,
                WAGTAIL_DETAILS,
                "--settings",
                "wagtail.test.settings",
                "--requests",
                "1",
                "--no-login",
            ],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-500:])
        document = json.loads(result.stdout)
        totals = document["totals"]
        self.assertEqual(totals["routes"], totals["measured"] + totals["skipped"])
        self.assertGreater(totals["measured"], 0)
        cpu = [route["cpuMs"]["median"] for route in document["routes"]]
        self.assertEqual(cpu, sorted(cpu, reverse=True))


if __name__ == "__main__":
    unittest.main()
