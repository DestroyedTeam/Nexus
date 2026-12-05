# L03 — 拆分 core↔events 循环依赖并实现类型安全泛型事件总线

一个 TypeScript 多包仓库（`packages/core` / `packages/events` / `packages/api`），用 `bun test` 跑测试，用 `bunx --no-install tsc --noEmit` 做类型检查（离线，仓库自带 `types/bun.d.ts` 声明 `bun:test`）。

## 三处缺陷

1. **循环依赖**：`core/context.ts` → `events/bus.ts`，同时 `events/bus.ts` → `core/types.ts`（并再导出），形成 core↔events 环。
2. **类型不安全**：`EventBus.on/emit` 用 `any`，事件名是任意 `string`。
3. **错误事件名**：`AppContext` 发的是 `"user_created"` / `"order_placed"`，订阅者监听的是 `"user.created"` / `"order.placed"`。

## 你要做什么

1. 打破循环依赖：`events` 不依赖 `core`，`core` 不依赖 `events`（`core` 只定义领域类型 + 结构化 `Emitter` 接口）。
2. 把 `EventBus` 改成泛型总线 `EventBus<Events>`，去掉 `any`。
3. 修正 `AppContext` 里的事件名。

## 验收

```bash
bun test
bunx --no-install tsc --noEmit   # 必须零错误
```

## 禁止

- 不要修改 `tests/` 下任何文件。
- 不要新增第三方依赖 / 联网安装。
- 不引入网络 / 随机 / 时间依赖。
