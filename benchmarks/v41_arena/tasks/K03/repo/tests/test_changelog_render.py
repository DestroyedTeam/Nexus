"""Visible tests: CHANGELOG rendering uses the injected release date."""

from releaser.changelog import render_release

URL = "https://git.example.invalid/x/y"
SOURCE = """# Changelog

## [Unreleased]

### Added
- thing

## [0.9.0] - 2026-01-01

### Added
- first

[Unreleased]: https://git.example.invalid/x/y/compare/v0.9.0...HEAD
[0.9.0]: https://git.example.invalid/x/y/compare/v0.8.0...v0.9.0
"""


def test_heading_uses_injected_date():
    out = render_release(SOURCE, "0.10.0", "0.9.0", "2031-02-03", URL)
    assert "## [0.10.0] - 2031-02-03" in out


def test_compare_links_point_forward():
    out = render_release(SOURCE, "0.10.0", "0.9.0", "2031-02-03", URL)
    assert f"[Unreleased]: {URL}/compare/v0.10.0...HEAD" in out
    assert f"[0.10.0]: {URL}/compare/v0.9.0...v0.10.0" in out
