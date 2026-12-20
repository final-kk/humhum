# 不启动桌面端，直接编曲和渲染

[English](headless-mcp.md) · [文档](../README.zh-CN.md) · [首页](../../README.zh-CN.md) · [MCP 编曲示例](../../scripts/release/MCP.zh-CN.md)

daemon 负责管理当前工程和离线渲染。外部 MCP 客户端通过标准输入输出（stdio）启动独立的 `humhum-mcp.exe`，模型由客户端提供。下面用内置电钢琴试奏一个音，不需要音频输出设备、插件或 humhum 的模型账号。

## 1. 启动引擎

在 [Windows 便携版](../development/portable.zh-CN.md)目录中打开 PowerShell。已从同一目录打开 Desktop 时，跳过启动命令，直接连接现有引擎。

```powershell
.\humhum-daemon.exe --headless
```

保持终端打开。等到日志出现 `listening on gRPC` 再连接。若提示端口占用，先确认是否已有 humhum 实例。

<details>
<summary>可选 · 用单独的便携副本和空闲端口做测试</summary>

准备一份全新、可写的 [Windows 便携版](../development/portable.zh-CN.md)，保留完整目录。确认 PowerShell 和 MCP 客户端都未设置 `HUMHUM_CONFIG_DIR` 和 `HUMHUM_DAEMON_ADDR`。在可执行文件所在目录打开 PowerShell。第一行只需在首次启动前执行一次。

```powershell
New-Item -ItemType File .\portable.flag | Out-Null
.\humhum-daemon.exe --headless --addr 127.0.0.1:0 --http-addr none
```

保持终端打开。Windows 会分配空闲的本机回环端口，HTTP 桥接已关闭。等日志出现 `listening on gRPC`，也可以检查副本内是否生成了 `data\runtime\daemon.json`。有了便携标记，设置保存在 `data\`，新工程保存在 `projects\`。请勿公开分发用过的副本。

</details>

## 2. 连接客户端

可以让 Agent 阅读便携目录里的 [MCP.zh-CN.md](../../scripts/release/MCP.zh-CN.md)，按当前客户端的配置格式添加服务。手动配置时，在 MCP 客户端选择 **stdio**，把启动命令设为同一目录下 **humhum-mcp.exe** 的绝对路径。如果客户端支持 `mcpServers`，可以采用下面的配置，记得替换示例路径。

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

网关会自动找到端口，核对进程、程序目录和数据目录。按本教程配置时，**网关**参数中省略 `--addr`。daemon 的 gRPC 地址供 humhum 内部通信使用。

| 模式 | 用法 |
| --- | --- |
| Script（默认） | 用 `inspect_api` 查询接口，用 `execute_script` 执行 TypeScript，适合编写重复乐句和变奏。保留与程序同级的 `agent-readers/`。 |
| Tools | 将参数改为 `["--mode", "tools"]` 并重新连接，逐项调用 `get_project_overview`、`apply_project_edits`、`render_and_analyze` 等工具。 |

## 3. 检查连接，渲染一个音

用 `{}` 调用 **`get_workspace`**。刚独立启动的无头引擎应返回 `"active": null`。仅列出工具还不能确定工程调用是否畅通。若已有活动工程，先核对连接，保存想保留的工作再切换。同一 daemon 上的客户端共用活动工程和分支。

用 `{"name":"First phrase","directory":"FirstPhrase"}` 调用 `new_project`。重复练习时请换一个新目录名。下列两种方式任选其一。

**Script** · 用以下草稿调用 `execute_script`。核对预览后改为 `"mode":"run"` 再调用一次。只检查类型时用 `"mode":"check"`。省略 `mode` 会直接执行。

```json
{
  "mode":"preview",
  "code":"project.tracks.push({name:'Keys',preset:'electric_piano',volumeDb:-8,clips:[{name:'A',start:0,duration:4,notes:[{pitch:60,start:0,duration:1,velocity:90}]}]});"
}
```

再用 `{"mode":"run","code":"const mix=await audio.render({start:0,end:4}); print(mix.master.peakDbfs);"}` 调用 `execute_script`，在 `printed` 中查看峰值。

要导出 WAV，用 `{"mode":"run","code":"print((await studio.exportAudio({path:'Keys.wav',format:'wav24',sampleRate:48000,stems:false})).path);"}` 调用 `execute_script`，查看打印的相对路径。

**Tools** · 用以下参数调用 `apply_project_edits`。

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

核对 `diffs` 后改为 `"preview": false` 再调用一次。提交成功会返回 `committed_version`。用 `{"start_beat":0,"end_beat":4}` 调用 `render_and_analyze`，查看 `telemetry.peak_dbfs`。需要 WAV 时用 `{"path":"Keys.wav","format":"wav24","sample_rate":48000,"stems":false}` 调用 `export_audio`。回执路径相对于当前工程目录。

任一模式下，结束前用 `{}` 调用 `save_project`。如果为练习单独启动了引擎，可在对应终端按 **Ctrl+C** 停止。下次启动后，用 `{"file_path":"FirstPhrase"}` 调用 `open_project` 即可继续。

## 权限和排错

- **访问范围** · 让 daemon 仅监听本机回环地址，只接入可信客户端。自动发现会核对引擎身份，未提供客户端认证。网关允许编辑和本地导出，请在外部客户端设置审批。
- **音频回传** · 仅测量无需开放音频回传。在 Tools 中接收音频时，会话需支持音频，还要给网关加对应参数。`--allow-project-audio` 允许 `audition_range` 配合 `include_audio:true` 返回最多 8 秒音频，`--allow-vocal-audio` 允许 `read_vocal_audio` 返回歌声音频。
- **连接失败或工程不对** · 重启 daemon 后也要重启网关，核对两个程序来自同一副本。网关参数 `--addr` 或环境变量 `HUMHUM_DAEMON_ADDR` 会绕过自动发现。自定义 `--config-dir` 会覆盖便携标记，新工程仍可能存入系统默认集合。详见[存储设置](../development/STORAGE.zh-CN.md)。
- **找不到脚本工具** · 核对模式，重新连接并刷新工具列表。Script 和 `run_generator` 需要便携版内的运行时。分开放置运行时、提交草稿和生成器示例见 [MCP 编曲指南](../../scripts/release/MCP.zh-CN.md)。
