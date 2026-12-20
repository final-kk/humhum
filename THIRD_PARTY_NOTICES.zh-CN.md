# 第三方组件与许可

[English](THIRD_PARTY_NOTICES.md)

除文件或组件另有说明，humhum 自研代码和文档采用 `MIT OR Apache-2.0`，包括 Rust 工作区、React 前端、TypeScript Agent 与 Tauri 宿主。独立的 VST3 宿主采用 AGPLv3，ASIO 进程采用 GPL-3.0-only。

上游材料保留各自的许可，包括随附的库、模型、字体和美术素材。代码许可不授予 humhum 名称、徽标或第三方标识的商标权，也不决定你创作或导入的音乐的权利归属。请核对所用采样、声库、插件与模型服务的条款。

| 组件 | 位置与条款 |
| --- | --- |
| Signalsmith Stretch 和 Linear | 原生音频源码随附上游 MIT 声明，见 `crates/humhum-audio/native/` 下的 `LICENSE-stretch.txt` 和 `LICENSE-linear.txt`。 |
| Spotify Basic Pitch | `crates/humhum-vocal/models/basic-pitch/` 中的模型随附 Apache-2.0 许可和 NOTICE。 |
| [JUCE 8.0.6](https://github.com/juce-framework/JUCE/tree/8.0.6) | CMake 为独立 VST3 宿主下载框架。该宿主采用 AGPLv3。`workers/vst3-juce-worker/cmake/` 中的两个本地补丁修改了 VST3 类标识和自动化行为。分发时请随构建产物保留 JUCE 声明与宿主许可。 |
| [MinHook 1.3.4](https://github.com/TsudaKageyu/minhook/tree/v1.3.4) | 宿主构建会把上游许可和反汇编器声明安装到 `licenses/MinHook.txt`。 |
| [Steinberg ASIO SDK](https://www.steinberg.net/developers/) | Windows 构建单独下载 SDK。其 LICENSE.txt 记载了专有许可与 GPLv3 选项。构建会将 GPLv3 正文和 SDK 声明放到许可目录。分发前还需检查各文件的单独声明。Git 不收录 SDK。 |
| [ONNX Runtime](https://github.com/microsoft/onnxruntime) | 打包时从锁定版本的 Microsoft wheel 中提取 CPU 运行时、许可与声明。 |
| [Node.js](https://nodejs.org/)、TypeScript、PDF.js、Playwright 和原生 Canvas 绑定 | 桌面 Agent 打包 JavaScript 依赖，随附 Node 可执行程序和读取模块。桌面依赖版本锁定在 `apps/desktop/package-lock.json`。 |
| Inter、JetBrains Mono、Noto Sans SC | 桌面端随附 Fontsource 字体，采用 SIL Open Font License。 |
| Lucide 和 LobeHub 图标 | 请查看相应 npm 包中的许可。各服务商标识归其权利人所有。 |

## 分发二进制文件前

请核对具体构建使用的全部直接与间接依赖，随附适用的声明，并按组件要求提供对应源码和构建说明。便携版将声明复制到 `licenses/`。本清单侧重随附资源和原生依赖，未列出全部软件物料。

测试下载脚本将第三方插件和采样库下载到本机构建目录。这些材料有独立条款。商业插件、外部适配器、声库、用户工程和凭据不随本仓库提供。
