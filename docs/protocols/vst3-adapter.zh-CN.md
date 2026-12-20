# HumHum VST3 适配器协议 v1

[English](vst3-adapter.md) · [文档目录](../README.zh-CN.md)

可运行示例及端到端测试见 [VST3 示例适配器](../guides/adapter-development.zh-CN.md)。

## 安装与身份

- Windows 便携版以 `humhum-desktop.exe` 所在目录为应用根，桌面启动 daemon 时传入该根目录。独立 daemon 默认以自己的可执行文件所在目录为根。其他发行布局可明确指定应用根。
- 启动和显式重扫检查 `<应用根目录>/adapter/` 下的一级子目录。支持 Unicode 和空格。目录名用于定位，注册身份取自清单。每个包选择 `manifest.json`，仅在其缺失时读取 `manifest.toml`。JSON 读取、解析或校验错误作为该包诊断返回。重复 ID 的所有声明均停用。
- JSON/TOML 共用版本化 Schema。清单字段为 `manifest_version`、`id`、`match.format`、`match.class_id`、`match.version`、`runtime.kind`、`runtime.entrypoint`、`runtime.protocol_version`、`capabilities.provides`。能力声明可包含标准能力和以适配器 ID 为命名空间的厂商能力。入口以包内相对路径指定，解析后校验包边界，再以原生参数启动。
- `plugin_key` 由格式和工厂 Audio Module Class CID 组成，CID 表示为 32 个大写十六进制字符。`installation_id` 绑定组件、架构和本机规范化模块路径。`instance_id` 绑定当前工程实例。`instrument_id` 是 daemon 包装的稳定不透明引用，包含适配器、组件和适配器生成的本地音色键。
- 多安装或多适配器候选须唯一消歧。未提供安装 ID 时只自动选择唯一兼容项。旧工程按模块路径与旧 ID 唯一解析。明确 ID 未命中、互相冲突或有歧义时返回诊断。

Kontakt 8 在本机工厂返回的组件 CID 为 `5653544E694B386B6F6E74616B742038`。FM8 和 FM8 FX 分别为 `5653544E696638666D38000000000000` 和 `5653544E698638666D38206678000000`。

## 公共接口

能力继续使用已有版本化 ID。适配器提供面向 Agent 的标题、简述、一个主分类和带目标范围的关联关系，详情提供参数、实际效果与示例。HumHum 先按目标与可用状态筛选，再按分类、搜索词或关联能力过滤，默认每页 20 条。后续页使用相同查询的 `next_cursor`。无法调用的条目通过目标级诊断汇总原因。Kontakt 的 Windows 适配器在匹配 8.14.1 的 HumHum 会话初始化时，默认启用本机当前用户的独立版与 VST3 Developer Features。

Schema 定义在 `humhum-schema`。daemon、`humhum-api` 和 MCP 复用同一套类型。工具表固定，能力取决于目标和适配器运行状态。

| 工具 | 请求 | 结果 |
| --- | --- | --- |
| `list_adapter_capabilities` | `target`。可选 `category`、`query`、`related_to`、`limit`、`cursor` | 当前目标可调用的能力摘要、后续页游标、目标诊断 |
| `describe_adapter_capability` | `target`、`capability_id` | 能力描述、输入和输出 Schema、适用目标、变更类型、关联能力及示例 |
| `call_adapter_capability` | `target`、`capability_id`、`arguments` | 通过结果 Schema 校验的数据，或结构化错误。工程变更附修订号和实例 ID |
| `search_instruments` | 可选 `query`、`category`、`limit`、`cursor` | 跨已安装 VST3 返回音色、安装 ID 和续页游标 |
| `load_instrument` | `track_id`、`instrument_id`、可选 `installation_id` | 实际装载音色、实例 ID、工程修订和已知技法映射状态 |
| `save_project` | `file_path` | 当前工程已写入指定的目录型工程包 |

`target` 为标记联合类型。安装目标使用 `plugin_key` 和可选 `installation_id`。已有实例目标使用 `instance_id`，由 daemon 从当前工程解析实际安装。轨道目标使用 `track_id`、`plugin_key` 和可选 `installation_id`，用于创建实例。离线文件能力可以使用安装目标及入参资源引用。

`instrument.list@1` 接受查询条件，返回音色 ID、显示名、分类、安装 ID、可加载状态和原因。`instrument.load@1` 接受音色 ID，准备并提交目标轨的新实例。厂商能力使用形如 `native-instruments.kontakt/multi.get_multi_name@1` 的版本化 ID。Kontakt 手册中的函数与常量通过适配器的逐项能力清单获得。

`search_instruments` 先按安装身份解析匹配的适配器。唯一匹配的适配器须同时提供列表和装载能力，查询交给该适配器。能力缺失、匹配冲突或调用失败通过诊断返回。没有匹配适配器的安装走标准 VST3 来源。目录可选提供 `category`、`offset`、`limit`、`summary_only`。装载操作保留轨道片段和力度曲线，将新音源和中性 MIDI 绑定作为同一工程修订提交。返回的 `profile_id` 为 `null` 表示没有匹配音色的已验证映射。技法枚举仅接受厂商公开接口明确提供的数据。禁止通过 OCR、界面像素或音频推断产生技法列表。

### 标准 VST3 音色

Worker 在临时离线实例枚举 `IUnitInfo` 中具有公开 Program Change 参数的列表。音色目录也扫描 Windows 的 Documents、Roaming AppData、ProgramData 和应用根目录下的 `VST3 Presets`，以及 `HUMHUM_VST3_PRESET_PATHS` 显式指定的绝对路径。预设按文件内容中的组件 CID 匹配。搜索结果的 `kind` 分别是 `vst3_program` 和 `vst3_preset`。

搜索生成的音色 ID 绑定安装、版本和来源。装载时重查路由，重新核对 Program 的列表、索引与名称，或检查预设文件是否被移动或更改。Worker 在临时实例应用 Program Change 或标准预设，捕获组件状态。daemon 经相同的预检和工程事务提交。工程保存组件状态和可选的装载记录。重开只恢复插件状态，装载记录供显示历史音色名称。

## 进程协议

- UTF-8 逐行 JSON-RPC 2.0，stdio 收发，stderr 诊断。请求和响应 ID 必须对应。`initialize` 接受桥接协议版本及安装、目标上下文，返回协议版本、适配器 ID、能力版本、可用状态及原因。
- `capabilities.describe` 提供能力描述及 Schema。`capabilities.call` 接受能力 ID、已验证的参数和目标上下文，返回数据或待提交状态。daemon 核对清单与握手的一致性，校验入参与响应，限制消息大小和超时。诊断区分安装歧义、能力不可用、参数错误、插件拒绝、进程和工程冲突。
- Kontakt 以位置数组接受 NI 参数，已知参数名写入各位置的 Schema `title`。Aux 发送、乐器音量和 Group 音量接受数字或字符串 `"-inf"`，后者对应 NI 的 `-math.huge`。MIR 的峰值、RMS 和响度分析静音文件时也返回 `"-inf"`。对公开手册与本机运行结果不一致的签名，以已测试的 Kontakt 8.14.1 调用为准。
- 调用适配器的上限为 60 秒。Kontakt 的目录收集和元数据读取各自可启动一个隔离的独立版任务，每次脚本最多等待 24 秒。握手和能力说明仍分别限时 5 秒和 30 秒。
- 文件类能力接收已解析的资源引用。返回引用或结构化数据。状态准备的组件 CID、版本和数据格式须与目标匹配；daemon 负责路径校验和读取，外部工具接收数据摘要。
- 可重放的读取和修改按各自能力描述处理。MCP 连接中断时保留错误，调用方可以先查询工程修订和实例状态以确认修改是否生效。

调用时的 `job.directory` 是 daemon 创建的当前请求工作目录。实例类调用如通过能力协商，会收到 `job.input_state_path`，其中包含该实例当前的 JUCE 状态。它随请求回收。准备新的状态时返回 `prepared_state`，包含 `class_id`、`plugin_version`、`relative_path`，以及取值 `package` 或 `job` 的 `scope`。省略 `scope` 时使用适配器包目录。daemon 校验实际插件版本、路径归属、文件大小和 Worker 恢复结果。

Kontakt 的 `utility.get_file_info` 在实例目标下从当前 `job.input_state_path` 提取原生 `IComponent` 字节，交给 NI Lua 读取头部元数据。调用参数为空数组，返回格式、版本、库与文件声明的普通乐器数量。`multi.get_num_instruments` 通过机架读取，按 NI 的槽位语义统计 Bank。实例文件信息省略临时路径和未填充的 Group 或 Zone 数量。

支持此扩展的 daemon 在 `initialize` 参数的 `features` 数组中声明 `editor_file_task`。握手成功后，实例目标可在 `capabilities.call` 成功应答中返回同名字段。其 `relative_path` 和 `receipt_path` 分别为请求目录内已存在的输入文件和尚未创建的专用回执文件。此时 `result` 为 `null`，无需适配器提供 `prepared_state`。daemon 校验任务文件后，用当前实例的组件身份、版本和保存状态在独立 Worker 恢复克隆。Worker 直接向克隆自己的不可见 VST3 视图交付该文件。回执为 UTF-8 JSON，包含 `result` 或 `error` 字符串。daemon 只接受本次目录内的回执，并按能力声明校验输出。工程写操作从克隆回抓 VST3 状态，沿用正常预检及提交。读请求和失败操作销毁克隆并直接返回。

省略 `prepared_state.format` 时使用 VST3 状态，也可显式指定 `{"kind":"vst3_state"}`。轨道目标可以使用 `{"kind":"startup_file","source":"<absolute path>"}` 和 `scope: "job"`。daemon 用单独的 Windows Worker 将组件对该绝对路径的只读打开重定向到任务文件。Worker 确认有实际读取后回抓组件生成的 VST3 状态，再按常规方式预检和提交。实际源文件不参与写入，重定向随临时 Worker 退出结束。Kontakt 8.14.1 用此格式从 NI Lua 生成的 Multi 加载新的轨道音源。

`instrument.list@1` 中的包内键 `local_key` 和 `parent_instrument_key` 由 daemon 分别映射为 `instrument_id` 和 `parent_instrument_id`。对 `instrument.load@1` 的调用会校验 ID 中的适配器与 CID，然后传给适配器包内音色键。API 描述中展示映射后的字段。

## 工程提交与托管规则

适配器在控制侧工作，Worker 保持 VST3 通用托管能力。任何阶段存在厂商特有的托管桥接时，明确发布其适用版本和目标上下文。已有实例的查询以该实例当前状态为准。已有实例的修改保留逻辑实例 ID，轨道装入新音色时创建新 ID。

daemon 在提交前对候选实例执行严格组件身份和状态恢复检查，复核工程、分支、修订和目标。通过 CQRS 命令、编译计划及槽位切换发布可撤销修改。失败清理候选资源。旧图退出后回收槽位，正式 Worker 故障通过已提交状态恢复。独立版 Lua 文件任务、标准 VST3 参数和状态、托管实例桥接在覆盖表中分别记录运行结果。

指定输出路径的厂商能力可在提交前写入外部文件。工程回滚和撤销只处理工程状态，已生成的导出文件保留。

[NI Kontakt Lua API](https://docs.native-instruments.com/online-guides/kontakt-api-reference-manual/en/welcome-to-the-kontakt-lua-api-reference-manual) · [Steinberg VST3 API](https://steinbergmedia.github.io/vst3_dev_portal/pages/Technical%2BDocumentation/API%2BDocumentation/Index.html) · [JSON-RPC 2.0](https://www.jsonrpc.org/specification)
