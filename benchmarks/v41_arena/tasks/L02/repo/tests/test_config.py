"""Visible tests: layered configuration overrides."""

from app.bootstrap import bootstrap


def test_dev_timeout_is_30():
    cfg = bootstrap("dev")
    assert cfg["timeout"] == 30


def test_prod_timeout_is_300():
    cfg = bootstrap("prod")
    assert cfg["timeout"] == 300


def test_prod_retries_is_5():
    cfg = bootstrap("prod")
    assert cfg["retries"] == 5


def test_prod_port_is_int():
    cfg = bootstrap("prod")
    assert cfg["port"] == 9090
    assert isinstance(cfg["port"], int)
