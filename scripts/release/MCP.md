# Arrange music with humhum over MCP

[简体中文](MCP.zh-CN.md) · [Experiment guide](research/README.md) · Release instructions in `AGENTS.md`

## Connect to humhum

1. Open PowerShell in the portable folder containing this guide. Run `.\humhum-daemon.exe --headless` and leave the terminal open. If Desktop is already running from this folder, skip this step and connect to its engine.
2. In the current client's MCP configuration, add a **stdio** server named `humhum`. Set the command to the absolute path of `humhum-mcp.exe` in the same folder. You can ask your agent to follow this guide and configure the server. If you use a custom data directory, pass the same `--config-dir` to both programs.
3. Once connected, call `get_workspace` to check the active project. All clients connected to one engine share its active project and branch.

| Gateway arguments | Execution mode |
| --- | --- |
| `--mode script` | **Script (default configuration)**. Inspect the API with `inspect_api` and use `execute_script` to preview or run TypeScript edits. |
| `--mode tools` | **Tools**. Query and edit individually or submit a batch with `apply_project_edits`. |

For Codex, add a server to the MCP configuration and replace the example path with the actual installation path.

```toml
[mcp_servers.humhum]
command = '<absolute-path-to-portable>/humhum-mcp.exe'
args = ["--mode", "script"]
```

Keep `agent-readers/` beside the executables. Script and the `run_generator` tool in both modes use its Node executable and script runtime. If stored separately, pass the absolute path of that directory as `--script-runtime`. The external agent manages its own context, memory, reference files and model calls. You can use MCP without configuring a model in humhum.

## Start a project

Call `get_workspace` first. Save any work you want to keep before switching projects. Both modes expose `new_project`, `open_project`, `save_project` and `close_project`. Project directories are relative to the configured project collection. Avoid reading or writing project files directly.

These two examples show `new_project` arguments for an ordinary project and a procedural project.

```json
{"name":"Nocturne"}
```

```json
{"name":"Variation study","directory":"Studies/Variation","model":"procedural"}
```

`model` is optional. To choose an organization method in an ordinary project, call `start_composition` with arguments such as `{"model":"linked","intent":"context"}`. The options for past creative intent are `off`, `context` (default) and `active`. To switch methods in a project that already uses one, create a copy on desktop.

| `model` | Purpose | Clip operations |
| --- | --- | --- |
| Omit | Ordinary MIDI, audio and mix editing | No music organization operations |
| `score` | Edit the current score | `transform`, `capture`, `bake` |
| `linked` | Follow chords, sections and phrases | `bind`, `refresh`, `bake` |
| `procedural` | Generate clips that can be reproduced | Call `run_generator` separately. Supports `bake`. |
| `layered` | Replay layers of edits over a base | `capture`, `record_layer`, `set_layer`, `remove_layer`, `rebase`, `bake` |
| `merge` | Merge manual changes with a new proposal | `capture`, `rebase`, `bake` |

In Tools, call `inspect_composition`. In Script, call `inspect_api` with `{"query":"composition"}`. Check `model`, `available_operations` and `generator_available`. In Tools, read the target with `get_clip` before using `edit_composition` or previewing it in `apply_project_edits`. In Script, look up `studio.editComposition#Operation`.

## Script example

Use `inspect_api` to look up `Project`, `Track`, `Bar`, `music`, `units`, `studio` or a specific method. Script fields use camelCase. Keep enum spelling unchanged. Beats are quarter notes. A clip starts at an absolute project beat, a note starts at a beat within its clip, and MIDI velocity is an integer from 1 to 127.

In an empty project, call `execute_script` with the arguments below to preview a draft. For type checking only, set `"mode":"check"`. Review the changes, then pass the same code and seed with `"mode":"run"`. Omitting `mode` executes the script. The default seed is 0. Every call rereads the current project. A preview does not retain a draft.

```json
{
  "mode":"preview",
  "seed":42,
  "code":"project.tracks.push({name:'Keys',preset:'electric_piano',volumeDb:-8,clips:[{name:'A',start:0,duration:4,notes:[{pitch:60,start:0,duration:1,velocity:90}]}]});"
}
```

After committing, call `execute_script` again to retrieve the clip ID and offline measurements.

```json
{"code":"print(track('Keys').clips[0].id); const mix=await audio.render({start:0,end:4}); print(mix.master.peakDbfs);"}
```

- Changes to `project` and drafts from `project.edit(...)` commit together at the end of the script. The result's `version` identifies the read revision. `edit.committed_version` identifies the draft commit. Use `operation_id` to deduplicate retries of the same draft submission.
- Direct `studio.*` writes take effect immediately. Later errors in the script leave those commits intact. Run direct writes separately from drafts. Use `studio.transaction` for an atomic batch. After switching branches, continue in a new call. Reread the project if its version is stale.
- Use `print` to return the details you need. Each call runs in isolation. Scripts cannot import packages, access files, the network or a shell, or share variables across calls. Keep reusable code in the external workspace and supply the full script with each call.

## Procedural generation

In a `procedural` project, pass a real MIDI clip ID to `run_generator`, available in both modes.

```json
{
  "clip_id":"replace with the clip ID",
  "code":"return [{key:'lead',pitch:64,start:0,duration:1,velocity:99}];",
  "seed":42,
  "preview":true,
  "replace_manual":true
}
```

Review the preview first, then submit with `preview:false`. Set `replace_manual:true` only when you intend to replace hand-edited notes. Give each generated note a unique, stable `key`. The generator can read `inputs`, `parameters`, `chords`, `start`, `duration` and `seed`, and call `random()`. It cannot call `studio`. The project saves the generator source and input information. To rerun it explicitly later, supply only `clip_id`. Opening the project never executes the saved source.
