<img src="apps/desktop/src/assets/brand/humhum-logo.svg" width="96" alt="humhum logo">

# humhum

[English](README.md) · [快速开始](#快速开始) · [Desktop](#desktop) · [Headless](#headless) · [编曲实验](#编曲实验) · [文档](docs/README.zh-CN.md)

**humhum 是一个开源的 AI-Native 本地 DAW，也是探索 AI 辅助编曲的实验平台**（提供桌面端与 Headless MCP 引擎）。你可以和 AI 一起编辑真实的多轨工程——包括 MIDI 音符、和弦、VST3 插件、虚拟歌手与混音，逐步打磨出自己愿意留下的音乐。

- **你可以**用一句话描述想要的音乐，让 AI 从零完成整首编曲，听完第一版再告诉它哪些地方值得保留。
- **也可以**自己弹出四小节旋律，让 Agent 配上贝斯和鼓。你来改几个重音，它顺着你的改动往下写。
- **或者**打开时间轴和钢琴卷帘，从第一个音到最后一次混音，全程自己动手。

> **平台支持**　已完成 Windows 11 x64 适配。采用跨平台设计，macOS 版计划中。

| 编曲 · 传统 DAW | 协同 · Copilot | 助手 · 纯会话 |
| :--- | :--- | :--- |
| [![编曲布局里的多轨时间轴与钢琴卷帘](docs/assets/studio-arrange-zh-CN.png)](docs/assets/studio-arrange-zh-CN.png) | [![协同布局里并排的工程与助手](docs/assets/studio-zh-CN.png)](docs/assets/studio-zh-CN.png) | [![助手布局里的工程会话和带片段引用的输入框](docs/assets/studio-assistant-zh-CN.png)](docs/assets/studio-assistant-zh-CN.png) |
| **自行编辑**　展开时间轴，自己编排声部、写音符、录音和混音。 | **协同编辑**　选中乐句，和 Agent 一起改，随时接手微调。 | **全托管**　在会话里交代目标和限制，由 Agent 在授权范围内完成编曲。 |

## 快速开始

humhum 提供两种使用方式：直接启动带完整 DAW 界面的桌面端，或通过命令行启动本地引擎并将其暴露为 MCP 服务。两种用法共用同一份 Windows 便携版——从 **Releases** 下载预编译的便携版 `.zip` 解压即可使用，也可以按文末步骤[从源码构建便携版](#构建-windows-便携版)。保留完整目录，选一条路线开始即可。

**使用桌面界面 · [Desktop](#desktop)**

1. 运行 `humhum-desktop.exe`，新建空白工程。导入 MIDI，或从「轨道 → 内置合成器」任选一个乐器，添加 MIDI 片段，画几个音再播放。[手动编曲](docs/guides/first-project.zh-CN.md)无需模型账号。
2. 想和 Agent 一起写时，[配置主推理模型](docs/guides/agent-models.zh-CN.md)，切到「协同」，用 `@` 引用片段，选「提案审批」。外部模型服务会收到消息、工程引用和工具结果。比如直接对 Agent 说：「保留我弹的每一个音。新建一条贝斯轨，旋律进行时尽量留白，句尾再回应一下。」

**用外部 Agent 创作 · [Headless](#headless)**

1. 在便携版目录中打开 PowerShell，运行 `.\humhum-daemon.exe --headless` 并保留终端。若已从这个目录启动桌面端，直接跳到下一步。
2. 用 **Codex、Claude Code、Antigravity、DeepSeek Harness** 等支持 MCP 的客户端打开便携目录，请它阅读 [AGENTS.zh-CN.md](AGENTS.zh-CN.md)，[配置 MCP 并检查连接](#headless)。接下来就能在熟悉的客户端里编曲，比如直接对 Codex 说：「新建一个工程，用内置电钢琴写四小节。保存工程并导出 WAV，告诉我文件在哪。」

## 产品形态

### Desktop

humhum 参考了当下 Coding Agent 的交互方式，提供并排协作和纯会话两种布局，也保留了传统 DAW 的编辑界面。在同一份工程里，随时可以用右上角的开关在「编曲 / 协同 / 助手」三种布局之间切换（效果见文首截图，点击可看原图）。

### Headless

无需启动桌面端或连接声卡，humhum 的 Headless 模式同样具备完整的 DAW 能力。外部 Agent 可以读写工程、编排声部、调整插件参数、离线渲染并导出总混和分轨。模型、上下文和操作授权由外部客户端管理。

![Codex、Claude Code、Antigravity 和 DeepSeek Harness 等 MCP 客户端经 MCP 连接 humhum-mcp，再由 humhum-daemon 管理工程状态、音频引擎、插件与歌声](docs/assets/headless.svg)

在便携版目录里打开 PowerShell，运行下面这一行。若已从同一目录启动桌面端，直接连接现有引擎即可。

```powershell
.\humhum-daemon.exe --headless
```

我们在程序旁准备了 [MCP.zh-CN.md](scripts/release/MCP.zh-CN.md)，里面有配置和编曲示例。把文件路径发给能读写本机配置的 Agent，直接请它完成接入。

> 阅读这个目录的 MCP.zh-CN.md，帮我把同目录的 humhum-mcp.exe 配成当前客户端的 stdio 服务，使用脚本模式。连接后调用 get_workspace 确认当前工程，先不要修改工程。

也可以[手动配置并导出第一段 WAV](docs/guides/headless-mcp.zh-CN.md)。连接同一个引擎的客户端共用活动工程和分支。

<details>
<summary><strong>展开查看 Desktop 与 Headless 的能力区别</strong></summary>

| 对比项目 | Desktop | Headless + MCP |
| --- | --- | --- |
| 工程 | 手动操作和助手共用时间轴、分支与历史 | 读写轨道、片段、音符，操作分支和检查点 |
| 音频 | 实时监听、录音、离线渲染、导出总混和分轨 | 离线渲染、测量和导出，无实时监听 |
| 音源 | 浏览音色、打开插件窗口、编辑歌词和音符 | 搜索本机音色、调整可用参数、提交歌声乐谱 |
| 授权 | 桌面助手管理会话、工程引用和提案审批 | 外部客户端独立管理模型、会话和操作授权 |
| 听辨 | 按需把选定片段交给主模型或独立听辨模型 | 默认可读测量值，回传音频需要客户端支持和显式授权 |
| 实验 | 设计实验、运行对照、盲听评价 | 可编辑实验性工程，实验设计和盲听需桌面端 |

Tools 网关用 `--allow-project-audio` 按请求回传最多 8 秒工程音频，歌声音频另用 `--allow-vocal-audio`。

</details>

## 典型提示词

**从零写一段**

> 用内置音色写 16 小节，电钢琴、贝斯和鼓三轨。前两小节给我一个容易哼的动机。第 9 小节让它回来，这次换贝斯接最后两个音。

**和 Agent 一起改副歌**

> 主旋律保留我弹的原样。第二遍副歌里，让键盘和贝斯多一点切分。和弦和鼓都别动。

**从命令行交付一版**

> 先确认当前工程名和分支。不要改编曲。离线渲染最后一段，检查有没有静音或削波，再导出全曲总混和分轨，列出实际生成的文件。

## Agent 怎样工作

假设你说「副歌再往前推一点」。Agent 可以先看段落和轨道，再读副歌前后的音符，找出贝斯与底鼓重合的位置。它可以只挪动几个重音，渲染相同的乐段比较。你听完觉得太赶，还可以指着某一拍让它退回来。[和 Agent 一起改一段副歌](docs/guides/arranging-with-an-agent.zh-CN.md)演示了完整的两轮修改。

| Agent 执行方式 | 怎样修改工程 | 例子 |
| --- | --- | --- |
| **脚本模式 · Script（默认）** | 用 TypeScript 表达规律，预览一批相关改动 | 每两小节把最后一个贝斯音提前，跳过衔接下一句的长音 |
| 工具模式 · Tools | 逐项查询工程，用明确的参数提交单步或批量编辑 | 把第二遍副歌里的一处贝斯起音提前，保留力度和时值 |

两种方式都由宿主校验工程修改。桌面助手可以在完整步骤之间切换，沿用当前会话。MCP 网关的默认配置显式传入 `--mode script`，改用 `--mode tools` 可切换到 Tools。参阅[桌面助手的执行与审批](docs/architecture/agent-harness.zh-CN.md)和[脚本接口](docs/agent/script.zh-CN.md)。

## 五种音乐组织方式

你把一个贝斯音弹早了一点，恰好有了想要的推进感。后来和弦换了，**怎样让下一次修改还记得这一下？** humhum 正在用五种方式探索这个问题。

| 方式 | 工程记住什么 | 换和弦时怎么保留这一下 |
| --- | --- | --- |
| Score · 乐谱式 | 这次演奏的音符 | 只改音高，保留起音和力度 |
| Linked · 关联式 | 音符与和弦、段落或乐句的关联 | 只把这个音的音高绑定到和弦低音，让起音保持独立 |
| Procedural · 程序式 | 生成程序、输入、参数和种子 | 把提前量写进规则，重算前核对手动修改 |
| Layered · 分层式 | 底稿和命名的修改层 | 把提前量记为相对偏移，换底稿后重听这一层 |
| Merge · 合并式 | 共同底稿、人工修改和新的演奏提案 | 核对冲突字段，分别预览保留手改或采用提案的结果 |

普通工程可以直接写音符。想试验时，一个工程选一种组织方式，Tools 和 Script 都能用。在桌面端切换组织方式会根据当前演奏创建独立工程，原工程和历史保留。

## 模型怎样参与创作

桌面助手只需配置主推理就能开始编曲。其他用途按需分配，同一个模型符合要求时可以承担多种用途。

**支持的协议与模型**

- **文本与推理**：支持 **OpenAI Compatible**、**OpenAI Responses**、**Anthropic Messages** 和 **Google Gemini API**，另支持 **OpenAI（ChatGPT）订阅授权**。
- **原生听辨（音频输入）**：目前仅 **GPT-6.3 Astra** 与 **Google Gemini 4 系列**（Neon / Carbon / Hydrogen / Helium 等）支持原生音频输入（指能真正听懂音乐本身，而不仅是语音转写 / ASR）。注意：**GPT 订阅接入不支持音频模态输入**（即便是 GPT-6.3 Astra），而 **OpenAI API** 接入不受此限制。
- **决策模型（音频判断）**：目前仅支持 **Google Decision 2**（`gemini-decision-2`）。
- **音乐生成（文生音频）**：支持 **Google Lyria 系列**（如 `lyria-4`、`lyria-3.5`）。

| 用途 | 模型能做什么 |
| --- | --- |
| 主推理 · LLM | 在受支持的接入中选择能流式输出并调用工具的模型。即便模型没有音频输入，也能读音符、编排声部、查看本地测量结果。 |
| 听辨 | 「优先用主模型听辨」默认开启。主模型和接入都支持音频输入时，`listen` 将选定片段放进主模型的下一次请求。关闭开关或不支持音频输入时，需要单独配置「听辨」模型。 |
| 音频判断 | `judge_audio` 请 Decisions 决策模型回答「哪版尾音被截断」等具体问题，返回选项和概率。 |
| 音乐生成 | `generate_music_clip` 生成可试听的音频卡。听完想保留时，再从卡片插入时间轴。 |

**实测推荐搭配**

- 综合推荐使用 **OpenAI 订阅（GPT-6.3 Astra 作为主推理） + Google AI Studio API（Gemini 4 系列与 Decision 2 协助听辨和音频判断）**。Google One Pro 及以上订阅每月附带 API 赠金，适合用来覆盖日常听辨与判断开销；OpenAI 订阅也附带 API 赠金，也可以直接使用 API 侧的 `gpt-6.3-astra` 作为主模型。
- 其他第三方模型尚未经过广泛测试；仅尝试过将 `deepseek-flash` 作为主推理模型，实际编曲效果不够理想。后续会定制专门的 Benchmark，开展更系统的对比测试。

[模型接入与音频发送范围](docs/guides/agent-models.zh-CN.md)还介绍了本地测量、参考音频和语音合成。

## 乐器、歌声与音乐知识库

### VST3 与适配器

在「偏好设置中心 → VST3 插件与乐器」开启「扫描插件内部乐器与预设」，保存并重新扫描。用「轨道 → 外置 VST3」添加乐器，在混音台的效果器机架插入效果器。

有些插件把音色库和快照保存在厂商专用格式里。将对应适配器的完整目录放进程序旁的 `adapter/` 后重新扫描。要开发兼容层，可以从[示例适配器](docs/guides/adapter-development.zh-CN.md)和[适配器协议](docs/protocols/vst3-adapter.zh-CN.md)开始。

### DiffSinger

当前用 DiffSinger ONNX 在本地把音符和歌词合成为歌声。另行安装兼容声库和声码器，在「偏好设置中心 → 虚拟歌手 (DiffSinger)」添加目录并刷新，再从「轨道 → 虚拟歌手」选歌手。**这是临时方案，后续计划并行接入其他歌声生成方案。**

### 音乐知识库

扫描能列出本机安装的插件和音色。知识包补充别名、音色描述和编曲用途。**缺少知识包时，Agent 自主编曲可能找不到已经装好的合适乐器或效果器。** 例如，询问「给主唱留空间的柔和铺底」时，它可能漏掉一个名字只有编号的预设。你仍可以按名称查找、指定并试听。

发行版计划默认附带一份 Native Instruments（NI）知识包。**说明由模型整理，可能有误，仅供参考。** 当前源码构建未附带该包、检索模型或厂商适配器。可在「偏好设置中心 → 音乐知识库」导入 `.hkb`，需要语义检索时再导入配套的嵌入模型。

[乐器、效果器与虚拟歌手配置](docs/guides/sound-sources.zh-CN.md) · [知识库关联与纠错](docs/guides/music-knowledge.zh-CN.md)

## 编曲实验

**AI 靠什么理解音乐？** 如果你也好奇这个问题，或者想试试怎样帮 AI 读懂你的创作意图，不妨打开实验模式。

Agent 已经能按要求换和弦、改节奏，也能渲染后再修改。可有时它只换了伴奏的重音，旋律一个音都没动，原来的动机却听不出来了。如果把音符和和弦的关系明确告诉它，下一版会更好吗？

**实验模式仅用于做对照实验，日常创作可以直接用普通工程。** 从同一段音乐出发，每次改变一个条件，比如模型、执行方式、音乐组织方式，或是否参考过去的创作偏好。每次运行使用独立工程和会话，保留操作记录和渲染结果，最后盲听。实验能比较不同条件下的表现，无法直接揭示模型内部如何理解音乐。

- **先试流程**　在欢迎页新建实验项目，依次选择「填入本机示例 · 无需模型」「创建 2 个实验工程」「启动本组」。固定脚本会修改一个音的力度，再验证和渲染。
- **再试音乐**　另选「新建实验组」，填写组名，选内置对照场景 `H04`（和弦替换与节奏保留）和同一个推理模型，保留默认的 Score 与 Linked 对照。等 Agent 把第三小节的 Dm 换成 E 增三和弦，核对贝斯第二个音是否仍提前 0.04 拍、力度仍为 63，再盲听哪版更有推进感。

把「有没有按要求改」「多久能听见第一版」「作者愿不愿意留下」分开记录。五种方式各自适合什么场景，仍有待验证。

[设计一次编曲实验](docs/architecture/composition-lab.zh-CN.md) · [怎样评估一次改编](docs/research/arrangement-evaluation.zh-CN.md)

<details>
<summary><strong>哪些论文和资料启发了编曲实验？</strong></summary>

这些论文和预印本启发了我们设计对照任务、选择评价维度。下表右栏是我们在 humhum 里提出的问题，未复现原论文的实验或分数。

| 论文 | 我们由此想验证什么 |
| --- | --- |
| Lu 等，[LLM-Guided Iterative Symbolic Music Creation in a Web DAW](https://arxiv.org/abs/2611.29225) | 先改整段，再改一个音。中间遇到无效请求、撤销或重做后，Agent 能否接着改对地方？ |
| Liao 等，[Vibe Composing for Music Creation](https://arxiv.org/abs/2607.24873) | 只换伴奏风格时，原来的旋律和曲式还在吗？ |
| [Structured Interactive Music Scores](https://arxiv.org/abs/1508.05559) | 插入一小节后，过门应该留在原来的拍位，还是跟着副歌入口一起移动？ |
| [Using Music Features for Managing Revisions and Variants in Music Notation Software](https://www.tenor-conference.org/proceedings/2021/02_Grunbacher_tenor21.pdf) | 一个音拆成两个，或几个声部换了顺序，两版乐谱里的音符还能正确对应吗？ |
| [Bidirectional Evaluation with Direct Manipulation](https://arxiv.org/abs/1809.04209) | 手动改了生成乐句里的一个音，想改的是这一次演奏，还是整条生成规则？可以先预览两种结果。 |
| [Evaluating Music Context Preservation](https://arxiv.org/abs/2512.14629) · [SMEBench](https://arxiv.org/abs/2610.36715) | 把「要求的变化发生了吗」和「其他地方保住了吗」分开检查，对照同一段的 MIDI 和渲染音频。 |
| [AI Song Contest](https://arxiv.org/abs/2010.05388)（[研究手记](https://magenta.tensorflow.org/aisongcontest)） · [Cococo](https://ceur-ws.org/Vol-2848/HAI-GEN-Paper-1.pdf) · [Supporting Creative Ownership through Deep Learning-Based Music Variation](https://papers.nips.cc/paper_files/paper/2025/hash/5e32b6c0640fc56f6d689a1ba155767e-Abstract-Creative_AI_Track.html) | 除了盲听偏好，也问创作者能否控制想改的地方、改起来费不费力，以及成品还像不像自己的作品。 |

**Merge 合并式还受到一场演讲的启发。** Romy Dugue 与 Cecill Etheredge 在 [ADC 2025 的演讲](https://conference.audio.dev/?p=29559)中讨论了如何[保留用户的编辑（讲义第 88 页起）](https://audiodeveloperconference.b-cdn.net/wp-content/uploads/2025/07/Beyond-the-DAW-Romy-Dugue-and-Cecill-Etheredge-ADC2025-Slides.pdf#page=88)。我们想知道，如果你把一个音弹轻了，重新生成的伴奏又改变了它的音高，两处改动能否同时保留？如果双方都改了音高，能否先试听两种结果再选？

</details>

## 构建 Windows 便携版

准备 Windows 11 x64、Visual Studio 2022 的「使用 C++ 的桌面开发」和 Windows SDK、CMake 3.24 及以上版本、Git、PowerShell 7、稳定版 Rust（MSVC）、Node.js 26、npm 和 WebView2。在仓库根目录运行以下命令。

```powershell
rustup target add x86_64-pc-windows-msvc
pwsh -File scripts/publish-local.ps1 -SkipAsioSelfTest
```

首次构建会下载 JUCE、MinHook、ASIO SDK 和 ONNX Runtime 等依赖。脚本末尾会输出新的 `local-release/<时间戳>/humhum-portable/`。保留完整目录，双击 `humhum-desktop.exe` 启动。上面的参数跳过 ASIO 设备自检，仍会构建 ASIO 进程。

## 开发与发布

[架构与源码导航](docs/architecture/overview.zh-CN.md) · [便携版说明](docs/development/portable.zh-CN.md) · [参与开发与测试](CONTRIBUTING.zh-CN.md) · [变更记录](CHANGELOG.zh-CN.md) · [安全说明](SECURITY.zh-CN.md)

## 许可

humhum 自研代码和文档采用 **`MIT OR Apache-2.0`**。你可以任选 [MIT](LICENSE-MIT) 或 [Apache-2.0](LICENSE-APACHE)。除另有标注外，范围包括 Rust 引擎、MCP、Tauri 宿主、[React 前端](apps/desktop/src/)、[TypeScript Agent](apps/desktop/agent/)、协议、脚本和示例。

两个独立进程沿用各自的许可。[JUCE 插件宿主](workers/vst3-juce-worker/LICENSE)采用 [AGPLv3](workers/vst3-juce-worker/LICENSE-AGPL)，[ASIO 进程](workers/asio-io-worker/main.cpp)采用 [GPL-3.0-only](workers/asio-io-worker/LICENSE-GPL)。第三方依赖、模型、音色及品牌标识另有权利归属。分发前请核对[第三方声明](THIRD_PARTY_NOTICES.zh-CN.md)。

**提交贡献时**，你保留著作权，并按所修改组件的许可授权。向双许可部分提交的原创贡献须同时提供两种许可，供使用者任选。详见[贡献者声明](CONTRIBUTING.zh-CN.md#贡献者声明)。
