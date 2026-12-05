"""Minimal declarative model layer."""

from dataclasses import dataclass, field


class Field:
    """Base field descriptor."""

    def __init__(self, *, nullable: bool = False, default=None, primary_key: bool = False):
        self.nullable = nullable
        self.default = default
        self.primary_key = primary_key

    def validate(self, value):
        return value


class IntegerField(Field):
    def validate(self, value):
        if value is None and self.nullable:
            return None
        if not isinstance(value, int) or isinstance(value, bool):
            raise TypeError(f"expected int, got {type(value).__name__}")
        return value


class TextField(Field):
    def validate(self, value):
        if value is None and self.nullable:
            return None
        if not isinstance(value, str):
            raise TypeError(f"expected str, got {type(value).__name__}")
        return value


class BooleanField(Field):
    def validate(self, value):
        if value is None and self.nullable:
            return None
        if not isinstance(value, bool):
            raise TypeError(f"expected bool, got {type(value).__name__}")
        return value


@dataclass
class Model:
    """Base class for declarative models."""

    _fields: dict = field(init=False, default_factory=dict)

    def __init_subclass__(cls, **kwargs):
        super().__init_subclass__(**kwargs)
        fields = {}
        for base in reversed(cls.__mro__):
            for name, value in base.__dict__.items():
                if isinstance(value, Field):
                    fields[name] = value
        cls._fields = fields

    def __init__(self, **values):
        for name, f in self._fields.items():
            value = values.get(name, f.default)
            setattr(self, name, f.validate(value))

    def to_dict(self) -> dict:
        return {name: getattr(self, name) for name in self._fields}

    @classmethod
    def columns(cls) -> list[str]:
        return list(cls._fields)
