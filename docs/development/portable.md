# Build a local portable release

[简体中文](portable.zh-CN.md) · [Documentation](../README.md) · [Storage](STORAGE.md) · [Interface languages](i18n.md)

Run this command at the humhum repository root. The script builds the Windows x64 desktop app, agent, daemon, MCP gateway, JUCE worker, ASIO worker and DiffSinger CPU worker, then prints the portable directory.

```powershell
pwsh -File scripts/publish-local.ps1 -SkipAsioSelfTest
```

Each run creates `local-release/<timestamp>/humhum-portable/`. Git ignores `local-release/`. You can keep using earlier builds and leave their projects and adapters in place.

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

Copy the entire directory and double-click `humhum-desktop.exe`. Windows needs a working WebView2 Runtime. The desktop launches the daemon from its own directory and shuts down that daemon and its workers on exit.

To use a daemon started separately or managed by another desktop session, set `HUMHUM_DAEMON_ADDR` to its gRPC address before starting the desktop. The desktop checks the daemon's application directory and data directory. The MCP gateway also accepts an explicit `--addr`.

## External agents

Open `humhum-portable` with an external agent and ask it to read `AGENTS.md`. The release script copies the repository’s [English](../../AGENTS.md) and [Simplified Chinese](../../AGENTS.zh-CN.md) user guides directly into the package. They cover connection, arranging and export. For experiment reviews, the package also includes the bilingual [research guide](../../scripts/release/research/README.md) and the matching read-only `humhum-research.exe`. Run `.\humhum-research.exe list` to locate experiments.

Every release includes this material. The script leaves existing project directories untouched. Copying only the desktop executable omits the handoff files. During packaging, the script runs only the tool's `--help` command and leaves the builder's private experiments unread.

## MCP and scripts

The [MCP arranging guide](../../scripts/release/MCP.md) covers external agent setup and sample calls. Run `.\humhum-daemon.exe --headless` from the portable directory or connect to the running desktop engine. You can ask your agent to read `MCP.md` or `MCP.zh-CN.md` in that folder and set up the service. The default gateway configuration passes `--mode script`. Pass `--mode tools` for individual tools.

For development, run `node apps/desktop/agent/build.mjs` and `cargo build -p humhum-daemon -p humhum-mcp` from the repository root. Pass the absolute path to `target/humhum-agent/agent-readers` as `--script-runtime`. Run `node --test scripts/harness/mcp-script.test.mjs` to exercise both modes.

## Storage and startup

The release script leaves out `portable.flag` by default so successive builds can share local application data. The default application directory is `%LOCALAPPDATA%\humhum\` and the project collection is `%LOCALAPPDATA%\humhum-projects\`.

To move the data with the program, select portable mode under **App settings → Storage & paths** and restart, or create an empty `portable.flag` beside the executables before first use. Portable mode stores application data in `data\` and new projects in `projects\`. Close the program and wait for WebView2 to exit before moving the directory. Keep personal data and plaintext credentials out of any copy you redistribute.

```powershell
.\humhum-desktop.exe
.\humhum-desktop.exe --project (Join-Path $HOME 'Music/Nocturne/project.humhum')
.\humhum-desktop.exe --config-dir (Join-Path $HOME 'HumHumTest/data')
.\humhum-mcp.exe --config-dir (Join-Path $HOME 'HumHumTest/data')
```

Projects use ordinary directories. The installer declares the `.humhum` file association. The portable build leaves file associations unchanged. You can pass `project.humhum` directly on startup. A second launch using the same application data directory forwards its request to the running instance. With no project specified, the welcome screen shows the most recently opened project first. See [storage and project layout](STORAGE.md) for configuration details.

Vendor adapters ship from their own repositories. For the Native Instruments adapters, including Kontakt, use `scripts/publish-local.ps1` in the adapter repository. Copy the complete `kontakt-vst3/` output directory into `adapter/` in the portable build, then rescan VST3 plug-ins in humhum.

## Virtual singers

Extract a DiffSinger ONNX voicebank to `%LOCALAPPDATA%\humhum\voicebanks\<voice_id>\` with `dsconfig.yaml` at the root of the voicebank. Put a bundled vocoder in its `dsvocoder\` subdirectory. Shared ONNX vocoders belong in `voicebanks\vocoders\` or an individual subdirectory for each vocoder.

To add other voicebank directories, use **Preferences → Virtual singers (DiffSinger)** or set `diffsinger_search_paths` in the application directory's `paths.json`, then refresh. Install each voicebank separately under its publisher's license.

On the timeline, choose a virtual singer from **Track** and draw notes in the piano roll. Use the vocal toolbar to assign lyrics and audition the result. The desktop agent and MCP in Tools mode use `find_vocal_voices`, `submit_vocal_score`, `edit_vocal_score`, `render_vocal` and `get_vocal_clip`. Add `--allow-vocal-audio` to `humhum-mcp` only when you authorize that client to receive vocal waveforms.

The desktop agent keeps audition cards locally. In proposal review mode, sending project audio from a vocal track requires approval. By default, a primary model that supports audio input listens on the next step. See [listening and export checks in Script](../agent/script.md#parallel-listening-and-export-checks).

## Isolated Windows checks

Run these commands from the repository root. The smoke test uses an isolated portable copy under `target/hh-validation/`, a local mock HTTP endpoint and synthesized audio. It requires no third-party account or physical sound card.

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

## Path checks

From the repository root, run `cargo build -p humhum-daemon -p humhum-mcp`, followed by `node scripts/harness/paths-smoke.mjs`. The script allocates a separate project collection and test configuration under `target/lab/`. It checks exports with identical names, stems, handoff packages, import boundaries, relocation and rejection of paths outside the allowed roots. The directory remains available for inspection.

For other experiment scripts, first declare the project collection and allowed import roots in an isolated `paths.json`. Pass project paths relative to the collection in MCP calls. Give exports a filename only. Locate results using the current project root and the path returned in the receipt. See [path rules](STORAGE.md#path-rules).
