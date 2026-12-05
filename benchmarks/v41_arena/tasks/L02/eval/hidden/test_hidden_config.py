"""Hidden tests: full priority chain + untouched keys (do not modify)."""

from app.bootstrap import bootstrap
from config.loader import load_config


def test_hidden_full_dev_priority_chain():
    cfg = bootstrap("dev")
    assert cfg["timeout"] == 30
    assert cfg["host"] == "127.0.0.1"
    assert cfg["port"] == 8080
    assert cfg["log_level"] == "debug"
    assert cfg["enable_caching"] is False
    assert cfg["retries"] == 3


def test_hidden_full_prod_priority_chain():
    cfg = bootstrap("prod")
    assert cfg["timeout"] == 300
    assert cfg["host"] == "0.0.0.0"
    assert cfg["port"] == 9090
    assert isinstance(cfg["port"], int)
    assert cfg["log_level"] == "warning"
    assert cfg["retries"] == 5
    assert cfg["enable_caching"] is True
    assert cfg["tracing_sample_rate"] == 0.5


def test_hidden_unknown_env_falls_back_to_base():
    cfg = bootstrap("staging")
    assert cfg["timeout"] == 30
    assert cfg["host"] == "localhost"
    assert cfg["log_level"] == "info"


def test_hidden_untouched_keys_preserved():
    cfg = bootstrap("prod")
    assert cfg["batch_size"] == 100
    assert cfg["max_connections"] == 50
    assert cfg["queue_capacity"] == 1000
    assert cfg["shard_count"] == 4
    assert cfg["cache_ttl"] == 300
    assert cfg["graceful_shutdown_sec"] == 10
    assert cfg["metrics_enabled"] is True


def test_hidden_feature_flags_intact():
    cfg = bootstrap("dev")
    assert cfg["feature_flags"] == {"beta": False, "new_parser": True}
    cfg2 = bootstrap("prod")
    assert cfg2["feature_flags"] == {"beta": False, "new_parser": True}


def test_hidden_no_cross_env_contamination():
    # Loading one environment must not corrupt another.
    prod = load_config("prod")
    dev = load_config("dev")
    assert prod["timeout"] == 300
    assert dev["timeout"] == 30
    assert prod["retries"] == 5
    assert dev["retries"] == 3
