"""Render the saved measurements as one self-contained HTML page.

Usage:
    python3 engine/report.py [--verify out/bench/verify.json]
        [--routes out/routes/routes.json] [--out out/report.html]

Reads the JSON printed by engine/verify.py and engine/route_profile.py and
writes a page with no external assets. Every number on the page is copied
from those files; nothing is computed except bar widths and unit changes
(KB to MB, ns to ms). A missing input leaves its section out.
"""

from __future__ import annotations

import argparse
import html
import json
import os
import sys
from typing import List, Optional

PACKAGE_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

CSS = """
:root { --bg:#f7f7f5; --card:#fff; --ink:#1c1d1f; --muted:#62666d; --line:#e2e2de;
  --py:#8a8f98; --rs:#b7410e; --ok:#1f7a4d; }
@media (prefers-color-scheme: dark) { :root { --bg:#141517; --card:#1d1f22; --ink:#ececec;
  --muted:#9aa0a8; --line:#303338; --py:#7d838c; --rs:#e8703a; --ok:#4fc38a; } }
* { box-sizing:border-box; }
body { margin:0; background:var(--bg); color:var(--ink);
  font:16px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI",Helvetica,Arial,sans-serif; }
main { max-width:1040px; margin:0 auto; padding:40px 24px 64px; }
h1 { font-size:30px; line-height:1.2; margin:0 0 6px; letter-spacing:-0.01em; }
h2 { font-size:20px; margin:44px 0 4px; }
p.sub { color:var(--muted); margin:0 0 20px; max-width:70ch; }
.cards { display:grid; grid-template-columns:repeat(auto-fit,minmax(220px,1fr)); gap:14px; }
.card { background:var(--card); border:1px solid var(--line); border-radius:10px; padding:18px 20px; }
.card .k { color:var(--muted); font-size:13px; text-transform:uppercase; letter-spacing:0.05em; }
.card .v { font-size:34px; font-weight:650; line-height:1.15; margin:6px 0 4px;
  font-variant-numeric:tabular-nums; }
.card .d { color:var(--muted); font-size:14px; }
.card.ok .v { color:var(--ok); } .card.rs .v { color:var(--rs); }
.pair { background:var(--card); border:1px solid var(--line); border-radius:10px;
  padding:18px 20px; margin-top:14px; }
.pair h3 { margin:0 0 12px; font-size:15px; }
.row { display:grid; grid-template-columns:90px 1fr 150px; gap:12px; align-items:center; margin:8px 0; }
.row .n { text-align:right; font-variant-numeric:tabular-nums; }
.track { height:18px; background:var(--bg); border-radius:4px; overflow:hidden; }
.bar { height:100%; min-width:2px; border-radius:4px; }
.bar.py { background:var(--py); } .bar.rs { background:var(--rs); }
.tablewrap { background:var(--card); border:1px solid var(--line); border-radius:10px; overflow-x:auto; }
table { width:100%; border-collapse:collapse; font-size:14px; }
th, td { padding:9px 14px; text-align:left; border-bottom:1px solid var(--line); white-space:nowrap; }
th { color:var(--muted); font-weight:600; font-size:12px; text-transform:uppercase; letter-spacing:0.05em; }
tr:last-child td { border-bottom:0; }
td.num, th.num { text-align:right; font-variant-numeric:tabular-nums; }
td.unit { color:var(--muted); font-family:ui-monospace,Menlo,monospace; font-size:12px;
  max-width:340px; overflow:hidden; text-overflow:ellipsis; }
td.route { font-family:ui-monospace,Menlo,monospace; font-size:13px; }
td .mini { display:inline-block; height:8px; background:var(--py); border-radius:2px;
  vertical-align:middle; margin-right:8px; min-width:2px; }
ul.notes { color:var(--muted); font-size:14px; padding-left:20px; max-width:80ch; }
ul.notes li { margin:4px 0; }
"""


def esc(value) -> str:
    return html.escape(str(value))


def num(value: float, digits: int = 0) -> str:
    return f"{value:,.{digits}f}"


def load(path: str) -> Optional[dict]:
    try:
        with open(path, "r", encoding="utf-8") as handle:
            data = json.load(handle)
    except (OSError, ValueError):
        return None
    return data if isinstance(data, dict) else None


def card(label: str, value: str, detail: str, kind: str = "") -> str:
    return (
        f'<div class="card {kind}"><div class="k">{esc(label)}</div>'
        f'<div class="v">{esc(value)}</div><div class="d">{esc(detail)}</div></div>'
    )


def pair(title: str, python_value: float, port_value: float, unit: str, digits: int) -> str:
    top = max(python_value, port_value) or 1.0
    rows = ""
    for label, kind, value in (("Python", "py", python_value), ("Rust", "rs", port_value)):
        rows += (
            f'<div class="row"><div>{label}</div><div class="track">'
            f'<div class="bar {kind}" style="width:{100.0 * value / top:.2f}%"></div></div>'
            f'<div class="n">{num(value, digits)} {esc(unit)}</div></div>'
        )
    return f'<div class="pair"><h3>{esc(title)}</h3>{rows}</div>'


def port_section(verify: dict) -> str:
    cases = verify["cases"]
    port = verify["port"]
    python = verify["python"]
    ratio = verify.get("measuredRatio") or {}
    passed = verify.get("passed") is True
    cards = [
        card(
            "Answers identical to Python",
            f"{num(cases['matched'])} / {num(cases['total'])}",
            "every case compared, no tolerance" if passed else "the port does not match",
            "ok" if passed else "",
        )
    ]
    if passed and ratio.get("pythonMedianOverPortMedian") is not None:
        cards.append(
            card(
                "Measured time ratio",
                f"{num(ratio['pythonMedianOverPortMedian'], 1)}x",
                "Python median loop time over Rust median, same machine",
                "rs",
            )
        )
    cards.append(
        card(
            "Time per call",
            f"{num(port['wallNsPerCall']['median'], 1)} ns",
            f"Rust; Python is {num(python['wallNsPerCall']['median'], 1)} ns",
        )
    )
    out = [
        "<h2>Rust port against the original Python</h2>",
        f'<p class="sub">{esc(verify["workload"])}. {num(cases["total"])} cases per run, '
        f'{python["runs"]} Python runs and {port["runs"]} Rust runs, one process, one thread.</p>',
        f'<div class="cards">{"".join(cards)}</div>',
    ]
    if passed:
        out.append(
            pair(
                f"Loop time for {num(cases['total'])} cases, median",
                python["wallMs"]["median"],
                port["wallMs"]["median"],
                "ms",
                1,
            )
        )
        if python.get("peakRssKb") and port.get("peakRssKb"):
            out.append(
                pair(
                    "Peak memory of the whole process",
                    python["peakRssKb"] / 1024.0,
                    port["peakRssKb"] / 1024.0,
                    "MB",
                    1,
                )
            )
    return "".join(out)


def routes_section(routes: dict, top: int) -> str:
    totals = routes["totals"]
    ok = [route for route in routes["routes"] if route["status"] == 200]
    shown = ok[:top]
    widest = max((route["cpuMs"]["median"] for route in shown), default=1.0) or 1.0
    rows: List[str] = []
    for route in shown:
        cpu = route["cpuMs"]["median"]
        rows.append(
            f'<tr><td class="route">{esc(route["pattern"])}</td>'
            f'<td class="num"><span class="mini" style="width:{90.0 * cpu / widest:.1f}px">'
            f"</span>{num(cpu, 1)}</td>"
            f'<td class="num">{num(route["wallMs"]["median"], 1)}</td>'
            f'<td class="num">{num(route["peakMemoryKb"])}</td>'
            f'<td class="num">{route["dbQueries"]}</td>'
            f'<td class="unit">{esc(route["unitId"] or "outside the repo or not a unit")}</td></tr>'
        )
    requests = shown[0]["requests"] if shown else 0
    cards = (
        card("Routes found at run time", num(totals["routes"]), "URL patterns Django resolves")
        + card(
            "Routes measured",
            num(totals["measured"]),
            f"{num(len(ok))} returned 200; GET without URL parameters",
        )
        + card(
            "Routes skipped",
            num(totals["skipped"]),
            f"{num(totals['skippedByReason'].get('needs URL parameters', 0))} need URL parameters",
        )
    )
    return (
        "<h2>What each route costs in the original Python</h2>"
        f'<p class="sub">Discovery starts the cloned backend and requests each route. '
        f"{requests} timed requests per route, through Django's test client against the "
        "project's test database. No Rust is measured here.</p>"
        f'<div class="cards">{cards}</div>'
        f'<h2 style="font-size:16px;margin-top:24px">The {len(shown)} routes with the highest CPU time</h2>'
        '<div class="tablewrap"><table><thead><tr><th>Route</th><th class="num">CPU ms</th>'
        '<th class="num">Wall ms</th><th class="num">Peak memory KB</th>'
        '<th class="num">DB queries</th><th>Discovery unit</th></tr></thead>'
        f'<tbody>{"".join(rows)}</tbody></table></div>'
    )


def render(verify: Optional[dict], routes: Optional[dict], top: int = 12) -> str:
    sections: List[str] = []
    notes: List[str] = []
    machine = None
    if verify:
        sections.append(port_section(verify))
        machine = verify.get("machine")
        notes += [
            "The Rust comparison is a benchmark we wrote: it runs this code in isolation, "
            "not a whole Wagtail request.",
            "Rust loop times are reported by the Rust binary about itself; Python loop "
            "times come from engine/bench.py. Both time only the loop.",
            "Peak memory is for the whole process with every case loaded, so it mostly "
            "reflects how each runtime stores the data and, for Python, the interpreter "
            "and imports. It is not the memory of the calculation alone.",
        ]
        notes += [n for n in verify.get("notes", []) if "under 1%" in n or "% of" in n]
    if routes:
        sections.append(routes_section(routes, top))
        machine = machine or routes.get("machine")
        notes += [
            "Route times are per request on a small test data set, with no web server "
            "or socket. They are CPU time and Python memory, not a utilisation percentage.",
        ]
    if not sections:
        sections.append('<p class="sub">No measurement files were found.</p>')
    measured = ", ".join(
        f"{name} {data['measuredAt']}"
        for name, data in (("port comparison", verify), ("routes", routes))
        if data
    )
    footer = "".join(f"<li>{esc(note)}</li>" for note in notes)
    return (
        '<!doctype html><html lang="en"><head><meta charset="utf-8">'
        '<meta name="viewport" content="width=device-width, initial-scale=1">'
        f"<title>Python to Rust migration: measured results</title><style>{CSS}</style></head>"
        "<body><main><h1>Python to Rust migration: measured results</h1>"
        f'<p class="sub">Wagtail. {esc(machine or "")}. Measured: {esc(measured)}.</p>'
        f'{"".join(sections)}'
        f'<h2>How to read these numbers</h2><ul class="notes">{footer}</ul>'
        "</main></body></html>\n"
    )


def main(argv: Optional[List[str]] = None) -> int:
    """CLI entry point."""
    parser = argparse.ArgumentParser(description="Render saved measurements as HTML.")
    parser.add_argument("--verify", default=os.path.join(PACKAGE_DIR, "out", "bench", "verify.json"))
    parser.add_argument("--routes", default=os.path.join(PACKAGE_DIR, "out", "routes", "routes.json"))
    parser.add_argument("--out", default=os.path.join(PACKAGE_DIR, "out", "report.html"))
    parser.add_argument("--top", type=int, default=12)
    args = parser.parse_args(argv)
    page = render(load(args.verify), load(args.routes), args.top)
    os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
    with open(args.out, "w", encoding="utf-8") as handle:
        handle.write(page)
    print(json.dumps({"out": os.path.abspath(args.out), "bytes": len(page.encode("utf-8"))}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
