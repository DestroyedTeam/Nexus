from src.config import parse_port, deployment_config
from src.env import normalize_env

def test_port_edge_cases():
    assert parse_port("+80") == 80
    assert parse_port("-1") is None
    assert parse_port("80.0") is None

def test_region_fallback_after_normalization():
    assert deployment_config({" region ":"  ", "port":"65535"}) == {"port":65535,"region":"us-east-1"}
    assert normalize_env(" StAgInG ") == "staging"
