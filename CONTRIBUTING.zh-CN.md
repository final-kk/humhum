# 参与 humhum 开发

[English](CONTRIBUTING.md) · [文档](docs/README.zh-CN.md) · [第三方声明](THIRD_PARTY_NOTICES.zh-CN.md)

## 贡献者声明

主动提交内容供 humhum 收录时，你确认自己有权提交并按下表授权。你保留著作权。以下约定适用于你提交的原创内容，包括修复、翻译、测试和示例。

| 修改范围 | 贡献的授权方式 |
| --- | --- |
| humhum 自研代码和文档，另有标注的部分除外 | 你同时按 [MIT](LICENSE-MIT) 和 [Apache-2.0](LICENSE-APACHE) 提供授权，不附加其他条件。每位使用者可任选其一，即 **`MIT OR Apache-2.0`**。 |
| [VST3 JUCE 插件宿主](workers/vst3-juce-worker/LICENSE) | [AGPLv3](workers/vst3-juce-worker/LICENSE-AGPL) |
| [ASIO 进程](workers/asio-io-worker/main.cpp) | [GPL-3.0-only](workers/asio-io-worker/LICENSE-GPL) |

双许可覆盖 [React 前端](apps/desktop/src/)、[TypeScript Agent](apps/desktop/agent/)、[Tauri 宿主](apps/desktop/src-tauri/)、Rust 工作区、MCP 服务、协议定义、脚本和示例。例如，同一个 PR 同时修改 Agent 工具和 JUCE 宿主时，工具部分提供两种许可供使用者任选，宿主部分按 AGPLv3 授权。

如果提交包含第三方材料，请在 PR 中注明来源、版本、许可和涉及的文件，保留上游声明，确认再分发权限，并按需更新[第三方清单](THIRD_PARTY_NOTICES.zh-CN.md)。请勿提交无权分享的内容。如需例外，请先向维护者说明，待审核后再提交相关文件。

## 准备开发环境

先准备 [Windows 构建环境](README.zh-CN.md#构建-windows-便携版)。在 Windows 下尽量使用较短的仓库路径，为 CMake 和 Rust 构建目录留出空间。请将 `Cargo.lock` 和桌面端 npm 锁文件纳入版本管理。协议生成使用随依赖提供的 protoc。

## 无头开发与验证

在仓库根目录用 PowerShell 运行以下命令。Agent 契约测试会用到 TypeScript 构建产物和 Rust 示例。

```powershell
Push-Location apps/desktop
npm ci
npm run build:agent
npm run build
node --test check-i18n.test.mjs "src/**/*.test.ts" "agent/*.test.ts"
Pop-Location

cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --locked -p humhum-audio --test offline_bounce_smoke
cargo build --locked -p humhum-daemon -p humhum-mcp
node --test scripts/harness/mcp-script.test.mjs
node scripts/harness/paths-smoke.mjs
```

离线测试会构建播放计划、渲染内置乐器并校验时序和音频测量结果。MCP 检查使用合成工程。[Windows 工作流](.github/workflows/windows.yml)还会构建 VST3 宿主。

## Windows 集成测试

完整的工作区测试会加载原生 VST3 插件和 SFZ 采样。请先检查[下载脚本](scripts/test/fetch_test_vst3.ps1)和上游许可，再在可信的 Windows 测试机上运行。脚本使用 Git、curl、tar、Windows Installer 和 innoextract。下载内容放在 `target/test-assets/`，Git 会忽略该目录，清理 Cargo 构建目录时可能一并删除。

脚本解压前会核对归档的 SHA-256。传入 `-VerifyOnly` 可以只检查现有下载目录，不解压。如果上游归档发生变化，请先核对来源再更新校验值。

```powershell
cmake -S workers/vst3-juce-worker -B workers/vst3-juce-worker/build -A x64
cmake --build workers/vst3-juce-worker/build --config Release
pwsh -File scripts/test/fetch_test_vst3.ps1
$env:HUMHUM_VST3_WORKER_BIN = (Resolve-Path 'workers/vst3-juce-worker/build/vst3-juce-worker_artefacts/Release/vst3-juce-worker.exe').Path
cargo test --workspace --locked
```

59 轨离线渲染需要较长时间。部分测试需要额外硬件、素材或长时间压力运行，默认会跳过。请在报告中单独列出。

验证[便携版](docs/development/portable.zh-CN.md)时，在 `apps/desktop/` 下运行 `node storage-smoke.mjs <便携版目录>`，传入全新构建目录的绝对路径。[便携版语言冒烟测试](docs/development/i18n.zh-CN.md)还会检查单独分发的 Kontakt 适配器。源码构建只创建空的 `adapter/` 目录。先在全新便携包中安装适配器，再运行 `npm run smoke:i18n -- <便携版目录>`。

## 提交前检查

- 阅读[工程指南](docs/development/engineering.zh-CN.md)。工程修改必须经过命令校验。实时回调中禁止阻塞、内存分配和 I/O。
- 修改编译器或 DSP 时先补确定性回归测试。修改协议时同步两端并验证握手。
- 修改界面时同步[两套语言目录](docs/development/i18n.zh-CN.md)，在桌面端目录运行 `npm run test:i18n`。修改文档时同步中英文内容和链接。
- 使用合成测试素材，清除截图中的个人信息。只暂存本次打算提交的文件，然后运行 `node scripts/build/check-public.mjs` 和 `git diff --cached --check`。公开仓库检查会扫描 Git 暂存区中的常见本机路径、密钥、构建产物和失效相对链接。请同时人工检查差异。
- 在 PR 中写明复现步骤和测试结果。敏感问题请按[安全说明](SECURITY.zh-CN.md)私下报告。
