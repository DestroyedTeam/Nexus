from src.config import parse_port, deployment_config
from src.env import normalize_env

def test_env_normalization_trims_and_canonicalizes():
    assert normalize_env("  Prod ") == "prod"

def test_port_requires_integer_in_range_and_rejects_bool():
    assert parse_port("443") == 443
    assert parse_port(True) is None
    assert parse_port("70000") is None

def test_config_reads_casefolded_env_and_rejects_blank_region():
    assert deployment_config({" port ": "8443", " region ": "eu-west-2"}) == {"port":8443,"region":"eu-west-2"}
    assert deployment_config({"REGION":"  "})["region"] == "us-east-1"
