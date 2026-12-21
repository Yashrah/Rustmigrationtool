"""Discovery engine: analyse a Python repo into discovery.json plus details.

Usage:
    python3 engine/discover.py <repo_dir> [--repo-url URL] [--commit SHA]
                                [--out FILE] [--details-out FILE]

Prints the discovery document to stdout unless --out is given. The details
document is written only when --details-out is given. Exit 0 on success,
2 when repo_dir is not a directory.
"""

from __future__ import annotations

import argparse
import ast
import hashlib
import json
import os
import sys
from datetime import datetime, timezone
from typing import Dict, List, Optional, Set, Tuple

import analysis
import core
import hierarchy
import routes as routes_

SCHEMA_VERSION = "0.1"


def _build_unit(
    stmt: ast.AST, finfo: dict
) -> dict:
    """The details entry for one top-level function or class."""
    name = getattr(stmt, "name")
    members: List[dict] = []
    if isinstance(stmt, ast.ClassDef):
        for sub in stmt.body:
            if isinstance(sub, (ast.FunctionDef, ast.AsyncFunctionDef)):
                members.append(
                    {
                        "name": sub.name,
                        "startLine": sub.lineno,
                        "endLine": sub.end_lineno,
                        "signature": analysis.signature(sub, finfo["source"]),
                    }
                )
    text = analysis.source_text(finfo["source"], stmt)
    return {
        "id": core.unit_id(finfo["path"], name),
        "kind": "class" if isinstance(stmt, ast.ClassDef) else "function",
        "name": name,
        "file": finfo["path"],
        "startLine": stmt.lineno,
        "endLine": stmt.end_lineno,
        "lines": stmt.end_lineno - stmt.lineno + 1,
        "signature": analysis.signature(stmt, finfo["source"]),
        "doc": analysis.doc_first_line(stmt),
        "members": members,
        "dependsOn": [],
        "usedBy": 0,
        "imports": [],
        "effects": [],
        "raises": analysis.compute_raises(stmt),
        "hazards": [],
        "tests": [],
        "role": "other",
        "sha256": hashlib.sha256(text.encode("utf-8")).hexdigest(),
        "_node": stmt,
    }


def _test_coverage(
    finfo: dict,
    internal_modules: Set[str],
    units_index: Dict[Tuple[str, str], str],
) -> Dict[str, List[str]]:
    """Map unit ids to ``<test file>::<qualname>`` entries covering them."""
    coverage: Dict[str, List[str]] = {}
    tree: ast.Module = finfo["tree"]
    ns: Dict[str, core.Binding] = finfo["ns"]

    def scan(body: List[ast.stmt], prefix: str) -> None:
        for stmt in body:
            if isinstance(stmt, ast.ClassDef):
                scan(stmt.body, prefix + stmt.name + ".")
            elif isinstance(
                stmt, (ast.FunctionDef, ast.AsyncFunctionDef)
            ) and stmt.name.startswith("test"):
                func_ns = core.unit_namespace(stmt, "", ns)
                deps, _, _ = core.collect_references(
                    stmt, func_ns, finfo["imported"], internal_modules, ""
                )
                for mod, unit_name in deps:
                    unit_id = units_index.get((mod, unit_name))
                    if unit_id:
                        coverage.setdefault(unit_id, []).append(
                            f"{finfo['path']}::{prefix}{stmt.name}"
                        )

    scan(tree.body, "")
    return coverage


def analyze_repo(
    repo_dir: str,
    repo_url: Optional[str] = None,
    commit: Optional[str] = None,
) -> Tuple[dict, dict]:
    """Analyse repo_dir; return (discovery document, details document)."""
    generated = (
        datetime.now(timezone.utc).replace(microsecond=0).isoformat()
    ).replace("+00:00", "Z")
    source = {"repoUrl": repo_url, "commit": commit}

    files: List[dict] = []
    skipped: List[dict] = []
    for path in core.iter_python_files(repo_dir):
        rel = core.rel_posix(repo_dir, path)
        parts = tuple(rel.split("/"))
        try:
            with open(path, "r", encoding="utf-8") as handle:
                text = handle.read()
            tree = ast.parse(text, filename=rel)
        except (SyntaxError, ValueError, OSError) as exc:
            skipped.append(
                {"file": rel, "reason": f"{type(exc).__name__}: {exc}"}
            )
            continue
        is_test = core.is_test_file(parts)
        files.append(
            {
                "path": rel,
                "source": text,
                "tree": tree,
                "is_test": is_test,
                "is_migration": core.is_migration_file(parts),
                "module": (
                    "" if is_test else core.module_name(repo_dir, path)
                ),
            }
        )

    internal_modules = {f["module"] for f in files if not f["is_test"]}
    for finfo in files:
        package = core.package_of(finfo["module"])
        ns, imported = core.file_namespace(finfo["tree"], package)
        finfo["ns"] = ns
        finfo["imported"] = imported

    # Units and the (module, name) -> unit id index.
    units: List[dict] = []
    units_index: Dict[Tuple[str, str], str] = {}
    class_info: Dict[Tuple[str, str], Tuple[ast.ClassDef, dict]] = {}
    for finfo in files:
        if finfo["is_test"] or finfo["is_migration"]:
            continue
        for stmt in finfo["tree"].body:
            if isinstance(
                stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)
            ):
                unit = _build_unit(stmt, finfo)
                units.append(unit)
                units_index[(finfo["module"], stmt.name)] = unit["id"]
                if isinstance(stmt, ast.ClassDef):
                    class_info[(finfo["module"], stmt.name)] = (stmt, finfo)
    units.sort(key=lambda u: u["id"])

    routes: List[dict] = []
    for finfo in files:
        if finfo["is_test"] or finfo["is_migration"]:
            continue
        routes.extend(
            routes_.find_routes(finfo, internal_modules, units_index, class_info)
        )
    routes.sort(key=lambda r: (r["file"], r["line"]))

    # Per-unit details: deps, imports, effects, hazards.
    for finfo in files:
        if finfo["is_test"] or finfo["is_migration"]:
            continue
        package = core.package_of(finfo["module"])
        for unit in units:
            if unit["file"] != finfo["path"]:
                continue
            node = unit.pop("_node")
            ns = core.unit_namespace(node, package, finfo["ns"])
            imported = set(finfo["imported"])
            for sub in ast.walk(node):
                if isinstance(sub, (ast.Import, ast.ImportFrom)):
                    _, more = core._import_bindings(sub, package)
                    imported.update(more)
            deps, roots, _ = core.collect_references(
                node, ns, imported, internal_modules, finfo["module"]
            )
            unit["dependsOn"] = sorted(
                units_index[key]
                for key in deps
                if key in units_index
                and units_index[key] != unit["id"]
            )
            unit["imports"] = sorted(roots)
            unit["effects"] = analysis.compute_effects(
                node, ns, imported, internal_modules, finfo["module"]
            )
            unit["hazards"] = analysis.compute_hazards(node, ns)

    # usedBy counts.
    by_id = {unit["id"]: unit for unit in units}
    for unit in units:
        for dep in unit["dependsOn"]:
            by_id[dep]["usedBy"] += 1

    # Tests covering each unit.
    for finfo in files:
        if not finfo["is_test"]:
            continue
        for unit_id, entries in _test_coverage(
            finfo, internal_modules, units_index
        ).items():
            if unit_id in by_id:
                unit = by_id[unit_id]
                unit["tests"] = sorted(set(unit["tests"]) | set(entries))

    # Utils: module-name or pure-function rules.
    utils: List[dict] = []
    util_ids: Set[str] = set()
    for unit in units:
        stem = unit["file"].split("/")[-1][: -len(".py")]
        if stem in core.UTIL_STEMS:
            why = "module-name"
        elif (
            unit["kind"] == "function"
            and not unit["effects"]
            and unit["usedBy"] >= 1
        ):
            why = "pure-function"
        else:
            continue
        util_ids.add(unit["id"])
        utils.append(
            {
                "id": unit["id"],
                "file": unit["file"],
                "why": why,
                "usedBy": unit["usedBy"],
            }
        )
    utils.sort(key=lambda u: (-u["usedBy"], u["id"]))

    # Roles.
    finfo_by_path = {f["path"]: f for f in files}
    routed = {r["handlerId"] for r in routes if r.get("handlerId")}
    page_types = {
        r["handlerId"] for r in routes if r["kind"] == "page-type"
    }
    for unit in units:
        if unit["id"] in page_types:
            unit["role"] = "page-type"
        elif unit["id"] in routed:
            unit["role"] = "route-handler"
        else:
            # model: a base named Model or an attribute ending in .Model
            entry = class_info.get(
                (finfo_by_path[unit["file"]]["module"], unit["name"])
            )
            is_model = entry is not None and any(
                (core.dotted_name(base) or "").endswith("Model")
                for base in entry[0].bases
            )
            unit["role"] = (
                "model" if is_model else "util" if unit["id"] in util_ids
                else "other"
            )

    for finfo in files:
        finfo["module_node"] = hierarchy.module_node(finfo)
        # Keep signatures and docstrings in details. Planning needs the edges
        # and parity checks, which are not recoverable from usedBy counts.
        for node in finfo["module_node"]["children"]:
            unit = by_id[node["id"]]
            node["dependsOn"] = unit["dependsOn"]
            if unit["tests"]:
                node["tests"] = unit["tests"][:20]
            if unit["hazards"]:
                node["hazards"] = sorted({h["kind"] for h in unit["hazards"]})
    hierarchy_node = hierarchy.build(files)

    frameworks = {
        effect.split(":", 1)[1]
        for unit in units
        for effect in unit["effects"]
        if effect.startswith("framework:")
    }
    route_files = {r["file"] for r in routes}
    for finfo in files:
        if finfo["path"] in route_files:
            frameworks.update(
                imp.split(".")[0]
                for imp in finfo["imported"]
                if imp.split(".")[0] in core.FRAMEWORK_ROOTS
            )

    document = {
        "schemaVersion": SCHEMA_VERSION,
        "generatedAt": generated,
        "source": source,
        "summary": {
            "language": "python",
            "files": len(files),
            "lines": sum(len(f["source"].splitlines()) for f in files),
            "routes": len(routes),
            "utils": len(utils),
            "frameworks": sorted(frameworks),
        },
        "hierarchy": hierarchy_node,
        "routes": routes,
        "utils": utils,
        "skippedFiles": sorted(skipped, key=lambda s: s["file"]),
        "profile": None,
    }
    for unit in units:
        unit.pop("_node", None)
        unit["tests"] = unit["tests"][:20]
    details = {
        "schemaVersion": SCHEMA_VERSION,
        "generatedAt": generated,
        "source": source,
        "units": units,
    }
    return document, details


def main(argv: Optional[List[str]] = None) -> int:
    """CLI entry point."""
    parser = argparse.ArgumentParser(
        description="Analyse a Python repository into discovery.json."
    )
    parser.add_argument("repo_dir")
    parser.add_argument("--repo-url", default=None)
    parser.add_argument("--commit", default=None)
    parser.add_argument("--out", default=None)
    parser.add_argument("--details-out", default=None)
    args = parser.parse_args(argv)

    repo_dir = os.path.abspath(args.repo_dir)
    if not os.path.isdir(repo_dir):
        print(f"error: not a directory: {args.repo_dir}", file=sys.stderr)
        return 2

    document, details = analyze_repo(repo_dir, args.repo_url, args.commit)
    text = json.dumps(document, indent=2) + "\n"
    if args.out:
        with open(args.out, "w", encoding="utf-8") as handle:
            handle.write(text)
    else:
        sys.stdout.write(text)
    if args.details_out:
        with open(args.details_out, "w", encoding="utf-8") as handle:
            handle.write(json.dumps(details, indent=2) + "\n")
    summary = document["summary"]
    print(
        "discovery: {files} files, {routes} routes, {utils} utils".format(
            **summary
        ),
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
