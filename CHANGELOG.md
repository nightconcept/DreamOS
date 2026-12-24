# Changelog

## 0.1.0

The MVP.

- Web terminal on localhost (`dream up`), with a static, server-less build on GitHub Pages.
- drsh: a Nushell-style shell with Rust builtins, pipelines, structured output and a line editor.
- Persistence: files, a SQLite journal and sessions in `DREAM_HOME`; Dream picks up after a crash.
- Agent interface: RPC, MCP (`dream mcp`), `dream run`, and a chat box onto Claude Code (`dream chat`).
- Userland TypeScript apps on QuickJS, built from inside Dream, with `surface/1` UIs beside the terminal.
- DreamKernel and drsh as WASM modules on Wasmtime under a supervisor: stage, check and activate a new kernel, with rollback.
- Tokyo Night theme, Nerd Font symbols, and an Alpine container image.
