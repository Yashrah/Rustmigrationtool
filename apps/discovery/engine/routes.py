"""Route extraction: Django urlpatterns, decorator endpoints, Wagtail pages."""

from __future__ import annotations

import ast
from typing import Dict, List, Optional, Set, Tuple

import analysis
import core

def _leads_to_page(
    cls: ast.ClassDef,
    finfo: dict,
    internal_modules: Set[str],
    class_info: Dict[Tuple[str, str], Tuple[ast.ClassDef, dict]],
    visiting: Set[Tuple[str, str]],
) -> bool:
    """True when any base, following in-repo inheritance, is named Page."""
    ns: Dict[str, core.Binding] = finfo["ns"]
    for base in cls.bases:
        name = core.dotted_name(base)
        if name is None:
            continue
        if name.split(".")[-1] in core.PAGE_BASE_NAMES:
            return True
        _, resolved, binding = core.resolve_chain(base, ns)
        candidates: List[Tuple[str, str]] = []
        if binding is not None and binding.kind == "unit":
            candidates.append((finfo["module"], binding.unit_name))
        for path in resolved:
            target = core.internal_target(path, internal_modules)
            if target is not None and target[1]:
                candidates.append((target[0], target[1].split(".")[0]))
        for key in candidates:
            if key in visiting or key not in class_info:
                continue
            visiting.add(key)
            node, node_finfo = class_info[key]
            if _leads_to_page(
                node, node_finfo, internal_modules, class_info, visiting
            ):
                return True
    return False


def _class_extras(cls: ast.ClassDef) -> Tuple[Optional[str], List[str]]:
    """template value and StreamField/RichTextField attribute names."""
    template: Optional[str] = None
    fields: List[str] = []
    for stmt in cls.body:
        if not isinstance(stmt, ast.Assign):
            continue
        for target in stmt.targets:
            if not isinstance(target, ast.Name):
                continue
            if target.id == "template" and isinstance(
                stmt.value, ast.Constant
            ):
                if isinstance(stmt.value.value, str):
                    template = stmt.value.value
            if isinstance(stmt.value, ast.Call):
                called = core.dotted_name(stmt.value.func)
                if called and called.split(".")[-1] in core.RICH_FIELD_CALLS:
                    fields.append(target.id)
    return template, sorted(fields)


def find_routes(
    finfo: dict,
    internal_modules: Set[str],
    units_index: Dict[Tuple[str, str], str],
    class_info: Dict[Tuple[str, str], Tuple[ast.ClassDef, dict]],
) -> List[dict]:
    """Django/Flask-style/Wagtail routes declared in one file."""
    tree: ast.Module = finfo["tree"]
    ns: Dict[str, core.Binding] = finfo["ns"]
    source: str = finfo["source"]
    module: str = finfo["module"]
    routes: List[dict] = []

    def resolve_unit(expr: ast.AST) -> Optional[str]:
        _, resolved, binding = core.resolve_chain(expr, ns)
        if binding is not None and binding.kind == "unit":
            return units_index.get((module, binding.unit_name))
        for path in resolved:
            target = core.internal_target(path, internal_modules)
            if target is not None:
                mod, rest = target
                if rest:
                    found = units_index.get((mod, rest.split(".")[0]))
                    if found:
                        return found
        return None

    # Django-style urlpatterns.
    elements: List[ast.expr] = []
    for sub in ast.walk(tree):
        if isinstance(sub, ast.Assign):
            if any(
                isinstance(t, ast.Name) and t.id == "urlpatterns"
                for t in sub.targets
            ):
                if isinstance(sub.value, (ast.List, ast.Tuple)):
                    elements.extend(sub.value.elts)
        elif isinstance(sub, ast.AugAssign):
            if (
                isinstance(sub.target, ast.Name)
                and sub.target.id == "urlpatterns"
                and isinstance(sub.value, (ast.List, ast.Tuple))
            ):
                elements.extend(sub.value.elts)
        elif isinstance(sub, ast.Expr) and isinstance(sub.value, ast.Call):
            func = sub.value.func
            if (
                isinstance(func, ast.Attribute)
                and isinstance(func.value, ast.Name)
                and func.value.id == "urlpatterns"
            ):
                if func.attr == "append" and sub.value.args:
                    elements.append(sub.value.args[0])
                elif (
                    func.attr == "extend"
                    and sub.value.args
                    and isinstance(sub.value.args[0], (ast.List, ast.Tuple))
                ):
                    elements.extend(sub.value.args[0].elts)
    for elt in elements:
        if not isinstance(elt, ast.Call):
            continue
        called = core.dotted_name(elt.func)
        if not called or called.split(".")[-1] not in core.URL_FUNCTIONS:
            continue
        pattern: Optional[str] = None
        if elt.args:
            first = elt.args[0]
            if isinstance(first, ast.Constant) and isinstance(
                first.value, str
            ):
                pattern = first.value
            else:
                pattern = analysis.source_text(source, first)
        name: Optional[str] = None
        for kw in elt.keywords:
            if (
                kw.arg == "name"
                and isinstance(kw.value, ast.Constant)
                and isinstance(kw.value.value, str)
            ):
                name = kw.value.value
        route = {
            "framework": "django",
            "kind": "url",
            "pattern": pattern,
            "methods": None,
            "name": name,
            "handler": None,
            "handlerId": None,
            "file": finfo["path"],
            "line": elt.lineno,
        }
        if len(elt.args) > 1:
            target = elt.args[1]
            if (
                isinstance(target, ast.Call)
                and (core.dotted_name(target.func) or "").split(".")[-1]
                == "include"
            ):
                route["kind"] = "include"
                if target.args:
                    route["handler"] = analysis.source_text(
                        source, target.args[0]
                    )
            else:
                route["handler"] = analysis.source_text(source, target)
                route["handlerId"] = resolve_unit(target)
        routes.append(route)

    # Flask/FastAPI-style decorated endpoints.
    file_roots = {
        imp.split(".")[0] for imp in finfo["imported"]
    } & core.FRAMEWORK_ROOTS
    framework = next(
        (fw for fw in core.ROUTE_FRAMEWORKS if fw in file_roots), "flask"
    )
    for stmt in tree.body:
        if not isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
            continue
        for decorator in stmt.decorator_list:
            if not (
                isinstance(decorator, ast.Call)
                and isinstance(decorator.func, ast.Attribute)
            ):
                continue
            attr = decorator.func.attr
            if attr not in core.ROUTE_ATTRS:
                continue
            if not decorator.args or not (
                isinstance(decorator.args[0], ast.Constant)
                and isinstance(decorator.args[0].value, str)
            ):
                continue
            methods: List[str]
            if attr == "route":
                methods = ["GET"]
                for kw in decorator.keywords:
                    if kw.arg == "methods" and isinstance(
                        kw.value, (ast.List, ast.Tuple)
                    ):
                        methods = [
                            str(e.value)
                            for e in kw.value.elts
                            if isinstance(e, ast.Constant)
                        ]
            else:
                methods = [attr.upper()]
            routes.append(
                {
                    "framework": framework,
                    "kind": "endpoint",
                    "pattern": decorator.args[0].value,
                    "methods": methods,
                    "name": None,
                    "handler": stmt.name,
                    "handlerId": core.unit_id(finfo["path"], stmt.name),
                    "file": finfo["path"],
                    "line": decorator.lineno,
                }
            )

    # Wagtail page types: classes whose bases lead to Page.
    for stmt in tree.body:
        if not isinstance(stmt, ast.ClassDef):
            continue
        if not _leads_to_page(
            stmt, finfo, internal_modules, class_info, set()
        ):
            continue
        template, fields = _class_extras(stmt)
        routes.append(
            {
                "framework": "wagtail",
                "kind": "page-type",
                "pattern": None,
                "methods": None,
                "name": None,
                "handler": stmt.name,
                "handlerId": core.unit_id(finfo["path"], stmt.name),
                "file": finfo["path"],
                "line": stmt.lineno,
                "template": template,
                "fields": fields,
            }
        )
    return routes
