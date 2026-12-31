<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# 插件开发

启动器插件描述如何通过标准输入输出启动一个 ACP 进程。即使没安装智能体，也可以测试插件发现流程。在仓库根目录下新建 `demo/` 目录，放入下面两个文件。

## 声明启动器

把这段内容保存到 `demo/.octog/plugins/editor/plugin.yaml`。这里故意用了一个虚构的命令，方便观察清单格式正确和启动器已安装之间的区别。

```yaml
id: acp:editor
transport: acp-stdio
command: example-editor
```

## 在智能体配置中引用插件

创建 `demo/config.yaml`，填写与插件一致的启动器 ID。

```yaml
spec_version: 1
name: demo
description: Check a local launcher
executor:
  type: omnigent
  config:
    harness: acp:editor
prompt: Summarize the change.
os_env:
  cwd: .
spawn: false
async: false
cancellable: false
timers: false
```

## 启用工作区插件

```bash
./target/release/octog agents validate demo \
  --enable-workspace-plugin demo/.octog/plugins/editor
```

如果搜索路径中没有 `example-editor`，报告会显示 `binary-missing`，但校验仍然通过。校验器已成功读取清单，没有执行任何外部程序。

去掉参数再试一次。如果没有在其他地方启用该插件，校验器会提示找不到启动器，退出码为 `1`。把插件放进工作区目录本身不会授予加载权限。

## 适用范围

用户插件放在 `$OCTOG_HOME/plugins` 下。命令行显式指定的路径优先级最高，其次是配置允许的工作区路径，最后才是用户默认目录。清单不能声明 MCP 服务或工具。支持的字段见[插件发现规则](https://github.com/octog/octog/blob/main/src/adapters/engines/acp/plugin.rs)。
