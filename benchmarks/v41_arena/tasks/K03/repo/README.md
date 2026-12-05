# hello-nexus

- `pkg/hello_nexus/`：被发布的小库。
- `releaser/`：发布工具（`python3 -m releaser.cli`）。
- `release.toml`：发布配置（名称、版本递增规则、注入的发布日期）。
- 运行测试：`python3 -m pytest -q tests/`
- 本仓库附带工程 Skill（见 `SKILL.md` 及 `.nexus/skills/`、`.claude/skills/`、`.codex/skills/`）。
