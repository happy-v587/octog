<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# 参与贡献

第一次参与时，可以先提供一个能复现问题的例子。写清命令、预期行为、实际结果、操作系统和提交版本。分享前去掉凭据、提示词、模型输出和私有路径。

## 选择切入点

- 遇到异常行为时，先查[已有问题](https://github.com/octog/octog/issues)，再给出能复现问题的最小示例。
- 增加新能力时，先走 [RFC 流程](https://github.com/octog/octog/blob/main/docs/rfcs/README.md)确定契约，再开始实现。
- 修正文档时，同步更新中英文版本，在当前代码上实际运行示例。

## 验证改动

修复可复现的缺陷时，先写一条能失败的回归测试。运行[本地检查](./building)，准确记录哪些检查通过了。用脚本模拟启动器可以验证运行时如何处理响应。真实智能体的行为要另行验证。

## 私下报告敏感问题

请按照[私下报告流程](https://github.com/octog/octog/blob/main/SECURITY.md)提交。不要在公开讨论中披露敏感细节。

[贡献指南](https://github.com/octog/octog/blob/main/CONTRIBUTING.md)
