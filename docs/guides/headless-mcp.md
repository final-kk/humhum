# Arrange and render without the desktop

[简体中文](headless-mcp.zh-CN.md) · [Docs](../README.md) · [Home](../../README.md) · [MCP examples](../../scripts/release/MCP.md)

The daemon holds the active project and renders audio offline. Your MCP client starts a separate `humhum-mcp.exe` process over standard input and output (stdio). The client supplies the model. This walkthrough uses a built-in electric piano and needs no audio output device, plug-in or humhum model account.

## 1. Start the engine

Open PowerShell in the [Windows portable folder](../development/portable.md). If Desktop is already running from this folder, skip the command and connect to its engine.

```powershell
.\humhum-daemon.exe --headless
```

Keep the terminal open and wait for `listening on gRPC`. If the port is in use, check for an existing humhum instance.

<details>
<summary>Optional · Test in a separate portable copy on a free port</summary>

Use a fresh, writable copy of the [Windows portable build](../development/portable.md). Keep the folder together. Check that **both** PowerShell and the MCP client have `HUMHUM_CONFIG_DIR` and `HUMHUM_DAEMON_ADDR` unset. In PowerShell, open the folder containing the executables and run the first line only once.

```powershell
New-Item -ItemType File .\portable.flag | Out-Null
.\humhum-daemon.exe --headless --addr 127.0.0.1:0 --http-addr none
```

Leave this terminal open. Windows assigns a free loopback port. The HTTP bridge is disabled. Wait for `listening on gRPC` or check for `data\runtime\daemon.json` in this copy. The marker keeps settings in `data\` and new projects in `projects\`. Keep this copy private after use.

</details>

## 2. Connect the client

You can ask your agent to read [MCP.md](../../scripts/release/MCP.md) in the portable folder and add the server for your client. To set it up by hand, choose **stdio** in your MCP client. Use the absolute path to **humhum-mcp.exe** from the same folder. For clients that accept `mcpServers`, replace the sample path below.

```json
{
  "mcpServers": {
    "humhum": {
      "command": "C:/Music/humhum-portable/humhum-mcp.exe",
      "args": ["--mode", "script"]
    }
  }
}
```

The gateway discovers the port and checks the running process, application folder and data folder. Keep `--addr` off the **gateway** for this setup. The daemon's gRPC address is internal to humhum.

| Mode | What to use |
| --- | --- |
| Script (default) | Use `inspect_api` and `execute_script` for TypeScript patterns and variations. Keep `agent-readers/` beside the executables. |
| Tools | Change the arguments to `["--mode", "tools"]` and reconnect for individual calls such as `get_project_overview`, `apply_project_edits` and `render_and_analyze`. |

## 3. Check the connection and render one note

Call **`get_workspace`** with `{}`. A newly started headless daemon returns `"active": null`. A tool list alone doesn't test an actual project call. If a project is already active, confirm the connection and save any work you want to keep before switching. All clients on one daemon share the active project and branch.

Call `new_project` with `{"name":"First phrase","directory":"FirstPhrase"}`. Use a new directory name for another attempt. Choose one of the following paths.

**Script** · Call `execute_script` with the following draft. After reviewing the preview, repeat once with `"mode":"run"`. Use `"mode":"check"` to check types only. Omitting `mode` executes the script.

```json
{
  "mode":"preview",
  "code":"project.tracks.push({name:'Keys',preset:'electric_piano',volumeDb:-8,clips:[{name:'A',start:0,duration:4,notes:[{pitch:60,start:0,duration:1,velocity:90}]}]});"
}
```

Call `execute_script` again with `{"mode":"run","code":"const mix=await audio.render({start:0,end:4}); print(mix.master.peakDbfs);"}`. Look in `printed` for the peak.

To export a WAV, call `execute_script` with `{"mode":"run","code":"print((await studio.exportAudio({path:'Keys.wav',format:'wav24',sampleRate:48000,stems:false})).path);"}` and read the printed relative path.

**Tools** · Call `apply_project_edits` with these arguments.

```json
{
  "preview": true,
  "steps": [
    {"tool":"add_track","as":"keys","args":{"name":"Keys","kind":"instrument","preset":"electric_piano"}},
    {"tool":"write_notes","args":{"track_id":"$keys","clip_start_beat":0,"clip_duration_beats":4,"notes":[
      {"pitch":60,"start_beat":0,"duration_beats":1,"velocity":0.75}
    ]}}
  ]
}
```

Review `diffs`, then repeat once with `"preview": false`. Look for `committed_version`. Call `render_and_analyze` with `{"start_beat":0,"end_beat":4}` and check `telemetry.peak_dbfs`. For a WAV, call `export_audio` with `{"path":"Keys.wav","format":"wav24","sample_rate":48000,"stems":false}`. The returned path is relative to the current project directory.

In either mode, call `save_project` with `{}` when you finish. If you started a separate daemon for this exercise, stop it with **Ctrl+C** in its terminal. To resume after restarting, call `open_project` with `{"file_path":"FirstPhrase"}`.

## Access and troubleshooting

- **Access** · Keep the daemon on loopback and use trusted clients. Discovery checks identify the daemon. They do not authenticate clients. The gateway permits edits and local exports. Configure approvals in your external client.
- **Audio** · Measurements need no waveform permission. To return audio in Tools, an audio-capable MCP session also needs the relevant gateway flag, `--allow-project-audio` for `audition_range` with `include_audio:true` (up to eight seconds) or `--allow-vocal-audio` for `read_vocal_audio`.
- **No connection or wrong project** · Restart the gateway after restarting the daemon. Check both executables come from the same copy. A gateway `--addr` or `HUMHUM_DAEMON_ADDR` bypasses discovery. A custom `--config-dir` overrides the marker and can leave projects in the system collection. See [storage settings](../development/STORAGE.md).
- **Missing script tools** · Confirm the mode, reconnect and refresh the tool list. Script and `run_generator` need the bundled runtime. See the [MCP guide](../../scripts/release/MCP.md) for separate runtime paths, draft commits and generator examples.
