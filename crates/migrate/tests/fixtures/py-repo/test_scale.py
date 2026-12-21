from geo.scale import fit_within


def test_fit_within():
    assert fit_within(200, 100, 50, 50) == [50, 25]
