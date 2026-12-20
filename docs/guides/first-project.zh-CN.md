# 第一个工程

[English](first-project.md) · [文档](../README.zh-CN.md)

1. 从完整便携目录启动桌面端，选择简体中文或英文。以后切换语言时，已有的轨道名和消息会保留原文。
2. 新建空白工程，添加使用内置钢琴的乐器轨和 MIDI 片段，在钢琴卷帘画几枚音符，也可以导入自己的 MIDI 文件。
3. 播放并观察轨道和总线电平。没有输出设备时，可以使用离线导出。
4. 保存工程，创建检查点，再尝试另一种旋律。通过历史记录比较两个版本，确认后导出总混。
5. 搬迁前关闭工程，复制包含 `project.humhum`、媒体、状态对象和历史的整个目录。外部插件和声库需要单独安装。

如需隔离试用，可在首次启动前于程序旁创建空的 `portable.flag`。该副本会在同级的 `data/` 和 `projects/` 中保存个人配置与工程，请勿将使用过的副本公开分发。

想和桌面助手一起尝试一次局部修改，可以参考[和 Agent 一起改一段副歌](arranging-with-an-agent.zh-CN.md)。也可以用[本机示例](../architecture/composition-lab.zh-CN.md)体验无需模型的实验流程。

[存储规范](../development/STORAGE.zh-CN.md) · [发布与启动](../development/portable.zh-CN.md) · [MCP 编曲指南](../../scripts/release/MCP.zh-CN.md)
