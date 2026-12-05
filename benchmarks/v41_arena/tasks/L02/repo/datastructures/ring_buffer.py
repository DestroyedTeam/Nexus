"""A fixed-capacity ring buffer."""


class RingBuffer:
    def __init__(self, capacity: int):
        if capacity <= 0:
            raise ValueError("capacity must be positive")
        self.capacity = capacity
        self._buf: list = [None] * capacity
        self._head = 0
        self._size = 0

    def push(self, value) -> None:
        self._buf[(self._head + self._size) % self.capacity] = value
        if self._size < self.capacity:
            self._size += 1
        else:
            self._head = (self._head + 1) % self.capacity

    def pop(self):
        if self._size == 0:
            raise IndexError("buffer is empty")
        value = self._buf[self._head]
        self._buf[self._head] = None
        self._head = (self._head + 1) % self.capacity
        self._size -= 1
        return value

    def __len__(self) -> int:
        return self._size

    def is_full(self) -> bool:
        return self._size == self.capacity

    def to_list(self) -> list:
        out = []
        for i in range(self._size):
            out.append(self._buf[(self._head + i) % self.capacity])
        return out
