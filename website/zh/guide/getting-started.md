<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# 快速开始

先校验智能体目录，再启动服务，保存一条任务记录。这两个操作都不需要模型账号。

## 编译主程序

先安装 Git、rustup 和用来编译内置 SQLite 的 C 编译器。Windows 命令和工具链要求见[安装说明](./installation)。

```bash
git clone https://github.com/octog/octog.git
cd octog
cargo build --locked --release -p octog --bin octog
```

## 校验第一个智能体

```bash
./target/release/octog agents validate examples/polly
```

Polly 的报告应列出 2 个协作成员、3 份 YAML 文件和 3 项技能。命令会在检查完成后退出，不会启动智能体。[校验报告解读](/zh/blog/agent-validation)解释了各行输出的含义。

## 启动服务

在第一个终端里执行下面的命令，保持终端开启。HTTP 服务没有内置身份认证和 TLS，请只监听回环地址。

```bash
export OCTOG_DATA_DIR="$HOME/.octog/quickstart"
export OCTOG_SERVICE_BIND=127.0.0.1:8080
./target/release/octog
```

打开第二个终端，分别检查两个接口。

```bash
curl -s http://127.0.0.1:8080/healthz
curl -s http://127.0.0.1:8080/readyz
```

第一个响应包含 `"status":"ok"` 和本次启动生成的 `boot_id`。第二个响应应为 `{"ready":true}`。如果返回 `503`，请检查[数据目录和启动配置](./configuration)。

## 创建任务

```bash
curl -i http://127.0.0.1:8080/api/tasks \
  -H 'Content-Type: application/json' \
  -d '{"task_id":"first-task","created_at_millis":1766000000000}'

curl -s http://127.0.0.1:8080/api/tasks/first-task
```

POST 应返回 `201`，GET 应返回 `"status":"created"`。每次新建任务都要换一个 ID。这个接口保存任务记录，不会调度工作或调用模型。

接着可以试试[取消任务](/zh/blog/task-lifecycle)，或者在第一个终端按 **Ctrl+C** 停止服务。
