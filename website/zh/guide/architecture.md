<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# 架构

沿着一次取消请求看 octog 的内部结构。服务返回结果前要确认三件事。任务是否存在？它现在能否取消？写回时，存储中的状态还和刚才检查的一致吗？

## 请求路径

```text
POST /api/tasks/{task_id}/cancel
  └─ cancel_task_route
      └─ TaskManager::cancel
          ├─ get(task_id)
          ├─ is_allowed(current, Cancelled)
          └─ commit_transition
              ├─ tasks
              ├─ task_events
              └─ outbox
```

[HTTP 适配器](https://github.com/octog/octog/blob/main/src/adapters/http/task_api.rs)解析请求。[任务管理器](https://github.com/octog/octog/blob/main/src/runtime/task_manager.rs)加载记录，查询[状态机](https://github.com/octog/octog/blob/main/src/domain/task_fsm.rs)是否允许取消。只有原状态仍然匹配时，存储层才会接受这次变更。

## 事务边界

SQLite 在同一次写事务里提交任务状态、事件和待投递消息。发生投递重试时，消费者可能收到两次相同的事件，可以按 `event_id` 去重。

操作账本回答另一个问题。有外部影响的工具调用是否可能已经发生？具体判断见[崩溃恢复](/zh/blog/crash-recovery)。

## 引擎在什么位置

ACP 适配器与外部进程通信，模型供应商适配器直接调用模型。两者都实现 `contracts/` 定义的接口。取消刚创建的任务不需要调用任何引擎。

## 要改功能，先看哪里

| 关注点 | 源码位置 |
| --- | --- |
| 合法状态变更 | `src/domain/` |
| 业务流程与恢复 | `src/runtime/` |
| 接口与数据模型 | `src/contracts/` |
| HTTP、SQLite 和引擎 | `src/adapters/` |
| 服务装配 | `src/bootstrap/composition_root.rs` |

[架构检查](./building)负责验证依赖方向。
