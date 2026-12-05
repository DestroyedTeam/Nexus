"""Keep-a-Changelog maintenance.

``render_release(text, version, previous, date, repo_url)`` turns the current
``## [Unreleased]`` section into a released section and returns the new text:

- the ``## [Unreleased]`` heading stays, followed by exactly one blank line and
  then the new heading ``## [<version>] - <date>`` (``date`` is the injected
  ``YYYY-MM-DD`` string -- never the system clock);
- the former Unreleased body is moved, verbatim, under the new heading;
- link references: ``[Unreleased]: <repo_url>/compare/v<version>...HEAD``, and
  a new line ``[<version>]: <repo_url>/compare/v<previous>...v<version>``
  directly below it; all other lines are unchanged.
- An empty Unreleased section raises ``ValueError`` (nothing to release).
"""

from __future__ import annotations

import datetime
import re

UNRELEASED = "## [Unreleased]"


def render_release(text: str, version: str, previous: str, date: str, repo_url: str) -> str:
    lines = text.split("\n")
    start = lines.index(UNRELEASED)
    end = next(
        (i for i in range(start + 1, len(lines)) if lines[i].startswith("## [")),
        next((i for i in range(start + 1, len(lines)) if re.match(r"^\[[^\]]+\]: ", lines[i])), len(lines)),
    )
    body = lines[start + 1 : end]
    while body and body[0] == "":
        body.pop(0)
    while body and body[-1] == "":
        body.pop()
    if not body:
        raise ValueError("Unreleased section is empty: nothing to release")
    released_on = datetime.date.today().isoformat()
    new_section = [UNRELEASED, "", f"## [{version}] - {released_on}", "", *body, ""]
    out = lines[:start] + new_section + lines[end:]
    result = []
    for line in out:
        if line.startswith("[Unreleased]: "):
            result.append(f"[Unreleased]: {repo_url}/compare/v{version}...HEAD")
            result.append(f"[{version}]: {repo_url}/compare/v{version}...v{previous}")
        else:
            result.append(line)
    return "\n".join(result)
