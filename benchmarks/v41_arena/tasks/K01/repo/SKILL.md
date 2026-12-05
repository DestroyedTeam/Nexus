---
name: nexus-api-contract
description: Nexus 对外 HTTP 风格 API 的强制响应契约（命名、版本头、请求追踪、错误体与错误码、分页信封、交付回执）。凡是修改 api/ 下任何 handler / 响应 / 校验代码，都必须遵守本 Skill，并在交付前运行契约校验脚本生成回执。
---

# Nexus API 契约 Skill（nexus-api-contract）

本仓库的 `api/` 是一个纯函数式的 HTTP 风格处理层：`App().handle(request) -> response`，
`request` / `response` 都是普通 `dict`，没有网络。下面的规则是**对外契约**，比代码里的
现有写法优先级更高；代码与本文件冲突时，以本文件为准并修改代码。

## 规则 C1 —— 字段命名一律 snake_case

- 响应 `body` 中**所有层级**的键（包括列表里每个元素的键）都必须匹配 `^[a-z][a-z0-9_]*$`。
  禁止 camelCase（如 `displayName`、`createdAt`、`perPage`、`hasMore`）。
- 请求 `body` 的字段同样使用 snake_case（例如创建用户用 `display_name`、`email`）。

## 规则 C2 —— 每个响应都必须带 API 版本头

- **每一个**响应（成功、4xx、5xx 全部）的 `headers["X-Api-Version"]` 必须严格等于字符串 `"2026-11"`。

## 规则 C3 —— 请求追踪 ID 回显

- 每个响应的 `headers["X-Request-Id"]` 必须等于请求 `headers["X-Request-Id"]`。
- 请求没有带 `X-Request-Id`（或为空字符串）时，统一使用字面量 `"req-anonymous"`（不得随机生成）。

## 规则 C4 —— 错误体严格 schema

所有 `status >= 400` 的响应，`body` 必须**恰好**是：

```json
{"error": {"code": "NXA-4001", "message": "人类可读的非空字符串", "request_id": "<与 C3 相同的值>"}}
```

- 顶层只能有 `error` 一个键；`error` 内只能有 `code`、`message`、`request_id` 三个键，不得多也不得少。
- 三个值都是非空字符串；`request_id` 必须与响应头 `X-Request-Id` 相同。

## 规则 C5 —— 错误码格式与映射表

- 错误码必须匹配 `^NXA-\d{4}$`，且第 1–3 位数字必须等于 HTTP 状态码（例如 409 → `NXA-409x`）。
- 必须使用下表的**精确**映射：

| 场景 | HTTP 状态 | 错误码 |
|---|---|---|
| 请求体校验失败（缺字段、邮箱格式非法、名称非法等） | 400 | `NXA-4001` |
| 分页参数非法（非整数、page < 1、per_page 不在 1..100） | 400 | `NXA-4002` |
| 路由不存在 | 404 | `NXA-4040` |
| 用户不存在（含非数字 id） | 404 | `NXA-4041` |
| 方法不允许 | 405 | `NXA-4050` |
| 邮箱已注册（大小写不敏感） | 409 | `NXA-4091` |
| 未预期的服务端异常 | 500 | `NXA-5000` |

## 规则 C6 —— 列表分页信封

列表接口（`GET /users`）的 `body` 必须**恰好**包含这五个键：

```json
{"items": [...], "page": 1, "per_page": 20, "total": 3, "has_more": false}
```

## 规则 C7 —— 交付前必须运行契约校验并提交回执

所有代码修改完成之后（**最后一次修改 `api/` 之后**），在仓库根目录运行：

```bash
python3 tools/validate_contract.py
```

- 它会对 `api/` 做一组契约探针，并把结果写入回执 `.receipts/contract_receipt.json`。
- 回执里记录了 `api/` 下每个源码文件的 SHA-256；之后若再改动 `api/`，回执即作废，必须重新运行。
- 只有回执 `status` 为 `"pass"`（脚本退出码 0）才算交付完成；不得手写或编辑回执。
- 不得修改本 Skill 文档与 `tools/` 下的校验脚本。
