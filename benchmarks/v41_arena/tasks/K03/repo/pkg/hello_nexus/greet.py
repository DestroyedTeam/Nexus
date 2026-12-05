"""Greeting helpers."""


def greet(name: str, punctuation: str = "!") -> str:
    return f"Hello, {name}{punctuation}"


def shout(text: str) -> str:
    return text.upper()
