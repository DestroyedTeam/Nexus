"""Schema field types and the validation entry point."""

from dataclasses import dataclass
from typing import Any

from .errors import ValidationError


class Field:
    def validate(self, value, path: str):
        raise NotImplementedError


class String(Field):
    def __init__(self, min_length: int = 0, max_length: int | None = None):
        self.min_length = min_length
        self.max_length = max_length

    def validate(self, value, path: str):
        if not isinstance(value, str):
            raise ValidationError(path, f"expected str, got {type(value).__name__}")
        if len(value) < self.min_length:
            raise ValidationError(path, f"shorter than {self.min_length}")
        if self.max_length is not None and len(value) > self.max_length:
            raise ValidationError(path, f"longer than {self.max_length}")
        return value


class Integer(Field):
    def __init__(self, minimum=None, maximum=None):
        self.minimum = minimum
        self.maximum = maximum

    def validate(self, value, path: str):
        if isinstance(value, bool) or not isinstance(value, int):
            raise ValidationError(path, f"expected int, got {type(value).__name__}")
        if self.minimum is not None and value < self.minimum:
            raise ValidationError(path, f"less than {self.minimum}")
        if self.maximum is not None and value > self.maximum:
            raise ValidationError(path, f"greater than {self.maximum}")
        return value


class Boolean(Field):
    def validate(self, value, path: str):
        if not isinstance(value, bool):
            raise ValidationError(path, f"expected bool, got {type(value).__name__}")
        return value


class List(Field):
    def __init__(self, item: Field, min_items: int = 0):
        self.item = item
        self.min_items = min_items

    def validate(self, value, path: str):
        if not isinstance(value, (list, tuple)):
            raise ValidationError(path, f"expected list, got {type(value).__name__}")
        if len(value) < self.min_items:
            raise ValidationError(path, f"fewer than {self.min_items} items")
        return [
            self.item.validate(item, f"{path}[{i}]") for i, item in enumerate(value)
        ]


class Mapping(Field):
    def __init__(self, fields: dict[str, Field]):
        self.fields = fields

    def validate(self, value, path: str):
        if not isinstance(value, dict):
            raise ValidationError(path, f"expected dict, got {type(value).__name__}")
        result = {}
        for name, field in self.fields.items():
            child_path = f"{path}.{name}" if path else name
            if name not in value:
                if isinstance(field, Optional):
                    continue
                raise ValidationError(child_path, "missing required field")
            result[name] = field.validate(value[name], child_path)
        return result


class Optional(Field):
    def __init__(self, field: Field):
        self.field = field

    def validate(self, value, path: str):
        return self.field.validate(value, path)


def validate(schema: Mapping, value: Any):
    """Validate ``value`` against ``schema``; raise ``ValidationError`` on failure."""
    return schema.validate(value, "")
