"""Minimal argument parsing."""

from dataclasses import dataclass, field


@dataclass
class Argument:
    name: str
    short: str | None = None
    default=None
    flag: bool = False
    help: str = ""

    @property
    def key(self) -> str:
        return self.name.lstrip("-").replace("-", "_")


@dataclass
class ArgumentParser:
    description: str = ""
    arguments: list = field(default_factory=list)

    def add(self, name: str, *, short=None, default=None, flag=False, help="") -> "ArgumentParser":
        self.arguments.append(Argument(name, short, default, flag, help))
        return self

    def parse(self, argv: list[str]) -> dict:
        return parse_argv(self.arguments, argv)

    def format_help(self) -> str:
        lines = [self.description, ""] if self.description else []
        for arg in self.arguments:
            flag = arg.short or ""
            lines.append(f"  {arg.name}\t{flag}\t{arg.help}")
        return "\n".join(lines)


def parse_argv(arguments: list[Argument], argv: list[str]) -> dict:
    """Parse ``argv`` against ``arguments`` into a dict."""
    by_key = {arg.key: arg for arg in arguments}
    short_map = {arg.short: arg.key for arg in arguments if arg.short}
    result = {arg.key: arg.default for arg in arguments}

    i = 0
    while i < len(argv):
        token = argv[i]
        key = None
        if token.startswith("--"):
            key = token[2:]
        elif token.startswith("-") and token in short_map:
            key = short_map[token]
        else:
            i += 1
            continue
        arg = by_key.get(key)
        if arg is None:
            i += 1
            continue
        if arg.flag:
            result[key] = True
            i += 1
        else:
            if i + 1 < len(argv):
                result[key] = argv[i + 1]
                i += 2
            else:
                i += 1
    return result
