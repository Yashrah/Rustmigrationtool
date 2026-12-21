from pricing import bucket, line_total


def test_line_total():
    assert line_total(2, 9.99) == 19.98


def test_bucket():
    assert bucket(10) == 2
