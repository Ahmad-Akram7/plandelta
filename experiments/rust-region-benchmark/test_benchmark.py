import unittest

from benchmark import Rect, benchmark_score, intersection_over_union, make_rect


class GeometryTests(unittest.TestCase):
    def test_identical_rectangles(self):
        rect = Rect(10, 20, 30, 40)
        self.assertEqual(intersection_over_union(rect, rect), 1_000_000)

    def test_disjoint_rectangles(self):
        self.assertEqual(
            intersection_over_union(Rect(0, 0, 10, 10), Rect(20, 20, 10, 10)),
            0,
        )

    def test_zero_area_rectangles(self):
        self.assertEqual(
            intersection_over_union(Rect(0, 0, 0, 0), Rect(0, 0, 0, 0)),
            0,
        )

    def test_partial_overlap(self):
        self.assertEqual(
            intersection_over_union(Rect(0, 0, 10, 10), Rect(5, 0, 10, 10)),
            333_333,
        )

    def test_fixture_is_deterministic(self):
        self.assertEqual(make_rect(17, 11), make_rect(17, 11))
        self.assertNotEqual(make_rect(17, 11), make_rect(17, 29))

    def test_benchmark_checksum_is_stable(self):
        self.assertEqual(benchmark_score(), 244_074_480)


if __name__ == "__main__":
    unittest.main()
