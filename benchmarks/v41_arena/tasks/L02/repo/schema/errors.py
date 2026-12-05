"""Validation error types."""


class ValidationError(Exception):
    """Raised when a value does not conform to its schema."""

    def __init__(self, path: str, message: str):
        super().__init__(f"{path}: {message}" if path else message)
        self.path = path
        self.message = message
