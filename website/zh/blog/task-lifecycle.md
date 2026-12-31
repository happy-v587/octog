---
title: 任务为什么一直停在 created？
description: 发请求创建任务，读一次响应，再取消它。沿着这条路径看看，请求在哪一步返回，为什么引擎没有运行。
date: "2026-12-31"
---

<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# 任务为什么一直停在 created？

发出请求，服务返回 `201 Created`。等了一分钟，状态还是 `created`。这时换模型配置也没用。这个接口负责保存一条任务记录，写入完成就返回了。

## 先读第一次响应

[启动本地服务](/zh/guide/getting-started)，选一个没用过的任务 ID。下面使用固定的示例时间戳，单位是毫秒。

```bash
curl -i http://127.0.0.1:8080/api/tasks \
  -H 'Content-Type: application/json' \
  -d '{"task_id":"draft-1","created_at_millis":1766000000000}'
```

看响应就能知道这次保存了什么。

```json
{
  "task_id": "draft-1",
  "status": "created",
  "created_at_millis": 1766000000000,
  "updated_at_millis": 1766000000000
}
```

创建时间和更新时间相同。继续轮询也等不到模型输出。看一下 [TaskManager](https://github.com/octog/octog/blob/main/src/runtime/task_manager.rs) 的创建流程，它先校验 ID 和时间戳，再指定初始状态，最后调用存储层。整个过程没有向引擎传入提示词，也没有调度工作。

## 这条记录能拿来做什么？

先取消任务，再用同一个 ID 查询。

```bash
curl -i http://127.0.0.1:8080/api/tasks/draft-1/cancel \
  -H 'Content-Type: application/json' \
  -d '{"cancelled_at_millis":1766000005000}'

curl -s http://127.0.0.1:8080/api/tasks/draft-1
```

取消成功会返回 `200`，随后查询能看到 `cancelled`。用相同的数据目录重启服务，再执行一次 GET，记录依然存在。

## 两个客户端同时取消会怎样？

只有一个请求能把状态从 `created` 改为 `cancelled`。如果两个请求读到的都是 `created`，后写入的请求会收到 `409`。如果第二个请求读取时任务已经取消，再次取消属于非法状态变更，返回 `422`。此时应该先查最新记录，再决定下一步怎么做。即使第二个请求的时间戳更晚，也无法覆盖已经完成的状态变更。

任务 ID 规则、其他响应码和请求格式见 [HTTP API](https://github.com/octog/octog/blob/main/docs/API.zh-CN.md)。
