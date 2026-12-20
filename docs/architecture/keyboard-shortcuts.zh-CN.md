# 桌面快捷键与命令系统

[English](keyboard-shortcuts.md) · [文档](../README.zh-CN.md) · [桌面编曲与助手审计](../development/studio-ux.zh-CN.md)

**Windows 与 macOS 共用 133 条内置命令，分为 14 类。** 在「偏好设置 → 快捷键」切换方案，或按 `Ctrl+K` / `⌘K` 搜索动作。默认的 humhum Modern 为其中 67 条命令分配了按键。焦点不同，同一个键可以做不同的事。

试试[修改第二遍副歌](../guides/arranging-with-an-agent.zh-CN.md)。在编排区用 `Ctrl` / `⌘` 单击轨道头，选中键盘和贝斯。按 `Ctrl+P` / `⌘P` 输入 `:9-16`，回车后按 `Shift+Space`，从第 8 小节开始听。打开贝斯片段，选中一个音符，用方向键改音高，再按 `Ctrl+Shift+K` / `⇧⌘K` 把它固定到助手草稿。已有文字和自动引用偏好保持不变，草稿由你发送。

[审听模式](review-mode/README.zh-CN.md)独立设计。本期不为它分配或预留键位。保留工程走带、选区引用和已有播放器的焦点保护。

## 默认方案与兼容范围

humhum Modern 采用 Cubase 的工具编号、缩放、吸附和量化习惯，借鉴 Live 的选区编辑和 VS Code 的命令发现机制。四套迁移映射覆盖能对应到 humhum 的高频动作。下表按 Windows 列出键位，数量按 Windows / macOS 上有默认绑定的命令数统计。同一动作的备用键只计一次。

| 方案 | 已绑定 | 向右重复 | 卷帘量化 | 节拍器 | 编排区按 `F9` | 无小键盘录音 |
| --- | --- | --- | --- | --- | --- | --- |
| humhum Modern | 67 / 67 | `Ctrl+D` | `Q` | `C` | 未绑定 | `R` |
| Cubase | 64 / 64 | `Ctrl+D` | `Q` | `C` | 上一个工具 | `Alt+R` |
| Ableton Live | 57 / 57 | `Ctrl+D` | `Ctrl+U` | `O` | 录音 | `F9` 或 `Alt+R` |
| FL Studio | 58 / 57 | `Ctrl+B` | `Ctrl+Q` | `Ctrl+M` | 混音台 | `R` |
| Logic Pro | 59 / 59 | `Ctrl+R` | `Q` | `K` | 未绑定 | `R` |

- FL Studio 的 `Ctrl+D` / `⌘D` 取消选择。Logic Pro 的这个键留空。两者都不会回退到 Modern 的重复操作。
- Logic Pro 先按 `T`，再按 `T`、`P`、`R`、`I`、`E` 选择指针、画笔、区间、剪刀、橡皮，编排区还可按 `M` 选择静音。候选可点击，`Esc`、失焦或等待 2.3 秒取消。
- 剪刀工具、编辑光标分割和播放头分割是三个命令。Modern 与 Live 用 `Ctrl+E`，Cubase 用 `Alt+X`，FL 用 `Insert` 在编辑光标处分割。Logic 用 `Ctrl+T` 在播放头处分割。目标点须在所选片段内部。
- 五套方案都把 `Ctrl+K` / `⌘K` 用于命令面板。这覆盖了 [Cubase 的重复对话框](https://www.steinberg.help/r/cubase-pro/15.0/en/cubase_nuendo/topics/key_commands/key_commands_edit_category_c.html)、[Live 的按键映射模式](https://www.ableton.com/en/live-manual/12/live-keyboard-shortcuts/)、[FL 的 Graph Editor](https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/basics_shortcuts.htm) 和 [Logic 的音乐键入](https://support.apple.com/en-ae/guide/logicpro/lgcp02bf31b6/mac)。`Ctrl+Shift+K` / `⇧⌘K` 共用于固定引用。未分配键位的命令仍可搜索或自行绑定。

### macOS 差异

下文 Modern 表中的主修饰键 `Ctrl` 在 Mac 上用 Command `⌘`，`Alt` 用 Option `⌥`，`Shift` 为 `⇧`。界面按当前平台显示按键，真正的 Control 显示为 `⌃`。具体差异如下表。

| 场景 | macOS |
| --- | --- |
| 重做、偏好设置、打开片段 | `⇧⌘Z`、`⌘,`、`Return` |
| 删除 | `⌫` 或向前删除 `⌦`。FL 的 `⌫` 也用于删除，因此 Mac 上吸附切换留空 |
| 回到曲首 | `Home` 或 `⌘←`。Logic 用 `Home` 或数字小键盘回车，将 `⌘←` / `⌘→` 留给缩放 |
| FL 快速量化、节拍器 | [快速量化](https://forum.image-line.com/viewtopic.php?t=336258)用 `⌥⌘Q`，节拍器用 `⌃M`，避开退出和最小化 |
| Logic 片段静音 | `⌃M`，和 `⌘M` 分开 |
| 笔记本 | 依键盘和系统设置，功能键可能需按住 Fn 或 🌐。没有 Home 可用 `Fn+←`，没有 Insert 可搜索分割命令。Cubase 和 Live 支持 `⌥R` 录音 |

[系统快捷键](https://support.apple.com/en-us/102650)优先。常用系统组合会在设置时被拒绝，包括 `⌘Q`、`⌘Space` 和 `Alt+F4`。若系统或输入法拦截其他组合，可通过命令面板执行并另行改键。

## 命令、按键与上下文

菜单、工具栏、命令面板、快捷键帮助、主窗口和分离窗口共用命令注册表。每条命令有稳定 ID、本地化名称与别名、一个主分类、目标类型、可用条件、不可用原因、风险和重复策略。按键绑定独立记录平台、键位或序列、作用域和生效条件。界面显示当前实际生效的绑定。

以 `editor.duplicateSelection` 为例，编辑器获得焦点且存在可重复的选区时才可执行。编排区解析为片段，卷帘解析为音符。打开命令面板时保留来源窗口和选区，执行前重新校验工程实例、分支、读取版本和目标。失效时提示刷新，不能隐式改用新选区。

### 在界面中查找快捷键

右键单击片段、音符、轨道头或工具栏，查看菜单最右侧的键位。勾选标记在键位左侧。把指针停在工具按钮、缩放条、混音推子或面板标签上，也能看到当前方案的提示。保存改键后，主窗口和分离窗口都会更新。解绑会移除该命令的键位提示，原有操作说明保留。

提示只适用于对应的操作和目标。例如 Modern 的 `F2` 用来重命名轨道，片段的「重命名」旁边会留空。右键单击音符，在「移动、时值与力度」中可以查看微调键位。文本框保留系统编辑习惯，即使改了编曲区的复制键，在输入框里依然用 `Ctrl+C` / `⌘C`。

### 功能分类

| 一级分类 | 数量 | 已覆盖操作 |
| --- | --- | --- |
| 工程 File | 17 | 新建、打开、保存、另存、音频与 MIDI、DAWproject、交接包和实验 |
| 通用编辑 Edit | 6 | 撤销、重做、剪切、复制、粘贴、向右重复 |
| 走带 Transport | 9 | 播放、停止、回曲首、录音、循环、节拍器、提前一小节播放、定位器、紧急静音 |
| 选择 Selection | 5 | 全选、反选、清空、同音高、片段转区间 |
| 导航与视图 Navigation | 11 | 平移、翻页、缩放、适配、跟随、返回视口、工程跳转 |
| 工具 Tools | 10 | 选择、区间、剪刀、橡皮、静音、画笔、工具切换、吸附 |
| 编排 Arrangement | 5 | 分割、静音、打开与删除片段 |
| 钢琴卷帘 Piano Roll | 17 | 移动、移调、时值、力度、量化、网格、人性化、试听与删除 |
| 轨道 Track | 10 | 新增钢琴轨、改名、批量改名、复制为空轨、复制选项、静音、独奏、录音准备、监听、插件窗口 |
| 混音 Mixer | 9 | 推子、声像、切换通道、清空静音或独奏、临时监听 |
| 自动化 Automation | 1 | 打开自动化面板 |
| 工作区 Workspace | 26 | 命令面板、快捷键、偏好、编辑面板、创作工具、主题、连接与资源 |
| AI 助手 Agent | 4 | 固定引用、聚焦草稿、确认停止任务、打开音乐生成界面 |
| 历史 History | 3 | 工程历史、分支、创建检查点 |

每条命令只归入一个主分类。作用域决定在哪个面板可执行。例如删除音符和删除片段可以共用键位，各有独立 ID 和目标。完整命令和预设绑定见[共享命令表](../../resources/shortcuts.json)。打开面板后可使用已有控件，例如自动化目前只提供面板入口，曲线控制点没有独立命令。

### 焦点与冲突

一次按键至多触发一个动作。先找拥有输入的窗口和控件，再在允许的作用域中匹配按键。作用域与功能分类独立。

1. 尊重操作系统、原生插件窗口、输入法合成、文本输入及原生控件的编辑和激活键。文本框内的空格、撤销、删除与复制粘贴留在文本框。
2. 最上层弹窗或菜单限制可用范围，弹窗内的输入框仍优先。试听和 Jam 只在明确激活时接管相应按键。失焦、关闭或切换工程时取消待续组合键，释放演奏音符。
3. 编排、钢琴卷帘、混音、助手等焦点面板按目标类型解析命令。当前作用域已接管但目标无效时停止。例如卷帘空选时按 `Delete` 不得删除背景片段。
4. 未被占用且允许透传的键才进入走带、工程和应用作用域。分离窗口遵循相同规则，命令面板保留发起窗口的上下文。

在同一作用域内，用户覆盖优先于当前预设和共用默认值，显式解绑阻止回退。互斥上下文允许复用。重叠绑定和单键与序列前缀冲突要在设置时指出，不能依赖组件注册顺序。两段式按键显示候选，可用 `Esc` 取消。保留 `Ctrl+K` 的单次响应。

设置页支持按命令或实际按键反查，展示命中作用域、来源与冲突。从命令面板进入可查看当前选区下的禁用原因。支持改键、清空、恢复默认、导入导出。按[存储规范](../development/STORAGE.zh-CN.md)由宿主管理应用偏好，不随工程保存。导入前校验命令 ID、键位和冲突，报告无效项。诊断不记录输入正文。

### 操作风险

| 类型 | 处理规则 |
| --- | --- |
| 导航 | 可连续触发，视口返回独立于工程撤销 |
| 试听 | 只控制当前音源和临时监听，保留工程内容及历史位置 |
| 普通编辑 | 可撤销，一次原子操作一次提交，连续微调以一次手势为撤销单位 |
| 高影响编辑 | 删除轨道、恢复版本等明确显示目标，禁止按住重复，历史跳转始终确认 |
| 外部执行 | 快捷键可打开音乐生成界面，提交由用户操作。保留审批、版本校验和计费选择。发送与审批不分配快捷键 |

快捷键只表达意图。工程写入继续经强类型命令与状态层校验，遵守[工程指南](../development/engineering.zh-CN.md)、[助手审批](agent-harness.zh-CN.md)和[工具契约](../agent/tools.zh-CN.md)。宏也遵循相同的原子编辑和审批规则。按键处理不进入音频回调。

## humhum Modern 键位

### 工程与走带

| 按键 | 动作 |
| --- | --- |
| `Space` | 播放或暂停工程 |
| `Shift+Space` | 从选区前一小节起听，最早从曲首开始 |
| `Home` | 回到曲首 |
| `R` / `Num *` | 已有录音准备轨道时开始录音，录音中结束录音 |
| `L` / `Num /` | 开关循环 |
| `P` | 将循环起止点设为选区边界 |
| `C` | 开关节拍器 |
| `Ctrl+N` / `Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S` | 新建、打开、保存、另存为 |
| `Ctrl+Z` / `Ctrl+Y` 或 `Ctrl+Shift+Z` | 撤销、重做 |
| `Ctrl+,` | 偏好设置 |
| `Esc` | 取消当前操作或退出最上层 |

### 编辑与编排

| 按键 | 动作 |
| --- | --- |
| `1` / `2` / `3` / `5` / `7` / `8` | 选择、区间、剪刀、橡皮、片段静音、画笔，仅显示当前编辑器支持的工具 |
| `G` / `H` / `J` | 水平缩小、放大、切换吸附 |
| `Ctrl+A` / `Ctrl+C` / `Ctrl+X` / `Ctrl+V` | 在当前编辑范围全选、复制、剪切、粘贴 |
| `Ctrl` / `⌘` 加单击 | 将片段、轨道头或音符加入多选，再次点击移出 |
| `Ctrl+D` | 选中轨道头或混音通道时复制轨道。选中片段或音符时向右重复选区 |
| `Ctrl+Shift+D` | 选择轨道复制内容、插入位置和每轨份数 |
| `Ctrl+E` / `0` | 在编辑光标处分割、切换选中片段静音 |
| `F2` / `Shift+F2` | 轨道改名、批量改名 |
| `Delete` | 删除焦点编辑器中明确选中的对象。卷帘自动载入片段不会选中编排区的片段 |
| `Enter` | 打开所选片段的编辑器 |
| `M` / `S` | 当前轨道静音、独奏，临时监听时只改监听状态 |
| `Z` | 适配选区，再按返回原视口 |

### 钢琴卷帘

| 按键 | 选中音符时的动作 |
| --- | --- |
| `←` / `→`，`↑` / `↓` | 平移一格、移调一个半音，空选时浏览视口 |
| `Shift+↑` / `Shift+↓` | 升降一个八度 |
| `Shift+←` / `Shift+→` | 缩短、延长音符 |
| `Alt+←` / `Alt+→`，`Alt+↑` / `Alt+↓` | 精细移动、增减力度 |
| `Q` / `Shift+Q` | 量化、打开量化设置 |
| `Delete` / `Backspace`，`Esc` | 删除选中音符、清除选择 |

沿用通用编辑键。音高、时值、位置和力度的变化服从[数值写入规则](../development/NUMERIC.zh-CN.md)。

### 查找与协作

| 按键 | 动作 |
| --- | --- |
| `Ctrl+K`，默认方案另有 `Ctrl+Shift+P` | 命令面板，支持中英文、拼音首字母、别名、原 DAW 术语和按键反查，显示最近命令与不可用原因 |
| `Ctrl+P` | 工程内跳转。名称搜索对象，`:32` 跳小节，`:32-48` 选范围，`@钢琴` 找轨道，`#副歌` 找段落，`>量化` 找命令，`!` 查最近修改，`~` 查历史与检查点 |
| `Ctrl+Shift+K` | 固定选区引用并聚焦助手草稿，保留原文，不发送，不更改自动引用偏好 |

## 复制轨道

右键轨道头可直接复制或选择「复制轨道设置（空轨）」。单轨插在原轨下方，多轨按工程顺序整组插在最后一条所选轨道下方。复制选项还支持各自插入、追加到工程尾部和每轨 1–32 份。每组副本内部的总线和侧链会重新连接，未复制的目标总线保持原样。整次操作可以一步撤销。

在编辑偏好中调整默认内容、插入位置、是否选中副本和是否总是显示选项。勾选「设为默认复制规则」只保存内容和本次单轨或多轨的位置，份数仍从 1 开始。插件使用独立实例，复制前请同步原生窗口里的修改。副本不继承独奏、录音准备、监听或冻结缓存。

## 改键、宏与验证

从「偏好设置 → 快捷键」选择预设，按名称、别名或快捷键查找，也可以点「按键反查」并实际按键。单击已有键位替换，点加号追加，点叉号解绑，回转箭头恢复默认值。录制时可启用两段式按键。修改后点「保存并应用」。同一命令最多四个绑定，互斥面板可复用键位，同一作用域的重复键和单键占用序列前缀都会阻止保存。

主窗口和分离窗口按本机平台及方案读取偏好。导出 JSON 只含一个平台和方案的改键与宏。导入会检查字段、命令、按键、平台和冲突，确认后替换该方案的草稿，仍需保存。显式空数组表示解绑，移除该条覆盖才会恢复预设。详见[存储规范](../development/STORAGE.zh-CN.md)。

每套方案最多 32 个宏，每个宏由 1–16 个可组合的选中音符操作构成。例如创建“贝斯上行”，依次加入“升高半音或向上浏览”和“延长一格”，再绑定到空闲组合键。执行时从原选区计算一次差异，整组只提交一次，无变化不写入。宏不能发送消息、审批、执行外部程序或切换工程。剪贴板中的音符和片段限当前窗口、工程实例、会话与分支。

### 验证路径

在 `apps/desktop` 目录内使用[贡献指南](../../CONTRIBUTING.zh-CN.md)准备的环境。

- `node --test "src/shortcuts/*.test.ts"` 覆盖键位冲突、录制表示、显式解绑、跨平台隔离、变拍号、精度与宏。
- `npm run build` 后执行 `node shortcut-smoke.mjs`。Edge 测试两套平台事件。安装 Playwright WebKit 后，`node shortcut-smoke.mjs --webkit` 可在 WebKit 中测试 Mac 事件。
- Windows 按桌面验证流程构建 Agent、宿主和带 `custom-protocol` 的桌面程序后，执行 `node shortcut-desktop-smoke.mjs` 与 `node context-menu-smoke.mjs`。临时实例检验多轨重复和撤销、范围引用、重命名、配置导入与重启、分离窗口及菜单提示。
- macOS 真机另验系统菜单和输入法、`⌘` 与 `⌃`、Fn 行、插件窗口焦点以及分离窗口。合成事件无法覆盖系统级拦截。

## 设计依据

不同社区调查的第一名不同。[Sleepfreaks 2026 版调查](https://sleepfreaks-dtm.com/dtm-materials/daw-ranking-2025/)有 2,226 人回答主用 DAW，Cubase 占 36.1%。[Production Expert 2025 年调查](https://www.production-expert.com/production-expert-1/2025-daw-survey-the-results)允许多选，超过 2,500 人回答，Pro Tools 领先。该站由 Pro Tools 社区发展而来。两者都不能代表全球装机量或付费市占率。

为估计手动编曲场景的使用习惯，我们复算了[米兰大学公开数据 V2](https://dataverse.unimi.it/dataset.xhtml?persistentId=doi%3A10.13130%2FRD_UNIMI%2FYNQHKI)。在 `2023_daw_survey.json` 里，同一条 `UseCases` 记录须同时满足 `OS` 为 Windows 或 Mac、`Task` 含 `Sequencing and Programming`、`End` 为 2023 或 2024。按平台对受访者去重，再统计 `PersonalData.DAW`，即[问卷](https://avanzini.di.unimi.it/downloads/publications/avanzini_smc25.pdf)中只能选一款时的个人偏好。

| 使用场景 | 人数 | 最常选的四款 DAW |
| --- | --- | --- |
| Windows 编序与编程 | 170 | Live 57、REAPER 31、Cubase 26、FL Studio 19 |
| Mac 编序与编程 | 223 | Live 79、Logic 48、REAPER 28、Pro Tools 25 |
| 两平台合并去重 | 386 | Live 134、REAPER 58、Logic 48、Cubase 36 |

有 7 人同时满足两组条件。个人偏好可以与使用记录中的软件不同，样本也未专门筛选 AI 编曲用户。因此默认方案结合 Live 编辑与 Cubase 工具，Mac 提供 Logic 工作流，FL 照顾钢琴卷帘习惯。REAPER 在两组都靠前，可作为后续需要验证的映射需求。我们没有 humhum 用户的实际迁移比例。

参考 [VS Code 快捷键与上下文](https://code.visualstudio.com/docs/configure/keybindings)、[Studio Pro 映射方案](https://fenderstudiopromanual.fender.com/en/Content/Fundamentals_Topics/Key_Commands.htm)、[Cubase 编辑](https://www.steinberg.help/r/cubase-pro/15.0/en/cubase_nuendo/topics/key_commands/key_commands_edit_category_c.html)、[Live](https://www.ableton.com/en/live-manual/12/live-keyboard-shortcuts/)、[FL Studio](https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/basics_shortcuts.htm) 和 [Logic Pro](https://support.apple.com/en-az/guide/logicpro/lgcpe8314fe2/mac) 的命令文档。
