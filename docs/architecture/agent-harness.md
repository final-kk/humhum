# Desktop assistant

[简体中文](agent-harness.zh-CN.md) · [Docs](../README.md)

The Tauri host starts the [TypeScript agent](../agent/tools.md). Messages travel over a private JSON Lines channel. Host commands provide scoped project snapshots and execute approved edits through the daemon.

| Mode | How it works |
| --- | --- |
| Tools | The model uses individual typed tools to inspect or modify a project. |
| Script | A TypeScript runtime groups related operations and exposes the current project through the [script API](../agent/script.md). |

Both modes share conversation identity, working memory, result receipts and host validation. A mode change takes effect between complete steps. Tools that modify a selection must be grounded in the project instance and revision that were read. The host resolves generated IDs and records a validated batch as one commit.

## Edits and approvals

Start with the project overview. Read only the tracks, clips and notes you need. Submit changes through typed tools. The assistant cannot edit project files directly. Each proposal is bound to the reviewed project state. After a project switch, results from the old project cannot apply to the new one. Preview, history comparison and final export have separate entry points.

Before using external models, check which messages, project references and tool results you allow the assistant to send. The display language affects the interface. Existing conversations, names entered by users and plug-in data keep their original text.

[External MCP setup](../../scripts/release/MCP.md) · [Mode integration test](../../scripts/harness/mcp-script.test.mjs)
