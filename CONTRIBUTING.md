# Contributing to humhum

[简体中文](CONTRIBUTING.zh-CN.md) · [Documentation](docs/README.md) · [Third-party notices](THIRD_PARTY_NOTICES.md)

## Contributor statement

When you intentionally submit work for inclusion in humhum, you confirm that you have the right to contribute it. You retain your copyright. You grant the following permissions for your original contributions, including fixes, translations, tests and examples.

| What you change | Terms for your contribution |
| --- | --- |
| humhum’s own code and documentation, unless marked otherwise | You offer the contribution under **both** [MIT](LICENSE-MIT) and [Apache-2.0](LICENSE-APACHE), without additional terms. Each recipient may choose either license (`MIT OR Apache-2.0`). |
| [VST3 JUCE worker](workers/vst3-juce-worker/LICENSE) | [AGPLv3](workers/vst3-juce-worker/LICENSE-AGPL) |
| [ASIO worker](workers/asio-io-worker/main.cpp) | [GPL-3.0-only](workers/asio-io-worker/LICENSE-GPL) |

The dual license covers the [React frontend](apps/desktop/src/), [TypeScript agent](apps/desktop/agent/), [Tauri host](apps/desktop/src-tauri/), Rust workspace, MCP server, protocol definitions, scripts and examples. For example, a PR that changes both an agent tool and the JUCE worker grants both license options for the tool and AGPLv3 for the worker.

If your submission includes third-party material, identify its source, version, license and affected files in the PR. Keep upstream notices, check redistribution rights and update the [inventory](THIRD_PARTY_NOTICES.md) as needed. Do not submit material you lack permission to share. Flag any proposed exception before submitting the affected files so maintainers can review it first.

## Development setup

Start with the [Windows prerequisites](README.md#build-a-portable-copy). Use a short checkout path on Windows to leave room for CMake and Rust build paths. Keep `Cargo.lock` and the desktop npm lockfile under version control. Protocol generation uses the vendored protoc binary.

## Headless development

Run these commands in PowerShell from the repository root. The agent contract tests use both the TypeScript build and a Rust example.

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

The offline suite builds plans, renders native instruments and checks timing and audio telemetry. The MCP checks use synthetic projects. The [Windows workflow](.github/workflows/windows.yml) also builds the VST3 host.

## Windows integration suite

The full workspace includes tests that load native VST3 plugins and SFZ samples. Review the [download script](scripts/test/fetch_test_vst3.ps1) and the upstream licenses before running it on a trusted Windows test machine. It uses Git, curl, tar, Windows Installer and innoextract. Keep the downloaded files under `target/test-assets/`. They are excluded from Git, and cleaning the Cargo target directory can remove them. The script checks archive SHA-256 values before extraction. Pass `-VerifyOnly` to check an existing downloads directory without extracting it. If an upstream archive changes, review its source before updating the checksum.

```powershell
cmake -S workers/vst3-juce-worker -B workers/vst3-juce-worker/build -A x64
cmake --build workers/vst3-juce-worker/build --config Release
pwsh -File scripts/test/fetch_test_vst3.ps1
$env:HUMHUM_VST3_WORKER_BIN = (Resolve-Path 'workers/vst3-juce-worker/build/vst3-juce-worker_artefacts/Release/vst3-juce-worker.exe').Path
cargo test --workspace --locked
```

Allow extra time for the 59-track offline render. Some tests are explicitly ignored because they require additional hardware, assets or a long stress run. Report these separately.

For [portable builds](docs/development/portable.md), run `node storage-smoke.mjs <portable-directory>` from `apps/desktop/` with an absolute path to a fresh build. The [portable language smoke test](docs/development/i18n.md) also checks discovery of the separately distributed Kontakt adapter. Install that adapter in a fresh package before running `npm run smoke:i18n -- <portable-directory>`. The source build creates an empty `adapter/` directory.

## Preparing a change

- Read the [engineering guidelines](docs/development/engineering.md). Keep project mutations behind validated commands. Keep blocking operations, allocation and I/O outside the real-time callback.
- For compiler or DSP changes, start with a deterministic regression test. For protocol changes, update both sides and check their handshake.
- For UI changes, update both [locale catalogs](docs/development/i18n.md) and run `npm run test:i18n` in the desktop directory. For documentation changes, keep the English and Simplified Chinese text and links in sync.
- Use synthetic fixtures and remove personal information from screenshots. Stage the intended files, then run `node scripts/build/check-public.mjs` and `git diff --cached --check`. The public-tree check scans the Git index for common local paths, secrets, artifacts and broken relative links. Review the diff manually as well.
- Include reproduction steps and the test results in your PR. Use [private reporting](SECURITY.md) for sensitive findings.
