"""Rust port of __UNIT__, written by `migrate bind`.

call(case) takes the same JSON-style case as the parity check and returns
what the original returns. Where the original raises, this raises an
exception of the same name (PortError when Python has no built-in by that
name). call_many(cases) does a whole list in one crossing into Rust.
"""
from ._native import PortError, call, call_many

__all__ = ["PortError", "call", "call_many"]
