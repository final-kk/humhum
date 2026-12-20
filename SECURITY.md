# Security reports

[简体中文](SECURITY.zh-CN.md)

Please keep suspected vulnerabilities private. On GitHub, use **Security → Report a vulnerability** when the repository offers private reporting. If unavailable, ask a maintainer for a private channel without posting exploit details. A public issue is suitable for arranging contact only.

Include the affected commit, operating system, component, impact and minimal reproduction using synthetic data. Redact provider credentials, authorization headers, machine paths, project audio and crash dumps. Avoid sharing the entire application data directory.

## Local trust boundaries

Use trusted plug-ins, voicebanks, adapters and MCP clients. A native plugin runs code on your computer. The worker process separates plugin crashes from the audio engine. It does not grant untrusted code a restrictive OS sandbox.

Keep local daemon access restricted to the intended clients. Review model and external tool settings before granting an agent access to files or audio. Distribute a fresh package without the data or projects created by a previous session.
