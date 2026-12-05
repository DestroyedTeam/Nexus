"""Binary search tree."""


class _Node:
    __slots__ = ("key", "left", "right")

    def __init__(self, key, left=None, right=None):
        self.key = key
        self.left = left
        self.right = right


class BinarySearchTree:
    def __init__(self):
        self._root = None
        self._size = 0

    def insert(self, key) -> None:
        self._root = self._insert(self._root, key)
        self._size += 1

    def _insert(self, node, key):
        if node is None:
            return _Node(key)
        if key < node.key:
            node.left = self._insert(node.left, key)
        elif key > node.key:
            node.right = self._insert(node.right, key)
        return node

    def contains(self, key) -> bool:
        node = self._root
        while node is not None:
            if key == node.key:
                return True
            node = node.left if key < node.key else node.right
        return False

    def inorder(self):
        yield from self._inorder(self._root)

    def _inorder(self, node):
        if node is None:
            return
        yield from self._inorder(node.left)
        yield node.key
        yield from self._inorder(node.right)

    def min(self):
        node = self._root
        if node is None:
            raise ValueError("empty tree")
        while node.left is not None:
            node = node.left
        return node.key

    def max(self):
        node = self._root
        if node is None:
            raise ValueError("empty tree")
        while node.right is not None:
            node = node.right
        return node.key

    def __len__(self) -> int:
        return self._size
