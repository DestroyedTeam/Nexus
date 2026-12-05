"""A prefix trie."""


class _Node:
    __slots__ = ("children", "terminal")

    def __init__(self):
        self.children: dict = {}
        self.terminal = False


class Trie:
    def __init__(self, words=()):
        self._root = _Node()
        for word in words:
            self.insert(word)

    def insert(self, word: str) -> None:
        node = self._root
        for ch in word:
            node = node.children.setdefault(ch, _Node())
        node.terminal = True

    def search(self, word: str) -> bool:
        node = self._walk(word)
        return node is not None and node.terminal

    def starts_with(self, prefix: str) -> bool:
        return self._walk(prefix) is not None

    def _walk(self, prefix: str):
        node = self._root
        for ch in prefix:
            node = node.children.get(ch)
            if node is None:
                return None
        return node

    def words_with_prefix(self, prefix: str) -> list[str]:
        node = self._walk(prefix)
        if node is None:
            return []
        out: list[str] = []
        self._collect(node, prefix, out)
        return out

    def _collect(self, node, prefix, out) -> None:
        if node.terminal:
            out.append(prefix)
        for ch, child in node.children.items():
            self._collect(child, prefix + ch, out)
