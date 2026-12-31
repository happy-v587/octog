<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# 配置参考

主服务启动时读取环境变量。校验智能体时，可以另行指定插件目录，任务保存位置不受影响。

## 默认配置

| 变量 | 默认值 | 用途 |
| --- | --- | --- |
| `OCTOG_DATA_DIR` | `~/.octog/workspace` | 服务数据和独占目录租约 |
| `OCTOG_HOME` | `~/.octog` | 校验器查找用户插件目录的上级路径 |
| `OCTOG_SERVICE_BIND` | `127.0.0.1:8080` | 本地监听地址 |
| `OCTOG_SERVICE_SHUTDOWN_TIMEOUT_MS` | `10000` | 关闭等待时间，单位为毫秒 |

同时启动两个实例时，数据目录和监听地址都要不同。服务没有内置身份认证和 TLS，请只监听回环地址。

## 选择引擎

`OCTOG_ENGINE_CHAT` 指定交互引擎，`OCTOG_ENGINE_TASK` 指定后台引擎。两者都使用以 `acp:` 或 `llm:` 开头的 ID。备用引擎分别由 `OCTOG_ENGINE_FALLBACK_CHAT` 和 `OCTOG_ENGINE_FALLBACK_TASK` 指定。

直连模型时，端点和模型名必须一起填写。下面的例子假定进程环境中已经有名为 `OPENAI_API_KEY` 的变量。

```bash
export OCTOG_LLM_BASE_URL=https://api.openai.com/v1
export OCTOG_LLM_MODEL=gpt-4o
export OCTOG_LLM_PROVIDER=openai
export OCTOG_LLM_API_KEY_ENV=OPENAI_API_KEY
```

最后一行填写的是**变量名**。不要把密钥值写进项目文件。配置模型供应商不会改变[创建任务](/zh/blog/task-lifecycle)的行为。

## 可选的 YAML 配置

`OCTOG_SIGNAL_SOURCES_FILE` 指向一个严格校验的 YAML 文件，用来声明外部信号和可选策略。出现未知字段时服务会拒绝启动。监管器通过 `--config` 读取另一份独立的 YAML 文件。

[完整配置参考](https://github.com/octog/octog/blob/main/docs/CONFIGURATION.zh-CN.md)
