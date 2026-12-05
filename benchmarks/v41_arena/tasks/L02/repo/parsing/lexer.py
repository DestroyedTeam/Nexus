"""A small arithmetic lexer."""

import enum
from dataclasses import dataclass


class TokenKind(enum.Enum):
    NUMBER = "number"
    PLUS = "+"
    MINUS = "-"
    STAR = "*"
    SLASH = "/"
    LPAREN = "("
    RPAREN = ")"
    EOF = "eof"


@dataclass
class Token:
    kind: TokenKind
    value: object = None
    position: int = 0


class Lexer:
    def __init__(self, source: str):
        self.source = source
        self.pos = 0

    def tokenize(self) -> list[Token]:
        tokens = []
        while True:
            token = self._next()
            tokens.append(token)
            if token.kind is TokenKind.EOF:
                return tokens

    def _next(self) -> Token:
        self._skip_whitespace()
        if self.pos >= len(self.source):
            return Token(TokenKind.EOF, position=self.pos)
        ch = self.source[self.pos]
        if ch.isdigit():
            return self._number()
        single = {
            "+": TokenKind.PLUS,
            "-": TokenKind.MINUS,
            "*": TokenKind.STAR,
            "/": TokenKind.SLASH,
            "(": TokenKind.LPAREN,
            ")": TokenKind.RPAREN,
        }
        if ch in single:
            self.pos += 1
            return Token(single[ch], ch, self.pos - 1)
        raise ValueError(f"unexpected character {ch!r} at {self.pos}")

    def _skip_whitespace(self) -> None:
        while self.pos < len(self.source) and self.source[self.pos].isspace():
            self.pos += 1

    def _number(self) -> Token:
        start = self.pos
        while self.pos < len(self.source) and self.source[self.pos].isdigit():
            self.pos += 1
        return Token(TokenKind.NUMBER, int(self.source[start : self.pos]), start)
