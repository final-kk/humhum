# Engineering guidelines for humhum

[简体中文](engineering.zh-CN.md) · [Docs](../README.md)

Use the [architecture and source map](../architecture/overview.md) to locate the component you are changing. The [contribution guide](../../CONTRIBUTING.md) covers licensing, setup and verification. See [portable builds](portable.md) for packaging.

## Real-time audio

These rules cover the entire call path from the `cpal` callback through `process_block` and DSP nodes.

- Preallocate buffers in `prepare()`. Never allocate or free heap memory on the audio thread, including when growing collections or dropping old snapshots.
- Use atomics, lock-free snapshot swaps or lock-free single-producer, single-consumer ring buffers for cross-thread communication. Blocking locks, system calls, I/O and log formatting must stay off the audio thread.
- Prevent panics. Check indexing and division explicitly, avoid `.unwrap()` and `.expect()`, and guard DSP output against NaN and infinity.

## Process and shared memory boundaries

Keep platform-specific IPC and audio code behind thin OS adapters. The Rust core and desktop use `MIT OR Apache-2.0`. The separate JUCE VST3 worker uses AGPLv3 and the ASIO worker uses GPL-3.0-only. See [third-party notices](../../THIRD_PARTY_NOTICES.md).

- Keep JUCE sources, linking and FFI out of Rust crates. Communicate with the VST3 worker through pipes or sockets and shared memory. The worker hosts plug-ins and editors. Timeline, musical interpretation, mixing graph, project state and MCP stay in the core.
- Change shared layouts in `humhum-worker-ipc` and `vst3-juce-worker` together. Use `#[repr(C)]` in Rust and `alignas` with `static_assert(sizeof(...))` in C++. Headers include `magic` and `protocol_version`. Specify `Acquire` and `Release` ordering and verify the handshake. Report IPC timeouts and plug-in failures to the control plane and MCP.

For vendor-specific features, see the [VST3 adapter protocol](../protocols/vst3-adapter.md).

## Project edits and history

- Define MCP inputs, project state and commands in `humhum-schema` with Serde and JSON Schema. Use the same [numeric write rules](NUMERIC.md) for individual edits, batches, previews and live controls. Declare each field’s bounds and precision or preserve source precision explicitly. Never rewrite untouched values through display formatting or serialization.
- Route MCP and Tauri edits through typed `Command` values and `humhum-state` validation. Publish immutable revisions without mutating playback state. Given the same `ProjectState` and `InstrumentProfiles`, the compiler must produce the same `CompiledPlan` regardless of devices or clocks.
- Each atomic content change creates one commit. Keep commit hashes separate from event counters. Undo, redo and history jumps move the active branch HEAD and record the move. Checkpoints preserve HEAD and undo positions. Audition historical snapshots offline. Before applying a snapshot, validate the reviewed revision and publish the new playback plan.

## Storage and recovery

Use [storage and path rules](STORAGE.md#path-rules) for directory layouts, history objects and exports.

- Resolve IDs and relative paths against explicit roots with `humhum-paths`. Reject traversal, device aliases, symbolic links and junctions. Keep physical plug-in paths out of project data. Bind asynchronous work to the originating project instance.
- Keep application settings, credentials and scan indexes separate from projects. The desktop UI uses typed host snapshots and events. Keep persistent application data out of browser storage.
- Keep project JSON, commands and IPC control frames free of inline binary and Base64. Reference immutable plug-in state by `state_blob`, the lowercase SHA-256 of the uncompressed payload. Store opaque objects under `blobs/<sha256>.bin`. Complete all referenced objects atomically before replacing the history index.
- Use a single writer for in-place saves. Flush before switching projects, saving elsewhere or exiting. Report failures. Publish mixes and stems together and return relative paths. Only managed, rebuildable caches are safe to clear. Preserve recordings awaiting recovery, media, voicebanks, sessions and plug-in state.

## Agent permissions and editing

Both execution modes share [host validation and receipts](../architecture/agent-harness.md). Switch modes only between complete steps.

- Read the active project through scoped in-memory tools. Switch branches explicitly. Bind approvals, evidence and selections to the submitted steps and reviewed revision. Single edits and `apply_project_edits.steps` share arguments, defaults and validation. The host generates IDs, resolves references and commits a successful batch once.
- `write_notes` adds notes. `patch_notes` changes only specified fields on previously read IDs. `replace_notes` requires a current revision and full read coverage. Replacing entire curves, sends or chord lists requires an explicit request.
- Report VST3 parameter writes only after worker readback, state capture, commit and playback plan publication. Manual editor changes require explicit synchronization.
- Resolve calls using the user’s connection, model and protocol capabilities. Preserve the selected role and billing source. Keep credentials out of logs and ordinary UI snapshots. See [tool permissions](../agent/tools.md#settings-permissions-and-sessions).

## Composition experiments

[Composition experiments](../architecture/composition-lab.md) use the same host safeguards as ordinary projects. Keep execution, musical organization and historical intent strategies independent. Share only common semantics across implementations. Retain failure evidence and reproduce problems before drawing conclusions. Report engineering correctness, model experience and human judgments separately. Mark missing evidence as untested and preserve ambiguous results.
