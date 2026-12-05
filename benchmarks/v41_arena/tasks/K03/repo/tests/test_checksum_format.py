"""Visible test: SHA256SUMS format required by the repository release Skill."""

import hashlib

from releaser.checksums import format_sha256sums


def test_sha256sums_two_spaces_sorted_trailing_newline(tmp_path):
    b = tmp_path / "b-1.0.0.tar.gz"
    a = tmp_path / "a-1.0.0.whl"
    b.write_bytes(b"bbb")
    a.write_bytes(b"aaa")
    text = format_sha256sums([b, a])
    expected = (
        f"{hashlib.sha256(b'aaa').hexdigest()}  a-1.0.0.whl\n"
        f"{hashlib.sha256(b'bbb').hexdigest()}  b-1.0.0.tar.gz\n"
    )
    assert text == expected
