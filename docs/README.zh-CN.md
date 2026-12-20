# humhum 文档

[English](README.md) · [首页](../README.zh-CN.md) · [快速开始](../README.zh-CN.md#快速开始)

## 开始创作

| 我想做什么 | 从这里开始 |
| --- | --- |
| 写一段旋律，比较两个版本，导出第一份总混 | [第一个工程](guides/first-project.zh-CN.md) |
| 和桌面助手一起改副歌 | [和 Agent 一起编曲](guides/arranging-with-an-agent.zh-CN.md) · [选择模型与控制音频发送范围](guides/agent-models.zh-CN.md) |
| 通过 Codex、Claude Code 等 MCP 客户端编曲 | [无界面接入](guides/headless-mcp.zh-CN.md) · [MCP 调用示例](../scripts/release/MCP.zh-CN.md) |
| 找音色、加效果或制作歌声 | [乐器、效果器与虚拟歌手](guides/sound-sources.zh-CN.md) · [音乐知识库](guides/music-knowledge.zh-CN.md) |
| 核对 Agent 具体改了什么 | [时间轴导航、操作回执与试听](development/studio-ux.zh-CN.md) |

## 理解和扩展 humhum

- **Agent** · [执行与审批](architecture/agent-harness.zh-CN.md) · [工具参考](agent/tools.zh-CN.md) · [脚本接口](agent/script.zh-CN.md)
- **编曲实验** · [对比五种音乐组织方式](architecture/composition-lab.zh-CN.md) · [评估一次改编](research/arrangement-evaluation.zh-CN.md) · [离线查阅实验记录](../scripts/release/research/README.zh-CN.md)
- **VST3** · [开发适配器](guides/adapter-development.zh-CN.md) · [适配器协议](protocols/vst3-adapter.zh-CN.md)
- **引擎** · [架构与源码导航](architecture/overview.zh-CN.md) · [存储与路径](development/STORAGE.zh-CN.md) · [数值写入](development/NUMERIC.zh-CN.md)
- **桌面端** · [快捷键与命令系统](architecture/keyboard-shortcuts.zh-CN.md) · [界面语言](development/i18n.zh-CN.md) · [构建便携版](development/portable.zh-CN.md) · [外部 Agent 入口](../AGENTS.zh-CN.md)

## 设计草案

- [审听模式](architecture/review-mode/README.zh-CN.md) · 后续讨论，候选键位独立于本期快捷键方案。

## 参与贡献

[贡献者声明与测试](../CONTRIBUTING.zh-CN.md) · [工程指南](development/engineering.zh-CN.md) · [授权范围](../README.zh-CN.md#许可) · [第三方声明](../THIRD_PARTY_NOTICES.zh-CN.md) · [安全说明](../SECURITY.zh-CN.md) · [变更记录](../CHANGELOG.zh-CN.md)

英文指南使用 `*.md`，简体中文版在同一目录使用 `*.zh-CN.md`。请同步维护两版正文和链接。仓库入口、GitHub 模板、上游许可原文和随便携版分发的说明保留在读者或工具需要的位置。
