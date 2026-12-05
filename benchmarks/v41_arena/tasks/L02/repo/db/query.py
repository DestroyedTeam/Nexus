"""A small query builder (fluent API)."""

from dataclasses import dataclass, field


def eq(column, value):
    return (column, "=", value)


def gt(column, value):
    return (column, ">", value)


def lt(column, value):
    return (column, "<", value)


def like(column, value):
    return (column, "LIKE", value)


@dataclass
class Query:
    _table: str = ""
    _columns: list[str] = field(default_factory=list)
    _where: list = field(default_factory=list)
    _order: list[str] = field(default_factory=list)
    _limit: int | None = None
    _offset: int = 0

    def select(self, *columns) -> "Query":
        self._columns = list(columns)
        return self

    def where(self, *conditions) -> "Query":
        self._where.extend(conditions)
        return self

    def order_by(self, *columns: str) -> "Query":
        self._order.extend(columns)
        return self

    def limit(self, n: int) -> "Query":
        self._limit = n
        return self

    def offset(self, n: int) -> "Query":
        self._offset = n
        return self

    def build(self) -> tuple[str, list]:
        cols = ", ".join(self._columns) if self._columns else "*"
        sql = f"SELECT {cols} FROM {self._table}"
        params = []
        if self._where:
            clauses = []
            for column, op, value in self._where:
                clauses.append(f"{column} {op} ?")
                params.append(value)
            sql += " WHERE " + " AND ".join(clauses)
        if self._order:
            sql += " ORDER BY " + ", ".join(self._order)
        if self._limit is not None:
            sql += f" LIMIT {self._limit}"
        if self._offset:
            sql += f" OFFSET {self._offset}"
        return sql, params


class Select:
    """Convenience entry point: ``Select.from_("users")``."""

    @staticmethod
    def from_(table: str) -> Query:
        q = Query()
        q._table = table
        return q
