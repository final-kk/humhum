# Third-party components

[简体中文](THIRD_PARTY_NOTICES.zh-CN.md)

Unless a file or component states otherwise, humhum’s original code and documentation use `MIT OR Apache-2.0`. This includes the Rust workspace, React frontend, TypeScript agent and Tauri host. The standalone VST3 worker uses AGPLv3. The ASIO worker uses GPL-3.0-only.

Upstream materials retain their own licenses, including any bundled libraries, models, fonts and artwork. The code licenses grant no trademark rights in the humhum name, logo or third-party marks. They do not determine the rights to music you create or import. Check the terms for your samples, voicebanks, plug-ins and model services.

| Component | Location and terms |
| --- | --- |
| Signalsmith Stretch and Linear | The native audio sources under `crates/humhum-audio/native/` include upstream MIT notices in `LICENSE-stretch.txt` and `LICENSE-linear.txt`. |
| Spotify Basic Pitch | The model in `crates/humhum-vocal/models/basic-pitch/` ships with its Apache-2.0 license and NOTICE. |
| [JUCE 8.0.6](https://github.com/juce-framework/JUCE/tree/8.0.6) | CMake downloads the framework for the separate VST3 host. The host uses AGPLv3. Two local patches in `workers/vst3-juce-worker/cmake/` change VST3 class identification and automation. Keep the JUCE notices and the worker license with the build. |
| [MinHook 1.3.4](https://github.com/TsudaKageyu/minhook/tree/v1.3.4) | The worker build installs the upstream license as `licenses/MinHook.txt`, including the disassembler notices. |
| [Steinberg ASIO SDK](https://www.steinberg.net/developers/) | The Windows build downloads the SDK separately. Its LICENSE.txt describes the proprietary and GPLv3 options. The build installs the GPLv3 text and the SDK notice in the licenses directory. Check any file-specific notices before distribution. The SDK is excluded from Git. |
| [ONNX Runtime](https://github.com/microsoft/onnxruntime) | The CPU runtime and its license and notices are extracted from the pinned Microsoft wheel at packaging time. |
| [Node.js](https://nodejs.org/), TypeScript, PDF.js, Playwright and native Canvas bindings | The desktop agent bundles JavaScript dependencies and includes a Node executable and reader modules. The desktop dependency versions are locked in `apps/desktop/package-lock.json`. |
| Inter, JetBrains Mono, Noto Sans SC | The desktop bundles Fontsource fonts under the SIL Open Font License. |
| Lucide and LobeHub icons | See the licenses in the corresponding npm packages. Provider marks belong to their respective owners. |

## Before distributing binaries

Review the complete dependency closure of the exact build, include applicable notices, and provide corresponding source and build instructions for components that require them. The portable build copies notices into `licenses/`. This inventory highlights the distributed assets and native dependencies and is not a complete software bill of materials.

The test downloader retrieves third-party plug-ins and sample libraries into a local build directory. They have independent terms. Commercial plugins, external adapters, voicebanks, user projects and credentials are outside this repository.
