"""Per-unit analysis: effects, hazards, raises and signatures."""

from __future__ import annotations

import ast
from typing import Dict, List, Optional, Set, Tuple

import core

def compute_effects(
    node: ast.AST,
    ns: Dict[str, core.Binding],
    imported: Set[str],
    internal_modules: Set[str],
    module: str,
) -> List[str]:
    """Sorted effect flags for one unit's full subtree."""
    effects: Set[str] = set()
    _, _, refd_modules = core.collect_references(
        node, ns, imported, internal_modules, module
    )
    for mod in refd_modules:
        if core._module_in(mod, core.OUTPUT_MODULES):
            effects.add("output")
        if core._module_in(mod, core.FILESYSTEM_MODULES):
            effects.add("filesystem")
        if core._module_in(mod, core.NETWORK_MODULES):
            effects.add("network")
        if core._module_in(mod, core.PROCESS_MODULES):
            effects.add("process")
        if core._module_in(mod, core.DATABASE_MODULES):
            effects.add("database")
        root = mod.split(".")[0]
        if root in core.NONDETERMINISTIC_ROOTS:
            effects.add("nondeterministic")
        if root in core.FRAMEWORK_ROOTS:
            effects.add("framework:" + root)
    for sub in ast.walk(node):
        if isinstance(
            sub, (ast.AsyncFunctionDef, ast.Await, ast.AsyncFor, ast.AsyncWith)
        ):
            effects.add("async")
        elif isinstance(sub, (ast.Global, ast.Nonlocal)):
            effects.add("global-state")
        elif isinstance(sub, ast.Call):
            raw = core.dotted_name(sub.func)
            if raw is None:
                continue
            base = raw.split(".")[0]
            binding = ns.get(base)
            if binding is None:
                if base == "print":
                    effects.add("output")
                elif base == "open":
                    effects.add("filesystem")
                elif base in core.DYNAMIC_BUILTINS:
                    effects.add("dynamic")
            call_names = {raw}
            if binding is not None and binding.kind == "import":
                rest = raw[len(base):]
                call_names.update(p + rest for p in binding.paths)
            for name in call_names:
                if name in core.NONDETERMINISTIC_CALLS or name.endswith(
                    core.NONDETERMINISTIC_SUFFIXES
                ):
                    effects.add("nondeterministic")
    return sorted(effects)


def _regex_note(pattern: Optional[str]) -> str:
    """One-sentence regex note, flagging lookarounds and backreferences."""
    note = "Python's re syntax does not map one-to-one onto Rust's regex crate."
    if pattern and any(
        marker in pattern for marker in ("(?=", "(?!", "(?<", "\\1", "\\2")
    ):
        note = (
            "This pattern uses a lookaround or backreference, which Rust's "
            "regex crate does not support."
        )
    return note


_HAZARD_NOTES = {
    "round_half_even": (
        "Python's round() rounds half to even; Rust's f64::round rounds "
        "half away from zero."
    ),
    "percent_format": (
        "Python's % string formatting has no direct equivalent in Rust; "
        "use format! or a crate."
    ),
    "modulo_sign": (
        "Python's % result takes the divisor's sign; Rust's % takes the "
        "dividend's sign."
    ),
    "floor_division": (
        "Python's // rounds toward negative infinity; Rust's integer "
        "division truncates toward zero."
    ),
    "big_int": (
        "Python integers are unbounded; Rust integers are fixed-width and "
        "can overflow."
    ),
    "whitespace_split": (
        "Python's no-argument split/strip treat all Unicode whitespace; "
        "Rust's equivalents differ per method."
    ),
    "json_format": (
        "Python's json.dumps formatting (spaces, ordering) differs from "
        "Rust's serde_json defaults."
    ),
    "float_format": (
        "Python's f-string float formatting differs from Rust's Display/"
        "LowerExp formatting."
    ),
    "hash_random": (
        "Python's hash() is randomized per process; Rust hashes are stable "
        "but hasher-dependent."
    ),
    "html_escape": (
        "Django's HTML escaping marks strings safe; Rust escapes at the "
        "template layer instead."
    ),
}


def compute_hazards(
    node: ast.AST, ns: Dict[str, core.Binding]
) -> List[Dict[str, object]]:
    """Python-vs-Rust hazards inside one unit, sorted by line then kind."""
    hazards: List[Dict[str, object]] = []

    def add(kind: str, line: int, note: Optional[str] = None) -> None:
        hazards.append(
            {
                "kind": kind,
                "line": line,
                "note": note or _HAZARD_NOTES[kind],
            }
        )

    for sub in ast.walk(node):
        if isinstance(sub, ast.Call):
            if (
                isinstance(sub.func, ast.Attribute)
                and sub.func.attr in core.WHITESPACE_CALL_NAMES
                and not sub.args
            ):
                add("whitespace_split", sub.lineno)
            raw = core.dotted_name(sub.func)
            if raw is None:
                continue
            base, _, rest = raw.partition(".")
            last = raw.rsplit(".", 1)[-1]
            binding = ns.get(base)
            if binding is None and "." not in raw:
                if base == "round":
                    add("round_half_even", sub.lineno)
                elif base == "hash":
                    add("hash_random", sub.lineno)
            resolved: List[str] = []
            if binding is not None and binding.kind == "import":
                suffix = "." + rest if rest else ""
                resolved = [p + suffix for p in binding.paths]
            if any(name in ("json.dumps", "json.dump") for name in resolved):
                add("json_format", sub.lineno)
            if any(name.startswith("re.") for name in resolved):
                pattern = None
                if sub.args and isinstance(sub.args[0], ast.Constant):
                    if isinstance(sub.args[0].value, str):
                        pattern = sub.args[0].value
                add("regex", sub.lineno, _regex_note(pattern))
            if last in core.ESCAPE_CALL_NAMES:
                add("html_escape", sub.lineno)
        elif isinstance(sub, ast.BinOp):
            if isinstance(sub.op, ast.Mod):
                if isinstance(sub.left, ast.Constant) and isinstance(
                    sub.left.value, str
                ):
                    add("percent_format", sub.lineno)
                else:
                    add("modulo_sign", sub.lineno)
            elif isinstance(sub.op, ast.FloorDiv):
                add("floor_division", sub.lineno)
            elif isinstance(sub.op, (ast.Pow, ast.LShift)):
                add("big_int", sub.lineno)
        elif isinstance(sub, ast.AugAssign):
            if isinstance(sub.op, ast.Mod):
                add("modulo_sign", sub.lineno)
            elif isinstance(sub.op, ast.FloorDiv):
                add("floor_division", sub.lineno)
            elif isinstance(sub.op, (ast.Pow, ast.LShift)):
                add("big_int", sub.lineno)
        elif isinstance(sub, ast.JoinedStr):
            for value in sub.values:
                spec = getattr(value, "format_spec", None)
                if isinstance(spec, ast.JoinedStr):
                    text = "".join(
                        c.value
                        for c in spec.values
                        if isinstance(c, ast.Constant)
                        and isinstance(c.value, str)
                    )
                    if any(ch in text for ch in "feg%"):
                        add("float_format", sub.lineno)
                        break
    hazards.sort(key=lambda h: (h["line"], h["kind"]))  # type: ignore[index]
    return hazards


def compute_raises(node: ast.AST) -> List[str]:
    """Sorted names of exceptions raised inside a unit."""
    names: Set[str] = set()
    for sub in ast.walk(node):
        if isinstance(sub, ast.Raise) and sub.exc is not None:
            expr = sub.exc
            if isinstance(expr, ast.Call):
                expr = expr.func
            name = core.dotted_name(expr)
            if name:
                names.add(name.split(".")[-1])
    return sorted(names)


def signature(node: ast.AST, source: str) -> str:
    """The def/class header without its trailing colon."""
    segment = ast.get_source_segment(source, node) or ""
    first = segment.split("\n", 1)[0].strip()
    if first.endswith(":"):
        return first[:-1].rstrip()
    if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
        keyword = (
            "async def" if isinstance(node, ast.AsyncFunctionDef) else "def"
        )
        sig = f"{keyword} {node.name}({ast.unparse(node.args)})"
        if node.returns is not None:
            sig += " -> " + ast.unparse(node.returns)
        return sig
    if isinstance(node, ast.ClassDef):
        parts = [ast.unparse(base) for base in node.bases]
        parts += [
            f"{kw.arg}={ast.unparse(kw.value)}" for kw in node.keywords
        ]
        if parts:
            return f"class {node.name}({', '.join(parts)})"
        return f"class {node.name}"
    return first


def doc_first_line(node: ast.AST) -> Optional[str]:
    """First line of the docstring, or None."""
    doc = ast.get_docstring(node)  # type: ignore[arg-type]
    if doc is None:
        return None
    return doc.strip().split("\n", 1)[0]


def source_text(source: str, node: ast.AST) -> str:
    """Exact source text of a node."""
    return ast.get_source_segment(source, node) or ""
