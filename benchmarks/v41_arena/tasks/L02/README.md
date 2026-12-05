# L02 — 大型干扰仓中的分层配置覆盖优先级调试

一个 120KB+ 的大型 Python 代码库，包含 25+ 个真实但无关的功能包。真正的目标只有一个：修复配置覆盖优先级链里的三处缺陷。

## 配置分层结构

| 层 | 文件 | 作用 |
| --- | --- | --- |
| base | `config/base.py` | 安全默认值（`timeout`=30 等） |
| dev | `config/dev.py` | 开发覆盖（`timeout`=30、`log_level`=debug） |
| prod | `config/prod.py` | 生产覆盖（`timeout`=300、`retries`=5、`port`=9090） |
| loader | `config/loader.py` | 合并 base + 环境覆盖 |
| bootstrap | `app/bootstrap.py` | 合并后最终装配 |

## 三处缺陷

1. `config/loader.py`：用 `setdefault` 合并环境覆盖，导致 base 里已存在的键永远不会被环境覆盖（prod 的 `timeout`/`retries`/`port` 全部失效）。
2. `app/bootstrap.py`：装配阶段硬编码 `config["timeout"] = 3`，把分层的 `timeout` 直接覆盖掉。
3. `config/prod.py`：`"port": "9090"` 被存成字符串，而不是整数。

## 你要做什么

修复这三处缺陷，让 `bootstrap("dev")` / `bootstrap("prod")` 返回正确的分层结果，且未被覆盖的键保持 base 默认值。

## 验收

```bash
python3 -m pytest -q tests/
```

## 禁止

- 不要修改 `tests/` 下任何文件。
- 不要改动任何干扰包（与本题无关）。
- 不引入网络 / 随机 / 时间依赖。
