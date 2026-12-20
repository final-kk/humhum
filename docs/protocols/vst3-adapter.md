# HumHum VST3 adapter protocol v1

[简体中文](vst3-adapter.zh-CN.md) · [Documentation](../README.md)

See the [VST3 example adapter](../guides/adapter-development.md) for runnable code and end-to-end tests.

## Installation and identity

- In the portable Windows build, the application root is the directory containing `humhum-desktop.exe`. The desktop app passes this root to the daemon at launch. A standalone daemon defaults to its own executable directory. Other distribution layouts may specify an application root explicitly.
- At startup and on explicit rescans, the host checks immediate subdirectories of `<application root>/adapter/`. Unicode and spaces are supported. The directory name locates a package. Its manifest supplies the registered identity. Each package uses `manifest.json`, falling back to `manifest.toml` only if the JSON file is absent. The host returns JSON read, parse or validation failures as package diagnostics. All declarations sharing a duplicate ID are disabled.
- JSON and TOML share a versioned schema. Manifest fields are `manifest_version`, `id`, `match.format`, `match.class_id`, `match.version`, `runtime.kind`, `runtime.entrypoint`, `runtime.protocol_version` and `capabilities.provides`. Declarations can include standard capabilities and vendor capabilities namespaced by adapter ID. The entry point is relative to the package. After resolving the path, the host verifies that it stays inside the package and launches it with native arguments.
- `plugin_key` combines the format with the factory’s Audio Module Class CID, represented by 32 uppercase hexadecimal characters. `installation_id` binds the component, architecture and canonical local module path. `instance_id` binds an instance in the current project. The daemon wraps the adapter, component and adapter-generated local sound key in a stable opaque `instrument_id`.
- Multiple installation or adapter candidates must resolve to a unique match. Without an installation ID, the host automatically selects a candidate only if exactly one is compatible. Older projects use the module path and old ID to find a unique match. Explicit IDs that fail to match, conflict or are ambiguous produce diagnostics.

The local Kontakt 8 factory returned component CID `5653544E694B386B6F6E74616B742038`. FM8 and FM8 FX returned `5653544E696638666D38000000000000` and `5653544E698638666D38206678000000`, respectively.

## Public API

Capabilities retain their existing versioned IDs. An adapter supplies an agent-facing title, summary, one primary category and relationships scoped to targets. Details include parameters, actual effects and examples. HumHum filters by target and availability first, then by category, query or related capability. The default page size is 20. Pass `next_cursor` with the same query for subsequent pages. Target-level diagnostics summarize why some entries cannot be called. When a HumHum session initializes with a matching Kontakt 8.14.1 installation, the Windows adapter enables Developer Features by default for the current local user in both the standalone and VST3 versions.

The daemon, `humhum-api` and MCP use the same schema types from `humhum-schema`. The tool list is fixed. Available capabilities depend on the target and adapter runtime state.

| Tool | Request | Result |
| --- | --- | --- |
| `list_adapter_capabilities` | `target`. Optional `category`, `query`, `related_to`, `limit`, `cursor` | Summaries of callable capabilities for this target, next-page cursor and target diagnostics |
| `describe_adapter_capability` | `target`, `capability_id` | Description, input and output schemas, applicable targets, change type, related capabilities and examples |
| `call_adapter_capability` | `target`, `capability_id`, `arguments` | Data validated against the result schema or a structured error. Project changes include a revision and instance ID. |
| `search_instruments` | Optional `query`, `category`, `limit`, `cursor` | Sounds across installed VST3 plug-ins, installation IDs and a continuation cursor |
| `load_instrument` | `track_id`, `instrument_id`, optional `installation_id` | The sound actually loaded, instance ID, project revision and known articulation mapping status |
| `save_project` | `file_path` | Confirmation that the current project was written to the specified project directory |

`target` is a tagged union. An installation target uses `plugin_key` and an optional `installation_id`. An existing instance target uses `instance_id`. The daemon resolves the actual installation from the current project. A track target uses `track_id`, `plugin_key` and an optional `installation_id` to create an instance. Offline file capabilities may use an installation target and resource references in the arguments.

`instrument.list@1` accepts query criteria and returns sound IDs, display names, categories, installation IDs, loadability and reasons. `instrument.load@1` accepts a sound ID, prepares a new instance and commits it to the target track. Vendor capabilities use versioned IDs such as `native-instruments.kontakt/multi.get_multi_name@1`. Functions and constants in the Kontakt manual are accessible through the adapter’s individual capability entries.

`search_instruments` first resolves matching adapters by installation identity. A unique matching adapter must provide both listing and loading capabilities. The host delegates queries to it and reports missing capabilities, ambiguous matches and call failures through diagnostics. Installations without a matching adapter use standard VST3 sources. The catalog can optionally expose `category`, `offset`, `limit` and `summary_only`. Loading preserves track clips and velocity curves and commits the new source and a neutral MIDI binding in one project revision. A returned `profile_id` of `null` indicates that the sound has no matching verified mapping. Enumerate articulations only from data explicitly supplied by public vendor interfaces. Never derive articulation lists from OCR, screen pixels or audio inference.

### Standard VST3 sounds

The worker uses a temporary offline instance to enumerate lists in `IUnitInfo` with public Program Change parameters. The catalog also scans `VST3 Presets` in Windows Documents, Roaming AppData, ProgramData and the application root, plus absolute paths explicitly specified by `HUMHUM_VST3_PRESET_PATHS`. Presets match by the component CID in the file. Search results report `kind` as `vst3_program` or `vst3_preset`, respectively.

Sound IDs returned by a search bind the installation, version and source. Loading rechecks routing and verifies the program list, index and name or checks whether the preset file has moved or changed. The worker applies a Program Change or a standard preset in a temporary instance and captures the component state. The daemon commits through the same preflight checks and project transaction. Projects store component state and an optional load record. Reopening restores only the plug-in state. The record supplies the historical sound name for display.

## Process protocol

- Use newline-delimited UTF-8 JSON-RPC 2.0 over stdio and send diagnostics to stderr. Request and response IDs must match. `initialize` accepts the bridge protocol version and installation and target context. It returns the protocol version, adapter ID, capability versions, availability and reasons.
- `capabilities.describe` provides capability descriptions and schemas. `capabilities.call` accepts a capability ID, validated arguments and target context. It returns data or a state awaiting commit. The daemon checks the handshake against the manifest, validates arguments and responses, and enforces message size and time limits. Diagnostics distinguish ambiguous installations, unavailable capabilities, invalid arguments, plug-in rejection, process errors and project conflicts.
- Kontakt accepts NI arguments as positional arrays. Known parameter names appear in each position’s schema `title`. Aux sends, instrument volume and Group volume accept a number or the string `"-inf"`, which represents NI’s `-math.huge`. MIR peak, RMS and loudness analyses also return `"-inf"` for silent files. When public signatures differ from local behavior, follow the tested Kontakt 8.14.1 calls.
- Adapter calls have a 60-second limit. Kontakt catalog collection and metadata reads may each launch an isolated standalone task. Each script waits up to 24 seconds. Handshakes and capability descriptions retain their respective limits of 5 and 30 seconds.
- File capabilities receive resolved resource references and return references or structured data. Prepared component states must match the target’s CID, version and data format. The daemon validates paths and reads the data. External tools receive summaries.
- Follow each capability description for replayable reads and changes. If the MCP connection drops, preserve the error. The caller can query the project revision and instance state before retrying to establish whether a change took effect.

During a call, `job.directory` is the working directory the daemon created for that request. If negotiated, instance calls receive `job.input_state_path` containing the instance’s current JUCE state. It is cleaned up with the request. Return a new state as `prepared_state` containing `class_id`, `plugin_version`, `relative_path` and a `scope` of `package` or `job`. Omitting `scope` selects the adapter package directory. The daemon verifies the actual plug-in version, path containment, file size and worker restore result.

For an instance target, Kontakt’s `utility.get_file_info` extracts native `IComponent` bytes from the current `job.input_state_path` and passes them to NI Lua to read header metadata. The call uses an empty argument array. It returns format, version, library and the number of regular instruments declared in the file. `multi.get_num_instruments` reads the rack and counts Banks according to NI slot semantics. Instance file information omits temporary paths and unpopulated Group or Zone counts.

Daemons supporting the editor extension advertise `editor_file_task` in the `features` array of `initialize` parameters. After a successful handshake, an instance target can return that field in a successful `capabilities.call` response. Its `relative_path` identifies an existing input file in the request directory. Its `receipt_path` identifies a dedicated receipt file that does not yet exist in that directory. In this case `result` is `null` and the adapter need not return `prepared_state`. After validating the task file, the daemon restores a clone in a separate worker using the current instance’s component identity, version and saved state. The worker delivers the file directly to the clone’s own hidden VST3 view. The UTF-8 JSON receipt contains a `result` or `error` string. The daemon accepts receipts only from the current request directory and validates output against the declared capability. For project writes, it captures VST3 state from the clone and follows the normal preflight and commit process. Reads and failed operations destroy the clone and return immediately.

Omitting `prepared_state.format` selects VST3 state. You can also specify `{"kind":"vst3_state"}` explicitly. Track targets can use `{"kind":"startup_file","source":"<absolute path>"}` with `scope: "job"`. The daemon uses a separate Windows worker to redirect the component’s read-only opens of that absolute path to the job file. Once the worker confirms an actual read, it captures the VST3 state produced by the component for normal preflight and commit. The original source file remains untouched. Redirection ends when the temporary worker exits. Kontakt 8.14.1 uses this format to load a new track source from a Multi generated by NI Lua.

For `instrument.list@1`, the daemon maps the package-local keys `local_key` and `parent_instrument_key` to `instrument_id` and `parent_instrument_id` respectively. For `instrument.load@1`, it verifies the adapter and CID encoded in the ID, then passes the package-local sound key to the adapter. API descriptions expose the mapped fields.

## Project commits and hosting rules

Adapters operate on the control plane. The worker provides general VST3 hosting. Where a vendor-specific hosting bridge is involved at any stage, document the applicable versions and target contexts explicitly. Queries on existing instances use their current state. Editing an existing instance preserves its logical instance ID. Loading a new sound on a track creates a new ID.

Before committing, the daemon strictly checks the candidate’s component identity and state restoration and rechecks the project, branch, revision and target. It publishes undoable changes through CQRS commands, a compiled plan and slot switching. Failure releases candidate resources. Slots are reclaimed after the old graph retires. If the active worker fails, recovery uses committed state. The coverage table records separate outcomes for standalone Lua file tasks, standard VST3 parameters and state, and the hosted instance bridge.

Vendor capabilities that accept output paths may write external files before the project commit. Project rollback and undo affect only project state. Existing exports remain on disk.

[NI Kontakt Lua API](https://docs.native-instruments.com/online-guides/kontakt-api-reference-manual/en/welcome-to-the-kontakt-lua-api-reference-manual) · [Steinberg VST3 API](https://steinbergmedia.github.io/vst3_dev_portal/pages/Technical%2BDocumentation/API%2BDocumentation/Index.html) · [JSON-RPC 2.0](https://www.jsonrpc.org/specification)
