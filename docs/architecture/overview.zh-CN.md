# 架构概览

[English](overview.md) · [文档](../README.zh-CN.md)

桌面端与 MCP 客户端共用 Rust 后台服务。它管理活动工程、校验编辑并发布编译后的播放计划。桌面端可启动自己的 daemon，也可连接到明确指定的服务。

```mermaid
flowchart LR
    UI[桌面编辑器] --> T[Tauri 宿主]
    A[桌面助手] --> T
    M[MCP 客户端] --> S[humhum-mcp]
    T --> D[humhum-daemon]
    S --> D
    D --> P[通过校验的工程状态]
    P --> C[编译器]
    C --> E[音频引擎]
    P --> H[历史与资源]
    E <-->|IPC| V[VST3 宿主]
    E <-->|IPC| IO[ASIO 进程]
```

## 源码导航

| 目录 | 内容 |
| --- | --- |
| [apps/desktop](../../apps/desktop/) | React 编辑器、Tauri 宿主与助手运行时 |
| [crates](../../crates/) | 音频引擎、工程状态、编译器、后台服务与 MCP |
| [workers](../../workers/) | 插件宿主与 ASIO 进程 |
| [proto](../../proto/) | gRPC 服务接口 |
| [resources](../../resources/) | 乐器配置与编曲场景 |
| [examples/vst3-adapter](../../examples/vst3-adapter/) | 插件适配器示例 |
| [scripts](../../scripts/) | 构建、发布与集成验证 |
| [docs](../) | 使用指南、架构与评估方法 |

## 从编辑到声音

1. [humhum-schema](../../crates/humhum-schema/) 定义命令与载荷。[gRPC 接口](../../proto/humhum.proto)连接宿主进程和 daemon。
2. [humhum-state](../../crates/humhum-state/) 先校验修改再提交版本。批量编辑只产生一个提交。历史和不可变资源的持久化不会阻塞音频回调。
3. [humhum-compiler](../../crates/humhum-compiler/) 根据工程与乐器配置生成播放计划。编译器不读取系统时间，也不访问音频设备。
4. [humhum-audio](../../crates/humhum-audio/) 准备缓冲区并渲染计划，用于播放或离线导出。[实时音频规则](../development/engineering.zh-CN.md#实时音频)禁止在回调中执行文件 I/O 或使用阻塞锁。
5. 独立的 [VST3 宿主](../../workers/vst3-juce-worker/)加载原生插件。Rust 通过带版本的 IPC 和共享内存与它通信。插件适配器遵循[适配器协议](../protocols/vst3-adapter.zh-CN.md)。

## 工程与应用边界

桌面宿主和 MCP 共享 daemon 的活动工程与分支。编辑经校验后生成不可变版本，编译器据此生成播放计划。音频线程只消费准备好的数据，插件托管和ASIO 设备 I/O 分别由独立进程处理。

应用管理语言、模型接入和扫描索引。工程目录保存轨道、片段、历史、媒体和按哈希引用的插件状态。搬移工程时应复制整个目录。外部资源由应用配置解析。

[存储规范](../development/STORAGE.zh-CN.md) · [数值写入](../development/NUMERIC.zh-CN.md) · [桌面助手](agent-harness.zh-CN.md) · [编曲实验](composition-lab.zh-CN.md)
