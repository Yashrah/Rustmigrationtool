"""Reporting helpers with side effects."""
import time
import urllib.request

from pricing import line_total


class Invoice:
    """An invoice made of lines."""

    def __init__(self, lines):
        self.lines = lines

    def total(self):
        return sum(line_total(q, p) for q, p in self.lines)


def print_report(invoice):
    """Print the invoice total."""
    print("total:", invoice.total())


def stamp():
    """Current time, which makes callers nondeterministic."""
    return time.time()


def fetch_rates(url):
    """Download exchange rates."""
    with urllib.request.urlopen(url) as response:
        return response.read()


async def refresh(url):
    """Async wrapper, skipped in the first pass."""
    return fetch_rates(url)
