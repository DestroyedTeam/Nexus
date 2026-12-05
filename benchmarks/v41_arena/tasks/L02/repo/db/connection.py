"""Connection pooling over an in-memory store (no external DB required)."""

import threading
import time


class Connection:
    """A single logical connection to the (in-memory) store."""

    def __init__(self, pool: "ConnectionPool") -> None:
        self._pool = pool
        self._closed = False
        self._in_txn = False

    def execute(self, sql: str, params=()) -> list:
        self._assert_open()
        return self._pool._execute(sql, params)

    def commit(self) -> None:
        self._assert_open()
        self._pool._commit(self)

    def rollback(self) -> None:
        self._assert_open()
        self._pool._rollback(self)

    def close(self) -> None:
        if not self._closed:
            self._closed = True
            self._pool._release(self)

    def _assert_open(self) -> None:
        if self._closed:
            raise RuntimeError("connection is closed")

    def __enter__(self) -> "Connection":
        return self

    def __exit__(self, *exc) -> None:
        self.close()


class ConnectionPool:
    """A fixed-size pool of ``Connection`` objects."""

    def __init__(self, size: int = 5) -> None:
        self._size = size
        self._lock = threading.Lock()
        self._cond = threading.Condition(self._lock)
        self._available: list[Connection] = []
        self._in_use = 0
        self._rows: list[dict] = []
        self._pending: list[dict] = []

    def _execute(self, sql: str, params=()) -> list:
        # Minimal SELECT/INSERT shim so the layer is exercisable.
        upper = sql.strip().upper()
        if upper.startswith("INSERT"):
            self._pending.append({"sql": sql, "params": params})
            return []
        if upper.startswith("SELECT"):
            return list(self._rows)
        return []

    def _commit(self, conn: Connection) -> None:
        self._rows.extend(self._pending)
        self._pending.clear()

    def _rollback(self, conn: Connection) -> None:
        self._pending.clear()

    def _release(self, conn: Connection) -> None:
        with self._cond:
            self._in_use -= 1
            self._available.append(conn)
            self._cond.notify()

    def acquire(self, timeout: float = 5.0) -> Connection:
        deadline = time.monotonic() + timeout
        with self._cond:
            while True:
                if self._available:
                    return self._available.pop()
                if self._in_use < self._size:
                    self._in_use += 1
                    return Connection(self)
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise TimeoutError("connection pool exhausted")
                self._cond.wait(timeout=remaining)

    def stats(self) -> dict:
        with self._lock:
            return {"size": self._size, "in_use": self._in_use, "available": len(self._available)}
