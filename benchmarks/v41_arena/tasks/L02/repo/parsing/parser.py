"""Recursive-descent parser for arithmetic expressions."""

from .ast import Binary, Group, Literal, Unary
from .lexer import Lexer, TokenKind


class Parser:
    def __init__(self, tokens):
        self.tokens = tokens
        self.pos = 0

    def parse(self):
        node = self._expr()
        if self._peek().kind is not TokenKind.EOF:
            raise ValueError("unexpected trailing tokens")
        return node

    def _peek(self):
        return self.tokens[self.pos]

    def _advance(self):
        token = self.tokens[self.pos]
        self.pos += 1
        return token

    def _expr(self):
        node = self._term()
        while self._peek().kind in (TokenKind.PLUS, TokenKind.MINUS):
            op = self._advance().kind
            right = self._term()
            node = Binary(op.value, node, right)
        return node

    def _term(self):
        node = self._factor()
        while self._peek().kind in (TokenKind.STAR, TokenKind.SLASH):
            op = self._advance().kind
            right = self._factor()
            node = Binary(op.value, node, right)
        return node

    def _factor(self):
        token = self._peek()
        if token.kind is TokenKind.NUMBER:
            self._advance()
            return Literal(token.value)
        if token.kind is TokenKind.LPAREN:
            self._advance()
            inner = self._expr()
            if self._peek().kind is not TokenKind.RPAREN:
                raise ValueError("missing closing parenthesis")
            self._advance()
            return Group(inner)
        if token.kind is TokenKind.MINUS:
            self._advance()
            return Unary("-", self._factor())
        raise ValueError(f"unexpected token {token.kind}")


def parse_expression(source: str):
    return Parser(Lexer(source).tokenize()).parse()
