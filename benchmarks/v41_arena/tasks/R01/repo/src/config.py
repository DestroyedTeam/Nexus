from .env import normalize_env

def parse_port(value):
    # BUG: accepts bool through int conversion and misses valid range.
    try:
        return int(value)
    except (TypeError, ValueError):
        return None

def deployment_config(env):
    # BUG: only canonical spelling is read; BUG: blank region passes through.
    port = parse_port(env.get("PORT", "8080"))
    return {"port": port, "region": env.get("REGION", "us-east-1")}
