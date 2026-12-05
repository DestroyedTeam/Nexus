"""Role-based permission checks."""

from dataclasses import dataclass


@dataclass(frozen=True)
class Permission:
    resource: str
    action: str

    def __str__(self) -> str:
        return f"{self.resource}:{self.action}"


@dataclass(frozen=True)
class Role:
    name: str
    permissions: frozenset

    def allows(self, permission: Permission) -> bool:
        return permission in self.permissions


ADMIN = Role(
    "admin",
    frozenset(
        {
            Permission("users", "read"),
            Permission("users", "write"),
            Permission("config", "read"),
            Permission("config", "write"),
        }
    ),
)

VIEWER = Role(
    "viewer",
    frozenset(
        {
            Permission("users", "read"),
            Permission("config", "read"),
        }
    ),
)

ROLES = {"admin": ADMIN, "viewer": VIEWER}


def check_permission(role_name: str, resource: str, action: str) -> bool:
    role = ROLES.get(role_name)
    if role is None:
        return False
    return role.allows(Permission(resource, action))


def permission_strings(role_name: str) -> list[str]:
    role = ROLES.get(role_name)
    if role is None:
        return []
    return sorted(str(p) for p in role.permissions)
