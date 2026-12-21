"""Measure what each route of a cloned Django backend costs in Python.

Usage:
    <python> engine/route_profile.py <repo_dir> <discovery.details.json>
        --settings MODULE [--fixture NAME ...] [--requests N] [--no-login]

The repo's Django project is started in this process with its own settings
and a test database (created once, outside every measurement), optionally
loaded with fixtures and logged in as a superuser. Every URL pattern the
running project resolves is listed; each one that needs no URL parameter is
requested with GET through django.test.Client, which calls the full
middleware and view stack without a network socket.

Per route: one warm-up request, then N timed requests (wall and CPU time),
then one request under tracemalloc and a query counter. The view is mapped
to a discovery unit id by file and line.

Prints one JSON object to stdout. <python> must be able to import the repo
and Django; this script is standard library only. Exit 0 on success, 2 on
bad arguments, 1 when the project cannot be started.
"""

from __future__ import annotations

import argparse
import inspect
import json
import os
import platform
import statistics
import sys
import time
import tracemalloc
from datetime import datetime, timezone
from typing import Any, Dict, List, Optional, Tuple

ENGINE_DIR = os.path.dirname(os.path.abspath(__file__))
if ENGINE_DIR not in sys.path:
    sys.path.insert(0, ENGINE_DIR)

import importlib.util  # noqa: E402

import bench  # noqa: E402

# engine/profile.py shares its name with a standard library module, so it is
# loaded under another name.
_spec = importlib.util.spec_from_file_location(
    "discovery_profile", os.path.join(ENGINE_DIR, "profile.py")
)
_profile = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(_profile)
UnitIndex = _profile.UnitIndex

SIMPLE_REGEX_CHARS = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_/")
# A GET to these ends the session or changes state in common Django projects.
UNSAFE_WORDS = ("logout", "delete", "unpublish", "revert")


def _ms(seconds: float) -> float:
    return round(seconds * 1000.0, 3)


def literal_path(pattern: Any) -> Tuple[Optional[str], Optional[str]]:
    """(text, None) for a Django pattern that matches one fixed string, or
    (None, reason) when it needs parameters."""
    if getattr(pattern, "converters", None):
        return None, "needs URL parameters"
    regex = getattr(pattern, "regex", None)
    if regex is not None and regex.groups:
        return None, "needs URL parameters"
    text = str(pattern)
    if type(pattern).__name__ == "RegexPattern":
        text = text[1:] if text.startswith("^") else text
        text = text[:-1] if text.endswith("$") else text
        if set(text) - SIMPLE_REGEX_CHARS:
            return None, "regular expression pattern"
    return text, None


def collect_routes(patterns: List[Any], prefix: str = "") -> List[dict]:
    """Flatten a Django URL configuration into one entry per URL pattern."""
    routes: List[dict] = []
    for entry in patterns:
        text, reason = literal_path(entry.pattern)
        shown = prefix + (text if text is not None else str(entry.pattern))
        if hasattr(entry, "url_patterns"):
            if text is None:
                # Everything under a parameterised include needs parameters.
                for route in collect_routes(entry.url_patterns, shown):
                    route["path"] = None
                    route["skip"] = route["skip"] or reason
                    routes.append(route)
            else:
                routes.extend(collect_routes(entry.url_patterns, shown))
            continue
        routes.append(
            {
                "pattern": "/" + shown,
                "path": None if text is None else "/" + shown,
                "name": getattr(entry, "name", None),
                "callback": entry.callback,
                "skip": reason,
            }
        )
    return routes


def view_location(callback: Any) -> Tuple[Optional[str], Optional[int], str]:
    """(file, line, dotted name) of the view behind a URL callback."""
    view = getattr(callback, "view_class", None) or callback
    view = inspect.unwrap(view) if callable(view) else view
    if not (inspect.isclass(view) or inspect.isfunction(view)):
        view = type(view)
    name = f"{getattr(view, '__module__', '?')}.{getattr(view, '__qualname__', '?')}"
    try:
        return inspect.getsourcefile(view), inspect.getsourcelines(view)[1], name
    except (OSError, TypeError):
        return None, None, name


def start_project(repo_dir: str, settings: str, fixtures: List[str], login: bool):
    """Set up Django, its test database and a client; returns (client, teardown)."""
    sys.path.insert(0, repo_dir)
    os.chdir(repo_dir)
    os.environ["DJANGO_SETTINGS_MODULE"] = settings
    import django
    from django.conf import settings as django_settings
    from django.core.management import call_command
    from django.test import Client
    from django.test.utils import get_runner

    django.setup()
    runner = get_runner(django_settings)(verbosity=0, interactive=False)
    runner.setup_test_environment()
    databases = runner.setup_databases()
    for fixture in fixtures:
        call_command("loaddata", fixture, verbosity=0)

    client = Client(raise_request_exception=False)
    user = None
    if login:
        from django.contrib.auth import get_user_model

        model = get_user_model()
        user = model._default_manager.filter(is_superuser=True).first()
        if user is None:
            fields = {model.USERNAME_FIELD: "route-profile@example.com"}
            if model.USERNAME_FIELD != "email" and hasattr(model, "email"):
                fields["email"] = "route-profile@example.com"
            user = model._default_manager.create_superuser(password="x", **fields)

    def teardown() -> None:
        runner.teardown_databases(databases)
        runner.teardown_test_environment()

    return client, user, teardown


def _get(client: Any, path: str) -> Tuple[int, int]:
    response = client.get(path)
    if getattr(response, "streaming", False):
        size = sum(len(chunk) for chunk in response.streaming_content)
    else:
        size = len(response.content)
    return response.status_code, size


def measure_route(client: Any, user: Any, path: str, requests: int) -> dict:
    """Time GET `path`; raises whatever the warm-up request raises."""
    from django.db import connection
    from django.test.utils import CaptureQueriesContext

    if user is not None:
        client.force_login(user)
    status, size = _get(client, path)  # warm-up, not measured

    walls: List[float] = []
    cpus: List[float] = []
    for _ in range(requests):
        cpu = time.process_time()
        wall = time.perf_counter()
        _get(client, path)
        walls.append(time.perf_counter() - wall)
        cpus.append(time.process_time() - cpu)

    with CaptureQueriesContext(connection) as queries:
        tracemalloc.start()
        try:
            base = tracemalloc.get_traced_memory()[0]
            tracemalloc.reset_peak()
            _get(client, path)
            peak = tracemalloc.get_traced_memory()[1] - base
        finally:
            tracemalloc.stop()
    return {
        "status": status,
        "requests": requests,
        "wallMs": {"median": _ms(statistics.median(walls)), "min": _ms(min(walls))},
        "cpuMs": {"median": _ms(statistics.median(cpus)), "min": _ms(min(cpus))},
        "peakMemoryKb": round(max(peak, 0) / 1024.0, 1),
        "dbQueries": len(queries),
        "responseBytes": size,
    }


def profile_routes(
    repo_dir: str,
    units: List[dict],
    settings: str,
    fixtures: List[str],
    requests: int,
    login: bool = True,
) -> dict:
    index = UnitIndex(repo_dir, units)
    client, user, teardown = start_project(repo_dir, settings, fixtures, login)
    measured: List[dict] = []
    skipped: Dict[str, int] = {}
    skipped_routes: List[dict] = []
    seen_paths = set()
    try:
        from django.urls import get_resolver

        for route in collect_routes(get_resolver().url_patterns):
            file, line, view = view_location(route.pop("callback"))
            rel = index.rel_path(file) if file else None
            route["view"] = view
            route["file"] = rel
            route["unitId"] = index.unit_at(rel, line) if rel and line else None
            reason = route.pop("skip")
            path = route.pop("path")
            if reason is None and any(word in path.lower() for word in UNSAFE_WORDS):
                reason = "GET may change state"
            if reason is None and path in seen_paths:
                # Django answers a path with the first pattern that matches it.
                reason = "same path as an earlier route"
            if reason is None:
                seen_paths.add(path)
                try:
                    route.update(measure_route(client, user, path, requests))
                except Exception as exc:  # noqa: BLE001 - a view may raise anything
                    reason = f"raised {type(exc).__name__}"
            if reason is None:
                measured.append(route)
            else:
                skipped[reason] = skipped.get(reason, 0) + 1
                skipped_routes.append({**route, "reason": reason})
    finally:
        teardown()

    measured.sort(key=lambda r: (-r["cpuMs"]["median"], r["pattern"]))
    statuses: Dict[str, int] = {}
    for route in measured:
        key = str(route["status"])
        statuses[key] = statuses.get(key, 0) + 1
    return {
        "workload": f"GET each parameter-free route of {settings}, "
        f"{requests} timed requests per route, through django.test.Client",
        "python": f"{platform.python_implementation()} {platform.python_version()}",
        "machine": bench._machine(),
        "measuredAt": datetime.now(timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z"),
        "totals": {
            "routes": len(measured) + len(skipped_routes),
            "measured": len(measured),
            "skipped": len(skipped_routes),
            "skippedByReason": skipped,
            "measuredByStatus": statuses,
        },
        "routes": measured,
        "skippedRoutes": skipped_routes,
        "notes": [
            "Routes are the URL patterns Django resolves at run time for the "
            "given settings, which can differ from the static list in "
            "discovery.json. Sorted by median CPU time, highest first.",
            f"Each measured route got 1 warm-up GET, then {requests} timed GETs "
            "in one process and one thread: wallMs from time.perf_counter(), "
            "cpuMs from time.process_time(). These are times per request, not "
            "a CPU utilisation percentage.",
            "Requests go through django.test.Client: the full middleware, view "
            "and template stack runs, but there is no web server or socket.",
            "peakMemoryKb is the peak of Python allocations (tracemalloc) "
            "during one extra request, above the level before it. dbQueries is "
            "the number of SQL queries in that same request.",
            "The database is the test database created from the project's "
            "migrations"
            + (f" with fixtures {', '.join(fixtures)}" if fixtures else "")
            + ", so times reflect a small data set."
            + (" Requests are logged in as a superuser." if login else ""),
            "A status other than 200 (a redirect, 403, 404 or 405) means the "
            "time is for that response, not for the route's normal work.",
            "Only GET without URL parameters is measured. skippedRoutes lists "
            "the rest with the reason. Nothing here measures or estimates Rust.",
            "unitId is the discovery unit whose file and line range contain "
            "the view; null when the view is outside the repo or not a unit.",
        ],
    }


def main(argv: Optional[List[str]] = None) -> int:
    """CLI entry point."""
    parser = argparse.ArgumentParser(
        description="Measure the cost of each route of a cloned Django backend."
    )
    parser.add_argument("repo_dir")
    parser.add_argument("details", help="discovery.details.json for the repo")
    parser.add_argument("--settings", required=True, help="Django settings module")
    parser.add_argument("--fixture", action="append", default=[])
    parser.add_argument("--requests", type=int, default=20)
    parser.add_argument("--no-login", action="store_true")
    args = parser.parse_args(argv)

    repo_dir = os.path.abspath(args.repo_dir)
    if not os.path.isdir(repo_dir):
        print(f"error: not a directory: {args.repo_dir}", file=sys.stderr)
        return 2
    if args.requests < 1:
        print("error: --requests must be >= 1", file=sys.stderr)
        return 2
    try:
        with open(args.details, "r", encoding="utf-8") as handle:
            units = json.load(handle)["units"]
    except (OSError, ValueError, KeyError, TypeError) as exc:
        print(f"error: cannot read units from {args.details}: {exc}", file=sys.stderr)
        return 2
    try:
        document = profile_routes(
            repo_dir, units, args.settings, args.fixture, args.requests, not args.no_login
        )
    except Exception as exc:  # noqa: BLE001 - project start-up can fail in any way
        print(f"error: {type(exc).__name__}: {exc}", file=sys.stderr)
        return 1
    sys.stdout.write(json.dumps(document, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
