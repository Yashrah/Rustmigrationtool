"""Static analysis helpers for the discovery engine.

Stdlib-only parsing of Python source files into the pieces the discovery
document needs: file classification, module names, namespaces, unit analysis
(effects, hazards, raises), route extraction and the hierarchy tree.
"""

from __future__ import annotations

import ast
import os
from dataclasses import dataclass, field
from typing import Dict, Iterator, List, Optional, Set, Tuple

SKIP_DIRS = frozenset(
    {
        ".git",
        ".hg",
        "node_modules",
        ".venv",
        "venv",
        "env",
        "__pycache__",
        "build",
        "dist",
        ".tox",
        ".mypy_cache",
        ".pytest_cache",
        "site-packages",
    }
)
TEST_DIR_NAMES = frozenset({"tests", "test"})
TEST_FILE_NAMES = frozenset({"tests.py", "conftest.py"})
UTIL_STEMS = frozenset(
    {"utils", "util", "helpers", "helper", "coreutils", "common", "tools"}
)

FRAMEWORK_ROOTS = frozenset(
    {
        "django",
        "wagtail",
        "flask",
        "fastapi",
        "starlette",
        "rest_framework",
        "celery",
        "sqlalchemy",
        "modelcluster",
        "treebeard",
        "taggit",
    }
)
OUTPUT_MODULES = frozenset({"logging", "warnings"})
FILESYSTEM_MODULES = frozenset({"os", "pathlib", "shutil", "tempfile", "glob"})
NETWORK_MODULES = frozenset(
    {
        "socket",
        "http",
        "requests",
        "httpx",
        "aiohttp",
        "ftplib",
        "smtplib",
        "ssl",
        "websockets",
        "grpc",
        "boto3",
        "botocore",
        "urllib.request",
    }
)
PROCESS_MODULES = frozenset(
    {
        "subprocess",
        "multiprocessing",
        "threading",
        "signal",
        "concurrent",
        "asyncio",
    }
)
DATABASE_MODULES = frozenset(
    {"sqlite3", "psycopg", "psycopg2", "pymysql", "redis", "pymongo"}
)
NONDETERMINISTIC_ROOTS = frozenset({"random", "secrets"})
DYNAMIC_BUILTINS = frozenset(
    {
        "getattr",
        "setattr",
        "delattr",
        "eval",
        "exec",
        "__import__",
        "globals",
        "locals",
        "vars",
    }
)
NONDETERMINISTIC_CALLS = frozenset(
    {
        "time.time",
        "time.monotonic",
        "time.perf_counter",
        "time.sleep",
        "uuid.uuid1",
        "uuid.uuid4",
        "os.urandom",
    }
)
NONDETERMINISTIC_SUFFIXES = (".now", ".utcnow", ".today")
ESCAPE_CALL_NAMES = frozenset(
    {"escape", "conditional_escape", "format_html", "mark_safe"}
)
WHITESPACE_CALL_NAMES = frozenset(
    {"split", "strip", "lstrip", "rstrip", "splitlines"}
)
URL_FUNCTIONS = frozenset({"path", "re_path", "url"})
ROUTE_ATTRS = frozenset({"route", "get", "post", "put", "patch", "delete"})
ROUTE_FRAMEWORKS = ("fastapi", "flask", "starlette")
PAGE_BASE_NAMES = frozenset({"Page"})
RICH_FIELD_CALLS = frozenset({"StreamField", "RichTextField"})


def _module_in(path: str, names: frozenset) -> bool:
    """True when the dotted path is one of the names or lives under it."""
    return any(path == name or path.startswith(name + ".") for name in names)


def dotted_name(expr: ast.AST) -> Optional[str]:
    """Return the dotted text of a Name/Attribute chain, or None."""
    parts: List[str] = []
    while isinstance(expr, ast.Attribute):
        parts.append(expr.attr)
        expr = expr.value
    if isinstance(expr, ast.Name):
        parts.append(expr.id)
        parts.reverse()
        return ".".join(parts)
    return None


def is_test_file(rel_parts: Tuple[str, ...]) -> bool:
    """A file is a test file by directory part or by file name."""
    if any(part in TEST_DIR_NAMES for part in rel_parts):
        return True
    name = rel_parts[-1]
    return (
        name.startswith("test_")
        or name.endswith("_test.py")
        or name in TEST_FILE_NAMES
    )


def is_migration_file(rel_parts: Tuple[str, ...]) -> bool:
    """A file is a migration file when a path part is ``migrations``."""
    return "migrations" in rel_parts


def iter_python_files(repo_dir: str) -> Iterator[str]:
    """Yield absolute paths of *.py files under repo_dir, skipping junk dirs."""
    found: List[str] = []
    for root, dirs, names in os.walk(repo_dir):
        dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
        for name in names:
            if name.endswith(".py"):
                found.append(os.path.join(root, name))
    yield from sorted(found)


def rel_posix(repo_dir: str, path: str) -> str:
    """POSIX-style path of a file relative to repo_dir."""
    return os.path.relpath(path, repo_dir).replace(os.sep, "/")


def module_name(repo_dir: str, file_path: str) -> str:
    """Dotted module name relative to the nearest non-package ancestor."""
    base = os.path.dirname(file_path)
    while base != repo_dir and os.path.exists(
        os.path.join(base, "__init__.py")
    ):
        base = os.path.dirname(base)
    rel = os.path.relpath(file_path, base)
    return rel[: -len(".py")].replace(os.sep, ".")


def package_of(module: str) -> str:
    """The dotted package a module lives in (its containing directory)."""
    return module.rpartition(".")[0]


@dataclass
class Binding:
    """What a name in a namespace refers to."""

    kind: str  # "import" | "unit" | "local"
    paths: List[str] = field(default_factory=list)
    unit_name: str = ""


def _import_bindings(
    stmt: ast.stmt, package: str
) -> Tuple[List[Tuple[str, List[str]]], Set[str]]:
    """Bindings and imported dotted paths contributed by an import stmt."""
    bindings: List[Tuple[str, List[str]]] = []
    imported: Set[str] = set()
    if isinstance(stmt, ast.Import):
        for alias in stmt.names:
            parts = alias.name.split(".")
            for i in range(1, len(parts) + 1):
                imported.add(".".join(parts[:i]))
            if alias.asname:
                bindings.append((alias.asname, [alias.name]))
            else:
                bindings.append((parts[0], [parts[0]]))
    elif isinstance(stmt, ast.ImportFrom):
        module = stmt.module or ""
        if stmt.level:
            pkg_parts = package.split(".") if package else []
            keep = max(len(pkg_parts) - (stmt.level - 1), 0)
            base = pkg_parts[:keep]
            if module:
                base += module.split(".")
            module = ".".join(base)
        imported.add(module)
        for alias in stmt.names:
            if alias.name == "*":
                continue
            path = module + "." + alias.name if module else alias.name
            imported.add(path)
            bindings.append((alias.asname or alias.name, [path]))
    return bindings, imported


def _assigned_names(stmt: ast.stmt) -> Set[str]:
    """Plain names bound by an assignment statement."""
    names: Set[str] = set()
    targets: List[ast.expr] = []
    if isinstance(stmt, ast.Assign):
        targets = list(stmt.targets)
    elif isinstance(stmt, (ast.AnnAssign, ast.AugAssign)):
        targets = [stmt.target]
    for target in targets:
        for sub in ast.walk(target):
            if isinstance(sub, ast.Name):
                names.add(sub.id)
    return names


def apply_stmt_bindings(
    stmt: ast.stmt, package: str, ns: Dict[str, Binding], imported: Set[str]
) -> None:
    """Record whatever one statement binds into the namespace."""
    if isinstance(stmt, (ast.Import, ast.ImportFrom)):
        bindings, paths = _import_bindings(stmt, package)
        for name, base_paths in bindings:
            ns[name] = Binding("import", list(base_paths))
        imported.update(paths)
    elif isinstance(
        stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)
    ):
        ns[stmt.name] = Binding("unit", unit_name=stmt.name)
    elif isinstance(stmt, (ast.Assign, ast.AnnAssign, ast.AugAssign)):
        names = _assigned_names(stmt)
        bound_paths: Optional[List[str]] = None
        if isinstance(stmt, (ast.Assign, ast.AnnAssign)) and len(names) == 1:
            value = stmt.value
            if isinstance(value, ast.Call):
                value = value.func
            if isinstance(value, (ast.Name, ast.Attribute)):
                _, resolved, _ = resolve_chain(value, ns)
                if resolved:
                    bound_paths = resolved
        for name in names:
            if bound_paths:
                ns[name] = Binding("import", list(bound_paths))
            else:
                ns[name] = Binding("local")


def file_namespace(
    tree: ast.Module, package: str
) -> Tuple[Dict[str, Binding], Set[str]]:
    """Module-level namespace and the set of imported dotted paths."""
    ns: Dict[str, Binding] = {}
    imported: Set[str] = set()
    for stmt in tree.body:
        apply_stmt_bindings(stmt, package, ns, imported)
    return ns, imported


def unit_namespace(
    node: ast.AST, package: str, file_ns: Dict[str, Binding]
) -> Dict[str, Binding]:
    """File namespace plus names the unit binds locally."""
    ns = dict(file_ns)
    for sub in ast.walk(node):
        if sub is node:
            continue
        if isinstance(sub, (ast.Import, ast.ImportFrom)):
            bindings, _ = _import_bindings(sub, package)
            for name, paths in bindings:
                ns[name] = Binding("import", list(paths))
        elif isinstance(
            sub, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)
        ):
            ns[sub.name] = Binding("local")
        elif isinstance(sub, (ast.Assign, ast.AnnAssign, ast.AugAssign)):
            for name in _assigned_names(sub):
                ns[name] = Binding("local")
    return ns


def resolve_chain(
    expr: ast.AST, ns: Dict[str, Binding]
) -> Tuple[Optional[str], List[str], Optional[Binding]]:
    """Resolve a Name/Attribute chain: raw text, resolved paths, the binding."""
    raw = dotted_name(expr)
    if raw is None:
        return None, [], None
    base, _, rest = raw.partition(".")
    binding = ns.get(base)
    if binding is None or binding.kind != "import":
        return raw, [], binding
    suffix = "." + rest if rest else ""
    return raw, [path + suffix for path in binding.paths], binding


def internal_target(
    path: str, internal_modules: Set[str]
) -> Optional[Tuple[str, str]]:
    """Split a resolved path into (internal module, remainder), if any."""
    parts = path.split(".")
    for i in range(len(parts), 0, -1):
        prefix = ".".join(parts[:i])
        if prefix in internal_modules:
            return prefix, ".".join(parts[i:])
    return None


def collect_references(
    node: ast.AST,
    ns: Dict[str, Binding],
    imported: Set[str],
    internal_modules: Set[str],
    module: str,
) -> Tuple[Set[Tuple[str, str]], Set[str], Set[str]]:
    """References inside a subtree.

    Returns (dep keys (module, name), external roots, referenced module paths).
    """
    deps: Set[Tuple[str, str]] = set()
    external_roots: Set[str] = set()
    refd_modules: Set[str] = set()

    def handle(raw: str, resolved: List[str], binding: Optional[Binding]) -> None:
        if binding is not None and binding.kind == "unit":
            deps.add((module, binding.unit_name))
            return
        for path in resolved:
            target = internal_target(path, internal_modules)
            if target is not None:
                mod, rest = target
                if rest:
                    deps.add((mod, rest.split(".")[0]))
            else:
                external_roots.add(path.split(".")[0])
                refd_modules.update(
                    imp
                    for imp in imported
                    if path == imp or path.startswith(imp + ".")
                )

    for sub in ast.walk(node):
        if isinstance(sub, ast.Attribute):
            raw, resolved, binding = resolve_chain(sub, ns)
            if raw is not None:
                handle(raw, resolved, binding)
        elif isinstance(sub, ast.Name) and isinstance(sub.ctx, ast.Load):
            raw, resolved, binding = resolve_chain(sub, ns)
            if raw is not None:
                handle(raw, resolved, binding)
    return deps, external_roots, refd_modules


def unit_id(file_path: str, name: str) -> str:
    """Unit id: ``<file>::<Name>``."""
    return f"{file_path}::{name}"
