# HumHum VST3 Adapter protocol example

[简体中文](adapter-development.zh-CN.md) · [Documentation](../README.md)

[Example source](../../examples/vst3-adapter/src/main.rs) · [End-to-end tests](../../examples/vst3-adapter/tests/adapter_e2e.rs) · [VST3 adapter protocol](../protocols/vst3-adapter.md)

This example exposes a small Dexed catalog using the version 1 stdio protocol. The adapter returns package-relative VST3 state files for HumHum to validate and apply. The end-to-end test creates files using a freshly hosted Dexed instance.

Build the JUCE Worker and set `HUMHUM_VST3_WORKER_BIN` to the Release executable. Run `cargo test -p humhum-vst3-adapter-example` from the repository root. The test uses Dexed from `target/test-assets/vst3/`. See the [Windows integration suite](../../CONTRIBUTING.md#windows-integration-suite) for setup. The daemon, adapter package, configuration and project are isolated in temporary directories.

The ignored Kontakt test uses Kontakt, Alicia’s Keys and an independently built release adapter. Set `HUMHUM_KONTAKT_ADAPTER_REPO` to the adapter checkout. With Kontakt Developer Features enabled, set `HUMHUM_KONTAKT_TEST_LOAD=1` to exercise snapshot loading, rendering, undo/redo and cold reload. Run `cargo test -p humhum-vst3-adapter-example --test adapter_e2e kontakt_adapter_discovers_installed_instruments_via_mcp -- --ignored`.

Set `HUMHUM_KONTAKT_TEST_EDIT=1` instead to choose the hosted editing test. Enable Developer Features inside Kontakt VST3. The fixture starts from an empty default rack and creates its own WAV. It checks Group and Zone edits, failed transactions, the control instance, rendering, undo/redo, Multi export, KSP resource links and cold reload.

The host calls `instrument.scan@1` in the initialized installation session. This internal method accepts an absolute job directory in `params.directory`. Write one JSON object per loadable sound to `catalog.jsonl` and return `{"count":2,"diagnostics":[]}` for a successful two-row scan. Each row has a unique `local_key`, a display `name`, a `kind`, searchable `keywords` and an adapter-owned JSON `locator`. Optional fields are `library`, `category` and `parent` (the parent local key). The host reserves `vst3_program` and `vst3_preset` for standard sources. The load call receives the local key and the host-provided `job.selection` containing name, library, locator and optional parent. Verify the locator before use. Version ranges describe compatibility and never gate matching.

## Component families

A package may add a `components` array to its manifest. Each entry supplies its own `id`, `match` and `capabilities`, sharing the primary runtime. The host uses the selected installation CID for initialization and checks that the returned adapter ID and capabilities agree with that binding.

Each component gets its own job directory for output. The host can scan components concurrently. The following optional features are negotiated in the initialization reply.

- Set `shared_scan_inventory: true` only when all participating components in this package can use an identical directory listing. The host calls `instrument.prepare_inventory@1` on one installation session with `params.shared_directory` and a positive `params.scan_threads` budget. Publish the completed inventory atomically and return `true`. Other components wait for that result and receive the same directory in `instrument.scan_probe@1` and `instrument.scan@1`. Treat the shared listing as read-only. A cancelled owner may be retried. Preparation errors apply to that package within this batch. Each new batch gets a fresh directory. Without this feature each installation gets its own private workspace.
- Set `parallel_scan: true` when the component can split its validation across workers. Respect the host grant in `params.scan_threads`, including a grant of one. Other components receive one scan slot. The host allocates slots from a single application budget and keeps VST3 file discovery separate from sound refreshes.
- If matching entries could not be used, return `skipped` as the number of rejected sounds alongside `diagnostics`. Keep unrelated components' files out of this count. The host distinguishes partial results from a failed refresh, which keeps the previous index.

Return `skip_programs: true` if the native catalog accounts for the component's program list. A `notice` explains an intentionally empty catalog. The host includes effect presets only in searches for the exact effect name or ID.

A job-scoped prepared state can request `verify: true`. The staged instance is captured to `restored.bin` in the job directory. The adapter then receives `instrument.verify@1` with the directory and selected name. It must return true before the project changes.

An adapter can opt into host-side listing with `indexed_list: true` in its initialize reply. The host paginates and searches that installation's cached adapter rows for `instrument.list@1`. This keeps interactive listing consistent with the last scan.

For plug-ins with optional internal modules, `scan_probe: true` in the initialize reply requests a single disposable worker during a sound scan. The host writes `input.bin` into the job directory and calls `instrument.scan_probe@1` with the same directories as the scan. The adapter returns true after writing `probe.bin`, or false when there is nothing to probe. The host captures the restored state to `restored.bin` before calling `instrument.scan@1` on the same adapter process. These files stay in the scan workspace. No project edit occurs.

For components with asynchronous startup, `match.initializing_parameter_names` can list up to 16 consecutive initial parameter names starting at index zero. The control thread waits until a name changes before publishing a slot or starting an offline bounce. A 30-second timeout reports an initialization failure.

The ignored NI family test requires the local NI libraries and a release build of the adapter. Set `HUMHUM_NI_ADAPTER_REPO` to the adapter checkout. Run `cargo test -p humhum-vst3-adapter-example --test adapter_e2e ni_family -- --ignored --nocapture` to exercise discovery, cached search, instrument and effect loading, project reopen and offline audio.
