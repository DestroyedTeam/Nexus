"""Simple schema-migration runner."""

from dataclasses import dataclass, field


@dataclass
class Migration:
    """A single schema change."""

    name: str
    up: str
    down: str


class MigrationRunner:
    """Apply pending migrations in order and record the applied set."""

    def __init__(self, migrations: list[Migration]) -> None:
        self._migrations = migrations
        self._applied: list[str] = []

    def pending(self) -> list[Migration]:
        return [m for m in self._migrations if m.name not in self._applied]

    def apply(self, target: str | None = None) -> list[str]:
        applied = []
        for m in self.pending():
            if target is not None and m.name == target:
                self._applied.append(m.name)
                applied.append(m.name)
                break
            self._applied.append(m.name)
            applied.append(m.name)
        return applied

    def rollback(self, target: str) -> list[str]:
        rolled = []
        for m in reversed(self._migrations):
            if m.name == target:
                if m.name in self._applied:
                    self._applied.remove(m.name)
                    rolled.append(m.name)
                break
            if m.name in self._applied:
                self._applied.remove(m.name)
                rolled.append(m.name)
        return rolled

    @property
    def applied(self) -> list[str]:
        return list(self._applied)
