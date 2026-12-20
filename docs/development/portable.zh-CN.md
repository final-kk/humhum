# 本地发布

[English](portable.md) · [文档首页](../README.zh-CN.md) · [存储说明](STORAGE.zh-CN.md) · [界面语言](i18n.zh-CN.md)

从 HumHum 仓库运行以下命令。脚本构建 Windows x64 的桌面程序、Agent、daemon、MCP、JUCE Worker、ASIO Worker 和 DiffSinger CPU Worker，并打印生成的便携版目录。

```powershell
pwsh -File scripts/publish-local.ps1 -SkipAsioSelfTest
```

每次生成 `local-release/<时间戳>/humhum-portable/`。`local-release/` 由 Git 忽略。上一版目录可以继续使用，其中的工程和适配器也可以留在原位置。

```text
humhum-portable/
  AGENTS.md
  AGENTS.zh-CN.md
  MCP.md
  MCP.zh-CN.md
  research/README.md
  research/README.zh-CN.md
  humhum-research.exe
  humhum-desktop.exe
  humhum-daemon.exe
  humhum-mcp.exe
  humhum-agent.exe
  agent-readers/
  humhum-vocal.exe
  humhum-asio-io-worker.exe
  onnxruntime.dll
  onnxruntime_providers_shared.dll
  vst3-juce-worker.exe
  adapter/
  licenses/
```

整目录复制后，双击 `humhum-desktop.exe` 启动。Windows 需要可用的 WebView2 Runtime。便携版自动启动同目录的 daemon，并在桌面退出时回收它及其 Worker。需要连接单独启动或由另一桌面会话管理的 daemon 时，在启动桌面之前将 `HUMHUM_DAEMON_ADDR` 设为其 gRPC 地址。桌面会校验 daemon 的程序目录和应用数据目录。MCP 可通过 `--addr` 显式连接。

## 外部 Agent

用外部 Agent 打开 `humhum-portable`，请它阅读 `AGENTS.zh-CN.md`。发布脚本直接复制仓库根目录的[英文入口](../../AGENTS.md)和[中文入口](../../AGENTS.zh-CN.md)，介绍如何连接、编曲和导出。分析实验时可查阅随包附带的双语[研究手册](../../scripts/release/research/README.zh-CN.md)，使用同版本的只读工具 `humhum-research.exe`。运行 `.\humhum-research.exe list` 可查找实验。

这些文件随每次发布分发，原有作品目录不写入指令。仅复制桌面可执行文件会漏掉交接材料。发布过程中只运行该工具的 `--help`，不会检查发布者的私人实验。

## MCP 与脚本

[发行版 MCP 编曲指南](../../scripts/release/MCP.zh-CN.md)包含外部 Agent 配置和调用示例。在便携版目录运行 `.\humhum-daemon.exe --headless`，或直接使用已经启动的桌面引擎。可请外部 Agent 阅读同目录的 `MCP.zh-CN.md` 或 `MCP.md` 并配置服务。网关的默认配置显式传入 `--mode script`，需要单独调用工具时改用 `--mode tools`。

开发时从仓库根运行 `node apps/desktop/agent/build.mjs` 和 `cargo build -p humhum-daemon -p humhum-mcp`，传 `--script-runtime` 指向 `target/humhum-agent/agent-readers` 的绝对路径。运行 `node --test scripts/harness/mcp-script.test.mjs` 验证两种模式。

## 数据位置和启动

发布脚本默认不创建 `portable.flag`，连续发布可以共用本机应用数据。默认应用目录为 `%LOCALAPPDATA%\humhum\`，工程集合为 `%LOCALAPPDATA%\humhum-projects\`。要让数据跟随程序移动，可在「应用设置 → 存储与路径」选择便携模式并重启，或首次使用前在程序旁创建空的 `portable.flag`。便携目录使用 `data\` 保存应用数据、`projects\` 保存新工程。移动前关闭程序，等待 WebView2 退出。不要将使用过的个人数据和明文凭据一起分发。

```powershell
.\humhum-desktop.exe
.\humhum-desktop.exe --project (Join-Path $HOME 'Music/夜曲/project.humhum')
.\humhum-desktop.exe --config-dir (Join-Path $HOME 'HumHumTest/data')
.\humhum-mcp.exe --config-dir (Join-Path $HOME 'HumHumTest/data')
```

工程文件夹使用普通目录。安装包声明 `.humhum` 文件关联，便携版不主动注册。可直接把 `project.humhum` 作为启动参数传入。同一应用数据目录的重复启动会将请求交给已运行的实例。未指定工程时默认进入欢迎页，最近打开的工程排在首位。详细配置和工程结构见 [存储说明](STORAGE.zh-CN.md)。

厂商适配器由各自仓库发布。Native Instruments 系列适配器（含 Kontakt）使用其仓库中的 `scripts/publish-local.ps1`，把输出的 `kontakt-vst3/` 整目录放入便携版的 `adapter/`，随后在 HumHum 重扫 VST3。

## 虚拟歌手

将 DiffSinger 的 ONNX 声库解压到 `%LOCALAPPDATA%\humhum\voicebanks\<voice_id>\`，让 `dsconfig.yaml` 位于该声库的根目录。随声库提供的声码器放在其 `dsvocoder\`，共享 ONNX 声码器放在 `voicebanks\vocoders\` 或其每个声码器对应的子目录。可在桌面端「偏好设置 → 虚拟歌手 (DiffSinger)」或应用目录 `paths.json` 的 `diffsinger_search_paths` 中配置其他声库目录并刷新。声库按各发布方的许可单独安装。

桌面端从时间轴的「轨道」菜单选择虚拟歌手，在钢琴卷帘画音符，在歌声工具条分配歌词和试听。Agent 和 MCP 的工具模式使用 `find_vocal_voices`、`submit_vocal_score`、`edit_vocal_score`、`render_vocal` 和 `get_vocal_clip`。只有授权 MCP 客户端接收波形时才给 `humhum-mcp` 加 `--allow-vocal-audio`。桌面 Agent 的试听卡保存在本地，提案审批下，发送歌声轨的工程音频前会请求授权。默认优先让支持音频输入的主模型在下一步听辨，详见[脚本中的听辨与交付](../agent/script.zh-CN.md#并行听辨与交付核验)。

## Windows 隔离验收

在仓库根目录运行。冒烟测试使用 `target/hh-validation/` 中的独立便携副本、本地 HTTP 模拟端点和合成音频，不需要第三方账号或物理声卡。

```powershell
Push-Location apps/desktop
npm run build
npm run build:agent
Pop-Location
cargo build --locked -p humhum-desktop -p humhum-daemon -p humhum-mcp --features humhum-desktop/custom-protocol
Push-Location apps/desktop
node storage-smoke.mjs
Pop-Location
node --test scripts/harness/mcp-script.test.mjs
```

## 路径验收

在仓库根运行 `cargo build -p humhum-daemon -p humhum-mcp`，再运行 `node scripts/harness/paths-smoke.mjs`。脚本在 `target/lab/` 分配独立工程集合与测试配置，检查同名导出、分轨、交接包、导入范围、工程搬迁及越界拒绝。目录保留供查验。

其他实验脚本也应先在独立配置的 `paths.json` 声明工程集合及导入根。MCP 的工程参数使用集合相对路径，导出只传文件名，读取结果时用本次工程根和回执路径定位。详见[路径规范](STORAGE.zh-CN.md#路径规范)。
