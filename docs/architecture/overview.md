# Architecture

[简体中文](overview.zh-CN.md) · [Docs](../README.md)

The desktop and MCP clients share a Rust daemon. The daemon owns the active project, validates edits and publishes compiled playback plans. A desktop session can start its own daemon or connect to an explicitly configured one.

```mermaid
flowchart LR
    UI[Desktop editor] --> T[Tauri host]
    A[Desktop agent] --> T
    M[MCP client] --> S[humhum-mcp]
    T --> D[humhum-daemon]
    S --> D
    D --> P[Validated project state]
    P --> C[Compiler]
    C --> E[Audio engine]
    P --> H[History and assets]
    E <-->|IPC| V[VST3 worker]
    E <-->|IPC| IO[ASIO worker]
```

## Source map

| Directory | Contents |
| --- | --- |
| [apps/desktop](../../apps/desktop/) | React editor, Tauri host and agent runtime |
| [crates](../../crates/) | Rust engine, project state, compiler, daemon and MCP |
| [workers](../../workers/) | VST3 host and Windows ASIO process |
| [proto](../../proto/) | gRPC definitions |
| [resources](../../resources/) | Instrument profiles and composition scenarios |
| [examples/vst3-adapter](../../examples/vst3-adapter/) | Example plugin adapter |
| [scripts](../../scripts/) | Build, release and integration checks |
| [docs](../) | Guides, architecture and evaluation methods |

## From an edit to audio

1. Commands and payloads are defined in [humhum-schema](../../crates/humhum-schema/). The [gRPC API](../../proto/humhum.proto) links host processes to the daemon.
2. [humhum-state](../../crates/humhum-state/) validates an edit before committing a revision. A batch produces one commit. History and immutable assets can be persisted without blocking the audio callback.
3. [humhum-compiler](../../crates/humhum-compiler/) consumes the project and instrument profiles to produce a playback plan. Time and device access stay outside the compiler.
4. [humhum-audio](../../crates/humhum-audio/) prepares buffers and renders the plan for playback or offline export. The [real-time rules](../development/engineering.md#real-time-audio) prohibit file I/O and blocking locks in the audio callback.
5. The separate [VST3 worker](../../workers/vst3-juce-worker/) hosts native plugins. Rust communicates through versioned IPC and shared memory. Plugin adapters use the [adapter protocol](../protocols/vst3-adapter.md).

## Application and project data

The desktop host and MCP share the daemon’s active project and branch. Validated edits produce immutable revisions. The compiler turns them into playback plans. The audio thread consumes prepared data. Separate processes host plug-ins and handle ASIO device I/O.

The application stores the display language, model connections and scan indexes. Project directories contain tracks, clips, history, media and plug-in state referenced by hash. Copy the entire directory when moving a project. The application resolves external resources from its settings.

[Storage](../development/STORAGE.md) · [Numeric writes](../development/NUMERIC.md) · [Desktop assistant](agent-harness.md) · [Composition lab](composition-lab.md)
