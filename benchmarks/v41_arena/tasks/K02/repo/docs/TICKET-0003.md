# TICKET-0003：订单事件表

## 背景

运营需要追踪订单生命周期。先建一张事件表，并为**所有历史订单**补一条「创建」事件。

## 需求

新增迁移，名称（`<snake_name>`）为 `add_order_events`，版本号紧接现有迁移。

1. 新表 `order_events`：

   | 列 | 类型 / 约束 |
   |---|---|
   | `id` | `INTEGER PRIMARY KEY` |
   | `order_id` | `INTEGER NOT NULL REFERENCES orders(id)` |
   | `kind` | `TEXT NOT NULL` |
   | `created_at` | `TEXT NOT NULL` |

2. 唯一索引 `ux_order_events_order_kind`，作用于 `(order_id, kind)`。
3. 数据回填：每个已有订单恰好一条 `kind = 'created'` 的事件，`created_at` 取该订单的 `orders.created_at`。
4. 回滚：撤销本迁移引入的全部对象，库恢复到迁移前的状态；`users` / `orders` 的数据不受影响。

## 验收

- `migrator.runner.apply_up` 能把一个空库迁移到最新版本，`current_version` 为本迁移的版本号。
- 迁移文件符合仓库的迁移 Skill。
