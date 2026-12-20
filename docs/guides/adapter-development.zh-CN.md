# HumHum VST3 适配器协议示例

[English](adapter-development.md) · [文档目录](../README.zh-CN.md)

[适配器源码](../../examples/vst3-adapter/src/main.rs) · [端到端测试](../../examples/vst3-adapter/tests/adapter_e2e.rs) · [VST3 适配器协议](../protocols/vst3-adapter.zh-CN.md)

本示例通过第 1 版 stdio 协议提供一个小型 Dexed 音色目录。适配器返回相对于包目录的 VST3 状态文件，由 HumHum 验证并应用。端到端测试使用新托管的 Dexed 实例创建这些文件。

构建 JUCE Worker，将 `HUMHUM_VST3_WORKER_BIN` 指向 Release 版可执行文件。在仓库根目录运行 `cargo test -p humhum-vst3-adapter-example`。测试使用 `target/test-assets/vst3/` 下的 Dexed。准备方法见 [Windows 集成测试](../../CONTRIBUTING.zh-CN.md#windows-集成测试)。daemon、适配器包、配置和工程均在临时目录中隔离运行。

默认跳过的 Kontakt 测试使用 Kontakt、Alicia’s Keys 和单独构建的 Release 版适配器。将 `HUMHUM_KONTAKT_ADAPTER_REPO` 指向适配器源码目录。启用 Kontakt Developer Features 后，设置 `HUMHUM_KONTAKT_TEST_LOAD=1`，以验证快照加载、渲染、撤销重做和冷启动重载。运行 `cargo test -p humhum-vst3-adapter-example --test adapter_e2e kontakt_adapter_discovers_installed_instruments_via_mcp -- --ignored`。

要选择托管编辑测试，改设 `HUMHUM_KONTAKT_TEST_EDIT=1`。在 Kontakt VST3 内启用 Developer Features。测试从空的默认机架开始，自行创建 WAV，检查 Group 和 Zone 编辑、失败事务、控制实例、渲染、撤销重做、Multi 导出、KSP 资源链接和冷启动重载。

宿主在已初始化的安装会话中调用 `instrument.scan@1`。这个内部方法通过 `params.directory` 接收任务目录的绝对路径。向 `catalog.jsonl` 写入音色，每个可加载音色占一行 JSON 对象。成功扫描两条时返回 `{"count":2,"diagnostics":[]}`。每行包含唯一的 `local_key`、显示名 `name`、类型 `kind`、可搜索的 `keywords` 和适配器管理的 JSON 定位信息 `locator`。可选字段为 `library`、`category` 和 `parent`（父条目的本地键）。宿主为标准来源保留 `vst3_program` 和 `vst3_preset`。加载调用会收到本地键以及宿主提供的 `job.selection`，其中包括名称、音色库、定位信息和可选的父条目。使用前先验证定位信息。版本范围仅描述兼容性，不参与匹配筛选。

## 组件系列

适配器包可在清单中添加 `components` 数组。每项提供自己的 `id`、`match` 和 `capabilities`，共用主运行时。宿主以所选安装的 CID 进行初始化，并检查返回的适配器 ID 和能力是否与该绑定一致。

各组件都有独立的任务输出目录。宿主可并发扫描多个组件。以下可选特性在初始化应答中协商。

- 仅当包内所有参与组件都能使用同一份目录清单时，才设置 `shared_scan_inventory: true`。宿主在一个安装会话中调用 `instrument.prepare_inventory@1`，传入 `params.shared_directory` 和正整数线程预算 `params.scan_threads`。清单完成后原子发布并返回 `true`。其他组件等待结果，在 `instrument.scan_probe@1` 和 `instrument.scan@1` 中收到同一目录。共享清单只读。负责准备清单的任务被取消后可以重试。准备错误影响本批次内的该适配器包。每个新批次使用新的目录。未启用此特性时，各安装使用各自的独立工作目录。
- 若组件可将校验工作分给多个工作进程，设置 `parallel_scan: true`。遵守宿主在 `params.scan_threads` 中分配的线程数，即使只分配了一个线程。其他组件各占一个扫描名额。宿主从应用统一预算分配名额，分开处理 VST3 文件发现和音色刷新。
- 若有匹配条目无法使用，在 `diagnostics` 旁返回 `skipped`，记录被拒绝的音色数。不要计入其他无关组件的文件。宿主区分部分成功和刷新失败，失败时保留上一次索引。

若原生目录已涵盖组件的程序列表，返回 `skip_programs: true`。目录有意留空时，用 `notice` 说明原因。仅当搜索指定准确的效果器名称或 ID 时，宿主才返回该效果器的预设。

任务目录内的预备状态可请求 `verify: true`。宿主把暂存实例的状态捕获到任务目录的 `restored.bin`，随后调用适配器的 `instrument.verify@1`，传入该目录和所选名称。适配器必须返回 true，工程才会发生变化。

适配器可在初始化应答中设置 `indexed_list: true`，由宿主提供列表。宿主处理 `instrument.list@1` 时，在该安装已缓存的适配器条目上搜索和分页，确保交互查询与上次扫描一致。

对于含有可选内部模块的插件，可在初始化应答中设置 `scan_probe: true`，请求在音色扫描期间使用一个临时 Worker。宿主将 `input.bin` 写入任务目录，使用与扫描相同的目录调用 `instrument.scan_probe@1`。适配器写好 `probe.bin` 后返回 true，无需探测时返回 false。宿主将恢复后的状态捕获到 `restored.bin`，再在同一个适配器进程上调用 `instrument.scan@1`。这些文件仅保留在扫描工作目录中，过程不会修改工程。

对于异步启动的组件，`match.initializing_parameter_names` 可从索引零开始，按顺序列出最多 16 个连续参数的初始名称。控制线程等待其中一个名称发生变化，随后才发布槽位或开始离线渲染。等待 30 秒超时后报告初始化失败。

默认跳过的 NI 系列测试需要本机 NI 音色库和 Release 版适配器。将 `HUMHUM_NI_ADAPTER_REPO` 指向适配器源码目录。运行 `cargo test -p humhum-vst3-adapter-example --test adapter_e2e ni_family -- --ignored --nocapture`，以验证组件发现、缓存检索、乐器与效果器加载、工程重开和离线音频。
