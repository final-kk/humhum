# HumHum files and storage locations

[简体中文](STORAGE.zh-CN.md) · [Documentation](../README.md)

Application preferences and indexes stay on the local machine. Music, conversations and runtime caches travel with the project. For plug-ins, sound libraries and other resources shared with other applications, HumHum records only the search locations. You can change the application data directory and project collection independently.

| Where to look in Preferences | Windows default | Purpose |
|---|---|---|
| App settings → Storage & paths | `%LOCALAPPDATA%\humhum\` | Global settings, scan records, logs and runtime files |
| App settings → Storage & paths → Default location for new projects | `%LOCALAPPDATA%\humhum-projects\` | Parent directory for new projects |
| App settings → Agent & models | `<app data>\agent\` | Agent behavior, models, authorization and imported scripts |
| App settings → Virtual singers (DiffSinger) | `<app data>\voicebanks\` | Optional default voicebank search folder |
| Project settings → Storage & cache | `<project>\` | Current project contents and disk usage by category |
| Project settings → Import & export | `<project>\exports\` | Default directory for finished exports |

## Locating application data

The desktop app, daemon and MCP use [humhum-paths](../../crates/humhum-paths/src/lib.rs) to resolve paths. On Windows, the first applicable option in this list determines the location for the current launch.

1. The `--config-dir <absolute directory>` argument.
2. The `HUMHUM_CONFIG_DIR` environment variable.
3. A `portable.flag` file beside the executable. When present, it selects the adjacent `data\` and `projects\` directories.
4. A `location.json` file in the system’s default application data directory pointing to a user-selected directory.
5. `%LOCALAPPDATA%\humhum\`.

Other platforms use `$XDG_DATA_HOME` or `$HOME/.local/share` as the base directory. Unavailable directories and corrupt configuration produce errors. Even with an explicit configuration directory override, the project collection still comes from `paths.json` or the system default. For isolated tests, also specify the destination for new projects or use a separate portable directory.

Finish running tasks and save pending settings before switching. The switch checks write access, instance locks, links and configuration structure. If the destination already contains settings, the app uses them. For an empty destination, the app first stages and validates the application configuration and `agent\` on the destination volume. Once validation succeeds, it updates the startup location. Restart to use the new location. The original directory stays intact and the two configurations remain separate. Switching settings leaves caches, logs, projects, external plug-ins and voicebanks in place. To keep using voicebanks from the old location, add their directory to the resource search paths. Remove any active command-line or environment override before switching through the interface.

```text
<app data>/
  settings.json                 Audio, MIDI, editing, shortcuts, network and recent projects
  paths.json                    Project collection, default import folder, plug-ins, presets, voicebanks and profiles
  ui.json                       Language, theme, dock layout, panels and editing tool preferences
  agent/
    settings.json               Selection sync, scripts, search connections, switches and default services
    providers.json              Connection instances, protocols and custom endpoints
    models.json                 Enabled models and user-supplied specifications
    bindings.json               References by purpose
    credentials.json            Dedicated model and search API keys. Reused credentials store only a connection reference.
    oauth/<connection ID>/      Local subscription registration and authorization
    scripts/                    Imported scripts
  knowledge/
    knowledge.sqlite            Knowledge packs, full-text index, vectors, local corrections and sound links
    e5-small/                   Fingerprint-verified ONNX text model, tokenizer and manifest
  cache/
    vst3.json                   Plug-in scan fingerprints and index
    voicebanks.json             Singer index
    adapters.json               Adapter index
    instruments/<installation fingerprint>.json
                                Sounds, presets, snapshots and load locators for each indexed plug-in
    models/                     Server model catalogs and capability test results
    webview/                    WebView data for all desktop windows
  voicebanks/                   User voicebanks installed as needed
  logs/                         Rotating logs
  runtime/                      Instance locks, daemon discovery, launch handoff and cleanup requests
  .temp/                        Engine staging and preflight tasks outside any project
```

You can import, export or reset application settings and interface layout together. Agent configuration is managed separately. `agent/credentials.json` stores plaintext credentials. The directory uses the current user’s access permissions. Keys and scripts require explicit selection for export. Treat any export containing keys as sensitive. Before confirming an import, review source conflicts, intended uses, key counts and script status. Imported scripts stay disabled. OAuth sessions are excluded from exports. Copying an entire portable directory may also copy local credentials. Never distribute a directory you have used personally.

[Keyboard shortcuts](../architecture/keyboard-shortcuts.md) live under `preferences` in application `settings.json`. `shortcut_preset` selects the current layout. Each entry in `shortcut_profiles` has a unique `platform` and `preset` pair and stores only overrides and note macros. An empty binding array explicitly unbinds a command. The frontend and host share the [built-in catalog](../../resources/shortcuts.json) to check commands, modifiers, reserved keys, sequences and scope overlap. Separate shortcut export writes only `platform`, `preset`, `bindings` and `macros` for one profile to a user-selected JSON file. Separate import accepts the current platform and requires confirmation and saving. The file excludes project data, history, agent drafts and keys recorded for lookup.

Revision counters detect concurrent configuration writes. Multi-file agent commits first write a protected `.pending.json` and remove it after all writes finish. The WebUI gets state through Tauri, coalesces frequent changes and flushes them before closing. Browser storage holds no application preferences.

## Path rules

For every new path field, specify who chooses the path, its root directory and whether it is for reading or writing. Resolve each reference exactly once against its declared root. Report an error immediately if the file is missing or the root is unconfigured. Never fall back to the process working directory, a parent directory, the most recent project or another search root.

| Context | Input and stored form | Resolution |
|---|---|---|
| Machine-level directories | Use absolute paths for application data, project and import collections, instrument profiles, VST3, presets, adapters and voicebank search roots. | Application settings and host |
| Project lifecycle | MCP creation, open, Save As and DAWproject import destinations are relative to the project collection. Omit the destination for an in-place save. | The daemon uses the project collection active at call time. |
| Project contents | `media/<file>`, `history/assets/<file>`, sessions, proposals and export receipts are relative to the current project. Plug-ins and voicebanks use identifiers. | The host captures the project instance and resolves paths when preparing playback, decoding, saving or invoking a worker. |
| External material | The default tool `scope` is `project`. Only an explicit `import` uses the import collection. All inputs in a call share one scope. | Import copies the assets into the project. Commands and history reference the project copies. |
| Experiments | The workspace references sibling subprojects. Each subproject resolves its own contents against its own root. External registrations reference a directory under the project collection and project, record and commit identifiers. | The host locates the experiment by instance and run ID and verifies its origin. |
| Handoff packages | Manifest entries are relative to the package root. Project receipts are relative to the project root. | Readers use only the corresponding scope. |
| Local interaction and runtime | Native pickers, drag and drop, file associations, command-line arguments, recent items and local indexes may use actual locations. The host and native processes can exchange resolved I/O paths. | Use these locations only locally or for that operation. They cannot serve as portable project references or grant models unrestricted file access. |

Use `/` in relative paths, as in `media/piano.wav`. A single filename cannot contain directories. Reject empty segments, `.`, `..`, backslashes, drive letters, UNC paths, reserved device names, colons, control characters and trailing spaces or periods. Check every component of a managed path for symbolic links and Windows junctions. Reuse the name validation, relative path and directory resolution functions in [humhum-paths](../../crates/humhum-paths/src/scoped.rs). Audio callbacks and the compiler never query the filesystem.

Branches select versions and share a project root. Save As copies, independent worktrees and experiment subprojects each have their own root and runtime instance. After a switch, in-flight results still belong to the initiating instance. When copying a project, read media against the source root and write against the destination root. Users handle old layouts and configuration themselves. The application neither scans for nor moves old files, and it leaves project, history and protocol version numbers unchanged.

## Project entry point and lifecycle

New projects use a new directory with no required suffix. Select either the directory or its `project.humhum` file. The entry point is UTF-8 JSON and must include `format: "humhum"`, the current schema version and track order. Opening also validates the history index, project identity and active snapshot. Missing entry points or required history data prevent opening. There is no legacy format detection, renaming or automatic conversion.

Startup normally opens the welcome page, with the most recent project listed first. Tracks and plug-ins load only after project selection. A project explicitly supplied through a file association or startup argument opens directly. If opening fails, the welcome page explains why. Closing the current project returns to the welcome page. Recent entries confer no runtime permissions. In portable mode, recent projects in the default `projects\` folder use relative paths so the app can find them after you move the entire application directory. External absolute paths stay unchanged.

In both mode 1 and mode 2, each project version committed by the desktop assistant queues a background save of the current project snapshot, including earlier manual edits. Successive commits can share a disk write while retaining history commits and undo positions. Later manual edits still need saving. Switching projects or exiting waits for pending writes. Failure keeps the unsaved indicator visible and prompts a retry. Manual saving with Ctrl+S waits for the write result.

```text
My composition/
  project.humhum                Entry point, master bus, global information and track order
  settings.json                 Timeline, piano roll, collapsed state and export preferences
  tracks/<track_id>.json        Current track
  clips/<clip_id>.json          Current clip
  blobs/<sha256>.bin            Immutable non-media binary objects
  media/                        Committed audio, samples, recordings and freeze results
  history/                      Commits, branches, checkpoints, snapshots, clips and archived assets
  proposals/                    Project proposals
  agent/
    sessions/                   Conversation history for each session
    attachments/                Original attachments
    audio/                      Generated audio and audition material
    tool-results/               Tool receipts and supporting references
  exports/
    20261214-2148-105-a1b2c3d4/
      Demo.wav                  Mix for this export
      Demo.stems/               Individual tracks from the same export
    20261214-2148-105-e5f60718/
      arrangement.mid           MIDI from another export
  .cache/vocal/                 Rebuildable singing renders
  .cache/previews/              Temporary previews
  .recovery/                    Unfinished recordings and recordings that failed to commit
  .temp/                        Intermediate files for decoding, time stretching and project tasks
```

Directories are created as needed. Close the project before moving or backing it up, then copy the entire folder. History stays at format v2. Current contents and snapshots share plug-in state addressed by hash. Audio is stored as WAV or FLAC. Project JSON, commands, history and cross-process control frames contain only text and references. Musical edits pass through CQRS and commit history. Interface state, sessions and finished exports are saved separately.

Save As requires a destination that does not exist and disallows nesting a project inside the current one. The host stages the copy on the target volume, reads it back and verifies HEAD before publishing. By default, the copy keeps history, media, plug-in state, project preferences, proposals and sessions. You can exclude sessions and related attachments or opt to include finished exports stored in the project. Temporary files, caches and recordings awaiting recovery stay behind. Opening a copy creates a new instance. Each instance isolates asynchronous tasks and session writes. Branches of one project share its sessions. Projects contain no authorizations, script execution permissions or model keys.

## Exports and recovery

For each formal export or ordinary render that requests a saved file, the host creates a batch at `exports/YYYYMMDD-HHmm-SSS-xxxxxxxx/`. The date, hour and minute use local time. `SSS` gives three digits of milliseconds. The format omits seconds. The suffix consists of the first eight lowercase hexadecimal characters of the SHA-256 digest of the job’s random UUID. You can export the same filename repeatedly. Directory names sorted within a minute may differ from the exact order of creation.

- The first export creates `exports/` as needed. All files go into the same project’s `.temp/` first. The host publishes the complete batch together. A batch name collision fails immediately and preserves the original directory. Callers provide only a filename and open the result using the relative location in the success receipt.
- WAV, FLAC, MIDI, DAWproject and handoff packages follow the same rule. Audio defaults to 48 kHz, 24-bit WAV with stems off. When enabled, `Demo.stems/` holds stems aligned with `Demo.wav`. Both stay in one batch. A handoff package also keeps its instructions, manifest, reference mix, stems, optional dry tracks, MIDI and DAWproject files in one batch.
- Project preferences retain format, sample rate and stem selection. To deliver to another location, select the entire batch under **Project settings → Import & export** and choose an external parent directory. Copying preserves the batch name, refuses to overwrite a directory of the same name and leaves the location of future exports unchanged.
- Temporary auditions go to preview or temporary storage. Audio retained with a conversation goes to `agent/`, recordings and freeze results placed on tracks go to `media/`, and experiment stage samples go to `research/`. Cache cleanup must preserve finished exports and evidence.

Recordings first go into `.recovery/`. Temporary files are reclaimed after audio validation, asset staging and the state commit all succeed. If an error returns a recovery location, preserve the original recording there first. Generated material imported into the arrangement has a permanent copy under `media/`. Deleting a conversation leaves material on tracks intact.

## Caches and external resources

- Schedule cleanup separately in app or project settings. You can cancel before restarting. At the next launch, cleanup runs after the application acquires the corresponding instance lock. WebView cleanup precedes window creation. Only recognized indexes, model caches, hash-named vocal caches and designated browser cache subdirectories can be removed. Cleanup refuses to traverse symbolic links or Windows junctions.
- Never treat voicebanks, recording recovery files, media or user exports as caches. When moving to another computer, install commercial plug-ins and voicebanks on that machine and configure their search paths.
- By default, VST3 discovery scans Windows shared and per-user plug-in directories. You can add explicit search paths. Preset discovery reads `VST3 Presets\` in system and application directories as well as user-configured preset folders. Adapters are read from `adapter\` beside the executable and from explicit search directories. Use `paths.json` or `--profiles-dir` for external instrument profiles.
- DiffSinger expects `dsconfig.yaml` in the voicebank directory, bundled vocoders under `dsvocoder\` and shared vocoders under `vocoders\` in the voicebank search root. See [local packaging](portable.md).
- Native Instruments IPC still depends on vendor system directories. The host designates `runtime/plugin-quarantine/` for damaged lock files. If an atomic move across volumes is impossible, the operation reports failure and preserves the original lock.

**VST3 plug-ins & instruments.** **Save and rescan** reuses fingerprints for unchanged plug-in files, then refreshes internal instruments and standard VST3 presets according to your settings. **Full rescan** ignores plug-in fingerprints. Turning off **Scan instruments and presets inside plug-ins** skips automatic sound indexing. You can still refresh sounds for one row, for filtered results or for all plug-ins at once. Rescan plug-in files after adding or upgrading plug-ins or adapters.

Scan thread counts follow app settings. At the start of each batch, the background process sets a ceiling based on the number of logical cores available to that process. **Auto** uses half, rounded down, with a minimum of 1. **All cores** uses the current ceiling. **Manual** takes an integer from 1 to that ceiling. When moving to a different machine or losing access to some cores, the process caps the saved manual setting at the current limit. This setting applies to host scanning and adapters that support parallel validation. Single-file plug-ins requiring native initialization are still probed one at a time. Audio playback and project opening use separate concurrency settings.

You can queue additional plug-ins while a sound refresh runs. Each installation enters the queue once. Cancel individual items or the whole batch. As long as the background process remains active, closing Preferences leaves the refresh running. Reopening Preferences reconnects to the current queue. Full plug-in file scans and manual sound refreshes are mutually exclusive. Filters can be combined. Adapter support reflects currently enabled adapters. Effects that have never been indexed can also receive their first refresh. Yellow warnings indicate usable results with details you can expand to inspect missing items. Red indicates a failed scan or an unavailable adapter.

The host publishes each installation’s index atomically. All projects share it immediately. The previous index remains searchable during a rebuild. A failed refresh reports an error and keeps the last results for the same installation. Cache cleanup recognizes only managed indexes named by installation fingerprint. Loading rechecks the installation identity and file location. Projects record both the installation fingerprint and component identity. Loading first tries the specified installation. After a location change, it accepts only a unique component and role match. Multiple candidates require explicit relinking. Short IDs derive from the installation fingerprint, source and sound key. You can reuse them after restarting. Run the query again to replace old cursors.

**Music knowledge base.** Use Preferences to import the separate `.hkb` file and model folder. The `knowledge/` directory moves with application configuration and survives cleanup of rebuildable caches. A plug-in catalog rescan rebuilds only the corresponding version’s sound links. Projects and history store no copies of the model or knowledge base. Each import starts with a preview where you decide how to handle conflicting fields and upstream deletions. See [knowledge data and search](../guides/music-knowledge.md).

**Optional Native Instruments adapter.** One package provides presets for Kontakt, other NI instruments and effects by component CID. NI components in the same scan batch share a temporary file inventory built from library registrations on the current machine. Each component validates and publishes its own sounds. Different adapter packages and batches work independently. The temporary inventory is cleaned up after scanning. Original presets in sound libraries stay in place without being copied individually into the app cache. Komplete Kontrol sounds are grouped by their actual plug-ins. Place the package in `adapter\kontakt-vst3\`.

In the separate adapter repository, `src/lib.rs` and `src/lua.rs` read `ContentDir` and the Kontakt 8 `InstallDir` from the Windows registry under `SOFTWARE\Native Instruments\<product>`. They also check `Native Instruments\User Content\` under the system Documents folder. Batch indexing uses these locations. Standalone Kontakt queries can also use Lua to discover additional library locations.

Battery 4 reads its default Multi from `%LOCALAPPDATA%\Native Instruments\Battery 4\default\battery_def.nkm` in read-only mode. During a scan, it checks references against sample directories and reports diagnostics for kits with missing files. Guitar Rig 7 uses a temporary rack readback to filter out racks that cannot be fully restored locally. Reaktor uses the original ensemble file path in the registered library. Keep that file available when reopening the project. FM8 separates instruments from effects using component type and audio routing from the preset. The project BlobStore still saves the plug-in state used at load time. The default Kontakt Multi is `%LOCALAPPDATA%\Native Instruments\Kontakt 8\default\kontakt_def.nkm`. For Lua tasks, `multi_path` is a project-relative NKM path. `output_multi_path` accepts only an NKM filename. After generation, read the location within the export batch from `export_path`.

See the code for [default plug-in paths](../../crates/humhum-daemon/src/vst3_manager.rs), [scan path merging](../../crates/humhum-daemon/src/vst3_scan.rs), [presets](../../crates/humhum-daemon/src/vst3_adapters/standard.rs), [adapters](../../crates/humhum-daemon/src/vst3_adapters/registry.rs), [voicebanks](../../crates/humhum-vocal/src/diffsinger.rs) and [vocal caches](../../crates/humhum-daemon/src/vocal.rs).

## Processes and verification

The desktop app first tries the daemon for the current data directory. The handshake checks the process and root directory. Discovery information lives in `runtime/daemon.json`. A second desktop launch for the same data directory forwards its request to the existing instance. Standalone MCP can specify `--addr` explicitly. Scripts can query the instance with `get_workspace` and manage projects with `new_project`, `open_project`, `save_project` and `close_project`.

[Path service](../../crates/humhum-paths/src/lib.rs) · [Cache allowlist](../../crates/humhum-paths/src/cache.rs) · [Directory switching](../../crates/humhum-daemon/src/config_store.rs) · [Project lifecycle](../../crates/humhum-daemon/src/service/workspace.rs) · [Agent integration](../agent/tools.md) · [Desktop smoke test](../../apps/desktop/storage-smoke.mjs)

## Experiment workspaces

`workspace.humlab` is the entry point to an experiment. The common starting point and subprojects are siblings. Each subproject opens through its own `project.humhum`. The `research/` directory holds tasks, raw evidence, rendered samples, research notes and evaluations. Keep it out of regular cache cleanup. `origin.json` records provenance only. Explicitly registered external experiments still depend on the source directory under the current project collection. Results go to `exports/<batch>/` under the experiment root. The export includes the research index and evidence and leaves subprojects and externally registered originals in place. The app records recent workspace paths only in `lab-recent.json`. See [Composition and experiment workspaces](../architecture/composition-lab.md) for the layout and migration procedure.

## Desktop language

The application data directory’s `ui.json` stores `locale`. When no language has been selected at first launch, the interface prompts you to choose Simplified Chinese (`zh-CN`) or English (`en`). You can switch languages in settings later. The host persists the choice at the application level. Projects and history omit this field.
