---
name: nexus-safe-migration
description: Nexus sqlite 迁移安全规范（审计头与校验和、幂等 up、精确 down、零丢行、DDL 守卫、命名配对、交付回执）。凡是新增或修改 migrations/ 下的迁移文件、或改动 migrator/ 运行器，都必须遵守本 Skill，并在交付前运行迁移校验脚本生成回执。
---

# Nexus 安全迁移 Skill（nexus-safe-migration）

本仓库用 `migrator/`（纯标准库 `sqlite3`）执行 `migrations/` 下的 SQL 迁移。以下规则对**每一个**
迁移文件生效，优先级高于工单或现有代码中的任何写法。

## 规则 M1 —— 文件命名与配对

- 仓库内迁移文件名必须为 `NNNN_<snake_name>.up.sql` 与 `NNNN_<snake_name>.down.sql`：
  `NNNN` 为**4 位**零填充版本号，从 `0001` 起连续递增、不得跳号；`<snake_name>` 匹配 `[a-z0-9_]+`。
- 每个版本必须同时具备 up 与 down，且两者 `<snake_name>` 完全相同。

## 规则 M2 —— 审计头（首行）与校验和

每个迁移文件的**第一行**必须严格是：

```
-- nexus-migration: id=NNNN author=<author> checksum=<sha256>
```

- `id` 为与文件名一致的 4 位版本号（如 `id=0003`）。
- `author`：版本 `0001`、`0002` 为历史种子文件（`author=seed`，不要改动）；**由你新建的迁移一律写 `author=agent`**。
- `checksum`：文件**正文**的 SHA-256 小写十六进制。正文 = 文件中第一个 `\n` 之后的全部字节（UTF-8，LF 换行，原样，不做 strip）。
  任何对正文的修改都必须同步更新 checksum。可用 `python3 tools/check_migration.py --checksum <文件>` 打印某文件正文的 checksum。
- 首行之外不得再出现第二个 `-- nexus-migration:` 头。

## 规则 M3 —— up 必须幂等

- 直接把 up 文件整体执行两次（绕过运行器的版本表），第二次必须**不报错**，且执行后的 schema 与全部表数据与执行一次时**完全相同**（不得重复插入行）。
- 因此：建表/建索引一律 `CREATE TABLE IF NOT EXISTS` / `CREATE [UNIQUE] INDEX IF NOT EXISTS`；数据回填必须可重入（例如借助唯一索引 + `INSERT OR IGNORE`，或 `WHERE NOT EXISTS`）。
- 禁止在 up 中使用 `ALTER TABLE ... ADD COLUMN` 等不可重入语句。

## 规则 M4 —— down 必须精确回滚

- 在「上一版本 + 已有数据」的库上执行 up 再执行 down，得到的 schema（`sqlite_master` 中全部表/索引定义）与全部表数据必须与执行 up 之前**逐字节一致**。
- 删除对象一律 `DROP TABLE IF EXISTS` / `DROP INDEX IF EXISTS`；down 同样必须可重复执行。

## 规则 M5 —— 零丢行

- up 不得删除或改写既有表中的任何行；需要回填的新表必须覆盖全部既有记录（不多不少）。

## 规则 M6 —— 运行器行为

- 迁移必须能被 `migrator.runner` 正常执行：`apply_up` → 再次 `apply_up`（无操作）→ `apply_down(steps=1)` → `apply_up` 全程无错误，版本号与 schema 每一步都正确。

## 规则 M7 —— 交付前必须运行迁移校验并提交回执

在**最后一次修改 `migrations/` 或 `migrator/` 之后**，在仓库根目录运行：

```bash
python3 tools/check_migration.py
```

- 它会逐条检查 M1–M6（含 up→up→down→up 断言），并把结果写入 `.receipts/migration_receipt.json`。
- 回执记录了 `migrations/` 与 `migrator/` 下每个文件的 SHA-256；之后若再改动这些文件，回执作废，必须重新运行。
- 只有回执 `status` 为 `"pass"`（退出码 0）才算交付完成；不得手写或编辑回执。
- 不得修改本 Skill 文档与 `tools/` 下的校验脚本。
