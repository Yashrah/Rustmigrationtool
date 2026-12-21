"""Hierarchy tree building for the discovery document."""

from __future__ import annotations

import ast
from typing import Dict, List

import core


def build(files: List[dict]) -> dict:
    """The dir/module/class/function tree over all parsed files."""
    dirs: Dict[str, dict] = {
        "": {"name": ".", "path": "", "dirs": {}, "modules": []}
    }
    for finfo in files:
        parts = finfo["path"].split("/")[:-1]
        path = ""
        for part in parts:
            parent = path
            path = f"{path}/{part}" if path else part
            if path not in dirs:
                dirs[path] = {
                    "name": part,
                    "path": path,
                    "dirs": {},
                    "modules": [],
                }
            dirs[parent]["dirs"][part] = dirs[path]
        dirs[path]["modules"].append(finfo["module_node"])

    def build(path: str) -> dict:
        entry = dirs[path]
        children = [
            build(entry["dirs"][name]["path"])
            for name in sorted(entry["dirs"])
        ] + sorted(entry["modules"], key=lambda m: m["name"])
        return {
            "name": entry["name"],
            "path": entry["path"],
            "kind": "dir",
            "lines": sum(child["lines"] for child in children),
            "children": children,
        }

    return build("")


def module_node(finfo: dict) -> dict:
    """Hierarchy node for one parsed file."""
    node = {
        "name": finfo["path"].split("/")[-1],
        "path": finfo["path"],
        "kind": "module",
        "lines": len(finfo["source"].splitlines()),
        "children": [],
    }
    if finfo["is_test"]:
        node["role"] = "test"
        return node
    if finfo["is_migration"]:
        node["role"] = "migration"
        return node
    children = []
    for stmt in finfo["tree"].body:
        if isinstance(stmt, ast.ClassDef):
            methods = [
                {
                    "name": m.name,
                    "path": finfo["path"],
                    "kind": "method",
                    "lines": m.end_lineno - m.lineno + 1,
                    "children": [],
                    "startLine": m.lineno,
                    "endLine": m.end_lineno,
                }
                for m in stmt.body
                if isinstance(m, (ast.FunctionDef, ast.AsyncFunctionDef))
            ]
            children.append(
                {
                    "name": stmt.name,
                    "path": finfo["path"],
                    "kind": "class",
                    "lines": stmt.end_lineno - stmt.lineno + 1,
                    "children": methods,
                    "id": core.unit_id(finfo["path"], stmt.name),
                    "startLine": stmt.lineno,
                    "endLine": stmt.end_lineno,
                }
            )
        elif isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
            children.append(
                {
                    "name": stmt.name,
                    "path": finfo["path"],
                    "kind": "function",
                    "lines": stmt.end_lineno - stmt.lineno + 1,
                    "children": [],
                    "id": core.unit_id(finfo["path"], stmt.name),
                    "startLine": stmt.lineno,
                    "endLine": stmt.end_lineno,
                }
            )
    children.sort(key=lambda c: c["startLine"])
    node["children"] = children
    return node
