"""Small helpers."""


def slug(text):
    """Lowercase and hyphenate."""
    return "-".join(text.lower().split())
