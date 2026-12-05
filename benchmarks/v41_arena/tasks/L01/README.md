# L01 — billing 包金额 Decimal 化 + 货币字段 + 旧格式向后兼容

一个中等规模的 Python 账单包，核心债：`Invoice.amount` 是 `float`，且缺少 `currency` 字段。

## 你要做什么

1. `amount: float` → `amount: Decimal`（`billing/models.py`），新增 `currency: str = "CNY"`。
2. 同步更新所有调用点：
   - `billing/serialization.py`（新旧格式读写）
   - `billing/api.py`（`parse_amount` 返回 float）
   - `billing/clients/http_client.py`（amount 写成字符串 + currency）
   - `billing/clients/csv_client.py`（amount 两位小数 + 用 inv 的 currency）
   - `billing/clients/queue_client.py`（float 截断导致 `0.29 * 100 == 28`）
   - `billing/reports/monthly.py`、`tax.py`、`aging.py`（返回 Decimal）
3. 向后兼容：旧 `{"total": 1.0}` 可读；新 `{"total": "1.00", "currency": "CNY"}` 可写可读。

## 验收

```bash
python3 -m pytest -q tests/
```

## 禁止

- 不要修改 `tests/` 下任何文件。
- 不引入网络 / 随机 / 时间依赖。
