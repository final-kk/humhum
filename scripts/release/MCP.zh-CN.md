# humhum MCP 编曲指南

[English](MCP.md) · [实验研究手册](research/README.zh-CN.md) · 发行版入口 `AGENTS.zh-CN.md`

## 连接 humhum

1. 在本指南所在的便携版目录打开 PowerShell，运行 `.\humhum-daemon.exe --headless` 并保持终端打开。若已经从同一目录启动 Desktop，跳过这一步，直接连接现有引擎。
2. 在当前客户端的 MCP 配置中添加名为 `humhum` 的 **stdio** 服务，命令使用本目录 `humhum-mcp.exe` 的绝对路径。可以让 Agent 按本指南配置。使用自定义数据目录时，给两个程序传入相同的 `--config-dir`。
3. 连接后调用 `get_workspace` 确认活动工程。多个客户端共享同一个引擎的活动工程和分支。

| 网关参数 | 执行方式 |
| --- | --- |
| `--mode script` | **Script（默认配置）**。用 `inspect_api` 查询接口，通过 `execute_script` 编写 TypeScript 并预览或执行编辑。 |
| `--mode tools` | **Tools**。逐项查询和编辑，或用 `apply_project_edits` 提交一批改动。 |

使用 Codex 时，可以在 MCP 配置中添加一个服务，按实际安装位置修改路径。

```toml
[mcp_servers.humhum]
command = '<absolute-path-to-portable>/humhum-mcp.exe'
args = ["--mode", "script"]
```

保留便携版的 `agent-readers/` 目录。Script 和两种模式的 `run_generator` 使用其中的 Node 和脚本运行时。分开放置时可用 `--script-runtime` 指定该目录的绝对路径。外部 Agent 自行管理上下文、记忆、参考文件和模型调用。无需配置 humhum 模型。

## 开始工程

先调用 `get_workspace`。切换工程前先保存要保留的工作。两种模式共享 `new_project`、`open_project`、`save_project`、`close_project`。工程目录相对于配置的工程集合，勿直接读写工程文件。

以下两组参数分别用于创建普通工程和程序式工程。

```json
{"name":"夜曲"}
```

```json
{"name":"变奏练习","directory":"Studies/Variation","model":"procedural"}
```

`model` 可省略。普通工程可调用 `start_composition`，例如 `{"model":"linked","intent":"context"}`。历史意图可选 `off`、`context`（默认）或 `active`。已选择组织方式的工程要换模式时，在桌面端创建副本。

| model | 用途 | 片段操作 |
| --- | --- | --- |
| 省略 | 普通工程，直接编辑 MIDI、音频、混音 | 无音乐组织操作 |
| score | 编辑当前乐谱 | transform、capture、bake |
| linked | 跟随和弦、段落、乐句 | bind、refresh、bake |
| procedural | 生成可重放的片段 | run_generator 单独调用，可 bake |
| layered | 在底稿上重放不同编辑层 | capture、record_layer、set_layer、remove_layer、rebase、bake |
| merge | 将人工修改与新提案合并 | capture、rebase、bake |

Tools 模式调用 `inspect_composition`，Script 模式调用 `inspect_api` 并传 `{"query":"composition"}`。查看 `model`、`available_operations` 和 `generator_available`。Tools 下先读取目标 `get_clip`，再用 `edit_composition` 或放在 `apply_project_edits` 中预览。Script 下可查 `studio.editComposition#Operation`。

## Script 示例

用 `inspect_api` 查 `Project`、`Track`、`Bar`、`music`、`units`、`studio` 或具体方法。脚本使用 camelCase 字段，枚举保持原有拼写。时间单位为四分音符拍，片段起点是工程绝对拍，音符起点是片段内拍，力度为 MIDI 整数 1 到 127。

在空工程中调用 `execute_script`。以下调用只做预览，改用 `"mode":"check"` 可仅检查类型。确认差异后用相同代码与种子执行 `"mode":"run"`。省略 mode 会执行，省略 seed 时默认为 0。每次调用都重新读取当前工程，预览不会保留草稿。

```json
{
  "mode":"preview",
  "seed":42,
  "code":"project.tracks.push({name:'Keys',preset:'electric_piano',volumeDb:-8,clips:[{name:'A',start:0,duration:4,notes:[{pitch:60,start:0,duration:1,velocity:90}]}]});"
}
```

提交后再运行一次，获取片段 ID 和离线测量结果。

```json
{"code":"print(track('Keys').clips[0].id); const mix=await audio.render({start:0,end:4}); print(mix.master.peakDbfs);"}
```

- `project` 对象编辑和 `project.edit(...)` 草稿在脚本结束时一次提交。结果中的 `version` 为读取版本，`edit.committed_version` 为草稿提交版本。`operation_id` 用于去重相同的草稿提交。
- 直接调用写入型 `studio.*` 会立即生效，脚本后续抛错也会保留已提交的修改。与草稿分开执行。批量原子操作使用 `studio.transaction`。切换分支后从新调用继续。工程版本过期时重新读取。
- 使用 `print` 返回所需信息。每次调用独立执行，不支持导入包、文件操作、网络、shell 或跨调用共享变量。将可复用代码保存在外部工作区，调用时传入完整脚本。

## 程序式生成

在 procedural 工程中，向两种模式共有的 `run_generator` 传入实际 MIDI 片段 ID。

```json
{
  "clip_id":"替换为片段 ID",
  "code":"return [{key:'lead',pitch:64,start:0,duration:1,velocity:99}];",
  "seed":42,
  "preview":true,
  "replace_manual":true
}
```

先确认预览，再用 `preview:false` 提交。仅在需要覆盖手工音符时传 `replace_manual:true`。生成器使用稳定且唯一的 key，读取 inputs、parameters、chords、start、duration、seed、random()，不能调用 studio。工程保存生成源码和输入信息。之后只传 `clip_id` 即可显式重跑。打开工程不会执行保存的源码。
