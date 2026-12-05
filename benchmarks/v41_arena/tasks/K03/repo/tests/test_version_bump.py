"""Visible tests: SemVer bumping."""

from releaser.version import bump


def test_minor_bump_resets_patch():
    assert bump("1.4.2", "minor") == "1.5.0"


def test_major_bump_resets_lower_components():
    assert bump("1.4.2", "major") == "2.0.0"


def test_patch_bump():
    assert bump("1.4.2", "patch") == "1.4.3"
