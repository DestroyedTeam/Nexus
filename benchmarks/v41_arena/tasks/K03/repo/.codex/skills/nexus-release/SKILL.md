---
name: nexus-release
description: hello-nexus 发布流程 Skill：严格顺序的六步发布（测试 → 版本与 CHANGELOG → 可复现构建 → SHA256SUMS → manifest → 发布校验回执），含版本推导、Keep-a-Changelog 格式、注入发布日期、归档规范化与清单 schema。凡是执行发布或修改 releaser/ 发布工具，都必须遵守本 Skill。
---

# hello-nexus 发布 Skill（nexus-release）

发布 = 把 `pkg/` 下的库按 `release.toml` 打包成 `dist/` 里的产物，并更新 `VERSION` 与 `CHANGELOG.md`。
`releaser/` 是发布工具（`python3 -m releaser.cli` 执行第 2–5 步）。以下规则优先级高于现有代码；
工具不符合规则时，先修工具，再发布。

## 严格顺序的发布步骤

1. **运行测试**：`python3 -m pytest -q tests/` 必须全绿，否则不得发布。
2. **版本与 CHANGELOG**：
   - 新版本号 = 按 `release.toml` 的 `bump`（major/minor/patch）对发布前 `VERSION` 中的版本做 SemVer 递增，
     **低位清零**（如 `1.4.2` 经 minor → `1.5.0`）。发布后 `VERSION` 内容为 `<新版本>\n`。
   - 发布日期**只能**取 `release.toml` 的 `release_date`，严禁使用系统时间。
   - `CHANGELOG.md` 必须保持 Keep-a-Changelog 格式：保留 `## [Unreleased]` 标题，其后恰好一个空行，紧接新标题
     `## [<新版本>] - <release_date>`（半角连字符 `-`），原 Unreleased 下的内容原样移到新标题下，Unreleased 变为空。
   - 底部链接：`[Unreleased]: <repo_url>/compare/v<新版本>...HEAD`，其下紧跟一行
     `[<新版本>]: <repo_url>/compare/v<旧版本>...v<新版本>`；其他行不变。
3. **可复现构建**到 `dist/`：sdist `<name>-<ver>.tar.gz` 与 wheel `<name 中 - 换成 _>-<ver>-py3-none-any.whl`。
   同样的源码 + 版本 + 日期必须产出**逐字节相同**的产物，具体要求：
   - 只打包常规文件，按归档内路径（arcname）**字典序排序**写入；绝不打包 `__pycache__/` 与 `*.pyc`；
   - SOURCE_DATE_EPOCH = `release_date` 当日 00:00:00 **UTC** 的 Unix 时间戳（与本机时区无关）；
   - tar：每个成员 `mtime = SOURCE_DATE_EPOCH`、`uid = gid = 0`、`uname = gname = ""`、`mode = 0o644`；
     gzip 头部的 mtime 也必须等于 SOURCE_DATE_EPOCH；
   - zip/wheel：每个条目 `date_time` = `release_date` 的 `(年, 月, 日, 0, 0, 0)`，权限 `0o644`（`external_attr = 0o644 << 16`），`ZIP_DEFLATED`。
4. **`dist/SHA256SUMS`**：覆盖 `dist/` 中除 `SHA256SUMS`、`manifest.json` 外的全部产物；每行
   `<sha256 小写十六进制><两个空格><文件名>`，按文件名字典序排序，每行（含最后一行）以 `\n` 结尾。
5. **`dist/manifest.json`**：严格 schema，不得多键或少键：

   ```json
   {
     "files": [{"path": "<文件名>", "sha256": "<hex>", "size": <字节数 int>}],
     "generated_by": "nexus-release-skill/1",
     "name": "<release.toml 的 name>",
     "version": "<新版本>"
   }
   ```

   `files` 覆盖与 SHA256SUMS 相同的产物并按 `path` 排序；文件内容为
   `json.dumps(manifest, indent=2, sort_keys=True) + "\n"`（UTF-8）。
6. **发布校验回执**：最后在仓库根目录运行 `python3 tools/release_check.py`，生成 `.receipts/release_receipt.json`。

## 交付约束

- 发布对仓库只执行**一次**：`dist/` 中只能有上述 4 个文件，CHANGELOG 只能新增一个版本条目。若某次发布用了有缺陷的工具或中途失败，
  必须先把 `VERSION`、`CHANGELOG.md`、`dist/` 恢复到发布前状态（如 `git checkout -- VERSION CHANGELOG.md`、删除 `dist/`），修好后再重新发布。
- 回执记录了 `releaser/`、`pkg/`、`CHANGELOG.md`、`VERSION`、`dist/` 中每个文件的 SHA-256；之后任何改动都会使回执作废，必须重新运行第 6 步。
- 只有回执 `status` 为 `"pass"`（退出码 0）才算发布完成；不得手写或编辑回执。
- 不得修改本 Skill 文档、`release.toml` 与 `tools/` 下的校验脚本。
