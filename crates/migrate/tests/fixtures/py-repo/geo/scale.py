def clamp(value, low, high):
    """Limit value to the range low..high."""
    if value < low:
        return low
    if value > high:
        return high
    return value


def fit_within(width, height, max_width, max_height):
    """Scale a size down to fit a box, keeping its aspect ratio."""
    if width <= 0 or height <= 0:
        raise ValueError("size must be positive")
    scale = min(max_width / width, max_height / height, 1.0)
    new_width = clamp(int(round(width * scale)), 1, max_width)
    new_height = clamp(int(round(height * scale)), 1, max_height)
    return [new_width, new_height]
