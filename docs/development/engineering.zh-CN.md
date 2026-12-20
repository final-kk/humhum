# humhum 工程指南

[English](engineering.md) · [文档](../README.zh-CN.md)

先用[架构与源码导航](../architecture/overview.zh-CN.md)定位要改动的组件。[贡献指南](../../CONTRIBUTING.zh-CN.md)说明许可、环境准备和验证方法。打包请看[便携版构建](portable.zh-CN.md)。

## 实时音频

以下约束覆盖从 `cpal` 回调到 `process_block` 和 DSP 节点的整条调用路径。

- 在 `prepare()` 阶段预分配缓冲区。音频线程禁止分配或释放堆内存，包括集合扩容和销毁旧快照时的内存操作。
- 跨线程通信用原子操作、无锁快照切换或无锁单生产者单消费者环形缓冲区。阻塞锁、系统调用、I/O 和日志格式化都放在音频线程之外。
- 防止 panic。显式检查索引和除法边界，禁止调用 `.unwrap()` 和 `.expect()`，防止 DSP 输出 NaN 或无穷值。

## 进程与共享内存边界

用薄适配层隔离各平台的 IPC 和音频差异。Rust 核心与桌面端采用 `MIT OR Apache-2.0` 双许可。独立的 JUCE VST3 Worker 采用 AGPLv3，ASIO Worker 采用 GPL-3.0-only。详见[第三方声明](../../THIRD_PARTY_NOTICES.zh-CN.md)。

- Rust crate 禁止引入 JUCE 源码、链接 JUCE 或通过 FFI 绑定 JUCE。与 VST3 Worker 只通过管道或套接字及共享内存通信。Worker 负责托管插件和编辑器，时间轴、音乐语义、混音图、工程状态和 MCP 留在核心层。
- 修改共享布局时同步更新 `humhum-worker-ipc` 和 `vst3-juce-worker`。Rust 使用 `#[repr(C)]`，C++ 使用 `alignas` 和 `static_assert(sizeof(...))`。头部包含 `magic` 和 `protocol_version`。明确 `Acquire` 和 `Release` 内存序并验证握手。IPC 超时和插件故障要上报控制面与 MCP。

厂商专属功能见 [VST3 适配器协议](../protocols/vst3-adapter.zh-CN.md)。

## 工程编辑与历史

- 在 `humhum-schema` 统一定义 MCP 输入、工程状态和命令，使用 Serde 和 JSON Schema。单步、批量、预览和实时控制共用[数值写入规则](NUMERIC.zh-CN.md)。声明字段的范围和精度，或明确保留来源精度。禁止通过显示格式化或序列化重写未编辑的值。
- MCP 和 Tauri 的编辑都经强类型 `Command` 和 `humhum-state` 校验，发布不可变版本，禁止修改正在播放的状态。相同的 `ProjectState` 和 `InstrumentProfiles` 必须编译出相同的 `CompiledPlan`，结果与设备和系统时钟无关。
- 一次改变工程内容的原子编辑产生一次提交。提交哈希与事件计数分离。撤销、重做和历史跳转移动当前分支 HEAD 并记录移动过程。创建检查点保留 HEAD 和撤销位置。历史快照通过离线渲染试听。应用快照时校验审核过的版本并发布新播放计划。

## 存储与恢复

目录布局、历史对象和导出规则见[存储与路径](STORAGE.zh-CN.md#路径规范)。

- 通过 `humhum-paths` 以明确的根目录解析 ID 和相对路径。拒绝路径穿越、设备别名、符号链接和目录联接。工程数据中不保存插件物理路径。异步任务绑定发起任务的工程实例。
- 应用设置、凭据和扫描索引与工程分开保存。桌面界面通过宿主的强类型快照和事件同步状态，禁止用浏览器存储持久化业务数据。
- 工程 JSON、命令和 IPC 控制帧禁止内联二进制和 Base64。插件状态以 `state_blob` 引用不可变对象，值为未压缩内容的 SHA-256 小写十六进制摘要。不透明对象存入 `blobs/<sha256>.bin`。原子写完所有引用对象后再替换历史索引。
- 原地保存采用单写者。切换工程、另存到其他位置或退出前排空写入，失败时明确上报。总混和分轨同批发布，返回相对路径。清理只涉及受管且可重建的缓存，保留待恢复录音、媒体、声库、会话和插件状态。

## Agent 权限与编辑

两种执行模式共用[宿主校验与回执](../architecture/agent-harness.zh-CN.md)，只在完整步骤之间切换模式。

- 通过限定作用域的工具读取当前工程内存态，显式切换分支。审批、证据和选区绑定实际提交的步骤与审核版本。单步与 `apply_project_edits.steps` 共用参数、默认值和校验。宿主生成 ID、解析引用，整批成功后只提交一次。
- `write_notes` 新增音符。`patch_notes` 只修改已读取 ID 的指定字段。`replace_notes` 要求版本仍有效且已读取完整范围。整段替换曲线、发送或和弦列表须明确指定。
- 写入 VST3 参数后，待 Worker 回读、状态捕获、提交和播放计划发布全部完成，再报告成功。插件编辑器的手动修改需显式同步。
- 按用户选择的接入、模型和实际协议能力解析调用，保留用户指定的用途和计费来源。凭据不得进入日志和普通界面快照。详见[工具权限](../agent/tools.zh-CN.md#配置权限和会话)。

## 编曲实验

[编曲实验](../architecture/composition-lab.zh-CN.md)与普通工程共用宿主安全边界。执行方式、音乐组织方式和历史意图策略彼此独立，各实现只共享语义一致的能力。保留失败证据，复现问题后再下结论。工程正确性、模型使用体验和真人判断分开报告。缺少证据时标为未测，保留有歧义的结果。
