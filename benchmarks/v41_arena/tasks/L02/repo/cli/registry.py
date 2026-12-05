"""Command registry."""

from dataclasses import dataclass


@dataclass
class Command:
    name: str
    handler: callable
    help: str = ""


class CommandRegistry:
    def __init__(self):
        self._commands: dict[str, Command] = {}

    def register(self, name: str, handler, help: str = "") -> None:
        self._commands[name] = Command(name, handler, help)

    def command(self, name: str, help: str = ""):
        def decorator(fn):
            self.register(name, fn, help)
            return fn

        return decorator

    def run(self, name: str, *args, **kwargs):
        cmd = self._commands.get(name)
        if cmd is None:
            raise KeyError(f"unknown command: {name}")
        return cmd.handler(*args, **kwargs)

    def names(self) -> list[str]:
        return sorted(self._commands)

    def format_help(self) -> str:
        lines = ["Available commands:"]
        for name in self.names():
            cmd = self._commands[name]
            suffix = f"\t{cmd.help}" if cmd.help else ""
            lines.append(f"  {name}{suffix}")
        return "\n".join(lines)
