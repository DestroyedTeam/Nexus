"""2D geometry helpers (pure Python)."""

from math import hypot, sqrt


class Point:
    __slots__ = ("x", "y")

    def __init__(self, x: float, y: float):
        self.x = x
        self.y = y

    def distance(self, other: "Point") -> float:
        return hypot(self.x - other.x, self.y - other.y)

    def __repr__(self):
        return f"Point({self.x}, {self.y})"

    def __eq__(self, other):
        return isinstance(other, Point) and self.x == other.x and self.y == other.y


class Circle:
    __slots__ = ("center", "radius")

    def __init__(self, center: Point, radius: float):
        self.center = center
        self.radius = radius

    def area(self) -> float:
        import math

        return math.pi * self.radius * self.radius

    def contains(self, point: Point) -> bool:
        return self.center.distance(point) <= self.radius


def triangle_area(a: Point, b: Point, c: Point) -> float:
    """Area of a triangle via the shoelace formula."""
    return abs(a.x * (b.y - c.y) + b.x * (c.y - a.y) + c.x * (a.y - b.y)) / 2.0


def circle_line_length(radius: float, chord_angle_radians: float) -> float:
    """Chord length for a central angle."""
    return 2 * radius * sqrt((1 - __import__("math").cos(chord_angle_radians)) / 2)
