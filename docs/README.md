# humhum documentation

[简体中文](README.zh-CN.md) · [Home](../README.md) · [Quick start](../README.md#quick-start)

## Make music

| I want to… | Start here |
| --- | --- |
| Write a part, compare takes and export my first mix | [First project](guides/first-project.md) |
| Revise a chorus with the desktop assistant | [Arrange with an agent](guides/arranging-with-an-agent.md) · [Choose models and control audio sharing](guides/agent-models.md) |
| Arrange from Codex, Claude Code or another MCP client | [Connect without opening Desktop](guides/headless-mcp.md) · [MCP examples](../scripts/release/MCP.md) |
| Find a sound or make a vocal track | [Instruments, effects and singers](guides/sound-sources.md) · [Music knowledge base](guides/music-knowledge.md) |
| Check exactly what the agent changed | [Timeline navigation, receipts and listening](development/studio-ux.md) |

## Understand and extend humhum

- **Agent** · [Execution and approval](architecture/agent-harness.md) · [Tool reference](agent/tools.md) · [Script API](agent/script.md)
- **Composition lab** · [Compare five ways of organizing music](architecture/composition-lab.md) · [Evaluate a revision](research/arrangement-evaluation.md) · [Inspect experiment records offline](../scripts/release/research/README.md)
- **VST3** · [Build an adapter](guides/adapter-development.md) · [Adapter protocol](protocols/vst3-adapter.md)
- **Engine** · [Architecture and source map](architecture/overview.md) · [Storage and paths](development/STORAGE.md) · [Numeric writes](development/NUMERIC.md)
- **Desktop** · [Keyboard shortcuts and commands](architecture/keyboard-shortcuts.md) · [Interface languages](development/i18n.md) · [Build a portable copy](development/portable.md) · [Getting started with an external agent](../AGENTS.md)

## Design drafts

- [Review mode](architecture/review-mode/README.md) · For future discussion. Candidate keys are separate from the current shortcut plan.

## Contribute

[Contributor statement and tests](../CONTRIBUTING.md) · [Engineering guidelines](development/engineering.md) · [Licensing](../README.md#licensing) · [Third-party notices](../THIRD_PARTY_NOTICES.md) · [Security](../SECURITY.md) · [Changelog](../CHANGELOG.md)

Keep English guides in `*.md` and Simplified Chinese guides beside them in `*.zh-CN.md`. Update both pages and their links together. Repository entry points, GitHub templates, upstream license texts and portable handoff files stay where their readers or tools expect them.
