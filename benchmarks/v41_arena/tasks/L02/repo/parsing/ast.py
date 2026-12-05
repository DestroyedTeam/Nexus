"""AST node definitions."""

from dataclasses import dataclass


class Node:
    pass


@dataclass
class Literal(Node):
    value: object


@dataclass
class Unary(Node):
    op: str
    operand: Node


@dataclass
class Binary(Node):
    op: str
    left: Node
    right: Node


@dataclass
class Group(Node):
    inner: Node
