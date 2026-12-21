"""Tiny pricing helpers used as the discovery sample."""
import json


def round_money(amount):
    """Round to cents the way Python does."""
    return round(amount, 2)


def line_total(quantity, unit_price, discount_pct=0):
    """Total for one line after a percentage discount."""
    if quantity < 0:
        raise ValueError("quantity must be non-negative")
    gross = quantity * unit_price
    return round_money(gross - gross * discount_pct / 100)


def bucket(order_id, buckets=8):
    """Stable bucket for an order id."""
    return order_id % buckets


def to_json(order):
    """Serialise an order for the API."""
    return json.dumps(order)
